//! Diagnóstico: ataques (com timbre e rótulo de percussão) e altura quadro a quadro.
//! Uso: pitch_debug <arquivo> [--pitch]
use appdj_engine::features;
fn main() -> anyhow::Result<()> {
    let path = std::env::args().nth(1).expect("uso: pitch_debug <arquivo> [--pitch]");
    let audio = appdj_engine::load_audio(std::path::Path::new(&path))?;
    let x = features::mono_segment(&audio, 0.0, None);
    let onsets = features::detect_onsets(&x);
    let labels = features::classify_percussion(&onsets);
    println!("{} ataques", onsets.len());
    for (o, l) in onsets.iter().zip(&labels) {
        println!(
            "{:7.3}s {l:<5} pico {:6.1} dB centroide {:6.0} Hz graves {:.2} agudos {:.2} decai {:4.0} ms",
            o.time, o.peak_db, o.centroid_hz, o.low_ratio, o.high_ratio, o.decay_ms
        );
    }
    if std::env::args().any(|a| a == "--pitch") {
        for f in features::track_pitch(&x) {
            let m = f.hz.map(|h| 69.0 + 12.0 * (h / 440.0).log2());
            println!("{:.3} rms {:.4} {}", f.time, f.rms, m.map(|m| format!("{m:.2}")).unwrap_or("-".into()));
        }
    }
    Ok(())
}
