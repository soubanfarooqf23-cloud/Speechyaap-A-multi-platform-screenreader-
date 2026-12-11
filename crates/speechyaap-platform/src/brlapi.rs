//! Minimal BrlAPI client (BRLTTY's network protocol), pure Rust.
//!
//! BRLTTY drives practically every braille display on Linux, Windows and
//! macOS, so one client replaces NVDA's per-vendor driver collection.

use speechyaap_core::braille::BrailleDisplay;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

const PROTOCOL_VERSION: u32 = 8;
const T_VERSION: u32 = b'v' as u32;
const T_AUTH: u32 = b'a' as u32;
const T_GETDISPLAYSIZE: u32 = b's' as u32;
const T_ENTERTTYMODE: u32 = b't' as u32;
const T_WRITE: u32 = b'w' as u32;
const T_ACK: u32 = b'A' as u32;
const T_ERROR: u32 = b'e' as u32;
const T_KEY: u32 = b'k' as u32;
const AUTH_NONE: u32 = b'N' as u32;
const AUTH_KEY: u32 = b'K' as u32;

const WF_REGION: u32 = 0x02;
const WF_TEXT: u32 = 0x04;
const WF_ATTR_OR: u32 = 0x10;
const WF_CURSOR: u32 = 0x20;
const WF_CHARSET: u32 = 0x40;

pub struct BrlApi {
    s: TcpStream,
    cells: usize,
}

fn packet(ty: u32, payload: &[u8]) -> Vec<u8> {
    let mut p = Vec::with_capacity(8 + payload.len());
    p.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    p.extend_from_slice(&ty.to_be_bytes());
    p.extend_from_slice(payload);
    p
}

impl BrlApi {
    pub fn connect(host: &str) -> Result<Self, String> {
        let addr = if host.contains(':') { host.to_string() } else { format!("{host}:4101") };
        let s = TcpStream::connect(&addr).map_err(|e| format!("BRLTTY not reachable at {addr}: {e}"))?;
        s.set_read_timeout(Some(Duration::from_secs(3))).ok();
        s.set_write_timeout(Some(Duration::from_secs(1))).ok();
        let mut b = BrlApi { s, cells: 0 };
        let (ty, _) = b.recv()?;
        if ty != T_VERSION {
            return Err("unexpected BrlAPI greeting".into());
        }
        b.send(T_VERSION, &PROTOCOL_VERSION.to_be_bytes())?;
        let (ty, body) = b.recv()?;
        if ty == T_AUTH {
            let methods: Vec<u32> = body.chunks(4).filter(|c| c.len() == 4).map(|c| u32::from_be_bytes([c[0], c[1], c[2], c[3]])).collect();
            if methods.contains(&AUTH_NONE) {
                b.send(T_AUTH, &AUTH_NONE.to_be_bytes())?;
            } else if methods.contains(&AUTH_KEY) {
                let key = std::fs::read("/etc/brlapi.key").map_err(|e| format!("BrlAPI key: {e}"))?;
                let mut p = AUTH_KEY.to_be_bytes().to_vec();
                p.extend_from_slice(&key);
                b.send(T_AUTH, &p)?;
            }
            b.expect_ack()?;
        }
        b.send(T_GETDISPLAYSIZE, &[])?;
        let (_, body) = b.recv()?;
        if body.len() >= 8 {
            let x = u32::from_be_bytes([body[0], body[1], body[2], body[3]]);
            let y = u32::from_be_bytes([body[4], body[5], body[6], body[7]]);
            b.cells = (x * y.max(1)) as usize;
        }
        // Enter tty mode on no specific tty (path mode), commands as BrlAPI keycodes.
        let mut p = 0u32.to_be_bytes().to_vec();
        p.push(0);
        b.send(T_ENTERTTYMODE, &p)?;
        b.expect_ack()?;
        Ok(b)
    }

    fn send(&mut self, ty: u32, payload: &[u8]) -> Result<(), String> {
        self.s.write_all(&packet(ty, payload)).map_err(|e| e.to_string())
    }

    fn recv(&mut self) -> Result<(u32, Vec<u8>), String> {
        let mut h = [0u8; 8];
        self.s.read_exact(&mut h).map_err(|e| e.to_string())?;
        let len = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) as usize;
        let ty = u32::from_be_bytes([h[4], h[5], h[6], h[7]]);
        let mut body = vec![0u8; len.min(1 << 16)];
        self.s.read_exact(&mut body).map_err(|e| e.to_string())?;
        Ok((ty, body))
    }

    fn expect_ack(&mut self) -> Result<(), String> {
        match self.recv()? {
            (T_ACK, _) => Ok(()),
            (T_ERROR, b) => Err(format!("BrlAPI error {b:?}")),
            (t, _) => Err(format!("unexpected BrlAPI packet {t}")),
        }
    }
}

/// Encodes a dots-only WRITE packet payload.
pub fn write_payload(cells: &[u8]) -> Vec<u8> {
    let n = cells.len() as u32;
    let mut p = vec![];
    p.extend_from_slice(&(WF_REGION | WF_TEXT | WF_ATTR_OR | WF_CURSOR | WF_CHARSET).to_be_bytes());
    p.extend_from_slice(&1u32.to_be_bytes());
    p.extend_from_slice(&n.to_be_bytes());
    let text = " ".repeat(cells.len());
    p.extend_from_slice(&(text.len() as u32).to_be_bytes());
    p.extend_from_slice(text.as_bytes());
    p.extend_from_slice(cells);
    p.extend_from_slice(&0u32.to_be_bytes()); // cursor off; dots 7-8 already mark it
    p.push(5);
    p.extend_from_slice(b"UTF-8");
    p
}

/// BrlAPI key codes (brlapi_keycodes.h): the low 32 bits hold the type in
/// bits 29-31 (0 = keysym, 1 = command), the command block in bits 16-28
/// and the argument in bits 0-15.
pub mod keys {
    pub const TYPE_MASK: u64 = 0xE000_0000;
    pub const TYPE_CMD: u64 = 0x2000_0000;
    pub const BLK_MASK: u64 = 0x1FFF_0000;
    pub const ARG_MASK: u64 = 0xFFFF;
    // Commands (block 0).
    pub const LNUP: u64 = 1;
    pub const LNDN: u64 = 2;
    pub const TOP: u64 = 9;
    pub const BOT: u64 = 10;
    pub const FWINLT: u64 = 23;
    pub const FWINRT: u64 = 24;
    pub const HOME: u64 = 29;
    // Blocks.
    pub const BLK_ROUTE: u64 = 0x01;
    pub const BLK_PASSDOTS: u64 = 0x22;
    /// Keysym block: a typed Unicode character (0x00FFFFFF unicode flag).
    pub const SYM_UNICODE: u64 = 0x0100_0000;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Key {
        ScrollBack,
        ScrollForward,
        LineUp,
        LineDown,
        Top,
        Bottom,
        Home,
        Route(usize),
        /// Dots typed on the braille keyboard (bit 0 = dot 1), space = 0.
        Dots(u8),
        Char(char),
        Other(u64),
    }

    pub fn decode(code: u64) -> Key {
        let low = code & 0xFFFF_FFFF;
        if low & TYPE_MASK == TYPE_CMD {
            let blk = (low & BLK_MASK) >> 16;
            let arg = low & ARG_MASK;
            return match (blk, arg) {
                (0, FWINLT) => Key::ScrollBack,
                (0, FWINRT) => Key::ScrollForward,
                (0, LNUP) => Key::LineUp,
                (0, LNDN) => Key::LineDown,
                (0, TOP) => Key::Top,
                (0, BOT) => Key::Bottom,
                (0, HOME) => Key::Home,
                (BLK_ROUTE, a) => Key::Route(a as usize),
                (BLK_PASSDOTS, a) => Key::Dots(a as u8),
                _ => Key::Other(code),
            };
        }
        if low & TYPE_MASK == 0 && low & SYM_UNICODE != 0 {
            if let Some(c) = char::from_u32((low & 0x00FF_FFFF) as u32) {
                return Key::Char(c);
            }
        }
        // Latin-1 keysyms are the character itself.
        if low < 0x100 {
            if let Some(c) = char::from_u32(low as u32) {
                return Key::Char(c);
            }
        }
        Key::Other(code)
    }
}

/// One packet: 8-byte header (len, type) + body. Bytes beyond the 64 KiB cap
/// are discarded so the stream stays in sync.
fn read_packet<R: Read>(r: &mut R) -> std::io::Result<(u32, Vec<u8>)> {
    let mut h = [0u8; 8];
    r.read_exact(&mut h)?;
    let len = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) as u64;
    let ty = u32::from_be_bytes([h[4], h[5], h[6], h[7]]);
    let keep = len.min(1 << 16);
    let mut body = vec![0u8; keep as usize];
    r.read_exact(&mut body)?;
    std::io::copy(&mut r.take(len - keep), &mut std::io::sink())?;
    Ok((ty, body))
}

impl BrlApi {
    /// Read display keys on a thread and hand each key code to `f`.
    pub fn spawn_key_reader(&self, f: impl Fn(u64) + Send + 'static) -> Result<(), String> {
        let mut s = self.s.try_clone().map_err(|e| e.to_string())?;
        s.set_read_timeout(None).ok();
        std::thread::Builder::new()
            .name("braille-keys".into())
            .spawn(move || loop {
                let Ok((ty, body)) = read_packet(&mut s) else { return };
                if ty == T_KEY && body.len() >= 8 {
                    let hi = u32::from_be_bytes([body[0], body[1], body[2], body[3]]) as u64;
                    let lo = u32::from_be_bytes([body[4], body[5], body[6], body[7]]) as u64;
                    f(hi << 32 | lo);
                }
            })
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

impl BrailleDisplay for BrlApi {
    fn name(&self) -> &str {
        "brlapi"
    }
    fn cell_count(&self) -> usize {
        self.cells
    }
    fn write(&mut self, cells: &[u8]) {
        let p = write_payload(cells);
        if let Err(e) = self.send(T_WRITE, &p) {
            log::warn!("braille write failed: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn oversized_packet_is_drained() {
        let mut d = Vec::new();
        d.extend_from_slice(&(70_000u32).to_be_bytes());
        d.extend_from_slice(&T_KEY.to_be_bytes());
        d.extend(std::iter::repeat_n(7u8, 70_000));
        d.extend_from_slice(&2u32.to_be_bytes());
        d.extend_from_slice(&T_ACK.to_be_bytes());
        d.extend_from_slice(&[1, 2]);
        let mut r = std::io::Cursor::new(d);
        let (ty, body) = read_packet(&mut r).unwrap();
        assert_eq!((ty, body.len()), (T_KEY, 1 << 16));
        assert_eq!(read_packet(&mut r).unwrap(), (T_ACK, vec![1, 2]));
    }

    #[test]
    fn key_decoding() {
        use keys::*;
        assert_eq!(decode(TYPE_CMD | FWINRT), Key::ScrollForward);
        assert_eq!(decode(TYPE_CMD | (BLK_ROUTE << 16) | 7), Key::Route(7));
        assert_eq!(decode(TYPE_CMD | (BLK_PASSDOTS << 16) | 0x03), Key::Dots(0x03));
        assert_eq!(decode(SYM_UNICODE | 'é' as u64), Key::Char('é'));
        assert_eq!(decode('a' as u64), Key::Char('a'));
    }

    #[test]
    fn packet_layout() {
        let p = packet(T_WRITE, &[1, 2]);
        assert_eq!(&p[..8], &[0, 0, 0, 2, 0, 0, 0, b'w']);
        let w = write_payload(&[0x01, 0x03]);
        assert_eq!(&w[..4], &(0x76u32).to_be_bytes());
        assert!(w.ends_with(b"\x05UTF-8"));
    }
}
