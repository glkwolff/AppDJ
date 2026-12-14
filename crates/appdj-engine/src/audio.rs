//! Leitura de arquivos de áudio (WAV, MP3, FLAC, OGG, AAC/M4A, AIFF...) e escrita de WAV.

use crate::dsp::resample;
use anyhow::{anyhow, Context, Result};
use std::collections::HashMap;
use std::fs::File;
use std::path::Path;
use std::sync::{Arc, Mutex};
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
/// Decodifica um arquivo de áudio (ou o áudio de um vídeo).
/// Tenta primeiro o decodificador embutido (symphonia); se ele não reconhecer o
/// formato, usa o `ffmpeg` instalado no sistema (ou o caminho em `APPDJ_FFMPEG`).
pub fn load_audio(path: &Path) -> Result<AudioData> {
    match load_with_symphonia(path) {
        Ok(a) => Ok(a),
        Err(native) => match load_with_ffmpeg(path) {
            Ok(a) => Ok(a),
            Err(FfmpegError::NotInstalled) => Err(native.context("instale o ffmpeg para abrir mais formatos")),
            Err(FfmpegError::Failed(e)) => Err(native.context(format!("o ffmpeg também falhou: {e}"))),
        },
    }
}

/// Taxa usada ao decodificar pelo ffmpeg (o banco de samples reamostra depois, se preciso).
const FFMPEG_SR: u32 = 44100;

enum FfmpegError {
    NotInstalled,
    Failed(String),
}

fn ffmpeg_binary() -> String {
    std::env::var("APPDJ_FFMPEG").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "ffmpeg".into())
}

/// Há um ffmpeg utilizável?
pub fn ffmpeg_available() -> bool {
    std::process::Command::new(ffmpeg_binary())
        .arg("-version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn load_with_ffmpeg(path: &Path) -> std::result::Result<AudioData, FfmpegError> {
    use std::process::{Command, Stdio};
    let out = Command::new(ffmpeg_binary())
        .args(["-v", "error", "-nostdin", "-i"])
        .arg(path)
        .args(["-vn", "-f", "f32le", "-acodec", "pcm_f32le", "-ac", "2", "-ar", &FFMPEG_SR.to_string(), "-"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { FfmpegError::NotInstalled } else { FfmpegError::Failed(e.to_string()) })?;
    if !out.status.success() {
        let msg = String::from_utf8_lossy(&out.stderr);
        return Err(FfmpegError::Failed(msg.lines().last().unwrap_or("erro desconhecido").to_string()));
    }
    let samples: Vec<f32> = out.stdout.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    if samples.len() < 2 {
        return Err(FfmpegError::Failed("nenhum áudio no arquivo".into()));
    }
    let (left, right) = samples.chunks_exact(2).map(|f| (f[0], f[1])).unzip();
    Ok(AudioData { sample_rate: FFMPEG_SR, source_channels: 2, left, right })
}

fn load_with_symphonia(path: &Path) -> Result<AudioData> {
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
/// Chave do cache de versões processadas: (id do sample, taxa em milionésimos, transposição em centésimos de semitom).
type StretchKey = (String, u64, i64);

fn stretch_key(id: &str, rate: f64, semitones: f64) -> StretchKey {
    (id.to_string(), (rate * 1e6).round() as u64, (semitones * 100.0).round() as i64)
}

/// Como um clip de áudio deve ser lido: a taxa que o processamento (stretch) absorve,
/// a transposição, e a taxa que sobra para a leitura (toca-discos).
/// Devolve `(taxa_processada, semitons, taxa_de_leitura)`.
pub fn clip_processing(rate: f64, keep_pitch: bool, semitones: f64) -> (f64, f64, f64) {
    if keep_pitch { (rate, semitones, 1.0) } else { (1.0, semitones, rate) }
}

fn needs_processing(rate: f64, semitones: f64) -> bool {
    (rate - 1.0).abs() >= crate::stretch::RATE_EPSILON || semitones.abs() >= crate::stretch::SEMITONE_EPSILON
}

/// Chave de cache de um clip, se ele precisa de processamento.
fn clip_key(content: &appdj_core::model::ClipContent) -> Option<StretchKey> {
    match content {
        appdj_core::model::ClipContent::Audio { sample, rate, keep_pitch, semitones, .. } => {
            let (r, st, _) = clip_processing(*rate, *keep_pitch, *semitones);
            needs_processing(r, st).then(|| stretch_key(sample, r, st))
        }
        _ => None,
    }
}

/// Samples decodificados, já na taxa de amostragem do render.
/// Clones compartilham o mesmo cache de versões esticadas (time-stretch).
#[derive(Default, Clone)]
pub struct SampleBank {
    sample_rate: u32,
    map: HashMap<String, Arc<AudioData>>,
    stretched: Arc<Mutex<HashMap<StretchKey, Arc<AudioData>>>>,
}

impl SampleBank {
    pub fn new(sample_rate: u32) -> Self {
        SampleBank { sample_rate, map: HashMap::new(), stretched: Arc::default() }
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn insert(&mut self, id: &str, data: &AudioData) {
        self.map.insert(id.to_string(), Arc::new(data.resampled(self.sample_rate)));
        // versões esticadas antigas deste id não valem mais
        self.stretched.lock().unwrap_or_else(|e| e.into_inner()).retain(|(k, _, _), _| k != id);
    }

    pub fn get(&self, id: &str) -> Option<Arc<AudioData>> {
        self.map.get(id).cloned()
    }

    /// O sample tocado `rate` vezes mais rápido **sem mudar a altura**.
    /// A primeira chamada para um par (sample, taxa) processa o áudio inteiro
    /// (pode levar alguns segundos numa música longa); as seguintes vêm do cache.
    pub fn get_stretched(&self, id: &str, rate: f64) -> Option<Arc<AudioData>> {
        self.get_processed(id, rate, 0.0)
    }

    /// O sample esticado (`rate`, sem mudar a altura) e transposto em `semitones`.
    /// Mesmo cache e mesmo custo de [`Self::get_stretched`].
    pub fn get_processed(&self, id: &str, rate: f64, semitones: f64) -> Option<Arc<AudioData>> {
        let original = self.get(id)?;
        if !needs_processing(rate, semitones) {
            return Some(original);
        }
        let key = stretch_key(id, rate, semitones);
        if let Some(hit) = self.stretched.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return Some(hit.clone());
        }
        // processa fora do lock: outra thread pode usar o cache enquanto isso
        let data = Arc::new(crate::stretch::stretch_and_transpose(&original, rate, semitones));
        self.stretched.lock().unwrap_or_else(|e| e.into_inner()).insert(key, data.clone());
        Some(data)
    }

    /// Quantas versões esticadas o projeto precisa e ainda não estão no cache
    /// (cada uma custa um processamento do áudio inteiro na próxima renderização).
    pub fn pending_stretches(&self, project: &appdj_core::Project) -> usize {
        let cache = self.stretched.lock().unwrap_or_else(|e| e.into_inner());
        let missing: std::collections::HashSet<StretchKey> = project
            .tracks
            .iter()
            .flat_map(|t| &t.clips)
            .filter_map(|c| clip_key(&c.content))
            .filter(|k| self.contains(&k.0) && !cache.contains_key(k))
            .collect();
        missing.len()
    }

    /// Descarta versões esticadas que nenhum clip do projeto usa mais (libera memória).
    pub fn prune_stretched(&self, project: &appdj_core::Project) {
        let used: std::collections::HashSet<StretchKey> =
            project.tracks.iter().flat_map(|t| &t.clips).filter_map(|c| clip_key(&c.content)).collect();
        self.stretched.lock().unwrap_or_else(|e| e.into_inner()).retain(|k, _| used.contains(k));
    }

    pub fn contains(&self, id: &str) -> bool {
        self.map.contains_key(id)
    }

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
        self.prune_stretched(project);
        warnings
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stretch_cache_is_shared_between_clones_and_reused() {
        let mut bank = SampleBank::new(22050);
        let x: Vec<f32> = (0..22050).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
        bank.insert("s", &AudioData { sample_rate: 22050, source_channels: 1, left: x.clone(), right: x });
        let clone = bank.clone();
        let a = bank.get_stretched("s", 1.25).unwrap();
        let b = clone.get_stretched("s", 1.25).unwrap();
        assert!(Arc::ptr_eq(&a, &b), "o clone deveria reaproveitar o cache");
        assert_eq!(a.frames(), (22050.0f64 / 1.25).round() as usize);
        assert!(Arc::ptr_eq(&bank.get_stretched("s", 1.0).unwrap(), &bank.get("s").unwrap()));
        // projeto que não usa mais a taxa: o cache é liberado
        bank.prune_stretched(&appdj_core::Project::new("t", 120.0));
        assert!(!Arc::ptr_eq(&a, &bank.get_stretched("s", 1.25).unwrap()));
    }

    #[test]
    fn falls_back_to_ffmpeg_for_formats_symphonia_lacks() {
        if !ffmpeg_available() {
            eprintln!("ffmpeg ausente: teste pulado");
            return;
        }
        let dir = std::env::temp_dir().join(format!("appdj-ff-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("t.wav");
        let sr = 48000;
        let l: Vec<f32> = (0..sr).map(|i| (2.0 * std::f32::consts::PI * 440.0 * i as f32 / sr as f32).sin() * 0.5).collect();
        write_wav(&wav, &l, &l, sr as u32).unwrap();
        let webm = dir.join("t.webm");
        let ok = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-i"])
            .arg(&wav)
            .args(["-c:a", "libopus", "-b:a", "96k"])
            .arg(&webm)
            .status()
            .unwrap();
        assert!(ok.success());
        assert!(load_with_symphonia(&webm).is_err(), "se o symphonia já abre webm/opus, este teste não exercita o fallback");
        let data = load_audio(&webm).unwrap();
        assert_eq!(data.sample_rate, FFMPEG_SR);
        assert!((data.duration_secs() - 1.0).abs() < 0.05, "{}", data.duration_secs());
        let rms = (data.left.iter().map(|x| x * x).sum::<f32>() / data.frames() as f32).sqrt();
        assert!(rms > 0.25, "{rms}");
        std::fs::remove_dir_all(&dir).ok();
    }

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
