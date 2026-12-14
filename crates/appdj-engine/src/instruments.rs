//! Instrumentos: bateria (one-shots sintetizados ou samples), sampler cromático e synth subtrativo.

use crate::audio::{AudioData, SampleBank};
use crate::dsp::*;
use appdj_core::model::{drum_note_voice, DrumStyle, SynthParams, Waveform, DRUM_VOICES};
use appdj_core::theory::midi_to_hz;
use std::collections::{BTreeMap, HashMap};
use std::f32::consts::{PI, TAU};
use std::sync::Arc;

/// Interface comum dos instrumentos. `render` *soma* no buffer.
pub trait Instrument: Send {
    fn note_on(&mut self, pitch: u8, velocity: f32);
    fn note_off(&mut self, pitch: u8);
    fn render(&mut self, left: &mut [f32], right: &mut [f32]);
    fn all_notes_off(&mut self);
}

// ---------------------------------------------------------------------------------------------
// One-shots (bateria e sampler)

struct OneShotVoice {
    buf_l: Arc<Vec<f32>>,
    buf_r: Arc<Vec<f32>>,
    pos: f64,
    step: f64,
    gain: f32,
    /// nota/peça que disparou (para note_off e choke)
    pitch: u8,
    /// fade-out em andamento: decremento por amostra
    fade: Option<f32>,
    level: f32,
}

impl OneShotVoice {
    fn render(&mut self, l: &mut [f32], r: &mut [f32]) -> bool {
        let len = self.buf_l.len() as f64;
        for i in 0..l.len() {
            if self.pos >= len - 1.0 {
                return false;
            }
            if let Some(step) = self.fade {
                self.level -= step;
                if self.level <= 0.0 {
                    return false;
                }
            }
            let g = self.gain * self.level;
            if self.step == 1.0 {
                let k = self.pos as usize;
                l[i] += self.buf_l[k] * g;
                r[i] += self.buf_r[k] * g;
            } else {
                l[i] += hermite(&self.buf_l, self.pos) * g;
                r[i] += hermite(&self.buf_r, self.pos) * g;
            }
            self.pos += self.step;
        }
        true
    }
}

const MAX_ONESHOT_VOICES: usize = 48;

type StereoBuf = (Arc<Vec<f32>>, Arc<Vec<f32>>);

/// Bateria: cada peça é um buffer (sintetizado na criação ou vindo de um sample da biblioteca).
pub struct Drums {
    sr: f32,
    sounds: HashMap<u8, StereoBuf>,
    voices: Vec<OneShotVoice>,
}

impl Drums {
    pub fn new(sr: f32, style: DrumStyle, samples: &BTreeMap<String, String>, bank: &SampleBank) -> Self {
        let mut sounds = HashMap::new();
        for (name, note) in DRUM_VOICES {
            let custom = samples.get(*name).and_then(|id| bank.get(id));
            let (l, r) = match custom {
                Some(data) => (data.left.clone(), data.right.clone()),
                None => {
                    let mono = synth_drum(name, style, sr);
                    (mono.clone(), mono)
                }
            };
            sounds.insert(*note, (Arc::new(l), Arc::new(r)));
        }
        Drums { sr, sounds, voices: Vec::new() }
    }
}

impl Instrument for Drums {
    fn note_on(&mut self, pitch: u8, velocity: f32) {
        let Some((l, r)) = self.sounds.get(&pitch) else { return };
        // chimbal fechado abafa o aberto
        if drum_note_voice(pitch) == Some("hat") {
            let fade = 1.0 / (0.01 * self.sr);
            for v in self.voices.iter_mut().filter(|v| drum_note_voice(v.pitch) == Some("open_hat")) {
                v.fade.get_or_insert(fade);
            }
        }
        if self.voices.len() >= MAX_ONESHOT_VOICES {
            self.voices.remove(0);
        }
        let gain = velocity.clamp(0.0, 1.0).powf(1.3);
        self.voices.push(OneShotVoice { buf_l: l.clone(), buf_r: r.clone(), pos: 0.0, step: 1.0, gain, pitch, fade: None, level: 1.0 });
    }
    fn note_off(&mut self, _pitch: u8) {}
    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.voices.retain_mut(|v| v.render(left, right));
    }
    fn all_notes_off(&mut self) {
        self.voices.clear();
    }
}

/// Sampler cromático: toca um áudio transposto pela nota.
pub struct Sampler {
    sr: f32,
    data: Option<Arc<AudioData>>,
    root: u8,
    voices: Vec<OneShotVoice>,
    l: Arc<Vec<f32>>,
    r: Arc<Vec<f32>>,
}

impl Sampler {
    pub fn new(sr: f32, data: Option<Arc<AudioData>>, root: u8) -> Self {
        let (l, r) = match &data {
            Some(d) => (Arc::new(d.left.clone()), Arc::new(d.right.clone())),
            None => (Arc::new(Vec::new()), Arc::new(Vec::new())),
        };
        Sampler { sr, data, root, voices: Vec::new(), l, r }
    }
}

impl Instrument for Sampler {
    fn note_on(&mut self, pitch: u8, velocity: f32) {
        if self.data.is_none() {
            return;
        }
        if self.voices.len() >= MAX_ONESHOT_VOICES {
            self.voices.remove(0);
        }
        let step = 2f64.powf((pitch as f64 - self.root as f64) / 12.0);
        self.voices.push(OneShotVoice {
            buf_l: self.l.clone(),
            buf_r: self.r.clone(),
            pos: 0.0,
            step,
            gain: velocity.clamp(0.0, 1.0),
            pitch,
            fade: None,
            level: 1.0,
        });
    }
    fn note_off(&mut self, pitch: u8) {
        let fade = 1.0 / (0.03 * self.sr);
        for v in self.voices.iter_mut().filter(|v| v.pitch == pitch && v.fade.is_none()) {
            v.fade = Some(fade);
        }
    }
    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.voices.retain_mut(|v| v.render(left, right));
    }
    fn all_notes_off(&mut self) {
        self.voices.clear();
    }
}

/// Sintetiza uma peça de bateria em mono.
pub fn synth_drum(name: &str, style: DrumStyle, sr: f32) -> Vec<f32> {
    let mut noise = Noise::new(0x9E37_79B9 ^ (name.len() as u32 * 7919));
    let secs = |s: f32| (s * sr) as usize;
    let lofi = style == DrumStyle::Lofi;
    let mut out: Vec<f32> = match name {
        "kick" => {
            let (f0, f1, pitch_decay, amp_decay, len) = match style {
                DrumStyle::Punchy => (170.0, 50.0, 0.035, 0.28, 0.5),
                DrumStyle::Boomy => (140.0, 44.0, 0.05, 0.9, 1.4),
                DrumStyle::Lofi => (120.0, 52.0, 0.03, 0.22, 0.4),
            };
            let mut phase = 0.0f32;
            (0..secs(len))
                .map(|i| {
                    let t = i as f32 / sr;
                    let f = f1 + (f0 - f1) * (-t / pitch_decay).exp();
                    phase += TAU * f / sr;
                    let body = phase.sin() * (-t / amp_decay).exp();
                    let click = noise.sample() * (-t / 0.0015).exp() * 0.35;
                    soft_clip(body + click, if style == DrumStyle::Boomy { 0.3 } else { 0.15 })
                })
                .collect()
        }
        "snare" => {
            let mut hp = Biquad::new(BiquadKind::Highpass, sr, 1200.0, 0.7, 0.0);
            let mut ph1 = 0.0f32;
            let mut ph2 = 0.0f32;
            (0..secs(0.35))
                .map(|i| {
                    let t = i as f32 / sr;
                    ph1 += TAU * 185.0 / sr;
                    ph2 += TAU * 330.0 / sr;
                    let tone = (ph1.sin() * 0.6 + ph2.sin() * 0.4) * (-t / 0.07).exp();
                    let n = hp.process(noise.sample()) * (-t / 0.16).exp();
                    tone * 0.55 + n * 0.75
                })
                .collect()
        }
        "clap" => {
            let mut bp = Biquad::new(BiquadKind::Bandpass, sr, 1300.0, 1.2, 0.0);
            (0..secs(0.4))
                .map(|i| {
                    let t = i as f32 / sr;
                    let bursts = [0.0f32, 0.011, 0.022];
                    let mut env = 0.0;
                    for b in bursts {
                        if t >= b {
                            env += (-(t - b) / 0.006).exp() * 0.7;
                        }
                    }
                    if t >= 0.03 {
                        env += (-(t - 0.03) / 0.13).exp() * 0.8;
                    }
                    bp.process(noise.sample()) * env * 2.2
                })
                .collect()
        }
        "hat" | "open_hat" | "crash" | "ride" | "shaker" => {
            let (freq, decay, len, attack) = match name {
                "hat" => (7500.0, 0.045, 0.2, 0.0),
                "open_hat" => (7000.0, 0.32, 0.8, 0.0),
                "crash" => (5000.0, 1.1, 2.5, 0.0),
                "ride" => (6000.0, 0.6, 1.6, 0.0),
                _ => (5500.0, 0.06, 0.25, 0.012),
            };
            let mut hp = Biquad::new(BiquadKind::Highpass, sr, freq, 0.8, 0.0);
            let mut hp2 = hp.clone();
            // aglomerado de quadradas "metálicas" (técnica clássica da 808)
            let metal = [205.3f32, 304.4, 369.6, 522.7, 540.0, 800.0];
            let mut phases = [0.0f32; 6];
            (0..secs(len))
                .map(|i| {
                    let t = i as f32 / sr;
                    let mut m = 0.0;
                    for (k, f) in metal.iter().enumerate() {
                        phases[k] = (phases[k] + f * 2.0 / sr) % 1.0;
                        m += if phases[k] < 0.5 { 1.0 } else { -1.0 };
                    }
                    let src = noise.sample() * 0.7 + m / 6.0 * 0.5;
                    let env = (-t / decay).exp() * if attack > 0.0 { (t / attack).min(1.0) } else { 1.0 };
                    hp2.process(hp.process(src)) * env * 0.9
                })
                .collect()
        }
        "tom" => {
            let mut phase = 0.0f32;
            (0..secs(0.5))
                .map(|i| {
                    let t = i as f32 / sr;
                    let f = 95.0 + 50.0 * (-t / 0.06).exp();
                    phase += TAU * f / sr;
                    phase.sin() * (-t / 0.25).exp() * 0.9
                })
                .collect()
        }
        "rim" => {
            let mut bp = Biquad::new(BiquadKind::Bandpass, sr, 1700.0, 4.0, 0.0);
            (0..secs(0.08))
                .map(|i| {
                    let t = i as f32 / sr;
                    let s = (TAU * 1700.0 * t).sin() * 0.5 + noise.sample() * 0.5;
                    bp.process(s) * (-t / 0.012).exp() * 3.0
                })
                .collect()
        }
        _ => {
            // perc / cowbell
            let mut bp = Biquad::new(BiquadKind::Bandpass, sr, 700.0, 2.0, 0.0);
            (0..secs(0.4))
                .map(|i| {
                    let t = i as f32 / sr;
                    let sq = |f: f32| if (t * f).fract() < 0.5 { 1.0 } else { -1.0 };
                    bp.process(sq(540.0) + sq(800.0)) * (-t / 0.09).exp() * 0.8
                })
                .collect()
        }
    };
    if lofi {
        let mut lp = Biquad::new(BiquadKind::Lowpass, sr, 6000.0, 0.7, 0.0);
        for s in out.iter_mut() {
            *s = soft_clip(lp.process(*s), 0.4);
        }
    }
    // normaliza o pico em ~-1 dB
    let peak = out.iter().fold(0.0f32, |m, &x| m.max(x.abs()));
    if peak > 0.0 {
        let g = 0.89 / peak;
        out.iter_mut().for_each(|x| *x *= g);
    }
    // micro fade-out para não estalar
    let n = out.len();
    let tail = (0.003 * sr) as usize;
    for k in 0..tail.min(n) {
        out[n - 1 - k] *= k as f32 / tail as f32;
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Synth subtrativo

struct SynthVoice {
    pitch: u8,
    freq: f32,
    target_freq: f32,
    velocity: f32,
    phases: Vec<f32>,
    sub_phase: f32,
    amp_env: Adsr,
    filter_env: f32,
    svf_l: Svf,
    svf_r: Svf,
    age: u64,
}

pub struct Synth {
    sr: f32,
    p: SynthParams,
    voices: Vec<SynthVoice>,
    rng: Noise,
    counter: u64,
    /// Modo mono-legato com glide (quando `glide > 0`).
    mono: bool,
    held: Vec<u8>,
}

const MAX_SYNTH_VOICES: usize = 24;

impl Synth {
    pub fn new(sr: f32, params: SynthParams) -> Self {
        let mono = params.glide > 0.0;
        Synth { sr, p: params, voices: Vec::new(), rng: Noise::new(12345), counter: 0, mono, held: Vec::new() }
    }

    fn pitch_hz(&self, pitch: u8) -> f32 {
        midi_to_hz(pitch as f32 + 12.0 * self.p.octave as f32)
    }

    fn new_voice(&mut self, pitch: u8, velocity: f32) -> SynthVoice {
        let n = self.p.unison.clamp(1, 7) as usize;
        let phases = (0..n).map(|_| (self.rng.sample() + 1.0) * 0.5).collect();
        let mut env = Adsr::new(self.p.attack, self.p.decay, self.p.sustain, self.p.release);
        env.gate_on();
        self.counter += 1;
        let f = self.pitch_hz(pitch);
        SynthVoice {
            pitch,
            freq: f,
            target_freq: f,
            velocity,
            phases,
            sub_phase: 0.0,
            amp_env: env,
            filter_env: 1.0,
            svf_l: Svf::default(),
            svf_r: Svf::default(),
            age: self.counter,
        }
    }
}

impl Instrument for Synth {
    fn note_on(&mut self, pitch: u8, velocity: f32) {
        if self.mono {
            self.held.retain(|&p| p != pitch);
            self.held.push(pitch);
            let f = self.pitch_hz(pitch);
            if let Some(v) = self.voices.iter_mut().find(|v| !v.amp_env.is_released()) {
                // legato: só desliza a altura, sem redisparar envelopes
                v.pitch = pitch;
                v.target_freq = f;
                v.velocity = velocity;
                return;
            }
            self.voices.clear();
            let v = self.new_voice(pitch, velocity);
            self.voices.push(v);
            return;
        }
        if self.voices.len() >= MAX_SYNTH_VOICES {
            // rouba a voz mais antiga
            if let Some(idx) = self.voices.iter().enumerate().min_by_key(|(_, v)| v.age).map(|(i, _)| i) {
                self.voices.remove(idx);
            }
        }
        let v = self.new_voice(pitch, velocity);
        self.voices.push(v);
    }

    fn note_off(&mut self, pitch: u8) {
        let sr = self.sr;
        if self.mono {
            self.held.retain(|&p| p != pitch);
            if let Some(&back) = self.held.last() {
                let f = self.pitch_hz(back);
                if let Some(v) = self.voices.iter_mut().find(|v| !v.amp_env.is_released()) {
                    v.pitch = back;
                    v.target_freq = f;
                }
                return;
            }
            for v in &mut self.voices {
                v.amp_env.gate_off(sr);
            }
            return;
        }
        // solta apenas uma voz com essa altura (a mais antiga ainda segurada)
        if let Some(v) = self.voices.iter_mut().filter(|v| v.pitch == pitch && !v.amp_env.is_released()).min_by_key(|v| v.age) {
            v.amp_env.gate_off(sr);
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let sr = self.sr;
        let p = &self.p;
        let n_uni = p.unison.clamp(1, 7) as usize;
        let uni_norm = 1.0 / (n_uni as f32).sqrt();
        let detunes: Vec<f32> = (0..n_uni)
            .map(|k| {
                if n_uni == 1 {
                    1.0
                } else {
                    let x = k as f32 / (n_uni - 1) as f32 * 2.0 - 1.0; // -1..1
                    2f32.powf(x * p.detune_cents * 0.5 / 1200.0)
                }
            })
            .collect();
        let pans: Vec<(f32, f32)> = (0..n_uni)
            .map(|k| {
                let x = if n_uni == 1 { 0.0 } else { k as f32 / (n_uni - 1) as f32 * 2.0 - 1.0 } * 0.8;
                let a = (x + 1.0) * PI / 4.0;
                (a.cos() * std::f32::consts::SQRT_2, a.sin() * std::f32::consts::SQRT_2)
            })
            .collect();
        let fdecay = (-1.0 / (p.filter_decay.max(0.001) * sr)).exp();
        let glide_coef = if p.glide > 0.0 { 1.0 - (-1.0 / (p.glide * sr)).exp() } else { 1.0 };
        let out_gain = db_to_gain(p.gain_db) * 0.5;

        for v in &mut self.voices {
            for i in 0..left.len() {
                let env = v.amp_env.next(sr);
                if v.amp_env.is_idle() {
                    break;
                }
                v.freq += (v.target_freq - v.freq) * glide_coef;
                let mut sl = 0.0;
                let mut sr_ = 0.0;
                for k in 0..n_uni {
                    let f = v.freq * detunes[k];
                    let dt = (f / sr).min(0.49);
                    let t = v.phases[k];
                    let s = match p.waveform {
                        Waveform::Saw => 2.0 * t - 1.0 - poly_blep(t, dt),
                        Waveform::Square => {
                            let mut s = if t < 0.5 { 1.0 } else { -1.0 };
                            s += poly_blep(t, dt);
                            s -= poly_blep((t + 0.5) % 1.0, dt);
                            s
                        }
                        Waveform::Triangle => 1.0 - 4.0 * (t - 0.5).abs(),
                        Waveform::Sine => (TAU * t).sin(),
                    };
                    v.phases[k] = (t + dt) % 1.0;
                    sl += s * pans[k].0;
                    sr_ += s * pans[k].1;
                }
                sl *= uni_norm;
                sr_ *= uni_norm;
                if p.sub_level > 0.0 {
                    v.sub_phase = (v.sub_phase + v.freq * 0.5 / sr) % 1.0;
                    let s = (TAU * v.sub_phase).sin() * p.sub_level;
                    sl += s;
                    sr_ += s;
                }
                let cutoff = p.cutoff_hz * 2f32.powf(p.filter_env_octaves * v.filter_env * (0.5 + 0.5 * v.velocity));
                v.filter_env *= fdecay;
                let yl = v.svf_l.process(sl, sr, cutoff, p.resonance).low;
                let yr = v.svf_r.process(sr_, sr, cutoff, p.resonance).low;
                let g = env * (0.35 + 0.65 * v.velocity) * out_gain;
                left[i] += soft_clip(yl, p.drive) * g;
                right[i] += soft_clip(yr, p.drive) * g;
            }
        }
        self.voices.retain(|v| !v.amp_env.is_idle());
    }

    fn all_notes_off(&mut self) {
        self.voices.clear();
        self.held.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peak(x: &[f32]) -> f32 {
        x.iter().fold(0.0, |m, v| m.max(v.abs()))
    }

    #[test]
    fn every_drum_voice_synthesizes_audio() {
        for style in [DrumStyle::Punchy, DrumStyle::Boomy, DrumStyle::Lofi] {
            for (name, _) in DRUM_VOICES {
                let s = synth_drum(name, style, 44100.0);
                assert!(!s.is_empty(), "{name}");
                let pk = peak(&s);
                assert!(pk > 0.5 && pk <= 1.0, "{name} {style:?} peak {pk}");
                assert!(s.iter().all(|x| x.is_finite()));
            }
        }
    }

    #[test]
    fn synth_presets_make_sound_and_stop() {
        for (name, _) in appdj_core::model::SYNTH_PRESETS {
            let mut s = Synth::new(44100.0, SynthParams::preset(name).unwrap());
            s.note_on(57, 0.9);
            let mut l = vec![0.0; 4410];
            let mut r = vec![0.0; 4410];
            s.render(&mut l, &mut r);
            assert!(peak(&l) > 0.01, "{name} silencioso");
            assert!(peak(&l) < 2.0, "{name} muito alto: {}", peak(&l));
            s.note_off(57);
            for _ in 0..200 {
                l.fill(0.0);
                r.fill(0.0);
                s.render(&mut l, &mut r);
            }
            assert!(s.voices.is_empty(), "{name} não liberou a voz");
        }
    }

    #[test]
    fn mono_glide_keeps_single_voice() {
        let mut s = Synth::new(44100.0, SynthParams::preset("acid_bass").unwrap());
        s.note_on(45, 1.0);
        s.note_on(48, 1.0);
        assert_eq!(s.voices.len(), 1);
        s.note_off(48);
        assert_eq!(s.voices[0].pitch, 45);
    }
}
