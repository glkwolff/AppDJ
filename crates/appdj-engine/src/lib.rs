//! Engine de áudio do AppDJ: decodificação, instrumentos, efeitos, renderização e análise.

pub mod analysis;
pub mod audio;
pub mod dsp;
pub mod effects;
pub mod instruments;
pub mod render;

pub use analysis::analyze;
pub use audio::{load_audio, write_wav, AudioData, SampleBank};
pub use render::{render_range, Renderer};
