//! Estado da sessão e comandos. Texto livre vai para o copiloto; linhas com `/` são comandos.

use crate::sketch::{self, SketchKind};
use anyhow::{Context, Result, anyhow, bail};
use appdj_copilot::{Copilot, Outcome, Proposal};
use appdj_core::profile::{Reference, ReferenceKind, compare, compare_sketch};
use appdj_core::{History, Op, Project, apply_all};
use appdj_engine::features::{self, Grid, Register};
use appdj_engine::{AudioData, SampleBank, analyze, load_audio, render_range, write_wav};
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
    /// Resultado da última /comparar, enviado junto com o próximo pedido à IA.
    last_comparison: Option<String>,
    /// Resultado da última `/yt buscar` (para `/yt <nº>`).
    yt_hits: Vec<crate::youtube::Hit>,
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

Ouvido (áudio vira números e instruções):
  /voz <áudio> <bateria|baixo|melodia> [compasso N] [faixa ID] [bpm N] [compassos N]
                        transcreve beatbox/cantarolado e oferece opções (fiel e simplificada).
                        A gravação começa no \"1\" do compasso; bpm = o da gravação (padrão: o do projeto).
  /gravar <bateria|baixo|melodia> [N] [contagem N] [metronomo] [opções do /voz]
                        grava N compassos (padrão 2) do microfone depois de 1 compasso de clique,
                        no BPM do projeto, e transcreve como o /voz (use fone de ouvido)
  /ref <áudio|id> [início-fim] [as id]
                        analisa um trecho como referência (ex.: /ref love.mp3 1:23-1:45 as kick)
  /refs                 lista referências e esboços (a IA também vê)
  /ref rm <id>          remove uma referência
  /comparar <ref> [de] [até] [faixa ID]
                        renderiza os compassos (sozinha a faixa, se indicada) e compara com a referência;
                        o resultado vai junto no próximo pedido à IA
  /separar <áudio|id> [início-fim] [vocal|instrumental|bateria|baixo|outros|tudo] [as prefixo] [metodo demucs|simples]
                        isola elementos de um trecho (ex.: /separar love.mp3 1:23-1:45 vocal as love);
                        cada stem entra na biblioteca. Usa o Demucs se instalado; senão um separador simples
  /yt buscar <termos>   busca no YouTube (yt-dlp instalado)
  /yt <link|nº> [início-fim] [as id]
                        baixa só o áudio do trecho e importa (o uso do conteúdo é por sua conta)
  /falar <áudio> [lingua pt|en|auto]
                        transcreve um pedido falado (whisper.cpp instalado + APPDJ_WHISPER_MODEL)
                        e manda o texto para a IA como se você tivesse digitado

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
            last_comparison: None,
            yt_hits: Vec::new(),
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
            "voz" => self.voz(rest)?,
            "gravar" | "record" | "rec" => self.gravar(rest)?,
            "separar" | "separate" | "stems" => self.separar(rest)?,
            "yt" | "youtube" => self.youtube(rest)?,
            "falar" | "speak" => {
                let (path, lang) = crate::speech::parse_falar(rest)?;
                println!("… transcrevendo {path} (Whisper, língua {lang})");
                let text = crate::speech::transcribe(std::path::Path::new(&path), &lang)?;
                println!("Ouvi: \"{text}\"");
                self.ask(&text)?;
            }
            "ref" => {
                if let Some(id) = rest.strip_prefix("rm ") {
                    self.remove_reference(id.trim())?;
                } else {
                    self.reference(rest)?;
                }
            }
            "refs" => self.print_references(),
            "comparar" | "compare" => self.compare_cmd(&args)?,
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
                let preview =
                    apply_all(&self.project, &p.ops).map_err(|(i, e)| anyhow!("opção não aplica mais (op #{i}: {e}); peça de novo"))?;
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
                let next =
                    apply_all(&self.project, &p.ops).map_err(|(i, e)| anyhow!("opção não aplica mais (op #{i}: {e}); peça de novo"))?;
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
        let message = match self.last_comparison.take() {
            Some(c) => format!("{request}\n\n[Measured by AppDJ, latest /comparar result:\n{c}]"),
            None => request.to_string(),
        };
        let reply = self.copilot.ask(&self.project, &message)?;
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
        let n: usize =
            args.first().and_then(|a| a.parse().ok()).ok_or_else(|| anyhow!("informe o número da opção (1..{})", self.proposals.len()))?;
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
        let sid = self.import_file(Path::new(path_str.trim_matches('"')), id)?.0;
        let sample = self.project.sample(&sid).cloned().expect("acabou de importar");
        println!("{}", describe_sample(&sample));
        if self.project.key.is_none()
            && let Some(k) = sample.analysis.as_ref().and_then(|a| a.key.clone())
        {
            println!("(dica: /op {{\"op\":\"set_key\",\"key\":\"{k}\"}} define a tonalidade do projeto)");
        }
        Ok(())
    }

    /// Decodifica, analisa e põe na biblioteca. Devolve o id e o áudio decodificado.
    fn import_file(&mut self, path: &Path, id: Option<String>) -> Result<(String, AudioData)> {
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
        next.library.push(sample);
        self.commit(&format!("importar {sid}"), next);
        self.copilot.record_outcome(Outcome::Other(format!("the user imported audio \"{sid}\"")));
        Ok((sid, audio))
    }

    fn free_reference_id(&self, base: &str) -> String {
        if self.project.reference(base).is_none() {
            return base.to_string();
        }
        (2..).map(|n| format!("{base}{n}")).find(|id| self.project.reference(id).is_none()).expect("sempre há um id livre")
    }

    fn add_reference(&mut self, r: Reference) {
        let label = format!("referência {}", r.id);
        let mut next = self.project.clone();
        next.references.retain(|x| x.id != r.id);
        next.references.push(r);
        self.commit(&label, next);
    }

    /// `/voz`: transcreve beatbox ou cantarolado e oferece opções.
    fn voz(&mut self, rest: &str) -> Result<()> {
        let args = sketch::parse_voz(rest)?;
        let ref_id = self.free_reference_id("voz");
        let (sid, audio) = self.import_file(Path::new(&args.path), Some(ref_id.clone()))?;
        let x = features::mono_segment(&audio, 0.0, None);
        let onsets = features::detect_onsets(&x);
        if onsets.is_empty() {
            bail!("não encontrei nenhum som na gravação (está muito baixa ou vazia?)");
        }
        let grid = Grid { bpm: args.bpm.unwrap_or(self.project.bpm), beats_per_bar: self.project.beats_per_bar, steps_per_beat: 4 };
        let profile = features::profile_mono(&x);
        let mut reference = Reference {
            id: ref_id.clone(),
            sample: sid,
            start_secs: 0.0,
            end_secs: audio.duration_secs(),
            kind: ReferenceKind::Sketch,
            profile,
            drums: None,
            notes: None,
        };
        let proposals = match args.kind {
            SketchKind::Drums => {
                let labels = features::classify_percussion(&onsets);
                let exact = features::transcribe_drums(&onsets, &labels, grid).ok_or_else(|| anyhow!("não consegui montar o padrão"))?;
                let simple = features::simplify_drums(&exact);
                println!("Ouvi {} batidas → {} compasso(s) a {} BPM:", onsets.len(), exact.bars, grid.bpm);
                for (voice, steps) in &exact.steps {
                    println!("  {voice:<6} {}", group_steps(steps, grid.steps_per_beat as usize * grid.beats_per_bar as usize));
                }
                let props = sketch::sketch_proposals(&self.project, &args, Some((&exact, &simple)), None)?;
                reference.drums = Some(exact);
                props
            }
            SketchKind::Bass | SketchKind::Melody => {
                let frames = features::track_pitch(&x);
                let times: Vec<f64> = onsets.iter().map(|o| o.time).collect();
                let key = self.project.key.as_deref().and_then(appdj_core::theory::Key::parse);
                let scale = key.map(|k| k.scale_pitch_classes());
                // baixo perto de E2 (82 Hz), melodia perto de G4
                let register = if args.kind == SketchKind::Bass { Register::Center(40) } else { Register::Center(67) };
                let exact = features::transcribe_notes(&frames, &times, grid, scale.as_deref(), register)
                    .ok_or_else(|| anyhow!("não encontrei notas sustentadas; cante/cantarole com a voz mais limpa"))?;
                let simple = features::simplify_notes(&exact);
                let names: Vec<String> =
                    exact.notes.iter().map(|n| format!("{}@{}", appdj_core::theory::midi_to_name(n.pitch), trim_num(n.beat))).collect();
                println!("Ouvi {} nota(s) → {} compasso(s) a {} BPM: {}", exact.notes.len(), exact.bars, grid.bpm, names.join(" "));
                match &self.project.key {
                    Some(k) => println!("(notas ajustadas à escala de {k})"),
                    None => println!("(projeto sem tonalidade: notas mantidas como cantadas; /op set_key para ajustar à escala)"),
                }
                let props = sketch::sketch_proposals(&self.project, &args, None, Some((&exact, &simple)))?;
                reference.notes = Some(exact);
                props
            }
        };
        self.add_reference(reference);
        self.copilot.record_outcome(Outcome::Other(format!(
            "the user recorded a {} sketch with their mouth; it is stored as reference \"{ref_id}\" (see the project summary) and the app offered it as options",
            args.kind.label()
        )));
        self.proposals = proposals;
        println!(
            "Guardado como referência \"{ref_id}\" (a IA vê a transcrição; diga, por ex., \"usa o ritmo do {ref_id} mais minimal\").\n"
        );
        self.print_proposals();
        println!("\n/preview <n> para ouvir, /apply <n> para aplicar.");
        Ok(())
    }

    /// `/ref`: analisa um trecho de áudio como referência.
    fn reference(&mut self, rest: &str) -> Result<()> {
        let args = sketch::parse_ref(rest)?;
        let (sid, audio) = if self.project.sample(&args.source).is_some() {
            let data = self.bank.get(&args.source).ok_or_else(|| anyhow!("o áudio de '{}' não está carregado", args.source))?;
            (args.source.clone(), (*data).clone())
        } else {
            self.import_file(Path::new(&args.source), None)?
        };
        let (start, end) = args.range;
        if start >= audio.duration_secs() {
            bail!("o trecho começa depois do fim do áudio ({:.1} s)", audio.duration_secs());
        }
        let end = end.unwrap_or(audio.duration_secs()).min(audio.duration_secs());
        let profile = features::profile(&audio, start, Some(end));
        let id = args.id.unwrap_or_else(|| self.free_reference_id("ref"));
        let r = Reference {
            id: id.clone(),
            sample: sid,
            start_secs: start,
            end_secs: end,
            kind: ReferenceKind::Reference,
            profile,
            drums: None,
            notes: None,
        };
        println!("{}", r.summary());
        self.add_reference(r);
        self.copilot.record_outcome(Outcome::Other(format!("the user added reference \"{id}\" (see the project summary)")));
        println!(
            "Guardada como \"{id}\". Peça à IA algo como \"quero um kick parecido com o do {id}\" e depois use /comparar {id} para medir."
        );
        Ok(())
    }

    /// `/gravar`: grava do microfone com contagem no BPM do projeto e passa para o `/voz`.
    #[cfg(feature = "playback")]
    fn gravar(&mut self, rest: &str) -> Result<()> {
        let args = crate::recording::parse_gravar(rest)?;
        self.stop_playback();
        let bpb = self.project.beats_per_bar;
        println!(
            "Gravando {} compasso(s) a {} BPM depois de {} compasso(s) de contagem{}. Use fone de ouvido.",
            args.bars,
            trim_num(self.project.bpm),
            args.count_in_bars,
            if args.metronome { ", com metrônomo" } else { "" }
        );
        let take = crate::recorder::record(&args, self.project.bpm, bpb)?;
        let peak = crate::recording::peak_db(&take);
        if peak < -45.0 {
            bail!("a gravação ficou muda (pico {peak:.0} dBFS): confira o microfone e a permissão do sistema");
        }
        if peak > -0.5 {
            println!("(aviso: a gravação estourou — pico {peak:.1} dBFS; afaste o microfone ou baixe o ganho)");
        }
        let dir = self.path.as_ref().and_then(|p| p.parent()).map(Path::to_path_buf).unwrap_or_default().join("gravacoes");
        std::fs::create_dir_all(&dir).with_context(|| format!("não consegui criar {}", dir.display()))?;
        let path = (1..).map(|n| dir.join(format!("gravacao_{n}.wav"))).find(|p| !p.exists()).expect("sempre há um nome livre");
        write_wav(&path, &take.left, &take.right, take.sample_rate)?;
        println!("Salvo em {} (pico {peak:.1} dBFS).", path.display());
        self.voz(&format!("\"{}\" {}", path.display(), args.voz_rest))
    }

    #[cfg(not(feature = "playback"))]
    fn gravar(&mut self, rest: &str) -> Result<()> {
        crate::recording::parse_gravar(rest)?;
        bail!("compilado sem áudio em tempo real; grave num app qualquer e use /voz <arquivo> <tipo>")
    }

    /// `/yt`: busca no YouTube ou baixa um trecho (via yt-dlp) e importa.
    fn youtube(&mut self, rest: &str) -> Result<()> {
        use crate::youtube::{self, YtCommand};
        match youtube::parse_yt(rest)? {
            YtCommand::Search(q) => {
                println!("… buscando \"{q}\" (yt-dlp)");
                self.yt_hits = youtube::search(&q, 8)?;
                if self.yt_hits.is_empty() {
                    println!("Nada encontrado.");
                }
                for (i, h) in self.yt_hits.iter().enumerate() {
                    println!("[{}] {} ({})", i + 1, h.title, youtube::fmt_duration(h.duration_secs));
                }
                if !self.yt_hits.is_empty() {
                    println!("/yt <nº> [início-fim] [as id] baixa e importa (ex.: /yt 1 1:23-1:45 as love).");
                }
            }
            YtCommand::Download { target, range, id } => {
                let (url, title) = match target.parse::<usize>() {
                    Ok(n) => {
                        let h = self
                            .yt_hits
                            .get(n.wrapping_sub(1))
                            .ok_or_else(|| anyhow!("não há resultado {n}; use /yt buscar <termos> antes"))?;
                        (h.url(), Some(h.title.clone()))
                    }
                    Err(_) => (target.clone(), None),
                };
                let name = slug(id.as_deref().or(title.as_deref()).unwrap_or("youtube"));
                let dir = self.path.as_ref().and_then(|p| p.parent()).map(Path::to_path_buf).unwrap_or_default().join("downloads");
                let mut file = name.clone();
                let mut k = 2;
                while std::fs::read_dir(&dir)
                    .map(|mut d| d.any(|e| e.is_ok_and(|e| e.path().file_stem().and_then(|s| s.to_str()) == Some(&file))))
                    .unwrap_or(false)
                {
                    file = format!("{name}_{k}");
                    k += 1;
                }
                println!("… baixando {} (yt-dlp; o uso do conteúdo é por sua conta)", title.as_deref().unwrap_or(&url));
                let path = youtube::download(&url, range, &dir, &file)?;
                let sid = self.import_file(&path, Some(name))?.0;
                if let Some(sample) = self.project.sample(&sid) {
                    println!("{}", describe_sample(sample));
                }
                println!("Importado como '{sid}'. Ex.: /separar {sid} vocal  ou  /ref {sid}");
            }
        }
        Ok(())
    }

    /// `/separar`: isola vocal/bateria/baixo/... de um trecho e põe cada stem na biblioteca.
    fn separar(&mut self, rest: &str) -> Result<()> {
        use crate::stems::{Engine, parse_separar};
        use appdj_engine::separate::{self, DemucsError, Stem};
        let args = parse_separar(rest)?;
        let (src_id, audio) = if let Some(s) = self.project.sample(&args.source) {
            let data = self.bank.get(&s.id).ok_or_else(|| anyhow!("o áudio de '{}' não está carregado", s.id))?;
            (s.id.clone(), (*data).clone())
        } else {
            let p = Path::new(&args.source).canonicalize().with_context(|| format!("arquivo não encontrado: {}", args.source))?;
            println!("Decodificando {}…", p.display());
            let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("audio").to_string();
            (slug(&stem), load_audio(&p)?)
        };
        let dur = audio.duration_secs();
        let (start, end) = args.range;
        if start >= dur {
            bail!("o trecho começa depois do fim do áudio ({dur:.1} s)");
        }
        let end = end.unwrap_or(dur).min(dur);
        let (a, b) = ((start * audio.sample_rate as f64) as usize, (end * audio.sample_rate as f64) as usize);
        let excerpt = AudioData {
            sample_rate: audio.sample_rate,
            source_channels: audio.source_channels,
            left: audio.left[a..b].to_vec(),
            right: audio.right[a..b].to_vec(),
        };
        let prefix = slug(args.prefix.as_deref().unwrap_or(&src_id));
        let out_dir = self.path.as_ref().and_then(|p| p.parent()).map(Path::to_path_buf).unwrap_or_default().join("stems");
        std::fs::create_dir_all(&out_dir).with_context(|| format!("não consegui criar {}", out_dir.display()))?;
        let free_path = |label: &str| {
            let mut p = out_dir.join(format!("{prefix}_{label}.wav"));
            let mut k = 2;
            while p.exists() {
                p = out_dir.join(format!("{prefix}_{label}_{k}.wav"));
                k += 1;
            }
            p
        };
        println!(
            "Separando {} ({:.1}–{:.1} s, {:.0} s): {}…",
            src_id,
            start,
            end,
            end - start,
            args.stems.iter().map(|s| s.label()).collect::<Vec<_>>().join(", ")
        );

        // 1) tenta o Demucs (a não ser que o usuário peça o simples)
        let mut written: Vec<(Stem, PathBuf)> = Vec::new();
        let mut engine_used = "simples (DSP embutido, qualidade de rascunho)";
        if args.engine != Engine::Simple {
            let tmp = std::env::temp_dir().join(format!("appdj-separar-{}-{}", std::process::id(), self.unique_suffix()));
            std::fs::create_dir_all(&tmp)?;
            let input = tmp.join(format!("{prefix}.wav"));
            let ex = excerpt.resampled(44_100);
            write_wav(&input, &ex.left, &ex.right, 44_100)?;
            let model = std::env::var("APPDJ_DEMUCS_MODEL").ok().filter(|m| !m.is_empty()).unwrap_or_else(|| "htdemucs".into());
            println!("… rodando o Demucs ({model}); pode levar alguns minutos sem GPU");
            let res = separate::separate_demucs(&input, &tmp, &args.stems, &model);
            match res {
                Ok(files) => {
                    for (s, f) in files {
                        let dst = free_path(s.label());
                        std::fs::copy(&f, &dst).with_context(|| format!("não consegui copiar {}", f.display()))?;
                        written.push((s, dst));
                    }
                    engine_used = "Demucs";
                }
                Err(DemucsError::NotInstalled) if args.engine == Engine::Auto => {
                    println!("(Demucs não encontrado: usando o separador simples embutido. Para qualidade de verdade: pip install demucs)");
                }
                Err(DemucsError::NotInstalled) => {
                    let _ = std::fs::remove_dir_all(&tmp);
                    bail!("Demucs não encontrado. Instale com `pip install demucs` (ou defina APPDJ_DEMUCS) ou use 'metodo simples'");
                }
                Err(DemucsError::Failed(e)) => {
                    let _ = std::fs::remove_dir_all(&tmp);
                    bail!("o Demucs falhou: {e}");
                }
            }
            let _ = std::fs::remove_dir_all(&tmp);
        }
        // 2) separador simples
        if written.is_empty() {
            if args.stems == [Stem::Other] {
                bail!("o separador simples não separa 'outros' (só vocal, instrumental, bateria e baixo); instale o Demucs");
            }
            if args.stems.contains(&Stem::Other) {
                println!("(o separador simples não separa 'outros'; seguem os demais)");
            }
            for (s, data) in separate::separate_simple(&excerpt) {
                if args.stems.contains(&s) {
                    let dst = free_path(s.label());
                    write_wav(&dst, &data.left, &data.right, data.sample_rate)?;
                    written.push((s, dst));
                }
            }
        }
        // 3) cada stem entra na biblioteca (com análise de BPM/tom)
        let mut ids = Vec::new();
        for (s, path) in &written {
            let sid = self.import_file(path, Some(format!("{prefix}_{}", s.label())))?.0;
            if let Some(sample) = self.project.sample(&sid) {
                println!("{}", describe_sample(sample));
            }
            ids.push(sid);
        }
        self.copilot.record_outcome(Outcome::Other(format!(
            "the user separated stems from \"{src_id}\" ({start:.1}-{end:.1} s) with the {engine_used} engine; new library samples: {}",
            ids.join(", ")
        )));
        println!("\nSeparado com o motor {engine_used}. Arquivos em {}.", out_dir.display());
        if let Some(v) = ids.iter().find(|i| i.ends_with("_vocal")) {
            println!("Ex.: \"coloca o vocal {v} no drop, no tom da minha música\" (ou /preview depois de pedir).");
        }
        Ok(())
    }

    /// Sufixo para nomes temporários únicos.
    fn unique_suffix(&self) -> u128 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
    }

    fn remove_reference(&mut self, id: &str) -> Result<()> {
        if self.project.reference(id).is_none() {
            bail!("não há referência '{id}'");
        }
        let mut next = self.project.clone();
        next.references.retain(|r| r.id != id);
        self.commit(&format!("remover referência {id}"), next);
        println!("Referência '{id}' removida.");
        Ok(())
    }

    fn print_references(&self) {
        if self.project.references.is_empty() {
            println!("Nenhuma referência. Use /ref <áudio> [trecho] ou /voz <gravação> <tipo>.");
            return;
        }
        for r in &self.project.references {
            println!("{}", r.summary());
        }
    }

    /// `/comparar <ref> [de] [até] [faixa ID]`
    fn compare_cmd(&mut self, args: &[&str]) -> Result<()> {
        const USAGE: &str = "uso: /comparar <ref> [compasso_inicial] [compasso_final] [faixa ID]";
        let id = args.first().ok_or_else(|| anyhow!(USAGE))?;
        let r = self.project.reference(id).cloned().ok_or_else(|| anyhow!("não há referência '{id}' (veja /refs)"))?;
        let mut nums = Vec::new();
        let mut track = None;
        let mut it = args[1..].iter();
        while let Some(a) = it.next() {
            if *a == "faixa" || *a == "track" {
                track = Some(it.next().ok_or_else(|| anyhow!(USAGE))?.to_string());
            } else {
                nums.push(a.parse::<f64>().map_err(|_| anyhow!("'{a}' não é compasso. {USAGE}"))?);
            }
        }
        let from = nums.first().copied().unwrap_or(1.0).max(1.0);
        let start = self.project.bar_to_beat(from);
        // padrão: a mesma duração da referência, em tempo do projeto
        let end = match nums.get(1) {
            Some(b) => self.project.bar_to_beat(*b),
            None => start + (r.end_secs - r.start_secs) * self.project.bpm / 60.0,
        };
        if end <= start {
            bail!("o compasso final deve ser maior que o inicial");
        }
        let mut project = self.project.clone();
        if let Some(t) = &track {
            if project.track(t).is_none() {
                bail!("não há faixa '{t}'");
            }
            for tr in &mut project.tracks {
                tr.solo = tr.id == *t;
            }
        }
        announce_stretch(&self.bank, &project);
        let (l, rr) = render_range(&project, &self.bank, start, Some(end));
        let audio = AudioData { sample_rate: self.bank.sample_rate(), source_channels: 2, left: l, right: rr };
        let x = features::mono_segment(&audio, 0.0, None);
        if x.iter().all(|v| v.abs() < 1e-4) {
            bail!("o trecho renderizado está em silêncio");
        }
        let grid = Grid { bpm: self.project.bpm, beats_per_bar: self.project.beats_per_bar, steps_per_beat: 4 };
        let cand_drums = || {
            let onsets = features::detect_onsets(&x);
            let labels = features::classify_percussion(&onsets);
            features::transcribe_drums(&onsets, &labels, grid)
        };
        let cmp = match r.kind {
            // esboço: o alvo é o ritmo/as notas, não o timbre da boca
            ReferenceKind::Sketch => {
                let notes = r.notes.as_ref().and_then(|_| {
                    let times: Vec<f64> = features::detect_onsets(&x).iter().map(|o| o.time).collect();
                    features::transcribe_notes(&features::track_pitch(&x), &times, grid, None, Register::AsSung)
                });
                let drums = r.drums.as_ref().and_then(|_| cand_drums());
                compare_sketch(drums.as_ref(), r.drums.as_ref(), notes.as_ref(), r.notes.as_ref())
            }
            ReferenceKind::Reference => {
                let cand = features::profile_mono(&x);
                compare(&cand, &r.profile, None, None)
            }
        };
        let what = match &track {
            Some(t) => format!("faixa '{t}'"),
            None => "mix".to_string(),
        };
        let header = format!("{what}, compassos {}–{}, vs \"{}\"", trim_num(from), trim_num(self.project.beat_to_bar(end)), r.id);
        let report = cmp.report();
        println!("{header}: {report}");
        self.last_comparison = Some(format!("{header}: {report}"));
        println!("(esse resultado vai junto no seu próximo pedido à IA)");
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

/// "x...x..." em grupos de um compasso, para leitura.
fn group_steps(steps: &str, per_bar: usize) -> String {
    let chars: Vec<char> = steps.chars().collect();
    chars.chunks(per_bar.max(1)).map(|c| c.iter().collect::<String>()).collect::<Vec<_>>().join(" | ")
}

fn trim_num(x: f64) -> String {
    let s = format!("{x:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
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
