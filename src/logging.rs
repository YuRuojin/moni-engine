//! Logging setup shared by both binaries. The development tool logs to
//! stderr; the player logs to a rolling file inside its user data directory,
//! because a windowed process has no console to write to.

use std::path::Path;

use anyhow::Context;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

/// Installs stderr logging governed by `RUST_LOG` (default `info`).
pub fn init_console() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let subscriber = tracing_subscriber::registry()
        .with(filter)
        .with(tracing_subscriber::fmt::layer().with_writer(std::io::stderr));
    // A second initialisation (tests, repeated runs in one process) keeps
    // the first subscriber instead of panicking.
    let _ = subscriber.try_init();
}

/// Installs file logging into `directory`, which is created when missing.
/// Returns the guard that flushes the writer on process exit.
pub fn init_file(directory: &Path) -> anyhow::Result<tracing_appender::non_blocking::WorkerGuard> {
    std::fs::create_dir_all(directory)
        .with_context(|| format!("could not create the log directory {}", directory.display()))?;
    let appender = tracing_appender::rolling::never(directory, "player.log");
    let (writer, guard) = tracing_appender::non_blocking(appender);
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let subscriber = tracing_subscriber::registry().with(filter).with(
        tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_writer(writer),
    );
    let _ = subscriber.try_init();
    Ok(guard)
}
