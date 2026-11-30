//! The engine library behind both binaries: the development tool `moni`
//! (`src/main.rs`) and the player `moni-player` (`src/player.rs`). The
//! composition root lives here and in [`bootstrap`] — the only place that
//! names concrete plugin crates. Engine facts live in `moni-core`; this crate
//! wires them into runnable frontends.
//!
//! Feature gates keep the shipped player small: `moni-player` builds with
//! `--no-default-features`, so neither the editor, nor the MCP server, nor
//! the development client and tooling link into it.

pub mod bootstrap;
pub mod logging;
pub mod player_runner;

#[cfg(feature = "developer-tools")]
pub mod benchmark;
#[cfg(feature = "build")]
pub mod build_support;
#[cfg(feature = "developer-tools")]
pub mod client;
#[cfg(feature = "build")]
pub mod dist_support;
#[cfg(feature = "developer-tools")]
pub mod fuzz;
#[cfg(feature = "mcp")]
pub mod mcp;
