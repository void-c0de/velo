//! Velo Download-Engine.
//!
//! Ablauf: [`Engine::probe`] fragt den Server ab, [`Engine::start`] laedt mit
//! dynamischer Segmentierung, [`Download::checkpoint`] liefert den Stand fuers Fortsetzen.

mod crew;
pub mod disk;
pub mod download;
pub mod error;
pub mod fault;
pub mod filename;
mod hosts;
pub mod limiter;
pub mod net;

/// Fuer eigene Header (Cookie, Referer) beim Aufrufer.
pub use reqwest::header;
/// HTTP-Client der Engine (fuer Hoster-Aufloesung ueber dieselbe Schnittstellen-Bindung).
pub use reqwest;
pub mod plan;
pub mod probe;
mod version;
pub mod zone;

pub use download::{Download, Engine, EngineConfig, Progress, Request, SegView, mark_sparse, part_path, unmark_sparse};
pub use error::{Crowd, Error, Refusal, Result};
pub use fault::Step;
pub use probe::ProbeInfo;
