//! Análise de áudio: BPM, fase do beat, tonalidade, loudness e curva de energia por compasso.
//!
//! Métodos clássicos (sem IA): fluxo espectral + autocorrelação para BPM, cromagrama + perfis de
//! Krumhansl-Kessler para tonalidade. Funciona bem em música eletrônica com batida marcada;
//! em material sem pulso claro a confiança vem baixa e deve ser tratada como palpite.

use crate::audio::AudioData;
use crate::dsp::{gain_to_db, Biquad, BiquadKind};
use appdj_core::model::Analysis;
use appdj_core::theory::{Key, Mode};
use rustfft::num_complex::Complex;
use rustfft::FftPlanner;

const ANALYSIS_SR: u32 = 11025;

pub fn analyze(audio: &AudioData) -> Analysis {
    let mono_full = audio.mono();
    let peak = mono_full.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    let rms = (mono_full.iter().map(|x| x * x).sum::<f32>() / mono_full.len().max(1) as f32).sqrt();
    let mono = decimate(&mono_full, audio.sample_rate);

    let tempo = estimate_tempo(&mono);
    let key = estimate_key(&mono);

    let energy_per_bar = match tempo {
        Some(t) => energy_per_bar(&mono_full, audio.sample_rate, t.bpm, t.first_beat_secs),
        None => Vec::new(),
    };
    Analysis {
        bpm: tempo.map(|t| t.bpm),
        bpm_confidence: tempo.map(|t| t.confidence).unwrap_or(0.0),
        first_beat_secs: tempo.map(|t| t.first_beat_secs).unwrap_or(0.0),
        key: key.map(|(k, _)| k.to_string()),
        camelot: key.map(|(k, _)| k.camelot()),
        key_confidence: key.map(|(_, c)| c).unwrap_or(0.0),
        peak_db: gain_to_db(peak),
        rms_db: gain_to_db(rms),
        energy_per_bar,
    }
}

/// Reduz para ~11 kHz mono com filtro anti-aliasing.
fn decimate(x: &[f32], sr: u32) -> Vec<f32> {
    if sr <= ANALYSIS_SR {
        return x.to_vec();
    }
    crate::dsp::resample(x, sr, ANALYSIS_SR)
}

#[derive(Clone, Copy, Debug)]
pub struct Tempo {
    pub bpm: f64,
    pub first_beat_secs: f64,
    pub confidence: f32,
}

const HOP: usize = 128;
const WIN: usize = 1024;

/// Envelope de "novidade" (fluxo espectral em magnitude logarítmica), uma amostra por HOP.
fn onset_envelope(x: &[f32]) -> Vec<f32> {
    if x.len() < WIN * 2 {
        return Vec::new();
    }
    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(WIN);
    let window: Vec<f32> = (0..WIN).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / WIN as f32).cos()).collect();
    let n_frames = (x.len() - WIN) / HOP;
    let bins = WIN / 2;
    let mut prev = vec![0.0f32; bins];
    let mut env = Vec::with_capacity(n_frames);
    let mut buf = vec![Complex::new(0.0, 0.0); WIN];
    for f in 0..n_frames {
        let off = f * HOP;
        for i in 0..WIN {
            buf[i] = Complex::new(x[off + i] * window[i], 0.0);
        }
        fft.process(&mut buf);
        let mut flux = 0.0;
        for b in 1..bins {
            let mag = (1.0 + 100.0 * buf[b].norm()).ln();
            let d = mag - prev[b];
            if d > 0.0 {
                flux += d;
            }
            prev[b] = mag;
        }
        env.push(flux);
    }
    // remove a tendência lenta (média móvel de ~0,5 s) e retifica
    let w = 22;
    let mut out = vec![0.0; env.len()];
    let mut acc: f32 = env.iter().take(w).sum();
    for i in 0..env.len() {
        if i + w < env.len() {
            acc += env[i + w];
        }
        if i > w {
            acc -= env[i - w - 1];
        }
        let count = (i + w).min(env.len() - 1) - i.saturating_sub(w) + 1;
        out[i] = (env[i] - acc / count as f32).max(0.0);
    }
    out
}

/// Soma do envelope em uma grade de período `period` (em quadros) e fase `phase`.
fn comb_score(env: &[f32], period: f64, phase: f64) -> f32 {
    let mut s = 0.0;
    let mut t = phase;
    let mut n = 0;
    while (t as usize) + 1 < env.len() {
        let i = t.floor() as usize;
        let frac = (t - i as f64) as f32;
        s += env[i] * (1.0 - frac) + env[i + 1] * frac;
        t += period;
        n += 1;
    }
    if n == 0 { 0.0 } else { s / n as f32 }
}

pub fn estimate_tempo(x: &[f32]) -> Option<Tempo> {
    let env = onset_envelope(x);
    let fps = ANALYSIS_SR as f64 / HOP as f64;
    if env.len() < (fps * 4.0) as usize {
        return None; // menos de ~4 s: pouco material
    }
    let mean = env.iter().sum::<f32>() / env.len() as f32;
    if mean <= 1e-6 {
        return None;
    }

    // 1) autocorrelação para candidatos entre 70 e 180 BPM, com preferência suave por ~120
    let lag_min = (fps * 60.0 / 180.0).floor() as usize;
    let lag_max = (fps * 60.0 / 70.0).ceil() as usize;
    let ac = |lag: usize| -> f32 {
        let n = env.len() - lag;
        let mut s = 0.0;
        for i in 0..n {
            s += env[i] * env[i + lag];
        }
        s / n as f32
    };
    let zero = ac(0).max(1e-9);
    let mut best = (0usize, f32::MIN);
    for lag in lag_min..=lag_max {
        let bpm = fps * 60.0 / lag as f64;
        let prior = (-(bpm / 120.0).log2().powi(2) / (2.0 * 0.5f64.powi(2))).exp() as f32;
        // reforça com o dobro do período (compassos regulares)
        let v = (ac(lag) + 0.5 * ac((lag * 2).min(env.len() - 1))) * (0.5 + 0.5 * prior);
        if v > best.1 {
            best = (lag, v);
        }
    }
    let coarse_bpm = fps * 60.0 / best.0 as f64;

    // 2) refinamento fino com filtro-pente sobre a música inteira (±3%), passo 0,01 BPM
    let mut fine = (coarse_bpm, 0.0f32, 0.0f64);
    let mut bpm = coarse_bpm * 0.97;
    while bpm <= coarse_bpm * 1.03 {
        let period = fps * 60.0 / bpm;
        let mut best_phase = (0.0, 0.0f32);
        let steps = 16;
        for k in 0..steps {
            let ph = period * k as f64 / steps as f64;
            let s = comb_score(&env, period, ph);
            if s > best_phase.1 {
                best_phase = (ph, s);
            }
        }
        if best_phase.1 > fine.1 {
            fine = (bpm, best_phase.1, best_phase.0);
        }
        bpm += 0.01;
    }
    let mut bpm = fine.0;
    if (bpm - bpm.round()).abs() < 0.15 {
        bpm = bpm.round(); // música eletrônica quase sempre tem BPM inteiro
    }
    let period = fps * 60.0 / bpm;

    // 3) fase precisa (sub-quadro)
    let mut phase = (0.0, 0.0f32);
    let steps = 64;
    for k in 0..steps {
        let ph = period * k as f64 / steps as f64;
        let s = comb_score(&env, period, ph);
        if s > phase.1 {
            phase = (ph, s);
        }
    }
    // A fase do fluxo espectral tem um viés (depende da janela e do ataque do som). Refinamos no domínio
    // do tempo com um envelope de ataque de ~3 ms, procurando ±60 ms em torno da estimativa.
    let coarse_secs = (phase.0 * HOP as f64 + WIN as f64 / 2.0) / ANALYSIS_SR as f64;
    let period_secs = 60.0 / bpm;
    let mut first_beat_secs = refine_phase(x, coarse_secs, period_secs).rem_euclid(period_secs);
    if period_secs - first_beat_secs < 0.02 {
        first_beat_secs = 0.0; // beat poucos ms antes do início do arquivo: é o beat do instante zero
    }

    let confidence = ((ac(best.0) / zero).clamp(0.0, 1.0) * 1.5).min(1.0);
    Some(Tempo { bpm: (bpm * 100.0).round() / 100.0, first_beat_secs, confidence })
}

const FINE_HOP: usize = 32; // ~2,9 ms a 11025 Hz

/// Envelope de ataque: derivada positiva do log da energia em quadros curtos (passa-alta tira o sub).
fn attack_envelope(x: &[f32]) -> Vec<f32> {
    let mut hp = Biquad::new(BiquadKind::Highpass, ANALYSIS_SR as f32, 150.0, 0.7, 0.0);
    let y: Vec<f32> = x.iter().map(|&s| hp.process(s)).collect();
    let frames: Vec<f32> = y.chunks(FINE_HOP).map(|c| (c.iter().map(|v| v * v).sum::<f32>() / c.len() as f32 + 1e-10).ln()).collect();
    let mut env = vec![0.0; frames.len()];
    for i in 1..frames.len() {
        env[i] = (frames[i] - frames[i - 1]).max(0.0);
    }
    env
}

fn refine_phase(x: &[f32], coarse_secs: f64, period_secs: f64) -> f64 {
    let env = attack_envelope(x);
    let fps = ANALYSIS_SR as f64 / FINE_HOP as f64;
    let period = period_secs * fps;
    let center = coarse_secs * fps;
    let span = (0.06 * fps).ceil() as i64;
    let mut best = (coarse_secs, f32::MIN);
    for d in -span..=span {
        let ph = (center + d as f64).rem_euclid(period);
        let s = comb_score(&env, period, ph);
        if s > best.1 {
            // o quadro i mede a subida entre i-1 e i: o ataque começa no início do quadro i-1
            best = (((ph - 1.0).max(0.0)) / fps, s);
        }
    }
    best.0
}

// Perfis de Krumhansl-Kessler (1982).
const MAJOR_PROFILE: [f32; 12] = [6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88];
const MINOR_PROFILE: [f32; 12] = [6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17];

fn pearson(a: &[f32; 12], b: &[f32; 12]) -> f32 {
    let ma = a.iter().sum::<f32>() / 12.0;
    let mb = b.iter().sum::<f32>() / 12.0;
    let (mut num, mut da, mut db) = (0.0, 0.0, 0.0);
    for i in 0..12 {
        num += (a[i] - ma) * (b[i] - mb);
        da += (a[i] - ma).powi(2);
        db += (b[i] - mb).powi(2);
    }
    if da <= 0.0 || db <= 0.0 { 0.0 } else { num / (da * db).sqrt() }
}

pub fn chromagram(x: &[f32]) -> Option<[f32; 12]> {
    const N: usize = 4096;
    const HOP_K: usize = 2048;
    if x.len() < N {
        return None;
    }
    let sr = ANALYSIS_SR as f32;
    // tira o grave muito baixo (kick) que confunde a estimativa
    let mut hp = Biquad::new(BiquadKind::Highpass, sr, 70.0, 0.7, 0.0);
    let x: Vec<f32> = x.iter().map(|&s| hp.process(s)).collect();
    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(N);
    let window: Vec<f32> = (0..N).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / N as f32).cos()).collect();
    // mapeia bin -> classe de altura (75 Hz .. 2,5 kHz)
    let bin_pc: Vec<Option<usize>> = (0..N / 2)
        .map(|b| {
            let f = b as f32 * sr / N as f32;
            if !(75.0..=2500.0).contains(&f) {
                return None;
            }
            let midi = 69.0 + 12.0 * (f / 440.0).log2();
            Some((midi.round() as i32).rem_euclid(12) as usize)
        })
        .collect();
    let mut chroma = [0.0f32; 12];
    let mut buf = vec![Complex::new(0.0, 0.0); N];
    let mut mags = vec![0.0f32; N / 2];
    let mut off = 0;
    while off + N <= x.len() {
        for i in 0..N {
            buf[i] = Complex::new(x[off + i] * window[i], 0.0);
        }
        fft.process(&mut buf);
        for (b, m) in mags.iter_mut().enumerate() {
            *m = buf[b].norm();
        }
        // Só picos espectrais tonais: máximo local e bem acima da média da vizinhança.
        // Isso descarta ruído de banda larga (chimbais, palmas, reverb), que achataria o cromagrama.
        let mut frame = [0.0f32; 12];
        const NB: usize = 12;
        for b in NB..(N / 2 - NB) {
            let Some(pc) = bin_pc[b] else { continue };
            let m = mags[b];
            if m <= mags[b - 1] || m < mags[b + 1] {
                continue;
            }
            let local: f32 = mags[b - NB..=b + NB].iter().sum::<f32>() / (2 * NB + 1) as f32;
            if m > local * 2.5 {
                frame[pc] += (m - local).sqrt();
            }
        }
        let sum: f32 = frame.iter().sum();
        if sum > 1e-6 {
            for i in 0..12 {
                chroma[i] += frame[i] / sum;
            }
        }
        off += HOP_K;
    }
    Some(chroma)
}

pub fn estimate_key(x: &[f32]) -> Option<(Key, f32)> {
    let chroma = chromagram(x)?;
    if chroma.iter().sum::<f32>() <= 0.0 {
        return None;
    }
    let mut scores: Vec<(Key, f32)> = Vec::with_capacity(24);
    for tonic in 0..12u8 {
        for (mode, profile) in [(Mode::Major, &MAJOR_PROFILE), (Mode::Minor, &MINOR_PROFILE)] {
            let mut rotated = [0.0f32; 12];
            for i in 0..12 {
                rotated[(i + tonic as usize) % 12] = profile[i];
            }
            scores.push((Key { tonic, mode }, pearson(&chroma, &rotated)));
        }
    }
    scores.sort_by(|a, b| b.1.total_cmp(&a.1));
    let (best, s1) = scores[0];
    let s2 = scores[1].1;
    // confiança: correlação do vencedor, penalizada quando o segundo colocado está muito perto
    // (o segundo costuma ser a relativa maior/menor, que compartilha as mesmas notas)
    let margin = ((s1 - s2) / 0.15).clamp(0.0, 1.0);
    let confidence = (s1.clamp(0.0, 1.0) * (0.5 + 0.5 * margin)).clamp(0.0, 1.0);
    Some((best, confidence))
}

fn energy_per_bar(x: &[f32], sr: u32, bpm: f64, first_beat: f64) -> Vec<f32> {
    let bar_len = (sr as f64 * 60.0 / bpm * 4.0) as usize;
    let start = (first_beat * sr as f64) as usize;
    if bar_len == 0 || start >= x.len() {
        return Vec::new();
    }
    x[start..]
        .chunks(bar_len)
        .take(1024)
        .filter(|c| c.len() > bar_len / 2)
        .map(|c| {
            let rms = (c.iter().map(|v| v * v).sum::<f32>() / c.len() as f32).sqrt();
            (gain_to_db(rms) * 10.0).round() / 10.0
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::SampleBank;
    use crate::render::render_range;
    use appdj_core::ops::{apply_all, Op};
    use appdj_core::Project;

    fn song(bpm: f64, chords: &str, bars: u32) -> AudioData {
        let ops: Vec<Op> = serde_json::from_str(&format!(
            r#"[
            {{"op":"add_track","id":"d","kind":"drums"}},
            {{"op":"add_drum_pattern","track":"d","bar":1,"bars":{bars},"steps":{{"kick":"x...x...x...x...","hat":"..x...x...x...x.","clap":"....x.......x..."}}}},
            {{"op":"add_track","id":"p","kind":"synth","preset":"keys"}},
            {{"op":"add_chords","track":"p","bar":1,"chords":{chords},"style":"pulse","repeat":{rep}}},
            {{"op":"add_track","id":"b","kind":"synth","preset":"sub_bass"}},
            {{"op":"add_chords","track":"b","bar":1,"chords":{chords},"style":"bass_offbeat","repeat":{rep}}}
        ]"#,
            rep = bars / 4
        ))
        .unwrap();
        let p = apply_all(&Project::new("t", bpm), &ops).unwrap();
        let sr = 22050;
        let bank = SampleBank::new(sr);
        let (l, r) = render_range(&p, &bank, 0.0, Some(bars as f64 * 4.0));
        AudioData { sample_rate: sr, source_channels: 2, left: l, right: r }
    }

    #[test]
    fn detects_tempo_and_key_of_rendered_song() {
        let audio = song(128.0, r#"["Am","Dm","Em","Am"]"#, 16);
        let a = analyze(&audio);
        let bpm = a.bpm.expect("deveria detectar BPM");
        assert!((bpm - 128.0).abs() < 0.5, "bpm {bpm}");
        // primeiro beat no início (tolerância de ~30 ms)
        assert!(a.first_beat_secs < 0.03 || (a.first_beat_secs - 60.0 / 128.0).abs() < 0.03, "fase {}", a.first_beat_secs);
        assert_eq!(a.key.as_deref(), Some("A minor"), "{a:?}");
        assert_eq!(a.camelot.as_deref(), Some("8A"));
        assert_eq!(a.energy_per_bar.len(), 16);
    }

    #[test]
    fn detects_other_tempo_and_major_key() {
        let audio = song(100.0, r#"["G","C","D","G"]"#, 16);
        let a = analyze(&audio);
        let bpm = a.bpm.unwrap();
        assert!((bpm - 100.0).abs() < 0.5, "bpm {bpm}");
        assert_eq!(a.key.as_deref(), Some("G major"), "{a:?}");
    }

    #[test]
    fn silence_has_no_tempo() {
        let audio = AudioData { sample_rate: 22050, source_channels: 1, left: vec![0.0; 22050 * 8], right: vec![0.0; 22050 * 8] };
        let a = analyze(&audio);
        assert!(a.bpm.is_none());
    }
}

#[cfg(test)]
mod phase_tests {
    use super::*;

    /// Cliques curtos em posições conhecidas: o primeiro beat detectado deve bater com o offset.
    #[test]
    fn beat_phase_matches_click_offsets() {
        let sr = 44100u32;
        for (bpm, offset) in [(120.0f64, 0.25f64), (128.0, 0.0), (100.0, 0.41), (140.0, 0.1)] {
            let len = sr as usize * 20;
            let mut x = vec![0.0f32; len];
            let mut noise = crate::dsp::Noise::new(3);
            let period = 60.0 / bpm;
            let mut t = offset;
            while t < 19.5 {
                let i0 = (t * sr as f64) as usize;
                for k in 0..(0.03 * sr as f64) as usize {
                    let env = (-(k as f32) / (0.005 * sr as f32)).exp();
                    x[i0 + k] += noise.sample() * env;
                }
                t += period;
            }
            let audio = AudioData { sample_rate: sr, source_channels: 1, left: x.clone(), right: x };
            let a = analyze(&audio);
            let found = a.first_beat_secs;
            let err = (found - offset).abs().min((found - offset - period).abs()).min((found + period - offset).abs());
            println!("bpm {bpm} offset {offset}: bpm {:?} first beat {found:.4} err {err:.4}", a.bpm);
            assert!((a.bpm.unwrap() - bpm).abs() < 0.2);
            assert!(err < 0.012, "fase errada: esperado {offset}, achou {found}");
            assert!(found <= offset + 0.012, "primeiro beat deve ser o mais cedo: {found} vs {offset}");
        }
    }
}
