//! Extração de características: transforma áudio qualquer em números e transcrições.
//!
//! - `profile`: medidas de timbre/dinâmica de um trecho (para referências e comparação).
//! - `detect_onsets` + `classify_percussion` + `transcribe_drums`: beatbox -> passos de bateria.
//! - `track_pitch` + `transcribe_notes`: cantarolar -> notas.
//!
//! São heurísticas clássicas de DSP (fluxo espectral, YIN, k-means em 1 dimensão),
//! não modelos treinados. Funcionam bem com gravações limpas; com ruído de fundo,
//! microfone ruim ou sons de boca ambíguos, espere ter de corrigir algumas notas.

use crate::audio::AudioData;
use crate::dsp::resample;
use appdj_core::profile::{BAND_EDGES_HZ, DrumTranscript, NoteTranscript, Profile, TranscribedNote};
use rustfft::{FftPlanner, num_complex::Complex};
use std::collections::BTreeMap;
use std::f32::consts::PI;

/// Taxa de trabalho da extração (suficiente até 11 kHz).
pub const FEAT_SR: u32 = 22050;
const WIN: usize = 1024;
const HOP: usize = 256;
/// Envelope fino para localizar ataques: RMS em 64 amostras a cada 32 (~1,5 ms).
const ENV_WIN: usize = 64;
const ENV_HOP: usize = 32;

fn db(x: f32) -> f32 {
    20.0 * x.max(1e-9).log10()
}

fn hann(n: usize) -> Vec<f32> {
    (0..n).map(|i| 0.5 - 0.5 * (2.0 * PI * i as f32 / n as f32).cos()).collect()
}

/// Mono na taxa de trabalho, do trecho [start, end) em segundos.
pub fn mono_segment(audio: &AudioData, start_secs: f64, end_secs: Option<f64>) -> Vec<f32> {
    let sr = audio.sample_rate as f64;
    let a = ((start_secs.max(0.0) * sr) as usize).min(audio.frames());
    let b = end_secs.map(|e| ((e * sr) as usize).min(audio.frames())).unwrap_or(audio.frames()).max(a);
    let mono: Vec<f32> = audio.left[a..b].iter().zip(&audio.right[a..b]).map(|(l, r)| 0.5 * (l + r)).collect();
    resample(&mono, audio.sample_rate, FEAT_SR)
}

/// Espectro de potência médio com FFT longa (boa resolução nos graves).
fn average_power_spectrum(x: &[f32], n: usize) -> Vec<f32> {
    let w = hann(n);
    let fft = FftPlanner::<f32>::new().plan_fft_forward(n);
    let mut acc = vec![0.0f32; n / 2];
    let mut count = 0;
    let hop = n / 2;
    let mut start = 0;
    loop {
        let mut buf: Vec<Complex<f32>> = (0..n).map(|i| Complex::new(x.get(start + i).copied().unwrap_or(0.0) * w[i], 0.0)).collect();
        fft.process(&mut buf);
        for (a, c) in acc.iter_mut().zip(&buf[..n / 2]) {
            *a += c.norm_sqr();
        }
        count += 1;
        start += hop;
        if start + n / 2 >= x.len() {
            break;
        }
    }
    acc.iter_mut().for_each(|a| *a /= count as f32);
    acc
}

/// Energia por banda (dB relativos ao total) e centroide espectral.
fn bands_and_centroid(power: &[f32], bin_hz: f32) -> (Vec<f32>, f32) {
    let mut bands = vec![0.0f32; BAND_EDGES_HZ.len() - 1];
    let (mut total, mut weighted) = (0.0f32, 0.0f32);
    for (k, &p) in power.iter().enumerate().skip(1) {
        let f = k as f32 * bin_hz;
        if !(BAND_EDGES_HZ[0]..BAND_EDGES_HZ[BAND_EDGES_HZ.len() - 1]).contains(&f) {
            continue;
        }
        let b = BAND_EDGES_HZ.windows(2).position(|w| f >= w[0] && f < w[1]).unwrap_or(0);
        bands[b] += p;
        total += p;
        weighted += p * f;
    }
    if total <= 1e-12 {
        return (vec![-120.0; bands.len()], 0.0);
    }
    let rel = bands.iter().map(|b| 10.0 * (b / total).max(1e-12).log10()).collect();
    (rel, weighted / total)
}

/// Pico mais forte entre 30 e 150 Hz, se o grave for relevante no trecho.
fn low_peak(power: &[f32], bin_hz: f32) -> Option<f32> {
    let lo = (30.0 / bin_hz).ceil() as usize;
    let hi = ((150.0 / bin_hz) as usize).min(power.len().saturating_sub(2));
    if lo + 1 >= hi {
        return None;
    }
    let total: f32 = power.iter().sum();
    let low: f32 = power[lo..=hi].iter().sum();
    if total <= 0.0 || low / total < 0.05 {
        return None;
    }
    let k = (lo..=hi).max_by(|&a, &b| power[a].total_cmp(&power[b]))?;
    // interpolação parabólica em dB
    let (a, b, c) = (db(power[k - 1].sqrt()), db(power[k].sqrt()), db(power[k + 1].sqrt()));
    let denom = a - 2.0 * b + c;
    let delta = if denom.abs() > 1e-6 { (0.5 * (a - c) / denom).clamp(-0.5, 0.5) } else { 0.0 };
    Some((k as f32 + delta) * bin_hz)
}

fn median(v: &mut [f32]) -> Option<f32> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    Some(v[v.len() / 2])
}

/// Mede um trecho de áudio. `end_secs = None` vai até o fim.
pub fn profile(audio: &AudioData, start_secs: f64, end_secs: Option<f64>) -> Profile {
    let x = mono_segment(audio, start_secs, end_secs);
    profile_mono(&x)
}

/// Igual a `profile`, para um sinal mono já na taxa `FEAT_SR`.
pub fn profile_mono(x: &[f32]) -> Profile {
    let duration_secs = x.len() as f64 / FEAT_SR as f64;
    let rms = (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt();
    let peak = x.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    const N: usize = 8192;
    let power = average_power_spectrum(x, N);
    let bin_hz = FEAT_SR as f32 / N as f32;
    let (bands_db, centroid_hz) = bands_and_centroid(&power, bin_hz);
    let onsets = detect_onsets(x);
    let mut attacks: Vec<f32> = onsets.iter().map(|o| o.attack_ms).collect();
    let mut decays: Vec<f32> = onsets.iter().map(|o| o.decay_ms).collect();
    let mono = AudioData { sample_rate: FEAT_SR, source_channels: 1, left: x.to_vec(), right: x.to_vec() };
    let an = if duration_secs >= 4.0 { Some(crate::analysis::analyze(&mono)) } else { None };
    Profile {
        duration_secs,
        rms_db: db(rms),
        peak_db: db(peak),
        centroid_hz,
        bands_db,
        onsets_per_sec: if duration_secs > 0.0 { (onsets.len() as f64 / duration_secs) as f32 } else { 0.0 },
        attack_ms: median(&mut attacks),
        decay_ms: median(&mut decays),
        low_peak_hz: low_peak(&power, bin_hz),
        // só o que tiver confiança razoável: chute errado atrapalha a IA mais do que ajuda
        tempo_bpm: an.as_ref().filter(|a| a.bpm_confidence >= 0.6).and_then(|a| a.bpm),
        key: an.filter(|a| a.key_confidence >= 0.5).and_then(|a| a.key),
    }
}

/// Um ataque (início de som) e as medidas do som que ele inicia.
#[derive(Debug, Clone, PartialEq)]
pub struct Onset {
    /// Segundos desde o início do sinal.
    pub time: f64,
    pub peak_db: f32,
    pub centroid_hz: f32,
    /// Fração da energia abaixo de 250 Hz.
    pub low_ratio: f32,
    /// Fração da energia acima de 4 kHz.
    pub high_ratio: f32,
    pub attack_ms: f32,
    pub decay_ms: f32,
}

fn fine_envelope(x: &[f32]) -> Vec<f32> {
    envelope(x, ENV_WIN)
}

/// RMS em janelas de `win` amostras, um valor a cada `ENV_HOP`.
fn envelope(x: &[f32], win: usize) -> Vec<f32> {
    let n = x.len().saturating_sub(win) / ENV_HOP + 1;
    (0..n)
        .map(|i| {
            let s = &x[i * ENV_HOP..(i * ENV_HOP + win).min(x.len())];
            (s.iter().map(|v| v * v).sum::<f32>() / s.len().max(1) as f32).sqrt()
        })
        .collect()
}

/// Janela do envelope usado para decidir se o volume subiu: ~23 ms, mais longa que
/// o período de uma voz grave (senão o RMS oscila com a fase da onda).
const SMOOTH_WIN: usize = 512;

/// Fluxo espectral (log) por quadro de `HOP` amostras, somado por banda
/// (graves <200 Hz, médios até 2 kHz, agudos): cada banda é normalizada pelo seu
/// máximo, senão sons de ruído largo (caixa, hi-hat), que mexem em centenas de
/// bins, escondem o kick, que mexe em poucos. Devolve também a energia por quadro.
fn spectral_flux(x: &[f32]) -> (Vec<f32>, Vec<f32>) {
    let w = hann(WIN);
    let fft = FftPlanner::<f32>::new().plan_fft_forward(WIN);
    let bin_hz = FEAT_SR as f32 / WIN as f32;
    let band_of = |k: usize| {
        let f = k as f32 * bin_hz;
        if f < 200.0 {
            0
        } else if f < 2000.0 {
            1
        } else {
            2
        }
    };
    let frames = if x.len() > WIN { (x.len() - WIN) / HOP + 1 } else { 1 };
    let mut prev = vec![0.0f32; WIN / 2];
    let mut per_band: [Vec<f32>; 3] = std::array::from_fn(|_| Vec::with_capacity(frames));
    let mut energy = Vec::with_capacity(frames);
    for t in 0..frames {
        let mut buf: Vec<Complex<f32>> = (0..WIN).map(|i| Complex::new(x.get(t * HOP + i).copied().unwrap_or(0.0) * w[i], 0.0)).collect();
        fft.process(&mut buf);
        let mut f = [0.0f32; 3];
        let mut e = 0.0;
        for (k, c) in buf[..WIN / 2].iter().enumerate().skip(1) {
            let m = (1.0 + 100.0 * c.norm()).ln();
            f[band_of(k)] += (m - prev[k]).max(0.0);
            prev[k] = m;
            e += c.norm_sqr();
        }
        for b in 0..3 {
            per_band[b].push(f[b]);
        }
        energy.push(e);
    }
    // o quadro 0 (comparado com silêncio) fica fora dos máximos
    let maxes: [f32; 3] = std::array::from_fn(|b| per_band[b].iter().skip(1).cloned().fold(0.0f32, f32::max));
    let overall = maxes.iter().cloned().fold(0.0f32, f32::max);
    // banda quase sem atividade não é amplificada mais que 10x (evita inflar ruído)
    let scale: [f32; 3] = std::array::from_fn(|b| 1.0 / maxes[b].max(0.1 * overall).max(1e-9));
    let flux = (0..frames).map(|t| (0..3).map(|b| per_band[b][t] * scale[b]).sum()).collect();
    (flux, energy)
}

/// RMS em janelas de `win` amostras que **terminam** em `k * ENV_HOP`: o valor só
/// sobe quando o som novo já entrou na janela, então o índice da maior subida
/// marca o ataque, e janelas "antes" e "depois" de um ponto não se sobrepõem.
fn envelope_ending(x: &[f32], win: usize) -> Vec<f32> {
    let mut prefix = vec![0.0f64; x.len() + 1];
    for (i, v) in x.iter().enumerate() {
        prefix[i + 1] = prefix[i] + (*v as f64) * (*v as f64);
    }
    (0..=x.len() / ENV_HOP)
        .map(|k| {
            let end = (k * ENV_HOP).min(x.len());
            let start = end.saturating_sub(win);
            if end == start { 0.0 } else { ((prefix[end] - prefix[start]) / (end - start) as f64).sqrt() as f32 }
        })
        .collect()
}

/// Envelopes por banda: sinal todo, graves (<200 Hz), médios (200 Hz–2 kHz) e agudos (>2 kHz).
/// Separar em bandas é o que permite achar um "tss" por cima de um baixo sustentado.
struct BandEnvelopes {
    /// Para localizar o ataque (janelas curtas; nos graves, longa o bastante para não oscilar com a onda).
    fine: [Vec<f32>; 4],
    /// Para decidir se o volume subiu de verdade (~12–23 ms).
    smooth: [Vec<f32>; 4],
    smooth_win: [usize; 4],
    max_fine: [f32; 4],
    max_smooth: [f32; 4],
}

impl BandEnvelopes {
    fn new(x: &[f32]) -> BandEnvelopes {
        use crate::dsp::{Biquad, BiquadKind};
        let sr = FEAT_SR as f32;
        let filt = |kinds: &[(BiquadKind, f32)]| -> Vec<f32> {
            let mut fs: Vec<Biquad> = kinds.iter().map(|(k, f)| Biquad::new(*k, sr, *f, 0.707, 0.0)).collect();
            x.iter().map(|v| fs.iter_mut().fold(*v, |acc, f| f.process(acc))).collect()
        };
        let low = filt(&[(BiquadKind::Lowpass, 200.0), (BiquadKind::Lowpass, 200.0)]);
        let mid = filt(&[(BiquadKind::Highpass, 200.0), (BiquadKind::Lowpass, 2000.0)]);
        let high = filt(&[(BiquadKind::Highpass, 2000.0), (BiquadKind::Highpass, 2000.0)]);
        let sig: [&[f32]; 4] = [x, &low, &mid, &high];
        let fine_win = [128, 512, 128, 64];
        let smooth_win = [SMOOTH_WIN, SMOOTH_WIN, SMOOTH_WIN / 2, SMOOTH_WIN / 2];
        let fine: [Vec<f32>; 4] = std::array::from_fn(|i| envelope_ending(sig[i], fine_win[i]));
        let smooth: [Vec<f32>; 4] = std::array::from_fn(|i| envelope_ending(sig[i], smooth_win[i]));
        let mx = |v: &Vec<f32>| v.iter().cloned().fold(0.0f32, f32::max);
        let max_fine = std::array::from_fn(|i| mx(&fine[i]));
        let max_smooth = std::array::from_fn(|i| mx(&smooth[i]));
        BandEnvelopes { fine, smooth, smooth_win, max_fine, max_smooth }
    }

    /// Índice (em passos de `ENV_HOP`) da maior subida, somando as bandas em escala log.
    fn locate(&self, ka: usize, kb: usize) -> usize {
        let score = |k: usize| -> f32 {
            (0..4)
                .map(|i| {
                    let eps = 0.02 * self.max_fine[i] + 1e-9;
                    ((self.fine[i][k] + eps) / (self.fine[i][k - 1] + eps)).ln().max(0.0)
                })
                .sum()
        };
        (ka.max(1)..=kb).max_by(|&a, &b| score(a).total_cmp(&score(b))).unwrap_or(ka)
    }

    /// Um ataque de verdade faz o volume subir em relação aos ~40 ms anteriores, no
    /// sinal todo ou em alguma banda relevante: um kick sobre um baixo sustentado sobe
    /// nos médios (o estalo), um "tss" sobre o "tum" que ainda soa sobe nos agudos.
    /// Vibrato, oscilações dentro de uma nota e o fim de um som não sobem.
    fn is_new_attack(&self, k: usize) -> bool {
        let steps = |secs: f64| (secs * FEAT_SR as f64 / ENV_HOP as f64).ceil() as usize;
        let rise = |i: usize| -> (f32, f32) {
            let v = &self.smooth[i];
            // depois: até 30 ms além de a janela inteira ter passado o ataque
            let b = (k + steps(0.03) + self.smooth_win[i] / ENV_HOP).min(v.len());
            if b <= k {
                return (0.0, 0.0);
            }
            let peak = v[k..b].iter().cloned().fold(0.0f32, f32::max);
            // antes: janelas que terminam até 40 ms antes do ataque
            let a = k.saturating_sub(steps(0.04));
            let floor = if a < k { v[a..k].iter().cloned().fold(f32::MAX, f32::min) } else { 0.0 };
            (peak / floor.max(1e-6), peak)
        };
        if rise(0).0 >= 1.6 {
            return true;
        }
        (1..4).any(|i| {
            let (r, peak) = rise(i);
            // banda relevante no sinal (não só ruído de fundo) e forte neste ponto
            let relevant = self.max_smooth[i] >= 0.03 * self.max_smooth[0] && peak >= 0.1 * self.max_smooth[i];
            relevant && r >= 1.6
        })
    }
}

/// Detecta ataques e mede cada som (timbre, ataque, decaimento).
pub fn detect_onsets(x: &[f32]) -> Vec<Onset> {
    if x.len() < WIN {
        return Vec::new();
    }
    let (flux, energy) = spectral_flux(x);
    let env = fine_envelope(x);
    let bands = BandEnvelopes::new(x);
    // o quadro 0 (comparado com silêncio) fica fora do máximo: senão vira a referência e esconde os outros
    let max_flux = flux.iter().skip(1).cloned().fold(0.0f32, f32::max);
    let max_energy = energy.iter().cloned().fold(0.0f32, f32::max);
    if max_flux <= 0.0 || max_energy <= 0.0 {
        return Vec::new();
    }
    let min_gap = (0.06 * FEAT_SR as f64 / HOP as f64).ceil() as usize; // 60 ms
    let mut peaks: Vec<usize> = Vec::new();
    for t in 0..flux.len() {
        let lo = t.saturating_sub(10);
        let hi = (t + 10).min(flux.len() - 1);
        let mut win: Vec<f32> = flux[lo..=hi].to_vec();
        let thr = median(&mut win).unwrap_or(0.0) + 0.1 * max_flux;
        let local_max = (t.saturating_sub(3)..=(t + 3).min(flux.len() - 1)).all(|k| flux[k] <= flux[t]);
        // o som que começa aqui precisa ter energia (ignora ruído de fundo)
        let e_after = energy[t..(t + 3).min(energy.len())].iter().cloned().fold(0.0f32, f32::max);
        // -40 dB do máximo; no quadro 0, -20 dB (um som forte logo no início, não ruído de fundo)
        let loud = e_after > max_energy * if t == 0 { 1e-2 } else { 1e-4 };
        if flux[t] > thr && local_max && loud {
            match peaks.last() {
                Some(&p) if t - p < min_gap => {
                    if flux[t] > flux[p] {
                        *peaks.last_mut().unwrap() = t;
                    }
                }
                _ => peaks.push(t),
            }
        }
    }

    // localiza cada ataque (maior subida por banda) e confere se é um som novo
    let mut sample_starts: Vec<usize> = Vec::with_capacity(peaks.len());
    let n_env = bands.fine[0].len();
    for &t in &peaks {
        // o quadro de fluxo cobre [t·HOP, t·HOP + WIN): procura com um pouco de folga
        let ka = (t * HOP).saturating_sub(HOP) / ENV_HOP;
        let kb = ((t * HOP + WIN + HOP) / ENV_HOP).min(n_env - 1);
        if ka >= kb {
            continue;
        }
        let k = bands.locate(ka, kb);
        // a janela termina em k·ENV_HOP: o som começou no passo anterior
        let pos = k.saturating_sub(1) * ENV_HOP;
        if sample_starts.last().is_none_or(|&p| pos > p + (0.03 * FEAT_SR as f64) as usize) && bands.is_new_attack(k) {
            sample_starts.push(pos);
        }
    }

    let n_fft = 2048;
    const NEW_ENERGY_MARGIN: f32 = 4.0;
    let w = hann(n_fft);
    let fft = FftPlanner::<f32>::new().plan_fft_forward(n_fft);
    let bin_hz = FEAT_SR as f32 / n_fft as f32;
    let max_len = (0.25 * FEAT_SR as f64) as usize;
    let mut out = Vec::with_capacity(sample_starts.len());
    for (i, &s) in sample_starts.iter().enumerate() {
        let next = sample_starts.get(i + 1).copied().unwrap_or(x.len());
        let end = next.min(s + max_len).min(x.len());
        if end <= s + 32 {
            continue;
        }
        let seg = &x[s..end];
        let len = seg.len().min(n_fft);
        // espectro de um trecho de `len` amostras começando em `from` (janela de Hann esticada)
        let spectrum = |from: usize| -> Vec<f32> {
            let mut buf: Vec<Complex<f32>> = (0..n_fft)
                .map(|k| Complex::new(if k < len { x.get(from + k).copied().unwrap_or(0.0) * w[k * n_fft / len.max(1)] } else { 0.0 }, 0.0))
                .collect();
            fft.process(&mut buf);
            buf[..n_fft / 2].iter().map(|c| c.norm_sqr()).collect()
        };
        let after = spectrum(s);
        // só a energia nova: o que já soava antes (a cauda de um kick longo, um baixo
        // sustentado) sai da conta, senão um hi-hat por cima dele parece grave
        let before = if s >= len { spectrum(s - len) } else { vec![0.0; n_fft / 2] };
        let (mut tot, mut low, mut high, mut wsum) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for k in 1..n_fft / 2 {
            let f = k as f32 * bin_hz;
            // margem de 4x (6 dB): flutuações do que já soava (batimento entre a cauda de um
            // kick e um baixo sustentado, vazamento entre bins) não contam como ataque novo
            let p = (after[k] - NEW_ENERGY_MARGIN * before[k]).max(0.0);
            tot += p;
            wsum += p * f;
            if f < 250.0 {
                low += p;
            }
            if f >= 4000.0 {
                high += p;
            }
        }
        if tot <= 0.0 {
            continue;
        }
        // ataque e decaimento no envelope fino (o decaimento pode passar do próximo ataque: até 1 s)
        let e0 = s / ENV_HOP;
        let e_peak_end = (end / ENV_HOP).min(env.len());
        let (pk_idx, pk) = (e0..e_peak_end).map(|k| (k, env[k])).fold((e0, 0.0f32), |m, v| if v.1 > m.1 { v } else { m });
        let decay_end = ((s + FEAT_SR as usize) / ENV_HOP).min(env.len());
        let mut d = pk_idx;
        while d < decay_end && env[d] > pk * 0.1 {
            d += 1;
        }
        let peak_amp = seg.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        out.push(Onset {
            time: s as f64 / FEAT_SR as f64,
            peak_db: db(peak_amp),
            centroid_hz: wsum / tot,
            low_ratio: low / tot,
            high_ratio: high / tot,
            attack_ms: ((pk_idx - e0) * ENV_HOP) as f32 * 1000.0 / FEAT_SR as f32,
            decay_ms: ((d - pk_idx) * ENV_HOP) as f32 * 1000.0 / FEAT_SR as f32,
        });
    }
    out
}

/// Classifica cada ataque como "kick", "snare" ou "hat" pelo timbre.
///
/// Agrupa os sons pelo brilho (log do centroide) com k-means de até 3 grupos,
/// porque cada pessoa faz os sons de um jeito: o "tum" de um pode ser mais agudo
/// que o de outro. Grupos parecidos (menos de ~0,7 oitava) são fundidos. Depois
/// nomeia do mais grave ao mais agudo, conferindo com limites absolutos.
pub fn classify_percussion(onsets: &[Onset]) -> Vec<&'static str> {
    if onsets.is_empty() {
        return Vec::new();
    }
    let feat: Vec<f32> = onsets.iter().map(|o| o.centroid_hz.max(20.0).log2() - 1.5 * o.low_ratio).collect();
    // início pelos pontos mais afastados (o mais grave, o mais agudo e o mais longe
    // dos dois): começar por percentis pode pôr dois centros no grupo mais numeroso
    let lo = feat.iter().cloned().fold(f32::MAX, f32::min);
    let hi = feat.iter().cloned().fold(f32::MIN, f32::max);
    let mid =
        feat.iter().cloned().max_by(|a, b| (a - lo).abs().min((a - hi).abs()).total_cmp(&(b - lo).abs().min((b - hi).abs()))).unwrap_or(lo);
    let mut centers = vec![lo, mid, hi];
    centers.sort_by(|a, b| a.total_cmp(b));
    centers.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    for _ in 0..20 {
        let mut sums = vec![(0.0f32, 0usize); centers.len()];
        for &f in &feat {
            let c = nearest(&centers, f);
            sums[c].0 += f;
            sums[c].1 += 1;
        }
        let next: Vec<f32> = sums.iter().zip(&centers).filter(|(s, _)| s.1 > 0).map(|(s, _)| s.0 / s.1 as f32).collect();
        if next == centers {
            break;
        }
        centers = next;
    }
    centers.sort_by(|a, b| a.total_cmp(b));
    centers.dedup_by(|a, b| (*a - *b).abs() < 0.7);

    let hz = |c: f32| 2f32.powf(c);
    let names: Vec<&'static str> = match centers.len() {
        1 => vec![absolute_class(hz(centers[0]))],
        2 => {
            let (lo, hi) = (absolute_class(hz(centers[0])), absolute_class(hz(centers[1])));
            if lo == hi {
                // mesmo rótulo absoluto: o mais grave desce/o mais agudo sobe um degrau
                match lo {
                    "kick" => vec!["kick", "snare"],
                    "snare" => vec!["kick", "hat"],
                    _ => vec!["snare", "hat"],
                }
            } else {
                vec![lo, hi]
            }
        }
        _ => vec!["kick", "snare", "hat"],
    };
    feat.iter().map(|&f| names[nearest(&centers, f)]).collect()
}

fn nearest(centers: &[f32], f: f32) -> usize {
    centers.iter().enumerate().min_by(|a, b| (a.1 - f).abs().total_cmp(&(b.1 - f).abs())).map(|(i, _)| i).unwrap_or(0)
}

/// Rótulo pelo brilho absoluto (o valor do grupo já vem descontado do peso dos graves).
fn absolute_class(hz: f32) -> &'static str {
    if hz < 700.0 {
        "kick"
    } else if hz < 3500.0 {
        "snare"
    } else {
        "hat"
    }
}

/// Opções de grade para transcrever.
#[derive(Debug, Clone, Copy)]
pub struct Grid {
    pub bpm: f64,
    pub beats_per_bar: u32,
    /// Passos por beat (4 = semicolcheias, 2 = colcheias).
    pub steps_per_beat: u32,
}

/// Monta o padrão de bateria. O primeiro ataque é o "1" do primeiro compasso.
pub fn transcribe_drums(onsets: &[Onset], labels: &[&str], grid: Grid) -> Option<DrumTranscript> {
    let origin = onsets.first()?.time;
    let step = 60.0 / grid.bpm / grid.steps_per_beat as f64;
    let per_bar = (grid.steps_per_beat * grid.beats_per_bar) as usize;
    let idx: Vec<usize> = onsets.iter().map(|o| ((o.time - origin) / step).round().max(0.0) as usize).collect();
    let last = *idx.iter().max()?;
    let bars = last / per_bar + 1;
    let total = bars * per_bar;

    // intensidade relativa à mediana de cada peça
    let mut by_voice: BTreeMap<&str, Vec<f32>> = BTreeMap::new();
    for (o, l) in onsets.iter().zip(labels) {
        by_voice.entry(l).or_default().push(o.peak_db);
    }
    let medians: BTreeMap<&str, f32> = by_voice.into_iter().map(|(k, mut v)| (k, median(&mut v).unwrap_or(0.0))).collect();

    let mut grid_steps: BTreeMap<String, Vec<(char, f32)>> = BTreeMap::new();
    for ((o, l), i) in onsets.iter().zip(labels).zip(&idx) {
        let rel = o.peak_db - medians[l];
        let mark = if rel >= 3.0 {
            'X'
        } else if rel <= -9.0 {
            'o'
        } else {
            'x'
        };
        let row = grid_steps.entry(l.to_string()).or_insert_with(|| vec![('.', f32::MIN); total]);
        if o.peak_db > row[*i].1 {
            row[*i] = (mark, o.peak_db);
        }
    }
    Some(DrumTranscript {
        steps_per_beat: grid.steps_per_beat,
        bars: bars as u32,
        steps: grid_steps.into_iter().map(|(k, v)| (k, v.into_iter().map(|(c, _)| c).collect())).collect(),
    })
}

/// Versão simplificada: só colcheias, sem notas fracas.
pub fn simplify_drums(t: &DrumTranscript) -> DrumTranscript {
    let mut steps = BTreeMap::new();
    for (voice, s) in &t.steps {
        let chars: Vec<char> = s.chars().collect();
        let mut out = vec!['.'; chars.len()];
        let stride = (t.steps_per_beat / 2).max(1) as usize;
        for (i, &c) in chars.iter().enumerate() {
            if c == 'X' || c == 'x' {
                let j = ((i + stride / 2) / stride * stride).min(chars.len() - 1);
                if out[j] != 'X' {
                    out[j] = c;
                }
            }
        }
        let st: String = out.into_iter().collect();
        if st.chars().any(|c| c != '.') {
            steps.insert(voice.clone(), st);
        }
    }
    DrumTranscript { steps_per_beat: t.steps_per_beat, bars: t.bars, steps }
}

/// Altura estimada num quadro de análise.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PitchFrame {
    pub time: f64,
    /// Frequência fundamental, se o quadro for "cantado" (periódico).
    pub hz: Option<f32>,
    pub rms: f32,
}

/// Rastreia a altura com o algoritmo YIN (de Cheveigné & Kawahara, 2002),
/// com a função diferença calculada por FFT. Faixa: 30–1000 Hz (até o sub-grave).
pub fn track_pitch(x: &[f32]) -> Vec<PitchFrame> {
    const W: usize = 1024;
    const N: usize = 4096;
    const THRESHOLD: f32 = 0.15;
    let sr = FEAT_SR as f32;
    let tau_min = (sr / 1000.0) as usize;
    let tau_max = ((sr / 30.0) as usize).min(W - 1);
    if x.len() < 2 * W {
        return Vec::new();
    }
    let mut prefix = vec![0.0f64; x.len() + 1];
    for (i, v) in x.iter().enumerate() {
        prefix[i + 1] = prefix[i] + (*v as f64) * (*v as f64);
    }
    let max_rms = {
        let env = fine_envelope(x);
        env.iter().cloned().fold(0.0f32, f32::max)
    };
    let mut planner = FftPlanner::<f32>::new();
    let fwd = planner.plan_fft_forward(N);
    let inv = planner.plan_fft_inverse(N);
    let mut out = Vec::new();
    let mut t = 0;
    while t + 2 * W <= x.len() {
        let frame = &x[t..t + 2 * W];
        let rms = (((prefix[t + W] - prefix[t]) / W as f64) as f32).sqrt();
        let time = (t + W / 2) as f64 / sr as f64;
        if rms < 1e-3 || rms < 0.05 * max_rms {
            out.push(PitchFrame { time, hz: None, rms });
            t += HOP;
            continue;
        }
        let mut a: Vec<Complex<f32>> = (0..N).map(|i| Complex::new(if i < W { frame[i] } else { 0.0 }, 0.0)).collect();
        let mut b: Vec<Complex<f32>> = (0..N).map(|i| Complex::new(if i < 2 * W { frame[i] } else { 0.0 }, 0.0)).collect();
        fwd.process(&mut a);
        fwd.process(&mut b);
        let mut c: Vec<Complex<f32>> = a.iter().zip(&b).map(|(x, y)| x.conj() * y).collect();
        inv.process(&mut c);
        let r = |tau: usize| c[tau].re / N as f32;
        let e = |tau: usize| (prefix[t + tau + W] - prefix[t + tau]) as f32;
        let e0 = e(0);
        // diferença normalizada cumulativa (CMNDF)
        let mut dprime = vec![1.0f32; tau_max + 1];
        let mut running = 0.0f32;
        for (tau, dp) in dprime.iter_mut().enumerate().skip(1) {
            let d = (e0 + e(tau) - 2.0 * r(tau)).max(0.0);
            running += d;
            *dp = if running > 0.0 { d * tau as f32 / running } else { 1.0 };
        }
        let mut best = None;
        let mut tau = tau_min;
        while tau < tau_max {
            if dprime[tau] < THRESHOLD {
                while tau + 1 < tau_max && dprime[tau + 1] < dprime[tau] {
                    tau += 1;
                }
                best = Some(tau);
                break;
            }
            tau += 1;
        }
        let hz = best.map(|tau| {
            let (y0, y1, y2) = (dprime[tau - 1], dprime[tau], dprime[tau + 1]);
            let denom = y0 - 2.0 * y1 + y2;
            let shift = if denom.abs() > 1e-9 { (0.5 * (y0 - y2) / denom).clamp(-0.5, 0.5) } else { 0.0 };
            sr / (tau as f32 + shift)
        });
        out.push(PitchFrame { time, hz, rms });
        t += HOP;
    }
    out
}

/// Para onde levar as notas cantadas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Register {
    /// Mantém a oitava cantada.
    AsSung,
    /// Leva a mediana das notas para perto desta nota MIDI (por oitavas).
    Center(u8),
}

fn hz_to_midi(hz: f32) -> f32 {
    69.0 + 12.0 * (hz / 440.0).log2()
}

/// Transforma a altura rastreada em notas na grade.
/// `scale`: classes de altura permitidas (ex.: escala da tonalidade do projeto); fora dela, a nota vai para a vizinha.
/// `onset_times`: ataques detectados, para separar notas repetidas ("da-da-da").
pub fn transcribe_notes(
    frames: &[PitchFrame],
    onset_times: &[f64],
    grid: Grid,
    scale: Option<&[u8]>,
    register: Register,
) -> Option<NoteTranscript> {
    struct Seg {
        start: f64,
        end: f64,
        midis: Vec<f32>,
        rms: f32,
    }
    let frame_dur = HOP as f64 / FEAT_SR as f64;
    let mut segs: Vec<Seg> = Vec::new();
    let mut cur: Option<Seg> = None;
    let mut gap = 0;
    let mut onset_iter = 0usize;
    for f in frames {
        // um ataque entre o quadro anterior e este fecha a nota atual
        let mut crossed = false;
        while onset_iter < onset_times.len() && onset_times[onset_iter] <= f.time {
            if onset_times[onset_iter] > f.time - frame_dur {
                crossed = true;
            }
            onset_iter += 1;
        }
        match f.hz.map(hz_to_midi) {
            Some(m) => {
                gap = 0;
                let split = match &cur {
                    Some(c) => {
                        let mut ms = c.midis.clone();
                        let med = median(&mut ms).unwrap_or(m);
                        (m - med).abs() > 0.8 || (crossed && c.midis.len() >= 3)
                    }
                    None => false,
                };
                if split {
                    segs.extend(cur.take());
                }
                let c = cur.get_or_insert(Seg { start: f.time - frame_dur / 2.0, end: f.time, midis: Vec::new(), rms: 0.0 });
                c.midis.push(m);
                c.end = f.time + frame_dur / 2.0;
                c.rms = c.rms.max(f.rms);
            }
            None => {
                gap += 1;
                if gap > 1 {
                    segs.extend(cur.take());
                }
            }
        }
    }
    segs.extend(cur.take());
    segs.retain(|s| s.end - s.start >= 0.06 && s.midis.len() >= 3);
    let origin = segs.first()?.start;

    let step = 60.0 / grid.bpm / grid.steps_per_beat as f64;
    let beats_per_step = 1.0 / grid.steps_per_beat as f64;
    let max_rms = segs.iter().map(|s| s.rms).fold(0.0f32, f32::max).max(1e-9);
    let mut pitches: Vec<i32> = segs
        .iter()
        .map(|s| {
            let mut ms = s.midis.clone();
            median(&mut ms).unwrap_or(60.0).round() as i32
        })
        .collect();
    if let Some(pcs) = scale
        && !pcs.is_empty()
    {
        for p in &mut pitches {
            if !pcs.contains(&(p.rem_euclid(12) as u8)) {
                // vizinha mais próxima na escala (empate: para cima)
                let up = (1..=6).find(|d| pcs.contains(&((*p + d).rem_euclid(12) as u8))).unwrap_or(12);
                let down = (1..=6).find(|d| pcs.contains(&((*p - d).rem_euclid(12) as u8))).unwrap_or(12);
                *p += if up <= down { up } else { -down };
            }
        }
    }
    if let Register::Center(center) = register {
        let mut sorted = pitches.clone();
        sorted.sort();
        let med = sorted[sorted.len() / 2];
        let shift = ((center as i32 - med) as f32 / 12.0).round() as i32 * 12;
        pitches.iter_mut().for_each(|p| *p += shift);
    }

    let mut notes: Vec<TranscribedNote> = Vec::new();
    for (s, p) in segs.iter().zip(pitches) {
        let a = ((s.start - origin) / step).round() as i64;
        let b = (((s.end - origin) / step).round() as i64).max(a + 1);
        let n = TranscribedNote {
            beat: a as f64 * beats_per_step,
            pitch: p.clamp(0, 127) as u8,
            length: (b - a) as f64 * beats_per_step,
            velocity: (0.6 + 0.4 * (s.rms / max_rms)).clamp(0.1, 1.0),
        };
        // monofônico: a nota anterior termina onde esta começa
        if let Some(prev) = notes.last_mut() {
            if prev.beat == n.beat {
                if n.length > prev.length {
                    *prev = n;
                }
                continue;
            }
            if prev.beat + prev.length > n.beat {
                prev.length = n.beat - prev.beat;
            }
        }
        notes.push(n);
    }
    let end_beat = notes.iter().map(|n| n.beat + n.length).fold(0.0, f64::max);
    let bars = ((end_beat / grid.beats_per_bar as f64).ceil() as u32).max(1);
    Some(NoteTranscript { bars, notes })
}

/// Versão simplificada: grade de colcheias e notas repetidas emendadas.
pub fn simplify_notes(t: &NoteTranscript) -> NoteTranscript {
    let mut out: Vec<TranscribedNote> = Vec::new();
    for n in &t.notes {
        let beat = (n.beat * 2.0).round() / 2.0;
        let end = ((n.beat + n.length) * 2.0).round() / 2.0;
        let length = (end - beat).max(0.5);
        if let Some(prev) = out.last_mut() {
            if prev.beat == beat {
                continue;
            }
            if prev.pitch == n.pitch && (prev.beat + prev.length - beat).abs() < 1e-9 {
                prev.length += length;
                continue;
            }
            if prev.beat + prev.length > beat {
                prev.length = beat - prev.beat;
            }
        }
        out.push(TranscribedNote { beat, pitch: n.pitch, length, velocity: n.velocity });
    }
    NoteTranscript { bars: t.bars, notes: out }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::{Biquad, BiquadKind, Noise};

    const SR: f32 = FEAT_SR as f32;

    /// "Tum": grave curto com estalo de lábios.
    fn kick(len: usize, noise: &mut Noise) -> Vec<f32> {
        (0..len)
            .map(|i| {
                let t = i as f32 / SR;
                let env = (-t / 0.06).exp();
                let f = 70.0 + 80.0 * (-t / 0.02).exp();
                0.8 * env * (2.0 * PI * f * t).sin() + 0.1 * (-t / 0.004).exp() * noise.sample()
            })
            .collect()
    }

    /// "Pá"/"k": ruído na região média.
    fn snare(len: usize, noise: &mut Noise) -> Vec<f32> {
        let mut bp = Biquad::new(BiquadKind::Bandpass, SR, 1800.0, 1.0, 0.0);
        (0..len).map(|i| 1.2 * (-(i as f32 / SR) / 0.07).exp() * bp.process(noise.sample())).collect()
    }

    /// "Tss": ruído agudo.
    fn hat(len: usize, noise: &mut Noise) -> Vec<f32> {
        let mut hp = Biquad::new(BiquadKind::Highpass, SR, 6500.0, 0.707, 0.0);
        (0..len).map(|i| 0.5 * (-(i as f32 / SR) / 0.03).exp() * hp.process(noise.sample())).collect()
    }

    /// Beatbox sintético a 100 BPM com imprecisão humana (±15 ms) e silêncio inicial.
    fn beatbox() -> Vec<f32> {
        let bpm = 100.0;
        let step = 60.0 / bpm / 4.0;
        let lead = 0.4;
        let mut x = vec![0.0f32; (SR * (lead + 2.0 * 16.0 * step + 1.0)) as usize];
        let mut noise = Noise::new(7);
        let jitter = [0.0, 0.012, -0.01, 0.015, -0.014, 0.006, -0.004, 0.011];
        let mut n = 0;
        // 2 compassos: kick 0,8 (+10 no 2º), snare 4,12, hat nas colcheias livres
        for bar in 0..2 {
            for s in 0..16 {
                let kind = match s {
                    0 | 8 => Some("kick"),
                    10 if bar == 1 => Some("kick"),
                    4 | 12 => Some("snare"),
                    2 | 6 | 14 => Some("hat"),
                    _ => None,
                };
                let Some(kind) = kind else { continue };
                let t = lead + (bar * 16 + s) as f32 * step + jitter[n % jitter.len()];
                n += 1;
                let sig = match kind {
                    "kick" => kick(4000, &mut noise),
                    "snare" => snare(4000, &mut noise),
                    _ => hat(2500, &mut noise),
                };
                let start = (t * SR) as usize;
                for (i, v) in sig.into_iter().enumerate() {
                    if let Some(o) = x.get_mut(start + i) {
                        *o += v;
                    }
                }
            }
        }
        // ruído de fundo leve (-50 dB)
        for v in &mut x {
            *v += 0.003 * noise.sample();
        }
        x
    }

    #[test]
    fn beatbox_becomes_the_right_drum_pattern() {
        let x = beatbox();
        let onsets = detect_onsets(&x);
        assert_eq!(onsets.len(), 15, "{onsets:#?}");
        assert!((onsets[0].time - 0.4).abs() < 0.01, "primeiro ataque em {}", onsets[0].time);
        let labels = classify_percussion(&onsets);
        let t = transcribe_drums(&onsets, &labels, Grid { bpm: 100.0, beats_per_bar: 4, steps_per_beat: 4 }).unwrap();
        assert_eq!(t.bars, 2);
        let clean = |s: &str| s.replace(['X', 'o'], "x");
        assert_eq!(clean(&t.steps["kick"]), "x.......x.......x.......x.x.....", "{t:?}");
        assert_eq!(clean(&t.steps["snare"]), "....x.......x.......x.......x...", "{t:?}");
        assert_eq!(clean(&t.steps["hat"]), "..x...x.......x...x...x.......x.", "{t:?}");
    }

    /// Mixagem: baixo sustentado, kicks com cauda longa e hi-hats por cima da cauda
    /// (o caso de um render de bateria sintetizada). Antes, os hi-hats sumiam ou
    /// viravam "kick" porque o timbre medido era o da cauda do kick.
    #[test]
    fn hats_over_kick_tails_and_sustained_bass_are_found_and_labeled() {
        let bpm = 124.0f32;
        let beat = 60.0 / bpm;
        let len = (SR * 8.0 * beat) as usize + 4000;
        let mut x: Vec<f32> = (0..len).map(|i| 0.35 * (2.0 * PI * 41.2 * i as f32 / SR).sin()).collect();
        let mut noise = Noise::new(5);
        for b in 0..8 {
            let k0 = (b as f32 * beat * SR) as usize;
            // cauda longa até quase o próximo beat, com fade (sem corte seco)
            let n = (0.47 * SR) as usize;
            let fade = (0.03 * SR) as usize;
            for i in 0..n {
                let t = i as f32 / SR;
                let f = 55.0 + 100.0 * (-t / 0.02).exp();
                let g = ((n - i) as f32 / fade as f32).min(1.0);
                if let Some(v) = x.get_mut(k0 + i) {
                    *v += 0.7 * g * (-t / 0.25).exp() * (2.0 * PI * f * t).sin();
                }
            }
            let h0 = ((b as f32 + 0.5) * beat * SR) as usize;
            for (i, v) in hat(2500, &mut noise).into_iter().enumerate() {
                if let Some(o) = x.get_mut(h0 + i) {
                    *o += 0.6 * v;
                }
            }
        }
        let onsets = detect_onsets(&x);
        let labels = classify_percussion(&onsets);
        let kicks = labels.iter().filter(|l| **l == "kick").count();
        let hats = labels.iter().filter(|l| **l == "hat").count();
        assert_eq!(
            (onsets.len(), kicks, hats),
            (16, 8, 8),
            "{:?}",
            onsets.iter().zip(&labels).map(|(o, l)| (format!("{:.3}", o.time), *l, o.centroid_hz as i32)).collect::<Vec<_>>()
        );
        let t = transcribe_drums(&onsets, &labels, Grid { bpm: bpm as f64, beats_per_bar: 4, steps_per_beat: 4 }).unwrap();
        assert_eq!(t.steps["kick"].replace(['X', 'o'], "x"), "x...x...x...x...x...x...x...x...");
        assert_eq!(t.steps["hat"].replace(['X', 'o'], "x"), "..x...x...x...x...x...x...x...x.");
    }

    #[test]
    fn simplified_drums_snap_to_eighths() {
        let t = DrumTranscript {
            steps_per_beat: 4,
            bars: 1,
            steps: BTreeMap::from([("kick".into(), "x..x.o..x.......".into()), ("hat".into(), ".o..............".into())]),
        };
        let s = simplify_drums(&t);
        assert_eq!(s.steps["kick"], "x...x...x.......");
        assert!(!s.steps.contains_key("hat"), "só notas fracas: some");
    }

    /// Voz cantarolada sintética: harmônicos, vibrato, pequenas pausas.
    fn hum(midis: &[(f32, f32, f32)], bpm: f32) -> Vec<f32> {
        let beat = 60.0 / bpm;
        let lead = 0.3;
        let total = midis.iter().map(|(_, b, l)| b + l).fold(0.0, f32::max);
        let mut x = vec![0.0f32; (SR * (lead + total * beat + 0.5)) as usize];
        let mut noise = Noise::new(3);
        for &(m, b, l) in midis {
            let f0 = 440.0 * 2f32.powf((m - 69.0) / 12.0);
            let start = ((lead + b * beat) * SR) as usize;
            let len = ((l * beat - 0.04) * SR) as usize;
            let mut phase = 0.0f32;
            for i in 0..len {
                let t = i as f32 / SR;
                let vib = 1.0 + 0.008 * (2.0 * PI * 5.5 * t).sin();
                phase += 2.0 * PI * f0 * vib / SR;
                let env = (t / 0.02).min(1.0) * ((len - i) as f32 / (0.02 * SR)).min(1.0);
                let v = 0.5 * phase.sin() + 0.25 * (2.0 * phase).sin() + 0.12 * (3.0 * phase).sin();
                x[start + i] += 0.5 * env * v;
            }
        }
        for v in &mut x {
            *v += 0.002 * noise.sample();
        }
        x
    }

    #[test]
    fn humming_becomes_notes_in_key_and_register() {
        // A3 C4 E4 G4 (semínimas) e E4 longa, a 100 BPM
        let x = hum(&[(57.0, 0.0, 1.0), (60.0, 1.0, 1.0), (64.0, 2.0, 1.0), (67.0, 3.0, 1.0), (64.0, 4.0, 2.0)], 100.0);
        let frames = track_pitch(&x);
        let onsets: Vec<f64> = detect_onsets(&x).iter().map(|o| o.time).collect();
        let grid = Grid { bpm: 100.0, beats_per_bar: 4, steps_per_beat: 4 };
        let am: Vec<u8> = appdj_core::theory::Key::parse("A minor").unwrap().scale_pitch_classes();
        let t = transcribe_notes(&frames, &onsets, grid, Some(&am), Register::AsSung).unwrap();
        let got: Vec<(f64, u8, f64)> = t.notes.iter().map(|n| (n.beat, n.pitch, n.length)).collect();
        assert_eq!(got, vec![(0.0, 57, 1.0), (1.0, 60, 1.0), (2.0, 64, 1.0), (3.0, 67, 1.0), (4.0, 64, 2.0)], "{t:?}");
        assert_eq!(t.bars, 2);
        // como baixo: leva para perto de E2 (40); a mediana cantada é E4 (64), então desce 2 oitavas
        let bass = transcribe_notes(&frames, &onsets, grid, Some(&am), Register::Center(40)).unwrap();
        assert_eq!(bass.notes[0].pitch, 33);
    }

    #[test]
    fn repeated_syllables_on_one_pitch_stay_separate_notes() {
        let x = hum(&[(62.0, 0.0, 0.5), (62.0, 0.5, 0.5), (62.0, 1.0, 0.5), (62.0, 1.5, 0.5)], 110.0);
        let frames = track_pitch(&x);
        let onsets: Vec<f64> = detect_onsets(&x).iter().map(|o| o.time).collect();
        let t =
            transcribe_notes(&frames, &onsets, Grid { bpm: 110.0, beats_per_bar: 4, steps_per_beat: 4 }, None, Register::AsSung).unwrap();
        assert_eq!(t.notes.len(), 4, "{t:?}");
        assert!(t.notes.iter().all(|n| n.pitch == 62));
    }

    #[test]
    fn off_key_notes_snap_into_the_scale() {
        // C#4 cantado em A menor vai para a vizinha da escala (D4, empate para cima)
        let x = hum(&[(61.0, 0.0, 1.0)], 100.0);
        let frames = track_pitch(&x);
        let am: Vec<u8> = appdj_core::theory::Key::parse("Am").unwrap().scale_pitch_classes();
        let t =
            transcribe_notes(&frames, &[], Grid { bpm: 100.0, beats_per_bar: 4, steps_per_beat: 4 }, Some(&am), Register::AsSung).unwrap();
        assert_eq!(t.notes[0].pitch, 62, "{t:?}");
    }

    #[test]
    fn profile_measures_brightness_low_end_and_compares() {
        use appdj_core::profile::compare;
        let x = beatbox();
        let p = profile_mono(&x);
        assert!(p.onsets_per_sec > 2.0, "{p:?}");
        let lp = p.low_peak_hz.expect("o kick tem grave");
        assert!((60.0..100.0).contains(&lp), "{lp}");
        // a mesma coisa sem graves: comparação aponta graves abaixo
        let mut hp = Biquad::new(BiquadKind::Highpass, SR, 400.0, 0.707, 0.0);
        let mut hp2 = hp.clone();
        let thin: Vec<f32> = x.iter().map(|v| hp2.process(hp.process(*v))).collect();
        let q = profile_mono(&thin);
        assert!(q.centroid_hz > p.centroid_hz);
        let same = compare(&p, &p, None, None);
        let cmp = compare(&q, &p, None, None);
        assert!(same.score > 99.0);
        assert!(cmp.score < same.score - 10.0, "{}", cmp.report());
        assert!(cmp.report().contains("graves 60–120 Hz abaixo"), "{}", cmp.report());
    }
}
