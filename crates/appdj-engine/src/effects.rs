//! Processadores de efeito, criados a partir de `appdj_core::Effect`.

use crate::dsp::*;
use appdj_core::Effect;

/// Contexto do bloco atual (necessário para efeitos sincronizados ao tempo).
#[derive(Clone, Copy, Debug)]
pub struct BlockCtx {
    pub sr: f32,
    /// Beat (do projeto) no início do bloco.
    pub beat: f64,
    pub samples_per_beat: f64,
}

pub trait Processor: Send {
    fn process(&mut self, l: &mut [f32], r: &mut [f32], ctx: &BlockCtx);
    fn reset(&mut self) {}
}

pub fn build(effect: &Effect, sr: f32, samples_per_beat: f64) -> Box<dyn Processor> {
    match *effect {
        Effect::Eq { low_db, mid_db, high_db } => Box::new(Eq3::new(sr, low_db, mid_db, high_db)),
        Effect::Lowpass { cutoff_hz, resonance } => Box::new(StereoBiquad::new(BiquadKind::Lowpass, sr, cutoff_hz, res_to_q(resonance))),
        Effect::Highpass { cutoff_hz, resonance } => Box::new(StereoBiquad::new(BiquadKind::Highpass, sr, cutoff_hz, res_to_q(resonance))),
        Effect::Delay { time_beats, feedback, mix } => Box::new(Delay::new((time_beats as f64 * samples_per_beat) as usize, feedback, mix)),
        Effect::Reverb { size, damping, mix } => Box::new(Reverb::new(sr, size, damping, mix)),
        Effect::Compressor { threshold_db, ratio, attack_ms, release_ms, makeup_db } => {
            Box::new(Compressor::new(sr, threshold_db, ratio, attack_ms, release_ms, makeup_db))
        }
        Effect::Distortion { drive, mix } => Box::new(Distortion { drive, mix }),
        Effect::Sidechain { amount, release_beats } => Box::new(Sidechain { amount, release_beats }),
    }
}

fn res_to_q(res: f32) -> f32 {
    0.707 + res.clamp(0.0, 1.0) * 8.0
}

pub struct StereoBiquad {
    l: Biquad,
    r: Biquad,
}

impl StereoBiquad {
    pub fn new(kind: BiquadKind, sr: f32, f: f32, q: f32) -> Self {
        let b = Biquad::new(kind, sr, f, q, 0.0);
        StereoBiquad { l: b.clone(), r: b }
    }
}

impl Processor for StereoBiquad {
    fn process(&mut self, l: &mut [f32], r: &mut [f32], _: &BlockCtx) {
        for x in l.iter_mut() {
            *x = self.l.process(*x);
        }
        for x in r.iter_mut() {
            *x = self.r.process(*x);
        }
    }
    fn reset(&mut self) {
        self.l.reset();
        self.r.reset();
    }
}

/// EQ de 3 bandas estilo mixer de DJ: shelf grave (250 Hz), peak médio (1 kHz), shelf agudo (4 kHz).
pub struct Eq3 {
    sr: f32,
    bands: [[Biquad; 3]; 2],
    gains: [f32; 3],
}

impl Eq3 {
    pub fn new(sr: f32, low: f32, mid: f32, high: f32) -> Self {
        let mk = || {
            [
                Biquad::new(BiquadKind::LowShelf, sr, 250.0, 0.7, low),
                Biquad::new(BiquadKind::Peak, sr, 1000.0, 0.7, mid),
                Biquad::new(BiquadKind::HighShelf, sr, 4000.0, 0.7, high),
            ]
        };
        Eq3 { sr, bands: [mk(), mk()], gains: [low, mid, high] }
    }

    /// Ajusta só o grave (usado pela automação `low_db`).
    pub fn set_low(&mut self, db: f32) {
        if (db - self.gains[0]).abs() > 0.05 {
            self.gains[0] = db;
            for ch in &mut self.bands {
                ch[0].set(BiquadKind::LowShelf, self.sr, 250.0, 0.7, db);
            }
        }
    }
}

impl Processor for Eq3 {
    fn process(&mut self, l: &mut [f32], r: &mut [f32], _: &BlockCtx) {
        for (ch, buf) in self.bands.iter_mut().zip([l, r]) {
            for x in buf.iter_mut() {
                let mut y = *x;
                for b in ch.iter_mut() {
                    y = b.process(y);
                }
                *x = y;
            }
        }
    }
}

/// Filtro de DJ bipolar: valor < 0 fecha um passa-baixa, > 0 abre um passa-alta. 0 = transparente.
pub struct DjFilter {
    sr: f32,
    l: Svf,
    r: Svf,
    value: f32,
}

impl DjFilter {
    pub fn new(sr: f32) -> Self {
        DjFilter { sr, l: Svf::default(), r: Svf::default(), value: 0.0 }
    }

    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], target: f32) {
        let n = l.len().max(1) as f32;
        let start = self.value;
        for i in 0..l.len() {
            let v = start + (target - start) * (i as f32 + 1.0) / n;
            if v.abs() < 0.01 {
                // mantém o estado do filtro "aquecido" para não estalar quando voltar
                self.l.process(l[i], self.sr, 20000.0, 0.0);
                self.r.process(r[i], self.sr, 20000.0, 0.0);
                continue;
            }
            if v < 0.0 {
                // -1 => ~80 Hz
                let fc = 20000.0 * (80.0f32 / 20000.0).powf(-v);
                l[i] = self.l.process(l[i], self.sr, fc, 0.3).low;
                r[i] = self.r.process(r[i], self.sr, fc, 0.3).low;
            } else {
                // +1 => ~8 kHz
                let fc = 20.0 * (8000.0f32 / 20.0).powf(v);
                l[i] = self.l.process(l[i], self.sr, fc, 0.3).high;
                r[i] = self.r.process(r[i], self.sr, fc, 0.3).high;
            }
        }
        self.value = target;
    }
}

pub struct Delay {
    buf_l: Vec<f32>,
    buf_r: Vec<f32>,
    pos: usize,
    feedback: f32,
    mix: f32,
}

impl Delay {
    pub fn new(samples: usize, feedback: f32, mix: f32) -> Self {
        let n = samples.max(1);
        Delay { buf_l: vec![0.0; n], buf_r: vec![0.0; n], pos: 0, feedback, mix }
    }
}

impl Processor for Delay {
    fn process(&mut self, l: &mut [f32], r: &mut [f32], _: &BlockCtx) {
        let n = self.buf_l.len();
        for i in 0..l.len() {
            let dl = self.buf_l[self.pos];
            let dr = self.buf_r[self.pos];
            // ping-pong leve: realimentação cruzada
            self.buf_l[self.pos] = l[i] + dr * self.feedback;
            self.buf_r[self.pos] = r[i] + dl * self.feedback;
            l[i] += dl * self.mix;
            r[i] += dr * self.mix;
            self.pos = (self.pos + 1) % n;
        }
    }
    fn reset(&mut self) {
        self.buf_l.fill(0.0);
        self.buf_r.fill(0.0);
    }
}

struct Comb {
    buf: Vec<f32>,
    pos: usize,
    store: f32,
}

impl Comb {
    #[inline]
    fn process(&mut self, x: f32, feedback: f32, damp: f32) -> f32 {
        let out = self.buf[self.pos];
        self.store = out * (1.0 - damp) + self.store * damp;
        self.buf[self.pos] = x + self.store * feedback;
        self.pos = (self.pos + 1) % self.buf.len();
        out
    }
}

struct Allpass {
    buf: Vec<f32>,
    pos: usize,
}

impl Allpass {
    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let b = self.buf[self.pos];
        let out = b - x;
        self.buf[self.pos] = x + b * 0.5;
        self.pos = (self.pos + 1) % self.buf.len();
        out
    }
}

/// Reverb no estilo Freeverb (Schroeder/Moorer): 8 filtros pente + 4 passa-tudo por canal.
pub struct Reverb {
    combs: [Vec<Comb>; 2],
    allpasses: [Vec<Allpass>; 2],
    feedback: f32,
    damp: f32,
    mix: f32,
}

impl Reverb {
    pub fn new(sr: f32, size: f32, damping: f32, mix: f32) -> Self {
        const COMBS: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
        const APS: [usize; 4] = [556, 441, 341, 225];
        let scale = sr / 44100.0;
        let mk = |spread: usize| {
            let combs =
                COMBS.iter().map(|&n| Comb { buf: vec![0.0; ((n + spread) as f32 * scale) as usize], pos: 0, store: 0.0 }).collect();
            let aps = APS.iter().map(|&n| Allpass { buf: vec![0.0; ((n + spread) as f32 * scale) as usize], pos: 0 }).collect();
            (combs, aps)
        };
        let (cl, al) = mk(0);
        let (cr, ar) = mk(23);
        Reverb {
            combs: [cl, cr],
            allpasses: [al, ar],
            feedback: 0.7 + size.clamp(0.0, 1.0) * 0.28,
            damp: damping.clamp(0.0, 1.0) * 0.4,
            mix,
        }
    }
}

impl Processor for Reverb {
    fn process(&mut self, l: &mut [f32], r: &mut [f32], _: &BlockCtx) {
        for i in 0..l.len() {
            let input = (l[i] + r[i]) * 0.015;
            for (ch, out) in [(0usize, &mut l[i]), (1usize, &mut r[i])] {
                let mut acc = 0.0;
                for c in &mut self.combs[ch] {
                    acc += c.process(input, self.feedback, self.damp);
                }
                for a in &mut self.allpasses[ch] {
                    acc = a.process(acc);
                }
                *out = *out * (1.0 - self.mix * 0.5) + acc * self.mix * 3.0;
            }
        }
    }
}

pub struct Compressor {
    threshold: f32,
    ratio: f32,
    att: f32,
    rel: f32,
    makeup: f32,
    env_db: f32,
}

impl Compressor {
    pub fn new(sr: f32, threshold_db: f32, ratio: f32, attack_ms: f32, release_ms: f32, makeup_db: f32) -> Self {
        Compressor {
            threshold: threshold_db,
            ratio: ratio.max(1.0),
            att: (-1.0 / (attack_ms * 0.001 * sr)).exp(),
            rel: (-1.0 / (release_ms * 0.001 * sr)).exp(),
            makeup: db_to_gain(makeup_db),
            env_db: 0.0,
        }
    }
}

impl Processor for Compressor {
    fn process(&mut self, l: &mut [f32], r: &mut [f32], _: &BlockCtx) {
        for i in 0..l.len() {
            let level = gain_to_db(l[i].abs().max(r[i].abs()));
            let over = (level - self.threshold).max(0.0);
            let target = over - over / self.ratio; // redução em dB
            let coef = if target > self.env_db { self.att } else { self.rel };
            self.env_db = target + (self.env_db - target) * coef;
            let g = db_to_gain(-self.env_db) * self.makeup;
            l[i] *= g;
            r[i] *= g;
        }
    }
}

pub struct Distortion {
    drive: f32,
    mix: f32,
}

impl Processor for Distortion {
    fn process(&mut self, l: &mut [f32], r: &mut [f32], _: &BlockCtx) {
        for x in l.iter_mut().chain(r.iter_mut()) {
            let wet = soft_clip(*x, self.drive) * (1.0 - self.drive * 0.3);
            *x = *x * (1.0 - self.mix) + wet * self.mix;
        }
    }
}

/// Ducking sincronizado às semínimas (simula o sidechain de um kick 4x4).
pub struct Sidechain {
    amount: f32,
    release_beats: f32,
}

impl Processor for Sidechain {
    fn process(&mut self, l: &mut [f32], r: &mut [f32], ctx: &BlockCtx) {
        for i in 0..l.len() {
            let beat = ctx.beat + i as f64 / ctx.samples_per_beat;
            let phase = beat.fract() as f32; // 0 no início de cada beat
            let t = (phase / self.release_beats).min(1.0);
            // curva: desce rápido, volta suave
            let duck = 1.0 - self.amount * (1.0 - t).powi(2);
            l[i] *= duck;
            r[i] *= duck;
        }
    }
}

/// Limitador simples de pico no master (protege contra clipping; não é um maximizador).
pub struct Limiter {
    ceiling: f32,
    env: f32,
    rel: f32,
}

impl Limiter {
    pub fn new(sr: f32) -> Self {
        Limiter { ceiling: 0.97, env: 1.0, rel: (-1.0 / (0.12 * sr)).exp() }
    }
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        for i in 0..l.len() {
            let peak = l[i].abs().max(r[i].abs());
            let needed = if peak > self.ceiling { self.ceiling / peak } else { 1.0 };
            self.env = if needed < self.env { needed } else { needed + (self.env - needed) * self.rel };
            l[i] = (l[i] * self.env).clamp(-1.0, 1.0);
            r[i] = (r[i] * self.env).clamp(-1.0, 1.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> BlockCtx {
        BlockCtx { sr: 44100.0, beat: 0.0, samples_per_beat: 22050.0 }
    }

    #[test]
    fn all_effects_are_stable() {
        let effects = vec![
            Effect::Eq { low_db: -24.0, mid_db: 3.0, high_db: 6.0 },
            Effect::Lowpass { cutoff_hz: 800.0, resonance: 0.9 },
            Effect::Highpass { cutoff_hz: 200.0, resonance: 0.2 },
            Effect::Delay { time_beats: 0.75, feedback: 0.9, mix: 0.5 },
            Effect::Reverb { size: 1.0, damping: 0.2, mix: 1.0 },
            Effect::Compressor { threshold_db: -30.0, ratio: 10.0, attack_ms: 1.0, release_ms: 100.0, makeup_db: 6.0 },
            Effect::Distortion { drive: 1.0, mix: 1.0 },
            Effect::Sidechain { amount: 1.0, release_beats: 0.5 },
        ];
        let mut noise = Noise::new(7);
        for e in &effects {
            let mut p = build(e, 44100.0, 22050.0);
            for _ in 0..200 {
                let mut l: Vec<f32> = (0..512).map(|_| noise.sample() * 0.5).collect();
                let mut r = l.clone();
                p.process(&mut l, &mut r, &ctx());
                assert!(l.iter().chain(&r).all(|x| x.is_finite() && x.abs() < 20.0), "{e:?} instável");
            }
        }
    }

    #[test]
    fn limiter_caps_peaks() {
        let mut lim = Limiter::new(44100.0);
        let mut l = vec![3.0; 1000];
        let mut r = vec![-3.0; 1000];
        lim.process(&mut l, &mut r);
        assert!(l.iter().all(|x| *x <= 1.0));
        assert!(r.iter().all(|x| *x >= -1.0));
    }

    #[test]
    fn dj_filter_neutral_is_transparent() {
        let mut f = DjFilter::new(44100.0);
        let mut l = vec![0.5; 256];
        let mut r = vec![0.25; 256];
        f.process(&mut l, &mut r, 0.0);
        assert!(l.iter().all(|x| *x == 0.5));
        assert!(r.iter().all(|x| *x == 0.25));
    }
}
