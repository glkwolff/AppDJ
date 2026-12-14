//! Núcleo do AppDJ: modelo do projeto, linguagem de operações, histórico e teoria musical.
//! Não depende de áudio nem de rede — é o "documento" que a IA edita.

pub mod history;
pub mod model;
pub mod ops;
pub mod profile;
pub mod theory;

pub use history::History;
pub use model::*;
pub use ops::{apply, apply_all, Op, OpError};
