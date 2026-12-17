//! Copiloto do AppDJ: transforma pedidos em linguagem natural em **opções** de edição.
//!
//! Fluxo (o "Cursor" da produção musical):
//! 1. o usuário descreve o que quer ("coloca um baixo acid no drop");
//! 2. o copiloto devolve 2–4 [`Proposal`]s, cada uma uma lista de `Op` já validada contra o projeto;
//! 3. o app deixa pré-escutar, aplicar (com desfazer) ou descartar;
//! 4. o resultado volta para o copiloto como contexto da próxima rodada.

pub mod claude;
pub mod context;
pub mod offline;

use appdj_core::{Op, Project, apply_all};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Proposal {
    pub title: String,
    pub description: String,
    pub ops: Vec<Op>,
}

#[derive(Debug, Clone, Default)]
pub struct Reply {
    /// Texto livre do copiloto (explicação, pergunta, aviso).
    pub message: String,
    /// Opções válidas para o projeto atual.
    pub proposals: Vec<Proposal>,
    /// Opções descartadas por erro, com o motivo (para transparência).
    pub dropped: Vec<String>,
}

/// O que o usuário fez com as opções da última rodada (vira contexto da próxima).
#[derive(Debug, Clone)]
pub enum Outcome {
    Applied {
        index: usize,
        title: String,
    },
    Rejected,
    /// Usuário editou manualmente ou desfez algo.
    Other(String),
}

pub trait Copilot {
    fn name(&self) -> String;
    fn ask(&mut self, project: &Project, request: &str) -> anyhow::Result<Reply>;
    fn record_outcome(&mut self, outcome: Outcome);
    /// Esquece a conversa.
    fn reset(&mut self);
}

/// Verifica se a opção aplica limpo no projeto. Retorna a mensagem de erro em formato útil para a IA corrigir.
pub fn check_proposal(project: &Project, p: &Proposal) -> Result<(), String> {
    if p.ops.is_empty() {
        return Err("a opção não tem operações".into());
    }
    apply_all(project, &p.ops).map(|_| ()).map_err(|(i, e)| {
        let op_json = serde_json::to_string(&p.ops[i]).unwrap_or_default();
        format!("operação #{i} ({op_json}) falhou: {e}")
    })
}

/// Escolhe um id de faixa livre a partir de uma base ("drums", "drums_2", ...).
pub fn free_track_id(project: &Project, base: &str) -> String {
    if project.track(base).is_none() {
        return base.to_string();
    }
    (2..).map(|n| format!("{base}_{n}")).find(|id| project.track(id).is_none()).expect("sempre há um id livre")
}
