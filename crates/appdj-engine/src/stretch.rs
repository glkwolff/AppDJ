//! Time-stretch: muda a duração do áudio sem mudar a altura (tonalidade).
//! Usa a biblioteca Signalsmith Stretch (MIT) via o crate `signalsmith-stretch`.

use crate::audio::AudioData;
use signalsmith_stretch::Stretch;

/// Taxas tão próximas de 1.0 que não justificam processar.
pub const RATE_EPSILON: f64 = 1e-6;

/// Estica `data` para tocar `rate` vezes mais rápido mantendo a altura.
/// `rate > 1` encurta (acelera), `rate < 1` alonga. O resultado tem
/// `round(frames / rate)` quadros, na mesma taxa de amostragem.
///
/// Áudio curto demais para o algoritmo (alguns milissegundos) é devolvido
/// reamostrado, ou seja, com a altura alterada: é o melhor disponível nesse caso.
pub fn time_stretch(data: &AudioData, rate: f64) -> AudioData {
    assert!(rate.is_finite() && rate > 0.0, "taxa inválida: {rate}");
    if (rate - 1.0).abs() < RATE_EPSILON || data.frames() == 0 {
        return data.clone();
    }
    let in_frames = data.frames();
    let out_frames = ((in_frames as f64 / rate).round() as usize).max(1);

    let mut input = Vec::with_capacity(in_frames * 2);
    for (l, r) in data.left.iter().zip(&data.right) {
        input.push(*l);
        input.push(*r);
    }
    let mut output = vec![0.0f32; out_frames * 2];
    let mut st = Stretch::preset_default(2, data.sample_rate);
    if !st.exact(&input, &mut output) {
        return varispeed(data, rate, out_frames);
    }
    let (mut left, mut right) = (Vec::with_capacity(out_frames), Vec::with_capacity(out_frames));
    for frame in output.chunks_exact(2) {
        left.push(frame[0]);
        right.push(frame[1]);
    }
    AudioData { sample_rate: data.sample_rate, source_channels: data.source_channels, left, right }
}

/// Plano B: muda a velocidade lendo mais rápido/devagar (a altura muda junto).
fn varispeed(data: &AudioData, rate: f64, out_frames: usize) -> AudioData {
    let read = |ch: &[f32]| (0..out_frames).map(|i| crate::dsp::hermite(ch, i as f64 * rate)).collect();
    AudioData { sample_rate: data.sample_rate, source_channels: data.source_channels, left: read(&data.left), right: read(&data.right) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::dominant_hz;
    use std::f32::consts::PI;

    fn tone(freq: f32, sr: u32, secs: f32) -> AudioData {
        let n = (sr as f32 * secs) as usize;
        let l: Vec<f32> = (0..n).map(|i| (2.0 * PI * freq * i as f32 / sr as f32).sin() * 0.5).collect();
        AudioData { sample_rate: sr, source_channels: 1, left: l.clone(), right: l }
    }

    #[test]
    fn stretch_changes_length_but_keeps_pitch() {
        let sr = 44100;
        let src = tone(440.0, sr, 4.0);
        for rate in [0.8, 0.95, 1.0161, 1.25] {
            let out = time_stretch(&src, rate);
            let expected = (src.frames() as f64 / rate).round() as usize;
            assert_eq!(out.frames(), expected, "rate {rate}");
            let mid = out.frames() / 2;
            let hz = dominant_hz(&out.left[mid - 16384..mid + 16384], sr);
            // 5 cents de tolerância ≈ 0,3%
            assert!((hz / 440.0 - 1.0).abs() < 0.003, "rate {rate}: {hz} Hz");
            let rms = (out.left.iter().map(|x| x * x).sum::<f32>() / out.frames() as f32).sqrt();
            assert!((rms - 0.5 / 2f32.sqrt()).abs() < 0.08, "rate {rate}: rms {rms}");
        }
    }

    #[test]
    fn varispeed_would_have_shifted_pitch() {
        // controle: o caminho antigo (só reamostrar) muda a altura na proporção da taxa
        let sr = 44100;
        let src = tone(440.0, sr, 4.0);
        let out = varispeed(&src, 1.25, (src.frames() as f64 / 1.25) as usize);
        let hz = dominant_hz(&out.left[20000..52768], sr);
        assert!((hz - 550.0).abs() < 2.0, "{hz}");
    }

    #[test]
    fn very_short_audio_falls_back_without_panicking() {
        let src = tone(440.0, 44100, 0.005);
        let out = time_stretch(&src, 1.5);
        assert_eq!(out.frames(), (src.frames() as f64 / 1.5).round() as usize);
    }
}
