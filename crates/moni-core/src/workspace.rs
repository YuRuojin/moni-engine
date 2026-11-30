use std::env;
use std::fs;
use std::path::{Component, Path, PathBuf};

/// Resolves a workspace-relative path, rejecting absolute paths, drive
/// prefixes, and parent-directory escapes so assets and scenes can never
/// reach outside the current workspace.
pub fn workspace_path(raw_path: &str) -> anyhow::Result<PathBuf> {
    if raw_path.trim().is_empty() {
        anyhow::bail!("path must not be empty");
    }
    if !is_workspace_relative(raw_path) {
        anyhow::bail!("paths must stay inside the current workspace");
    }
    Ok(env::current_dir()?.join(raw_path))
}

/// Writes `contents` through a sibling temp file plus a same-volume rename,
/// so an interrupted write never corrupts the previous file contents. The
/// single shared write path for protocol snapshots, scene saves, and
/// project lockfiles.
pub fn write_file_atomic(path: &Path, contents: &str) -> std::io::Result<()> {
    let temp = temp_sibling(path);
    fs::write(&temp, contents)?;
    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    Ok(())
}

/// A sibling path next to `path` so the rename stays on the same volume.
fn temp_sibling(path: &Path) -> PathBuf {
    PathBuf::from(format!("{}.moni-tmp", path.display()))
}

/// The single workspace-relative path check shared by every path validation
/// site (protocol snapshot/render paths, scene `extensions.res` targets,
/// component `Path` properties, and project manifest fields): non-empty and
/// free of absolute prefixes, drive prefixes, root components, and parent
/// components. Callers attach their own error context.
pub fn is_workspace_relative(raw_path: &str) -> bool {
    let path = Path::new(raw_path);
    !raw_path.trim().is_empty()
        && !path.is_absolute()
        && !path.components().any(|component| {
            matches!(
                component,
                Component::Prefix(_) | Component::RootDir | Component::ParentDir
            )
        })
}

/// The single virtual-asset alias check shared by scene alias keys and
/// component `res://` references: 1-64 ASCII letters, digits, '-', '_', or
/// '.', without '..'.
pub fn is_asset_alias(alias: &str) -> bool {
    !alias.is_empty()
        && alias.len() <= 64
        && !alias.contains("..")
        && alias.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_relative_accepts_only_in_tree_paths() {
        assert!(is_workspace_relative("scenes/main.mnsc"));
        assert!(is_workspace_relative("build/main.js"));
        assert!(!is_workspace_relative(""));
        assert!(!is_workspace_relative("   "));
        assert!(!is_workspace_relative("../outside.mnsc"));
        assert!(!is_workspace_relative("/etc/passwd"));
        assert!(!is_workspace_relative("C:\\windows\\system32"));
        assert!(!is_workspace_relative("E:/repo/scripts/main.ts"));
    }

    #[test]
    fn asset_alias_accepts_the_shared_charset() {
        assert!(is_asset_alias("benchmark-grid"));
        assert!(is_asset_alias("fbx.garden_diorama"));
        assert!(!is_asset_alias(""));
        assert!(!is_asset_alias("with space"));
        assert!(!is_asset_alias("escaped..alias"));
        assert!(!is_asset_alias(&"x".repeat(65)));
    }

    #[test]
    fn atomic_write_replaces_contents_and_leaves_no_temp_file() {
        let root =
            crate::scratch::scratch_dir(Path::new(env!("CARGO_MANIFEST_DIR")), "atomic-write");
        let path = root.join("scene.mnsc");
        fs::write(&path, "original").expect("seed original file");

        write_file_atomic(&path, "replaced").expect("atomic write succeeds");
        assert_eq!(
            fs::read_to_string(&path).expect("read"),
            "replaced",
            "the previous contents are replaced atomically"
        );
        assert!(
            !root.join("scene.mnsc.moni-tmp").exists(),
            "no temp file remains after a successful write"
        );

        // A write that fails before the rename (missing parent directory)
        // cannot corrupt anything, and no temp file survives.
        let missing = root.join("missing-dir").join("scene.mnsc");
        assert!(write_file_atomic(&missing, "new").is_err());
        assert!(!missing.exists());
        assert_eq!(
            fs::read_to_string(&path).expect("read"),
            "replaced",
            "the unrelated original file is untouched"
        );
        let _ = fs::remove_dir_all(&root);
    }
}
