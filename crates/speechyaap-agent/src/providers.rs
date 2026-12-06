//! Vision-language model providers. One blocking call per request; the agent
//! runs on its own thread so the screen reader never waits on the network.

use base64::Engine as _;
use speechyaap_core::config::AgentConfig;
use serde_json::{json, Value};
use std::time::Duration;

pub trait VisionModel: Send + Sync {
    fn name(&self) -> String;
    fn ask(&self, system: &str, prompt: &str, png: Option<&[u8]>) -> Result<String, String>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    OpenAi,
    Gemini,
    Anthropic,
    /// Any OpenAI-compatible local server (Ollama, LM Studio, llama.cpp).
    Local,
}

pub struct Http {
    pub kind: Kind,
    pub model: String,
    pub key: String,
    pub base_url: String,
    agent: ureq::Agent,
}

fn default_model(kind: Kind) -> &'static str {
    match kind {
        Kind::OpenAi => "gpt-4.1-mini",
        Kind::Gemini => "gemini-2.5-flash",
        Kind::Anthropic => "claude-sonnet-5-5",
        Kind::Local => "llama3.2-vision",
    }
}

fn default_base(kind: Kind) -> &'static str {
    match kind {
        Kind::OpenAi => "https://api.openai.com/v1",
        Kind::Gemini => "https://generativelanguage.googleapis.com/v1beta",
        Kind::Anthropic => "https://api.anthropic.com/v1",
        Kind::Local => "http://localhost:11434/v1",
    }
}

fn key_env(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::OpenAi => &["OPENAI_API_KEY"],
        Kind::Gemini => &["GEMINI_API_KEY", "GOOGLE_API_KEY"],
        Kind::Anthropic => &["ANTHROPIC_API_KEY"],
        Kind::Local => &[],
    }
}

/// Pick a provider from config, or (provider = "auto") from whichever API
/// key is present in the environment.
pub fn from_config(cfg: &AgentConfig) -> Option<Box<dyn VisionModel>> {
    let kinds: Vec<Kind> = match cfg.provider.as_str() {
        "openai" => vec![Kind::OpenAi],
        "gemini" | "google" => vec![Kind::Gemini],
        "anthropic" | "claude" => vec![Kind::Anthropic],
        "ollama" | "local" => vec![Kind::Local],
        "none" => vec![],
        _ => vec![Kind::Anthropic, Kind::OpenAi, Kind::Gemini],
    };
    for kind in kinds {
        let key = if !cfg.api_key_env.is_empty() {
            std::env::var(&cfg.api_key_env).ok()
        } else {
            key_env(kind).iter().find_map(|v| std::env::var(v).ok())
        };
        let key = match (kind, key) {
            (Kind::Local, k) => k.unwrap_or_default(),
            (_, Some(k)) if !k.trim().is_empty() => k,
            _ => continue,
        };
        let model = if cfg.model.is_empty() { default_model(kind).to_string() } else { cfg.model.clone() };
        let base = if cfg.base_url.is_empty() { default_base(kind).to_string() } else { cfg.base_url.trim_end_matches('/').to_string() };
        return Some(Box::new(Http::new(kind, model, key, base)));
    }
    None
}

impl Http {
    pub fn new(kind: Kind, model: String, key: String, base_url: String) -> Self {
        let builder = ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(Duration::from_secs(60)));
        #[cfg(any(windows, target_os = "macos"))]
        let builder = builder.tls_config(ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).build());
        let agent: ureq::Agent = builder.build().into();
        Http { kind, model, key, base_url, agent }
    }

    /// Build (url, headers, body) for a request. Split out for testing.
    pub fn request(&self, system: &str, prompt: &str, png: Option<&[u8]>) -> (String, Vec<(&'static str, String)>, Value) {
        let b64 = png.map(|p| base64::engine::general_purpose::STANDARD.encode(p));
        match self.kind {
            Kind::OpenAi | Kind::Local => {
                let mut content = vec![json!({"type": "text", "text": prompt})];
                if let Some(b) = &b64 {
                    content.push(json!({"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{b}"), "detail": "high"}}));
                }
                let body = json!({
                    "model": self.model,
                    "temperature": 0.1,
                    "messages": [
                        {"role": "system", "content": system},
                        {"role": "user", "content": content}
                    ]
                });
                let mut h = vec![("content-type", "application/json".to_string())];
                if !self.key.is_empty() {
                    h.push(("authorization", format!("Bearer {}", self.key)));
                }
                (format!("{}/chat/completions", self.base_url), h, body)
            }
            Kind::Gemini => {
                let mut parts = vec![json!({"text": prompt})];
                if let Some(b) = &b64 {
                    parts.push(json!({"inline_data": {"mime_type": "image/png", "data": b}}));
                }
                let body = json!({
                    "system_instruction": {"parts": [{"text": system}]},
                    "contents": [{"role": "user", "parts": parts}],
                    "generationConfig": {"temperature": 0.1}
                });
                (
                    format!("{}/models/{}:generateContent", self.base_url, self.model),
                    vec![("content-type", "application/json".into()), ("x-goog-api-key", self.key.clone())],
                    body,
                )
            }
            Kind::Anthropic => {
                let mut content = vec![];
                if let Some(b) = &b64 {
                    content.push(json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": b}}));
                }
                content.push(json!({"type": "text", "text": prompt}));
                let body = json!({
                    "model": self.model,
                    "max_tokens": 2048,
                    "system": system,
                    "messages": [{"role": "user", "content": content}]
                });
                (
                    format!("{}/messages", self.base_url),
                    vec![
                        ("content-type", "application/json".into()),
                        ("x-api-key", self.key.clone()),
                        ("anthropic-version", "2023-06-01".into()),
                    ],
                    body,
                )
            }
        }
    }

    pub fn parse(&self, v: &Value) -> Result<String, String> {
        let text = match self.kind {
            Kind::OpenAi | Kind::Local => v["choices"][0]["message"]["content"].as_str().map(str::to_string),
            Kind::Gemini => v["candidates"][0]["content"]["parts"]
                .as_array()
                .map(|parts| parts.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("")),
            Kind::Anthropic => v["content"]
                .as_array()
                .map(|blocks| blocks.iter().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("")),
        };
        text.filter(|t| !t.is_empty()).ok_or_else(|| {
            let err = v["error"]["message"].as_str().or_else(|| v["error"].as_str()).unwrap_or("unexpected response");
            format!("{}: {err}", self.name())
        })
    }
}

impl VisionModel for Http {
    fn name(&self) -> String {
        let p = match self.kind {
            Kind::OpenAi => "OpenAI",
            Kind::Gemini => "Gemini",
            Kind::Anthropic => "Anthropic",
            Kind::Local => "local model",
        };
        format!("{p} {}", self.model)
    }

    fn ask(&self, system: &str, prompt: &str, png: Option<&[u8]>) -> Result<String, String> {
        let (url, headers, body) = self.request(system, prompt, png);
        let mut req = self.agent.post(&url);
        for (k, v) in &headers {
            req = req.header(*k, v.as_str());
        }
        let mut resp = req.send(body.to_string()).map_err(|e| format!("{}: network error: {e}", self.name()))?;
        let status = resp.status().as_u16();
        let text = resp.body_mut().read_to_string().map_err(|e| e.to_string())?;
        let v: Value = serde_json::from_str(&text).map_err(|_| format!("{}: HTTP {status}: {}", self.name(), text.chars().take(200).collect::<String>()))?;
        if status >= 400 {
            let msg = v["error"]["message"].as_str().unwrap_or("request failed");
            return Err(format!("{}: HTTP {status}: {msg}", self.name()));
        }
        self.parse(&v)
    }
}

/// Extract the first JSON object from model output (tolerates ```json fences
/// and prose around it).
pub fn extract_json(text: &str) -> Option<Value> {
    let start = text.find('{')?;
    let bytes = text.as_bytes();
    let (mut depth, mut in_str, mut esc) = (0i32, false, false);
    for i in start..bytes.len() {
        let c = bytes[i];
        if in_str {
            if esc {
                esc = false;
            } else if c == b'\\' {
                esc = true;
            } else if c == b'"' {
                in_str = false;
            }
            continue;
        }
        match c {
            b'"' => in_str = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return serde_json::from_str(&text[start..=i]).ok();
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    #[test]
    fn json_extraction() {
        let v = extract_json("Sure!\n```json\n{\"a\": {\"b\": \"}\"}, \"c\": [1]}\n```").unwrap();
        assert_eq!(v["a"]["b"], "}");
        assert!(extract_json("no json here").is_none());
    }

    #[test]
    fn request_shapes() {
        let png = [1u8, 2, 3];
        let h = Http::new(Kind::Gemini, "m".into(), "K".into(), default_base(Kind::Gemini).into());
        let (url, headers, body) = h.request("sys", "hi", Some(&png));
        assert!(url.ends_with("/models/m:generateContent"));
        assert!(headers.iter().any(|(k, v)| *k == "x-goog-api-key" && v == "K"));
        assert_eq!(body["contents"][0]["parts"][1]["inline_data"]["data"], "AQID");
        let a = Http::new(Kind::Anthropic, "m".into(), "K".into(), default_base(Kind::Anthropic).into());
        let (url, headers, body) = a.request("sys", "hi", Some(&png));
        assert!(url.ends_with("/messages"));
        assert!(headers.iter().any(|(k, _)| *k == "anthropic-version"));
        assert_eq!(body["messages"][0]["content"][0]["type"], "image");
        assert_eq!(body["system"], "sys");
        assert_eq!(a.parse(&json!({"content": [{"type": "text", "text": "ok"}]})).unwrap(), "ok");
        assert_eq!(h.parse(&json!({"candidates": [{"content": {"parts": [{"text": "o"}, {"text": "k"}]}}]})).unwrap(), "ok");
        assert!(h.parse(&json!({"error": {"message": "bad key"}})).unwrap_err().contains("bad key"));
    }

    /// Full HTTP round trip against a local mock OpenAI-compatible server.
    #[test]
    fn openai_compatible_roundtrip() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut len = 0usize;
            let mut auth = String::new();
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                let l = line.to_ascii_lowercase();
                if let Some(v) = l.strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
                if l.starts_with("authorization:") {
                    auth = line.trim().to_string();
                }
                if line == "\r\n" {
                    break;
                }
            }
            let mut body = vec![0u8; len];
            r.read_exact(&mut body).unwrap();
            let req: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(req["model"], "test-model");
            assert!(auth.ends_with("Bearer sk-test"));
            let reply = r#"{"choices":[{"message":{"content":"{\"summary\":\"A menu\"}"}}]}"#;
            write!(s, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{}", reply.len(), reply).unwrap();
        });
        let m = Http::new(Kind::Local, "test-model".into(), "sk-test".into(), format!("http://127.0.0.1:{port}/v1"));
        let out = m.ask("sys", "describe", Some(&[0u8; 4])).unwrap();
        assert_eq!(extract_json(&out).unwrap()["summary"], "A menu");
        server.join().unwrap();
    }
}
