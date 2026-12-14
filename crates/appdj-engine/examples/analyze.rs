//! Ferramenta de diagnóstico: `cargo run -p appdj-engine --example analyze -- arquivo.wav`
//! Mostra a análise completa e o cromagrama (útil para calibrar a detecção de tom/BPM).

fn main() -> anyhow::Result<()> {
    let names = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    for path in std::env::args().skip(1) {
        let audio = appdj_engine::load_audio(std::path::Path::new(&path))?;
        let a = appdj_engine::analyze(&audio);
        println!("{path}: {:.1}s {} Hz", audio.duration_secs(), audio.sample_rate);
        println!("  bpm {:?} (conf {:.2}) first beat {:.3}s", a.bpm, a.bpm_confidence, a.first_beat_secs);
        println!("  key {:?} {:?} (conf {:.2})", a.key, a.camelot, a.key_confidence);
        let mono = appdj_engine::dsp::resample(&audio.mono(), audio.sample_rate, 11025);
        if let Some(c) = appdj_engine::analysis::chromagram(&mono) {
            let total: f32 = c.iter().sum();
            let parts: Vec<String> = c.iter().enumerate().map(|(i, v)| format!("{}:{:.3}", names[i], v / total)).collect();
            println!("  chroma {}", parts.join(" "));
        }
    }
    Ok(())
}
