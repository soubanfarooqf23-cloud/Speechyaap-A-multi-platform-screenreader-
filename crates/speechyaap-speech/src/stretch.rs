//! Streaming time compression that keeps the pitch (WSOLA: waveform
//! similarity overlap-add). Lets a voice speak faster than its engine's own
//! top speed: each output frame is taken from the input a little further
//! on, at the offset whose waveform best continues the previous frame, and
//! frames are cross-faded with a Hann window.

pub struct Stretcher {
    ratio: f64,
    /// Frame length and output hop (half a frame).
    n: usize,
    hop: usize,
    /// How far (each way) to search for the best-fitting frame.
    tol: usize,
    input: Vec<f32>,
    /// Absolute index of `input[0]`.
    base: usize,
    /// Where the next frame would start with no search (absolute).
    nominal: f64,
    /// Start of the last frame used (absolute).
    prev: Option<usize>,
    ola: Vec<f32>,
    win: Vec<f32>,
}

impl Stretcher {
    /// `ratio` > 1 speaks faster (2.0 = twice as fast).
    pub fn new(sample_rate: u32, ratio: f64) -> Self {
        let n = ((sample_rate as usize) / 50).max(32) & !1; // 20 ms
        let hop = n / 2;
        let win = (0..n).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / n as f32).cos()).collect();
        Stretcher { ratio: ratio.clamp(1.0, 4.0), n, hop, tol: n / 4, input: vec![], base: 0, nominal: 0.0, prev: None, ola: vec![0.0; n], win }
    }

    pub fn ratio(&self) -> f64 {
        self.ratio
    }

    pub fn active(&self) -> bool {
        self.ratio > 1.01
    }

    /// Feed input; compressed audio is appended to `out`.
    pub fn push(&mut self, x: &[f32], out: &mut Vec<f32>) {
        if !self.active() {
            out.extend_from_slice(x);
            return;
        }
        self.input.extend_from_slice(x);
        let (n, hop, tol) = (self.n, self.hop, self.tol);
        loop {
            let end = self.base + self.input.len();
            let nominal = self.nominal.round() as usize;
            let lo = nominal.saturating_sub(tol).max(self.base);
            let hi = nominal + tol;
            if hi + n > end || self.prev.is_some_and(|p| p + hop + n > end) {
                break;
            }
            let start = match self.prev {
                None => nominal.max(self.base),
                Some(p) => {
                    // The waveform that would naturally follow the last frame.
                    let nat = p + hop - self.base;
                    let target = &self.input[nat..nat + hop];
                    let mut best = (f32::MIN, lo);
                    let mut d = lo;
                    while d <= hi {
                        let c = &self.input[d - self.base..d - self.base + hop];
                        let score: f32 = c.iter().zip(target).step_by(2).map(|(a, b)| a * b).sum();
                        if score > best.0 {
                            best = (score, d);
                        }
                        d += 1;
                    }
                    best.1
                }
            };
            let s = start - self.base;
            for i in 0..n {
                self.ola[i] += self.input[s + i] * self.win[i];
            }
            out.extend_from_slice(&self.ola[..hop]);
            self.ola.copy_within(hop.., 0);
            self.ola[n - hop..].fill(0.0);
            self.prev = Some(start);
            self.nominal += hop as f64 * self.ratio;
            // Drop input no later frame or search can reach.
            let keep = ((self.nominal as usize).saturating_sub(tol)).min(start + hop).max(self.base);
            self.input.drain(..keep - self.base);
            self.base = keep;
        }
    }

    /// End of the utterance: the rest of the audio, then ready for the next.
    pub fn finish(&mut self, out: &mut Vec<f32>) {
        if self.active() {
            match self.prev {
                // The unprocessed tail continues the last frame exactly.
                Some(p) if p + self.hop >= self.base => out.extend_from_slice(&self.input[p + self.hop - self.base..]),
                _ => out.extend_from_slice(&self.input),
            }
        }
        self.reset();
    }

    pub fn reset(&mut self) {
        self.input.clear();
        self.base = 0;
        self.nominal = 0.0;
        self.prev = None;
        self.ola.fill(0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::Stretcher;

    fn tone(n: usize) -> Vec<f32> {
        (0..n).map(|i| (i as f32 * 2.0 * std::f32::consts::PI * 200.0 / 11025.0).sin() * 0.5).collect()
    }

    #[test]
    fn compresses_by_the_ratio_in_any_chunking() {
        let x = tone(11025 * 2);
        for ratio in [1.5, 2.0, 2.5] {
            for chunk in [100, 3300, 22050] {
                let mut s = Stretcher::new(11025, ratio);
                let mut out = vec![];
                for c in x.chunks(chunk) {
                    s.push(c, &mut out);
                }
                s.finish(&mut out);
                let want = x.len() as f64 / ratio;
                let got = out.len() as f64;
                assert!((got - want).abs() / want < 0.05, "ratio {ratio} chunk {chunk}: {got} vs {want}");
                assert!(out.iter().all(|v| v.is_finite() && v.abs() <= 1.0));
            }
        }
    }

    #[test]
    fn keeps_the_pitch_and_has_no_clicks() {
        let x = tone(11025);
        let mut s = Stretcher::new(11025, 2.0);
        let mut out = vec![];
        s.push(&x, &mut out);
        s.finish(&mut out);
        // Same frequency: count zero crossings per second in the middle.
        let mid = &out[500..out.len() - 500];
        let crossings = mid.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count() as f64;
        let hz = crossings / (mid.len() as f64 / 11025.0);
        assert!((hz - 200.0).abs() < 15.0, "pitch {hz}");
        // No jumps much larger than the tone's own slope.
        let max_step = mid.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        assert!(max_step < 0.12, "click {max_step}");
    }

    #[test]
    fn ratio_one_passes_through() {
        let x = tone(1000);
        let mut s = Stretcher::new(11025, 1.0);
        let mut out = vec![];
        s.push(&x, &mut out);
        s.finish(&mut out);
        assert_eq!(out, x);
    }
}
