//! Primitivas de DSP: conversões, ruído, filtros, envelopes, osciladores, interpolação.

use std::f32::consts::PI;

#[inline]
pub fn db_to_gain(db: f32) -> f32 {
    if db <= -96.0 { 0.0 } else { 10f32.powf(db / 20.0) }
}

#[inline]
pub fn gain_to_db(g: f32) -> f32 {
    if g <= 1e-6 { -120.0 } else { 20.0 * g.log10() }
}

/// Saturação suave normalizada (ganho ~1 para sinais pequenos).
#[inline]
pub fn soft_clip(x: f32, drive: f32) -> f32 {
    if drive <= 0.0 {
        return x;
    }
    let k = 1.0 + drive * 6.0;
    (x * k).tanh() / k.tanh()
}

/// Gerador de ruído rápido e determinístico (xorshift32).
#[derive(Clone)]
pub struct Noise(u32);

impl Noise {
    pub fn new(seed: u32) -> Self {
        Noise(seed.max(1))
    }
    #[inline]
    pub fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }
    /// Branco em -1..1
    #[inline]
    pub fn sample(&mut self) -> f32 {
        (self.next_u32() as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
}

#[derive(Clone, Copy, Debug)]
pub enum BiquadKind {
    Lowpass,
    Highpass,
    Bandpass,
    Peak,
    LowShelf,
    HighShelf,
}

/// Filtro biquad (fórmulas do "Audio EQ Cookbook" de R. Bristow-Johnson).
#[derive(Clone, Debug)]
pub struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    pub fn new(kind: BiquadKind, sr: f32, freq: f32, q: f32, gain_db: f32) -> Self {
        let mut b = Biquad { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0, z1: 0.0, z2: 0.0 };
        b.set(kind, sr, freq, q, gain_db);
        b
    }

    pub fn set(&mut self, kind: BiquadKind, sr: f32, freq: f32, q: f32, gain_db: f32) {
        let f = freq.clamp(10.0, sr * 0.49);
        let w0 = 2.0 * PI * f / sr;
        let (sw, cw) = w0.sin_cos();
        let q = q.max(0.05);
        let alpha = sw / (2.0 * q);
        let a = 10f32.powf(gain_db / 40.0);
        let (b0, b1, b2, a0, a1, a2) = match kind {
            BiquadKind::Lowpass => ((1.0 - cw) / 2.0, 1.0 - cw, (1.0 - cw) / 2.0, 1.0 + alpha, -2.0 * cw, 1.0 - alpha),
            BiquadKind::Highpass => ((1.0 + cw) / 2.0, -(1.0 + cw), (1.0 + cw) / 2.0, 1.0 + alpha, -2.0 * cw, 1.0 - alpha),
            BiquadKind::Bandpass => (alpha, 0.0, -alpha, 1.0 + alpha, -2.0 * cw, 1.0 - alpha),
            BiquadKind::Peak => (1.0 + alpha * a, -2.0 * cw, 1.0 - alpha * a, 1.0 + alpha / a, -2.0 * cw, 1.0 - alpha / a),
            BiquadKind::LowShelf => {
                let s = 2.0 * a.sqrt() * alpha;
                (
                    a * ((a + 1.0) - (a - 1.0) * cw + s),
                    2.0 * a * ((a - 1.0) - (a + 1.0) * cw),
                    a * ((a + 1.0) - (a - 1.0) * cw - s),
                    (a + 1.0) + (a - 1.0) * cw + s,
                    -2.0 * ((a - 1.0) + (a + 1.0) * cw),
                    (a + 1.0) + (a - 1.0) * cw - s,
                )
            }
            BiquadKind::HighShelf => {
                let s = 2.0 * a.sqrt() * alpha;
                (
                    a * ((a + 1.0) + (a - 1.0) * cw + s),
                    -2.0 * a * ((a - 1.0) + (a + 1.0) * cw),
                    a * ((a + 1.0) + (a - 1.0) * cw - s),
                    (a + 1.0) - (a - 1.0) * cw + s,
                    2.0 * ((a - 1.0) - (a + 1.0) * cw),
                    (a + 1.0) - (a - 1.0) * cw - s,
                )
            }
        };
        self.b0 = b0 / a0;
        self.b1 = b1 / a0;
        self.b2 = b2 / a0;
        self.a1 = a1 / a0;
        self.a2 = a2 / a0;
    }

    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        // forma direta transposta II
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }

    pub fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }
}

/// Filtro de variáveis de estado TPT (topologia de Zavalishin): estável com modulação rápida de cutoff.
#[derive(Clone, Default, Debug)]
pub struct Svf {
    ic1: f32,
    ic2: f32,
}

pub struct SvfOut {
    pub low: f32,
    pub band: f32,
    pub high: f32,
}

impl Svf {
    /// `res` 0..1 (perto de 1 = auto-oscilação controlada).
    #[inline]
    pub fn process(&mut self, x: f32, sr: f32, cutoff: f32, res: f32) -> SvfOut {
        let fc = cutoff.clamp(20.0, sr * 0.45);
        let g = (PI * fc / sr).tan();
        let k = 2.0 - 1.95 * res.clamp(0.0, 1.0);
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        let v3 = x - self.ic2;
        let v1 = a1 * self.ic1 + a2 * v3;
        let v2 = self.ic2 + a2 * self.ic1 + a3 * v3;
        self.ic1 = 2.0 * v1 - self.ic1;
        self.ic2 = 2.0 * v2 - self.ic2;
        SvfOut { low: v2, band: v1, high: x - k * v1 - v2 }
    }
}

/// Envelope ADSR linear.
#[derive(Clone, Debug)]
pub struct Adsr {
    pub attack: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
    stage: Stage,
    level: f32,
    release_step: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    Idle,
    Attack,
    Decay,
    Sustain,
    Release,
}

impl Adsr {
    pub fn new(attack: f32, decay: f32, sustain: f32, release: f32) -> Self {
        Adsr { attack, decay, sustain: sustain.clamp(0.0, 1.0), release, stage: Stage::Idle, level: 0.0, release_step: 0.0 }
    }
    pub fn gate_on(&mut self) {
        self.stage = Stage::Attack;
    }
    pub fn gate_off(&mut self, sr: f32) {
        if self.stage != Stage::Idle {
            self.stage = Stage::Release;
            self.release_step = self.level / (self.release.max(0.002) * sr);
        }
    }
    pub fn is_idle(&self) -> bool {
        self.stage == Stage::Idle
    }
    pub fn is_released(&self) -> bool {
        matches!(self.stage, Stage::Release | Stage::Idle)
    }
    #[inline]
    pub fn next(&mut self, sr: f32) -> f32 {
        match self.stage {
            Stage::Idle => self.level = 0.0,
            Stage::Attack => {
                self.level += 1.0 / (self.attack.max(0.0005) * sr);
                if self.level >= 1.0 {
                    self.level = 1.0;
                    self.stage = Stage::Decay;
                }
            }
            Stage::Decay => {
                self.level -= (1.0 - self.sustain) / (self.decay.max(0.001) * sr);
                if self.level <= self.sustain {
                    self.level = self.sustain;
                    self.stage = Stage::Sustain;
                }
            }
            Stage::Sustain => {
                self.level = self.sustain;
                if self.sustain <= 0.0 {
                    self.stage = Stage::Idle;
                }
            }
            Stage::Release => {
                self.level -= self.release_step;
                if self.level <= 0.0 {
                    self.level = 0.0;
                    self.stage = Stage::Idle;
                }
            }
        }
        self.level
    }
}

/// Correção polyBLEP para osciladores com descontinuidade (reduz aliasing).
#[inline]
pub fn poly_blep(t: f32, dt: f32) -> f32 {
    if t < dt {
        let x = t / dt;
        x + x - x * x - 1.0
    } else if t > 1.0 - dt {
        let x = (t - 1.0) / dt;
        x * x + x + x + 1.0
    } else {
        0.0
    }
}

/// Interpolação de Hermite (4 pontos) em um buffer, posição fracionária.
#[inline]
pub fn hermite(buf: &[f32], pos: f64) -> f32 {
    if pos < 0.0 {
        return 0.0;
    }
    let i = pos.floor() as isize;
    let frac = (pos - i as f64) as f32;
    let get = |k: isize| -> f32 {
        if k < 0 || k as usize >= buf.len() { 0.0 } else { buf[k as usize] }
    };
    let (xm1, x0, x1, x2) = (get(i - 1), get(i), get(i + 1), get(i + 2));
    let c = (x1 - xm1) * 0.5;
    let v = x0 - x1;
    let w = c + v;
    let a = w + v + (x2 - x0) * 0.5;
    let b = w + a;
    ((a * frac - b) * frac + c) * frac + x0
}

/// Reamostra um canal para outra taxa (Hermite, com passa-baixa simples quando reduz a taxa).
pub fn resample(input: &[f32], from_sr: u32, to_sr: u32) -> Vec<f32> {
    if from_sr == to_sr || input.is_empty() {
        return input.to_vec();
    }
    let ratio = from_sr as f64 / to_sr as f64;
    let src: Vec<f32> = if to_sr < from_sr {
        // anti-aliasing: dois biquads passa-baixa em 0.45 * nova taxa
        let mut f1 = Biquad::new(BiquadKind::Lowpass, from_sr as f32, to_sr as f32 * 0.45, 0.707, 0.0);
        let mut f2 = f1.clone();
        input.iter().map(|&x| f2.process(f1.process(x))).collect()
    } else {
        input.to_vec()
    };
    let out_len = (input.len() as u64 * to_sr as u64 / from_sr as u64) as usize;
    (0..out_len).map(|i| hermite(&src, i as f64 * ratio)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn db_roundtrip() {
        assert!((db_to_gain(-6.0) - 0.501).abs() < 0.01);
        assert!((gain_to_db(db_to_gain(-12.0)) + 12.0).abs() < 1e-3);
    }

    #[test]
    fn lowpass_attenuates_highs() {
        let sr = 44100.0;
        let mut lp = Biquad::new(BiquadKind::Lowpass, sr, 500.0, 0.707, 0.0);
        let rms = |f: f32, lp: &mut Biquad| {
            lp.reset();
            let n = 44100;
            let mut acc = 0.0;
            for i in 0..n {
                let y = lp.process((2.0 * PI * f * i as f32 / sr).sin());
                if i > 4410 {
                    acc += y * y;
                }
            }
            (acc / (n - 4410) as f32).sqrt()
        };
        assert!(rms(100.0, &mut lp) > 0.6);
        assert!(rms(8000.0, &mut lp) < 0.01);
    }

    #[test]
    fn resample_preserves_duration_and_pitch() {
        let sr_in = 48000;
        let sig: Vec<f32> = (0..48000).map(|i| (2.0 * PI * 440.0 * i as f32 / sr_in as f32).sin()).collect();
        let out = resample(&sig, sr_in, 44100);
        assert_eq!(out.len(), 44100);
        // conta cruzamentos por zero ~ 2*440
        let zc = out.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        assert!((zc as i32 - 440).abs() <= 2, "{zc}");
    }

    #[test]
    fn adsr_reaches_sustain_and_releases() {
        let sr = 1000.0;
        let mut env = Adsr::new(0.01, 0.01, 0.5, 0.01);
        env.gate_on();
        for _ in 0..50 {
            env.next(sr);
        }
        assert!((env.next(sr) - 0.5).abs() < 1e-3);
        env.gate_off(sr);
        for _ in 0..20 {
            env.next(sr);
        }
        assert!(env.is_idle());
    }
}
