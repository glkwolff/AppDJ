//! `/yt`: busca e baixa áudio com o yt-dlp instalado pelo usuário.
//!
//! O AppDJ não fala com o YouTube diretamente: chama o programa `yt-dlp`
//! (ou o caminho em `APPDJ_YTDLP`), que precisa do ffmpeg para extrair o áudio.
//! O uso do conteúdo baixado é responsabilidade do usuário.

use crate::sketch::{parse_range, split_path};
use anyhow::{Context, Result, anyhow, bail};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const SETUP_HINT: &str = "instale o yt-dlp (github.com/yt-dlp/yt-dlp) e o ffmpeg, ou defina APPDJ_YTDLP=/caminho/yt-dlp";

fn binary() -> String {
    std::env::var("APPDJ_YTDLP").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "yt-dlp".into())
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub id: String,
    pub title: String,
    pub duration_secs: Option<f64>,
}

impl Hit {
    pub fn url(&self) -> String {
        format!("https://www.youtube.com/watch?v={}", self.id)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum YtCommand {
    Search(String),
    Download { target: String, range: (f64, Option<f64>), id: Option<String> },
}

pub const USAGE: &str = "uso: /yt buscar <termos>  |  /yt <link|nº da busca> [início-fim] [as id]";

pub fn parse_yt(rest: &str) -> Result<YtCommand> {
    let rest = rest.trim();
    if matches!(rest, "buscar" | "busca" | "search") {
        bail!(USAGE);
    }
    for prefix in ["buscar ", "busca ", "search "] {
        if let Some(q) = rest.strip_prefix(prefix) {
            let q = q.trim();
            if q.is_empty() {
                bail!(USAGE);
            }
            return Ok(YtCommand::Search(q.to_string()));
        }
    }
    let (rest, id) = match rest.rsplit_once(" as ") {
        Some((r, id)) => (r, Some(id.trim().to_string())),
        None => (rest, None),
    };
    let (target, tail) = split_path(rest)?;
    if target.is_empty() {
        bail!(USAGE);
    }
    let range =
        if tail.is_empty() { (0.0, None) } else { parse_range(tail).ok_or_else(|| anyhow!("trecho inválido '{tail}'. {USAGE}"))? };
    Ok(YtCommand::Download { target, range, id })
}

/// Argumentos da busca: `--flat-playlist` lista sem abrir cada vídeo.
pub fn search_args(query: &str, n: usize) -> Vec<String> {
    vec![
        "--flat-playlist".into(),
        "--no-warnings".into(),
        "--print".into(),
        "%(id)s\t%(title)s\t%(duration)s".into(),
        format!("ytsearch{n}:{query}"),
    ]
}

/// Lê as linhas `id<TAB>título<TAB>duração` (a duração pode vir "NA").
pub fn parse_search(stdout: &str) -> Vec<Hit> {
    stdout
        .lines()
        .filter_map(|l| {
            let mut parts = l.splitn(3, '\t');
            let id = parts.next()?.trim();
            let title = parts.next()?.trim();
            let duration_secs = parts.next().and_then(|d| d.trim().parse::<f64>().ok());
            (!id.is_empty()).then(|| Hit { id: id.to_string(), title: title.to_string(), duration_secs })
        })
        .collect()
}

/// Argumentos do download: só o áudio, só o trecho pedido, em WAV; imprime o caminho final.
pub fn download_args(url: &str, range: (f64, Option<f64>), out_template: &Path) -> Vec<String> {
    let mut a: Vec<String> = vec![
        "--no-playlist".into(),
        "--no-progress".into(),
        "--no-warnings".into(),
        "-f".into(),
        "bestaudio/best".into(),
        "-x".into(),
        "--audio-format".into(),
        "wav".into(),
    ];
    if range.0 > 0.0 || range.1.is_some() {
        let end = range.1.map(|e| format!("{e}")).unwrap_or_else(|| "inf".into());
        a.push("--download-sections".into());
        a.push(format!("*{}-{end}", range.0));
    }
    a.extend(["-o".into(), out_template.to_string_lossy().to_string(), "--print".into(), "after_move:filepath".into(), url.to_string()]);
    a
}

fn run(args: &[String]) -> Result<String> {
    let out = Command::new(binary()).args(args).stdin(Stdio::null()).output();
    let out = match out {
        Ok(o) => o,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => bail!("'{}' não encontrado; {SETUP_HINT}", binary()),
        Err(e) => return Err(e).context("não consegui executar o yt-dlp"),
    };
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        bail!("o yt-dlp falhou: {}", err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("erro desconhecido"));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

pub fn search(query: &str, n: usize) -> Result<Vec<Hit>> {
    Ok(parse_search(&run(&search_args(query, n))?))
}

/// Baixa e devolve o caminho do WAV.
pub fn download(url: &str, range: (f64, Option<f64>), dir: &Path, name: &str) -> Result<PathBuf> {
    std::fs::create_dir_all(dir).with_context(|| format!("não consegui criar {}", dir.display()))?;
    let template = dir.join(format!("{name}.%(ext)s"));
    let stdout = run(&download_args(url, range, &template))?;
    let path =
        stdout.lines().rev().map(str::trim).find(|l| !l.is_empty()).ok_or_else(|| anyhow!("o yt-dlp não informou o arquivo baixado"))?;
    let p = PathBuf::from(path);
    if !p.is_file() {
        bail!("o yt-dlp disse que salvou {}, mas o arquivo não existe", p.display());
    }
    Ok(p)
}

pub fn fmt_duration(secs: Option<f64>) -> String {
    match secs {
        Some(s) if s.is_finite() && s >= 0.0 => {
            let s = s.round() as u64;
            format!("{}:{:02}", s / 60, s % 60)
        }
        _ => "?:??".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_search_and_download_commands() {
        assert_eq!(parse_yt("buscar love generation bob sinclar").unwrap(), YtCommand::Search("love generation bob sinclar".into()));
        assert_eq!(
            parse_yt("https://youtu.be/abc 1:23-1:45 as love").unwrap(),
            YtCommand::Download { target: "https://youtu.be/abc".into(), range: (83.0, Some(105.0)), id: Some("love".into()) }
        );
        assert_eq!(parse_yt("2").unwrap(), YtCommand::Download { target: "2".into(), range: (0.0, None), id: None });
        assert!(parse_yt("").is_err());
        assert!(parse_yt("buscar ").is_err());
        assert!(parse_yt("https://x 9-3").is_err());
    }

    #[test]
    fn search_output_is_parsed_with_missing_durations() {
        let out = "abc123\tSong A (Official Video)\t215.0\nxyz789\tSong B\tNA\n\n";
        let hits = parse_search(out);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].url(), "https://www.youtube.com/watch?v=abc123");
        assert_eq!(fmt_duration(hits[0].duration_secs), "3:35");
        assert_eq!(hits[1].duration_secs, None);
        assert_eq!(fmt_duration(None), "?:??");
    }

    #[test]
    fn download_asks_only_for_the_section() {
        let a = download_args("U", (83.0, Some(105.5)), Path::new("/d/love.%(ext)s"));
        let i = a.iter().position(|x| x == "--download-sections").unwrap();
        assert_eq!(a[i + 1], "*83-105.5");
        assert_eq!(a.last().unwrap(), "U");
        assert!(a.windows(2).any(|w| w == ["--print", "after_move:filepath"]));
        let whole = download_args("U", (0.0, None), Path::new("x"));
        assert!(!whole.contains(&"--download-sections".to_string()));
        let tail = download_args("U", (60.0, None), Path::new("x"));
        assert!(tail.contains(&"*60-inf".to_string()));
    }
}
