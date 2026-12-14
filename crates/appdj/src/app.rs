//! Estado da sessão e comandos. Texto livre vai para o copiloto; linhas com `/` são comandos.

use anyhow::{anyhow, bail, Context, Result};
use appdj_copilot::{Copilot, Outcome, Proposal};
use appdj_core::{apply_all, History, Op, Project};
use appdj_engine::{analyze, load_audio, render_range, write_wav, SampleBank};
use std::path::{Path, PathBuf};

#[cfg(feature = "playback")]
use crate::player::Player;

pub enum Flow {
    Continue,
    Quit,
}

pub struct App {
    pub project: Project,
    pub path: Option<PathBuf>,
    pub dirty: bool,
    history: History,
    bank: SampleBank,
    copilot: Box<dyn Copilot>,
    proposals: Vec<Proposal>,
    #[cfg(feature = "playback")]
    player: Option<Player>,
    playback_error: Option<String>,
    quit_armed: bool,
}

const HELP: &str = "\
Converse em linguagem natural (ex.: \"faz uma bateria de house\", \"mixa as duas músicas com troca de graves\").
O copiloto responde com opções numeradas; você ouve, aplica ou descarta.

Opções do copiloto:
  /opts                 lista as opções atuais
  /preview <n> [comp]   toca a opção n sem aplicar (a partir do compasso indicado)
  /apply <n>            aplica a opção n (pode desfazer com /undo)
  /diff <n>             mostra as operações da opção n em JSON
  /reject               descarta as opções
  /ai reset             o copiloto esquece a conversa

Projeto:
  /new [nome] [bpm]     novo projeto
  /open <arquivo>       abre .appdj.json
  /save [arquivo]       salva
  /import <áudio> [id]  importa e analisa (wav, mp3, flac, ogg, m4a, aiff)
  /lib                  biblioteca com BPM/tom detectados
  /show                 resumo do projeto
  /bpm <n>              muda o tempo
  /op <json>            aplica operação(ões) manualmente: {\"op\":...} ou [{...},...]
  /undo, /redo

Áudio:
  /play [compasso]      toca a partir do compasso (padrão 1)
  /stop                 para
  /render <saída.wav> [de] [até]   exporta (compassos; padrão: música inteira)

  /help, /quit";

impl App {
    /// `with_audio = false` não abre o dispositivo de áudio (modo script/CI).
    pub fn new(copilot: Box<dyn Copilot>, with_audio: bool) -> App {
        #[cfg(feature = "playback")]
        let (player, playback_error) = match with_audio.then(Player::new) {
            Some(Ok(p)) => (Some(p), None),
            Some(Err(e)) => (None, Some(format!("{e:#}"))),
            None => (None, Some("desativado no modo --batch".to_string())),
        };
        #[cfg(not(feature = "playback"))]
        let playback_error = {
            let _ = with_audio;
            Some("compilado sem a feature `playback`".to_string())
        };

        #[cfg(feature = "playback")]
        let sr = player.as_ref().map(|p| p.sample_rate()).unwrap_or(44100);
        #[cfg(not(feature = "playback"))]
        let sr = 44100;

        App {
            project: Project::new("Sem título", 124.0),
            path: None,
            dirty: false,
            history: History::new(200),
            bank: SampleBank::new(sr),
            copilot,
            proposals: Vec::new(),
            #[cfg(feature = "playback")]
            player,
            playback_error,
            quit_armed: false,
        }
    }

    pub fn banner(&self) -> String {
        let audio = match &self.playback_error {
            None => format!("áudio: ok ({} Hz)", self.bank.sample_rate()),
            Some(e) => format!("áudio: indisponível ({e}) — use /render para exportar WAV"),
        };
        format!("AppDJ — produção musical guiada por IA\ncopiloto: {}\n{audio}\nDigite /help para comandos.", self.copilot.name())
    }

    pub fn open(&mut self, path: &Path) -> Result<()> {
        let text = std::fs::read_to_string(path).with_context(|| format!("não consegui ler {}", path.display()))?;
        let project = Project::from_json(&text).with_context(|| format!("{} não é um projeto válido", path.display()))?;
        let base = path.parent().unwrap_or(Path::new(".")).to_path_buf();
        let mut bank = SampleBank::new(self.bank.sample_rate());
        for w in bank.sync_with(&project, &base) {
            println!("aviso: {w}");
        }
        self.project = project;
        self.bank = bank;
        self.path = Some(path.to_path_buf());
        self.history = History::new(200);
        self.proposals.clear();
        self.dirty = false;
        self.copilot.reset();
        Ok(())
    }

    fn commit(&mut self, label: &str, next: Project) {
        let before = std::mem::replace(&mut self.project, next);
        self.history.record(label, before);
        self.dirty = true;
    }

    pub fn handle(&mut self, line: &str) -> Result<Flow> {
        let line = line.trim();
        if line.is_empty() {
            return Ok(Flow::Continue);
        }
        if !line.starts_with('/') {
            self.quit_armed = false;
            self.ask(line)?;
            return Ok(Flow::Continue);
        }
        let (cmd, rest) = line[1..].split_once(char::is_whitespace).unwrap_or((&line[1..], ""));
        let rest = rest.trim();
        let args: Vec<&str> = rest.split_whitespace().collect();
        if cmd != "quit" && cmd != "q" {
            self.quit_armed = false;
        }
        match cmd {
            "help" | "h" | "?" => println!("{HELP}"),
            "quit" | "q" | "exit" => {
                if self.dirty && !self.quit_armed {
                    self.quit_armed = true;
                    println!("Há alterações não salvas. /save para salvar, ou /quit de novo para sair assim mesmo.");
                } else {
                    return Ok(Flow::Quit);
                }
            }
            "new" => {
                let bpm = args.last().and_then(|a| a.parse::<f64>().ok());
                let name_parts: Vec<&str> = if bpm.is_some() { args[..args.len() - 1].to_vec() } else { args.clone() };
                let name = if name_parts.is_empty() { "Sem título".to_string() } else { name_parts.join(" ") };
                let bpm = bpm.unwrap_or(124.0);
                if !(40.0..=250.0).contains(&bpm) {
                    bail!("BPM deve estar entre 40 e 250");
                }
                self.stop_playback();
                self.project = Project::new(&name, bpm);
                self.path = None;
                self.history = History::new(200);
                self.proposals.clear();
                self.dirty = false;
                self.copilot.reset();
                println!("Novo projeto \"{name}\" a {bpm} BPM.");
            }
            "open" => {
                if rest.is_empty() {
                    bail!("uso: /open <arquivo.appdj.json>");
                }
                self.stop_playback();
                self.open(Path::new(rest))?;
                println!("Aberto: {} ({} faixas, {} áudios).", rest, self.project.tracks.len(), self.project.library.len());
            }
            "save" => {
                let path = if rest.is_empty() {
                    self.path.clone().unwrap_or_else(|| PathBuf::from(format!("{}.appdj.json", slug(&self.project.name))))
                } else {
                    PathBuf::from(rest)
                };
                std::fs::write(&path, self.project.to_json()).with_context(|| format!("não consegui salvar em {}", path.display()))?;
                self.path = Some(path.clone());
                self.dirty = false;
                println!("Salvo em {}.", path.display());
            }
            "import" => self.import(rest)?,
            "lib" => self.print_library(),
            "show" => println!("{}", appdj_copilot::context::project_summary(&self.project)),
            "bpm" => {
                let bpm: f64 = args.first().and_then(|a| a.parse().ok()).ok_or_else(|| anyhow!("uso: /bpm <número>"))?;
                self.apply_manual(vec![Op::SetTempo { bpm }], "tempo")?;
            }
            "op" => {
                if rest.is_empty() {
                    bail!("uso: /op {{\"op\":\"set_tempo\",\"bpm\":126}}  ou  /op [ {{...}}, {{...}} ]");
                }
                let ops: Vec<Op> = if rest.starts_with('[') {
                    serde_json::from_str(rest).context("JSON de operações inválido")?
                } else {
                    vec![serde_json::from_str(rest).context("JSON de operação inválido")?]
                };
                self.apply_manual(ops, "edição manual")?;
            }
            "undo" => match self.history.undo(&self.project) {
                Some((label, prev)) => {
                    self.project = prev;
                    self.dirty = true;
                    self.copilot.record_outcome(Outcome::Other(format!("the user undid \"{label}\"")));
                    println!("Desfeito: {label}");
                }
                None => println!("Nada para desfazer."),
            },
            "redo" => match self.history.redo(&self.project) {
                Some((label, next)) => {
                    self.project = next;
                    self.dirty = true;
                    self.copilot.record_outcome(Outcome::Other(format!("the user redid \"{label}\"")));
                    println!("Refeito: {label}");
                }
                None => println!("Nada para refazer."),
            },
            "opts" => self.print_proposals(),
            "diff" => {
                let p = self.proposal_arg(&args)?;
                println!("{}", serde_json::to_string_pretty(&p.ops)?);
            }
            "preview" => {
                let p = self.proposal_arg(&args)?.clone();
                let preview = apply_all(&self.project, &p.ops).map_err(|(i, e)| anyhow!("opção não aplica mais (op #{i}: {e}); peça de novo"))?;
                let bar = match args.get(1) {
                    Some(b) => b.parse::<f64>().map_err(|_| anyhow!("compasso inválido"))?,
                    None => affected_start_bar(&p.ops),
                };
                println!("Pré-escuta de \"{}\" a partir do compasso {bar} (nada foi aplicado).", p.title);
                self.play_project(&preview, bar)?;
            }
            "apply" => {
                let idx = self.proposal_index(&args)?;
                let p = self.proposals[idx].clone();
                let next = apply_all(&self.project, &p.ops).map_err(|(i, e)| anyhow!("opção não aplica mais (op #{i}: {e}); peça de novo"))?;
                self.commit(&format!("copiloto: {}", p.title), next);
                self.copilot.record_outcome(Outcome::Applied { index: idx, title: p.title.clone() });
                self.proposals.clear();
                println!("Aplicado: {} (use /undo para desfazer).", p.title);
            }
            "reject" => {
                self.proposals.clear();
                self.copilot.record_outcome(Outcome::Rejected);
                println!("Opções descartadas.");
            }
            "ai" => {
                if args.first() == Some(&"reset") {
                    self.copilot.reset();
                    println!("Conversa com o copiloto reiniciada.");
                } else {
                    println!("copiloto: {}", self.copilot.name());
                }
            }
            "play" => {
                let bar = args.first().map(|b| b.parse::<f64>()).transpose().map_err(|_| anyhow!("compasso inválido"))?.unwrap_or(1.0);
                let project = self.project.clone();
                self.play_project(&project, bar)?;
            }
            "stop" => {
                self.stop_playback();
                println!("Parado.");
            }
            "render" => self.render(&args)?,
            other => bail!("comando desconhecido: /{other} (veja /help)"),
        }
        Ok(Flow::Continue)
    }

    fn ask(&mut self, request: &str) -> Result<()> {
        println!("… pensando ({})", self.copilot.name());
        let reply = self.copilot.ask(&self.project, request)?;
        if !reply.message.trim().is_empty() {
            println!("\n{}", reply.message.trim());
        }
        for d in &reply.dropped {
            println!("(descartada por erro: {d})");
        }
        if !reply.proposals.is_empty() {
            self.proposals = reply.proposals;
            println!();
            self.print_proposals();
            println!("\n/preview <n> para ouvir, /apply <n> para aplicar, /diff <n> para ver as operações.");
        }
        Ok(())
    }

    fn apply_manual(&mut self, ops: Vec<Op>, label: &str) -> Result<()> {
        let next = apply_all(&self.project, &ops).map_err(|(i, e)| anyhow!("operação #{i} falhou: {e}"))?;
        let summary: Vec<String> = ops.iter().map(|o| o.summary()).collect();
        self.commit(label, next);
        self.copilot.record_outcome(Outcome::Other(format!("the user manually applied: {}", summary.join("; "))));
        for s in summary {
            println!("✓ {s}");
        }
        Ok(())
    }

    fn proposal_index(&self, args: &[&str]) -> Result<usize> {
        if self.proposals.is_empty() {
            bail!("não há opções; peça algo ao copiloto primeiro");
        }
        let n: usize = args.first().and_then(|a| a.parse().ok()).ok_or_else(|| anyhow!("informe o número da opção (1..{})", self.proposals.len()))?;
        if n == 0 || n > self.proposals.len() {
            bail!("opção {n} não existe (1..{})", self.proposals.len());
        }
        Ok(n - 1)
    }

    fn proposal_arg(&self, args: &[&str]) -> Result<&Proposal> {
        Ok(&self.proposals[self.proposal_index(args)?])
    }

    fn print_proposals(&self) {
        if self.proposals.is_empty() {
            println!("Nenhuma opção pendente.");
            return;
        }
        for (i, p) in self.proposals.iter().enumerate() {
            println!("[{}] {} — {}", i + 1, p.title, p.description);
            for op in &p.ops {
                println!("     • {}", op.summary());
            }
        }
    }

    fn print_library(&self) {
        if self.project.library.is_empty() {
            println!("Biblioteca vazia. Use /import <arquivo>.");
            return;
        }
        for s in &self.project.library {
            println!("{}", describe_sample(s));
        }
    }

    fn import(&mut self, rest: &str) -> Result<()> {
        if rest.is_empty() {
            bail!("uso: /import <arquivo de áudio> [id]");
        }
        // permite caminho com espaços: o id opcional vem depois de " as "
        let (path_str, id) = match rest.rsplit_once(" as ") {
            Some((p, id)) => (p.trim(), Some(id.trim().to_string())),
            None => (rest.trim_matches('"'), None),
        };
        let path = Path::new(path_str.trim_matches('"'));
        let abs = path.canonicalize().with_context(|| format!("arquivo não encontrado: {}", path.display()))?;
        println!("Decodificando e analisando {}…", abs.display());
        let audio = load_audio(&abs)?;
        let analysis = analyze(&audio);
        let stem = abs.file_stem().and_then(|s| s.to_str()).unwrap_or("audio");
        let base = id.unwrap_or_else(|| slug(stem));
        let mut sid = base.clone();
        let mut k = 2;
        while self.project.sample(&sid).is_some() {
            sid = format!("{base}_{k}");
            k += 1;
        }
        let sample = appdj_core::Sample {
            id: sid.clone(),
            name: abs.file_name().and_then(|s| s.to_str()).unwrap_or(stem).to_string(),
            path: abs.to_string_lossy().to_string(),
            duration_secs: audio.duration_secs(),
            sample_rate: audio.sample_rate,
            channels: audio.source_channels,
            analysis: Some(analysis),
        };
        self.bank.insert(&sid, &audio);
        let mut next = self.project.clone();
        next.library.push(sample.clone());
        self.commit(&format!("importar {sid}"), next);
        self.copilot.record_outcome(Outcome::Other(format!("the user imported audio \"{sid}\"")));
        println!("{}", describe_sample(&sample));
        if self.project.key.is_none()
            && let Some(k) = sample.analysis.as_ref().and_then(|a| a.key.clone())
        {
            println!("(dica: /op {{\"op\":\"set_key\",\"key\":\"{k}\"}} define a tonalidade do projeto)");
        }
        Ok(())
    }

    fn render(&mut self, args: &[&str]) -> Result<()> {
        let out = args.first().ok_or_else(|| anyhow!("uso: /render <saída.wav> [compasso_inicial] [compasso_final]"))?;
        let from: f64 = args.get(1).map(|v| v.parse()).transpose().map_err(|_| anyhow!("compasso inicial inválido"))?.unwrap_or(1.0);
        let to: Option<f64> = args.get(2).map(|v| v.parse()).transpose().map_err(|_| anyhow!("compasso final inválido"))?;
        if self.project.end_beat() <= 0.0 && to.is_none() {
            bail!("o projeto está vazio");
        }
        let start = self.project.bar_to_beat(from.max(1.0));
        let end = to.map(|b| self.project.bar_to_beat(b));
        if let Some(e) = end
            && e <= start
        {
            bail!("o compasso final deve ser maior que o inicial");
        }
        let t0 = std::time::Instant::now();
        announce_stretch(&self.bank, &self.project);
        let (l, r) = render_range(&self.project, &self.bank, start, end);
        let sr = self.bank.sample_rate();
        write_wav(Path::new(out), &l, &r, sr)?;
        let secs = l.len() as f64 / sr as f64;
        let peak = l.iter().chain(&r).fold(0.0f32, |m, x| m.max(x.abs()));
        println!(
            "Exportado {out}: {:.1} s, {sr} Hz, pico {:.1} dBFS (render em {:.1} s).",
            secs,
            appdj_engine::dsp::gain_to_db(peak),
            t0.elapsed().as_secs_f64()
        );
        Ok(())
    }

    #[cfg(feature = "playback")]
    fn play_project(&mut self, project: &Project, bar: f64) -> Result<()> {
        let Some(player) = self.player.as_mut() else {
            bail!("reprodução indisponível ({}). Use /render arquivo.wav", self.playback_error.as_deref().unwrap_or("?"));
        };
        let start = project.bar_to_beat(bar.max(1.0));
        if start >= project.end_beat() {
            bail!("não há nada a partir do compasso {bar}");
        }
        announce_stretch(&self.bank, project);
        player.play(project, &self.bank, start, None)?;
        println!("▶ tocando do compasso {bar} (/stop para parar)");
        Ok(())
    }

    #[cfg(not(feature = "playback"))]
    fn play_project(&mut self, _project: &Project, _bar: f64) -> Result<()> {
        bail!("compilado sem reprodução; use /render arquivo.wav")
    }

    fn stop_playback(&mut self) {
        #[cfg(feature = "playback")]
        if let Some(p) = self.player.as_mut() {
            p.stop();
        }
    }

    /// Texto curto para o prompt (ex.: "▶ 17.3").
    pub fn status(&self) -> String {
        #[cfg(feature = "playback")]
        if let Some(p) = &self.player
            && p.is_playing()
            && let Some(b) = p.position_beats()
        {
            return format!("▶ {:.1} ", self.project.beat_to_bar(b));
        }
        String::new()
    }
}

fn describe_sample(s: &appdj_core::Sample) -> String {
    let mins = (s.duration_secs / 60.0).floor();
    let secs = s.duration_secs - mins * 60.0;
    let mut out = format!("• {} — {} — {}:{:02}", s.id, s.name, mins, secs.round() as u32);
    if let Some(a) = &s.analysis {
        match a.bpm {
            Some(b) => out += &format!(" · {b} BPM (confiança {:.0}%)", a.bpm_confidence * 100.0),
            None => out += " · BPM não detectado",
        }
        if let (Some(k), Some(c)) = (&a.key, &a.camelot) {
            out += &format!(" · {k} / {c} (confiança {:.0}%", a.key_confidence * 100.0);
            if let Some(rel) = appdj_core::theory::Key::parse(k).map(|k| k.relative()) {
                out += &format!("; ou a relativa {rel}");
            }
            out += ")";
        }
        out += &format!(" · pico {:.1} dBFS", a.peak_db);
    }
    out
}

/// Primeiro compasso tocado por uma lista de operações (para a pré-escuta começar no lugar certo).
pub fn affected_start_bar(ops: &[Op]) -> f64 {
    let bars = ops.iter().filter_map(|op| match op {
        Op::AddAudioClip { bar, .. } | Op::AddNotes { bar, .. } | Op::AddDrumPattern { bar, .. } | Op::AddChords { bar, .. } => Some(*bar),
        Op::ClearRange { from_bar, .. } => Some(*from_bar),
        Op::Automate { points, .. } => points.iter().map(|p| p.bar).reduce(f64::min),
        _ => None,
    });
    bars.reduce(f64::min).unwrap_or(1.0).max(1.0)
}

pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        let c = match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' | 'Á' | 'À' | 'Â' | 'Ã' => 'a',
            'é' | 'ê' | 'è' | 'É' | 'Ê' => 'e',
            'í' | 'Í' => 'i',
            'ó' | 'ô' | 'õ' | 'Ó' | 'Ô' | 'Õ' => 'o',
            'ú' | 'ü' | 'Ú' => 'u',
            'ç' | 'Ç' => 'c',
            c => c.to_ascii_lowercase(),
        };
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    let mut out = out.trim_end_matches('_').to_string();
    if out.len() > 32 {
        // corta na última fronteira de palavra para não deixar pedaços ("..._extended_m")
        out.truncate(32);
        if let Some(i) = out.rfind('_') {
            out.truncate(i);
        }
    }
    if out.is_empty() { "audio".into() } else { out }
}

/// Avisa antes de um processamento demorado (time-stretch de clips novos).
fn announce_stretch(bank: &SampleBank, project: &Project) {
    let n = bank.pending_stretches(project);
    if n > 0 {
        println!("Ajustando o tempo de {n} clip(s) sem mudar o tom (só na primeira vez)…");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs() {
        assert_eq!(slug("DJ Fulano - Música Nova (Extended Mix)"), "dj_fulano_musica_nova_extended");
        assert_eq!(slug("???"), "audio");
    }

    #[test]
    fn preview_starts_at_first_touched_bar() {
        let ops: Vec<Op> = serde_json::from_str(
            r#"[{"op":"add_track","id":"x","kind":"drums"},
                {"op":"add_drum_pattern","track":"x","bar":17,"bars":8,"steps":{"kick":"x"}},
                {"op":"automate","track":"x","param":"filter","points":[{"bar":25,"value":0},{"bar":13,"value":-1}]}]"#,
        )
        .unwrap();
        assert_eq!(affected_start_bar(&ops), 13.0);
        assert_eq!(affected_start_bar(&[]), 1.0);
    }
}
