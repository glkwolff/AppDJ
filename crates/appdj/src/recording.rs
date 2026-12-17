//! Gravação pelo microfone: a parte que não depende de placa de som (testável).
//!
//! O fluxo é: contagem com clique (padrão 1 compasso) no BPM do projeto, grava
//! N compassos e corta a gravação para começar no "1". O alinhamento usa o
//! relógio do sistema mais a latência que cada stream informa (as marcas de
//! tempo de streams diferentes do cpal não são comparáveis entre si).

use anyhow::{Result, anyhow, bail};
use appdj_engine::AudioData;

/// Folga antes do "1": quem entra um pouco adiantado não é cortado.
pub const PRE_ROLL_SECS: f64 = 0.15;
/// Folga depois do fim: a última batida soa até o fim.
pub const TAIL_SECS: f64 = 0.4;

#[derive(Debug, Clone, PartialEq)]
pub struct RecArgs {
    /// Compassos a gravar.
    pub bars: u32,
    /// Compassos de contagem (clique) antes de gravar.
    pub count_in_bars: u32,
    /// Continua o clique durante a gravação (use fone, senão o clique vaza no microfone).
    pub metronome: bool,
    /// O resto vai para o `/voz` (tipo e opções).
    pub voz_rest: String,
}

pub const USAGE: &str =
    "uso: /gravar <bateria|baixo|melodia> [N compassos, padrão 2] [contagem N] [metronomo] [faixa ID] [compasso N] [compassos N]";

/// `/gravar bateria 4 contagem 2 metronomo faixa drums`
pub fn parse_gravar(rest: &str) -> Result<RecArgs> {
    let mut words = rest.split_whitespace().peekable();
    let kind = words.next().ok_or_else(|| anyhow!(USAGE))?;
    if crate::sketch::SketchKind::parse(kind).is_none() {
        bail!("tipo desconhecido '{kind}'. {USAGE}");
    }
    let mut a = RecArgs { bars: 2, count_in_bars: 1, metronome: false, voz_rest: kind.to_string() };
    if let Some(n) = words.peek().and_then(|w| w.parse::<u32>().ok()) {
        a.bars = n;
        words.next();
    }
    while let Some(w) = words.next() {
        match w {
            "contagem" | "countin" | "count-in" => {
                a.count_in_bars =
                    words.next().and_then(|v| v.parse().ok()).ok_or_else(|| anyhow!("contagem precisa de um número. {USAGE}"))?
            }
            "metronomo" | "metrônomo" | "clique" | "click" => a.metronome = true,
            other => {
                // opções do /voz (faixa, compasso, compassos): passam adiante com o valor
                let v = words.next().ok_or_else(|| anyhow!("falta o valor de '{other}'. {USAGE}"))?;
                a.voz_rest.push_str(&format!(" {other} {v}"));
            }
        }
    }
    if !(1..=16).contains(&a.bars) {
        bail!("grave de 1 a 16 compassos");
    }
    if a.count_in_bars > 4 {
        bail!("contagem de 0 a 4 compassos");
    }
    Ok(a)
}

/// Um clique curto (seno com decaimento). O primeiro tempo do compasso é mais agudo e forte.
pub fn click(sr: u32, accent: bool) -> Vec<f32> {
    let n = (0.035 * sr as f64) as usize;
    let (f, amp) = if accent { (1760.0, 0.5) } else { (1320.0, 0.3) };
    (0..n)
        .map(|i| {
            let t = i as f32 / sr as f32;
            amp * (-t / 0.008).exp() * (2.0 * std::f32::consts::PI * f * t).sin()
        })
        .collect()
}

/// Trilha de cliques (mono): `count_in_bars` de contagem e, com `metronome`, mais
/// `bars` compassos. Depois, silêncio até `total_secs`.
pub fn click_track(sr: u32, bpm: f64, beats_per_bar: u32, count_in_bars: u32, bars: u32, metronome: bool, total_secs: f64) -> Vec<f32> {
    let mut out = vec![0.0f32; (total_secs * sr as f64).ceil() as usize];
    let beats = beats_per_bar * (count_in_bars + if metronome { bars } else { 0 });
    let (hi, lo) = (click(sr, true), click(sr, false));
    for b in 0..beats {
        let start = (b as f64 * 60.0 / bpm * sr as f64).round() as usize;
        let c = if b % beats_per_bar == 0 { &hi } else { &lo };
        for (i, v) in c.iter().enumerate() {
            if let Some(o) = out.get_mut(start + i) {
                *o += v;
            }
        }
    }
    out
}

/// Onde o "1" (fim da contagem) cai na gravação, em segundos desde o primeiro quadro gravado.
///
/// - `out_cb`: instante (relógio do sistema, s) do primeiro callback de saída;
///   `out_latency`: quanto depois disso o primeiro quadro de saída soa.
/// - `in_cb`: instante do primeiro callback de entrada; `in_latency`: quanto antes
///   disso o primeiro quadro de entrada foi captado.
pub fn downbeat_in_take(out_cb: f64, out_latency: f64, in_cb: f64, in_latency: f64, count_in_secs: f64) -> f64 {
    let first_click_heard = out_cb + out_latency;
    let first_frame_captured = in_cb - in_latency;
    first_click_heard + count_in_secs - first_frame_captured
}

/// Corta a gravação (intercalada, `channels` canais) de `downbeat - PRE_ROLL` até
/// `downbeat + length + TAIL`, completando com silêncio onde faltar. Devolve estéreo.
pub fn cut_take(samples: &[f32], channels: u16, sr: u32, downbeat_secs: f64, length_secs: f64) -> AudioData {
    let ch = channels.max(1) as usize;
    let frames = samples.len() / ch;
    let start = ((downbeat_secs - PRE_ROLL_SECS) * sr as f64).round() as i64;
    let n = ((PRE_ROLL_SECS + length_secs + TAIL_SECS) * sr as f64).round() as usize;
    let mut left = Vec::with_capacity(n);
    let mut right = Vec::with_capacity(n);
    for k in 0..n as i64 {
        let f = start + k;
        if f < 0 || f as usize >= frames {
            left.push(0.0);
            right.push(0.0);
            continue;
        }
        let base = f as usize * ch;
        // driver com defeito pode entregar NaN/infinito: vira silêncio
        let clean = |v: f32| if v.is_finite() { v } else { 0.0 };
        let l = clean(samples[base]);
        let r = if ch > 1 { clean(samples[base + 1]) } else { l };
        left.push(l);
        right.push(r);
    }
    AudioData { sample_rate: sr, source_channels: channels.min(2), left, right }
}

/// Pico em dBFS (para avisar de gravação muda ou estourada).
pub fn peak_db(a: &AudioData) -> f32 {
    let p = a.left.iter().chain(&a.right).fold(0.0f32, |m, v| m.max(v.abs()));
    20.0 * p.max(1e-9).log10()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_record_options_and_passes_the_rest_to_voz() {
        let a = parse_gravar("bateria").unwrap();
        assert_eq!(a, RecArgs { bars: 2, count_in_bars: 1, metronome: false, voz_rest: "bateria".into() });
        let a = parse_gravar("baixo 4 contagem 2 metronomo faixa bass compassos 8").unwrap();
        assert_eq!((a.bars, a.count_in_bars, a.metronome), (4, 2, true));
        assert_eq!(a.voz_rest, "baixo faixa bass compassos 8");
        assert!(parse_gravar("").is_err());
        assert!(parse_gravar("guitarra").is_err());
        assert!(parse_gravar("bateria 0").is_err());
        assert!(parse_gravar("bateria contagem").is_err());
        assert!(parse_gravar("bateria faixa").is_err());
    }

    #[test]
    fn click_track_has_count_in_accents_on_the_one() {
        let sr = 1000;
        let t = click_track(sr, 120.0, 4, 1, 2, false, 4.0);
        assert_eq!(t.len(), 4000);
        // 4 cliques de 0,5 s em 0,5 s; nada depois da contagem sem metrônomo
        let energy = |a: usize, b: usize| t[a..b].iter().map(|v| v * v).sum::<f32>();
        assert!(energy(0, 30) > 2.0 * energy(500, 530), "o primeiro tempo é acentuado");
        assert!(energy(1500, 1530) > 0.0);
        assert_eq!(energy(2000, 4000), 0.0);
        let m = click_track(sr, 120.0, 4, 1, 2, true, 6.0);
        assert!(m[2000..2030].iter().any(|v| *v != 0.0), "com metrônomo continua clicando");
    }

    #[test]
    fn downbeat_accounts_for_both_latencies() {
        // saída começou a soar em 0,10 + 0,02 s; entrada captou o 1º quadro em 0,05 − 0,01 s;
        // contagem de 2 s: o "1" fica em 0,12 + 2 − 0,04 = 2,08 s da gravação
        let d = downbeat_in_take(0.10, 0.02, 0.05, 0.01, 2.0);
        assert!((d - 2.08).abs() < 1e-9);
    }

    #[test]
    fn take_is_cut_from_pre_roll_and_padded() {
        let sr = 100;
        // estéreo: L = índice do quadro, R = −índice
        let frames = 500;
        let s: Vec<f32> = (0..frames).flat_map(|i| [i as f32, -(i as f32)]).collect();
        let a = cut_take(&s, 2, sr, 2.0, 1.0);
        assert_eq!(a.frames(), ((PRE_ROLL_SECS + 1.0 + TAIL_SECS) * sr as f64).round() as usize);
        assert_eq!(a.left[0], 185.0); // 2,0 − 0,15 s
        assert_eq!(a.right[0], -185.0);
        // o "1" logo no começo: a folga vira silêncio
        let b = cut_take(&s, 2, sr, 0.05, 1.0);
        assert_eq!(b.left[..10], [0.0; 10]);
        assert_eq!(b.left[10], 0.0);
        assert_eq!(b.left[11], 1.0);
        // mono vira estéreo igual
        let m = cut_take(&[0.5; 300], 1, sr, 1.0, 0.5);
        assert_eq!(m.left, m.right);
        // amostras inválidas viram silêncio
        let nan = cut_take(&[f32::NAN, 0.25, f32::INFINITY, 0.5], 2, 2, PRE_ROLL_SECS, 0.5);
        assert!(nan.left.iter().chain(&nan.right).all(|v| v.is_finite()));
        // gravação curta demais: completa com silêncio no fim
        let c = cut_take(&s, 2, sr, 4.5, 1.0);
        assert!(c.left.iter().rev().take(10).all(|v| *v == 0.0));
    }
}
