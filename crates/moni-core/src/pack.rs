//! The content pack: a zip archive of the exported game's scenes, scripts and
//! assets, read through [`PackContentSource`] and written by
//! [`write_content_pack`]. Pack output is deterministic — sorted entry paths
//! and a fixed timestamp — so exporting the same project twice produces
//! byte-identical archives.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipArchive, ZipWriter};

use crate::content::{ContentItem, ContentSource};

/// Extensions that are deflated; everything else is stored, because
/// already-compressed binary payloads (.mnec, .fbx, images) only grow when
/// deflated again.
const DEFLATED_EXTENSIONS: [&str; 10] = [
    "json", "mnsc", "js", "mjs", "ts", "txt", "md", "xml", "toml", "yml",
];

/// A read-only content source over a content pack.
pub struct PackContentSource {
    path: PathBuf,
    archive: Mutex<ZipArchive<File>>,
    /// Entry path → size, so listing and size queries never touch the
    /// archive lock on the frame path.
    entries: BTreeMap<String, u64>,
}

impl std::fmt::Debug for PackContentSource {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PackContentSource")
            .field("path", &self.path)
            .field("entries", &self.entries.len())
            .finish()
    }
}

impl PackContentSource {
    /// Opens a content pack and indexes its entries.
    pub fn open(path: impl Into<PathBuf>) -> io::Result<Self> {
        let path = path.into();
        let file = File::open(&path)?;
        let mut archive = ZipArchive::new(file).map_err(zip_error)?;
        let mut entries = BTreeMap::new();
        for index in 0..archive.len() {
            let entry = archive.by_index(index).map_err(zip_error)?;
            if entry.is_dir() {
                continue;
            }
            let name = entry.name().map_err(zip_error)?.into_owned();
            entries.insert(name, entry.size());
        }
        Ok(Self {
            path,
            archive: Mutex::new(archive),
            entries,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Sorted paths of every file inside the pack.
    pub fn entry_paths(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }
}

fn zip_error(error: zip::result::ZipError) -> io::Error {
    // A missing entry behaves like a missing file, so callers can rely on
    // the same error kinds as a directory source.
    let kind = match error {
        zip::result::ZipError::FileNotFound => io::ErrorKind::NotFound,
        _ => io::ErrorKind::Other,
    };
    io::Error::new(kind, format!("content pack error: {error}"))
}

impl ContentSource for PackContentSource {
    fn read(&self, path: &str) -> io::Result<Vec<u8>> {
        if !crate::workspace::is_workspace_relative(path) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("'{path}' is not a workspace-relative path"),
            ));
        }
        let mut archive = self
            .archive
            .lock()
            .map_err(|_| io::Error::other("content pack lock is poisoned"))?;
        let mut entry = archive.by_name(path).map_err(zip_error)?;
        let mut bytes = Vec::with_capacity(entry.size() as usize);
        entry.read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    fn write(&self, _path: &str, _bytes: &[u8]) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "a content pack is read-only",
        ))
    }

    fn exists(&self, path: &str) -> bool {
        self.entries.contains_key(path)
    }

    fn len(&self, path: &str) -> io::Result<u64> {
        self.entries.get(path).copied().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("'{path}' is not in the content pack"),
            )
        })
    }

    fn modified(&self, path: &str) -> io::Result<SystemTime> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("a content pack has no per-entry modification times ('{path}')"),
        ))
    }

    fn items(&self, dir: &str) -> io::Result<Vec<ContentItem>> {
        let prefix = if dir.is_empty() {
            String::new()
        } else {
            if !crate::workspace::is_workspace_relative(dir) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("'{dir}' is not a workspace-relative path"),
                ));
            }
            format!("{}/", dir.trim_end_matches('/'))
        };
        let mut items: BTreeMap<String, bool> = BTreeMap::new();
        for path in self.entries.keys() {
            let Some(rest) = path.strip_prefix(&prefix) else {
                continue;
            };
            match rest.split_once('/') {
                Some((first, _)) => {
                    items.insert(first.to_string(), true);
                }
                None => {
                    items.insert(rest.to_string(), false);
                }
            }
        }
        Ok(items
            .into_iter()
            .map(|(name, is_dir)| ContentItem { name, is_dir })
            .collect())
    }

    fn physical_path(&self, path: &str) -> io::Result<PathBuf> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("pack entry '{path}' has no file on disk"),
        ))
    }
}

/// One file written into a content pack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackFile {
    /// Content-relative path with `/` separators.
    pub path: String,
    pub bytes: Vec<u8>,
}

/// Writes a content pack. Entry paths are sorted and timestamps are fixed,
/// so the same files always produce the same archive bytes.
pub fn write_content_pack(path: &Path, files: &[PackFile]) -> io::Result<()> {
    let mut files = files.to_vec();
    files.sort_by(|left, right| left.path.cmp(&right.path));
    for file in &files {
        if !crate::workspace::is_workspace_relative(&file.path) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("'{}' is not a workspace-relative path", file.path),
            ));
        }
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let temp = path.with_extension("zip.partial");
    {
        let file = File::create(&temp)?;
        let mut writer = ZipWriter::new(file);
        for entry in &files {
            let options = pack_options(&entry.path);
            writer.start_file(&entry.path, options)?;
            writer.write_all(&entry.bytes)?;
        }
        writer.finish()?;
    }
    std::fs::rename(&temp, path)?;
    Ok(())
}

fn pack_options(path: &str) -> SimpleFileOptions {
    let extension = Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let method = if DEFLATED_EXTENSIONS.contains(&extension.as_str()) {
        CompressionMethod::Deflated
    } else {
        CompressionMethod::Stored
    };
    SimpleFileOptions::default()
        .compression_method(method)
        // A fixed timestamp keeps repeated builds byte-identical.
        .last_modified_time(DateTime::default())
        .unix_permissions(0o644)
}

/// Rewrites an existing archive's bytes into a reader that verifies every
/// entry's SHA-256 against `expected`. Used by `--check-content`.
pub fn verify_pack(
    source: &PackContentSource,
    expected: &crate::build::ContentIndex,
) -> Result<(), crate::build::BuildError> {
    for entry in &expected.entries {
        let bytes = source.read(&entry.path).map_err(|error| {
            crate::build::BuildError::new(
                "content_missing",
                format!("content pack entry '{}': {error}", entry.path),
            )
        })?;
        if bytes.len() as u64 != entry.size {
            return Err(crate::build::BuildError::new(
                "content_mismatch",
                format!(
                    "content pack entry '{}' is {} bytes, the index says {}",
                    entry.path,
                    bytes.len(),
                    entry.size
                ),
            ));
        }
        let digest = crate::build::sha256_hex(&bytes);
        if digest != entry.sha256 {
            return Err(crate::build::BuildError::new(
                "content_mismatch",
                format!(
                    "content pack entry '{}' has digest {digest}, the index says {}",
                    entry.path, entry.sha256
                ),
            ));
        }
    }
    Ok(())
}

/// Reads every entry of a pack back as [`PackFile`]s (used by verification
/// and tests).
pub fn read_pack(path: &Path) -> io::Result<Vec<PackFile>> {
    let source = PackContentSource::open(path)?;
    let mut files = Vec::new();
    for entry in source.entry_paths().map(str::to_string).collect::<Vec<_>>() {
        let bytes = source.read(&entry)?;
        files.push(PackFile { path: entry, bytes });
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (PathBuf, Vec<PackFile>) {
        let root =
            crate::scratch::scratch_dir(Path::new(env!("CARGO_MANIFEST_DIR")), "content-pack");
        let files = vec![
            PackFile {
                path: "scenes/main.mnsc".to_string(),
                bytes: br#"{"format":"moni-scene","version":2}"#.to_vec(),
            },
            PackFile {
                path: "build/main.js".to_string(),
                bytes: b"function onTick(ctx) { ctx.log('hi'); }".to_vec(),
            },
            PackFile {
                path: "assets/mesh.mnec".to_string(),
                bytes: vec![0x4d, 0x4e, 0x45, 0x43, 0x4f, 0x4f, 0x4b, 0x31, 0, 0, 0, 0],
            },
        ];
        (root, files)
    }

    #[test]
    fn pack_round_trips_every_entry_and_lists_directories() {
        let (root, files) = fixture();
        let pack = root.join("content.zip");
        write_content_pack(&pack, &files).expect("write pack");

        let source = PackContentSource::open(&pack).expect("open pack");
        assert!(source.exists("scenes/main.mnsc"));
        assert!(!source.exists("scenes"));
        assert_eq!(source.len("assets/mesh.mnec").expect("len"), 12);
        assert_eq!(
            source.read("build/main.js").expect("read"),
            b"function onTick(ctx) { ctx.log('hi'); }"
        );
        assert_eq!(
            source.entry_paths().collect::<Vec<_>>(),
            vec!["assets/mesh.mnec", "build/main.js", "scenes/main.mnsc"],
            "entry paths stay sorted"
        );
        assert_eq!(
            source.items("").expect("root items"),
            vec![
                ContentItem {
                    name: "assets".to_string(),
                    is_dir: true
                },
                ContentItem {
                    name: "build".to_string(),
                    is_dir: true
                },
                ContentItem {
                    name: "scenes".to_string(),
                    is_dir: true
                },
            ]
        );
        assert_eq!(
            source.items("scenes").expect("scenes items"),
            vec![ContentItem {
                name: "main.mnsc".to_string(),
                is_dir: false
            }]
        );
        assert_eq!(
            source.list("").expect("list"),
            vec![
                "assets/mesh.mnec".to_string(),
                "build/main.js".to_string(),
                "scenes/main.mnsc".to_string()
            ]
        );
        assert_eq!(
            source.read("missing.txt").expect_err("missing").kind(),
            io::ErrorKind::NotFound
        );
        assert_eq!(
            source.read("../escape").expect_err("escape").kind(),
            io::ErrorKind::InvalidInput
        );
        assert_eq!(
            source.write("x.txt", b"x").expect_err("read-only").kind(),
            io::ErrorKind::PermissionDenied
        );
        assert!(source.modified("scenes/main.mnsc").is_err());
        assert!(source.physical_path("scenes/main.mnsc").is_err());
    }

    #[test]
    fn repeated_writes_are_byte_identical() {
        let (root, files) = fixture();
        let first = root.join("first.zip");
        let second = root.join("second.zip");
        write_content_pack(&first, &files).expect("write first");
        let mut reversed = files.clone();
        reversed.reverse();
        write_content_pack(&second, &reversed).expect("write second");
        assert_eq!(
            std::fs::read(&first).expect("read first"),
            std::fs::read(&second).expect("read second"),
            "entry order never changes the archive bytes"
        );
        assert_eq!(read_pack(&first).expect("read entries").len(), files.len());
    }

    #[test]
    fn verification_reports_digest_mismatches() {
        let (root, files) = fixture();
        let pack = root.join("verify.zip");
        write_content_pack(&pack, &files).expect("write pack");
        let source = PackContentSource::open(&pack).expect("open pack");

        let mut index = crate::build::ContentIndex::default();
        for file in &files {
            index.record(
                &file.path,
                &crate::build::sha256_hex(&file.bytes),
                file.bytes.len() as u64,
            );
        }
        verify_pack(&source, &index).expect("matching index verifies");

        let mut tampered = index.clone();
        tampered.record("build/main.js", &crate::build::sha256_hex(b"other"), 5);
        let error = verify_pack(&source, &tampered).expect_err("size mismatch");
        assert_eq!(error.code, "content_mismatch");

        let mut wrong_digest = index;
        let entry = wrong_digest.get("scenes/main.mnsc").expect("entry").clone();
        wrong_digest.record(
            &entry.path,
            &crate::build::sha256_hex(b"something else"),
            entry.size,
        );
        let error = verify_pack(&source, &wrong_digest).expect_err("digest mismatch");
        assert_eq!(error.code, "content_mismatch");

        let empty = crate::build::ContentIndex::default();
        verify_pack(&source, &empty).expect("an empty index verifies trivially");
    }

    #[test]
    fn pack_writes_reject_escaping_entry_paths() {
        let root =
            crate::scratch::scratch_dir(Path::new(env!("CARGO_MANIFEST_DIR")), "pack-escape");
        let error = write_content_pack(
            &root.join("bad.zip"),
            &[PackFile {
                path: "../outside.txt".to_string(),
                bytes: b"x".to_vec(),
            }],
        )
        .expect_err("escaping entry");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }
}
