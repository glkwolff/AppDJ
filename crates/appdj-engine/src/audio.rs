//! Leitura de arquivos de áudio (WAV, MP3, FLAC, OGG, AAC/M4A, AIFF...) e escrita de WAV.

use crate::dsp::resample;
use anyhow::{anyhow, Context, Result};
use std::collections::HashMap;
use std::fs::File;
use std::path::Path;
use std::sync::Arc;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

/// Áudio decodificado em estéreo, f32.
#[derive(Debug, Clone)]
pub struct AudioData {
    pub sample_rate: u32,
    /// Canais originais do arquivo (mono vira estéreo duplicado em `left`/`right`).
    pub source_channels: u16,
    pub left: Vec<f32>,
    pub right: Vec<f32>,
}

impl AudioData {
    pub fn frames(&self) -> usize {
        self.left.len()
    }
    pub fn duration_secs(&self) -> f64 {
        self.frames() as f64 / self.sample_rate as f64
    }
    pub fn mono(&self) -> Vec<f32> {
        self.left.iter().zip(&self.right).map(|(l, r)| 0.5 * (l + r)).collect()
    }
    pub fn resampled(&self, sr: u32) -> AudioData {
        if sr == self.sample_rate {
            return self.clone();
        }
        AudioData {
            sample_rate: sr,
            source_channels: self.source_channels,
            left: resample(&self.left, self.sample_rate, sr),
            right: resample(&self.right, self.sample_rate, sr),
        }
    }
}

/// Decodifica um arquivo inteiro para memória.
pub fn load_audio(path: &Path) -> Result<AudioData> {
    let file = File::open(path).with_context(|| format!("não consegui abrir {}", path.display()))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let mut format = symphonia::default::get_probe()
        .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
        .with_context(|| format!("formato não reconhecido: {}", path.display()))?;
    let track = format.default_track(TrackType::Audio).ok_or_else(|| anyhow!("arquivo sem faixa de áudio"))?;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or_else(|| anyhow!("faixa sem parâmetros de áudio"))?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .context("codec não suportado")?;
    let track_id = track.id;

    let mut left = Vec::new();
    let mut right = Vec::new();
    let mut sample_rate = 0u32;
    let mut channels = 0usize;
    let mut scratch: Vec<f32> = Vec::new();
    loop {
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(anyhow!("erro lendo pacote: {e}")),
        };
        if packet.track_id != track_id {
            continue;
        }
        let buf = match decoder.decode(&packet) {
            Ok(b) => b,
            Err(SymError::DecodeError(_)) => continue, // pacote corrompido: pula
            Err(e) => return Err(anyhow!("erro de decodificação: {e}")),
        };
        let spec = buf.spec();
        sample_rate = spec.rate();
        channels = spec.channels().count().max(1);
        scratch.resize(buf.samples_interleaved(), 0.0);
        buf.copy_to_slice_interleaved(&mut scratch);
        for frame in scratch.chunks_exact(channels) {
            let l = frame[0];
            let r = if channels > 1 { frame[1] } else { l };
            left.push(l);
            right.push(r);
        }
    }
    if sample_rate == 0 || left.is_empty() {
        return Err(anyhow!("nenhum áudio decodificado de {}", path.display()));
    }
    Ok(AudioData { sample_rate, source_channels: channels as u16, left, right })
}

/// Salva estéreo em WAV PCM 24 bits.
pub fn write_wav(path: &Path, left: &[f32], right: &[f32], sample_rate: u32) -> Result<()> {
    let spec = hound::WavSpec { channels: 2, sample_rate, bits_per_sample: 24, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(path, spec).with_context(|| format!("não consegui criar {}", path.display()))?;
    let scale = 8_388_607.0f32;
    for (l, r) in left.iter().zip(right) {
        w.write_sample((l.clamp(-1.0, 1.0) * scale) as i32)?;
        w.write_sample((r.clamp(-1.0, 1.0) * scale) as i32)?;
    }
    w.finalize()?;
    Ok(())
}

/// Cache de áudios decodificados e reamostrados para a taxa do render. Compartilhável entre threads.
#[derive(Default, Clone)]
pub struct SampleBank {
    sample_rate: u32,
    map: HashMap<String, Arc<AudioData>>,
}

impl SampleBank {
    pub fn new(sample_rate: u32) -> Self {
        SampleBank { sample_rate, map: HashMap::new() }
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn insert(&mut self, id: &str, data: &AudioData) {
        self.map.insert(id.to_string(), Arc::new(data.resampled(self.sample_rate)));
    }

    pub fn get(&self, id: &str) -> Option<Arc<AudioData>> {
        self.map.get(id).cloned()
    }

    pub fn contains(&self, id: &str) -> bool {
        self.map.contains_key(id)
    }

    /// Carrega do disco todos os samples do projeto que ainda não estão no cache.
    /// Retorna avisos para os que falharem (o render continua sem eles).
    pub fn sync_with(&mut self, project: &appdj_core::Project, base_dir: &Path) -> Vec<String> {
        let mut warnings = Vec::new();
        for s in &project.library {
            if self.contains(&s.id) {
                continue;
            }
            let p = Path::new(&s.path);
            let full = if p.is_absolute() { p.to_path_buf() } else { base_dir.join(p) };
            match load_audio(&full) {
                Ok(data) => self.insert(&s.id, &data),
                Err(e) => warnings.push(format!("sample '{}': {e:#}", s.id)),
            }
        }
        warnings
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_roundtrip_through_symphonia() {
        let dir = std::env::temp_dir().join(format!("appdj-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tone.wav");
        let sr = 22050;
        let l: Vec<f32> = (0..sr).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
        let r: Vec<f32> = l.iter().map(|x| -x).collect();
        write_wav(&path, &l, &r, sr as u32).unwrap();
        let data = load_audio(&path).unwrap();
        assert_eq!(data.sample_rate, sr as u32);
        assert_eq!(data.frames(), sr);
        assert!((data.left[100] - l[100]).abs() < 1e-4);
        assert!((data.right[100] - r[100]).abs() < 1e-4);
        std::fs::remove_dir_all(&dir).ok();
    }
}
