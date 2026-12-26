//! Pitch-preserving tempo by WSOLA (waveform-similarity overlap-add).
//!
//! The equalizer processor feeds decoded frames in and pulls stretched
//! frames out; at rate 1.0 the caller bypasses this entirely. Segments
//! of [`WIN`] frames land every [`HOP`] output frames, and each landing
//! searches (±[`SEARCH`]) for the analysis offset whose continuation
//! best matches where the previous segment naturally continues. Pitch
//! and transients survive where plain resampling would shift both.

const WIN: usize = 1024;
const HOP: usize = 512;
const SEARCH: usize = 256;
const CHECK: usize = 256;

pub(crate) struct TimeStretch {
    rate: f64,
    channels: usize,
    /// Interleaved input frames not yet passed; `base` is the absolute
    /// frame index of `buf[0]`.
    buf: Vec<f32>,
    base: usize,
    /// Expected analysis start of the next segment (absolute frames).
    ana: usize,
    /// Analysis start of the segment landed last.
    prev_ana: usize,
    have_prev: bool,
    /// Overlap-add accumulator; `out_base` is the absolute frame of `out[0]`.
    out: Vec<f32>,
    norm: Vec<f32>,
    out_base: usize,
    /// Next absolute output frame to emit.
    read: usize,
    /// Absolute output frame the next segment lands on.
    synth: usize,
    hann: Vec<f32>,
}

impl TimeStretch {
    pub fn new(channels: usize) -> Self {
        let mut s = Self {
            rate: 1.0,
            channels: channels.max(1),
            buf: Vec::new(),
            base: 0,
            ana: 0,
            prev_ana: 0,
            have_prev: false,
            out: Vec::new(),
            norm: Vec::new(),
            out_base: 0,
            read: 0,
            synth: 0,
            hann: Vec::new(),
        };
        s.hann = (0..WIN)
            .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / WIN as f32).cos())
            .collect();
        s
    }

    pub fn reset(&mut self, channels: usize, rate: f64) {
        self.channels = channels.max(1);
        self.rate = if rate.is_finite() && rate > 0. { rate } else { 1. };
        self.buf.clear();
        self.base = 0;
        self.ana = 0;
        self.prev_ana = 0;
        self.have_prev = false;
        self.out.clear();
        self.norm.clear();
        self.out_base = 0;
        self.read = 0;
        self.synth = 0;
    }

    fn input_end(&self) -> usize {
        self.base + self.buf.len() / self.channels
    }

    fn at(&self, frame: usize, ch: usize) -> f32 {
        self.buf[(frame - self.base) * self.channels + ch]
    }

    pub fn push(&mut self, frame: &[f32]) {
        if frame.len() != self.channels {
            self.reset(frame.len().max(1), self.rate);
            if frame.is_empty() {
                return;
            }
        }
        self.buf.extend_from_slice(frame);
        self.produce();
    }

    fn produce(&mut self) {
        loop {
            if self.input_end() < self.ana + WIN + SEARCH {
                break;
            }
            let expected = self.ana;
            let start = if self.have_prev { self.search() } else { expected };
            if self.synth + WIN > self.out_base + self.norm.len() {
                let missing = self.synth + WIN - (self.out_base + self.norm.len());
                self.out.resize(self.out.len() + missing * self.channels, 0.);
                self.norm.resize(self.norm.len() + missing, 0.);
            }
            for i in 0..WIN {
                let w = self.hann[i];
                let slot = self.synth + i - self.out_base;
                self.norm[slot] += w;
                let src = (start + i - self.base) * self.channels;
                for c in 0..self.channels {
                    self.out[slot * self.channels + c] += self.buf[src + c] * w;
                }
            }
            self.prev_ana = start;
            self.have_prev = true;
            self.synth += HOP;
            // The analysis grid advances by the requested ratio fixedly;
            // the searched offset applies to this segment only, so the
            // search cannot drift the tempo on periodic material.
            self.ana = expected + (HOP as f64 * self.rate).round() as usize;
            if self.ana > self.base + SEARCH + WIN {
                // Keep everything the next search can still read: its
                // candidates reach back SEARCH from ana, and its
                // reference starts at prev_ana + HOP, which sits behind
                // ana - SEARCH whenever the tempo is above 1.
                let keep_from = (self.ana - SEARCH).min(self.prev_ana + HOP);
                if keep_from > self.base {
                    let drop = keep_from - self.base;
                    self.buf.drain(..drop * self.channels);
                    self.base += drop;
                }
            }
        }
    }

    /// The analysis start near the expected position whose continuation
    /// best matches where the previous segment naturally continues.
    fn search(&self) -> usize {
        let expected = self.ana as i64;
        let reference = (self.prev_ana + HOP) as i64;
        let end = self.input_end() as i64;
        let mut best = expected;
        let mut best_score = f32::NEG_INFINITY;
        let mut d = -(SEARCH as i64);
        while d <= SEARCH as i64 {
            let cand = expected + d;
            if cand >= self.base as i64
                && cand + CHECK as i64 <= end
                && reference >= self.base as i64
                && reference + CHECK as i64 <= end
            {
                let mut score = 0.0f32;
                for k in 0..CHECK as i64 {
                    score += self.at((cand + k) as usize, 0)
                        * self.at((reference + k) as usize, 0);
                }
                if score > best_score {
                    best_score = score;
                    best = cand;
                }
            }
            d += 1;
        }
        best.max(0) as usize
    }

    /// One stretched frame into `frame`; `false` while priming.
    pub fn pop(&mut self, frame: &mut [f32]) -> bool {
        if frame.len() != self.channels || self.read >= self.synth {
            return false;
        }
        let slot = self.read - self.out_base;
        let w = self.norm[slot];
        let inv = if w > 1e-4 { 1. / w } else { 0. };
        for c in 0..self.channels {
            frame[c] = self.out[slot * self.channels + c] * inv;
        }
        self.read += 1;
        if self.read > self.out_base + 8192 {
            let drop = self.read - self.out_base;
            self.out.drain(..drop * self.channels);
            self.norm.drain(..drop);
            self.out_base = self.read;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feeds a 220 Hz sine (plus a silent tail to drain the lookahead)
    /// and returns (produced output frames, zero crossings over a
    /// quarter-second window in the middle of the output).
    fn run(rate: f64) -> (usize, usize) {
        let mut st = TimeStretch::new(2);
        st.reset(2, rate);
        let (signal, tail) = (48_000usize, 16_384usize);
        let mut frame = [0f32; 2];
        let mut out_frames = 0usize;
        let mut crossings = 0usize;
        let mut prev = 0f32;
        for i in 0..signal + tail {
            let x = if i < signal {
                (std::f32::consts::TAU * 220. * i as f32 / 48_000.).sin() * 0.5
            } else {
                0.
            };
            st.push(&[x, x]);
            while st.pop(&mut frame) {
                if (8_000..20_000).contains(&out_frames)
                    && ((prev < 0. && frame[0] >= 0.) || (prev >= 0. && frame[0] < 0.))
                {
                    crossings += 1;
                }
                prev = frame[0];
                out_frames += 1;
            }
        }
        (st.synth, crossings)
    }

    #[test]
    fn tempo_keeps_pitch_and_changes_length() {
        let total = 48_000. + 16_384.;
        let (slow_frames, slow_zc) = run(0.5);
        let (fast_frames, fast_zc) = run(2.0);
        assert!(
            (slow_frames as f64 - total * 2.).abs() < 4_096.,
            "slow produced {slow_frames}"
        );
        assert!(
            (fast_frames as f64 - total * 0.5).abs() < 4_096.,
            "fast produced {fast_frames}"
        );
        // A quarter second of 220 Hz holds about 110 crossings.
        assert!((110. - slow_zc as f64).abs() < 30., "slow crossings {slow_zc}");
        assert!((110. - fast_zc as f64).abs() < 45., "fast crossings {fast_zc}");
    }
}
