//! Fala → texto com o whisper.cpp instalado no sistema (`whisper-cli`).
//!
//! Não embutimos o Whisper: ele é um programa externo, como o ffmpeg. O AppDJ
//! decodifica o áudio (qualquer formato que `load_audio` abre), grava um WAV
//! mono de 16 kHz temporário e chama:
//!
//! `whisper-cli -m <modelo> -f <wav> -l <língua> -nt -np`
//!
//! Variáveis: `APPDJ_WHISPER` (binário, padrão `whisper-cli`) e
//! `APPDJ_WHISPER_MODEL` (arquivo ggml do modelo, obrigatório).

use anyhow::{Context, Result, anyhow, bail};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// O Whisper trabalha a 16 kHz.
const WHISPER_SR: u32 = 16_000;

const SETUP_HINT: &str = "para usar /falar instale o whisper.cpp (github.com/ggml-org/whisper.cpp), \
baixe um modelo (ex.: models/download-ggml-model.sh base) e defina APPDJ_WHISPER_MODEL=/caminho/ggml-base.bin \
(e APPDJ_WHISPER=/caminho/whisper-cli se ele não estiver no PATH)";

fn whisper_binary() -> String {
    std::env::var("APPDJ_WHISPER").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "whisper-cli".into())
}

fn whisper_model() -> Result<PathBuf> {
    let m = std::env::var("APPDJ_WHISPER_MODEL")
        .ok()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("APPDJ_WHISPER_MODEL não definido; {SETUP_HINT}"))?;
    let p = PathBuf::from(m);
    if !p.is_file() {
        bail!("modelo do Whisper não encontrado em {}; {SETUP_HINT}", p.display());
    }
    Ok(p)
}

/// Junta as linhas que o whisper-cli imprime (com `-nt` são só texto) numa frase.
pub fn clean_transcript(stdout: &str) -> String {
    stdout
        .lines()
        .map(str::trim)
        // marcações de não-fala que o Whisper costuma emitir
        .filter(|l| !l.is_empty() && !matches!(*l, "[BLANK_AUDIO]" | "[MUSIC]" | "[Música]" | "(música)"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Transcreve a fala de um arquivo de áudio. `lang`: código ISO ("pt", "en") ou "auto".
pub fn transcribe(path: &Path, lang: &str) -> Result<String> {
    let model = whisper_model()?;
    let audio = appdj_engine::load_audio(path)?;
    let mono = audio.mono();
    let mono = appdj_engine::AudioData { sample_rate: audio.sample_rate, source_channels: 1, left: mono.clone(), right: mono }
        .resampled(WHISPER_SR);
    let wav = std::env::temp_dir().join(format!("appdj-falar-{}-{}.wav", std::process::id(), nanos()));
    appdj_engine::write_wav(&wav, &mono.left, &mono.right, WHISPER_SR)?;
    let out = Command::new(whisper_binary())
        .arg("-m")
        .arg(&model)
        .arg("-f")
        .arg(&wav)
        .args(["-l", lang, "-nt", "-np"])
        .stdin(Stdio::null())
        .output();
    let _ = std::fs::remove_file(&wav);
    let out = match out {
        Ok(o) => o,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => bail!("'{}' não encontrado; {SETUP_HINT}", whisper_binary()),
        Err(e) => return Err(e).context("não consegui executar o Whisper"),
    };
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        bail!("o Whisper falhou: {}", err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("erro desconhecido"));
    }
    let text = clean_transcript(&String::from_utf8_lossy(&out.stdout));
    if text.is_empty() {
        bail!("não reconheci fala em {}", path.display());
    }
    Ok(text)
}

fn nanos() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
}

/// `/falar <arquivo> [lingua xx]`
pub fn parse_falar(rest: &str) -> Result<(String, String)> {
    const USAGE: &str = "uso: /falar <arquivo> [lingua pt|en|auto]";
    let (path, tail) = crate::sketch::split_path(rest)?;
    if path.is_empty() {
        bail!(USAGE);
    }
    let mut lang = "pt".to_string();
    let mut words = tail.split_whitespace();
    while let Some(k) = words.next() {
        match k {
            "lingua" | "língua" | "lang" | "idioma" => lang = words.next().ok_or_else(|| anyhow!(USAGE))?.to_lowercase(),
            other => bail!("opção desconhecida '{other}'. {USAGE}"),
        }
    }
    Ok((path, lang))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transcript_lines_are_joined_and_noise_tags_dropped() {
        let out = "\n [BLANK_AUDIO]\n Quero um kick mais seco\n no refrão.\n";
        assert_eq!(clean_transcript(out), "Quero um kick mais seco no refrão.");
    }

    #[test]
    fn falar_args() {
        assert_eq!(parse_falar("pedido.m4a").unwrap(), ("pedido.m4a".into(), "pt".into()));
        assert_eq!(parse_falar("\"meu pedido.ogg\" lingua EN").unwrap(), ("meu pedido.ogg".into(), "en".into()));
        assert!(parse_falar("").is_err());
        assert!(parse_falar("a.wav foo").is_err());
    }
}
