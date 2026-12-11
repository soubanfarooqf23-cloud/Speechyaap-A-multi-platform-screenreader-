//! Low-latency audio output for in-process synthesizers.
//!
//! One output stream stays open for the life of the process; synthesized
//! samples are appended to a queue that the device callback drains, with
//! linear resampling to the device rate. `clear` empties the queue, so a
//! cancelled utterance stops within one device buffer (a few milliseconds).

use speechyaap_core::LockExt;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Queue {
    samples: VecDeque<f32>,
    /// Fractional read position into `samples` (source-rate units).
    frac: f64,
}

/// Sound split for Speechyaap's own voice: -1 = left ear only, 0 = both,
/// 1 = right ear only. Process-wide, applied in the device callback.
pub static PAN: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

pub fn set_pan(p: i32) {
    PAN.store(p.clamp(-1, 1), Ordering::Relaxed);
}

/// Per-channel gain for the current pan (channels beyond 2 follow both).
fn channel_gain(ch: usize) -> f32 {
    match (PAN.load(Ordering::Relaxed), ch) {
        (1, 0) | (-1, 1) => 0.0,
        _ => 1.0,
    }
}

fn write_frame<T: Copy>(frame: &mut [T], v: f32, conv: impl Fn(f32) -> T) {
    for (ch, s) in frame.iter_mut().enumerate() {
        *s = conv(v * channel_gain(ch));
    }
}

pub struct Player {
    q: Arc<Mutex<Queue>>,
    source_rate: Arc<AtomicU32>,
    paused: Arc<AtomicBool>,
    playing: Arc<AtomicBool>,
    /// Milliseconds since `epoch` of the last device callback; 0 = never.
    last_cb: Arc<AtomicU64>,
    epoch: Instant,
    /// Tells the audio-out thread to exit (and drop its stream).
    stop: Arc<AtomicBool>,
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// Shared state the device callback touches.
#[derive(Clone)]
struct Shared {
    q: Arc<Mutex<Queue>>,
    source_rate: Arc<AtomicU32>,
    paused: Arc<AtomicBool>,
    playing: Arc<AtomicBool>,
    last_cb: Arc<AtomicU64>,
    failed: Arc<AtomicBool>,
    epoch: Instant,
}

impl Player {
    pub fn new() -> Result<Player, String> {
        let epoch = Instant::now();
        let sh = Shared {
            q: Arc::new(Mutex::new(Queue::default())),
            source_rate: Arc::new(AtomicU32::new(22050)),
            paused: Arc::new(AtomicBool::new(false)),
            playing: Arc::new(AtomicBool::new(false)),
            last_cb: Arc::new(AtomicU64::new(0)),
            failed: Arc::new(AtomicBool::new(false)),
            epoch,
        };
        let stop = Arc::new(AtomicBool::new(false));
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        {
            let sh = sh.clone();
            let stop = stop.clone();
            // cpal streams are not Send on every platform; own it on a thread.
            // The thread is also the watchdog: a stream whose device went away
            // (headphones unplugged, Bluetooth dropped, sleep, default device
            // changed) stops calling back, and without a rebuild speech would
            // stay silent forever while the queue waits for it to drain.
            std::thread::Builder::new()
                .name("audio-out".into())
                .spawn(move || {
                    let mut stream = match open_stream(sh.clone()) {
                        Ok(s) => {
                            let _ = ready_tx.send(Ok(()));
                            Some(s)
                        }
                        Err(e) => {
                            let _ = ready_tx.send(Err(e));
                            return;
                        }
                    };
                    let mut device = default_device_name();
                    let mut last_check = Instant::now();
                    while !stop.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(100));
                        let now_ms = sh.epoch.elapsed().as_millis() as u64;
                        let stalled = sh.playing.load(Ordering::SeqCst)
                            && !sh.paused.load(Ordering::Relaxed)
                            && now_ms.saturating_sub(sh.last_cb.load(Ordering::Relaxed)) > 400;
                        let mut changed = false;
                        if last_check.elapsed() > Duration::from_secs(2) {
                            last_check = Instant::now();
                            let d = default_device_name();
                            changed = d != device;
                            device = d;
                        }
                        if stalled || changed || sh.failed.swap(false, Ordering::SeqCst) || stream.is_none() {
                            log::warn!("audio: reopening output (stalled={stalled}, device changed={changed})");
                            drop(stream.take());
                            match open_stream(sh.clone()) {
                                Ok(s) => stream = Some(s),
                                Err(e) => {
                                    log::warn!("audio: reopen failed: {e}");
                                    // Nothing can play: drop the audio so the
                                    // speech queue is not stuck waiting on it.
                                    let mut q = sh.q.lock_ok();
                                    q.samples.clear();
                                    sh.playing.store(false, Ordering::SeqCst);
                                    std::thread::sleep(Duration::from_millis(400));
                                }
                            }
                            sh.last_cb.store(sh.epoch.elapsed().as_millis() as u64, Ordering::Relaxed);
                        }
                    }
                })
                .map_err(|e| e.to_string())?;
        }
        ready_rx.recv().map_err(|_| "audio thread died".to_string())??;
        Ok(Player { q: sh.q, source_rate: sh.source_rate, paused: sh.paused, playing: sh.playing, last_cb: sh.last_cb, epoch, stop })
    }

    /// A player with no device: samples just accumulate (rendering to file).
    pub fn detached() -> Player {
        Player {
            q: Default::default(),
            source_rate: Arc::new(AtomicU32::new(22050)),
            paused: Default::default(),
            playing: Default::default(),
            last_cb: Default::default(),
            epoch: Instant::now(),
            stop: Default::default(),
        }
    }

    pub fn take(&self) -> Vec<f32> {
        let mut q = self.q.lock_ok();
        self.playing.store(false, Ordering::SeqCst);
        q.samples.drain(..).collect()
    }

    pub fn set_source_rate(&self, hz: u32) {
        self.source_rate.store(hz, Ordering::Relaxed);
    }

    pub fn push(&self, s: &[f32], volume: f32) {
        let mut q = self.q.lock_ok();
        if !self.playing.load(Ordering::SeqCst) {
            // Start the stall clock from the first sample, not the last
            // callback of a previous utterance.
            self.last_cb.store(self.epoch.elapsed().as_millis() as u64, Ordering::Relaxed);
        }
        q.samples.extend(s.iter().map(|x| (x * volume).clamp(-1.0, 1.0)));
        self.playing.store(true, Ordering::SeqCst);
    }

    pub fn clear(&self) {
        let mut q = self.q.lock_ok();
        q.samples.clear();
        q.frac = 0.0;
        self.playing.store(false, Ordering::SeqCst);
    }

    pub fn busy(&self) -> bool {
        self.playing.load(Ordering::SeqCst)
    }

    pub fn pause(&self, p: bool) {
        self.paused.store(p, Ordering::SeqCst);
    }
}

fn default_device_name() -> String {
    cpal::default_host().default_output_device().and_then(|d| d.id().ok()).map(|i| format!("{i:?}")).unwrap_or_default()
}

fn open_stream(sh: Shared) -> Result<cpal::Stream, String> {
    let host = cpal::default_host();
    let dev = host.default_output_device().ok_or("no audio output device")?;
    let cfg = dev.default_output_config().map_err(|e| e.to_string())?;
    let channels = cfg.channels() as usize;
    let out_rate = cfg.sample_rate() as f64;
    let mut sc: cpal::StreamConfig = cfg.config();
    // Small buffers keep cancel and start latency low.
    sc.buffer_size = match cfg.buffer_size() {
        cpal::SupportedBufferSize::Range { min, max } => cpal::BufferSize::Fixed(512u32.clamp(*min, *max)),
        cpal::SupportedBufferSize::Unknown => cpal::BufferSize::Default,
    };
    let Shared { q, source_rate, paused, playing, last_cb, failed, epoch } = sh;
    let fill = move |out: &mut dyn FnMut(usize, f32), frames: usize| {
        last_cb.store(epoch.elapsed().as_millis() as u64, Ordering::Relaxed);
        // Never block the real-time thread: if the producer holds the lock,
        // play one buffer of silence instead.
        let Ok(mut q) = q.try_lock() else {
            for f in 0..frames {
                out(f, 0.0);
            }
            return;
        };
        let step = source_rate.load(Ordering::Relaxed) as f64 / out_rate;
        let is_paused = paused.load(Ordering::Relaxed);
        for f in 0..frames {
            let v = if is_paused || q.samples.len() < 2 {
                if q.samples.len() == 1 && !is_paused {
                    q.samples.clear();
                }
                0.0
            } else {
                let a = q.samples[0];
                let b = q.samples[1];
                let v = a + (b - a) * q.frac as f32;
                q.frac += step;
                while q.frac >= 1.0 && !q.samples.is_empty() {
                    q.frac -= 1.0;
                    q.samples.pop_front();
                }
                v
            };
            out(f, v);
        }
        if q.samples.is_empty() {
            playing.store(false, Ordering::SeqCst);
        }
    };
    let err = move |e| {
        log::warn!("audio: {e}");
        failed.store(true, Ordering::SeqCst);
    };
    let stream = match cfg.sample_format() {
        cpal::SampleFormat::F32 => dev.build_output_stream(
            sc,
            move |data: &mut [f32], _| {
                let frames = data.len() / channels;
                fill(&mut |f, v| write_frame(&mut data[f * channels..(f + 1) * channels], v, |x| x), frames);
            },
            err,
            None,
        ),
        cpal::SampleFormat::I16 => dev.build_output_stream(
            sc,
            move |data: &mut [i16], _| {
                let frames = data.len() / channels;
                fill(&mut |f, v| write_frame(&mut data[f * channels..(f + 1) * channels], v, |x| (x * i16::MAX as f32) as i16), frames);
            },
            err,
            None,
        ),
        other => return Err(format!("unsupported audio sample format {other:?}")),
    }
    .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_signals_audio_thread_to_stop() {
        let p = Player::detached();
        let stop = p.stop.clone();
        assert!(!stop.load(Ordering::SeqCst));
        drop(p);
        assert!(stop.load(Ordering::SeqCst));
    }
}
