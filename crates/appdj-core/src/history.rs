//! Desfazer/refazer por snapshots. O projeto é pequeno (o áudio fica em disco), então copiar é barato e à prova de erro.

use crate::model::Project;

#[derive(Debug, Default)]
pub struct History {
    undo: Vec<(String, Project)>,
    redo: Vec<(String, Project)>,
    limit: usize,
}

impl History {
    pub fn new(limit: usize) -> Self {
        History { undo: Vec::new(), redo: Vec::new(), limit: limit.max(1) }
    }

    /// Registra o estado anterior a uma mudança.
    pub fn record(&mut self, label: impl Into<String>, before: Project) {
        self.undo.push((label.into(), before));
        if self.undo.len() > self.limit {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// Desfaz: devolve o projeto anterior e guarda o atual para refazer.
    pub fn undo(&mut self, current: &Project) -> Option<(String, Project)> {
        let (label, prev) = self.undo.pop()?;
        self.redo.push((label.clone(), current.clone()));
        Some((label, prev))
    }

    pub fn redo(&mut self, current: &Project) -> Option<(String, Project)> {
        let (label, next) = self.redo.pop()?;
        self.undo.push((label.clone(), current.clone()));
        Some((label, next))
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_redo_cycle() {
        let mut h = History::new(10);
        let a = Project::new("a", 120.0);
        let mut b = a.clone();
        b.bpm = 130.0;
        h.record("tempo", a.clone());
        let (_, back) = h.undo(&b).unwrap();
        assert_eq!(back.bpm, 120.0);
        let (_, fwd) = h.redo(&back).unwrap();
        assert_eq!(fwd.bpm, 130.0);
        assert!(h.redo(&fwd).is_none());
    }
}
