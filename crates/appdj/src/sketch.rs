//! Esboços feitos com a boca e referências: argumentos dos comandos e conversão
//! das transcrições em operações (as mesmas que a IA usa).

use anyhow::{Result, anyhow, bail};
use appdj_copilot::{Proposal, free_track_id};
use appdj_core::model::Instrument;
use appdj_core::ops::{NoteSpec, Pitch, TrackKind};
use appdj_core::profile::{DrumTranscript, NoteTranscript};
use appdj_core::{Op, Project};

/// O que a gravação deve virar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SketchKind {
    Drums,
    Bass,
    Melody,
}

impl SketchKind {
    pub fn parse(s: &str) -> Option<SketchKind> {
        match s.to_lowercase().as_str() {
            "bateria" | "drums" | "beat" | "beatbox" | "batida" => Some(SketchKind::Drums),
            "baixo" | "bass" | "grave" => Some(SketchKind::Bass),
            "melodia" | "melody" | "lead" | "riff" => Some(SketchKind::Melody),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SketchKind::Drums => "bateria",
            SketchKind::Bass => "baixo",
            SketchKind::Melody => "melodia",
        }
    }

    fn default_track(self) -> (&'static str, TrackKind, Option<&'static str>) {
        match self {
            SketchKind::Drums => ("drums", TrackKind::Drums, None),
            SketchKind::Bass => ("bass", TrackKind::Synth, Some("sub_bass")),
            SketchKind::Melody => ("lead", TrackKind::Synth, Some("pluck")),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct VozArgs {
    pub path: String,
    pub kind: SketchKind,
    pub bar: f64,
    pub track: Option<String>,
    /// BPM em que a gravação foi feita (padrão: o do projeto).
    pub bpm: Option<f64>,
    /// Quantos compassos preencher repetindo o padrão (padrão: o tamanho gravado).
    pub fill_bars: Option<f64>,
}

/// Separa o primeiro argumento (aceita "caminho com espaços" entre aspas) do resto.
pub fn split_path(rest: &str) -> Result<(String, &str)> {
    let rest = rest.trim();
    if let Some(stripped) = rest.strip_prefix('"') {
        let end = stripped.find('"').ok_or_else(|| anyhow!("aspas não fechadas no caminho"))?;
        Ok((stripped[..end].to_string(), stripped[end + 1..].trim()))
    } else {
        let (p, r) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        Ok((p.to_string(), r.trim()))
    }
}

/// `/voz <arquivo> <bateria|baixo|melodia> [compasso N] [faixa ID] [bpm N] [compassos N]`
pub fn parse_voz(rest: &str) -> Result<VozArgs> {
    const USAGE: &str = "uso: /voz <arquivo> <bateria|baixo|melodia> [compasso N] [faixa ID] [bpm N] [compassos N]";
    let (path, tail) = split_path(rest)?;
    if path.is_empty() {
        bail!(USAGE);
    }
    let mut words = tail.split_whitespace();
    let kind = words.next().and_then(SketchKind::parse).ok_or_else(|| anyhow!(USAGE))?;
    let mut args = VozArgs { path, kind, bar: 1.0, track: None, bpm: None, fill_bars: None };
    while let Some(key) = words.next() {
        let val = words.next().ok_or_else(|| anyhow!("falta o valor de '{key}'. {USAGE}"))?;
        let num = || val.parse::<f64>().map_err(|_| anyhow!("'{val}' não é número ({key})"));
        match key {
            "compasso" | "bar" | "no" => args.bar = num()?,
            "faixa" | "track" => args.track = Some(val.to_string()),
            "bpm" => args.bpm = Some(num()?),
            "compassos" | "bars" => args.fill_bars = Some(num()?),
            other => bail!("opção desconhecida '{other}'. {USAGE}"),
        }
    }
    if args.bar < 1.0 {
        bail!("compasso começa em 1");
    }
    if let Some(b) = args.bpm
        && !(40.0..=250.0).contains(&b)
    {
        bail!("bpm deve estar entre 40 e 250");
    }
    Ok(args)
}

/// "83", "83.5", "1:23", "1:23.5", "0:01:23".
pub fn parse_time(s: &str) -> Option<f64> {
    let mut secs = 0.0;
    for part in s.split(':') {
        let v: f64 = part.trim().parse().ok()?;
        if v < 0.0 {
            return None;
        }
        secs = secs * 60.0 + v;
    }
    Some(secs)
}

/// "1:23-1:45" ou "83-105"; um único tempo = dali até o fim.
pub fn parse_range(s: &str) -> Option<(f64, Option<f64>)> {
    match s.split_once('-') {
        Some((a, b)) => {
            let (a, b) = (parse_time(a)?, parse_time(b)?);
            (b > a).then_some((a, Some(b)))
        }
        None => parse_time(s).map(|a| (a, None)),
    }
}

/// `/ref <arquivo|id_da_biblioteca> [início-fim] [as id]`
pub struct RefArgs {
    pub source: String,
    pub range: (f64, Option<f64>),
    pub id: Option<String>,
}

pub fn parse_ref(rest: &str) -> Result<RefArgs> {
    const USAGE: &str = "uso: /ref <arquivo|id> [início-fim, ex.: 1:23-1:45] [as id]";
    let (rest, id) = match rest.rsplit_once(" as ") {
        Some((r, id)) => (r, Some(id.trim().to_string())),
        None => (rest, None),
    };
    let (source, tail) = split_path(rest)?;
    if source.is_empty() {
        bail!(USAGE);
    }
    let range =
        if tail.is_empty() { (0.0, None) } else { parse_range(tail).ok_or_else(|| anyhow!("trecho inválido '{tail}'. {USAGE}"))? };
    Ok(RefArgs { source, range, id })
}

/// Escolhe a faixa de destino e as operações para criá-la, se preciso.
fn target_track(project: &Project, kind: SketchKind, wanted: Option<&str>) -> Result<(String, Vec<Op>, bool)> {
    let (base, tkind, preset) = kind.default_track();
    let fits = |inst: &Instrument| match kind {
        SketchKind::Drums => matches!(inst, Instrument::Drums { .. }),
        _ => matches!(inst, Instrument::Synth { .. } | Instrument::Sampler { .. }),
    };
    if let Some(id) = wanted {
        return match project.track(id) {
            Some(t) if fits(&t.instrument) => Ok((id.to_string(), vec![], true)),
            Some(_) => bail!("a faixa '{id}' não serve para {}", kind.label()),
            None => Ok((id.to_string(), vec![add_track(id, tkind, preset)], false)),
        };
    }
    // reaproveita uma faixa compatível com o nome padrão, senão cria uma nova
    if let Some(t) = project.tracks.iter().find(|t| t.id.starts_with(base) && fits(&t.instrument)) {
        return Ok((t.id.clone(), vec![], true));
    }
    let id = free_track_id(project, base);
    Ok((id.clone(), vec![add_track(&id, tkind, preset)], false))
}

fn add_track(id: &str, kind: TrackKind, preset: Option<&str>) -> Op {
    Op::AddTrack { id: id.to_string(), name: None, kind, preset: preset.map(String::from), sample: None, drum_style: None }
}

fn drum_op(track: &str, bar: f64, fill: f64, t: &DrumTranscript) -> Op {
    Op::AddDrumPattern {
        track: track.to_string(),
        bar,
        bars: fill,
        steps: t.steps.clone(),
        steps_per_beat: Some(t.steps_per_beat),
        swing: None,
    }
}

fn notes_op(track: &str, bar: f64, fill: f64, t: &NoteTranscript) -> Op {
    let notes = t
        .notes
        .iter()
        .map(|n| NoteSpec { beat: n.beat, pitch: Pitch::Midi(n.pitch as i64), length: n.length, velocity: Some(n.velocity) })
        .collect();
    let reps = (fill / t.bars as f64).ceil().max(1.0) as u32;
    Op::AddNotes { track: track.to_string(), bar, length_bars: t.bars as f64, notes, repeat: Some(reps) }
}

/// Opções a partir de um esboço: fiel e simplificada (a simplificada só entra se for diferente).
pub fn sketch_proposals(
    project: &Project,
    args: &VozArgs,
    drums: Option<(&DrumTranscript, &DrumTranscript)>,
    notes: Option<(&NoteTranscript, &NoteTranscript)>,
) -> Result<Vec<Proposal>> {
    let (track, mut setup, existed) = target_track(project, args.kind, args.track.as_deref())?;
    let recorded_bars = drums.map(|d| d.0.bars).or(notes.map(|n| n.0.bars)).unwrap_or(1) as f64;
    let fill = args.fill_bars.unwrap_or(recorded_bars).max(1.0);
    if existed {
        // substitui o que já houver nesse trecho, em vez de somar por cima
        setup.push(Op::ClearRange { track: track.clone(), from_bar: args.bar, to_bar: args.bar + fill });
    }
    let where_ = format!("na faixa '{track}', compassos {}–{}", args.bar, args.bar + fill);
    let mut out = Vec::new();
    match (drums, notes) {
        (Some((exact, simple)), _) => {
            let mut ops = setup.clone();
            ops.push(drum_op(&track, args.bar, fill, exact));
            out.push(Proposal {
                title: "Fiel à gravação".into(),
                description: format!("bateria como você fez, em semicolcheias, {where_}"),
                ops,
            });
            if simple.steps != exact.steps && !simple.steps.is_empty() {
                let mut ops = setup;
                ops.push(drum_op(&track, args.bar, fill, simple));
                out.push(Proposal { title: "Simplificada".into(), description: format!("só colcheias, sem notas fracas, {where_}"), ops });
            }
        }
        (None, Some((exact, simple))) => {
            let mut ops = setup.clone();
            ops.push(notes_op(&track, args.bar, fill, exact));
            out.push(Proposal {
                title: "Fiel à gravação".into(),
                description: format!("{} como você cantou (grade de semicolcheia), {where_}", args.kind.label()),
                ops,
            });
            if simple.notes != exact.notes {
                let mut ops = setup;
                ops.push(notes_op(&track, args.bar, fill, simple));
                out.push(Proposal {
                    title: "Simplificada".into(),
                    description: format!("grade de colcheia, notas repetidas emendadas, {where_}"),
                    ops,
                });
            }
        }
        (None, None) => bail!("nada para transcrever"),
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use appdj_core::apply_all;
    use appdj_core::profile::TranscribedNote;
    use std::collections::BTreeMap;

    #[test]
    fn parses_voz_arguments() {
        let a = parse_voz("\"minha voz.wav\" bateria compasso 17 bpm 126 compassos 8").unwrap();
        assert_eq!(a.path, "minha voz.wav");
        assert_eq!(a.kind, SketchKind::Drums);
        assert_eq!((a.bar, a.bpm, a.fill_bars), (17.0, Some(126.0), Some(8.0)));
        assert!(parse_voz("x.wav guitarra").is_err());
        assert!(parse_voz("x.wav baixo compasso").is_err());
    }

    #[test]
    fn parses_times_and_ranges() {
        assert_eq!(parse_time("1:23.5"), Some(83.5));
        assert_eq!(parse_time("0:01:00"), Some(60.0));
        assert_eq!(parse_range("1:23-1:45"), Some((83.0, Some(105.0))));
        assert_eq!(parse_range("90"), Some((90.0, None)));
        assert_eq!(parse_range("2:00-1:00"), None);
        let r = parse_ref("\"Love Gen.mp3\" 1:00-1:30 as kick_ref").unwrap();
        assert_eq!((r.source.as_str(), r.range, r.id.as_deref()), ("Love Gen.mp3", (60.0, Some(90.0)), Some("kick_ref")));
    }

    #[test]
    fn drum_sketch_proposals_apply_and_replace_existing_content() {
        let exact = DrumTranscript {
            steps_per_beat: 4,
            bars: 1,
            steps: BTreeMap::from([("kick".into(), "x...x...x...x...".into()), ("hat".into(), "..o...o...o...o.".into())]),
        };
        let simple = DrumTranscript { steps_per_beat: 4, bars: 1, steps: BTreeMap::from([("kick".into(), "x...x...x...x...".into())]) };
        let args = parse_voz("v.wav bateria compasso 5 compassos 4").unwrap();
        let p0 = Project::new("t", 124.0);
        let props = sketch_proposals(&p0, &args, Some((&exact, &simple)), None).unwrap();
        assert_eq!(props.len(), 2);
        let after = apply_all(&p0, &props[0].ops).unwrap();
        assert_eq!(after.tracks[0].id, "drums");
        // na segunda vez a faixa já existe: limpa o trecho e não duplica notas
        let again = sketch_proposals(&after, &args, Some((&exact, &simple)), None).unwrap();
        assert!(matches!(again[0].ops[0], Op::ClearRange { .. }));
        let twice = apply_all(&after, &again[0].ops).unwrap();
        let count = |p: &Project| {
            p.tracks[0]
                .clips
                .iter()
                .map(|c| match &c.content {
                    appdj_core::ClipContent::Notes { notes } => notes.len(),
                    _ => 0,
                })
                .sum::<usize>()
        };
        assert_eq!(count(&after), count(&twice));
        assert_eq!(count(&after), 4 * 4 + 4 * 4, "4 kicks + 4 hats por compasso, 4 compassos");
    }

    #[test]
    fn melody_sketch_repeats_to_fill() {
        let t = NoteTranscript { bars: 1, notes: vec![TranscribedNote { beat: 0.0, pitch: 69, length: 1.0, velocity: 0.9 }] };
        let args = parse_voz("v.wav melodia compassos 4").unwrap();
        let props = sketch_proposals(&Project::new("t", 124.0), &args, None, Some((&t, &t))).unwrap();
        assert_eq!(props.len(), 1, "simplificada igual à fiel não vira opção");
        let p = apply_all(&Project::new("t", 124.0), &props[0].ops).unwrap();
        assert_eq!(p.tracks[0].id, "lead");
        let n: usize = p.tracks[0]
            .clips
            .iter()
            .map(|c| match &c.content {
                appdj_core::ClipContent::Notes { notes } => notes.len(),
                _ => 0,
            })
            .sum();
        assert_eq!(n, 4, "1 nota repetida em 4 compassos");
    }
}
