//! Natural-sounding neural voice: Piper VITS models run by sherpa-onnx.
//!
//! The engine library (`sherpa-onnx-c-api` + ONNX Runtime) and one voice ship
//! inside every Speechyaap build, so the same human-like voice is the default on
//! macOS, Windows and Linux with nothing to install. The library is loaded at
//! run time, which keeps the build free of C++ link steps on all targets.
//!
//! Latency: text is synthesized sentence by sentence on a worker thread and
//! streamed to the audio device as each sentence is ready, so speech starts
//! after the first short chunk (tens of milliseconds) and `cancel` silences
//! output immediately.

use crate::audio::Player;
use speechyaap_core::speech::{Synth, VoiceInfo};
use std::ffi::{c_char, c_void, CString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::Arc;

// --- sherpa-onnx C API (v1.13 layout) ---------------------------------------

type Str = *const c_char;

#[repr(C)]
#[allow(dead_code)]
struct VitsConfig {
    model: Str,
    lexicon: Str,
    tokens: Str,
    data_dir: Str,
    noise_scale: f32,
    noise_scale_w: f32,
    length_scale: f32,
    dict_dir: Str,
}
#[repr(C)]
#[allow(dead_code)]
struct MatchaConfig {
    acoustic_model: Str,
    vocoder: Str,
    lexicon: Str,
    tokens: Str,
    data_dir: Str,
    noise_scale: f32,
    length_scale: f32,
    dict_dir: Str,
}
#[repr(C)]
#[allow(dead_code)]
struct KokoroConfig {
    model: Str,
    voices: Str,
    tokens: Str,
    data_dir: Str,
    length_scale: f32,
    dict_dir: Str,
    lexicon: Str,
    lang: Str,
}
#[repr(C)]
#[allow(dead_code)]
struct KittenConfig {
    model: Str,
    voices: Str,
    tokens: Str,
    data_dir: Str,
    length_scale: f32,
}
#[repr(C)]
#[allow(dead_code)]
struct ZipvoiceConfig {
    tokens: Str,
    encoder: Str,
    decoder: Str,
    vocoder: Str,
    data_dir: Str,
    lexicon: Str,
    feat_scale: f32,
    t_shift: f32,
    target_rms: f32,
    guidance_scale: f32,
}
#[repr(C)]
#[allow(dead_code)]
struct PocketConfig {
    lm_flow: Str,
    lm_main: Str,
    encoder: Str,
    decoder: Str,
    text_conditioner: Str,
    vocab_json: Str,
    token_scores_json: Str,
    voice_embedding_cache_capacity: i32,
}
#[repr(C)]
#[allow(dead_code)]
struct SupertonicConfig {
    duration_predictor: Str,
    text_encoder: Str,
    vector_estimator: Str,
    vocoder: Str,
    tts_json: Str,
    unicode_indexer: Str,
    voice_style: Str,
}
#[repr(C)]
#[allow(dead_code)]
struct ModelConfig {
    vits: VitsConfig,
    num_threads: i32,
    debug: i32,
    provider: Str,
    matcha: MatchaConfig,
    kokoro: KokoroConfig,
    kitten: KittenConfig,
    zipvoice: ZipvoiceConfig,
    pocket: PocketConfig,
    supertonic: SupertonicConfig,
}
#[repr(C)]
#[allow(dead_code)]
struct TtsConfig {
    model: ModelConfig,
    rule_fsts: Str,
    max_num_sentences: i32,
    rule_fars: Str,
    silence_scale: f32,
}
#[repr(C)]
#[allow(dead_code)]
struct GeneratedAudio {
    samples: *const f32,
    n: i32,
    sample_rate: i32,
}

type CreateFn = unsafe extern "C" fn(*const TtsConfig) -> *const c_void;
type DestroyFn = unsafe extern "C" fn(*const c_void);
type SampleRateFn = unsafe extern "C" fn(*const c_void) -> i32;
type Callback = unsafe extern "C" fn(*const f32, i32, *mut c_void) -> i32;
type GenerateFn = unsafe extern "C" fn(*const c_void, Str, i32, f32, Callback, *mut c_void) -> *const GeneratedAudio;
type FreeAudioFn = unsafe extern "C" fn(*const GeneratedAudio);

struct Engine {
    _lib: libloading::Library,
    tts: *const c_void,
    generate: GenerateFn,
    free_audio: FreeAudioFn,
    destroy: DestroyFn,
    sample_rate: u32,
}

// The engine is only ever used from the synthesis thread.
unsafe impl Send for Engine {}

impl Drop for Engine {
    fn drop(&mut self) {
        unsafe { (self.destroy)(self.tts) }
    }
}

/// A voice directory: `<name>.onnx`, `tokens.txt`, `espeak-ng-data/`.
#[derive(Debug, Clone)]
pub struct VoiceDir {
    pub name: String,
    pub model: PathBuf,
    pub tokens: PathBuf,
    pub data: PathBuf,
}

fn lib_name() -> &'static str {
    if cfg!(windows) {
        "sherpa-onnx-c-api.dll"
    } else if cfg!(target_os = "macos") {
        "libsherpa-onnx-c-api.dylib"
    } else {
        "libsherpa-onnx-c-api.so"
    }
}

/// Where the bundled engine lives: `SPEECHYAAP_VOICE_DIR`, next to the executable,
/// or in the macOS app bundle's Resources folder.
pub fn voice_root() -> Option<PathBuf> {
    let mut cands = vec![];
    if let Some(d) = std::env::var_os("SPEECHYAAP_VOICE_DIR").or_else(|| std::env::var_os("LUMEN_VOICE_DIR")) {
        cands.push(PathBuf::from(d));
    }
    if let Some(exe_dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
        cands.push(exe_dir.join("voice"));
        cands.push(exe_dir.join("../Resources/voice"));
        cands.push(exe_dir.join("../share/speechyaap/voice"));
    }
    cands.into_iter().find(|d| d.join("lib").join(lib_name()).is_file())
}

/// Bundled voices plus the ones downloaded into the user's voices folder.
pub fn list_voices(root: &Path) -> Vec<VoiceDir> {
    let mut v = list_voices_in(&root.join("voices"));
    for u in list_voices_in(&crate::voices::user_voice_dir()) {
        if !v.iter().any(|b| b.name == u.name) {
            v.push(u);
        }
    }
    v
}

fn list_voices_in(dir: &Path) -> Vec<VoiceDir> {
    let mut out = vec![];
    let Ok(rd) = std::fs::read_dir(dir) else { return out };
    for e in rd.flatten() {
        let dir = e.path();
        let model = std::fs::read_dir(&dir)
            .ok()
            .and_then(|r| r.flatten().map(|f| f.path()).find(|p| p.extension().is_some_and(|x| x == "onnx")));
        if let Some(model) = model {
            let v = VoiceDir { name: e.file_name().to_string_lossy().into_owned(), model, tokens: dir.join("tokens.txt"), data: dir.join("espeak-ng-data") };
            if v.tokens.is_file() && v.data.is_dir() {
                out.push(v);
            }
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

fn cpath(p: &Path) -> CString {
    CString::new(p.to_string_lossy().into_owned()).unwrap_or_default()
}

impl Engine {
    fn load(root: &Path, voice: &VoiceDir) -> Result<Engine, String> {
        let lib_dir = root.join("lib");
        // ONNX Runtime sits next to the C API library; preload it so the
        // loader finds it without rpath/PATH changes.
        let ort = if cfg!(windows) {
            "onnxruntime.dll"
        } else if cfg!(target_os = "macos") {
            "libonnxruntime.dylib"
        } else {
            "libonnxruntime.so"
        };
        let ort_path = std::fs::read_dir(&lib_dir)
            .ok()
            .and_then(|r| r.flatten().map(|e| e.path()).find(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(ort.trim_end_matches(".dll").trim_end_matches(".dylib").trim_end_matches(".so")))));
        let _ort = ort_path.and_then(|p| unsafe { libloading::Library::new(p) }.ok());
        let lib = unsafe { libloading::Library::new(lib_dir.join(lib_name())) }.map_err(|e| format!("cannot load voice engine: {e}"))?;
        // Keep ONNX Runtime loaded for the process lifetime.
        std::mem::forget(_ort);
        unsafe {
            let create: CreateFn = *lib.get(b"SherpaOnnxCreateOfflineTts\0").map_err(|e| e.to_string())?;
            let destroy: DestroyFn = *lib.get(b"SherpaOnnxDestroyOfflineTts\0").map_err(|e| e.to_string())?;
            let sr: SampleRateFn = *lib.get(b"SherpaOnnxOfflineTtsSampleRate\0").map_err(|e| e.to_string())?;
            let generate: GenerateFn = *lib.get(b"SherpaOnnxOfflineTtsGenerateWithCallbackWithArg\0").map_err(|e| e.to_string())?;
            let free_audio: FreeAudioFn = *lib.get(b"SherpaOnnxDestroyOfflineTtsGeneratedAudio\0").map_err(|e| e.to_string())?;
            let (model, tokens, data) = (cpath(&voice.model), cpath(&voice.tokens), cpath(&voice.data));
            let provider = CString::new("cpu").unwrap();
            // All-zero is the documented "unset" value for every field.
            let mut cfg: TtsConfig = std::mem::zeroed();
            cfg.model.vits = VitsConfig { model: model.as_ptr(), tokens: tokens.as_ptr(), data_dir: data.as_ptr(), noise_scale: 0.667, noise_scale_w: 0.8, length_scale: 1.0, lexicon: std::ptr::null(), dict_dir: std::ptr::null() };
            let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2).clamp(1, 4);
            cfg.model.num_threads = threads as i32;
            cfg.model.provider = provider.as_ptr();
            cfg.max_num_sentences = 1;
            cfg.silence_scale = 0.2;
            let tts = create(&cfg);
            if tts.is_null() {
                return Err(format!("voice {} failed to load", voice.name));
            }
            let sample_rate = sr(tts).max(8000) as u32;
            // Warm-up: the first inference allocates ONNX Runtime arenas.
            let warm = CString::new("Ready.").unwrap();
            let audio = generate(tts, warm.as_ptr(), 0, 1.0, discard, std::ptr::null_mut());
            if !audio.is_null() {
                free_audio(audio);
            }
            Ok(Engine { _lib: lib, tts, generate, free_audio, destroy, sample_rate })
        }
    }
}

/// Synthesize without an audio device (tests, `speechyaap --say-to-wav`).
pub fn render(text: &str) -> Result<(Vec<f32>, u32), String> {
    render_with(text, "lessac")
}

/// Synthesize with the first installed voice whose name contains `voice`
/// (a name, or a language prefix such as "ur_").
pub fn render_with(text: &str, voice: &str) -> Result<(Vec<f32>, u32), String> {
    let root = voice_root().ok_or("no bundled neural voice")?;
    let voice = list_voices(&root).into_iter().find(|v| v.name.contains(voice)).ok_or_else(|| format!("no voice matching {voice}"))?;
    let engine = Engine::load(&root, &voice)?;
    let player = Arc::new(Player::detached());
    let gen = Arc::new(AtomicU64::new(0));
    for chunk in chunks(text) {
        let st = CbState { player: player.clone(), gen: gen.clone(), my_gen: 0, volume: 1.0, collect: None, silent: false };
        let c = CString::new(chunk).map_err(|e| e.to_string())?;
        unsafe {
            let a = (engine.generate)(engine.tts, c.as_ptr(), 0, 1.0, on_audio, &st as *const CbState as *mut c_void);
            if !a.is_null() {
                (engine.free_audio)(a);
            }
        }
    }
    Ok((player.take(), engine.sample_rate))
}

/// Split into short chunks at sentence and clause boundaries so the first
/// audio arrives quickly and cancellation is never stuck behind a long
/// paragraph.
pub fn chunks(text: &str) -> Vec<String> {
    const SOFT: usize = 120;
    // The first chunk decides how soon speech starts: keep it short.
    const FIRST: usize = 48;
    const HARD_MAX: usize = 200;
    let mut out: Vec<String> = vec![];
    let mut cur = String::new();
    let mut len = 0usize;
    for c in text.chars() {
        cur.push(c);
        len += 1;
        let limit = if out.is_empty() { FIRST } else { SOFT };
        let hard_break = matches!(c, '.' | '!' | '?' | ';' | '\n' | '。' | '！' | '？' | '；') && len > 1;
        // Commas end a chunk too: announcements are comma-joined parts
        // ("Remember me, check box, not checked"), and the first part then
        // starts playing while the rest is synthesized.
        let soft_break = matches!(c, ',' | ':' | ')' | '，' | '、' | '：') && len >= 8;
        // No break char for a long stretch (CJK, URLs): split at the limit.
        if hard_break || soft_break || (c == ' ' && len > limit) || len >= HARD_MAX {
            let t = cur.trim().to_string();
            if t.chars().any(|c| c.is_alphanumeric()) {
                out.push(t);
            }
            cur.clear();
            len = 0;
        }
    }
    let t = cur.trim().to_string();
    if t.chars().any(|c| c.is_alphanumeric()) {
        out.push(t);
    }
    out
}

/// Speechyaap rate 0..=100 → model speed. 40 is natural pace, 70 is twice as
/// fast, 100 four times: screen reader users listen fast.
pub fn speed_for_rate(rate: u8) -> f32 {
    2f32.powf((rate as f32 - 40.0) / 30.0)
}

struct Job {
    text: String,
    gen: u64,
}

/// Microseconds from the last `speak` to its first audio sample (benchmarks).
pub static FIRST_AUDIO_US: AtomicU64 = AtomicU64::new(0);
static SPOKE_AT: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

struct CbState {
    player: Arc<Player>,
    gen: Arc<AtomicU64>,
    my_gen: u64,
    volume: f32,
    /// Raw samples of a short phrase, kept for the phrase cache.
    collect: Option<std::cell::RefCell<Vec<f32>>>,
    /// Render only (cache warm-up): do not play.
    silent: bool,
}

unsafe extern "C" fn discard(_: *const f32, _: i32, _: *mut c_void) -> i32 {
    1
}

unsafe extern "C" fn on_audio(samples: *const f32, n: i32, arg: *mut c_void) -> i32 {
    let st = &*(arg as *const CbState);
    if st.gen.load(Ordering::SeqCst) != st.my_gen {
        return 0;
    }
    if n > 0 && !samples.is_null() {
        let s = std::slice::from_raw_parts(samples, n as usize);
        if let Some(c) = &st.collect {
            c.borrow_mut().extend_from_slice(s);
        }
        if st.silent {
            return 1;
        }
        if !st.player.push_if(s, st.volume, || st.gen.load(Ordering::SeqCst) == st.my_gen) {
            return 0;
        }
        if let Some(t) = SPOKE_AT.lock().unwrap_or_else(|p| p.into_inner()).take() {
            FIRST_AUDIO_US.store(t.elapsed().as_micros() as u64, Ordering::Relaxed);
        }
    }
    1
}

/// Rendered audio of short phrases (typed letters, role names, "blank"):
/// replaying them skips the model entirely, so typing echo and repeated
/// navigation speak with no synthesis delay.
struct PhraseCache {
    map: std::collections::HashMap<(String, u32), Arc<Vec<i16>>>,
    order: std::collections::VecDeque<(String, u32)>,
}

const CACHE_MAX_CHARS: usize = 24;
const CACHE_ENTRIES: usize = 300;

impl PhraseCache {
    fn new() -> Self {
        PhraseCache { map: Default::default(), order: Default::default() }
    }
    fn get(&self, text: &str, speed: f32) -> Option<Arc<Vec<i16>>> {
        self.map.get(&(text.to_string(), speed.to_bits())).cloned()
    }
    fn put(&mut self, text: &str, speed: f32, audio: Vec<f32>) {
        let k = (text.to_string(), speed.to_bits());
        if self.map.contains_key(&k) || audio.is_empty() {
            return;
        }
        if self.order.len() >= CACHE_ENTRIES {
            if let Some(old) = self.order.pop_front() {
                self.map.remove(&old);
            }
        }
        self.order.push_back(k.clone());
        // 16-bit samples: half the memory, inaudible difference for speech.
        self.map.insert(k, Arc::new(audio.iter().map(|x| (x.clamp(-1.0, 1.0) * 32767.0) as i16).collect()));
    }
    fn clear(&mut self) {
        self.map.clear();
        self.order.clear();
    }
}

/// Phrases worth having ready before the user needs them.
const WARM: &[&str] = &[
    "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o", "p", "q", "r", "s", "t", "u", "v", "w", "x", "y", "z",
    "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "space", "blank", "button", "link", "edit", "check box", "checked", "not checked",
    "heading", "list", "menu item", "selected", "not selected", "expanded", "collapsed", "dialog", "window", "tab", "combo box",
    "radio button", "graphic", "out of list", "out of table", "back space", "enter", "tab", "dot", "comma", "slash", "dash",
];

/// Synthesize one chunk, from the cache when possible. Returns false when
/// the job was cancelled.
#[allow(clippy::too_many_arguments)]
fn synth_chunk(engine: &Engine, cache: &mut PhraseCache, chunk: &str, speed: f32, player: &Arc<Player>, gen: &Arc<AtomicU64>, my_gen: u64, volume: f32, silent: bool) {
    let short = chunk.chars().count() <= CACHE_MAX_CHARS;
    if let Some(a) = short.then(|| cache.get(chunk, speed)).flatten() {
        if !silent && gen.load(Ordering::SeqCst) == my_gen {
            let f: Vec<f32> = a.iter().map(|x| *x as f32 / 32767.0).collect();
            if player.push_if(&f, volume, || gen.load(Ordering::SeqCst) == my_gen) {
                if let Some(t) = SPOKE_AT.lock().unwrap_or_else(|p| p.into_inner()).take() {
                    FIRST_AUDIO_US.store(t.elapsed().as_micros() as u64, Ordering::Relaxed);
                }
            }
        }
        return;
    }
    let st = CbState { player: player.clone(), gen: gen.clone(), my_gen, volume, collect: short.then(|| std::cell::RefCell::new(vec![])), silent };
    let Ok(c) = CString::new(chunk) else { return };
    unsafe {
        let audio = (engine.generate)(engine.tts, c.as_ptr(), 0, speed, on_audio, &st as *const CbState as *mut c_void);
        if !audio.is_null() {
            (engine.free_audio)(audio);
        }
    }
    // Only a complete rendering may be cached.
    if gen.load(Ordering::SeqCst) == my_gen || silent {
        if let Some(c) = st.collect {
            cache.put(chunk, speed, c.into_inner());
        }
    }
}

pub struct NeuralSynth {
    tx: Sender<Job>,
    gen: Arc<AtomicU64>,
    pending: Arc<AtomicUsize>,
    player: Arc<Player>,
    rate: Arc<AtomicU32>,
    volume: Arc<AtomicU32>,
    voice: String,
    voices: Vec<VoiceDir>,
    root: PathBuf,
    reload: Option<Sender<VoiceDir>>,
    /// Milliseconds since `epoch` when the engine started synthesizing the
    /// current chunk; 0 when idle. A chunk that takes many seconds means the
    /// engine is hung.
    busy_since: Arc<AtomicU64>,
    epoch: std::time::Instant,
}

/// Longest a single chunk may take before the engine is considered hung.
const HUNG_MS: u64 = 8000;

impl NeuralSynth {
    /// A neural voice for `lang` ("fr", "ur"), if one is installed.
    pub fn for_language(lang: &str) -> Result<NeuralSynth, String> {
        let root = voice_root().ok_or("no bundled neural voice")?;
        let v = list_voices(&root).into_iter().find(|v| crate::voices::lang_of(&v.name) == lang).ok_or_else(|| format!("no {lang} voice installed"))?;
        NeuralSynth::new(&v.name)
    }

    pub fn new(preferred: &str) -> Result<NeuralSynth, String> {
        let root = voice_root().ok_or("no bundled neural voice")?;
        let voices = list_voices(&root);
        let voice = voices
            .iter()
            .find(|v| !preferred.is_empty() && v.name.eq_ignore_ascii_case(preferred))
            .or_else(|| voices.iter().find(|v| v.name.contains("lessac")))
            .or(voices.first())
            .cloned()
            .ok_or("no voices installed")?;
        let player = Arc::new(Player::new()?);
        let (tx, rx) = mpsc::channel::<Job>();
        let (reload_tx, reload_rx) = mpsc::channel::<VoiceDir>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<u32, String>>();
        let gen = Arc::new(AtomicU64::new(0));
        let pending = Arc::new(AtomicUsize::new(0));
        let rate = Arc::new(AtomicU32::new(50));
        let volume = Arc::new(AtomicU32::new(100));
        let busy_since = Arc::new(AtomicU64::new(0));
        let epoch = std::time::Instant::now();
        {
            let (root, voice, player, gen, pending, rate, volume) = (root.clone(), voice.clone(), player.clone(), gen.clone(), pending.clone(), rate.clone(), volume.clone());
            let busy = busy_since.clone();
            std::thread::Builder::new()
                .name("neural-tts".into())
                .spawn(move || {
                    let mut engine = match Engine::load(&root, &voice) {
                        Ok(e) => {
                            let _ = ready_tx.send(Ok(e.sample_rate));
                            e
                        }
                        Err(e) => {
                            let _ = ready_tx.send(Err(e));
                            return;
                        }
                    };
                    player.set_source_rate(engine.sample_rate);
                    let mut cache = PhraseCache::new();
                    let mut warm = WARM.iter();
                    let mut warm_speed = speed_for_rate(rate.load(Ordering::Relaxed) as u8);
                    loop {
                        // Warm the phrase cache only while nobody is waiting.
                        let job = match rx.try_recv() {
                            Ok(j) => j,
                            Err(mpsc::TryRecvError::Disconnected) => return,
                            Err(mpsc::TryRecvError::Empty) => {
                                let speed = speed_for_rate(rate.load(Ordering::Relaxed) as u8);
                                if speed.to_bits() != warm_speed.to_bits() {
                                    warm_speed = speed;
                                    warm = WARM.iter();
                                }
                                if let Some(w) = warm.next() {
                                    synth_chunk(&engine, &mut cache, w, speed, &player, &gen, 0, 1.0, true);
                                    continue;
                                }
                                match rx.recv() {
                                    Ok(j) => j,
                                    Err(_) => return,
                                }
                            }
                        };
                        if let Ok(v) = reload_rx.try_recv() {
                            match Engine::load(&root, &v) {
                                Ok(e) => {
                                    engine = e;
                                    player.set_source_rate(engine.sample_rate);
                                    cache.clear();
                                    warm = WARM.iter();
                                }
                                Err(e) => log::warn!("{e}"),
                            }
                        }
                        for chunk in chunks(&job.text) {
                            if gen.load(Ordering::SeqCst) != job.gen {
                                break;
                            }
                            let volume = volume.load(Ordering::Relaxed) as f32 / 100.0;
                            let speed = speed_for_rate(rate.load(Ordering::Relaxed) as u8);
                            busy.store(epoch.elapsed().as_millis() as u64 + 1, Ordering::SeqCst);
                            synth_chunk(&engine, &mut cache, &chunk, speed, &player, &gen, job.gen, volume, false);
                            busy.store(0, Ordering::SeqCst);
                        }
                        pending.fetch_sub(1, Ordering::SeqCst);
                    }
                })
                .map_err(|e| e.to_string())?;
        }
        ready_rx.recv().map_err(|_| "voice engine thread died".to_string())??;
        Ok(NeuralSynth { tx, gen, pending, player, rate, volume, voice: voice.name, voices, root, reload: Some(reload_tx), busy_since, epoch })
    }
}

impl Synth for NeuralSynth {
    fn name(&self) -> &str {
        "neural"
    }
    fn speak(&mut self, text: &str) {
        // A dead or hung engine thread would make every later utterance
        // silent: start a fresh engine instead.
        let since = self.busy_since.load(Ordering::SeqCst);
        let hung = since != 0 && (self.epoch.elapsed().as_millis() as u64).saturating_sub(since) > HUNG_MS;
        let mut job = Some(Job { text: text.to_string(), gen: self.gen.load(Ordering::SeqCst) });
        if !hung {
            self.pending.fetch_add(1, Ordering::SeqCst);
            match self.tx.send(job.take().unwrap()) {
                Ok(()) => {}
                Err(e) => {
                    self.pending.fetch_sub(1, Ordering::SeqCst);
                    job = Some(e.0);
                }
            }
        }
        if let Some(job) = job {
            log::warn!("neural voice engine {}; restarting it", if hung { "hung" } else { "stopped" });
            self.player.clear();
            match NeuralSynth::new(&self.voice) {
                Ok(fresh) => {
                    fresh.rate.store(self.rate.load(Ordering::Relaxed), Ordering::Relaxed);
                    fresh.volume.store(self.volume.load(Ordering::Relaxed), Ordering::Relaxed);
                    *self = fresh;
                    self.pending.fetch_add(1, Ordering::SeqCst);
                    if self.tx.send(Job { text: job.text, gen: self.gen.load(Ordering::SeqCst) }).is_err() {
                        self.pending.fetch_sub(1, Ordering::SeqCst);
                    }
                }
                Err(e) => log::error!("neural voice could not restart: {e}"),
            }
        }
        *SPOKE_AT.lock().unwrap_or_else(|p| p.into_inner()) = Some(std::time::Instant::now());
    }
    fn cancel(&mut self) {
        self.gen.fetch_add(1, Ordering::SeqCst);
        self.player.clear();
    }
    fn is_speaking(&self) -> bool {
        self.pending.load(Ordering::SeqCst) > 0 || self.player.busy()
    }
    fn voices(&self) -> Vec<VoiceInfo> {
        self.voices.iter().map(|v| VoiceInfo { id: v.name.clone(), name: pretty(&v.name), language: v.name.split('-').next().unwrap_or("en").replace('_', "-") }).collect()
    }
    fn set_voice(&mut self, id: &str) -> bool {
        let Some(v) = self.voices.iter().find(|v| v.name.eq_ignore_ascii_case(id)).cloned() else { return false };
        if v.name == self.voice {
            return true;
        }
        self.voice = v.name.clone();
        if let Some(r) = &self.reload {
            let _ = r.send(v);
        }
        let _ = &self.root;
        true
    }
    fn voice(&self) -> String {
        self.voice.clone()
    }
    fn set_rate(&mut self, rate: u8) {
        self.rate.store(rate.min(100) as u32, Ordering::Relaxed);
    }
    fn set_volume(&mut self, v: u8) {
        self.volume.store(v.min(100) as u32, Ordering::Relaxed);
    }
    fn pause(&mut self, paused: bool) {
        self.player.pause(paused);
    }
}

/// "en_US-lessac-medium" → "Lessac (English US)".
pub fn pretty(id: &str) -> String {
    let mut parts = id.split('-');
    let lang = parts.next().unwrap_or("");
    let name = parts.next().unwrap_or(id);
    let mut n = name.replace('_', " ");
    if let Some(f) = n.get_mut(0..1) {
        f.make_ascii_uppercase();
    }
    let lang = match lang {
        "en_US" => "English US",
        "en_GB" => "English UK",
        l => l,
    };
    format!("{n} ({lang})")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chunking_without_breaks() {
        let t = std::time::Instant::now();
        let c = chunks(&"a".repeat(20_000));
        assert!(t.elapsed() < std::time::Duration::from_secs(1));
        assert!(c.len() >= 100 && c.iter().all(|c| c.chars().count() <= 200));
        let c = chunks("今天天气很好。我们去公园玩");
        assert_eq!(c, vec!["今天天气很好。", "我们去公园玩"]);
    }

    #[test]
    fn chunking() {
        let c = chunks("Hello there. This is a test, with a clause! And more?");
        assert_eq!(c, vec!["Hello there.", "This is a test,", "with a clause!", "And more?"]);
        assert_eq!(chunks("OK, button"), vec!["OK, button"]);
        assert!(chunks("...").is_empty());
        let long = "word ".repeat(100);
        assert!(chunks(&long).iter().all(|c| c.chars().count() <= 130));
        assert_eq!(pretty("en_US-lessac-medium"), "Lessac (English US)");
        assert!((speed_for_rate(40) - 1.0).abs() < 1e-6);
        assert!((speed_for_rate(70) - 2.0).abs() < 1e-4);
    }
}
