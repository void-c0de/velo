//! Fenster-Effekte für ein echtes Windows-Fenster. Jeder Effekt ist ein eigenes Modul (`wobble`, `genie`, `burn`), alle
//! laufen auf derselben Ebene (`layer`) in einem eigenen Thread (`service`). Unter anderen Systemen ist das Crate leer.
#![cfg(windows)]
// Velo baut mit panic = "abort": Eine Panik hier würde laufende Downloads mitreißen.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::panic))]

pub mod burn;
pub mod effect;
pub mod genie;
pub mod geometry;
mod hand;
mod layer;
mod load;
mod mesh;
mod photo;
mod play;
mod renderer;
mod service;
pub mod snap;
mod system;
mod taskbar;
pub mod wobble;

pub use geometry::{Rect, V};
pub use hand::{Hand, Pointer, Report};
pub use layer::Click;
pub use service::{Effects, Options, Status, status};
pub use system::{Reason, now};
