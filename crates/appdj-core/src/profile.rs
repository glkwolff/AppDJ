//! Perfis de áudio: o que o engine "ouviu" num trecho, em números comparáveis.
//!
//! A IA não ouve áudio. O engine transforma um trecho (uma referência, um esboço
//! feito com a boca, ou o nosso próprio render) num `Profile` e, quando dá, numa
//! transcrição (bateria em passos, notas). A IA lê isso como texto, e `compare`
//! diz o quanto um render se parece com a referência e o que está diferente.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Limites das bandas de frequência (Hz). 9 bandas.
pub const BAND_EDGES_HZ: [f32; 10] = [20.0, 60.0, 120.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];
pub const BAND_NAMES: [&str; 9] = [
    "sub 20–60 Hz",
    "graves 60–120 Hz",
    "médio-graves 120–250 Hz",
    "médios-baixos 250–500 Hz",
    "médios 500 Hz–1 kHz",
    "médios-altos 1–2 kHz",
    "presença 2–4 kHz",
    "brilho 4–8 kHz",
    "ar 8–16 kHz",
];

/// Medidas de um trecho de áudio.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub duration_secs: f64,
    pub rms_db: f32,
    pub peak_db: f32,
    /// Centro de gravidade do espectro: quanto mais alto, mais "brilhante".
    pub centroid_hz: f32,
    /// Energia de cada banda (`BAND_NAMES`) relativa à energia total, em dB.
    pub bands_db: Vec<f32>,
    /// Ataques detectados por segundo (densidade rítmica).
    pub onsets_per_sec: f32,
    /// Mediana do tempo até o pico depois de cada ataque.
    #[serde(default)]
    pub attack_ms: Option<f32>,
    /// Mediana do tempo para cair 20 dB depois do pico (curto = seco/percussivo).
    #[serde(default)]
    pub decay_ms: Option<f32>,
    /// Frequência do pico mais forte entre 30 e 150 Hz (altura do kick/baixo), se houver grave relevante.
    #[serde(default)]
    pub low_peak_hz: Option<f32>,
    #[serde(default)]
    pub tempo_bpm: Option<f64>,
    #[serde(default)]
    pub key: Option<String>,
}

/// Bateria transcrita numa grade de passos (mesmo formato de `add_drum_pattern`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DrumTranscript {
    pub steps_per_beat: u32,
    pub bars: u32,
    /// peça -> passos ('X' acento, 'x' normal, 'o' fraco, '.' pausa).
    pub steps: BTreeMap<String, String>,
}

/// Uma nota transcrita (beats relativos ao início do esboço).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscribedNote {
    pub beat: f64,
    pub pitch: u8,
    pub length: f64,
    pub velocity: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteTranscript {
    pub bars: u32,
    pub notes: Vec<TranscribedNote>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ReferenceKind {
    /// Trecho de uma música usado como inspiração ("quero esse kick").
    #[default]
    Reference,
    /// Ideia gravada pelo usuário com a boca (beatbox, cantarolar).
    Sketch,
}

/// Um trecho de áudio analisado que a IA pode consultar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reference {
    pub id: String,
    /// Sample da biblioteca de onde veio.
    pub sample: String,
    pub start_secs: f64,
    pub end_secs: f64,
    #[serde(default)]
    pub kind: ReferenceKind,
    pub profile: Profile,
    #[serde(default)]
    pub drums: Option<DrumTranscript>,
    #[serde(default)]
    pub notes: Option<NoteTranscript>,
}

/// Resultado de comparar um áudio candidato com uma referência.
#[derive(Debug, Clone, PartialEq)]
pub struct Comparison {
    /// 0–100: semelhança geral (média ponderada das partes).
    pub score: f32,
    pub parts: Vec<ComparePart>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ComparePart {
    pub name: &'static str,
    /// 0–100
    pub score: f32,
    /// O que está diferente, em termos acionáveis ("graves 4 dB abaixo").
    pub detail: String,
}

impl Comparison {
    /// Texto curto para mostrar ao usuário e mandar à IA.
    pub fn report(&self) -> String {
        let mut s = format!("semelhança geral {:.0}/100", self.score);
        for p in &self.parts {
            s.push_str(&format!("\n  - {}: {:.0}/100 — {}", p.name, p.score, p.detail));
        }
        s
    }
}

/// Converte uma diferença numa nota 0–100 que cai pela metade a cada `half` unidades.
fn closeness(diff: f32, half: f32) -> f32 {
    100.0 * 0.5f32.powf(diff.abs() / half)
}

/// Compara `cand` com `reference`. Volume geral não conta: só equilíbrio de
/// frequências, brilho, dinâmica, envelope, densidade rítmica, altura do grave
/// e, quando as duas têm transcrição de bateria, o ritmo.
pub fn compare(cand: &Profile, reference: &Profile, cand_drums: Option<&DrumTranscript>, ref_drums: Option<&DrumTranscript>) -> Comparison {
    let mut parts: Vec<(ComparePart, f32)> = Vec::new();

    // equilíbrio de frequências: só bandas em que a referência tem energia relevante
    let mut diffs: Vec<(usize, f32)> = Vec::new();
    for (i, (&c, &r)) in cand.bands_db.iter().zip(&reference.bands_db).enumerate() {
        if r > -40.0 || c > -40.0 {
            diffs.push((i, c.max(-60.0) - r.max(-60.0)));
        }
    }
    if !diffs.is_empty() {
        let mean_abs = diffs.iter().map(|(_, d)| d.abs()).sum::<f32>() / diffs.len() as f32;
        let mut worst: Vec<&(usize, f32)> = diffs.iter().filter(|(_, d)| d.abs() >= 3.0).collect();
        worst.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
        let detail = if worst.is_empty() {
            "equilíbrio parecido (diferenças < 3 dB)".to_string()
        } else {
            worst
                .iter()
                .take(3)
                .map(|(i, d)| format!("{} {} {:.1} dB", BAND_NAMES[*i], if *d > 0.0 { "acima" } else { "abaixo" }, d.abs()))
                .collect::<Vec<_>>()
                .join("; ")
        };
        parts.push((ComparePart { name: "equilíbrio de frequências", score: closeness(mean_abs, 4.0), detail }, 3.0));
    }

    // brilho (centroide), em oitavas
    if cand.centroid_hz > 0.0 && reference.centroid_hz > 0.0 {
        let oct = (cand.centroid_hz / reference.centroid_hz).log2();
        let detail = if oct.abs() < 0.15 {
            format!("parecido ({:.0} Hz vs {:.0} Hz)", cand.centroid_hz, reference.centroid_hz)
        } else {
            format!(
                "{} ({:.0} Hz vs {:.0} Hz na referência)",
                if oct > 0.0 { "mais brilhante" } else { "mais escuro/abafado" },
                cand.centroid_hz,
                reference.centroid_hz
            )
        };
        parts.push((ComparePart { name: "brilho", score: closeness(oct, 0.5), detail }, 2.0));
    }

    // dinâmica: fator de crista (pico - RMS)
    let (cc, rc) = (cand.peak_db - cand.rms_db, reference.peak_db - reference.rms_db);
    let crest_diff = cc - rc;
    let detail = if crest_diff.abs() < 2.0 {
        format!("parecida (crista {cc:.1} dB vs {rc:.1} dB)")
    } else if crest_diff > 0.0 {
        format!("mais dinâmico/menos comprimido (crista {cc:.1} dB vs {rc:.1} dB): considere compressão")
    } else {
        format!("mais comprimido/achatado (crista {cc:.1} dB vs {rc:.1} dB)")
    };
    parts.push((ComparePart { name: "dinâmica", score: closeness(crest_diff, 4.0), detail }, 1.0));

    // envelope: decaimento
    if let (Some(cd), Some(rd)) = (cand.decay_ms, reference.decay_ms)
        && cd > 0.0
        && rd > 0.0
    {
        let ratio = (cd / rd).log2();
        let detail = if ratio.abs() < 0.3 {
            format!("parecido ({cd:.0} ms vs {rd:.0} ms)")
        } else if ratio > 0.0 {
            format!("sons mais longos ({cd:.0} ms vs {rd:.0} ms): encurte o decaimento/release")
        } else {
            format!("sons mais curtos ({cd:.0} ms vs {rd:.0} ms): aumente o decaimento/release")
        };
        parts.push((ComparePart { name: "decaimento", score: closeness(ratio, 0.75), detail }, 1.0));
    }

    // densidade rítmica
    if reference.onsets_per_sec > 0.1 || cand.onsets_per_sec > 0.1 {
        let ratio = ((cand.onsets_per_sec + 0.1) / (reference.onsets_per_sec + 0.1)).log2();
        let detail = if ratio.abs() < 0.25 {
            format!("parecida ({:.1} vs {:.1} ataques/s)", cand.onsets_per_sec, reference.onsets_per_sec)
        } else if ratio > 0.0 {
            format!("mais cheio ({:.1} vs {:.1} ataques/s): tire elementos", cand.onsets_per_sec, reference.onsets_per_sec)
        } else {
            format!("mais vazio ({:.1} vs {:.1} ataques/s): adicione elementos", cand.onsets_per_sec, reference.onsets_per_sec)
        };
        parts.push((ComparePart { name: "densidade rítmica", score: closeness(ratio, 0.5), detail }, 1.5));
    }

    // altura do grave
    if let (Some(c), Some(r)) = (cand.low_peak_hz, reference.low_peak_hz) {
        let st = 12.0 * (c / r).log2();
        let detail = if st.abs() < 1.0 {
            format!("parecida ({c:.0} Hz vs {r:.0} Hz)")
        } else {
            format!("{:.1} semitons {} ({c:.0} Hz vs {r:.0} Hz)", st.abs(), if st > 0.0 { "acima" } else { "abaixo" })
        };
        parts.push((ComparePart { name: "altura do grave", score: closeness(st, 2.0), detail }, 1.0));
    }

    // ritmo da bateria
    if let (Some(c), Some(r)) = (cand_drums, ref_drums) {
        let (score, detail) = rhythm_similarity(c, r);
        parts.push((ComparePart { name: "ritmo da bateria", score, detail }, 2.0));
    }

    let wsum: f32 = parts.iter().map(|(_, w)| w).sum();
    let score = if wsum > 0.0 { parts.iter().map(|(p, w)| p.score * w).sum::<f32>() / wsum } else { 0.0 };
    Comparison { score, parts: parts.into_iter().map(|(p, _)| p).collect() }
}

/// Posições (em passos, dentro de um compasso) onde a peça toca.
fn hits_per_bar(t: &DrumTranscript, voice: &str) -> Vec<bool> {
    let per_bar = (t.steps_per_beat * 4) as usize;
    let mut v = vec![false; per_bar];
    if let Some(s) = t.steps.get(voice) {
        for (i, c) in s.chars().enumerate() {
            if matches!(c, 'X' | 'x' | 'o') {
                v[i % per_bar] = true;
            }
        }
    }
    v
}

/// Semelhança de ritmo: Jaccard das posições por compasso, por peça.
pub fn rhythm_similarity(a: &DrumTranscript, b: &DrumTranscript) -> (f32, String) {
    if a.steps_per_beat != b.steps_per_beat {
        return (0.0, "grades diferentes; não comparável".into());
    }
    let voices: std::collections::BTreeSet<&String> = a.steps.keys().chain(b.steps.keys()).collect();
    let mut total = 0.0;
    let mut n = 0.0;
    let mut notes = Vec::new();
    for v in voices {
        let (ha, hb) = (hits_per_bar(a, v), hits_per_bar(b, v));
        let inter = ha.iter().zip(&hb).filter(|(x, y)| **x && **y).count();
        let union = ha.iter().zip(&hb).filter(|(x, y)| **x || **y).count();
        if union == 0 {
            continue;
        }
        let j = inter as f32 / union as f32;
        total += j;
        n += 1.0;
        if j < 0.99 {
            let (ca, cb) = (ha.iter().filter(|x| **x).count(), hb.iter().filter(|x| **x).count());
            notes.push(format!("{v}: {ca} vs {cb} batidas por compasso, {inter} em comum"));
        }
    }
    if n == 0.0 {
        return (0.0, "sem batidas para comparar".into());
    }
    let detail = if notes.is_empty() { "mesmas posições".to_string() } else { notes.join("; ") };
    (100.0 * total / n, detail)
}

/// Semelhança de notas: quantas caem na mesma posição (semicolcheia) com a mesma
/// nota, ignorando a oitava. Coeficiente de Dice: 2·comuns / (total A + total B).
pub fn note_similarity(a: &NoteTranscript, b: &NoteTranscript) -> (f32, String) {
    let key = |n: &TranscribedNote| ((n.beat * 4.0).round() as i64, n.pitch % 12);
    let sa: std::collections::BTreeSet<_> = a.notes.iter().map(key).collect();
    let sb: std::collections::BTreeSet<_> = b.notes.iter().map(key).collect();
    if sa.is_empty() && sb.is_empty() {
        return (0.0, "sem notas para comparar".into());
    }
    let common = sa.intersection(&sb).count();
    let score = 200.0 * common as f32 / (sa.len() + sb.len()) as f32;
    (score, format!("{common} de {} notas da referência na mesma posição e altura (oitava ignorada); o áudio tem {}", sb.len(), sa.len()))
}

/// Comparação com um esboço: só ritmo e notas importam (o timbre da boca não é o alvo).
pub fn compare_sketch(
    cand_drums: Option<&DrumTranscript>,
    ref_drums: Option<&DrumTranscript>,
    cand_notes: Option<&NoteTranscript>,
    ref_notes: Option<&NoteTranscript>,
) -> Comparison {
    let mut parts = Vec::new();
    if let Some(r) = ref_drums {
        let (score, detail) = match cand_drums {
            Some(c) => rhythm_similarity(c, r),
            None => (0.0, "nenhuma batida no áudio".into()),
        };
        parts.push(ComparePart { name: "ritmo da bateria", score, detail });
    }
    if let Some(r) = ref_notes {
        let (score, detail) = match cand_notes {
            Some(c) => note_similarity(c, r),
            None => (0.0, "nenhuma nota no áudio".into()),
        };
        parts.push(ComparePart { name: "notas", score, detail });
    }
    let score = if parts.is_empty() { 0.0 } else { parts.iter().map(|p| p.score).sum::<f32>() / parts.len() as f32 };
    Comparison { score, parts }
}

impl Reference {
    /// Resumo em texto para a IA e para o usuário.
    pub fn summary(&self) -> String {
        let p = &self.profile;
        let kind = match self.kind {
            ReferenceKind::Reference => "reference excerpt",
            ReferenceKind::Sketch => "user's mouth-made sketch",
        };
        let mut s = format!(
            "\"{}\" ({kind}) from sample \"{}\" {:.2}–{:.2}s: rms {:.1} dB, peak {:.1} dB, brightness {:.0} Hz, {:.1} onsets/s",
            self.id, self.sample, self.start_secs, self.end_secs, p.rms_db, p.peak_db, p.centroid_hz, p.onsets_per_sec
        );
        if let Some(d) = p.decay_ms {
            s.push_str(&format!(", decay {d:.0} ms"));
        }
        if let Some(hz) = p.low_peak_hz {
            let midi = 69.0 + 12.0 * (hz / 440.0).log2();
            s.push_str(&format!(", low-end peak {hz:.0} Hz (~{})", crate::theory::midi_to_name(midi.round().clamp(0.0, 127.0) as u8)));
        }
        if let Some(b) = p.tempo_bpm {
            s.push_str(&format!(", ~{b:.1} BPM"));
        }
        if let Some(k) = &p.key {
            s.push_str(&format!(", key guess {k}"));
        }
        let bands: Vec<String> =
            BAND_NAMES.iter().zip(&p.bands_db).map(|(n, d)| format!("{} {:.0}", n.split(' ').next().unwrap_or(n), d)).collect();
        s.push_str(&format!("\n      band balance dB (relative to total): {}", bands.join(", ")));
        if let Some(d) = &self.drums {
            let steps: Vec<String> = d.steps.iter().map(|(v, st)| format!("\"{v}\":\"{st}\"")).collect();
            s.push_str(&format!(
                "\n      drum transcription ({} bar(s), steps_per_beat {}): {{{}}}",
                d.bars,
                d.steps_per_beat,
                steps.join(",")
            ));
        }
        if let Some(n) = &self.notes {
            let notes: Vec<String> = n
                .notes
                .iter()
                .map(|x| format!("{}@{}+{}", crate::theory::midi_to_name(x.pitch), fmt_num(x.beat), fmt_num(x.length)))
                .collect();
            s.push_str(&format!("\n      note transcription ({} bar(s), note@beat+length): {}", n.bars, notes.join(" ")));
        }
        s
    }
}

fn fmt_num(x: f64) -> String {
    let s = format!("{x:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prof() -> Profile {
        Profile {
            duration_secs: 4.0,
            rms_db: -14.0,
            peak_db: -1.0,
            centroid_hz: 1500.0,
            bands_db: vec![-12.0, -6.0, -8.0, -10.0, -12.0, -14.0, -16.0, -20.0, -30.0],
            onsets_per_sec: 4.0,
            attack_ms: Some(5.0),
            decay_ms: Some(120.0),
            low_peak_hz: Some(55.0),
            tempo_bpm: Some(124.0),
            key: None,
        }
    }

    #[test]
    fn identical_profiles_score_100() {
        let c = compare(&prof(), &prof(), None, None);
        assert!((c.score - 100.0).abs() < 1e-3, "{}", c.report());
    }

    #[test]
    fn differences_are_reported_in_actionable_terms() {
        let mut c = prof();
        c.bands_db[1] -= 6.0; // menos grave
        c.centroid_hz = 3000.0; // uma oitava mais brilhante
        c.decay_ms = Some(400.0);
        let cmp = compare(&c, &prof(), None, None);
        let r = cmp.report();
        assert!(cmp.score < 80.0, "{r}");
        assert!(r.contains("graves 60–120 Hz abaixo 6.0 dB"), "{r}");
        assert!(r.contains("mais brilhante"), "{r}");
        assert!(r.contains("encurte o decaimento"), "{r}");
    }

    #[test]
    fn note_similarity_ignores_octave() {
        let n = |beat: f64, pitch: u8| TranscribedNote { beat, pitch, length: 0.5, velocity: 1.0 };
        let a = NoteTranscript { bars: 1, notes: vec![n(0.0, 45), n(1.0, 48), n(2.0, 52)] };
        let b = NoteTranscript { bars: 1, notes: vec![n(0.0, 57), n(1.0, 60), n(2.5, 64)] };
        let (score, _) = note_similarity(&a, &b);
        assert!((score - 200.0 * 2.0 / 6.0).abs() < 1e-3, "{score}");
    }

    #[test]
    fn rhythm_similarity_counts_shared_hits() {
        let mk =
            |kick: &str| DrumTranscript { steps_per_beat: 4, bars: 1, steps: BTreeMap::from([("kick".to_string(), kick.to_string())]) };
        let (same, _) = rhythm_similarity(&mk("x...x...x...x..."), &mk("x...x...x...x..."));
        assert_eq!(same, 100.0);
        let (half, detail) = rhythm_similarity(&mk("x.......x......."), &mk("x...x...x...x..."));
        assert_eq!(half, 50.0, "{detail}");
    }
}
