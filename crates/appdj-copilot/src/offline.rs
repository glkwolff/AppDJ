//! Copiloto offline: sem rede e sem IA, gera opções a partir de modelos prontos por palavra-chave.
//! Serve para experimentar o fluxo (propor → ouvir → aplicar) sem chave de API e para testes.
//! É deliberadamente limitado; o copiloto de verdade é o `ClaudeCopilot`.

use crate::{Copilot, Outcome, Proposal, Reply, check_proposal, free_track_id};
use appdj_core::theory::{Key, Mode};
use appdj_core::{Op, Project};
use serde_json::json;

#[derive(Default)]
pub struct OfflineCopilot;

fn op(v: serde_json::Value) -> Op {
    serde_json::from_value(v).expect("modelo offline gera operações válidas")
}

fn progression(project: &Project) -> Vec<String> {
    let key = project
        .key
        .as_deref()
        .and_then(Key::parse)
        .or_else(|| project.library.iter().find_map(|s| s.analysis.as_ref()?.key.as_deref().and_then(Key::parse)))
        .unwrap_or(Key { tonic: 9, mode: Mode::Minor });
    let t = key.diatonic_triads();
    match key.mode {
        // i – VI – III – VII
        Mode::Minor => vec![t[0].clone(), t[5].clone(), t[2].clone(), t[6].clone()],
        // I – V – vi – IV
        Mode::Major => vec![t[0].clone(), t[4].clone(), t[5].clone(), t[3].clone()],
    }
}

fn song_bars(p: &Project) -> f64 {
    let bars = (p.end_beat() / p.beats_per_bar as f64).ceil();
    ((bars.max(8.0) / 4.0).ceil() * 4.0).min(256.0)
}

impl OfflineCopilot {
    fn drums(&self, p: &Project) -> Vec<Proposal> {
        let id = free_track_id(p, "drums");
        let bars = song_bars(p);
        let mk = |title: &str, desc: &str, style: &str, steps: serde_json::Value, swing: f32| Proposal {
            title: title.into(),
            description: desc.into(),
            ops: vec![
                op(json!({"op":"add_track","id":id,"kind":"drums","drum_style":style})),
                op(json!({"op":"add_drum_pattern","track":id,"bar":1,"bars":bars,"steps":steps,"swing":swing})),
            ],
        };
        vec![
            mk(
                "House 4x4",
                "Bumbo reto, palmas no 2 e 4, chimbal no contratempo.",
                "punchy",
                json!({"kick":"x...x...x...x...","clap":"....x.......x...","hat":"..x...x...x...x.","open_hat":"..............x."}),
                0.0,
            ),
            mk(
                "UK garage 2-step",
                "Bumbo quebrado com swing, caixa no 2 e 4.",
                "punchy",
                json!({"kick":"x.........x.....","snare":"....x.......x...","hat":"x.xxx.x.x.xxx.x.","rim":"......o.......o."}),
                0.18,
            ),
            mk(
                "Trap meio-tempo",
                "808 longo, caixa no 3, chimbal em semicolcheias.",
                "boomy",
                json!({"kick":"x.....x...x.....","clap":"........x.......","hat":"xxxxxxxxxxxxXxxx"}),
                0.0,
            ),
        ]
    }

    fn bass(&self, p: &Project) -> Vec<Proposal> {
        let id = free_track_id(p, "bass");
        let chords = progression(p);
        let reps = (song_bars(p) / 4.0).max(1.0) as u32;
        let mk = |title: &str, desc: &str, preset: &str, style: &str, extra: Vec<Op>| {
            let mut ops = vec![
                op(json!({"op":"add_track","id":id,"kind":"synth","preset":preset})),
                op(json!({"op":"add_chords","track":id,"bar":1,"chords":chords,"style":style,"repeat":reps})),
            ];
            ops.extend(extra);
            Proposal { title: title.into(), description: desc.into(), ops }
        };
        vec![
            mk("Sub no contratempo", "Baixo limpo e grave entre os bumbos, estilo house.", "sub_bass", "bass_offbeat", vec![]),
            mk(
                "Acid rolante",
                "303 ressonante em colcheias, com sidechain.",
                "acid_bass",
                "bass_eighths",
                vec![op(json!({"op":"add_effect","track":id,"effect":{"type":"sidechain","amount":0.5}}))],
            ),
            mk("Reese sustentado", "Baixo largo e escuro segurando a harmonia.", "reese_bass", "bass_root", vec![]),
        ]
    }

    fn chords(&self, p: &Project) -> Vec<Proposal> {
        let chords = progression(p);
        let reps = (song_bars(p) / 4.0).max(1.0) as u32;
        let mk = |title: &str, desc: &str, base: &str, preset: &str, style: &str, fx: serde_json::Value| {
            let id = free_track_id(p, base);
            Proposal {
                title: title.into(),
                description: desc.into(),
                ops: vec![
                    op(json!({"op":"add_track","id":id,"kind":"synth","preset":preset})),
                    op(json!({"op":"add_chords","track":id,"bar":1,"chords":chords,"style":style,"repeat":reps})),
                    op(json!({"op":"add_effect","track":id,"effect":fx})),
                ],
            }
        };
        vec![
            mk(
                "Pad de fundo",
                "Acordes longos e largos com reverb.",
                "pad",
                "pad",
                "sustain",
                json!({"type":"reverb","size":0.8,"damping":0.4,"mix":0.3}),
            ),
            mk(
                "Stabs de house",
                "Acordes curtos no contratempo.",
                "stabs",
                "stab",
                "stab",
                json!({"type":"delay","time_beats":0.75,"feedback":0.3,"mix":0.2}),
            ),
            mk(
                "Arpejo pluck",
                "Arpejo em semicolcheias com delay.",
                "arp",
                "pluck",
                "arp",
                json!({"type":"delay","time_beats":0.75,"feedback":0.45,"mix":0.3}),
            ),
        ]
    }

    fn transition(&self, p: &Project) -> Option<Vec<Proposal>> {
        let songs: Vec<_> = p.library.iter().filter(|s| s.analysis.as_ref().and_then(|a| a.bpm).is_some()).take(2).collect();
        if songs.len() < 2 {
            return None;
        }
        let (a, b) = (&songs[0].id, &songs[1].id);
        let (da, db) = (free_track_id(p, "deck_a"), free_track_id(p, "deck_b"));
        let base = vec![
            op(json!({"op":"add_track","id":da,"kind":"audio"})),
            op(json!({"op":"add_track","id":db,"kind":"audio"})),
            op(json!({"op":"add_audio_clip","track":da,"sample":a,"bar":1,"length_bars":64})),
        ];
        let mut quick = base.clone();
        quick.extend([
            op(json!({"op":"add_audio_clip","track":db,"sample":b,"bar":49,"length_bars":64})),
            op(json!({"op":"automate","track":db,"param":"filter","points":[{"bar":49,"value":0.7},{"bar":57,"value":0.0}]})),
            op(json!({"op":"automate","track":da,"param":"filter","points":[{"bar":57,"value":0.0},{"bar":65,"value":-0.9}]})),
        ]);
        let mut swap = base;
        swap.extend([
            op(json!({"op":"add_audio_clip","track":db,"sample":b,"bar":33,"length_bars":64})),
            op(json!({"op":"automate","track":db,"param":"low_db","points":[{"bar":33,"value":-40},{"bar":48.9,"value":-40},{"bar":49,"value":0}]})),
            op(json!({"op":"automate","track":da,"param":"low_db","points":[{"bar":48.9,"value":0},{"bar":49,"value":-40}]})),
            op(json!({"op":"automate","track":da,"param":"gain_db","points":[{"bar":57,"value":0},{"bar":65,"value":-60}]})),
        ]);
        Some(vec![
            Proposal {
                title: "Troca rápida com filtro".into(),
                description: "16 compassos: a nova entra filtrada no agudo e a antiga sai fechando o grave.".into(),
                ops: quick,
            },
            Proposal {
                title: "Troca de graves em 32".into(),
                description: "A nova entra sem grave; no compasso 49 os graves trocam de música.".into(),
                ops: swap,
            },
        ])
    }
}

impl Copilot for OfflineCopilot {
    fn name(&self) -> String {
        "offline (modelos prontos, sem IA)".into()
    }

    fn ask(&mut self, project: &Project, request: &str) -> anyhow::Result<Reply> {
        let r = request.to_lowercase();
        let has = |words: &[&str]| words.iter().any(|w| r.contains(w));
        let proposals = if has(&["transi", "mixa", "mix ", "emend", "blend"]) {
            match self.transition(project) {
                Some(p) => p,
                None => {
                    return Ok(Reply {
                        message: "Para propor uma transição preciso de pelo menos duas músicas analisadas na biblioteca (/import).".into(),
                        ..Default::default()
                    });
                }
            }
        } else if has(&["bateria", "batida", "drum", "beat", "kick", "bumbo"]) {
            self.drums(project)
        } else if has(&["baixo", "bass", "grave", "808"]) {
            self.bass(project)
        } else if has(&["acorde", "chord", "pad", "harmonia", "teclado", "piano", "arp"]) {
            self.chords(project)
        } else {
            return Ok(Reply {
                message: "Modo offline: entendo pedidos de bateria, baixo, acordes/pad e transição entre duas músicas. \
                          Para conversar de verdade, defina ANTHROPIC_API_KEY e reinicie."
                    .into(),
                ..Default::default()
            });
        };
        let mut reply = Reply { message: String::new(), proposals: Vec::new(), dropped: Vec::new() };
        for p in proposals {
            match check_proposal(project, &p) {
                Ok(()) => reply.proposals.push(p),
                Err(e) => reply.dropped.push(format!("\"{}\": {e}", p.title)),
            }
        }
        Ok(reply)
    }

    fn record_outcome(&mut self, _outcome: Outcome) {}
    fn reset(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use appdj_core::model::{Analysis, Sample};

    fn song(id: &str, bpm: f64) -> Sample {
        Sample {
            id: id.into(),
            name: id.into(),
            path: format!("{id}.wav"),
            duration_secs: 300.0,
            sample_rate: 44100,
            channels: 2,
            analysis: Some(Analysis {
                bpm: Some(bpm),
                bpm_confidence: 0.9,
                first_beat_secs: 0.1,
                key: Some("A minor".into()),
                camelot: Some("8A".into()),
                key_confidence: 0.7,
                peak_db: -0.5,
                rms_db: -9.0,
                energy_per_bar: vec![],
            }),
        }
    }

    #[test]
    fn every_template_is_valid() {
        let mut p = Project::new("x", 126.0);
        p.library.push(song("a", 126.0));
        p.library.push(song("b", 124.0));
        let mut c = OfflineCopilot;
        for req in ["faz uma bateria", "coloca um baixo", "quero acordes", "faz uma transição entre as músicas"] {
            let r = c.ask(&p, req).unwrap();
            assert!(r.dropped.is_empty(), "{req}: {:?}", r.dropped);
            assert!(r.proposals.len() >= 2, "{req}");
        }
        assert!(c.ask(&p, "conta uma piada").unwrap().proposals.is_empty());
    }

    #[test]
    fn avoids_track_id_collisions() {
        let mut p = Project::new("x", 126.0);
        let mut c = OfflineCopilot;
        let first = c.ask(&p, "bateria").unwrap();
        p = appdj_core::apply_all(&p, &first.proposals[0].ops).unwrap();
        let second = c.ask(&p, "bateria").unwrap();
        assert!(second.dropped.is_empty());
        let next = appdj_core::apply_all(&p, &second.proposals[0].ops).unwrap();
        assert!(next.track("drums_2").is_some());
    }
}
