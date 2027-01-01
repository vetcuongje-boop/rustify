//! Gain staging and the filter bank shared by buffered and streaming output.
use crate::spectrum::Tap;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

pub const EQ_BANDS: usize = 6;
pub const EQ_FREQUENCIES: [f32; EQ_BANDS] = [60., 150., 400., 1000., 2400., 15000.];
pub const EQ_MAX_DB: f32 = 6.;
pub const PRO_FREQ: [f32; 12] = [
    30., 60., 95., 150., 250., 400., 630., 1000., 2400., 4800., 8000., 15000.,
];
pub const BASIC: [usize; 6] = [1, 3, 5, 7, 8, 11];
const Q: f64 = 1.15;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EqEffect {
    #[default]
    None,
    Underwater,
    UnderwaterWave,
    LoFi,
    Telephone,
    Echo,
    Chorus,
    Reverb,
    EightD,
    Surround,
    Transparency,
    Robot,
    Vinyl,
    Wide,
    Phaser,
    Distortion,
    Tremolo,
}

impl EqEffect {
    /// Stable order used by the UI and persisted settings.
    pub const ALL: [EqEffect; 17] = [
        EqEffect::None,
        EqEffect::Underwater,
        EqEffect::UnderwaterWave,
        EqEffect::LoFi,
        EqEffect::Telephone,
        EqEffect::Echo,
        EqEffect::Chorus,
        EqEffect::Reverb,
        EqEffect::EightD,
        EqEffect::Surround,
        EqEffect::Transparency,
        EqEffect::Robot,
        EqEffect::Vinyl,
        EqEffect::Wide,
        EqEffect::Phaser,
        EqEffect::Distortion,
        EqEffect::Tremolo,
    ];
    pub fn from_index(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or(EqEffect::None)
    }
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|e| *e == self).unwrap_or(0)
    }
    pub fn label(self) -> &'static str {
        match self {
            EqEffect::None => "None",
            EqEffect::Underwater => "Underwater",
            EqEffect::UnderwaterWave => "Underwater Wave",
            EqEffect::LoFi => "Lo-Fi",
            EqEffect::Telephone => "Telephone",
            EqEffect::Echo => "Echo",
            EqEffect::Chorus => "Chorus",
            EqEffect::Reverb => "Reverb",
            EqEffect::EightD => "8D",
            EqEffect::Surround => "Surround",
            EqEffect::Transparency => "Transparency",
            EqEffect::Robot => "Robot",
            EqEffect::Vinyl => "Vinyl",
            EqEffect::Wide => "Wide",
            EqEffect::Phaser => "Phaser",
            EqEffect::Distortion => "Distortion",
            EqEffect::Tremolo => "Tremolo",
        }
    }
    /// The three knob ranges of the effect: (label key, min, max, default).
    /// A stored 0 means the knob has not been touched yet.
    pub fn knobs(self) -> [(&'static str, f32, f32, f32); 3] {
        match self {
            EqEffect::None => [("Depth", 0.02, 1., 0.5), ("Rate", 0.02, 1., 0.5), ("Mix", 0.02, 1., 0.5)],
            EqEffect::Underwater => [("Cutoff", 250., 1600., 480.), ("Resonance", 0.5, 2., WATER_Q1), ("Swell", 0.02, 1., 0.02)],
            EqEffect::UnderwaterWave => [("Cutoff", 300., 1800., 560.), ("Depth", 0.02, 0.6, WATER_DEPTH), ("Rate", 0.05, 0.8, 0.27)],
            EqEffect::LoFi => [("Grit", 0.02, 1., 0.36), ("Tone", 1800., 9000., 3400.), ("Rate", 0.5, 4., 1.)],
            EqEffect::Telephone => [("Low cut", 180., 700., 320.), ("High cut", 1600., 6000., 3200.), ("Drive", 1., 4., 1.7)],
            EqEffect::Echo => [("Time", 60., 600., 240.), ("Feedback", 0.02, 0.65, 0.32), ("Mix", 0.1, 1., 0.7)],
            EqEffect::Chorus => [("Rate", 0.1, 2.5, CHORUS_LFO_HZ as f32), ("Depth", 1., 18., 10.), ("Feedback", 0.02, 0.6, 0.1)],
            EqEffect::Reverb => [("Size", 0.5, 2., 1.), ("Decay", 0.3, 0.92, 0.72), ("Damping", 0.02, 1., 0.3)],
            EqEffect::EightD => [("Speed", 0.04, 0.5, 0.12), ("Depth", 0.02, 1., 0.8), ("Trail", 0.02, 0.4, 0.12)],
            EqEffect::Surround => [("Width", 0.02, 1., 0.6), ("Room", 0.02, 1., 0.5), ("Centre", 0.02, 1., 0.5)],
            EqEffect::Transparency => [("Air", 0.2, 8., 4.), ("Clarity", 0.2, 6., 2.5), ("Body", 0.5, 9.5, 5.)],
            EqEffect::Robot => [("Frequency", 25., 160., 55.), ("Depth", 0.1, 1., 0.85), ("Mix", 0.02, 0.6, 0.15)],
            EqEffect::Vinyl => [("Wow", 0.02, 1., 0.4), ("Tone", 2500., 9000., 5500.), ("Crackle", 0.02, 1., 0.25)],
            EqEffect::Wide => [("Width", 0.02, 1., 0.55), ("Bass cut", 80., 400., 150.), ("Side tone", 2000., 12000., 6000.)],
            EqEffect::Phaser => [("Rate", 0.05, 2., 0.4), ("Sweep", 200., 4000., 1200.), ("Depth", 0.02, 1., 0.7)],
            EqEffect::Distortion => [("Drive", 1., 30., 6.), ("Tone", 1000., 12000., 5000.), ("Mix", 0.1, 1., 0.8)],
            EqEffect::Tremolo => [("Rate", 0.5, 12., 5.), ("Depth", 0.02, 1., 0.5), ("Stereo", 0.02, 1., 0.3)],
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EqConfig {
    pub enabled: bool,
    pub gains: [f32; 12],
    /// None enables automatic headroom. Some(0) leaves the level unchanged.
    pub preamp: Option<f32>,
    /// Effects chained in order, at most six; sanitizing drops
    /// Nones and duplicates.
    pub chain: [EqEffect; 6],
    pub chain_len: u8,
    /// Knob values per chain entry, inside each effect's ranges.
    pub fxs: [[f32; 3]; 6],
}

fn finite(v: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        0.
    }
}

impl EqConfig {
    pub fn basic(enabled: bool, gains: [f32; 6]) -> Self {
        let mut cfg = Self {
            enabled,
            preamp: Some(0.),
            ..Default::default()
        };
        for (i, g) in BASIC.into_iter().zip(gains) {
            cfg.gains[i] = g;
        }
        cfg
    }
    fn sanitized(mut self) -> Self {
        self.gains = self.gains.map(|v| finite(v).clamp(-EQ_MAX_DB, EQ_MAX_DB));
        self.preamp = self.preamp.map(|v| finite(v).clamp(-18., 6.));
        let mut chain = [EqEffect::None; 6];
        let mut fxs = [[0.; 3]; 6];
        let mut len = 0usize;
        for i in 0..(self.chain_len.min(6) as usize) {
            let e = self.chain[i];
            if e == EqEffect::None || chain[..len].contains(&e) {
                continue;
            }
            chain[len] = e;
            let knobs = e.knobs();
            for k in 0..3 {
                let (_, min, max, dflt) = knobs[k];
                let v = self.fxs[i][k];
                fxs[len][k] = if v.is_finite() && v != 0. { v.clamp(min, max) } else { dflt };
            }
            len += 1;
        }
        self.chain = chain;
        self.fxs = fxs;
        self.chain_len = len as u8;
        self
    }
    // Squared magnitude of the same cascade used for playback. Compute off
    // the audio thread, including overlap and frequency warping near Nyquist.
    pub fn preamp_db(&self, fs: f32) -> f32 {
        let cfg = self.sanitized();
        if let Some(db) = cfg.preamp {
            return db;
        }
        if !cfg.gains.iter().any(|g| *g > 0.) {
            return 0.;
        }
        let response = self.response(fs);
        let fs = fs.max(1000.) as f64;
        let mut peak = 1f64;
        let step = (fs * 0.49 / 15.).powf(1. / 512.);
        let mut freq = 15.;
        for _ in 0..=512 {
            let mag = response(freq);
            peak = peak.max(mag);
            freq *= step;
        }
        -(100. * peak.log10()).ceil() as f32 / 10.
    }
    fn response(&self, fs: f32) -> impl Fn(f64) -> f64 {
        let cfg = self.sanitized();
        let fs = fs.max(1000.) as f64;
        let bands: [_; 12] = std::array::from_fn(|i| {
            let w = std::f64::consts::TAU * (PRO_FREQ[i] as f64 / fs).min(0.45);
            (
                w.cos(),
                (w.sin() / (2. * Q)).powi(2),
                10f64.powf(cfg.gains[i] as f64 / 20.),
            )
        });
        move |freq| {
            let (s, c) = (std::f64::consts::TAU * freq / fs).sin_cos();
            let mut mag = 1.;
            for &(cw, alpha, a2) in &bands {
                if a2 == 1. {
                    continue;
                }
                let u = (c - cw).powi(2);
                let v = s * s * alpha;
                mag *= (u + v * a2) / (u + v / a2);
            }
            mag
        }
    }

    /// Steady-state small-signal response after gain compensation, before volume.
    pub fn response_db(&self, fs: f32, frequencies: &[f32], output: &mut [f32]) {
        let mag = self.response(fs);
        let trim = self.preamp_db(fs);
        for (&freq, y) in frequencies.iter().zip(output.iter_mut()) {
            *y = trim + 10. * mag((freq as f64).min(fs as f64 * 0.5)).log10() as f32;
        }
    }
}

/// The stored knob pair with untouched (0) entries replaced by defaults.
fn fx_pair(effect: EqEffect, fx: [f32; 3]) -> [f32; 3] {
    let knobs = effect.knobs();
    [0, 1, 2].map(|k| {
        let (_, min, max, dflt) = knobs[k];
        let v = fx[k];
        if v.is_finite() && v != 0. { v.clamp(min, max) } else { dflt }
    })
}

#[derive(Debug)]
pub struct EqShared {
    settings: Mutex<(EqConfig, f32)>,
    rate: AtomicU32,
    version: AtomicU64,
    /// Playback speed (pitch-preserving tempo), as f32 bits.
    speed: AtomicU32,
    /// Auto tempo: widen the stretch window away from normal speed.
    speed_auto: AtomicU8,
    pub(crate) tap: Tap,
}
impl Default for EqShared {
    fn default() -> Self {
        Self::new()
    }
}
impl EqShared {
    pub fn new() -> Self {
        Self {
            settings: Mutex::new((EqConfig::default(), 0.)),
            rate: AtomicU32::new(48000),
            version: AtomicU64::new(1),
            speed: AtomicU32::new(1.0f32.to_bits()),
            speed_auto: AtomicU8::new(0),
            tap: Tap::default(),
        }
    }
    pub fn set(&self, enabled: bool, gains: &[f32; EQ_BANDS]) {
        self.configure(EqConfig::basic(enabled, *gains))
    }
    pub fn configure(&self, cfg: EqConfig) {
        let mut guard = self.settings.lock().unwrap_or_else(|e| e.into_inner());
        let cfg = cfg.sanitized();
        *guard = (cfg, cfg.preamp_db(self.rate.load(Ordering::Relaxed) as f32));
        self.version.fetch_add(1, Ordering::Release);
    }
    pub fn preamp_db(&self) -> f32 {
        self.settings.lock().unwrap_or_else(|e| e.into_inner()).1
    }
    pub fn sample_rate(&self) -> u32 {
        self.rate.load(Ordering::Relaxed)
    }
    /// Post-EQ, pre-volume `(full, bass)` levels for the cover bounce.
    pub fn tap_levels(&self) -> (f32, f32) {
        self.tap.energies()
    }
    /// Playback speed with pitch preserved: 0.5 is half tempo, 2.0 double.
    pub fn set_speed(&self, speed: f32) {
        let speed = if speed.is_finite() { speed.clamp(0.25, 4.0) } else { 1.0 };
        self.speed.store(speed.to_bits(), Ordering::Relaxed);
    }
    pub fn speed(&self) -> f32 {
        f32::from_bits(self.speed.load(Ordering::Relaxed))
    }
    /// Auto tempo widening on or off (see [`EqShared::set_speed`]).
    pub fn set_speed_auto(&self, auto: bool) {
        self.speed_auto.store(auto as u8, Ordering::Relaxed);
    }
    pub fn speed_auto(&self) -> bool {
        self.speed_auto.load(Ordering::Relaxed) != 0
    }
}

#[derive(Default, Clone, Copy)]
pub(crate) struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

/// One allpass stage (RBJ) at `freq` with the given Q, for the phaser.
fn allpass(fs: f32, freq: f32, q: f32) -> Biquad {
    let w = std::f64::consts::TAU * (freq as f64 / fs as f64).min(0.45);
    let cw = w.cos();
    let alpha = w.sin() / (2. * q as f64);
    let a0 = 1. + alpha;
    Biquad {
        b0: (1. - alpha) / a0,
        b1: -2. * cw / a0,
        b2: (1. - alpha) / a0,
        a1: -2. * cw / a0,
        a2: (1. - alpha) / a0,
    }
}
impl Biquad {
    fn peaking(fs: f32, freq: f32, db: f32) -> Self {
        let w = std::f64::consts::TAU * (freq as f64 / fs as f64).min(0.45);
        let a = 10f64.powf(db as f64 / 40.);
        let alpha = w.sin() / (2. * Q);
        let norm = 1. / (1. + alpha / a);
        Self {
            b0: (1. + alpha * a) * norm,
            b1: -2. * w.cos() * norm,
            b2: (1. - alpha * a) * norm,
            a1: -2. * w.cos() * norm,
            a2: (1. - alpha / a) * norm,
        }
    }
    pub(crate) fn lowpass(fs: f32, freq: f32, q: f32) -> Self {
        let fs = fs.max(1000.) as f64;
        let w = std::f64::consts::TAU * (freq as f64 / fs).clamp(0.0001, 0.45);
        let (sin, cos) = w.sin_cos();
        let alpha = sin / (2. * q.max(0.05) as f64);
        let norm = 1. / (1. + alpha);
        Self {
            b0: (1. - cos) * 0.5 * norm,
            b1: (1. - cos) * norm,
            b2: (1. - cos) * 0.5 * norm,
            a1: -2. * cos * norm,
            a2: (1. - alpha) * norm,
        }
    }
    pub(crate) fn highpass(fs: f32, freq: f32, q: f32) -> Self {
        let fs = fs.max(1000.) as f64;
        let w = std::f64::consts::TAU * (freq as f64 / fs).clamp(0.0001, 0.45);
        let (sin, cos) = w.sin_cos();
        let alpha = sin / (2. * q.max(0.05) as f64);
        let norm = 1. / (1. + alpha);
        Self {
            b0: (1. + cos) * 0.5 * norm,
            b1: -(1. + cos) * norm,
            b2: (1. + cos) * 0.5 * norm,
            a1: -2. * cos * norm,
            a2: (1. - alpha) * norm,
        }
    }
}
#[derive(Default, Clone, Copy)]
pub(crate) struct State {
    x1: f64,
    x2: f64,
    y1: f64,
    y2: f64,
}
impl State {
    #[inline]
    pub(crate) fn run(&mut self, c: Biquad, x: f64) -> f64 {
        let y = c.b0 * x + c.b1 * self.x1 + c.b2 * self.x2 - c.a1 * self.y1 - c.a2 * self.y2;
        // Silence leaves numbers so small that the CPU takes 25 times as long for them.
        let y = if y.abs() < 1e-30 { 0. } else { y };
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }
}

const WATER_STATIC_CUTOFF: f32 = 480.;
const WATER_WAVE_CUTOFF: f32 = 560.;
const WATER_LFO_HZ: f32 = 0.27;
const WATER_DEPTH: f32 = 0.24;
const CHORUS_LFO_HZ: f64 = 0.55;
const WATER_Q1: f32 = 1.08;
const WATER_Q2: f32 = 0.72;

#[derive(Default)]
struct DelayLine {
    buf: Vec<f32>,
    pos: usize,
}
impl DelayLine {
    fn new(max: usize) -> Self {
        Self {
            buf: vec![0.; max.max(4)],
            pos: 0,
        }
    }
    fn clear(&mut self) {
        self.buf.fill(0.);
        self.pos = 0;
    }
    /// Returns the sample written `delay` samples ago (1 = the last one).
    #[inline]
    fn read(&self, delay: f32) -> f32 {
        let len = self.buf.len();
        let delay = delay.clamp(1., (len - 1) as f32);
        let mut p = self.pos as f32 - delay;
        while p < 0. {
            p += len as f32;
        }
        let i0 = (p.floor() as usize) % len;
        let i1 = (i0 + 1) % len;
        let frac = p - p.floor();
        self.buf[i0] + (self.buf[i1] - self.buf[i0]) * frac
    }
    #[inline]
    fn write(&mut self, x: f32) {
        self.buf[self.pos] = x;
        self.pos = (self.pos + 1) % self.buf.len();
    }
}

struct EffectChannel {
    states: [State; 4],
    echo: DelayLine,
    chorus: DelayLine,
    reverb: [DelayLine; 3],
    hold_n: u32,
    hold_v: f32,
    /// Previous reverb tail, smoothed by the damping knob.
    damp: f32,
}

pub(crate) struct EqRuntime {
    shared: Arc<EqShared>,
    version: u64,
    fs: f32,
    target: [f32; 12],
    current: [f32; 12],
    coeffs: [Biquad; 12],
    states: Vec<[State; 12]>,
    active: [usize; 12],
    count: usize,
    tick: u8,
    smooth: f32,
    enabled: bool,
    preamp: f32,
    target_amp: f32,
    ramp: f32,
    wanted_chain: Vec<EqEffect>,
    wanted_fxs: Vec<[f32; 3]>,
    active_chain: Vec<EqEffect>,
    slots: Vec<FxSlot>,
    effect_mix: f32,
    effect_ramp: f32,
    limit: f32,
    release: f32,
    capture: bool,
    speed: f32,
    speed_auto: bool,
    stretch: crate::stretch::TimeStretch,
}
/// One effect in the running chain, with its own coefficients,
/// per-channel state and LFO phase, so several effects can sound
/// at once without sharing delay lines.
struct FxSlot {
    effect: EqEffect,
    fx: [f32; 3],
    coeffs: [Biquad; 4],
    channels: Vec<EffectChannel>,
    /// Last input sample of each channel, for effects that read
    /// the other ear.
    other: [f32; 2],
    phase: f64,
    crackle_seed: u32,
    lofi_period: u32,
}

fn make_slots(fs: f32, channels: usize, chain: &[EqEffect], fxs: &[[f32; 3]]) -> Vec<FxSlot> {
    chain
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let fx = fx_pair(*e, fxs.get(i).copied().unwrap_or([0.; 3]));
            FxSlot {
                effect: *e,
                fx,
                coeffs: [Biquad::default(); 4],
                channels: make_fx_channels(fs, channels),
                other: [0.; 2],
                phase: 0.,
                crackle_seed: 0x2545_f491,
                lofi_period: (((fs / 11025.) * fx[2]).round() as u32).max(1),
            }
        })
        .collect()
}

/// (Re)builds one slot's filter coefficients from its knobs.
fn refresh_slot_coeffs(slot: &mut FxSlot, fs: f32) {
    let hi = fs * 0.45;
    let (a, b, c) = (slot.fx[0], slot.fx[1], slot.fx[2]);
    match slot.effect {
        EqEffect::Underwater => {
            let swell = 1. + c * 0.35 * slot.phase.sin() as f32;
            slot.coeffs[0] = Biquad::lowpass(fs, (a * swell).min(hi), b);
            slot.coeffs[1] = Biquad::lowpass(fs, (a * 1.45 * swell).min(hi), WATER_Q2);
        }
        EqEffect::UnderwaterWave => {
            let mult = 1. + b * slot.phase.sin() as f32;
            slot.coeffs[0] = Biquad::lowpass(fs, (a * mult).min(hi), WATER_Q1);
            slot.coeffs[1] = Biquad::lowpass(fs, (a * 1.45 * mult).min(hi), WATER_Q2);
        }
        EqEffect::Telephone => {
            slot.coeffs[0] = Biquad::highpass(fs, a, 0.75);
            slot.coeffs[1] = Biquad::lowpass(fs, b.min(hi), 0.70);
        }
        EqEffect::LoFi => {
            slot.coeffs[0] = Biquad::lowpass(fs, b.min(hi), 0.70);
        }
        EqEffect::Transparency => {
            slot.coeffs[0] = Biquad::highpass(fs, 30., 0.7);
            slot.coeffs[1] = Biquad::peaking(fs, 150., c - 5.);
            slot.coeffs[2] = Biquad::peaking(fs, 3000., b);
            slot.coeffs[3] = Biquad::peaking(fs, hi.min(12000.), a);
        }
        EqEffect::Vinyl => {
            slot.coeffs[0] = Biquad::lowpass(fs, b.min(hi), 0.7);
        }
        EqEffect::Wide => {
            slot.coeffs[0] = Biquad::highpass(fs, b, 0.7);
            slot.coeffs[1] = Biquad::lowpass(fs, c.min(hi), 0.7);
        }
        EqEffect::Distortion => {
            slot.coeffs[0] = Biquad::lowpass(fs, b.min(hi), 0.7);
        }
        EqEffect::Phaser => {
            for i in 0..4 {
                let f = b * (1. + c * (slot.phase as f32 + i as f32 * 0.9).sin());
                slot.coeffs[i] = allpass(fs, f.clamp(40., hi), 0.9);
            }
        }
        EqEffect::None
        | EqEffect::Echo
        | EqEffect::Chorus
        | EqEffect::Reverb
        | EqEffect::EightD
        | EqEffect::Surround
        | EqEffect::Robot
        | EqEffect::Tremolo => {}
    }
}

fn make_fx_channels(fs: f32, channels: usize) -> Vec<EffectChannel> {
    let echo_len = (fs * 0.30).ceil() as usize + 4;
    let chorus_len = (fs * 0.035).ceil() as usize + 4;
    let rev_len = |ms: f32| (fs * ms / 1000.).ceil() as usize + 4;
    (0..channels.max(1))
        .map(|_| EffectChannel {
            states: [State::default(); 4],
            echo: DelayLine::new(echo_len),
            chorus: DelayLine::new(chorus_len),
            reverb: [
                DelayLine::new(rev_len(29.7)),
                DelayLine::new(rev_len(37.1)),
                DelayLine::new(rev_len(41.1)),
            ],
            hold_n: 0,
            hold_v: 0.,
            damp: 0.,
        })
        .collect()
}

impl EqRuntime {
    pub(crate) fn new(shared: Arc<EqShared>, fs: f32, channels: usize) -> Self {
        let fs = fs.max(1000.);
        let (cfg, db, version) = {
            let mut guard = shared.settings.lock().unwrap_or_else(|e| e.into_inner());
            shared.rate.store(fs as u32, Ordering::Relaxed);
            guard.1 = guard.0.preamp_db(fs);
            (
                guard.0,
                guard.1,
                shared.version.fetch_add(1, Ordering::Release) + 1,
            )
        };
        let target = if cfg.enabled { cfg.gains } else { [0.; 12] };
        let amp = if cfg.enabled {
            10f32.powf(db / 20.)
        } else {
            1.
        };
        let wanted_chain: Vec<EqEffect> = if cfg.enabled {
            cfg.chain[..cfg.chain_len.min(6) as usize].to_vec()
        } else {
            Vec::new()
        };
        let wanted_fxs: Vec<[f32; 3]> = wanted_chain
            .iter()
            .enumerate()
            .map(|(i, e)| fx_pair(*e, cfg.fxs[i]))
            .collect();
        let effect_mix = if wanted_chain.is_empty() { 0. } else { 1. };
        let speed = shared.speed();
        let speed_auto = shared.speed_auto();
        let mut rt = Self {
            shared,
            version,
            fs,
            target,
            current: target,
            coeffs: [Biquad::default(); 12],
            states: vec![[State::default(); 12]; channels.max(1)],
            active: [0; 12],
            count: 0,
            tick: 0,
            smooth: 1. - (-32. / (0.009 * fs)).exp(),
            enabled: cfg.enabled,
            preamp: amp,
            target_amp: amp,
            ramp: 1. - (-1. / (0.009 * fs)).exp(),
            wanted_chain: wanted_chain.clone(),
            wanted_fxs: wanted_fxs.clone(),
            active_chain: wanted_chain.clone(),
            slots: make_slots(fs, channels, &wanted_chain, &wanted_fxs),
            effect_mix,
            effect_ramp: 1. - (-1. / (0.045 * fs)).exp(),
            limit: 1.,
            release: 1. - (-1. / (0.100 * fs)).exp(),
            capture: false,
            speed,
            speed_auto,
            stretch: crate::stretch::TimeStretch::new(channels.max(1)),
        };
        rt.update();
        for slot in &mut rt.slots {
            refresh_slot_coeffs(slot, fs);
        }
        rt
    }
    pub(crate) fn begin_buffer(&mut self) {
        self.capture = self.shared.tap.requested();
        let speed = self.shared.speed();
        let auto = self.shared.speed_auto();
        if (speed - self.speed).abs() > 0.001 || auto != self.speed_auto {
            self.speed = speed;
            self.speed_auto = auto;
            self.stretch.reset(self.states.len().max(1), speed as f64);
            // Away from normal tempo a short window repeats audibly
            // (the raspy flutter); both modes widen it there, and Auto
            // also searches wider for joins that truly continue the
            // waveform. Free keeps the tighter, snappier reach.
            if (speed - 1.).abs() > 0.12 {
                self.stretch.configure(2048, if auto { 1024 } else { 512 });
            }
        }
        let ver = self.shared.version.load(Ordering::Acquire);
        if ver != self.version {
            // A concurrent UI edit can wait for the next buffer. Audio never waits.
            let mut fx_changed = false;
            if let Ok(guard) = self.shared.settings.try_lock() {
                let (cfg, db) = *guard;
                self.enabled = cfg.enabled;
                self.target = if cfg.enabled { cfg.gains } else { [0.; 12] };
                self.target_amp = if cfg.enabled {
                    10f32.powf(db / 20.)
                } else {
                    1.
                };
                self.wanted_chain = if cfg.enabled {
                    cfg.chain[..cfg.chain_len.min(6) as usize].to_vec()
                } else {
                    Vec::new()
                };
                self.wanted_fxs = self
                    .wanted_chain
                    .iter()
                    .enumerate()
                    .map(|(i, e)| fx_pair(*e, cfg.fxs[i]))
                    .collect();
                if self.wanted_chain == self.active_chain {
                    for (slot, f) in self.slots.iter_mut().zip(self.wanted_fxs.iter()) {
                        if slot.fx != *f {
                            slot.fx = *f;
                            slot.lofi_period = (((self.fs / 11025.) * f[2]).round() as u32).max(1);
                            fx_changed = true;
                        }
                    }
                }
                self.version = ver;
            }
            // The settings lock is released by now, so coeffs can refresh.
            if fx_changed {
                for slot in &mut self.slots {
                    refresh_slot_coeffs(slot, self.fs);
                }
            }
        }
    }
    fn reset_fx_states(&mut self) {
        for slot in &mut self.slots {
            slot.phase = 0.;
            slot.other = [0.; 2];
            for ch in &mut slot.channels {
                ch.states = [State::default(); 4];
                ch.echo.clear();
                ch.chorus.clear();
                for line in &mut ch.reverb {
                    line.clear();
                }
                ch.hold_n = 0;
                ch.hold_v = 0.;
                ch.damp = 0.;
            }
        }
    }
    fn update(&mut self) {
        self.count = 0;
        for i in 0..12 {
            let d = self.target[i] - self.current[i];
            self.current[i] = if d.abs() < 0.0005 {
                self.target[i]
            } else {
                self.current[i] + d * self.smooth
            };
            let g = self.current[i];
            if g.abs() < 0.0001 {
                for channel in &mut self.states {
                    channel[i] = State::default();
                }
            } else {
                self.active[self.count] = i;
                self.count += 1;
                self.coeffs[i] = Biquad::peaking(self.fs, PRO_FREQ[i], g);
            }
        }
    }
    #[inline]
    fn process(&mut self, channel: usize, x: f32) -> f32 {
        if channel == 0 {
            self.tick = (self.tick + 1) & 31;
            let d = self.target_amp - self.preamp;
            self.preamp = if d.abs() < 0.00005 {
                self.target_amp
            } else {
                self.preamp + d * self.ramp
            };
            if self.active_chain != self.wanted_chain {
                self.effect_mix += (0. - self.effect_mix) * self.effect_ramp;
                if self.effect_mix < 0.001 {
                    self.effect_mix = 0.;
                    self.active_chain = self.wanted_chain.clone();
                    self.slots = make_slots(self.fs, self.states.len(), &self.active_chain, &self.wanted_fxs);
                    self.reset_fx_states();
                    for slot in &mut self.slots {
                        refresh_slot_coeffs(slot, self.fs);
                    }
                }
            } else {
                let target = if self.active_chain.is_empty() { 0. } else { 1. };
                let de = target - self.effect_mix;
                self.effect_mix = if de.abs() < 0.0005 {
                    target
                } else {
                    self.effect_mix + de * self.effect_ramp
                };
            }
            for slot in &mut self.slots {
                let rate = match slot.effect {
                    EqEffect::UnderwaterWave => slot.fx[2] as f64,
                    EqEffect::Underwater => 0.18,
                    EqEffect::Chorus | EqEffect::EightD | EqEffect::Robot | EqEffect::Phaser | EqEffect::Tremolo => slot.fx[0] as f64,
                    EqEffect::Vinyl => 0.55,
                    _ => 0.,
                };
                if rate > 0. {
                    let tau = std::f64::consts::TAU;
                    slot.phase += tau * rate / self.fs as f64;
                    if slot.phase >= tau {
                        slot.phase -= tau;
                    }
                }
            }
            if self.tick == 0 {
                if self.current != self.target {
                    self.update();
                }
                for slot in &mut self.slots {
                    if matches!(slot.effect, EqEffect::UnderwaterWave | EqEffect::Phaser)
                        || (slot.effect == EqEffect::Underwater && slot.fx[2] > 0.02)
                    {
                        refresh_slot_coeffs(slot, self.fs);
                    }
                }
            }
        }
        // A broken file can hold anything, and an effect would repeat it for good.
        let mut y = finite(x).clamp(-16., 16.) as f64;
        let states = &mut self.states[channel];
        for &i in &self.active[..self.count] {
            y = states[i].run(self.coeffs[i], y);
        }
        if self.effect_mix > 0.001 && !self.active_chain.is_empty() {
            // Chain: each slot reworks the previous slot's output,
            // blended by the shared effect mix.
            let mut sig = y as f32;
            let mix = self.effect_mix;
            let fs = self.fs;
            for slot in self.slots.iter_mut() {
                let dry = sig;
                let effect = slot.effect;
                let phase = slot.phase;
                let coeffs = slot.coeffs;
                let (fa, fb, fc) = (slot.fx[0], slot.fx[1], slot.fx[2]);
                let lofi_period = slot.lofi_period;
                let other = if channel == 0 { slot.other[1] } else { slot.other[0] };
                if channel < 2 {
                    slot.other[channel] = dry;
                }
                let mut crackle_seed = slot.crackle_seed;
                let wet = {
                    let ch = &mut slot.channels[channel];
                    match effect {
                        EqEffect::None => dry,
                        EqEffect::Underwater | EqEffect::UnderwaterWave => {
                            let a = ch.states[0].run(coeffs[0], dry as f64);
                            ch.states[1].run(coeffs[1], a) as f32
                        }
                        EqEffect::Telephone => {
                            let hp = ch.states[0].run(coeffs[0], dry as f64);
                            let lp = ch.states[1].run(coeffs[1], hp) as f32;
                            (lp * fc).tanh() * 0.78
                        }
                        EqEffect::LoFi => {
                            let lp = ch.states[0].run(coeffs[0], dry as f64) as f32;
                            let steps = 6. + fa * 250.;
                            if ch.hold_n == 0 {
                                ch.hold_v = (lp * steps).round() / steps;
                                ch.hold_n = lofi_period - 1;
                            } else {
                                ch.hold_n -= 1;
                            }
                            ch.hold_v
                        }
                        EqEffect::Echo => {
                            let delayed = ch.echo.read(fs * fa / 1000.);
                            ch.echo.write(dry + delayed * fb);
                            dry + delayed * (0.25 + fb * 0.6) * fc
                        }
                        EqEffect::Chorus => {
                            let lfo = (phase + channel as f64 * 0.9).sin() as f32;
                            let ms = 5. + fb * 0.8 + lfo * fb * 0.25;
                            let delayed = ch.chorus.read(fs * ms / 1000.);
                            ch.chorus.write(dry + delayed * fc * 0.5);
                            dry * 0.72 + delayed * 0.55
                        }
                        EqEffect::Reverb => {
                            let delays = [fs * 0.0297 * fa, fs * 0.0371 * fa, fs * 0.0411 * fa];
                            let feedback = [fb, (fb - 0.02).max(0.05), (fb - 0.04).max(0.05)];
                            let mut rev = 0.;
                            for i in 0..3 {
                                let d = ch.reverb[i].read(delays[i]);
                                ch.reverb[i].write(dry + d * feedback[i]);
                                rev += d;
                            }
                            ch.damp += (1. - fc * 0.92) * ((rev / 3.) - ch.damp);
                            dry * 0.80 + ch.damp * 1.15
                        }
                        EqEffect::EightD => {
                            let s = (phase + channel as f64 * std::f64::consts::PI).sin() as f32;
                            dry * (1. - fb * (0.5 + 0.5 * s)) + other * fc
                        }
                        EqEffect::Surround => {
                            let mid = (dry + other) * 0.5;
                            let side = (dry - other) * 0.5;
                            let wide = mid * (0.55 + fc * 0.9) + side * (1. + fa * 1.4);
                            let delays = [0.0093, 0.0137, 0.0189];
                            let mut rev = 0.;
                            for i in 0..3 {
                                let d = ch.reverb[i].read(fs * delays[i]);
                                ch.reverb[i].write(dry + d * 0.25);
                                rev += d;
                            }
                            wide * 0.85 + (rev / 3.) * fb * 0.9
                        }
                        EqEffect::Transparency => {
                            let a = ch.states[0].run(coeffs[0], dry as f64);
                            let b = ch.states[1].run(coeffs[1], a);
                            let c = ch.states[2].run(coeffs[2], b);
                            ch.states[3].run(coeffs[3], c) as f32
                        }
                        EqEffect::Robot => {
                            let m = phase.sin() as f32;
                            let ring = dry * (0.22 + 0.78 * fb * m);
                            ring * (1. - fc) + dry * (fc + (1. - fb) * 0.3)
                        }
                        EqEffect::Vinyl => {
                            let wow = phase.sin() as f32;
                            let delayed = ch.chorus.read(fs * (0.018 + wow * fa * 0.006));
                            ch.chorus.write(dry);
                            // Sparse impulses through the same tone
                            // filter: the surface noise of a worn record.
                            crackle_seed = crackle_seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                            let tick = (crackle_seed >> 24) as f32 / 255.;
                            let pop = if tick < fc * fc * 0.02 {
                                ((crackle_seed >> 8) & 0xff) as f32 / 127.5 - 1.
                            } else {
                                0.
                            };
                            let lp = ch.states[0].run(coeffs[0], (delayed + pop * 0.6) as f64) as f32;
                            (lp * 1.25).tanh() * 0.9
                        }
                        EqEffect::Wide => {
                            let side = (dry - other) * 0.5;
                            let hp = ch.states[0].run(coeffs[0], side as f64) as f32;
                            let tone = ch.states[1].run(coeffs[1], hp as f64) as f32;
                            dry + tone * fa * 2.2
                        }
                        EqEffect::Phaser => {
                            let mut v = dry as f64;
                            for i in 0..4 {
                                v = ch.states[i].run(coeffs[i], v);
                            }
                            dry * 0.55 + v as f32 * 0.75
                        }
                        EqEffect::Distortion => {
                            let shaped = (dry * fa).tanh() * 0.9;
                            let lp = ch.states[0].run(coeffs[0], shaped as f64) as f32;
                            dry * (1. - fc) + lp * fc
                        }
                        EqEffect::Tremolo => {
                            let s = (phase + channel as f64 * std::f64::consts::PI * fc as f64).sin() as f32;
                            dry * (1. - fb * (0.5 + 0.5 * s))
                        }
                    }
                };
                slot.crackle_seed = crackle_seed;
                sig = dry + (wet - dry) * mix;
            }
            y = sig as f64;
        }
        y as f32 * self.preamp
    }
    /// Zero-latency, channel-linked sample peak limiter after volume and fade.
    #[inline]
    pub(crate) fn frame(&mut self, frame: &mut [f32], volume: f32) {
        let mut peak = 0f32;
        for (c, x) in frame.iter_mut().enumerate() {
            *x = self.process(c, *x);
        }
        if self.speed != 1.0 {
            self.stretch.push(frame);
            if !self.stretch.pop(frame) {
                frame.fill(0.0);
            }
        }
        if self.capture {
            self.shared.tap.push(frame);
        }
        for x in frame.iter_mut() {
            *x *= volume;
            peak = peak.max(x.abs());
        }
        if self.enabled
            || self.count != 0
            || self.preamp != 1.
            || self.effect_mix > 0.001
            || !self.active_chain.is_empty()
            || self.wanted_chain != self.active_chain
            || self.limit < 1.
            || peak > 1.
        {
            self.limit += (1. - self.limit) * self.release;
            if self.limit > 0.9998 {
                self.limit = 1.;
            }
            if peak * self.limit > 1. {
                self.limit = 1. / peak;
            }
            if self.limit < 1. {
                for s in frame.iter_mut() {
                    *s = (*s * self.limit).clamp(-1., 1.);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_curve_headroom_accounts_for_adjacent_bands() {
        let mut cfg = EqConfig::basic(true, [1., 4.5, 4.5, 2., 0.5, 0.]);
        cfg.preamp = None;
        for rate in [44100., 48000., 96000.] {
            let db = cfg.preamp_db(rate);
            assert!((-5.6..=-5.4).contains(&db), "{rate} Hz, {db} dB");
            let eq = Arc::new(EqShared::new());
            eq.configure(cfg);
            let mut out = EqRuntime::new(eq, rate, 1);
            let rms = sine_rms(rate, 394., &mut out, 24000);
            assert!((0.172..=0.177).contains(&rms), "{rms}");
            let mut response = [0.; 1];
            cfg.response_db(rate, &[394.], &mut response);
            let measured = 20. * (rms * std::f32::consts::SQRT_2 / 0.25).log10();
            assert!((response[0] - measured).abs() < 0.04);
        }
    }

    #[test]
    fn limiter_links_channels_and_recovers() {
        let eq = Arc::new(EqShared::new());
        eq.configure(EqConfig::basic(true, [0.; 6]));
        let mut rt = EqRuntime::new(eq, 48000., 2);
        let mut peak = [2., -0.8];
        rt.frame(&mut peak, 1.);
        assert_eq!(peak, [1., -0.4]);
        let mut next = [0.5, 0.5];
        rt.frame(&mut next, 1.);
        assert!((0.25..0.26).contains(&next[0]));
        for _ in 0..48000 {
            rt.frame(&mut [0., 0.], 1.);
        }
        rt.frame(&mut peak, 0.5);
        assert_eq!(peak, [0.5, -0.2]);
    }

    #[test]
    fn live_changes_keep_stereo_aligned_and_bypass_recovers() {
        let eq = Arc::new(EqShared::new());
        let mut rt = EqRuntime::new(eq.clone(), 44100., 2);
        for n in 0..80000 {
            if n % 2048 == 0 && n < 30000 {
                let gain = if n % 4096 == 0 { 6. } else { -6. };
                eq.configure(EqConfig {
                    enabled: true,
                    gains: [gain; 12],
                    preamp: Some(6.),
                    chain: [EqEffect::None; 6],
                    chain_len: 0,
                    fxs: [[0.; 3]; 6],
                });
            }
            if n == 30000 {
                eq.configure(EqConfig::default());
            }
            if n % 128 == 0 {
                rt.begin_buffer();
            }
            let s = 0.8 * (n as f32 * 0.017).sin();
            let mut frame = [s, s];
            rt.frame(&mut frame, 1.);
            assert_eq!(frame[0], frame[1]);
            assert!(frame[0].abs() <= 1.);
            if n > 79000 {
                assert_eq!(s, frame[0]);
            }
        }
    }

    #[test]
    fn pro_adds_only_selected_filters_and_rejects_bad_gains() {
        let mut cfg = EqConfig::default();
        cfg.enabled = true;
        cfg.gains[9] = 6.;
        cfg.gains[2] = f32::NAN;
        let eq = Arc::new(EqShared::new());
        eq.configure(cfg);
        let mut rt = EqRuntime::new(eq, 48000., 2);
        assert_eq!(rt.count, 1);
        assert_eq!(rt.active[0], 9);
        let a = sine_rms(48000., 4800., &mut rt, 12000);
        let b = sine_rms(48000., 120., &mut rt, 12000);
        assert!(a / b > 1.95);
    }

    fn sine_rms(fs: f32, freq: f32, eq: &mut EqRuntime, samples: usize) -> f32 {
        let mut sum = 0f64;
        let mut count = 0usize;
        for n in 0..samples {
            let x = (std::f32::consts::TAU * freq * n as f32 / fs).sin() * 0.25;
            let y = eq.process(0, x);
            if n > samples / 2 {
                sum += (y as f64) * (y as f64);
                count += 1;
            }
        }
        (sum / count.max(1) as f64).sqrt() as f32
    }

    #[test]
    fn bypass_is_transparent() {
        let shared = Arc::new(EqShared::new());
        let mut rt = EqRuntime::new(shared, 48000., 2);
        rt.begin_buffer();
        for n in 0..1000 {
            let x = (n as f32 * 0.1).sin();
            let y = rt.process(0, x);
            assert!((x - y).abs() < 1e-6);
        }
    }

    #[test]
    fn peaking_band_boosts_mid_frequency_after_smoothing() {
        let shared = Arc::new(EqShared::new());
        let flat = sine_rms(
            48000.,
            1000.,
            &mut EqRuntime::new(Arc::clone(&shared), 48000., 2),
            48000,
        );
        shared.set(true, &[0., 0., 0., 6., 0., 0.]);
        let mut rt = EqRuntime::new(shared, 48000., 2);
        rt.begin_buffer();
        let boosted = sine_rms(48000., 1000., &mut rt, 96000);
        assert!(boosted > flat * 1.7, "flat={flat} boosted={boosted}");
    }

    #[test]
    fn disable_ramps_back_to_transparent() {
        let shared = Arc::new(EqShared::new());
        shared.set(true, &[6., 6., 6., 6., 6., 6.]);
        let mut rt = EqRuntime::new(Arc::clone(&shared), 48000., 2);
        rt.begin_buffer();
        shared.set(false, &[6., 6., 6., 6., 6., 6.]);
        rt.begin_buffer();
        let shaped = sine_rms(48000., 1000., &mut rt, 96000);
        let mut flat = EqRuntime::new(Arc::new(EqShared::new()), 48000., 2);
        flat.begin_buffer();
        let bypass = sine_rms(48000., 1000., &mut flat, 96000);
        assert!(
            (shaped - bypass).abs() < 0.002,
            "shaped={shaped} bypass={bypass}"
        );
    }

    #[test]
    fn underwater_muffles_highs_and_bypasses_smoothly() {
        let eq = Arc::new(EqShared::new());
        let mut cfg = EqConfig::basic(true, [0.; 6]);
        cfg.preamp = Some(0.);
        cfg.chain[0] = EqEffect::Underwater;
        cfg.chain_len = 1;
        eq.configure(cfg);
        let mut rt = EqRuntime::new(eq.clone(), 48000., 2);
        let low = sine_rms(48000., 180., &mut rt, 48000);
        let high = sine_rms(48000., 5000., &mut rt, 48000);
        assert!(low > 0.12, "low={low}");
        assert!(high < low * 0.15, "low={low} high={high}");

        let mut dry = cfg;
        dry.chain_len = 0;
        eq.configure(dry);
        rt.begin_buffer();
        assert!(rt.wanted_chain.is_empty());
        assert_eq!(rt.active_chain, [EqEffect::Underwater]);
        assert!(rt.effect_mix > 0.5);
        for _ in 0..48000 {
            rt.process(0, 0.);
        }
        assert!(rt.active_chain.is_empty());
        assert!(rt.effect_mix < 0.001);
        let restored = sine_rms(48000., 5000., &mut rt, 48000);
        assert!(restored > 0.15, "restored={restored}");
    }

    #[test]
    fn underwater_wave_sweeps_cutoff() {
        let eq = Arc::new(EqShared::new());
        let mut cfg = EqConfig::basic(true, [0.; 6]);
        cfg.preamp = Some(0.);
        cfg.chain[0] = EqEffect::UnderwaterWave;
        cfg.chain_len = 1;
        eq.configure(cfg);
        let mut rt = EqRuntime::new(eq, 48000., 2);
        let before = rt.slots[0].coeffs[0].b1;
        for _ in 0..12000 {
            rt.process(0, 0.);
        }
        assert!((rt.slots[0].coeffs[0].b1 - before).abs() > 1e-5);
    }

    #[test]
    fn every_effect_is_bounded_and_audible() {
        let mut results = Vec::new();
        for effect in EqEffect::ALL {
            let eq = Arc::new(EqShared::new());
            let mut cfg = EqConfig::basic(true, [0.; 6]);
            cfg.preamp = Some(0.);
            if effect == EqEffect::None { cfg.chain_len = 0; } else { cfg.chain[0] = effect; cfg.chain_len = 1; }
            eq.configure(cfg);
            let mut rt = EqRuntime::new(eq, 48000., 2);
            let mut diff = 0f64;
            let mut peak = 0f32;
            for n in 0..48000 {
                let x = (n as f32 * 0.07).sin() * 0.3;
                let mut frame = [x, -x * 0.5];
                rt.frame(&mut frame, 1.);
                assert!(frame[0].is_finite() && frame[1].is_finite());
                peak = peak.max(frame[0].abs()).max(frame[1].abs());
                if n > 24000 {
                    diff += (frame[0] - x).abs() as f64;
                }
            }
            assert!(peak <= 1.00001, "{effect:?} peak={peak}");
            results.push((effect, diff));
        }
        for (effect, diff) in results {
            if effect == EqEffect::None {
                assert!(diff < 0.1, "None diff={diff}");
            } else {
                assert!(diff > 0.5, "{effect:?} diff={diff}");
            }
        }
    }

    #[test]
    fn cut_reduces_its_band_and_others_are_less_affected() {
        let shared = Arc::new(EqShared::new());
        let flat_hi = sine_rms(
            48000.,
            6000.,
            &mut EqRuntime::new(Arc::clone(&shared), 48000., 2),
            48000,
        );
        shared.set(true, &[0., 0., 0., -6., 0., 0.]);
        let mut rt = EqRuntime::new(shared, 48000., 2);
        rt.begin_buffer();
        let cut = sine_rms(48000., 1000., &mut rt, 96000);
        let mut rt2 = EqRuntime::new(Arc::new(EqShared::new()), 48000., 2);
        let flat_mid = sine_rms(48000., 1000., &mut rt2, 48000);
        assert!(cut < flat_mid * 0.55, "cut={cut} flat={flat_mid}");
        let mut rt3 = EqRuntime::new(Arc::new(EqShared::new()), 48000., 2);
        assert!((flat_hi - sine_rms(48000., 6000., &mut rt3, 48000)).abs() < 0.02);
    }
}
