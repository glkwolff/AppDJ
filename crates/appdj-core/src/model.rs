//! Modelo de dados do projeto. Tudo é serializável em JSON (arquivo `.appdj.json`).
//!
//! Unidade de tempo interna: **beats** (semínimas), começando em 0.
//! As operações expostas à IA usam **compassos 1-indexados** (compasso 1 = beat 0), como num DAW.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const PROJECT_VERSION: u32 = 1;
pub const MASTER_ID: &str = "master";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    #[serde(default = "default_version")]
    pub version: u32,
    pub name: String,
    pub bpm: f64,
    #[serde(default = "default_beats_per_bar")]
    pub beats_per_bar: u32,
    /// Tonalidade declarada (ex.: "A minor"). Apenas informativa para a IA e para o usuário.
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub tracks: Vec<Track>,
    #[serde(default)]
    pub master: Bus,
    /// Áudios importados (músicas, stems, samples). Referenciados por `id`.
    #[serde(default)]
    pub library: Vec<Sample>,
    /// Trechos analisados (referências e esboços feitos com a boca) que a IA pode consultar.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<crate::profile::Reference>,
}

fn default_version() -> u32 {
    PROJECT_VERSION
}
fn default_beats_per_bar() -> u32 {
    4
}

impl Default for Project {
    fn default() -> Self {
        Project::new("Sem título", 124.0)
    }
}

impl Project {
    pub fn new(name: &str, bpm: f64) -> Self {
        Project {
            version: PROJECT_VERSION,
            name: name.to_string(),
            bpm,
            beats_per_bar: 4,
            key: None,
            tracks: Vec::new(),
            master: Bus::default(),
            library: Vec::new(),
            references: Vec::new(),
        }
    }

    pub fn track(&self, id: &str) -> Option<&Track> {
        self.tracks.iter().find(|t| t.id == id)
    }

    pub fn track_mut(&mut self, id: &str) -> Option<&mut Track> {
        self.tracks.iter_mut().find(|t| t.id == id)
    }

    pub fn sample(&self, id: &str) -> Option<&Sample> {
        self.library.iter().find(|s| s.id == id)
    }

    pub fn reference(&self, id: &str) -> Option<&crate::profile::Reference> {
        self.references.iter().find(|r| r.id == id)
    }

    pub fn bar_to_beat(&self, bar: f64) -> f64 {
        (bar - 1.0) * self.beats_per_bar as f64
    }

    pub fn beat_to_bar(&self, beat: f64) -> f64 {
        beat / self.beats_per_bar as f64 + 1.0
    }

    pub fn seconds_per_beat(&self) -> f64 {
        60.0 / self.bpm
    }

    /// Fim do último clipe, em beats.
    pub fn end_beat(&self) -> f64 {
        self.tracks.iter().flat_map(|t| t.clips.iter()).map(|c| c.start_beat + c.length_beats).fold(0.0, f64::max)
    }

    /// Duração do clipe de áudio em beats do projeto, considerando a taxa de reprodução.
    pub fn audio_len_beats(&self, sample: &Sample, offset_secs: f64, rate: f64) -> f64 {
        let secs = (sample.duration_secs - offset_secs).max(0.0) / rate.max(1e-6);
        secs / self.seconds_per_beat()
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("projeto sempre serializa")
    }

    pub fn from_json(s: &str) -> Result<Project, serde_json::Error> {
        serde_json::from_str(s)
    }
}

/// Barramento de saída (master).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bus {
    #[serde(default)]
    pub gain_db: f32,
    #[serde(default)]
    pub effects: Vec<Effect>,
    #[serde(default)]
    pub automation: Vec<AutomationLane>,
}

impl Default for Bus {
    fn default() -> Self {
        Bus { gain_db: 0.0, effects: Vec::new(), automation: Vec::new() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub id: String,
    pub name: String,
    pub instrument: Instrument,
    #[serde(default)]
    pub clips: Vec<Clip>,
    #[serde(default)]
    pub gain_db: f32,
    /// -1 (esquerda) .. 1 (direita)
    #[serde(default)]
    pub pan: f32,
    #[serde(default)]
    pub mute: bool,
    #[serde(default)]
    pub solo: bool,
    #[serde(default)]
    pub effects: Vec<Effect>,
    #[serde(default)]
    pub automation: Vec<AutomationLane>,
}

impl Track {
    pub fn new(id: &str, name: &str, instrument: Instrument) -> Self {
        Track {
            id: id.to_string(),
            name: name.to_string(),
            instrument,
            clips: Vec::new(),
            gain_db: 0.0,
            pan: 0.0,
            mute: false,
            solo: false,
            effects: Vec::new(),
            automation: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Instrument {
    /// Toca clipes de áudio (músicas, stems, loops).
    Audio,
    /// Bateria sintetizada; cada peça pode ser trocada por um sample da biblioteca.
    Drums {
        #[serde(default)]
        style: DrumStyle,
        /// peça ("kick", "snare", ...) -> id do sample
        #[serde(default)]
        samples: BTreeMap<String, String>,
    },
    /// Sintetizador subtrativo.
    Synth { params: SynthParams },
    /// Toca um sample afinado pelas notas (one-shot cromático).
    Sampler {
        sample: String,
        /// Nota MIDI em que o sample soa na altura original.
        #[serde(default = "default_root")]
        root_note: u8,
    },
}

fn default_root() -> u8 {
    60
}

impl Instrument {
    pub fn kind(&self) -> &'static str {
        match self {
            Instrument::Audio => "audio",
            Instrument::Drums { .. } => "drums",
            Instrument::Synth { .. } => "synth",
            Instrument::Sampler { .. } => "sampler",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DrumStyle {
    /// Bateria eletrônica seca, estilo 909 (house/techno).
    #[default]
    Punchy,
    /// Kick longo e grave estilo 808 (trap/hip-hop/funk).
    Boomy,
    /// Mais suja e abafada (lo-fi).
    Lofi,
}

/// Peças da bateria e o número MIDI General MIDI usado nas notas.
pub const DRUM_VOICES: &[(&str, u8)] = &[
    ("kick", 36),
    ("rim", 37),
    ("snare", 38),
    ("clap", 39),
    ("hat", 42),
    ("tom", 45),
    ("open_hat", 46),
    ("crash", 49),
    ("ride", 51),
    ("perc", 56),
    ("shaker", 70),
];

pub fn drum_voice_note(name: &str) -> Option<u8> {
    let n = name.trim().to_lowercase();
    let alias = match n.as_str() {
        "bd" | "bumbo" => "kick",
        "sd" | "caixa" => "snare",
        "ch" | "hh" | "hihat" | "hi_hat" | "closed_hat" | "chimbal" => "hat",
        "oh" | "openhat" | "open_hihat" => "open_hat",
        "cy" | "cymbal" | "prato" => "crash",
        "palma" => "clap",
        "cowbell" => "perc",
        other => other,
    };
    DRUM_VOICES.iter().find(|(v, _)| *v == alias).map(|(_, m)| *m)
}

pub fn drum_note_voice(note: u8) -> Option<&'static str> {
    DRUM_VOICES.iter().find(|(_, m)| *m == note).map(|(v, _)| *v)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Waveform {
    Saw,
    Square,
    Triangle,
    Sine,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SynthParams {
    pub preset: String,
    pub waveform: Waveform,
    /// Vozes em uníssono (1..7).
    pub unison: u8,
    pub detune_cents: f32,
    /// Nível do sub-oscilador (senoide uma oitava abaixo), 0..1.
    pub sub_level: f32,
    /// Transposição em oitavas.
    pub octave: i8,
    pub attack: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
    pub cutoff_hz: f32,
    /// 0..1 (perto de 1 = bem ressonante/"acid").
    pub resonance: f32,
    /// Quanto o envelope abre o filtro, em oitavas.
    pub filter_env_octaves: f32,
    pub filter_decay: f32,
    /// Tempo de glide entre notas (segundos). 0 = sem glide.
    #[serde(default)]
    pub glide: f32,
    /// Saturação interna 0..1.
    #[serde(default)]
    pub drive: f32,
    #[serde(default)]
    pub gain_db: f32,
}

pub const SYNTH_PRESETS: &[(&str, &str)] = &[
    ("sub_bass", "senoide limpa e grave, para sub/808 melódico"),
    ("acid_bass", "saw com filtro ressonante e envelope curto (303)"),
    ("reese_bass", "saws desafinadas e graves (drum & bass, techno escuro)"),
    ("pluck", "ataque curto e brilhante, bom para melodias e arps"),
    ("pad", "ataque lento, largo, sustentado, bom para acordes de fundo"),
    ("lead", "square com uníssono, presença para melodias principais"),
    ("keys", "timbre suave tipo piano elétrico/órgão leve"),
    ("stab", "acorde curto e percussivo (house/garage)"),
    ("supersaw", "saws largas para drops e trance"),
];

impl SynthParams {
    pub fn preset(name: &str) -> Option<SynthParams> {
        let base = SynthParams {
            preset: name.to_string(),
            waveform: Waveform::Saw,
            unison: 1,
            detune_cents: 0.0,
            sub_level: 0.0,
            octave: 0,
            attack: 0.005,
            decay: 0.2,
            sustain: 0.7,
            release: 0.15,
            cutoff_hz: 4000.0,
            resonance: 0.1,
            filter_env_octaves: 0.0,
            filter_decay: 0.2,
            glide: 0.0,
            drive: 0.0,
            gain_db: 0.0,
        };
        let p = match name {
            "sub_bass" => SynthParams {
                waveform: Waveform::Sine,
                attack: 0.004,
                decay: 0.1,
                sustain: 1.0,
                release: 0.08,
                cutoff_hz: 900.0,
                resonance: 0.0,
                drive: 0.15,
                ..base
            },
            "acid_bass" => SynthParams {
                attack: 0.002,
                decay: 0.2,
                sustain: 0.5,
                release: 0.06,
                cutoff_hz: 280.0,
                resonance: 0.82,
                filter_env_octaves: 4.0,
                filter_decay: 0.18,
                glide: 0.04,
                drive: 0.35,
                gain_db: -3.0,
                ..base
            },
            "reese_bass" => SynthParams {
                unison: 3,
                detune_cents: 22.0,
                sub_level: 0.5,
                sustain: 0.9,
                release: 0.12,
                cutoff_hz: 650.0,
                resonance: 0.2,
                filter_env_octaves: 1.0,
                filter_decay: 0.35,
                drive: 0.2,
                gain_db: -4.0,
                ..base
            },
            "pluck" => SynthParams {
                unison: 2,
                detune_cents: 8.0,
                attack: 0.001,
                decay: 0.28,
                sustain: 0.0,
                release: 0.2,
                cutoff_hz: 1100.0,
                resonance: 0.2,
                filter_env_octaves: 3.0,
                filter_decay: 0.15,
                gain_db: -5.0,
                ..base
            },
            "pad" => SynthParams {
                unison: 5,
                detune_cents: 16.0,
                attack: 0.6,
                decay: 1.0,
                sustain: 0.8,
                release: 1.2,
                cutoff_hz: 2200.0,
                resonance: 0.1,
                filter_env_octaves: 0.5,
                filter_decay: 1.0,
                gain_db: -11.0,
                ..base
            },
            "lead" => SynthParams {
                waveform: Waveform::Square,
                unison: 2,
                detune_cents: 10.0,
                attack: 0.01,
                decay: 0.2,
                sustain: 0.8,
                release: 0.2,
                cutoff_hz: 3500.0,
                resonance: 0.2,
                filter_env_octaves: 1.0,
                filter_decay: 0.3,
                glide: 0.02,
                gain_db: -9.0,
                ..base
            },
            "keys" => SynthParams {
                waveform: Waveform::Triangle,
                attack: 0.004,
                decay: 0.9,
                sustain: 0.25,
                release: 0.4,
                cutoff_hz: 3000.0,
                resonance: 0.05,
                filter_env_octaves: 1.0,
                filter_decay: 0.4,
                gain_db: -6.0,
                ..base
            },
            "stab" => SynthParams {
                unison: 4,
                detune_cents: 14.0,
                attack: 0.002,
                decay: 0.18,
                sustain: 0.0,
                release: 0.1,
                cutoff_hz: 1800.0,
                resonance: 0.25,
                filter_env_octaves: 2.0,
                filter_decay: 0.12,
                gain_db: -9.0,
                ..base
            },
            "supersaw" => SynthParams {
                unison: 7,
                detune_cents: 24.0,
                attack: 0.01,
                decay: 0.3,
                sustain: 0.85,
                release: 0.35,
                cutoff_hz: 6000.0,
                resonance: 0.1,
                filter_env_octaves: 0.5,
                filter_decay: 0.3,
                gain_db: -13.0,
                ..base
            },
            _ => return None,
        };
        Some(p)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub start_beat: f64,
    pub length_beats: f64,
    pub content: ClipContent,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClipContent {
    Audio {
        sample: String,
        /// Ponto de início dentro do arquivo, em segundos.
        #[serde(default)]
        offset_secs: f64,
        /// Taxa de reprodução (1.0 = original). Com `keep_pitch` muda só o tempo (time-stretch);
        /// sem ele muda tempo e altura juntos, como o pitch de um toca-discos.
        #[serde(default = "one")]
        rate: f64,
        /// Preserva a altura (tonalidade) ao mudar a taxa. Padrão: true.
        #[serde(default = "yes")]
        keep_pitch: bool,
        /// Transposição em semitons (−12 a +12), independente da taxa. Preserva os formantes
        /// (a voz não fica "de esquilo"). Serve para pôr um vocal no tom da música.
        #[serde(default, skip_serializing_if = "is_zero")]
        semitones: f64,
        #[serde(default)]
        gain_db: f32,
        #[serde(default)]
        fade_in_beats: f64,
        #[serde(default)]
        fade_out_beats: f64,
    },
    Notes {
        notes: Vec<Note>,
    },
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

fn yes() -> bool {
    true
}

fn one() -> f64 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Note {
    /// Início relativo ao clipe, em beats.
    pub start: f64,
    pub length: f64,
    pub pitch: u8,
    /// 0..1
    pub velocity: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Effect {
    /// EQ de 3 bandas estilo mixer de DJ (cortes de -24 dB a +6 dB).
    Eq {
        low_db: f32,
        mid_db: f32,
        high_db: f32,
    },
    Lowpass {
        cutoff_hz: f32,
        #[serde(default)]
        resonance: f32,
    },
    Highpass {
        cutoff_hz: f32,
        #[serde(default)]
        resonance: f32,
    },
    /// Delay sincronizado ao tempo.
    Delay {
        time_beats: f32,
        feedback: f32,
        mix: f32,
    },
    Reverb {
        size: f32,
        damping: f32,
        mix: f32,
    },
    Compressor {
        threshold_db: f32,
        ratio: f32,
        attack_ms: f32,
        release_ms: f32,
        #[serde(default)]
        makeup_db: f32,
    },
    Distortion {
        drive: f32,
        mix: f32,
    },
    /// "Pump" de sidechain sincronizado com as semínimas (efeito clássico de house/EDM).
    Sidechain {
        amount: f32,
        #[serde(default = "default_sc_release")]
        release_beats: f32,
    },
}

fn default_sc_release() -> f32 {
    0.5
}

impl Effect {
    pub fn type_name(&self) -> &'static str {
        match self {
            Effect::Eq { .. } => "eq",
            Effect::Lowpass { .. } => "lowpass",
            Effect::Highpass { .. } => "highpass",
            Effect::Delay { .. } => "delay",
            Effect::Reverb { .. } => "reverb",
            Effect::Compressor { .. } => "compressor",
            Effect::Distortion { .. } => "distortion",
            Effect::Sidechain { .. } => "sidechain",
        }
    }
}

/// Parâmetros automatizáveis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoParam {
    /// Volume em dB (-60 = praticamente mudo).
    GainDb,
    /// -1..1
    Pan,
    /// Filtro de DJ bipolar: -1 = lowpass fechado, 0 = neutro, +1 = highpass fechado.
    Filter,
    /// EQ de graves do canal, em dB (troca de grave em transições).
    LowDb,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutomationLane {
    pub param: AutoParam,
    /// (beat, valor), ordenados por beat. Interpolação linear.
    pub points: Vec<(f64, f32)>,
}

impl AutomationLane {
    pub fn value_at(&self, beat: f64) -> Option<f32> {
        let pts = &self.points;
        let first = pts.first()?;
        if beat <= first.0 {
            return Some(first.1);
        }
        let last = pts.last()?;
        if beat >= last.0 {
            return Some(last.1);
        }
        let i = pts.partition_point(|p| p.0 <= beat);
        let (b0, v0) = pts[i - 1];
        let (b1, v1) = pts[i];
        let t = if b1 > b0 { ((beat - b0) / (b1 - b0)) as f32 } else { 1.0 };
        Some(v0 + (v1 - v0) * t)
    }
}

/// Áudio importado.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    pub id: String,
    pub name: String,
    pub path: String,
    pub duration_secs: f64,
    pub sample_rate: u32,
    pub channels: u16,
    #[serde(default)]
    pub analysis: Option<Analysis>,
}

/// Resultado da análise automática de um áudio (feita pelo engine na importação).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Analysis {
    pub bpm: Option<f64>,
    /// Confiança 0..1 da detecção de BPM.
    pub bpm_confidence: f32,
    /// Instante (s) do primeiro beat detectado — usado para alinhar a grade.
    pub first_beat_secs: f64,
    pub key: Option<String>,
    pub camelot: Option<String>,
    pub key_confidence: f32,
    pub peak_db: f32,
    pub rms_db: f32,
    /// Energia (RMS dB) por compasso, a partir do primeiro beat. Ajuda a IA a achar intro, drop, breakdown.
    pub energy_per_bar: Vec<f32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automation_interpolates() {
        let lane = AutomationLane { param: AutoParam::GainDb, points: vec![(0.0, 0.0), (4.0, -12.0)] };
        assert_eq!(lane.value_at(-1.0), Some(0.0));
        assert_eq!(lane.value_at(2.0), Some(-6.0));
        assert_eq!(lane.value_at(10.0), Some(-12.0));
    }

    #[test]
    fn all_presets_exist() {
        for (name, _) in SYNTH_PRESETS {
            assert!(SynthParams::preset(name).is_some(), "{name}");
        }
    }

    #[test]
    fn project_roundtrip() {
        let mut p = Project::new("x", 128.0);
        p.tracks.push(Track::new("drums", "Drums", Instrument::Drums { style: DrumStyle::Punchy, samples: BTreeMap::new() }));
        let back = Project::from_json(&p.to_json()).unwrap();
        assert_eq!(p, back);
    }
}
