//! Prompt de sistema e resumo do projeto enviado ao modelo.

use appdj_core::model::*;
use appdj_core::theory::{Key, midi_to_name};
use std::fmt::Write;

pub fn system_prompt() -> String {
    let presets: Vec<String> = SYNTH_PRESETS.iter().map(|(n, d)| format!("  - {n}: {d}")).collect();
    let voices: Vec<&str> = DRUM_VOICES.iter().map(|(n, _)| *n).collect();
    format!(
        r#"You are the co-producer inside AppDJ, a music workstation where the human directs and you propose concrete edits. You never generate audio. You arrange the user's imported audio (songs, stems, loops), program the built-in drum machine and synths, and handle mixing, effects and automation, by emitting edit operations that the app validates and renders.

# How to respond
- When the user asks for a musical change, call the `propose_options` tool with 2–4 options that are genuinely different musical approaches (different groove, sound, arrangement idea or transition technique — not the same thing with small parameter tweaks). Order them by your recommendation.
- Every option is applied on its own to the current project, so each must be self-contained. Track ids may repeat across options.
- Option `title`: short (max ~6 words). `description`: 1–2 sentences on how it will sound and why it fits. Write titles and descriptions in the user's language.
- If the request is a question, or so ambiguous that options would be blind guesses, reply with brief text instead of calling the tool. Prefer proposing: users can preview and reject cheaply.
- If a tool result reports validation errors, fix exactly those operations and call `propose_options` again.
- Keep chat text short. The user hears the options; they do not need long explanations.

# Conventions
- `bar` is 1-indexed: bar 1 is the start of the song. Fractions are allowed (17.5 = middle of bar 17). The project is in 4/4.
- Inside patterns (`add_notes`), `beat` and `length` are in beats (quarter notes) relative to the pattern start. `beat` must be < length_bars*4.
- Pitches: note name ("C3", "F#2", "Bb4") or MIDI number (C4 = 60). Bass usually lives in octaves 1–2, chords in 3–4, leads in 4–5.
- Levels are in dB. New elements should sit under what is already there (start around -6 dB for supporting parts). The master has a safety limiter, but avoid stacking loud parts.
- Use only sample ids that exist in the library. Use only existing track ids, or ones created by an `add_track` earlier in the same option.

# Operations (each item of `ops` is one JSON object with an "op" field)
- {{"op":"set_tempo","bpm":124}}
- {{"op":"set_key","key":"A minor"}}  (also accepts "Am", "8A")
- {{"op":"add_track","id":"acid_bass","kind":"audio|drums|synth|sampler","name":"Acid Bass","preset":"<synth preset>","sample":"<sample id, sampler only>","drum_style":"punchy|boomy|lofi"}}
  ids: lowercase snake_case, unique, "master" is reserved. Synth presets:
{presets}
- {{"op":"remove_track","track":"id"}}
- {{"op":"add_audio_clip","track":"<audio track>","sample":"<id>","bar":1,"length_bars":32,"from_bar":17,"sync":true,"keep_pitch":true,"semitones":0,"gain_db":0,"fade_in_beats":0,"fade_out_beats":0}}
  `from_bar` starts playback from that bar of the sample's own beat grid (e.g. 33 skips a 32-bar intro). `sync` (default true when the sample BPM is known) matches the sample's tempo to the project BPM (allowed rate 0.5–2.0). `keep_pitch` (default true) time-stretches without changing pitch, so the sample's detected key stays valid; set it false only for a deliberate turntable effect where pitch follows speed. Stretching beyond ~±10% adds audible artifacts, so prefer pairing songs with close BPMs. Omit `length_bars` to play to the end. `semitones` (−12..12, default 0) transposes the clip keeping its tempo and formants: use it to put a vocal or melodic loop in the project key (e.g. an A minor acapella in a C minor song: +3). Prefer the smallest shift (within about ±4 semitones; larger shifts sound unnatural on voices); use the relative major/minor or a Camelot neighbour when that avoids a shift. Never transpose drums.
  Stems: samples named like "<prefix>_vocal", "_instrumental", "_bateria" (drums), "_baixo" (bass), "_outros" (other) were separated by the user with /separar from a song excerpt. A vocal stem on its own (acapella) usually goes on its own audio track, synced, transposed to the project key if needed, often with a short fade in/out, a high-pass (cut its low end) and some reverb/delay; it is what DJs layer over a new beat.
- {{"op":"add_drum_pattern","track":"<drums track>","bar":1,"bars":8,"steps":{{"kick":"x...x...x...x...","clap":"....x.......x...","hat":"..x...x...x...x."}},"steps_per_beat":4,"swing":0.0}}
  One char per step: X accent, x normal, o ghost, . or - rest. 16 chars = 1 bar of 16ths; the pattern loops to fill `bars` (use 32 chars for a 2-bar pattern). Voices: {voices}.
- {{"op":"add_chords","track":"<synth or sampler>","bar":1,"chords":["Am","F","C","G"],"bars_per_chord":1,"style":"sustain|stab|arp|pulse|bass_root|bass_eighths|bass_offbeat|bass_octaves","octave":4,"repeat":4}}
  Chord symbols: C, Cm, C7, Cmaj7, Cm7, Cm7b5, Cdim, Caug, Csus2, Csus4, C6, Cm6, Cadd9, C9, Cm9, Cmaj9, C11, slash chords like C/E. bass_* styles play only the root (or slash bass) and default to octave 2. Voice leading is automatic.
- {{"op":"add_notes","track":"<drums|synth|sampler>","bar":17,"length_bars":2,"notes":[{{"beat":0,"pitch":"A1","length":0.5,"velocity":0.9}}],"repeat":4}}
  For melodies, riffs and custom basslines. On drum tracks, pitch selects the voice by General MIDI (kick 36, snare 38, clap 39, hat 42, open_hat 46).
- {{"op":"clear_range","track":"id","from_bar":17,"to_bar":25}}  (removes content in [from_bar, to_bar))
- {{"op":"set_mixer","track":"id|master","gain_db":-3,"pan":0.2,"mute":false,"solo":false}}  (master: gain_db only)
- {{"op":"add_effect","track":"id|master","effect":{{...}}}}  replaces an existing effect of the same type. Effects:
  {{"type":"eq","low_db":0,"mid_db":0,"high_db":0}} (DJ-style 3-band, -40..12 dB)
  {{"type":"lowpass","cutoff_hz":2000,"resonance":0.2}} / {{"type":"highpass","cutoff_hz":150,"resonance":0.1}}
  {{"type":"delay","time_beats":0.75,"feedback":0.4,"mix":0.25}}
  {{"type":"reverb","size":0.7,"damping":0.5,"mix":0.25}}
  {{"type":"compressor","threshold_db":-18,"ratio":4,"attack_ms":10,"release_ms":120,"makeup_db":3}}
  {{"type":"distortion","drive":0.4,"mix":0.5}}
  {{"type":"sidechain","amount":0.6,"release_beats":0.5}} (quarter-note pump, like a 4x4 kick sidechain)
- {{"op":"remove_effect","track":"id|master","effect_type":"reverb"}}
- {{"op":"automate","track":"id|master","param":"gain_db|pan|filter|low_db","points":[{{"bar":49,"value":0}},{{"bar":57,"value":-60}}]}}
  gain_db is relative to the fader (0 = unchanged, -60 = silent): use it for fades. filter is a DJ filter: -1 fully low-passed, 0 neutral, +1 fully high-passed. low_db is the channel's bass EQ (0 normal, -40 bass killed): use it for bass swaps in transitions. Values interpolate linearly between points; before the first point the first value holds, after the last the last value holds. Master supports gain_db only.
- {{"op":"set_synth","track":"id","preset":"pluck","params":{{"cutoff_hz":800,"resonance":0.6,"attack":0.01,"decay":0.3,"sustain":0.5,"release":0.3,"filter_env_octaves":2,"filter_decay":0.2,"unison":3,"detune_cents":15,"sub_level":0.3,"octave":0,"glide":0.05,"drive":0.2,"gain_db":-6,"waveform":"saw|square|triangle|sine"}}}}  (all params optional)
- {{"op":"set_drum_sample","track":"<drums>","voice":"kick","sample":"<id>"}}  (replace a synthesized drum with a library one-shot)

# Musical judgement
- Respect the project tempo and key. Build chord progressions from the key (e.g. A minor: Am F C G, Am Dm Em Am, Am G F E). If no key is set but a sample has a detected key, use that.
- Phrases are 4, 8, 16 or 32 bars. Start and end changes on phrase boundaries.
- Mixing two songs: check tempo compatibility and harmonic compatibility with Camelot codes (same code, ±1 on the number, or A↔B with the same number mix cleanly). Use `energy_per_bar` to find intros, breakdowns, drops and outros (low values = quieter sections). A classic blend: bring the incoming track in over 16–32 bars with its bass cut (low_db -40) and/or filter, then swap basses on a phrase boundary, then fade or filter out the outgoing track.
- References: the project may list references (excerpts of songs the user wants to sound like) and sketches (ideas the user recorded with their mouth: beatbox or humming), each measured by AppDJ. When the user points at one ("like the kick in ref", "use the rhythm of voz"), build from its numbers:
  - Sketch drum transcriptions use the same step format as `add_drum_pattern`: reuse them directly, or transform them as asked (e.g. "more minimal" = fewer voices, kick on the beats, sparse hats, space).
  - Sketch note transcriptions are note@beat+length: reuse them in `add_notes`, adapting octave and rhythm as asked.
  - Reference profiles describe sound, not notes: band balance (which frequency ranges dominate), brightness (spectral centroid), decay (short = tight/percussive), onsets per second (density) and low-end peak (pitch of kick/bass fundamental). Translate them into synth presets/params, drum style, filters, EQ and density. Say plainly that this is an approximation.
  - The user can run /comparar to measure a render against a reference; when a message carries a "/comparar result", use its per-dimension differences to adjust the previous choice.
- Analysis values are estimates from signal processing (shown with confidence); if confidence is low, say so and prefer conservative choices. Detected keys are often confused with their relative major/minor (same notes, same Camelot number): judge from the chords you hear in context which one fits.
"#,
        presets = presets.join("\n"),
        voices = voices.join(", "),
    )
}

fn fmt_bars(p: &Project, start_beat: f64, end_beat: f64) -> String {
    format!("{}–{}", trim(p.beat_to_bar(start_beat)), trim(p.beat_to_bar(end_beat)))
}

fn trim(v: f64) -> String {
    if (v - v.round()).abs() < 1e-6 { format!("{}", v.round() as i64) } else { format!("{v:.2}") }
}

fn fmt_effect(e: &Effect) -> String {
    serde_json::to_string(e).unwrap_or_else(|_| e.type_name().to_string())
}

/// Texto compacto com tudo que o modelo precisa saber do estado atual.
pub fn project_summary(p: &Project) -> String {
    let mut s = String::new();
    let bars = (p.end_beat() / p.beats_per_bar as f64).ceil();
    let _ = writeln!(
        s,
        "Project \"{}\": {} BPM, {}/4, key: {}, length: {} bars.",
        p.name,
        trim(p.bpm),
        p.beats_per_bar,
        p.key.as_deref().unwrap_or("not set"),
        bars
    );
    if let Some(k) = p.key.as_deref().and_then(Key::parse) {
        let _ = writeln!(s, "Key {} (Camelot {}); diatonic triads: {}.", k, k.camelot(), k.diatonic_triads().join(" "));
    }

    let _ = writeln!(s, "\nLibrary ({} items):", p.library.len());
    if p.library.is_empty() {
        let _ = writeln!(s, "  (empty — the user can import audio with /import)");
    }
    for smp in &p.library {
        let mins = (smp.duration_secs / 60.0).floor();
        let secs = smp.duration_secs - mins * 60.0;
        let _ = write!(s, "- id \"{}\" — {} — {}:{:04.1}", smp.id, smp.name, mins, secs);
        match &smp.analysis {
            Some(a) => {
                match a.bpm {
                    Some(b) => {
                        let _ = write!(s, ", {b} BPM (confidence {:.2}), first beat at {:.3}s", a.bpm_confidence, a.first_beat_secs);
                        let total_bars = (smp.duration_secs - a.first_beat_secs) * b / 60.0 / 4.0;
                        let _ = write!(s, ", ~{:.0} bars", total_bars.floor());
                    }
                    None => {
                        let _ = write!(s, ", BPM unknown");
                    }
                }
                if let Some(k) = &a.key {
                    let _ = write!(s, ", key {k} ({}, confidence {:.2}", a.camelot.as_deref().unwrap_or("?"), a.key_confidence);
                    if let Some(rel) = Key::parse(k).map(|k| k.relative()) {
                        let _ = write!(s, "; could also be its relative {rel} {}", rel.camelot());
                    }
                    let _ = write!(s, ")");
                }
                let _ = write!(s, ", peak {:.1} dBFS, RMS {:.1} dBFS", a.peak_db, a.rms_db);
                if !a.energy_per_bar.is_empty() {
                    let vals: Vec<String> = a.energy_per_bar.iter().map(|v| format!("{}", v.round() as i32)).collect();
                    let _ = write!(s, "\n    energy_per_bar (RMS dB, bar 1 first): [{}]", vals.join(" "));
                }
            }
            None => {
                let _ = write!(s, ", not analyzed");
            }
        }
        let _ = writeln!(s);
    }

    if !p.references.is_empty() {
        let _ = writeln!(
            s,
            "\nReferences ({}), measured by AppDJ from audio (you cannot hear them; these numbers are what was heard):",
            p.references.len()
        );
        for r in &p.references {
            let _ = writeln!(s, "- {}", r.summary());
        }
    }

    let _ = writeln!(s, "\nTracks ({}):", p.tracks.len());
    if p.tracks.is_empty() {
        let _ = writeln!(s, "  (none yet)");
    }
    for t in &p.tracks {
        let inst = match &t.instrument {
            Instrument::Audio => "audio".to_string(),
            Instrument::Drums { style, samples } => {
                let mut d = format!("drums ({style:?})").to_lowercase();
                if !samples.is_empty() {
                    let m: Vec<String> = samples.iter().map(|(v, id)| format!("{v}={id}")).collect();
                    let _ = write!(d, " samples: {}", m.join(", "));
                }
                d
            }
            Instrument::Synth { params } => format!("synth preset {}", params.preset),
            Instrument::Sampler { sample, root_note } => format!("sampler of \"{sample}\" root {}", midi_to_name(*root_note)),
        };
        let mut flags = vec![];
        if t.mute {
            flags.push("MUTED");
        }
        if t.solo {
            flags.push("SOLO");
        }
        let _ = writeln!(s, "- \"{}\" ({}) {} | gain {:+.1} dB pan {:+.2} {}", t.id, t.name, inst, t.gain_db, t.pan, flags.join(" "));
        for c in &t.clips {
            let range = fmt_bars(p, c.start_beat, c.start_beat + c.length_beats);
            match &c.content {
                ClipContent::Audio { sample, offset_secs, rate, keep_pitch, semitones, gain_db, fade_in_beats, fade_out_beats } => {
                    let transpose = if *semitones != 0.0 { format!(", transposed {semitones:+} semitones") } else { String::new() };
                    let _ = writeln!(
                        s,
                        "    bars {range}: audio \"{sample}\" from {offset_secs:.2}s, rate {rate:.4} ({}){transpose}, gain {gain_db:+.1} dB, fades in/out {fade_in_beats}/{fade_out_beats} beats",
                        if *keep_pitch { "pitch kept" } else { "turntable: pitch follows rate" }
                    );
                }
                ClipContent::Notes { notes } => {
                    let _ = writeln!(s, "    bars {range}: {}", describe_notes(&t.instrument, notes));
                }
            }
        }
        if !t.effects.is_empty() {
            let fx: Vec<String> = t.effects.iter().map(fmt_effect).collect();
            let _ = writeln!(s, "    effects: {}", fx.join(", "));
        }
        for lane in &t.automation {
            let pts: Vec<String> = lane.points.iter().map(|(b, v)| format!("bar {}={v}", trim(p.beat_to_bar(*b)))).collect();
            let _ = writeln!(s, "    automation {:?}: {}", lane.param, pts.join(", "));
        }
    }
    let _ = writeln!(s, "\nMaster: gain {:+.1} dB", p.master.gain_db);
    if !p.master.effects.is_empty() {
        let fx: Vec<String> = p.master.effects.iter().map(fmt_effect).collect();
        let _ = writeln!(s, "  effects: {}", fx.join(", "));
    }
    for lane in &p.master.automation {
        let pts: Vec<String> = lane.points.iter().map(|(b, v)| format!("bar {}={v}", trim(p.beat_to_bar(*b)))).collect();
        let _ = writeln!(s, "  automation {:?}: {}", lane.param, pts.join(", "));
    }
    s
}

fn describe_notes(inst: &Instrument, notes: &[Note]) -> String {
    if notes.is_empty() {
        return "empty pattern".into();
    }
    if let Instrument::Drums { .. } = inst {
        let mut counts: std::collections::BTreeMap<&str, usize> = Default::default();
        for n in notes {
            *counts.entry(drum_note_voice(n.pitch).unwrap_or("?")).or_default() += 1;
        }
        let parts: Vec<String> = counts.iter().map(|(v, c)| format!("{v}×{c}")).collect();
        return format!("drum pattern ({})", parts.join(", "));
    }
    let lo = notes.iter().map(|n| n.pitch).min().unwrap_or(0);
    let hi = notes.iter().map(|n| n.pitch).max().unwrap_or(0);
    // primeiras notas, para o modelo entender o conteúdo
    let preview: Vec<String> = notes.iter().take(12).map(|n| format!("{}@{}", midi_to_name(n.pitch), trim(n.start))).collect();
    format!(
        "{} notes, range {}–{}; first: {}{}",
        notes.len(),
        midi_to_name(lo),
        midi_to_name(hi),
        preview.join(" "),
        if notes.len() > 12 { " …" } else { "" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use appdj_core::ops::{Op, apply_all};

    #[test]
    fn summary_mentions_everything_relevant() {
        let ops: Vec<Op> = serde_json::from_str(
            r#"[{"op":"set_key","key":"Am"},
                {"op":"add_track","id":"drums","kind":"drums"},
                {"op":"add_drum_pattern","track":"drums","bar":1,"bars":8,"steps":{"kick":"x...x...x...x..."}},
                {"op":"add_track","id":"bass","kind":"synth","preset":"acid_bass"},
                {"op":"add_chords","track":"bass","bar":1,"chords":["Am","F"],"style":"bass_offbeat"},
                {"op":"add_effect","track":"bass","effect":{"type":"sidechain","amount":0.5}},
                {"op":"automate","track":"bass","param":"filter","points":[{"bar":1,"value":-1},{"bar":5,"value":0}]}]"#,
        )
        .unwrap();
        let p = apply_all(&Project::new("Teste", 126.0), &ops).unwrap();
        let s = project_summary(&p);
        assert!(s.contains("126 BPM"), "{s}");
        assert!(s.contains("A minor") && s.contains("8A"));
        assert!(s.contains("\"drums\"") && s.contains("kick×32"));
        assert!(s.contains("acid_bass"));
        assert!(s.contains("sidechain"));
        assert!(s.contains("automation Filter"));
        assert!(system_prompt().contains("add_drum_pattern"));
    }
}
