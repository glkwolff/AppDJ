//! A "linguagem de edição" do AppDJ.
//!
//! A IA nunca gera áudio: ela propõe listas de [`Op`] (como um diff no Cursor). O usuário pré-escuta,
//! aplica ou descarta. As mesmas operações servem para edição manual (`/op {...}`) e para testes.
//!
//! Convenções expostas à IA:
//! - `bar` é 1-indexado (compasso 1 = início da música). Pode ser fracionário (17.5 = metade do compasso 17).
//! - Tempos dentro de padrões (`beat`, `length`) são em beats (semínimas) relativos ao início do padrão.
//! - Alturas aceitam nome ("C3", "F#2") ou número MIDI (C4 = 60).

use crate::model::*;
use crate::theory::{Chord, parse_note_name};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use thiserror::Error;

#[derive(Debug, Error, Clone, PartialEq)]
pub enum OpError {
    #[error("faixa '{0}' não existe")]
    UnknownTrack(String),
    #[error("já existe uma faixa com id '{0}'")]
    DuplicateTrack(String),
    #[error("sample '{0}' não está na biblioteca")]
    UnknownSample(String),
    #[error("preset de synth '{0}' não existe")]
    UnknownPreset(String),
    #[error("peça de bateria '{0}' não existe (use kick, snare, clap, hat, open_hat, tom, rim, crash, ride, perc, shaker)")]
    UnknownDrumVoice(String),
    #[error("altura inválida: {0}")]
    BadPitch(String),
    #[error("acorde inválido: '{0}'")]
    BadChord(String),
    #[error("faixa '{track}' é do tipo {kind}; esta operação exige {expected}")]
    WrongTrackKind { track: String, kind: String, expected: String },
    #[error("valor inválido para {field}: {msg}")]
    Invalid { field: String, msg: String },
}

fn invalid(field: &str, msg: impl Into<String>) -> OpError {
    OpError::Invalid { field: field.to_string(), msg: msg.into() }
}

/// Altura: nome ("C3") ou número MIDI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Pitch {
    Midi(i64),
    Name(String),
}

impl Pitch {
    pub fn resolve(&self) -> Result<u8, OpError> {
        match self {
            Pitch::Midi(m) if (0..=127).contains(m) => Ok(*m as u8),
            Pitch::Midi(m) => Err(OpError::BadPitch(m.to_string())),
            Pitch::Name(n) => parse_note_name(n).ok_or_else(|| OpError::BadPitch(n.clone())),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoteSpec {
    /// Início em beats, relativo ao início do padrão.
    pub beat: f64,
    pub pitch: Pitch,
    /// Duração em beats.
    pub length: f64,
    #[serde(default)]
    pub velocity: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TrackKind {
    #[default]
    Audio,
    Drums,
    Synth,
    Sampler,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ChordStyle {
    /// Acorde segurado pela duração inteira.
    #[default]
    Sustain,
    /// Acordes curtos nos contratempos (house/garage).
    Stab,
    /// Arpejo em semicolcheias subindo.
    Arp,
    /// Acorde repetido em colcheias.
    Pulse,
    /// Só a fundamental (ou baixo da barra), segurada — linha de baixo.
    BassRoot,
    /// Fundamental em colcheias — baixo "motor".
    BassEighths,
    /// Baixo nos contratempos (clássico house).
    BassOffbeat,
    /// Fundamental alternando oitavas em colcheias (disco/eurodance).
    BassOctaves,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct SynthPatch {
    pub waveform: Option<Waveform>,
    pub unison: Option<u8>,
    pub detune_cents: Option<f32>,
    pub sub_level: Option<f32>,
    pub octave: Option<i8>,
    pub attack: Option<f32>,
    pub decay: Option<f32>,
    pub sustain: Option<f32>,
    pub release: Option<f32>,
    pub cutoff_hz: Option<f32>,
    pub resonance: Option<f32>,
    pub filter_env_octaves: Option<f32>,
    pub filter_decay: Option<f32>,
    pub glide: Option<f32>,
    pub drive: Option<f32>,
    pub gain_db: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AutoPoint {
    pub bar: f64,
    pub value: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Op {
    SetTempo {
        bpm: f64,
    },
    SetKey {
        key: String,
    },
    AddTrack {
        /// id curto em snake_case escolhido por quem propõe (ex.: "acid_bass").
        id: String,
        #[serde(default)]
        name: Option<String>,
        kind: TrackKind,
        /// Para synth: nome do preset.
        #[serde(default)]
        preset: Option<String>,
        /// Para sampler: id do sample.
        #[serde(default)]
        sample: Option<String>,
        /// Para drums.
        #[serde(default)]
        drum_style: Option<DrumStyle>,
    },
    RemoveTrack {
        track: String,
    },
    AddAudioClip {
        track: String,
        sample: String,
        bar: f64,
        /// Duração em compassos; omitido = até o fim do áudio.
        #[serde(default)]
        length_bars: Option<f64>,
        /// Começar o áudio a partir deste compasso *do próprio áudio* (pela grade detectada). Ex.: 33 pula a intro.
        #[serde(default)]
        from_bar: Option<f64>,
        /// Ajustar a velocidade para o BPM do projeto (padrão: true quando o BPM do sample é conhecido).
        #[serde(default)]
        sync: Option<bool>,
        /// Preservar a tonalidade ao ajustar a velocidade (time-stretch). Padrão: true.
        /// false = modo toca-discos (tempo e altura mudam juntos).
        #[serde(default)]
        keep_pitch: Option<bool>,
        /// Transpor o áudio em semitons (−12 a +12), mantendo o tempo. Ex.: um vocal em A minor
        /// numa música em C minor: +3 (ou −9).
        #[serde(default)]
        semitones: Option<f64>,
        #[serde(default)]
        gain_db: Option<f32>,
        #[serde(default)]
        fade_in_beats: Option<f64>,
        #[serde(default)]
        fade_out_beats: Option<f64>,
    },
    AddNotes {
        track: String,
        bar: f64,
        /// Tamanho do padrão em compassos.
        length_bars: f64,
        notes: Vec<NoteSpec>,
        /// Quantas vezes repetir o padrão em sequência (padrão 1).
        #[serde(default)]
        repeat: Option<u32>,
    },
    AddDrumPattern {
        track: String,
        bar: f64,
        /// Quantos compassos preencher repetindo o padrão.
        bars: f64,
        /// peça -> passos. 'X' acento, 'x' normal, 'o' ghost, '.' ou '-' pausa. Padrão de 16 passos = 1 compasso em semicolcheias.
        steps: BTreeMap<String, String>,
        /// Passos por beat (padrão 4 = semicolcheias).
        #[serde(default)]
        steps_per_beat: Option<u32>,
        /// Swing 0..0.5 aplicado aos passos ímpares.
        #[serde(default)]
        swing: Option<f32>,
    },
    AddChords {
        track: String,
        bar: f64,
        chords: Vec<String>,
        #[serde(default)]
        bars_per_chord: Option<f64>,
        #[serde(default)]
        style: Option<ChordStyle>,
        /// Oitava de referência (padrão 4 para acordes, 2 para estilos de baixo).
        #[serde(default)]
        octave: Option<i32>,
        /// Repetir a progressão N vezes (padrão 1).
        #[serde(default)]
        repeat: Option<u32>,
    },
    ClearRange {
        track: String,
        from_bar: f64,
        to_bar: f64,
    },
    SetMixer {
        track: String,
        #[serde(default)]
        gain_db: Option<f32>,
        #[serde(default)]
        pan: Option<f32>,
        #[serde(default)]
        mute: Option<bool>,
        #[serde(default)]
        solo: Option<bool>,
    },
    AddEffect {
        track: String,
        effect: Effect,
    },
    RemoveEffect {
        track: String,
        effect_type: String,
    },
    Automate {
        track: String,
        param: AutoParam,
        points: Vec<AutoPoint>,
    },
    SetSynth {
        track: String,
        #[serde(default)]
        preset: Option<String>,
        #[serde(default)]
        params: Option<SynthPatch>,
    },
    SetDrumSample {
        track: String,
        voice: String,
        sample: String,
    },
}

impl Op {
    /// Descrição curta, para listar propostas.
    pub fn summary(&self) -> String {
        match self {
            Op::SetTempo { bpm } => format!("tempo → {bpm} BPM"),
            Op::SetKey { key } => format!("tonalidade → {key}"),
            Op::AddTrack { id, kind, preset, .. } => match preset {
                Some(p) => format!("nova faixa '{id}' ({kind:?}, {p})"),
                None => format!("nova faixa '{id}' ({kind:?})"),
            },
            Op::RemoveTrack { track } => format!("remover faixa '{track}'"),
            Op::AddAudioClip { track, sample, bar, .. } => format!("'{sample}' em '{track}' no compasso {bar}"),
            Op::AddNotes { track, bar, notes, repeat, .. } => {
                format!("{} notas em '{track}' a partir do compasso {bar} (x{})", notes.len(), repeat.unwrap_or(1))
            }
            Op::AddDrumPattern { track, bar, bars, steps, .. } => {
                let voices: Vec<_> = steps.keys().cloned().collect();
                format!("bateria em '{track}' compassos {bar}–{} ({})", bar + bars, voices.join(", "))
            }
            Op::AddChords { track, bar, chords, style, .. } => {
                format!("acordes {} em '{track}' a partir do compasso {bar} ({:?})", chords.join(" "), style.unwrap_or_default())
            }
            Op::ClearRange { track, from_bar, to_bar } => format!("limpar '{track}' compassos {from_bar}–{to_bar}"),
            Op::SetMixer { track, gain_db, pan, mute, solo } => {
                let mut parts = vec![];
                if let Some(g) = gain_db {
                    parts.push(format!("ganho {g:+.1} dB"));
                }
                if let Some(p) = pan {
                    parts.push(format!("pan {p:+.2}"));
                }
                if let Some(m) = mute {
                    parts.push(if *m { "mute".into() } else { "unmute".into() });
                }
                if let Some(s) = solo {
                    parts.push(if *s { "solo".into() } else { "unsolo".into() });
                }
                format!("mixer '{track}': {}", parts.join(", "))
            }
            Op::AddEffect { track, effect } => format!("efeito {} em '{track}'", effect.type_name()),
            Op::RemoveEffect { track, effect_type } => format!("remover {effect_type} de '{track}'"),
            Op::Automate { track, param, points } => {
                let a = points.first().map(|p| p.bar).unwrap_or(0.0);
                let b = points.last().map(|p| p.bar).unwrap_or(0.0);
                format!("automação {param:?} em '{track}' compassos {a}–{b}")
            }
            Op::SetSynth { track, preset, .. } => match preset {
                Some(p) => format!("synth de '{track}' → {p}"),
                None => format!("ajustar synth de '{track}'"),
            },
            Op::SetDrumSample { track, voice, sample } => format!("'{voice}' de '{track}' → sample '{sample}'"),
        }
    }
}

fn check_bar(field: &str, bar: f64) -> Result<(), OpError> {
    if !bar.is_finite() || bar < 1.0 {
        return Err(invalid(field, format!("{bar} (compassos começam em 1)")));
    }
    if bar > 2000.0 {
        return Err(invalid(field, format!("{bar} (máximo 2000)")));
    }
    Ok(())
}

fn check_positive(field: &str, v: f64, max: f64) -> Result<(), OpError> {
    if !v.is_finite() || v <= 0.0 || v > max {
        return Err(invalid(field, format!("{v} (deve estar entre 0 e {max})")));
    }
    Ok(())
}

fn check_range(field: &str, v: f32, lo: f32, hi: f32) -> Result<(), OpError> {
    if !v.is_finite() || v < lo || v > hi {
        return Err(invalid(field, format!("{v} (deve estar entre {lo} e {hi})")));
    }
    Ok(())
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 40
        && id != MASTER_ID
        && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

fn validate_effect(e: &Effect) -> Result<(), OpError> {
    match *e {
        Effect::Eq { low_db, mid_db, high_db } => {
            check_range("low_db", low_db, -40.0, 12.0)?;
            check_range("mid_db", mid_db, -40.0, 12.0)?;
            check_range("high_db", high_db, -40.0, 12.0)
        }
        Effect::Lowpass { cutoff_hz, resonance } | Effect::Highpass { cutoff_hz, resonance } => {
            check_range("cutoff_hz", cutoff_hz, 20.0, 20000.0)?;
            check_range("resonance", resonance, 0.0, 1.0)
        }
        Effect::Delay { time_beats, feedback, mix } => {
            check_range("time_beats", time_beats, 0.0625, 4.0)?;
            check_range("feedback", feedback, 0.0, 0.95)?;
            check_range("mix", mix, 0.0, 1.0)
        }
        Effect::Reverb { size, damping, mix } => {
            check_range("size", size, 0.0, 1.0)?;
            check_range("damping", damping, 0.0, 1.0)?;
            check_range("mix", mix, 0.0, 1.0)
        }
        Effect::Compressor { threshold_db, ratio, attack_ms, release_ms, makeup_db } => {
            check_range("threshold_db", threshold_db, -60.0, 0.0)?;
            check_range("ratio", ratio, 1.0, 30.0)?;
            check_range("attack_ms", attack_ms, 0.1, 300.0)?;
            check_range("release_ms", release_ms, 5.0, 3000.0)?;
            check_range("makeup_db", makeup_db, -12.0, 24.0)
        }
        Effect::Distortion { drive, mix } => {
            check_range("drive", drive, 0.0, 1.0)?;
            check_range("mix", mix, 0.0, 1.0)
        }
        Effect::Sidechain { amount, release_beats } => {
            check_range("amount", amount, 0.0, 1.0)?;
            check_range("release_beats", release_beats, 0.05, 1.0)
        }
    }
}

fn track_kind_err(t: &Track, expected: &str) -> OpError {
    OpError::WrongTrackKind { track: t.id.clone(), kind: t.instrument.kind().into(), expected: expected.into() }
}

fn get_track<'a>(p: &'a mut Project, id: &str) -> Result<&'a mut Track, OpError> {
    p.track_mut(id).ok_or_else(|| OpError::UnknownTrack(id.to_string()))
}

fn push_notes_clip(track: &mut Track, start_beat: f64, length_beats: f64, notes: Vec<Note>) {
    track.clips.push(Clip { start_beat, length_beats, content: ClipContent::Notes { notes } });
    track.clips.sort_by(|a, b| a.start_beat.total_cmp(&b.start_beat));
}

fn parse_steps(pattern: &str) -> Result<Vec<Option<f32>>, OpError> {
    let mut out = Vec::new();
    for c in pattern.chars() {
        match c {
            'X' => out.push(Some(1.0)),
            'x' => out.push(Some(0.8)),
            'o' | 'O' => out.push(Some(0.45)),
            '.' | '-' | '_' | '0' => out.push(None),
            ' ' | '|' => {}
            other => return Err(invalid("steps", format!("caractere '{other}' (use X x o . -)"))),
        }
    }
    if out.is_empty() {
        return Err(invalid("steps", "padrão vazio"));
    }
    Ok(out)
}

/// Gera as notas de uma progressão de acordes.
pub fn chord_notes(chords: &[Chord], beats_per_chord: f64, style: ChordStyle, octave: i32) -> Vec<Note> {
    let mut notes = Vec::new();
    let mut prev_center = ((octave + 1) * 12 + 4) as f32; // por volta de E da oitava
    for (i, chord) in chords.iter().enumerate() {
        let t0 = i as f64 * beats_per_chord;
        let voicing = chord.voiced_near(prev_center);
        prev_center = voicing.iter().map(|&n| n as f32).sum::<f32>() / voicing.len().max(1) as f32;
        let bass = chord.bass_note(octave);
        let mut push = |start: f64, length: f64, pitch: u8, vel: f32| {
            notes.push(Note { start: t0 + start, length, pitch, velocity: vel });
        };
        let steps = |div: f64| (beats_per_chord * div).round().max(1.0) as usize;
        match style {
            ChordStyle::Sustain => {
                for &n in &voicing {
                    push(0.0, beats_per_chord, n, 0.75);
                }
            }
            ChordStyle::Stab => {
                for k in 0..steps(1.0) {
                    for &n in &voicing {
                        push(k as f64 + 0.5, 0.25, n, 0.85);
                    }
                }
            }
            ChordStyle::Pulse => {
                for k in 0..steps(2.0) {
                    for &n in &voicing {
                        push(k as f64 * 0.5, 0.4, n, if k % 2 == 0 { 0.85 } else { 0.65 });
                    }
                }
            }
            ChordStyle::Arp => {
                let mut seq = voicing.clone();
                seq.push(voicing[0].saturating_add(12));
                for k in 0..steps(4.0) {
                    push(k as f64 * 0.25, 0.22, seq[k % seq.len()], if k % 4 == 0 { 0.9 } else { 0.7 });
                }
            }
            ChordStyle::BassRoot => push(0.0, beats_per_chord, bass, 0.9),
            ChordStyle::BassEighths => {
                for k in 0..steps(2.0) {
                    push(k as f64 * 0.5, 0.45, bass, if k % 2 == 0 { 0.9 } else { 0.75 });
                }
            }
            ChordStyle::BassOffbeat => {
                for k in 0..steps(1.0) {
                    push(k as f64 + 0.5, 0.4, bass, 0.9);
                }
            }
            ChordStyle::BassOctaves => {
                for k in 0..steps(2.0) {
                    let p = if k % 2 == 0 { bass } else { bass.saturating_add(12) };
                    push(k as f64 * 0.5, 0.4, p, 0.85);
                }
            }
        }
    }
    notes
}

impl ChordStyle {
    pub fn is_bass(self) -> bool {
        matches!(self, ChordStyle::BassRoot | ChordStyle::BassEighths | ChordStyle::BassOffbeat | ChordStyle::BassOctaves)
    }
}

/// Aplica uma operação ao projeto. Em caso de erro o projeto pode ter sido parcialmente alterado;
/// use [`apply_all`] para aplicação atômica.
pub fn apply(p: &mut Project, op: &Op) -> Result<(), OpError> {
    let bpb = p.beats_per_bar as f64;
    match op {
        Op::SetTempo { bpm } => {
            if !(40.0..=250.0).contains(bpm) {
                return Err(invalid("bpm", format!("{bpm} (40..250)")));
            }
            p.bpm = *bpm;
        }
        Op::SetKey { key } => {
            let k = crate::theory::Key::parse(key).ok_or_else(|| invalid("key", format!("'{key}' (ex.: 'A minor', 'F# major', '8A')")))?;
            p.key = Some(k.to_string());
        }
        Op::AddTrack { id, name, kind, preset, sample, drum_style } => {
            if !valid_id(id) {
                return Err(invalid("id", format!("'{id}' (use minúsculas, números, _ ou -, até 40 caracteres; 'master' é reservado)")));
            }
            if p.track(id).is_some() {
                return Err(OpError::DuplicateTrack(id.clone()));
            }
            let instrument = match kind {
                TrackKind::Audio => Instrument::Audio,
                TrackKind::Drums => Instrument::Drums { style: drum_style.unwrap_or_default(), samples: BTreeMap::new() },
                TrackKind::Synth => {
                    let name = preset.as_deref().unwrap_or("pluck");
                    Instrument::Synth { params: SynthParams::preset(name).ok_or_else(|| OpError::UnknownPreset(name.into()))? }
                }
                TrackKind::Sampler => {
                    let s = sample.as_ref().ok_or_else(|| invalid("sample", "sampler exige 'sample'"))?;
                    if p.sample(s).is_none() {
                        return Err(OpError::UnknownSample(s.clone()));
                    }
                    Instrument::Sampler { sample: s.clone(), root_note: 60 }
                }
            };
            let display = name.clone().unwrap_or_else(|| id.replace(['_', '-'], " "));
            p.tracks.push(Track::new(id, &display, instrument));
        }
        Op::RemoveTrack { track } => {
            let before = p.tracks.len();
            p.tracks.retain(|t| &t.id != track);
            if p.tracks.len() == before {
                return Err(OpError::UnknownTrack(track.clone()));
            }
        }
        Op::AddAudioClip {
            track,
            sample,
            bar,
            length_bars,
            from_bar,
            sync,
            keep_pitch,
            semitones,
            gain_db,
            fade_in_beats,
            fade_out_beats,
        } => {
            check_bar("bar", *bar)?;
            let s = p.sample(sample).ok_or_else(|| OpError::UnknownSample(sample.clone()))?.clone();
            let analysis = s.analysis.as_ref();
            let sample_bpm = analysis.and_then(|a| a.bpm);
            let want_sync = sync.unwrap_or(sample_bpm.is_some());
            let rate = match (want_sync, sample_bpm) {
                (true, Some(sbpm)) => p.bpm / sbpm,
                (true, None) => return Err(invalid("sync", format!("BPM do sample '{sample}' é desconhecido; use sync=false"))),
                (false, _) => 1.0,
            };
            if !(0.5..=2.0).contains(&rate) {
                return Err(invalid(
                    "sync",
                    format!("ajustar {} BPM → {} BPM exige taxa {rate:.2} (limite 0.5–2.0)", sample_bpm.unwrap_or(0.0), p.bpm),
                ));
            }
            let offset_secs = match from_bar {
                None => 0.0,
                Some(fb) => {
                    check_bar("from_bar", *fb)?;
                    let sbpm = sample_bpm.ok_or_else(|| invalid("from_bar", "BPM do sample desconhecido"))?;
                    let first = analysis.map(|a| a.first_beat_secs).unwrap_or(0.0);
                    first + (fb - 1.0) * bpb * 60.0 / sbpm
                }
            };
            if offset_secs >= s.duration_secs {
                return Err(invalid("from_bar", "começa depois do fim do áudio"));
            }
            let available = p.audio_len_beats(&s, offset_secs, rate);
            let length_beats = match length_bars {
                Some(lb) => {
                    check_positive("length_bars", *lb, 1000.0)?;
                    (lb * bpb).min(available)
                }
                None => available,
            };
            if let Some(g) = gain_db {
                check_range("gain_db", *g, -60.0, 12.0)?;
            }
            if let Some(st) = semitones {
                check_range("semitones", *st as f32, -12.0, 12.0)?;
            }
            let start_beat = p.bar_to_beat(*bar);
            let t = get_track(p, track)?;
            if !matches!(t.instrument, Instrument::Audio) {
                return Err(track_kind_err(t, "audio"));
            }
            t.clips.push(Clip {
                start_beat,
                length_beats,
                content: ClipContent::Audio {
                    sample: sample.clone(),
                    offset_secs,
                    rate,
                    keep_pitch: keep_pitch.unwrap_or(true),
                    semitones: semitones.unwrap_or(0.0),
                    gain_db: gain_db.unwrap_or(0.0),
                    fade_in_beats: fade_in_beats.unwrap_or(0.0).clamp(0.0, length_beats),
                    fade_out_beats: fade_out_beats.unwrap_or(0.0).clamp(0.0, length_beats),
                },
            });
            t.clips.sort_by(|a, b| a.start_beat.total_cmp(&b.start_beat));
        }
        Op::AddNotes { track, bar, length_bars, notes, repeat } => {
            check_bar("bar", *bar)?;
            check_positive("length_bars", *length_bars, 256.0)?;
            let reps = repeat.unwrap_or(1).clamp(1, 256);
            let len = length_bars * bpb;
            let mut resolved = Vec::with_capacity(notes.len());
            for n in notes {
                if !n.beat.is_finite() || n.beat < 0.0 || n.beat >= len {
                    return Err(invalid("notes.beat", format!("{} (deve estar em 0..{len})", n.beat)));
                }
                check_positive("notes.length", n.length, 64.0)?;
                let vel = n.velocity.unwrap_or(0.8);
                check_range("notes.velocity", vel, 0.0, 1.0)?;
                resolved.push(Note { start: n.beat, length: n.length, pitch: n.pitch.resolve()?, velocity: vel });
            }
            let start = p.bar_to_beat(*bar);
            let t = get_track(p, track)?;
            if matches!(t.instrument, Instrument::Audio) {
                return Err(track_kind_err(t, "drums, synth ou sampler"));
            }
            for r in 0..reps {
                push_notes_clip(t, start + r as f64 * len, len, resolved.clone());
            }
        }
        Op::AddDrumPattern { track, bar, bars, steps, steps_per_beat, swing } => {
            check_bar("bar", *bar)?;
            check_positive("bars", *bars, 512.0)?;
            let spb = steps_per_beat.unwrap_or(4);
            if !(1..=8).contains(&spb) {
                return Err(invalid("steps_per_beat", format!("{spb} (1..8)")));
            }
            let swing = swing.unwrap_or(0.0);
            check_range("swing", swing, 0.0, 0.5)?;
            let step_len = 1.0 / spb as f64;
            let total_beats = bars * bpb;
            let mut notes = Vec::new();
            for (voice, pattern) in steps {
                let pitch = drum_voice_note(voice).ok_or_else(|| OpError::UnknownDrumVoice(voice.clone()))?;
                let cells = parse_steps(pattern)?;
                let n_steps = (total_beats / step_len).round() as usize;
                for i in 0..n_steps {
                    if let Some(vel) = cells[i % cells.len()] {
                        let mut start = i as f64 * step_len;
                        if i % 2 == 1 {
                            start += swing as f64 * step_len;
                        }
                        notes.push(Note { start, length: step_len, pitch, velocity: vel });
                    }
                }
            }
            notes.sort_by(|a, b| a.start.total_cmp(&b.start));
            let start = p.bar_to_beat(*bar);
            let t = get_track(p, track)?;
            if !matches!(t.instrument, Instrument::Drums { .. }) {
                return Err(track_kind_err(t, "drums"));
            }
            push_notes_clip(t, start, total_beats, notes);
        }
        Op::AddChords { track, bar, chords, bars_per_chord, style, octave, repeat } => {
            check_bar("bar", *bar)?;
            if chords.is_empty() {
                return Err(invalid("chords", "lista vazia"));
            }
            let bpc = bars_per_chord.unwrap_or(1.0);
            check_positive("bars_per_chord", bpc, 64.0)?;
            let style = style.unwrap_or_default();
            let octave = octave.unwrap_or(if style.is_bass() { 2 } else { 4 });
            if !(0..=7).contains(&octave) {
                return Err(invalid("octave", format!("{octave} (0..7)")));
            }
            let parsed: Vec<Chord> =
                chords.iter().map(|c| Chord::parse(c).ok_or_else(|| OpError::BadChord(c.clone()))).collect::<Result<_, _>>()?;
            let notes = chord_notes(&parsed, bpc * bpb, style, octave);
            let len = bpc * bpb * parsed.len() as f64;
            let reps = repeat.unwrap_or(1).clamp(1, 128);
            let start = p.bar_to_beat(*bar);
            let t = get_track(p, track)?;
            if matches!(t.instrument, Instrument::Audio | Instrument::Drums { .. }) {
                return Err(track_kind_err(t, "synth ou sampler"));
            }
            for r in 0..reps {
                push_notes_clip(t, start + r as f64 * len, len, notes.clone());
            }
        }
        Op::ClearRange { track, from_bar, to_bar } => {
            check_bar("from_bar", *from_bar)?;
            check_bar("to_bar", *to_bar)?;
            if to_bar <= from_bar {
                return Err(invalid("to_bar", "deve ser maior que from_bar"));
            }
            let (a, b) = (p.bar_to_beat(*from_bar), p.bar_to_beat(*to_bar));
            let spb = p.seconds_per_beat();
            let t = get_track(p, track)?;
            clear_range(t, a, b, spb);
        }
        Op::SetMixer { track, gain_db, pan, mute, solo } => {
            if let Some(g) = gain_db {
                check_range("gain_db", *g, -60.0, 12.0)?;
            }
            if let Some(pn) = pan {
                check_range("pan", *pn, -1.0, 1.0)?;
            }
            if track == MASTER_ID {
                if pan.is_some() || mute.is_some() || solo.is_some() {
                    return Err(invalid("track", "no master só é possível ajustar gain_db"));
                }
                if let Some(g) = gain_db {
                    p.master.gain_db = *g;
                }
                return Ok(());
            }
            let t = get_track(p, track)?;
            if let Some(g) = gain_db {
                t.gain_db = *g;
            }
            if let Some(pn) = pan {
                t.pan = *pn;
            }
            if let Some(m) = mute {
                t.mute = *m;
            }
            if let Some(s) = solo {
                t.solo = *s;
            }
        }
        Op::AddEffect { track, effect } => {
            validate_effect(effect)?;
            let effects = effects_of(p, track)?;
            match effects.iter_mut().find(|e| e.type_name() == effect.type_name()) {
                Some(existing) => *existing = effect.clone(),
                None => effects.push(effect.clone()),
            }
        }
        Op::RemoveEffect { track, effect_type } => {
            let effects = effects_of(p, track)?;
            let before = effects.len();
            effects.retain(|e| e.type_name() != effect_type);
            if effects.len() == before {
                return Err(invalid("effect_type", format!("'{track}' não tem efeito '{effect_type}'")));
            }
        }
        Op::Automate { track, param, points } => {
            if points.is_empty() {
                return Err(invalid("points", "lista vazia"));
            }
            let (lo, hi) = match param {
                AutoParam::GainDb => (-60.0, 12.0),
                AutoParam::Pan | AutoParam::Filter => (-1.0, 1.0),
                AutoParam::LowDb => (-40.0, 12.0),
            };
            let mut pts = Vec::with_capacity(points.len());
            for pt in points {
                check_bar("points.bar", pt.bar)?;
                check_range("points.value", pt.value, lo, hi)?;
                pts.push((p.bar_to_beat(pt.bar), pt.value));
            }
            pts.sort_by(|a, b| a.0.total_cmp(&b.0));
            let (a, b) = (pts[0].0, pts[pts.len() - 1].0);
            let lanes = automation_of(p, track)?;
            let lane = match lanes.iter_mut().position(|l| l.param == *param) {
                Some(i) => &mut lanes[i],
                None => {
                    lanes.push(AutomationLane { param: *param, points: vec![] });
                    lanes.last_mut().expect("acabou de inserir")
                }
            };
            lane.points.retain(|(beat, _)| *beat < a || *beat > b);
            lane.points.extend(pts);
            lane.points.sort_by(|x, y| x.0.total_cmp(&y.0));
        }
        Op::SetSynth { track, preset, params } => {
            let t = get_track(p, track)?;
            let Instrument::Synth { params: current } = &mut t.instrument else {
                return Err(track_kind_err(t, "synth"));
            };
            if let Some(name) = preset {
                *current = SynthParams::preset(name).ok_or_else(|| OpError::UnknownPreset(name.clone()))?;
            }
            if let Some(patch) = params {
                apply_patch(current, patch)?;
            }
        }
        Op::SetDrumSample { track, voice, sample } => {
            if drum_voice_note(voice).is_none() {
                return Err(OpError::UnknownDrumVoice(voice.clone()));
            }
            if p.sample(sample).is_none() {
                return Err(OpError::UnknownSample(sample.clone()));
            }
            let t = get_track(p, track)?;
            let Instrument::Drums { samples, .. } = &mut t.instrument else {
                return Err(track_kind_err(t, "drums"));
            };
            let canonical = crate::model::drum_note_voice(drum_voice_note(voice).expect("validado")).expect("tabela");
            samples.insert(canonical.to_string(), sample.clone());
        }
    }
    Ok(())
}

fn effects_of<'a>(p: &'a mut Project, track: &str) -> Result<&'a mut Vec<Effect>, OpError> {
    if track == MASTER_ID {
        return Ok(&mut p.master.effects);
    }
    Ok(&mut get_track(p, track)?.effects)
}

fn automation_of<'a>(p: &'a mut Project, track: &str) -> Result<&'a mut Vec<AutomationLane>, OpError> {
    if track == MASTER_ID {
        return Ok(&mut p.master.automation);
    }
    Ok(&mut get_track(p, track)?.automation)
}

fn apply_patch(s: &mut SynthParams, patch: &SynthPatch) -> Result<(), OpError> {
    macro_rules! set {
        ($field:ident, $lo:expr, $hi:expr) => {
            if let Some(v) = patch.$field {
                check_range(stringify!($field), v as f32, $lo, $hi)?;
                s.$field = v;
            }
        };
    }
    if let Some(w) = patch.waveform {
        s.waveform = w;
    }
    set!(unison, 1.0, 7.0);
    set!(detune_cents, 0.0, 100.0);
    set!(sub_level, 0.0, 1.0);
    set!(octave, -3.0, 3.0);
    set!(attack, 0.0, 10.0);
    set!(decay, 0.0, 10.0);
    set!(sustain, 0.0, 1.0);
    set!(release, 0.0, 10.0);
    set!(cutoff_hz, 20.0, 20000.0);
    set!(resonance, 0.0, 1.0);
    set!(filter_env_octaves, -8.0, 8.0);
    set!(filter_decay, 0.0, 10.0);
    set!(glide, 0.0, 2.0);
    set!(drive, 0.0, 1.0);
    set!(gain_db, -60.0, 12.0);
    s.preset = format!("{} (editado)", s.preset.trim_end_matches(" (editado)"));
    Ok(())
}

/// Remove o conteúdo de `[a, b)` (em beats) de uma faixa.
fn clear_range(t: &mut Track, a: f64, b: f64, seconds_per_beat: f64) {
    let mut kept = Vec::new();
    for clip in t.clips.drain(..) {
        let (cs, ce) = (clip.start_beat, clip.start_beat + clip.length_beats);
        if ce <= a || cs >= b {
            kept.push(clip);
            continue;
        }
        match clip.content {
            ClipContent::Notes { notes } => {
                let remaining: Vec<Note> = notes
                    .into_iter()
                    .filter(|n| {
                        let abs = cs + n.start;
                        abs < a || abs >= b
                    })
                    .collect();
                if !remaining.is_empty() {
                    kept.push(Clip { start_beat: cs, length_beats: clip.length_beats, content: ClipContent::Notes { notes: remaining } });
                }
            }
            ClipContent::Audio { sample, offset_secs, rate, keep_pitch, semitones, gain_db, fade_in_beats, fade_out_beats } => {
                // parte antes do intervalo
                if cs < a {
                    kept.push(Clip {
                        start_beat: cs,
                        length_beats: a - cs,
                        content: ClipContent::Audio {
                            sample: sample.clone(),
                            offset_secs,
                            rate,
                            keep_pitch,
                            semitones,
                            gain_db,
                            fade_in_beats,
                            fade_out_beats: 0.0,
                        },
                    });
                }
                // parte depois do intervalo: avança o ponto de leitura no arquivo
                if ce > b {
                    kept.push(Clip {
                        start_beat: b,
                        length_beats: ce - b,
                        content: ClipContent::Audio {
                            sample,
                            offset_secs: offset_secs + (b - cs) * seconds_per_beat * rate,
                            rate,
                            keep_pitch,
                            semitones,
                            gain_db,
                            fade_in_beats: 0.0,
                            fade_out_beats,
                        },
                    });
                }
            }
        }
    }
    t.clips = kept;
}

/// Aplica todas as operações de forma atômica: ou todas entram, ou o projeto não muda.
/// Em caso de erro retorna o índice da operação que falhou.
pub fn apply_all(p: &Project, ops: &[Op]) -> Result<Project, (usize, OpError)> {
    let mut next = p.clone();
    for (i, op) in ops.iter().enumerate() {
        apply(&mut next, op).map_err(|e| (i, e))?;
    }
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn op(json: &str) -> Op {
        serde_json::from_str(json).unwrap_or_else(|e| panic!("{e}: {json}"))
    }

    fn base() -> Project {
        let mut p = Project::new("t", 120.0);
        p.library.push(Sample {
            id: "song".into(),
            name: "song".into(),
            path: "song.wav".into(),
            duration_secs: 64.0,
            sample_rate: 44100,
            channels: 2,
            analysis: Some(Analysis {
                bpm: Some(128.0),
                bpm_confidence: 0.9,
                first_beat_secs: 0.5,
                key: Some("A minor".into()),
                camelot: Some("8A".into()),
                key_confidence: 0.8,
                peak_db: -1.0,
                rms_db: -12.0,
                energy_per_bar: vec![],
            }),
        });
        p
    }

    #[test]
    fn parse_and_apply_full_option() {
        let p = base();
        let ops: Vec<Op> = serde_json::from_str(
            r#"[
            {"op":"set_tempo","bpm":126},
            {"op":"add_track","id":"drums","kind":"drums"},
            {"op":"add_drum_pattern","track":"drums","bar":1,"bars":4,
             "steps":{"kick":"x...x...x...x...","hat":"..x...x...x...x.","clap":"....x.......x..."}},
            {"op":"add_track","id":"bass","kind":"synth","preset":"acid_bass"},
            {"op":"add_chords","track":"bass","bar":1,"chords":["Am","F","C","G"],"style":"bass_offbeat"},
            {"op":"add_notes","track":"bass","bar":5,"length_bars":1,"notes":[{"beat":0,"pitch":"A1","length":0.5},{"beat":1.5,"pitch":45,"length":0.25,"velocity":1.0}],"repeat":2},
            {"op":"add_track","id":"deck_a","kind":"audio"},
            {"op":"add_audio_clip","track":"deck_a","sample":"song","bar":1,"length_bars":8,"from_bar":9,"fade_in_beats":4},
            {"op":"add_effect","track":"bass","effect":{"type":"sidechain","amount":0.6}},
            {"op":"add_effect","track":"master","effect":{"type":"compressor","threshold_db":-10,"ratio":2,"attack_ms":10,"release_ms":120}},
            {"op":"automate","track":"deck_a","param":"filter","points":[{"bar":5,"value":0},{"bar":9,"value":-0.8}]},
            {"op":"set_mixer","track":"bass","gain_db":-3,"pan":0.1},
            {"op":"set_synth","track":"bass","params":{"cutoff_hz":400,"resonance":0.9}},
            {"op":"set_key","key":"Am"}
        ]"#,
        )
        .unwrap();
        let out = apply_all(&p, &ops).unwrap();
        assert_eq!(out.bpm, 126.0);
        assert_eq!(out.key.as_deref(), Some("A minor"));
        let drums = out.track("drums").unwrap();
        let ClipContent::Notes { notes } = &drums.clips[0].content else { panic!() };
        // 4 kicks + 4 hats + 2 claps por compasso, 4 compassos
        assert_eq!(notes.len(), 40);
        let bass = out.track("bass").unwrap();
        assert_eq!(bass.clips.len(), 3);
        let deck = out.track("deck_a").unwrap();
        let ClipContent::Audio { rate, offset_secs, keep_pitch, .. } = &deck.clips[0].content else { panic!() };
        assert!(*keep_pitch, "sync deve preservar a tonalidade por padrão");
        assert!((rate - 126.0 / 128.0).abs() < 1e-9);
        // compasso 9 do sample: 0.5 + 8*4*60/128
        assert!((offset_secs - (0.5 + 15.0)).abs() < 1e-9);
        assert_eq!(deck.clips[0].length_beats, 32.0);
        // transposição: aceita −12..12, recusa fora disso
        let tr = |st: f64| {
            let op: Op =
                serde_json::from_str(&format!(r#"{{"op":"add_audio_clip","track":"deck_a","sample":"song","bar":9,"semitones":{st}}}"#))
                    .unwrap();
            apply_all(&out, &[op])
        };
        let ok = tr(-3.0).unwrap();
        assert!(matches!(ok.track("deck_a").unwrap().clips[1].content, ClipContent::Audio { semitones: -3.0, .. }));
        assert!(tr(13.0).is_err());
        assert_eq!(out.master.effects.len(), 1);
        assert_eq!(deck.automation[0].points, vec![(16.0, 0.0), (32.0, -0.8)]);
        // projeto original intacto
        assert!(p.tracks.is_empty());
    }

    #[test]
    fn atomic_failure_reports_index() {
        let p = base();
        let ops = vec![
            op(r#"{"op":"add_track","id":"lead","kind":"synth","preset":"lead"}"#),
            op(r#"{"op":"add_chords","track":"nope","bar":1,"chords":["C"]}"#),
        ];
        let err = apply_all(&p, &ops).unwrap_err();
        assert_eq!(err.0, 1);
        assert_eq!(err.1, OpError::UnknownTrack("nope".into()));
    }

    #[test]
    fn rejects_unknown_fields_and_bad_values() {
        assert!(serde_json::from_str::<Op>(r#"{"op":"set_tempo","bpm":120,"foo":1}"#).is_err());
        assert!(serde_json::from_str::<Op>(r#"{"op":"explode"}"#).is_err());
        let p = base();
        assert!(apply_all(&p, &[op(r#"{"op":"set_tempo","bpm":999}"#)]).is_err());
        assert!(apply_all(&p, &[op(r#"{"op":"add_track","id":"Bad Id","kind":"audio"}"#)]).is_err());
        assert!(apply_all(&p, &[op(r#"{"op":"add_track","id":"x","kind":"synth","preset":"banjo"}"#)]).is_err());
        let wrong_kind = apply_all(
            &p,
            &[
                op(r#"{"op":"add_track","id":"a","kind":"audio"}"#),
                op(r#"{"op":"add_drum_pattern","track":"a","bar":1,"bars":1,"steps":{"kick":"x"}}"#),
            ],
        );
        assert!(matches!(wrong_kind, Err((1, OpError::WrongTrackKind { .. }))));
    }

    #[test]
    fn clear_range_splits_audio_and_notes() {
        let p = base();
        let ops = vec![
            op(r#"{"op":"add_track","id":"a","kind":"audio"}"#),
            op(r#"{"op":"add_audio_clip","track":"a","sample":"song","bar":1,"length_bars":8,"sync":false}"#),
            op(r#"{"op":"add_track","id":"d","kind":"drums"}"#),
            op(r#"{"op":"add_drum_pattern","track":"d","bar":1,"bars":8,"steps":{"kick":"x...x...x...x..."}}"#),
            op(r#"{"op":"clear_range","track":"a","from_bar":3,"to_bar":5}"#),
            op(r#"{"op":"clear_range","track":"d","from_bar":3,"to_bar":5}"#),
        ];
        let out = apply_all(&p, &ops).unwrap();
        let a = out.track("a").unwrap();
        assert_eq!(a.clips.len(), 2);
        assert_eq!(a.clips[0].length_beats, 8.0);
        assert_eq!(a.clips[1].start_beat, 16.0);
        let ClipContent::Audio { offset_secs, .. } = a.clips[1].content else { panic!() };
        // 16 beats a 120 BPM, taxa 1 = 8 s
        assert!((offset_secs - 8.0).abs() < 1e-9, "{offset_secs}");
        let ClipContent::Notes { notes } = &out.track("d").unwrap().clips[0].content else { panic!() };
        assert_eq!(notes.len(), 32 - 8);
    }

    #[test]
    fn chord_styles_generate_expected_counts() {
        let chords = vec![Chord::parse("Am").unwrap(), Chord::parse("F").unwrap()];
        assert_eq!(chord_notes(&chords, 4.0, ChordStyle::Sustain, 4).len(), 6);
        assert_eq!(chord_notes(&chords, 4.0, ChordStyle::BassOffbeat, 2).len(), 8);
        assert_eq!(chord_notes(&chords, 4.0, ChordStyle::Arp, 4).len(), 32);
        let bass = chord_notes(&chords, 4.0, ChordStyle::BassRoot, 2);
        assert_eq!(bass[0].pitch, 45); // A2
    }

    #[test]
    fn semitones_default_to_zero_and_stay_out_of_saved_json() {
        let c: ClipContent = serde_json::from_str(r#"{"type":"audio","sample":"a"}"#).unwrap();
        assert!(matches!(c, ClipContent::Audio { semitones: 0.0, .. }));
        assert!(!serde_json::to_string(&c).unwrap().contains("semitones"));
        let t: ClipContent = serde_json::from_str(r#"{"type":"audio","sample":"a","semitones":-3}"#).unwrap();
        assert!(serde_json::to_string(&t).unwrap().contains("\"semitones\":-3"));
    }

    #[test]
    fn old_audio_clips_without_keep_pitch_default_to_true() {
        let json = r#"{"type":"audio","sample":"a","offset_secs":1.5,"rate":1.02}"#;
        let c: ClipContent = serde_json::from_str(json).unwrap();
        assert!(matches!(c, ClipContent::Audio { keep_pitch: true, .. }));
        let vinyl: ClipContent = serde_json::from_str(r#"{"type":"audio","sample":"a","keep_pitch":false}"#).unwrap();
        assert!(matches!(vinyl, ClipContent::Audio { keep_pitch: false, .. }));
    }
}
