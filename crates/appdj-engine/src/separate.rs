//! Separação de elementos (stems): vocal, instrumental, bateria, baixo, outros.
//!
//! Dois motores:
//! - **Demucs** (Meta, licença MIT), programa externo instalado pelo usuário
//!   (`pip install demucs`; binário em `APPDJ_DEMUCS`, padrão `demucs`). É uma
//!   rede neural treinada para isso, de qualidade boa.
//! - **Simples** (embutido, sem modelo): processamento de sinal clássico. Rascunho.
//!   - vocal = o que está no centro do estéreo, é harmônico (sustentado no tempo)
//!     e cai na faixa da voz (~120 Hz a 8 kHz);
//!   - bateria = o que é percussivo (curto no tempo e largo em frequência), pela
//!     separação harmônico/percussivo por filtro de mediana (Fitzgerald, 2010);
//!   - baixo = a parte harmônica abaixo de ~180 Hz;
//!   - instrumental = a mistura menos o vocal.
//!
//!   Funciona melhor em música com vocal no centro e instrumentos abertos no
//!   estéreo. Em áudio mono, o "centro" é tudo e o vocal vem com os instrumentos
//!   harmônicos da mesma faixa.

use crate::audio::AudioData;
use anyhow::{Context, Result, bail};
use rustfft::{FftPlanner, num_complex::Complex};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Um elemento separado.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Stem {
    Vocals,
    Instrumental,
    Drums,
    Bass,
    Other,
}

impl Stem {
    pub const ALL: [Stem; 5] = [Stem::Vocals, Stem::Instrumental, Stem::Drums, Stem::Bass, Stem::Other];

    /// Nome curto em português (usado nos ids: `love_vocal`).
    pub fn label(self) -> &'static str {
        match self {
            Stem::Vocals => "vocal",
            Stem::Instrumental => "instrumental",
            Stem::Drums => "bateria",
            Stem::Bass => "baixo",
            Stem::Other => "outros",
        }
    }

    /// Aceita nomes em português e inglês.
    pub fn parse(s: &str) -> Option<Stem> {
        Some(match s.to_lowercase().as_str() {
            "vocal" | "vocais" | "voz" | "vocals" | "acapella" | "acappella" => Stem::Vocals,
            "instrumental" | "inst" | "no_vocals" | "semvoz" | "sem-voz" => Stem::Instrumental,
            "bateria" | "drums" | "batida" => Stem::Drums,
            "baixo" | "bass" | "grave" => Stem::Bass,
            "outros" | "other" | "resto" => Stem::Other,
            _ => return None,
        })
    }

    /// Nome do arquivo que o Demucs grava para este stem.
    fn demucs_name(self) -> &'static str {
        match self {
            Stem::Vocals => "vocals",
            Stem::Instrumental => "no_vocals",
            Stem::Drums => "drums",
            Stem::Bass => "bass",
            Stem::Other => "other",
        }
    }
}

// ---------------------------------------------------------------- motor simples

const N_FFT: usize = 4096;
const HOP: usize = N_FFT / 4;
/// Meia largura dos filtros de mediana (em quadros no tempo e em bins na frequência).
const MED_T: usize = 8;
const MED_F: usize = 8;

fn hann(n: usize) -> Vec<f32> {
    (0..n).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / n as f32).cos()).collect()
}

fn median(v: &mut [f32]) -> f32 {
    let mid = v.len() / 2;
    *v.select_nth_unstable_by(mid, |a, b| a.total_cmp(b)).1
}

/// Rampa suave de 0 a 1 entre `a` e `b` Hz.
fn ramp(f: f32, a: f32, b: f32) -> f32 {
    ((f - a) / (b - a)).clamp(0.0, 1.0)
}

struct Frame {
    l: Vec<Complex<f32>>,
    r: Vec<Complex<f32>>,
    mag: Vec<f32>,
}

/// Separa com o motor embutido. Devolve vocal, instrumental, bateria e baixo
/// (o motor simples não produz "outros").
pub fn separate_simple(audio: &AudioData) -> Vec<(Stem, AudioData)> {
    let n = audio.frames();
    let sr = audio.sample_rate as f32;
    let bins = N_FFT / 2 + 1;
    let bin_hz = sr / N_FFT as f32;
    let win = hann(N_FFT);
    let mut planner = FftPlanner::<f32>::new();
    let fwd = planner.plan_fft_forward(N_FFT);
    let inv = planner.plan_fft_inverse(N_FFT);

    // preenchimento: meia janela antes e uma janela depois, para cobrir as bordas
    let pad = N_FFT / 2;
    let sample = |ch: &[f32], i: isize| -> f32 { if i < 0 { 0.0 } else { ch.get(i as usize).copied().unwrap_or(0.0) } };
    let n_frames = (n + pad).div_ceil(HOP) + 1;

    let analyze = |t: usize| -> Frame {
        let start = (t * HOP) as isize - pad as isize;
        let mut l: Vec<Complex<f32>> = (0..N_FFT).map(|k| Complex::new(sample(&audio.left, start + k as isize) * win[k], 0.0)).collect();
        let mut r: Vec<Complex<f32>> = (0..N_FFT).map(|k| Complex::new(sample(&audio.right, start + k as isize) * win[k], 0.0)).collect();
        fwd.process(&mut l);
        fwd.process(&mut r);
        l.truncate(bins);
        r.truncate(bins);
        let mag = l.iter().zip(&r).map(|(a, b)| 0.5 * (a + b).norm()).collect();
        Frame { l, r, mag }
    };

    // saídas por stem (L, R) com sobreposição-soma
    let out_len = n + N_FFT * 2;
    let mut outs: Vec<(Vec<f32>, Vec<f32>)> = (0..3).map(|_| (vec![0.0; out_len], vec![0.0; out_len])).collect();
    // ordem em `outs`: vocal, bateria, baixo (o instrumental sai por subtração)

    // máscaras fixas por frequência
    let vocal_band: Vec<f32> = (0..bins)
        .map(|k| {
            let f = k as f32 * bin_hz;
            ramp(f, 90.0, 160.0) * (1.0 - ramp(f, 7000.0, 10000.0))
        })
        .collect();
    let bass_band: Vec<f32> = (0..bins).map(|k| 1.0 - ramp(k as f32 * bin_hz, 150.0, 220.0)).collect();

    let mut window: VecDeque<Frame> = VecDeque::new();
    let mut next = 0usize;
    let mut tmp = [0.0f32; 2 * MED_T + 1];
    let mut tmpf = [0.0f32; 2 * MED_F + 1];
    let mut buf = vec![Complex::new(0.0f32, 0.0); N_FFT];
    for t in 0..n_frames {
        // mantém na janela os quadros t-MED_T ..= t+MED_T (limitados às bordas)
        while next < n_frames && next <= t + MED_T {
            window.push_back(analyze(next));
            next += 1;
        }
        let first = t.saturating_sub(MED_T);
        while next - window.len() < first {
            window.pop_front();
        }
        let cur = &window[t - first];
        let frames_now = window.len();

        let mut masks: [Vec<f32>; 3] = [vec![0.0; bins], vec![0.0; bins], vec![0.0; bins]];
        for k in 0..bins {
            // harmônico: mediana no tempo; percussivo: mediana na frequência
            for (j, f) in window.iter().enumerate() {
                tmp[j] = f.mag[k];
            }
            let h = median(&mut tmp[..frames_now]);
            let lo = k.saturating_sub(MED_F);
            let hi = (k + MED_F + 1).min(bins);
            tmpf[..hi - lo].copy_from_slice(&cur.mag[lo..hi]);
            let p = median(&mut tmpf[..hi - lo]);
            let (h2, p2) = (h * h, p * p);
            let tot = h2 + p2;
            let (mh, mp) = if tot > 1e-12 { (h2 / tot, p2 / tot) } else { (0.5, 0.5) };
            // centro: L e R parecidos em módulo e em fase
            let (l, r) = (cur.l[k], cur.r[k]);
            let e = l.norm_sqr() + r.norm_sqr();
            let center = if e > 1e-12 { (2.0 * (l * r.conj()).re / e).max(0.0) } else { 0.0 };
            masks[0][k] = mh * center.powi(8) * vocal_band[k];
            masks[1][k] = mp;
            masks[2][k] = mh * bass_band[k];
        }
        // síntese de cada stem
        let start = t * HOP; // posição no buffer de saída (já deslocado de `pad`)
        for (s, mask) in masks.iter().enumerate() {
            for (ch, spec) in [&cur.l, &cur.r].into_iter().enumerate() {
                for k in 0..bins {
                    buf[k] = spec[k] * mask[k];
                }
                for k in 1..N_FFT / 2 {
                    buf[N_FFT - k] = buf[k].conj();
                }
                inv.process(&mut buf);
                let dst = if ch == 0 { &mut outs[s].0 } else { &mut outs[s].1 };
                for k in 0..N_FFT {
                    // Hann na análise e na síntese com 75% de sobreposição: soma constante 1.5
                    dst[start + k] += buf[k].re * win[k] / (N_FFT as f32 * 1.5);
                }
            }
        }
    }

    let cut = |v: &[f32]| v[pad..pad + n].to_vec();
    let mk =
        |l: Vec<f32>, r: Vec<f32>| AudioData { sample_rate: audio.sample_rate, source_channels: audio.source_channels, left: l, right: r };
    let vocal_l = cut(&outs[0].0);
    let vocal_r = cut(&outs[0].1);
    let inst_l: Vec<f32> = audio.left.iter().zip(&vocal_l).map(|(m, v)| m - v).collect();
    let inst_r: Vec<f32> = audio.right.iter().zip(&vocal_r).map(|(m, v)| m - v).collect();
    vec![
        (Stem::Vocals, mk(vocal_l, vocal_r)),
        (Stem::Instrumental, mk(inst_l, inst_r)),
        (Stem::Drums, mk(cut(&outs[1].0), cut(&outs[1].1))),
        (Stem::Bass, mk(cut(&outs[2].0), cut(&outs[2].1))),
    ]
}

// ---------------------------------------------------------------- Demucs

fn demucs_binary() -> String {
    std::env::var("APPDJ_DEMUCS").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "demucs".into())
}

/// Resultado de chamar o Demucs.
pub enum DemucsError {
    /// O programa não está instalado (ou não está no PATH).
    NotInstalled,
    Failed(String),
}

/// Separa `input` (um WAV) com o Demucs. Se `stems` pede só vocal e/ou
/// instrumental, usa `--two-stems vocals` (mais rápido); senão, os 4 stems.
/// Os arquivos ficam em `out_dir`; devolve (stem, caminho) dos pedidos.
pub fn separate_demucs(
    input: &Path,
    out_dir: &Path,
    stems: &[Stem],
    model: &str,
) -> std::result::Result<Vec<(Stem, PathBuf)>, DemucsError> {
    let two = stems.iter().all(|s| matches!(s, Stem::Vocals | Stem::Instrumental));
    let mut cmd = Command::new(demucs_binary());
    cmd.arg("-n").arg(model).arg("-o").arg(out_dir).args(["--filename", "{stem}.{ext}"]);
    if two {
        cmd.args(["--two-stems", "vocals"]);
    }
    cmd.arg(input).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    let out = cmd.output().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound { DemucsError::NotInstalled } else { DemucsError::Failed(e.to_string()) }
    })?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(DemucsError::Failed(err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("erro desconhecido").to_string()));
    }
    let dir = out_dir.join(model);
    let mut found = Vec::new();
    for &s in stems {
        // o modo de 4 stems não grava "no_vocals": o instrumental é a soma dos outros
        let p = dir.join(format!("{}.wav", s.demucs_name()));
        if p.is_file() {
            found.push((s, p));
        } else if !(s == Stem::Instrumental && !two) {
            return Err(DemucsError::Failed(format!("o Demucs não gerou {}", p.display())));
        }
    }
    if !two && stems.contains(&Stem::Instrumental) {
        let parts = ["drums", "bass", "other"].map(|n| dir.join(format!("{n}.wav")));
        let sum = sum_wavs(&parts).map_err(|e| DemucsError::Failed(e.to_string()))?;
        let p = dir.join("no_vocals.wav");
        crate::audio::write_wav(&p, &sum.left, &sum.right, sum.sample_rate).map_err(|e| DemucsError::Failed(e.to_string()))?;
        found.push((Stem::Instrumental, p));
    }
    Ok(found)
}

fn sum_wavs(paths: &[PathBuf]) -> Result<AudioData> {
    let mut acc: Option<AudioData> = None;
    for p in paths {
        let a = crate::audio::load_audio(p).with_context(|| format!("lendo {}", p.display()))?;
        match &mut acc {
            None => acc = Some(a),
            Some(s) => {
                if s.sample_rate != a.sample_rate {
                    bail!("stems com taxas diferentes");
                }
                for (d, v) in s.left.iter_mut().zip(&a.left) {
                    *d += v;
                }
                for (d, v) in s.right.iter_mut().zip(&a.right) {
                    *d += v;
                }
            }
        }
    }
    acc.context("nenhum stem para somar")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    const SR: u32 = 44100;

    /// Relação sinal/distorção (dB) de uma estimativa em relação ao alvo (dois canais).
    fn sdr(target: &AudioData, est: &AudioData) -> f32 {
        let (mut s, mut e) = (0.0f64, 0.0f64);
        for (t, x) in target.left.iter().chain(&target.right).zip(est.left.iter().chain(&est.right)) {
            s += (*t as f64).powi(2);
            e += (*t as f64 - *x as f64).powi(2);
        }
        10.0 * (s / e.max(1e-12)).log10() as f32
    }

    fn stereo(l: Vec<f32>, r: Vec<f32>) -> AudioData {
        AudioData { sample_rate: SR, source_channels: 2, left: l, right: r }
    }

    /// Mistura sintética: "voz" no centro (melodia com vibrato e harmônicos),
    /// acordes abertos (um lado cada), bateria (kick no centro, hats) e baixo.
    fn synthetic_mix() -> (AudioData, AudioData, AudioData, AudioData) {
        let secs = 6.0;
        let n = (secs * SR as f32) as usize;
        let beat = 0.5f32; // 120 BPM
        let mut voc = vec![0.0f32; n];
        let mut pad_l = vec![0.0f32; n];
        let mut pad_r = vec![0.0f32; n];
        let mut drums = vec![0.0f32; n];
        let mut bass = vec![0.0f32; n];
        let melody = [220.0f32, 246.9, 261.6, 293.7, 329.6, 293.7, 261.6, 246.9];
        let mut phase = 0.0f32;
        let mut noise = 12345u32;
        for (i, v) in voc.iter_mut().enumerate() {
            let t = i as f32 / SR as f32;
            let note = melody[((t / (2.0 * beat)) as usize) % melody.len()];
            let f = note * (1.0 + 0.01 * (2.0 * PI * 5.5 * t).sin());
            phase += 2.0 * PI * f / SR as f32;
            // harmônicos decrescentes ~ voz
            *v = 0.25 * (1..8).map(|h| (h as f32 * phase).sin() / h as f32).sum::<f32>();
            // acorde aberto: Am à esquerda, C à direita (notas acima da voz e abaixo)
            pad_l[i] = 0.08 * [440.0f32, 523.3, 659.3].iter().map(|f| (2.0 * PI * f * t).sin()).sum::<f32>();
            pad_r[i] = 0.08 * [392.0f32, 523.3, 784.0].iter().map(|f| (2.0 * PI * f * t).sin()).sum::<f32>();
            bass[i] = 0.3 * (2.0 * PI * 55.0 * t).sin();
            let tb = t % beat;
            let kf = 50.0 + 120.0 * (-tb / 0.02).exp();
            drums[i] = 0.6 * (-tb / 0.12).exp() * (2.0 * PI * kf * tb).sin();
            let th = (t + beat / 2.0) % beat;
            noise ^= noise << 13;
            noise ^= noise >> 17;
            noise ^= noise << 5;
            let white = (noise as f32 / u32::MAX as f32) * 2.0 - 1.0;
            drums[i] += 0.25 * (-th / 0.02).exp() * white;
        }
        let mix = stereo(
            (0..n).map(|i| voc[i] + pad_l[i] + drums[i] + bass[i]).collect(),
            (0..n).map(|i| voc[i] + pad_r[i] + drums[i] + bass[i]).collect(),
        );
        (mix, stereo(voc.clone(), voc), stereo(drums.clone(), drums), stereo(bass.clone(), bass))
    }

    #[test]
    fn simple_engine_pulls_vocal_drums_and_bass_out_of_a_mix() {
        let (mix, voc, drums, bass) = synthetic_mix();
        let stems = separate_simple(&mix);
        let get = |s: Stem| &stems.iter().find(|(k, _)| *k == s).unwrap().1;
        let gain = |target: &AudioData, s: Stem| sdr(target, get(s)) - sdr(target, &mix);
        let (gv, gd, gb) = (gain(&voc, Stem::Vocals), gain(&drums, Stem::Drums), gain(&bass, Stem::Bass));
        eprintln!("ganho de SDR: vocal {gv:.1} dB, bateria {gd:.1} dB, baixo {gb:.1} dB");
        assert!(gv > 6.0, "vocal {gv}");
        assert!(gd > 3.0, "bateria {gd}");
        assert!(gb > 6.0, "baixo {gb}");
        // instrumental = mistura − vocal, exatamente
        let inst = get(Stem::Instrumental);
        let v = get(Stem::Vocals);
        assert!((inst.left[1000] + v.left[1000] - mix.left[1000]).abs() < 1e-5);
        assert_eq!(inst.frames(), mix.frames());
    }

    #[test]
    fn silence_and_short_inputs_do_not_break() {
        let a = stereo(vec![0.0; 100], vec![0.0; 100]);
        for (_, s) in separate_simple(&a) {
            assert_eq!(s.frames(), 100);
            assert!(s.left.iter().all(|v| v.abs() < 1e-6));
        }
    }

    #[test]
    fn stem_names_parse_in_both_languages() {
        assert_eq!(Stem::parse("Vocal"), Some(Stem::Vocals));
        assert_eq!(Stem::parse("acapella"), Some(Stem::Vocals));
        assert_eq!(Stem::parse("drums"), Some(Stem::Drums));
        assert_eq!(Stem::parse("sem-voz"), Some(Stem::Instrumental));
        assert_eq!(Stem::parse("xyz"), None);
    }
}
