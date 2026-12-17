//! Renderizador: transforma um `Project` em áudio estéreo, bloco a bloco.
//! O mesmo código serve para exportar (offline) e para tocar em tempo real.

use crate::audio::{AudioData, SampleBank};
use crate::dsp::db_to_gain;
use crate::effects::{self, BlockCtx, DjFilter, Eq3, Limiter, Processor};
use crate::instruments::{Drums, Instrument as Voice, Sampler, Synth};
use appdj_core::model::*;
use std::sync::Arc;

const BLOCK: usize = 256;

#[derive(Clone, Copy, Debug)]
struct Event {
    time: u64,
    on: bool,
    pitch: u8,
    velocity: f32,
}

struct AudioClipState {
    start: u64,
    end: u64,
    data: Option<Arc<AudioData>>,
    offset_frames: f64,
    rate: f64,
    gain: f32,
    fade_in: f64,
    fade_out: f64,
}

enum Source {
    Audio(Vec<AudioClipState>),
    Inst { inst: Box<dyn Voice>, events: Vec<Event>, next: usize, retrigger_on_seek: bool },
}

struct TrackState {
    source: Source,
    effects: Vec<Box<dyn Processor>>,
    low_eq: Option<Eq3>,
    dj: DjFilter,
    gain_db: f32,
    pan: f32,
    audible: bool,
    automation: Vec<AutomationLane>,
    last_gain: (f32, f32),
}

pub struct Renderer {
    sr: u32,
    spb: f64,
    pos: u64,
    end: u64,
    tracks: Vec<TrackState>,
    master_fx: Vec<Box<dyn Processor>>,
    master_gain_db: f32,
    master_auto: Vec<AutomationLane>,
    master_last: f32,
    limiter: Limiter,
    buf_l: Vec<f32>,
    buf_r: Vec<f32>,
}

impl Renderer {
    /// Monta o renderizador. Samples que não estiverem no `bank` ficam em silêncio.
    pub fn new(project: &Project, bank: &SampleBank) -> Renderer {
        let sr = bank.sample_rate().max(8000);
        let srf = sr as f32;
        let spb = sr as f64 * 60.0 / project.bpm;
        let any_solo = project.tracks.iter().any(|t| t.solo);
        let to_samples = |beat: f64| (beat * spb).round().max(0.0) as u64;

        let mut tracks = Vec::new();
        for t in &project.tracks {
            let source = match &t.instrument {
                Instrument::Audio => {
                    let clips = t
                        .clips
                        .iter()
                        .filter_map(|c| match &c.content {
                            ClipContent::Audio {
                                sample,
                                offset_secs,
                                rate,
                                keep_pitch,
                                semitones,
                                gain_db,
                                fade_in_beats,
                                fade_out_beats,
                            } => {
                                // Lê a versão processada (esticada e/ou transposta): o ponto `t` do
                                // original fica em `t / taxa_processada` nela. O que sobra da taxa
                                // (modo toca-discos) é aplicado na leitura.
                                let (proc_rate, semis, read_rate) = crate::audio::clip_processing(*rate, *keep_pitch, *semitones);
                                let data = bank.get_processed(sample, proc_rate, semis);
                                let offset_frames = offset_secs * sr as f64 / proc_rate;
                                Some(AudioClipState {
                                    start: to_samples(c.start_beat),
                                    end: to_samples(c.start_beat + c.length_beats),
                                    data,
                                    offset_frames,
                                    rate: read_rate,
                                    gain: db_to_gain(*gain_db),
                                    fade_in: fade_in_beats * spb,
                                    fade_out: fade_out_beats * spb,
                                })
                            }
                            ClipContent::Notes { .. } => None,
                        })
                        .collect();
                    Source::Audio(clips)
                }
                other => {
                    let (inst, retrigger): (Box<dyn Voice>, bool) = match other {
                        Instrument::Drums { style, samples } => (Box::new(Drums::new(srf, *style, samples, bank)), false),
                        Instrument::Synth { params } => (Box::new(Synth::new(srf, params.clone())), true),
                        Instrument::Sampler { sample, root_note } => (Box::new(Sampler::new(srf, bank.get(sample), *root_note)), false),
                        Instrument::Audio => unreachable!(),
                    };
                    let mut events = Vec::new();
                    for c in &t.clips {
                        let ClipContent::Notes { notes } = &c.content else { continue };
                        for n in notes {
                            if n.start >= c.length_beats {
                                continue;
                            }
                            let s = c.start_beat + n.start;
                            let e = c.start_beat + (n.start + n.length).min(c.length_beats);
                            let (ts, te) = (to_samples(s), to_samples(e).max(to_samples(s) + 1));
                            events.push(Event { time: ts, on: true, pitch: n.pitch, velocity: n.velocity });
                            events.push(Event { time: te, on: false, pitch: n.pitch, velocity: 0.0 });
                        }
                    }
                    // note-off antes de note-on no mesmo instante (permite redisparar a mesma nota)
                    events.sort_by_key(|e| (e.time, e.on));
                    Source::Inst { inst, events, next: 0, retrigger_on_seek: retrigger }
                }
            };
            let low_eq = t.automation.iter().any(|l| l.param == AutoParam::LowDb).then(|| Eq3::new(srf, 0.0, 0.0, 0.0));
            tracks.push(TrackState {
                source,
                effects: t.effects.iter().map(|e| effects::build(e, srf, spb)).collect(),
                low_eq,
                dj: DjFilter::new(srf),
                gain_db: t.gain_db,
                pan: t.pan,
                audible: !t.mute && (!any_solo || t.solo),
                automation: t.automation.clone(),
                last_gain: (-1.0, -1.0),
            });
        }

        Renderer {
            sr,
            spb,
            pos: 0,
            end: to_samples(project.end_beat()),
            tracks,
            master_fx: project.master.effects.iter().map(|e| effects::build(e, srf, spb)).collect(),
            master_gain_db: project.master.gain_db,
            master_auto: project.master.automation.clone(),
            master_last: -1.0,
            limiter: Limiter::new(srf),
            buf_l: vec![0.0; BLOCK],
            buf_r: vec![0.0; BLOCK],
        }
    }

    pub fn sample_rate(&self) -> u32 {
        self.sr
    }

    /// Fim do conteúdo (em amostras), sem cauda de reverb.
    pub fn end_sample(&self) -> u64 {
        self.end
    }

    pub fn position_beats(&self) -> f64 {
        self.pos as f64 / self.spb
    }

    pub fn beats_to_samples(&self, beats: f64) -> u64 {
        (beats * self.spb).round().max(0.0) as u64
    }

    /// Pula para um beat. Notas de synth que já estavam soando nesse ponto são redisparadas.
    pub fn seek(&mut self, beat: f64) {
        self.pos = self.beats_to_samples(beat);
        for t in &mut self.tracks {
            for fx in &mut t.effects {
                fx.reset();
            }
            if let Source::Inst { inst, events, next, retrigger_on_seek } = &mut t.source {
                inst.all_notes_off();
                *next = events.partition_point(|e| e.time < self.pos);
                if *retrigger_on_seek {
                    // notas com note-on antes de pos e note-off depois
                    let mut sounding: Vec<(u8, f32)> = Vec::new();
                    for e in &events[..*next] {
                        if e.on {
                            sounding.push((e.pitch, e.velocity));
                        } else if let Some(i) = sounding.iter().position(|(p, _)| *p == e.pitch) {
                            sounding.remove(i);
                        }
                    }
                    for (p, v) in sounding {
                        inst.note_on(p, v);
                    }
                }
            }
        }
        for fx in &mut self.master_fx {
            fx.reset();
        }
    }

    /// Renderiza `out_l.len()` amostras (sobrescreve os buffers).
    pub fn render(&mut self, out_l: &mut [f32], out_r: &mut [f32]) {
        debug_assert_eq!(out_l.len(), out_r.len());
        let mut done = 0;
        while done < out_l.len() {
            let n = BLOCK.min(out_l.len() - done);
            self.render_block(&mut out_l[done..done + n], &mut out_r[done..done + n]);
            done += n;
        }
    }

    fn render_block(&mut self, out_l: &mut [f32], out_r: &mut [f32]) {
        let n = out_l.len();
        out_l.fill(0.0);
        out_r.fill(0.0);
        let beat = self.pos as f64 / self.spb;
        let ctx = BlockCtx { sr: self.sr as f32, beat, samples_per_beat: self.spb };
        let pos = self.pos;

        for t in &mut self.tracks {
            let bl = &mut self.buf_l[..n];
            let br = &mut self.buf_r[..n];
            bl.fill(0.0);
            br.fill(0.0);
            match &mut t.source {
                Source::Audio(clips) => {
                    for c in clips.iter() {
                        render_audio_clip(c, pos, bl, br);
                    }
                }
                Source::Inst { inst, events, next, .. } => {
                    // divide o bloco nos instantes dos eventos (precisão de amostra)
                    let mut cursor = 0usize;
                    while *next < events.len() && events[*next].time < pos + n as u64 {
                        let ev = events[*next];
                        let at = (ev.time.saturating_sub(pos)) as usize;
                        if at > cursor {
                            inst.render(&mut bl[cursor..at], &mut br[cursor..at]);
                            cursor = at;
                        }
                        if ev.on {
                            inst.note_on(ev.pitch, ev.velocity);
                        } else {
                            inst.note_off(ev.pitch);
                        }
                        *next += 1;
                    }
                    if cursor < n {
                        inst.render(&mut bl[cursor..], &mut br[cursor..]);
                    }
                }
            }
            if !t.audible {
                continue;
            }
            for fx in &mut t.effects {
                fx.process(bl, br, &ctx);
            }
            let mut gain_db = t.gain_db;
            let mut pan = t.pan;
            let mut filter = 0.0;
            for lane in &t.automation {
                let Some(v) = lane.value_at(beat) else { continue };
                match lane.param {
                    AutoParam::GainDb => gain_db += v,
                    AutoParam::Pan => pan = v,
                    AutoParam::Filter => filter = v,
                    AutoParam::LowDb => {
                        if let Some(eq) = &mut t.low_eq {
                            eq.set_low(v);
                        }
                    }
                }
            }
            if let Some(eq) = &mut t.low_eq {
                eq.process(bl, br, &ctx);
            }
            t.dj.process(bl, br, filter);
            let g = db_to_gain(gain_db);
            let p = pan.clamp(-1.0, 1.0);
            let target = (g * (1.0 - p).min(1.0), g * (1.0 + p).min(1.0));
            let start = if t.last_gain.0 < 0.0 { target } else { t.last_gain };
            for i in 0..n {
                let k = (i + 1) as f32 / n as f32;
                out_l[i] += bl[i] * (start.0 + (target.0 - start.0) * k);
                out_r[i] += br[i] * (start.1 + (target.1 - start.1) * k);
            }
            t.last_gain = target;
        }

        for fx in &mut self.master_fx {
            fx.process(out_l, out_r, &ctx);
        }
        let mut mdb = self.master_gain_db;
        for lane in &self.master_auto {
            if let (AutoParam::GainDb, Some(v)) = (lane.param, lane.value_at(beat)) {
                mdb += v;
            }
        }
        let mg = db_to_gain(mdb);
        let start = if self.master_last < 0.0 { mg } else { self.master_last };
        for i in 0..n {
            let g = start + (mg - start) * (i + 1) as f32 / n as f32;
            out_l[i] *= g;
            out_r[i] *= g;
        }
        self.master_last = mg;
        self.limiter.process(out_l, out_r);
        self.pos += n as u64;
    }
}

fn render_audio_clip(c: &AudioClipState, pos: u64, l: &mut [f32], r: &mut [f32]) {
    let n = l.len() as u64;
    if c.end <= pos || c.start >= pos + n {
        return;
    }
    let Some(data) = &c.data else { return };
    const EDGE: f64 = 64.0; // micro-fade anti-estalo
    for i in 0..l.len() {
        let t = pos + i as u64;
        if t < c.start || t >= c.end {
            continue;
        }
        let local = (t - c.start) as f64;
        let remaining = (c.end - t) as f64;
        let src = c.offset_frames + local * c.rate;
        if src >= data.frames() as f64 {
            break;
        }
        let mut g = c.gain;
        g *= (local / c.fade_in.max(EDGE)).min(1.0) as f32;
        g *= (remaining / c.fade_out.max(EDGE)).min(1.0) as f32;
        l[i] += crate::dsp::hermite(&data.left, src) * g;
        r[i] += crate::dsp::hermite(&data.right, src) * g;
    }
}

/// Renderiza um trecho do projeto (em beats). `end_beat = None` vai até o fim + 2 s de cauda.
pub fn render_range(project: &Project, bank: &SampleBank, start_beat: f64, end_beat: Option<f64>) -> (Vec<f32>, Vec<f32>) {
    let mut r = Renderer::new(project, bank);
    r.seek(start_beat);
    let start = r.beats_to_samples(start_beat);
    let end = match end_beat {
        Some(b) => r.beats_to_samples(b),
        None => r.end_sample() + 2 * r.sample_rate() as u64,
    };
    let len = end.saturating_sub(start) as usize;
    let mut l = vec![0.0; len];
    let mut rr = vec![0.0; len];
    r.render(&mut l, &mut rr);
    (l, rr)
}

#[cfg(test)]
mod tests {
    use super::*;
    use appdj_core::ops::{Op, apply_all};

    fn ops(json: &str) -> Vec<Op> {
        serde_json::from_str(json).unwrap()
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
    }

    #[test]
    fn renders_drums_and_synth_with_correct_length() {
        let p = apply_all(
            &Project::new("t", 120.0),
            &ops(r#"[
                {"op":"add_track","id":"d","kind":"drums"},
                {"op":"add_drum_pattern","track":"d","bar":1,"bars":2,"steps":{"kick":"x...x...x...x..."}},
                {"op":"add_track","id":"p","kind":"synth","preset":"pad"},
                {"op":"add_chords","track":"p","bar":1,"chords":["Am","F"]}
            ]"#),
        )
        .unwrap();
        let bank = SampleBank::new(22050);
        let (l, r) = render_range(&p, &bank, 0.0, Some(8.0));
        // 8 beats a 120 BPM = 4 s
        assert_eq!(l.len(), 4 * 22050);
        assert!(rms(&l) > 0.02 && rms(&r) > 0.02);
        assert!(l.iter().all(|x| x.abs() <= 1.0));
        // o kick cai no beat: energia logo após o beat 1 maior que no meio do beat
        let spb = 11025usize;
        let on = rms(&l[spb..spb + 500]);
        let off = rms(&l[spb + 6000..spb + 6500]);
        assert!(on > off, "on {on} off {off}");
    }

    #[test]
    fn mute_and_solo() {
        let base = apply_all(
            &Project::new("t", 120.0),
            &ops(r#"[
                {"op":"add_track","id":"d","kind":"drums"},
                {"op":"add_drum_pattern","track":"d","bar":1,"bars":1,"steps":{"kick":"x...x...x...x..."}},
                {"op":"add_track","id":"s","kind":"synth","preset":"lead"},
                {"op":"add_notes","track":"s","bar":1,"length_bars":1,"notes":[{"beat":0,"pitch":"A4","length":4}]}
            ]"#),
        )
        .unwrap();
        let bank = SampleBank::new(22050);
        let muted =
            apply_all(&base, &ops(r#"[{"op":"set_mixer","track":"d","mute":true},{"op":"set_mixer","track":"s","mute":true}]"#)).unwrap();
        let (l, _) = render_range(&muted, &bank, 0.0, Some(4.0));
        assert!(rms(&l) < 1e-6);
        let solo = apply_all(&base, &ops(r#"[{"op":"set_mixer","track":"s","solo":true}]"#)).unwrap();
        let (ls, _) = render_range(&solo, &bank, 0.0, Some(4.0));
        let (lb, _) = render_range(&base, &bank, 0.0, Some(4.0));
        assert!(rms(&ls) > 0.0 && rms(&ls) < rms(&lb));
    }

    /// Sample a 100 BPM: 440 Hz nos primeiros 4 s, 660 Hz depois. Projeto a 125 BPM => taxa 1,25.
    fn two_tone_project(keep_pitch: bool) -> (Project, SampleBank) {
        two_tone_project_transposed(keep_pitch, 0.0)
    }

    fn two_tone_project_transposed(keep_pitch: bool, semitones: f64) -> (Project, SampleBank) {
        let sr = 22050u32;
        let mut p = Project::new("t", 125.0);
        p.library.push(Sample {
            id: "tt".into(),
            name: "tt".into(),
            path: "-".into(),
            duration_secs: 8.0,
            sample_rate: sr,
            channels: 1,
            analysis: Some(Analysis {
                bpm: Some(100.0),
                bpm_confidence: 1.0,
                first_beat_secs: 0.0,
                key: None,
                camelot: None,
                key_confidence: 0.0,
                peak_db: 0.0,
                rms_db: -3.0,
                energy_per_bar: vec![],
            }),
        });
        let json = format!(
            r#"[
                {{"op":"add_track","id":"a","kind":"audio"}},
                {{"op":"add_audio_clip","track":"a","sample":"tt","bar":1,"keep_pitch":{keep_pitch},"semitones":{semitones}}},
                {{"op":"clear_range","track":"a","from_bar":1,"to_bar":2}}
            ]"#
        );
        let p = apply_all(&p, &ops(&json)).unwrap();
        let mut bank = SampleBank::new(sr);
        let x: Vec<f32> = (0..sr * 8)
            .map(|i| {
                let t = i as f32 / sr as f32;
                let f = if t < 4.0 { 440.0 } else { 660.0 };
                (2.0 * std::f32::consts::PI * f * t).sin() * 0.5
            })
            .collect();
        bank.insert("tt", &AudioData { sample_rate: sr, source_channels: 1, left: x.clone(), right: x });
        (p, bank)
    }

    #[test]
    fn synced_clip_keeps_pitch_and_timeline_after_split() {
        use crate::test_util::dominant_hz;
        let (p, bank) = two_tone_project(true);
        // o compasso 1 foi apagado; o resto do clip começa no beat 4 lendo a partir de 2,4 s do original
        let ClipContent::Audio { offset_secs, rate, .. } = &p.tracks[0].clips[0].content else { panic!() };
        assert!((rate - 1.25).abs() < 1e-9 && (offset_secs - 2.4).abs() < 1e-9);
        let (l, _) = render_range(&p, &bank, 0.0, Some(16.0));
        let at = |a: f32, b: f32| dominant_hz(&l[(a * 22050.0) as usize..(b * 22050.0) as usize], 22050);
        assert!(rms(&l[..22050]) < 1e-4, "compasso apagado deveria estar em silêncio");
        // a troca 440→660 está em 4 s do original = 3,2 s no projeto (4 / 1,25)
        let before = at(2.1, 3.0);
        let after = at(3.4, 4.3);
        assert!((before - 440.0).abs() < 3.0, "antes da troca: {before} Hz");
        assert!((after - 660.0).abs() < 4.0, "depois da troca: {after} Hz");
    }

    #[test]
    fn transposed_clip_changes_key_but_not_timeline() {
        use crate::test_util::dominant_hz;
        // −5 semitons: 440 → 329,6 Hz e 660 → 494,4 Hz; a troca continua em 3,2 s
        let (p, bank) = two_tone_project_transposed(true, -5.0);
        assert_eq!(bank.pending_stretches(&p), 1);
        let (l, _) = render_range(&p, &bank, 0.0, Some(16.0));
        assert_eq!(bank.pending_stretches(&p), 0, "a versão processada deveria estar no cache");
        let at = |a: f32, b: f32| dominant_hz(&l[(a * 22050.0) as usize..(b * 22050.0) as usize], 22050);
        let (before, after) = (at(2.1, 3.0), at(3.4, 4.3));
        assert!((before - 329.6).abs() < 3.0, "antes da troca: {before} Hz");
        assert!((after - 494.4).abs() < 4.0, "depois da troca: {after} Hz");
        // no modo toca-discos a transposição soma com a mudança de altura da taxa: 440 × 1,25 × 2^(−5/12)
        let (p, bank) = two_tone_project_transposed(false, -5.0);
        let (l, _) = render_range(&p, &bank, 0.0, Some(16.0));
        let hz = dominant_hz(&l[(2.1 * 22050.0) as usize..(3.0 * 22050.0) as usize], 22050);
        assert!((hz - 412.0).abs() < 4.0, "toca-discos + transposição: {hz} Hz");
    }

    #[test]
    fn turntable_mode_shifts_pitch_with_rate() {
        use crate::test_util::dominant_hz;
        let (p, bank) = two_tone_project(false);
        let (l, _) = render_range(&p, &bank, 0.0, Some(16.0));
        let hz = dominant_hz(&l[(2.1 * 22050.0) as usize..(3.0 * 22050.0) as usize], 22050);
        assert!((hz - 550.0).abs() < 3.0, "modo toca-discos: {hz} Hz (esperado 440 × 1,25)");
    }

    #[test]
    fn audio_clip_plays_with_rate_and_gain_automation() {
        let sr = 22050u32;
        let mut p = Project::new("t", 120.0);
        p.library.push(Sample {
            id: "tone".into(),
            name: "tone".into(),
            path: "-".into(),
            duration_secs: 4.0,
            sample_rate: sr,
            channels: 1,
            analysis: Some(Analysis {
                bpm: Some(60.0),
                bpm_confidence: 1.0,
                first_beat_secs: 0.0,
                key: None,
                camelot: None,
                key_confidence: 0.0,
                peak_db: 0.0,
                rms_db: -3.0,
                energy_per_bar: vec![],
            }),
        });
        let p = apply_all(
            &p,
            &ops(r#"[
                {"op":"add_track","id":"a","kind":"audio"},
                {"op":"add_audio_clip","track":"a","sample":"tone","bar":1},
                {"op":"automate","track":"a","param":"gain_db","points":[{"bar":1,"value":0},{"bar":2,"value":-60}]}
            ]"#),
        )
        .unwrap();
        // sample a 60 BPM tocado a 120 BPM => taxa 2, 4 s viram 2 s = 4 beats
        assert_eq!(p.tracks[0].clips[0].length_beats, 4.0);
        let mut bank = SampleBank::new(sr);
        let tone: Vec<f32> = (0..sr * 4).map(|i| (i as f32 * 0.1).sin() * 0.5).collect();
        bank.insert("tone", &AudioData { sample_rate: sr, source_channels: 1, left: tone.clone(), right: tone });
        let (l, _) = render_range(&p, &bank, 0.0, Some(4.0));
        let first = rms(&l[0..2000]);
        let late = rms(&l[l.len() - 2000..]);
        assert!(first > 0.2, "{first}");
        assert!(late < 0.01, "fade por automação não aplicado: {late}");
    }

    #[test]
    fn seek_retriggers_sustained_synth_notes() {
        let p = apply_all(
            &Project::new("t", 120.0),
            &ops(r#"[
                {"op":"add_track","id":"p","kind":"synth","preset":"lead"},
                {"op":"add_notes","track":"p","bar":1,"length_bars":4,"notes":[{"beat":0,"pitch":"C4","length":16}]}
            ]"#),
        )
        .unwrap();
        let bank = SampleBank::new(22050);
        let (l, _) = render_range(&p, &bank, 8.0, Some(9.0));
        assert!(rms(&l) > 0.01);
    }
}
