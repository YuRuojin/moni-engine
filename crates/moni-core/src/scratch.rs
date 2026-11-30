//! Scratch directories for tests and build steps. Every scratch directory
//! lives under the ignored `target/` directory of the crate that asks for
//! it, so intermediate files never touch the system temporary directory.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static SCRATCH_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Creates an empty scratch directory
/// `<crate_dir>/target/test-scratch/<label>-<pid>-<n>` and returns it.
#[doc(hidden)]
pub fn scratch_dir(crate_dir: &Path, label: &str) -> PathBuf {
    let valid = !label.is_empty()
        && label
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '-');
    assert!(
        valid,
        "scratch label '{label}' must be ASCII letters, digits, or '-'"
    );
    let index = SCRATCH_COUNTER.fetch_add(1, Ordering::Relaxed);
    let path = crate_dir
        .join("target")
        .join("test-scratch")
        .join(format!("{label}-{}-{index}", std::process::id()));
    fs::create_dir_all(&path).expect("create scratch directory");
    path
}
