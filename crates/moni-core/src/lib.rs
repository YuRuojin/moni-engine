//! Core engine library: world simulation, plugin host contracts, profile
//! resolution, scene formats, and the wire protocol. Core never names a
//! concrete plugin; the binary is the only composition point that does.

pub mod build;
pub mod components;
pub mod content;
pub mod engine;
pub mod frame_clock;
pub mod host;
pub mod input;
pub mod pack;
pub mod plugins;
pub mod profile;
pub mod project;
pub mod protocol;
pub mod render;
pub mod scene;
pub mod scene3d;
pub mod scratch;
pub mod scripting;
pub mod session;
#[cfg(test)]
mod test_support;
pub mod workspace;

pub use workspace::workspace_path;

/// The engine version: the single value projects pin in `game.mngp` and
/// exports record in `build.json`. Every crate reports it through here
/// instead of its own package version.
pub const ENGINE_VERSION: &str = env!("CARGO_PKG_VERSION");
