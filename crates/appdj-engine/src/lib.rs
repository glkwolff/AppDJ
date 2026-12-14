//! Engine de áudio do AppDJ: decodificação, instrumentos, efeitos, renderização e análise.

pub mod analysis;
pub mod audio;
pub mod dsp;
pub mod effects;
pub mod features;
pub mod separate;
pub mod instruments;
pub mod render;
pub mod stretch;

pub use analysis::analyze;
pub use audio::{ffmpeg_available, load_audio, write_wav, AudioData, SampleBank};
pub use render::{render_range, Renderer};
pub use stretch::time_stretch;

#[cfg(test)]
pub(crate) mod test_util {
    use std::f32::consts::PI;

    /// Frequência dominante de um trecho (janela de Hann, FFT com zero-padding 4x,
    /// interpolação parabólica entre bins).
    pub fn dominant_hz(x: &[f32], sr: u32) -> f32 {
        use rustfft::{num_complex::Complex, FftPlanner};
        let n = (x.len().next_power_of_two() * 4).max(1024);
        let mut buf: Vec<Complex<f32>> = (0..n)
            .map(|i| {
                let v = if i < x.len() { x[i] * (0.5 - 0.5 * (2.0 * PI * i as f32 / x.len() as f32).cos()) } else { 0.0 };
                Complex::new(v, 0.0)
            })
            .collect();
        FftPlanner::new().plan_fft_forward(n).process(&mut buf);
        let mags: Vec<f32> = buf[..n / 2].iter().map(|c| c.norm()).collect();
        let k = (1..mags.len() - 1).max_by(|&a, &b| mags[a].total_cmp(&mags[b])).unwrap();
        let (a, b, c) = (mags[k - 1], mags[k], mags[k + 1]);
        let delta = 0.5 * (a - c) / (a - 2.0 * b + c);
        (k as f32 + delta) * sr as f32 / n as f32
    }
}
