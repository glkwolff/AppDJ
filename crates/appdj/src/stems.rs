//! `/separar`: argumentos do comando de separação de elementos.

use crate::sketch::{parse_range, split_path};
use anyhow::{Result, anyhow, bail};
use appdj_engine::separate::Stem;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    /// Demucs se estiver instalado; senão o simples (avisando).
    Auto,
    Demucs,
    Simple,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SepArgs {
    pub source: String,
    pub range: (f64, Option<f64>),
    pub stems: Vec<Stem>,
    pub prefix: Option<String>,
    pub engine: Engine,
}

pub const USAGE: &str =
    "uso: /separar <áudio|id> [início-fim] [vocal|instrumental|bateria|baixo|outros|tudo] [as prefixo] [metodo demucs|simples]";

/// `/separar love.mp3 1:23-1:45 vocal as love metodo demucs`
pub fn parse_separar(rest: &str) -> Result<SepArgs> {
    let (source, tail) = split_path(rest)?;
    if source.is_empty() {
        bail!(USAGE);
    }
    let mut a = SepArgs { source, range: (0.0, None), stems: vec![], prefix: None, engine: Engine::Auto };
    let mut words = tail.split_whitespace();
    while let Some(w) = words.next() {
        match w.to_lowercase().as_str() {
            "as" => a.prefix = Some(words.next().ok_or_else(|| anyhow!("falta o prefixo depois de 'as'. {USAGE}"))?.to_string()),
            "metodo" | "método" | "motor" | "engine" => {
                let v = words.next().ok_or_else(|| anyhow!(USAGE))?.to_lowercase();
                a.engine = match v.as_str() {
                    "demucs" | "ia" => Engine::Demucs,
                    "simples" | "simple" | "dsp" => Engine::Simple,
                    "auto" => Engine::Auto,
                    _ => bail!("método desconhecido '{v}' (demucs ou simples)"),
                };
            }
            "tudo" | "todos" | "all" => {
                for s in Stem::ALL {
                    if !a.stems.contains(&s) {
                        a.stems.push(s);
                    }
                }
            }
            lw => {
                if let Some(s) = Stem::parse(lw) {
                    if !a.stems.contains(&s) {
                        a.stems.push(s);
                    }
                } else if let Some(r) = parse_range(w) {
                    a.range = r;
                } else {
                    bail!("não entendi '{w}'. {USAGE}");
                }
            }
        }
    }
    if a.stems.is_empty() {
        a.stems = vec![Stem::Vocals, Stem::Instrumental];
    }
    Ok(a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_vocal_and_instrumental_of_the_whole_file() {
        let a = parse_separar("love.mp3").unwrap();
        assert_eq!(a.source, "love.mp3");
        assert_eq!(a.range, (0.0, None));
        assert_eq!(a.stems, vec![Stem::Vocals, Stem::Instrumental]);
        assert_eq!(a.engine, Engine::Auto);
    }

    #[test]
    fn reads_range_stems_prefix_and_engine_in_any_order() {
        let a = parse_separar("\"minha musica.mp3\" bateria 1:23-1:45 as love baixo metodo simples").unwrap();
        assert_eq!(a.source, "minha musica.mp3");
        assert_eq!(a.range, (83.0, Some(105.0)));
        assert_eq!(a.stems, vec![Stem::Drums, Stem::Bass]);
        assert_eq!(a.prefix.as_deref(), Some("love"));
        assert_eq!(a.engine, Engine::Simple);
        assert_eq!(parse_separar("x.wav tudo").unwrap().stems.len(), 5);
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse_separar("").is_err());
        assert!(parse_separar("x.wav guitarra").is_err());
        assert!(parse_separar("x.wav metodo magico").is_err());
        assert!(parse_separar("x.wav as").is_err());
    }
}
