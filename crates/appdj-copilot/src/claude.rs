//! Copiloto usando a Messages API da Anthropic via HTTP (não existe SDK oficial para Rust).
//!
//! - O modelo responde chamando a ferramenta `propose_options`; validamos cada opção aplicando-a numa cópia
//!   do projeto. Se algo falhar, devolvemos os erros como `tool_result` com `is_error` e o modelo corrige
//!   (até `MAX_REPAIRS` vezes).
//! - A conversa é guardada só por anexação (append-only) e o conteúdo do assistente volta inalterado,
//!   como a API exige para preservar blocos de raciocínio.
//! - Recusas (`stop_reason = "refusal"`) são tratadas; o fallback do servidor (`fallbacks: "default"`) fica ativo.

use crate::context::{project_summary, system_prompt};
use crate::{Copilot, Outcome, Proposal, Reply, check_proposal};
use anyhow::{Context, Result, anyhow, bail};
use appdj_core::Project;
use serde_json::{Value, json};
use std::time::Duration;

pub const DEFAULT_MODEL: &str = "claude-opus-5-5";
const API_VERSION: &str = "2026-10-21";
const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";
const MAX_REPAIRS: usize = 2;
/// Quantas trocas usuário/copiloto manter antes de recomeçar a conversa (controla custo de tokens).
const MAX_EXCHANGES: usize = 12;

#[derive(Debug, Clone)]
pub struct ClaudeConfig {
    pub base_url: String,
    pub model: String,
    pub effort: String,
    pub max_tokens: u32,
    pub auth: Auth,
    /// Envia `fallbacks: "default"` (só existe na API direta da Anthropic).
    pub server_fallback: bool,
}

#[derive(Debug, Clone)]
pub enum Auth {
    ApiKey(String),
    Bearer(String),
}

impl ClaudeConfig {
    /// Lê `ANTHROPIC_API_KEY` (ou `ANTHROPIC_AUTH_TOKEN`), `ANTHROPIC_BASE_URL`, `APPDJ_MODEL`, `APPDJ_EFFORT`.
    pub fn from_env() -> Option<ClaudeConfig> {
        let auth = match (std::env::var("ANTHROPIC_API_KEY"), std::env::var("ANTHROPIC_AUTH_TOKEN")) {
            (Ok(k), _) if !k.trim().is_empty() => Auth::ApiKey(k.trim().to_string()),
            (_, Ok(t)) if !t.trim().is_empty() => Auth::Bearer(t.trim().to_string()),
            _ => return None,
        };
        let base_url = std::env::var("ANTHROPIC_BASE_URL").unwrap_or_else(|_| "https://api.anthropic.com".into());
        let server_fallback = base_url.contains("api.anthropic.com") && std::env::var("APPDJ_NO_FALLBACK").is_err();
        Some(ClaudeConfig {
            base_url,
            model: std::env::var("APPDJ_MODEL").unwrap_or_else(|_| DEFAULT_MODEL.into()),
            effort: std::env::var("APPDJ_EFFORT").unwrap_or_else(|_| "medium".into()),
            max_tokens: 16000,
            auth,
            server_fallback,
        })
    }
}

/// Camada de transporte (substituível nos testes).
pub trait Transport: Send {
    /// POST /v1/messages. Retorna (status HTTP, corpo JSON, retry-after em segundos se houver).
    fn post(&mut self, cfg: &ClaudeConfig, body: &Value) -> Result<(u16, Value, Option<u64>)>;
}

pub struct HttpTransport {
    agent: ureq::Agent,
}

impl Default for HttpTransport {
    fn default() -> Self {
        let config = ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(Duration::from_secs(600))).build();
        HttpTransport { agent: ureq::Agent::new_with_config(config) }
    }
}

impl Transport for HttpTransport {
    fn post(&mut self, cfg: &ClaudeConfig, body: &Value) -> Result<(u16, Value, Option<u64>)> {
        let url = format!("{}/v1/messages", cfg.base_url.trim_end_matches('/'));
        let mut req = self.agent.post(&url).header("anthropic-version", API_VERSION).header("content-type", "application/json");
        req = match &cfg.auth {
            Auth::ApiKey(k) => req.header("x-api-key", k),
            Auth::Bearer(t) => req.header("authorization", &format!("Bearer {t}")),
        };
        if cfg.server_fallback {
            req = req.header("anthropic-beta", FALLBACK_BETA);
        }
        let mut resp = req.send_json(body).context("falha de rede ao chamar a API da Anthropic")?;
        let status = resp.status().as_u16();
        let retry_after = resp.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok());
        let text = resp.body_mut().read_to_string().context("falha lendo resposta da API")?;
        let json: Value = serde_json::from_str(&text).unwrap_or_else(|_| json!({ "raw": text }));
        Ok((status, json, retry_after))
    }
}

pub struct ClaudeCopilot {
    cfg: ClaudeConfig,
    transport: Box<dyn Transport>,
    messages: Vec<Value>,
    /// tool_use pendente (precisa de tool_result no começo da próxima mensagem do usuário)
    pending_tool: Option<String>,
    pending_outcome: Option<Outcome>,
    exchanges: usize,
    /// Pausa entre novas tentativas (zerada nos testes).
    backoff: Duration,
}

fn propose_tool() -> Value {
    json!({
        "name": "propose_options",
        "description": "Present 2-4 alternative edits to the user. Each option is a self-contained list of AppDJ operations (see the system prompt for the operation reference) applied to the current project. The app validates every operation, lets the user preview each option, and applies the one they pick.",
        "input_schema": {
            "type": "object",
            "properties": {
                "message": {"type": "string", "description": "Optional one-line note to the user, in their language."},
                "options": {
                    "type": "array",
                    "minItems": 1,
                    "maxItems": 4,
                    "items": {
                        "type": "object",
                        "properties": {
                            "title": {"type": "string"},
                            "description": {"type": "string"},
                            "ops": {
                                "type": "array",
                                "items": {
                                    "type": "object",
                                    "description": "One operation object with an \"op\" field, e.g. {\"op\":\"add_track\",\"id\":\"bass\",\"kind\":\"synth\",\"preset\":\"acid_bass\"}",
                                    "properties": {"op": {"type": "string", "enum": [
                                        "set_tempo","set_key","add_track","remove_track","add_audio_clip","add_drum_pattern",
                                        "add_chords","add_notes","clear_range","set_mixer","add_effect","remove_effect",
                                        "automate","set_synth","set_drum_sample"
                                    ]}},
                                    "required": ["op"]
                                }
                            }
                        },
                        "required": ["title", "description", "ops"]
                    }
                }
            },
            "required": ["options"]
        }
    })
}

impl ClaudeCopilot {
    pub fn new(cfg: ClaudeConfig) -> Self {
        Self::with_transport(cfg, Box::new(HttpTransport::default()))
    }

    pub fn with_transport(cfg: ClaudeConfig, transport: Box<dyn Transport>) -> Self {
        ClaudeCopilot {
            cfg,
            transport,
            messages: Vec::new(),
            pending_tool: None,
            pending_outcome: None,
            exchanges: 0,
            backoff: Duration::from_secs(2),
        }
    }

    #[cfg(test)]
    fn no_backoff(mut self) -> Self {
        self.backoff = Duration::ZERO;
        self
    }

    fn request_body(&self) -> Value {
        let mut body = json!({
            "model": self.cfg.model,
            "max_tokens": self.cfg.max_tokens,
            "system": system_prompt(),
            "tools": [propose_tool()],
            "tool_choice": {"type": "auto"},
            "output_config": {"effort": self.cfg.effort},
            "cache_control": {"type": "ephemeral"},
            "messages": self.messages,
        });
        if self.cfg.server_fallback {
            body["fallbacks"] = json!("default");
        }
        body
    }

    /// Chama a API com novas tentativas para 429/5xx/529.
    fn call(&mut self) -> Result<Value> {
        let body = self.request_body();
        let mut attempt = 0;
        loop {
            let (status, json, retry_after) = self.transport.post(&self.cfg, &body)?;
            if status == 200 {
                return Ok(json);
            }
            let msg = json["error"]["message"].as_str().map(str::to_string).unwrap_or_else(|| json.to_string());
            let retryable = status == 429 || status == 529 || status >= 500;
            if retryable && attempt < 2 {
                attempt += 1;
                let wait = retry_after.map(Duration::from_secs).unwrap_or(self.backoff * attempt as u32);
                std::thread::sleep(wait.min(Duration::from_secs(30)));
                continue;
            }
            bail!(match status {
                401 => format!("autenticação recusada (401): confira ANTHROPIC_API_KEY. Detalhe: {msg}"),
                403 => format!("sem permissão (403): {msg}"),
                404 => format!("modelo ou endpoint não encontrado (404): {msg}"),
                429 => format!("limite de uso atingido (429): {msg}"),
                _ => format!("erro da API ({status}): {msg}"),
            });
        }
    }

    /// Guarda a resposta do assistente. Após um fallback no meio da resposta, a API pede que blocos de
    /// raciocínio e tool_use anteriores ao último bloco `fallback` não sejam reenviados.
    fn push_assistant(&mut self, content: &[Value]) {
        let last_fallback = content.iter().rposition(|b| b["type"] == "fallback");
        let kept: Vec<Value> = content
            .iter()
            .enumerate()
            .filter(|(i, b)| match last_fallback {
                Some(fb) if *i < fb => !matches!(b["type"].as_str(), Some("thinking" | "redacted_thinking" | "tool_use")),
                _ => true,
            })
            .map(|(_, b)| b.clone())
            .collect();
        self.messages.push(json!({"role": "assistant", "content": kept}));
    }

    fn outcome_text(o: &Outcome) -> String {
        match o {
            Outcome::Applied { index, title } => {
                format!("The user applied option {} (\"{title}\"). The project state below includes it.", index + 1)
            }
            Outcome::Rejected => "The user rejected all options.".into(),
            Outcome::Other(s) => format!("Since your last proposal: {s}"),
        }
    }
}

impl Copilot for ClaudeCopilot {
    fn name(&self) -> String {
        format!("Claude ({}, effort {})", self.cfg.model, self.cfg.effort)
    }

    fn record_outcome(&mut self, outcome: Outcome) {
        self.pending_outcome = Some(outcome);
    }

    fn reset(&mut self) {
        self.messages.clear();
        self.pending_tool = None;
        self.pending_outcome = None;
        self.exchanges = 0;
    }

    fn ask(&mut self, project: &Project, request: &str) -> Result<Reply> {
        if self.exchanges >= MAX_EXCHANGES {
            self.reset();
        }
        self.exchanges += 1;

        let mut content = Vec::new();
        let outcome = self.pending_outcome.take();
        if let Some(id) = self.pending_tool.take() {
            let text = outcome
                .as_ref()
                .map(Self::outcome_text)
                .unwrap_or_else(|| "Options were shown to the user; they have not picked one.".into());
            content.push(json!({"type": "tool_result", "tool_use_id": id, "content": text}));
        } else if let Some(o) = &outcome {
            content.push(json!({"type": "text", "text": Self::outcome_text(o)}));
        }
        content.push(json!({
            "type": "text",
            "text": format!("<project_state>\n{}</project_state>\n\n<request>\n{}\n</request>", project_summary(project), request)
        }));
        let snapshot_len = self.messages.len();
        self.messages.push(json!({"role": "user", "content": content}));

        let result = self.run_turn(project);
        if result.is_err() {
            // desfaz a mensagem para a conversa continuar consistente
            self.messages.truncate(snapshot_len);
            self.pending_tool = None;
        }
        result
    }
}

impl ClaudeCopilot {
    fn run_turn(&mut self, project: &Project) -> Result<Reply> {
        let mut repairs = 0;
        loop {
            let resp = self.call()?;
            let stop = resp["stop_reason"].as_str().unwrap_or("").to_string();
            let content = resp["content"].as_array().cloned().unwrap_or_default();

            if stop == "refusal" {
                // não guardamos a resposta recusada; `ask` devolve a conversa ao estado anterior
                let why = resp["stop_details"]["explanation"].as_str().unwrap_or("sem detalhes");
                bail!("o modelo recusou o pedido ({why}). Tente reformular.");
            }

            self.push_assistant(&content);
            let text: String =
                content.iter().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("\n");
            let tool = content.iter().find(|b| b["type"] == "tool_use" && b["name"] == "propose_options").cloned();

            if stop == "max_tokens" && tool.is_none() {
                bail!("a resposta foi cortada por limite de tokens; tente um pedido mais específico");
            }
            let Some(tool) = tool else {
                return Ok(Reply { message: text, proposals: vec![], dropped: vec![] });
            };
            let tool_id = tool["id"].as_str().ok_or_else(|| anyhow!("tool_use sem id"))?.to_string();
            let input = &tool["input"];
            let message = input["message"].as_str().map(str::to_string).filter(|s| !s.trim().is_empty());
            let raw_options = input["options"].as_array().cloned().unwrap_or_default();

            let mut proposals = Vec::new();
            let mut errors = Vec::new();
            for (i, raw) in raw_options.iter().enumerate() {
                let parsed: Result<Proposal, _> = serde_json::from_value(raw.clone());
                match parsed {
                    Err(e) => errors.push((i, raw["title"].as_str().unwrap_or("?").to_string(), format!("JSON inválido: {e}"))),
                    Ok(p) => match check_proposal(project, &p) {
                        Ok(()) => proposals.push(p),
                        Err(e) => errors.push((i, p.title.clone(), e)),
                    },
                }
            }

            if raw_options.is_empty() {
                errors.push((0, "-".into(), "nenhuma opção enviada".into()));
            }

            if errors.is_empty() || repairs >= MAX_REPAIRS {
                self.pending_tool = Some(tool_id);
                let dropped = errors.into_iter().map(|(i, t, e)| format!("opção {} \"{t}\": {e}", i + 1)).collect();
                let message = [Some(text), message].into_iter().flatten().filter(|s| !s.trim().is_empty()).collect::<Vec<_>>().join("\n");
                return Ok(Reply { message, proposals, dropped });
            }

            repairs += 1;
            let report: Vec<String> = errors.iter().map(|(i, t, e)| format!("Option {} (\"{t}\"): {e}", i + 1)).collect();
            self.messages.push(json!({
                "role": "user",
                "content": [{
                    "type": "tool_result",
                    "tool_use_id": tool_id,
                    "is_error": true,
                    "content": format!("Validation failed. Fix these and call propose_options again with ALL options (keep the valid ones unchanged):\n{}", report.join("\n"))
                }]
            }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    struct Scripted {
        responses: Vec<(u16, Value)>,
        seen: Arc<Mutex<Vec<Value>>>,
    }

    impl Transport for Scripted {
        fn post(&mut self, _cfg: &ClaudeConfig, body: &Value) -> Result<(u16, Value, Option<u64>)> {
            self.seen.lock().unwrap().push(body.clone());
            if self.responses.is_empty() {
                bail!("sem mais respostas roteirizadas");
            }
            let (s, v) = self.responses.remove(0);
            Ok((s, v, Some(0)))
        }
    }

    fn cfg() -> ClaudeConfig {
        ClaudeConfig {
            base_url: "https://api.anthropic.com".into(),
            model: DEFAULT_MODEL.into(),
            effort: "medium".into(),
            max_tokens: 16000,
            auth: Auth::ApiKey("test".into()),
            server_fallback: true,
        }
    }

    fn tool_response(id: &str, options: Value) -> Value {
        json!({
            "stop_reason": "tool_use",
            "content": [
                {"type": "thinking", "thinking": "", "signature": "sig"},
                {"type": "text", "text": "Aqui vão algumas ideias."},
                {"type": "tool_use", "id": id, "name": "propose_options", "input": {"options": options}}
            ]
        })
    }

    fn copilot(responses: Vec<(u16, Value)>) -> (ClaudeCopilot, Arc<Mutex<Vec<Value>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let c = ClaudeCopilot::with_transport(cfg(), Box::new(Scripted { responses, seen: seen.clone() })).no_backoff();
        (c, seen)
    }

    #[test]
    fn valid_options_come_back_and_request_is_well_formed() {
        let opts = json!([
            {"title": "House 4x4", "description": "Kick reto", "ops": [
                {"op":"add_track","id":"drums","kind":"drums"},
                {"op":"add_drum_pattern","track":"drums","bar":1,"bars":4,"steps":{"kick":"x...x...x...x..."}}]},
            {"title": "Breakbeat", "description": "Quebrado", "ops": [
                {"op":"add_track","id":"drums","kind":"drums"},
                {"op":"add_drum_pattern","track":"drums","bar":1,"bars":4,"steps":{"kick":"x.....x...x.....","snare":"....x.......x..."}}]}
        ]);
        let (mut c, seen) = copilot(vec![(200, tool_response("t1", opts))]);
        let reply = c.ask(&Project::new("x", 124.0), "faz uma bateria").unwrap();
        assert_eq!(reply.proposals.len(), 2);
        assert!(reply.dropped.is_empty());
        assert!(reply.message.contains("ideias"));

        let body = &seen.lock().unwrap()[0];
        assert_eq!(body["model"], DEFAULT_MODEL);
        assert_eq!(body["output_config"]["effort"], "medium");
        assert_eq!(body["fallbacks"], "default");
        assert_eq!(body["tool_choice"]["type"], "auto");
        assert!(body.get("thinking").is_none(), "Opus 5.5 rejeita thinking desligado; não enviamos o campo");
        assert!(body.get("temperature").is_none());
        let text = body["messages"][0]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("<project_state>") && text.contains("faz uma bateria"));
    }

    #[test]
    fn invalid_option_triggers_repair_round() {
        let bad = json!([{"title": "Ruim", "description": "", "ops": [{"op":"add_chords","track":"nao_existe","bar":1,"chords":["Am"]}]}]);
        let good = json!([{"title": "Boa", "description": "", "ops": [
            {"op":"add_track","id":"pad","kind":"synth","preset":"pad"},
            {"op":"add_chords","track":"pad","bar":1,"chords":["Am"]}]}]);
        let (mut c, seen) = copilot(vec![(200, tool_response("t1", bad)), (200, tool_response("t2", good))]);
        let reply = c.ask(&Project::new("x", 124.0), "acordes").unwrap();
        assert_eq!(reply.proposals.len(), 1);
        assert_eq!(reply.proposals[0].title, "Boa");

        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        let msgs = seen[1]["messages"].as_array().unwrap();
        // user, assistant (com thinking preservado), user(tool_result erro)
        assert_eq!(msgs.len(), 3);
        assert_eq!(msgs[1]["content"][0]["type"], "thinking");
        let tr = &msgs[2]["content"][0];
        assert_eq!(tr["type"], "tool_result");
        assert_eq!(tr["is_error"], true);
        assert!(tr["content"].as_str().unwrap().contains("nao_existe"));
    }

    #[test]
    fn next_turn_closes_tool_use_with_outcome() {
        let opts = json!([{"title": "A", "description": "", "ops": [{"op":"set_tempo","bpm":128}]}]);
        let (mut c, seen) = copilot(vec![
            (200, tool_response("t1", opts)),
            (200, json!({"stop_reason":"end_turn","content":[{"type":"text","text":"Beleza!"}]})),
        ]);
        let p = Project::new("x", 124.0);
        c.ask(&p, "mais rápido").unwrap();
        c.record_outcome(Outcome::Applied { index: 0, title: "A".into() });
        let reply = c.ask(&p, "valeu").unwrap();
        assert_eq!(reply.message, "Beleza!");
        assert!(reply.proposals.is_empty());
        let seen = seen.lock().unwrap();
        let last_user = &seen[1]["messages"][2];
        assert_eq!(last_user["content"][0]["type"], "tool_result");
        assert_eq!(last_user["content"][0]["tool_use_id"], "t1");
        assert!(last_user["content"][0]["content"].as_str().unwrap().contains("applied option 1"));
    }

    #[test]
    fn refusal_and_http_errors_are_reported() {
        let (mut c, _) = copilot(vec![(200, json!({"stop_reason":"refusal","stop_details":{"explanation":"x"},"content":[]}))]);
        let err = c.ask(&Project::default(), "oi").unwrap_err().to_string();
        assert!(err.contains("recusou"));
        assert!(c.messages.is_empty(), "conversa deve voltar ao estado anterior");

        let (mut c, seen) = copilot(vec![
            (529, json!({"error":{"message":"overloaded"}})),
            (200, json!({"stop_reason":"end_turn","content":[{"type":"text","text":"ok"}]})),
        ]);
        assert_eq!(c.ask(&Project::default(), "oi").unwrap().message, "ok");
        assert_eq!(seen.lock().unwrap().len(), 2, "deveria ter tentado de novo após 529");

        let (mut c, _) = copilot(vec![(401, json!({"error":{"message":"invalid x-api-key"}}))]);
        let err = c.ask(&Project::default(), "oi").unwrap_err().to_string();
        assert!(err.contains("ANTHROPIC_API_KEY"), "{err}");
    }

    #[test]
    fn mid_output_fallback_strips_pre_boundary_blocks() {
        let (mut c, _) = copilot(vec![]);
        c.push_assistant(&[
            json!({"type":"thinking","thinking":"","signature":"a"}),
            json!({"type":"text","text":"parcial"}),
            json!({"type":"fallback","from":{"model":"m1"},"to":{"model":"m2"}}),
            json!({"type":"thinking","thinking":"","signature":"b"}),
            json!({"type":"text","text":"final"}),
        ]);
        let kept = c.messages[0]["content"].as_array().unwrap();
        let types: Vec<&str> = kept.iter().map(|b| b["type"].as_str().unwrap()).collect();
        assert_eq!(types, vec!["text", "fallback", "thinking", "text"]);
    }
}
