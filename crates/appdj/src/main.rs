//! AppDJ — produção musical guiada por IA. Você dirige; o copiloto propõe opções; você ouve e escolhe.

mod app;
#[cfg(feature = "playback")]
mod player;
#[cfg(feature = "playback")]
mod recorder;
// sem a feature `playback`, só o parser é usado (o resto serve à gravação)
#[cfg_attr(not(feature = "playback"), allow(dead_code))]
mod recording;
mod sketch;
mod speech;
mod stems;
mod youtube;

use anyhow::Result;
use app::{App, Flow};
use appdj_copilot::Copilot;
use appdj_copilot::claude::{ClaudeConfig, ClaudeCopilot};
use appdj_copilot::offline::OfflineCopilot;
use std::io::BufRead;
use std::path::PathBuf;

const USAGE: &str = "uso: appdj [projeto.appdj.json] [--offline] [--batch]
  --offline  usa o copiloto de modelos prontos (sem IA/rede)
  --batch    lê comandos da entrada padrão, um por linha (para scripts)

Variáveis: ANTHROPIC_API_KEY (ou ANTHROPIC_AUTH_TOKEN), APPDJ_MODEL (padrão claude-opus-5-5),
           APPDJ_EFFORT (low|medium|high|xhigh|max, padrão medium), ANTHROPIC_BASE_URL";

fn main() -> Result<()> {
    let mut offline = false;
    let mut batch = false;
    let mut project: Option<PathBuf> = None;
    for a in std::env::args().skip(1) {
        match a.as_str() {
            "--offline" => offline = true,
            "--batch" => batch = true,
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            other if other.starts_with('-') => {
                eprintln!("opção desconhecida: {other}\n{USAGE}");
                std::process::exit(2);
            }
            other => project = Some(PathBuf::from(other)),
        }
    }

    let copilot: Box<dyn Copilot> = match (offline, ClaudeConfig::from_env()) {
        (false, Some(cfg)) => Box::new(ClaudeCopilot::new(cfg)),
        (false, None) => {
            eprintln!("ANTHROPIC_API_KEY não definida: usando copiloto offline (limitado). Veja --help.");
            Box::new(OfflineCopilot)
        }
        (true, _) => Box::new(OfflineCopilot),
    };

    let mut app = App::new(copilot, !batch);
    if let Some(p) = &project {
        app.open(p)?;
    }
    println!("{}", app.banner());
    if let Some(p) = &project {
        println!("Projeto: {}", p.display());
    }

    if batch {
        let stdin = std::io::stdin();
        for line in stdin.lock().lines() {
            let line = line?;
            if line.trim().is_empty() || line.trim_start().starts_with('#') {
                continue;
            }
            println!("> {line}");
            match app.handle(&line) {
                Ok(Flow::Quit) => break,
                Ok(Flow::Continue) => {}
                Err(e) => println!("erro: {e:#}"),
            }
        }
        return Ok(());
    }

    let mut rl = rustyline::DefaultEditor::new()?;
    let history = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".appdj_history"));
    if let Some(h) = &history {
        let _ = rl.load_history(h);
    }
    loop {
        let prompt = format!("{}{}> ", app.status(), if app.dirty { "*" } else { "" });
        match rl.readline(&prompt) {
            Ok(line) => {
                if !line.trim().is_empty() {
                    let _ = rl.add_history_entry(line.as_str());
                }
                match app.handle(&line) {
                    Ok(Flow::Quit) => break,
                    Ok(Flow::Continue) => {}
                    Err(e) => println!("erro: {e:#}"),
                }
            }
            Err(rustyline::error::ReadlineError::Interrupted) => {
                println!("(Ctrl+C) /quit para sair");
            }
            Err(rustyline::error::ReadlineError::Eof) => break,
            Err(e) => return Err(e.into()),
        }
    }
    if let Some(h) = &history {
        let _ = rl.save_history(h);
    }
    Ok(())
}
