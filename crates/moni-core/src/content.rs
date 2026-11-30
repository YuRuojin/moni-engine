//! The content source service: every file the engine reads or writes goes
//! through one [`ContentSource`], addressed by workspace-relative paths.
//! Development sessions use a [`DirectoryContentSource`] over the project
//! root; shipped games read a content pack and write user data to a second
//! directory source. No engine code resolves paths from the process working
//! directory.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use crate::workspace::{is_workspace_relative, write_file_atomic};

/// A content source shared between the session, plugins, and loader threads.
pub type SharedContent = Arc<dyn ContentSource>;

/// One immediate child of a directory inside a content source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentItem {
    /// Name inside its directory (no separators).
    pub name: String,
    pub is_dir: bool,
}

/// A readable, optionally writable tree of files addressed by
/// workspace-relative paths. Implementations are cheap to clone behind an
/// `Arc` and safe to read from loader threads.
pub trait ContentSource: std::fmt::Debug + Send + Sync {
    /// Reads a whole file.
    fn read(&self, path: &str) -> io::Result<Vec<u8>>;
    /// Atomically replaces (or creates) a file. Read-only sources fail with
    /// [`io::ErrorKind::PermissionDenied`].
    fn write(&self, path: &str, bytes: &[u8]) -> io::Result<()>;
    /// Whether a file (not a directory) exists.
    fn exists(&self, path: &str) -> bool;
    /// Size in bytes of an existing file.
    fn len(&self, path: &str) -> io::Result<u64>;
    /// Last modification time, when the source can report one.
    fn modified(&self, path: &str) -> io::Result<SystemTime>;
    /// The immediate children of a directory, sorted by name. An empty
    /// `dir` addresses the root.
    fn items(&self, dir: &str) -> io::Result<Vec<ContentItem>>;
    /// The absolute on-disk path of a file. Sources without a file behind
    /// every entry (content packs) fail with [`io::ErrorKind::Unsupported`].
    fn physical_path(&self, path: &str) -> io::Result<PathBuf>;

    /// Every file below a directory, as sorted workspace-relative paths.
    /// Built on [`ContentSource::items`]; an empty `dir` lists the root.
    fn list(&self, dir: &str) -> io::Result<Vec<String>> {
        let base = if dir.is_empty() {
            PathBuf::new()
        } else {
            PathBuf::from(dir.replace('\\', "/"))
        };
        let mut files = Vec::new();
        let mut pending = vec![base];
        while let Some(directory) = pending.pop() {
            for item in self.items(&directory.to_string_lossy().replace('\\', "/"))? {
                let relative = directory.join(&item.name);
                if item.is_dir {
                    pending.push(relative);
                } else {
                    files.push(relative.to_string_lossy().replace('\\', "/"));
                }
            }
        }
        // Directory traversal order is an implementation detail; callers get
        // one deterministic order over the whole tree.
        files.sort();
        Ok(files)
    }
}

/// A directory on disk as a content source. Paths are checked twice: the
/// shared lexical rule rejects absolute paths and parent components, and the
/// canonicalized target must stay inside the canonical root, so a symbolic
/// link cannot reach outside the tree either.
#[derive(Debug, Clone)]
pub struct DirectoryContentSource {
    root: PathBuf,
    canonical_root: PathBuf,
    writable: bool,
}

impl DirectoryContentSource {
    /// Opens `root`, which must be an existing directory.
    pub fn new(root: impl Into<PathBuf>, writable: bool) -> io::Result<Self> {
        let root = root.into();
        let canonical_root = fs::canonicalize(&root).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!(
                    "content root {} is not an accessible directory: {error}",
                    root.display()
                ),
            )
        })?;
        if !canonical_root.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("content root {} is not a directory", root.display()),
            ));
        }
        Ok(Self {
            root,
            canonical_root,
            writable,
        })
    }

    /// Opens `root`, creating it (and its parents) first when `writable`.
    /// The player's user data directory is created on first launch this way.
    pub fn create(root: impl Into<PathBuf>, writable: bool) -> io::Result<Self> {
        let root = root.into();
        if writable {
            fs::create_dir_all(&root).map_err(|error| {
                io::Error::new(
                    error.kind(),
                    format!(
                        "could not create the content root {}: {error}",
                        root.display()
                    ),
                )
            })?;
        }
        Self::new(root, writable)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn is_writable(&self) -> bool {
        self.writable
    }

    /// Validates the relative path and makes sure the resolved location is
    /// inside the canonical root. For a file that does not exist yet, the
    /// nearest existing ancestor is checked instead.
    fn resolve(&self, path: &str) -> io::Result<PathBuf> {
        if !is_workspace_relative(path) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("'{path}' is not a workspace-relative path"),
            ));
        }
        let target = self.root.join(path);
        let mut probe = target.as_path();
        while !probe.exists() {
            probe = probe
                .parent()
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no parent"))?;
        }
        let canonical = fs::canonicalize(probe).map_err(io::Error::other)?;
        if !canonical.starts_with(&self.canonical_root) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("'{path}' resolves outside the content root"),
            ));
        }
        Ok(target)
    }

    fn write_enabled(&self) -> io::Result<()> {
        if self.writable {
            Ok(())
        } else {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "this content source is read-only",
            ))
        }
    }
}

impl ContentSource for DirectoryContentSource {
    fn read(&self, path: &str) -> io::Result<Vec<u8>> {
        fs::read(self.resolve(path)?)
    }

    fn write(&self, path: &str, bytes: &[u8]) -> io::Result<()> {
        self.write_enabled()?;
        let target = self.resolve(path)?;
        let contents = std::str::from_utf8(bytes)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "text files must be UTF-8"))?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        write_file_atomic(&target, contents)
    }

    fn exists(&self, path: &str) -> bool {
        self.resolve(path).is_ok_and(|target| target.is_file())
    }

    fn len(&self, path: &str) -> io::Result<u64> {
        fs::metadata(self.resolve(path)?).map(|metadata| metadata.len())
    }

    fn modified(&self, path: &str) -> io::Result<SystemTime> {
        fs::metadata(self.resolve(path)?)?.modified()
    }

    fn items(&self, dir: &str) -> io::Result<Vec<ContentItem>> {
        // An empty path addresses the root itself.
        let start = if dir.is_empty() {
            self.root.clone()
        } else {
            self.resolve(dir)?
        };
        if !start.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("'{dir}' is not a directory"),
            ));
        }
        let mut entries: Vec<_> = fs::read_dir(&start)?.collect::<Result<_, _>>()?;
        entries.sort_by_key(|entry| entry.file_name());
        let mut items = Vec::with_capacity(entries.len());
        for entry in entries {
            let name = entry.file_name().into_string().map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidData, "file names must be valid UTF-8")
            })?;
            items.push(ContentItem {
                is_dir: entry.file_type()?.is_dir(),
                name,
            });
        }
        Ok(items)
    }

    fn physical_path(&self, path: &str) -> io::Result<PathBuf> {
        self.resolve(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::scratch_dir;

    fn source() -> (DirectoryContentSource, PathBuf) {
        let root = scratch_dir(Path::new(env!("CARGO_MANIFEST_DIR")), "content-source");
        fs::create_dir(root.join("scenes")).expect("seed scenes dir");
        fs::write(root.join("scenes/main.mnsc"), "{\"version\":2}").expect("seed scene");
        fs::create_dir(root.join("assets")).expect("seed assets dir");
        fs::write(root.join("assets/model.fbx"), b"binary").expect("seed asset");
        let source = DirectoryContentSource::new(&root, true).expect("open root");
        (source, root)
    }

    #[test]
    fn reads_writes_and_lists_inside_the_root() {
        let (source, _root) = source();
        assert_eq!(
            source.read("scenes/main.mnsc").expect("read"),
            b"{\"version\":2}"
        );
        assert!(source.exists("assets/model.fbx"));
        assert!(!source.exists("assets"));
        assert_eq!(source.len("assets/model.fbx").expect("len"), 6);
        assert!(source.modified("assets/model.fbx").is_ok());
        assert_eq!(
            source.list("").expect("list"),
            vec![
                "assets/model.fbx".to_string(),
                "scenes/main.mnsc".to_string()
            ]
        );
        assert_eq!(
            source.list("assets").expect("list subdir"),
            vec!["assets/model.fbx".to_string()]
        );
        assert!(source.physical_path("scenes/main.mnsc").is_ok());
        assert_eq!(
            source.items("").expect("items"),
            vec![
                ContentItem {
                    name: "assets".to_string(),
                    is_dir: true
                },
                ContentItem {
                    name: "scenes".to_string(),
                    is_dir: true
                },
            ]
        );
        assert_eq!(
            source.items("scenes").expect("items"),
            vec![ContentItem {
                name: "main.mnsc".to_string(),
                is_dir: false
            }]
        );
        assert_eq!(
            source
                .items("scenes/main.mnsc")
                .expect_err("not a directory")
                .kind(),
            io::ErrorKind::NotFound
        );

        source
            .write("saves/slot.json", b"{\"tick\":4}")
            .expect("write creates parent directories");
        assert_eq!(
            source.read("saves/slot.json").expect("read back"),
            b"{\"tick\":4}"
        );
    }

    #[test]
    fn paths_outside_the_root_are_rejected() {
        let (source, _root) = source();
        for path in ["", "   ", "../escape", "a/../../escape", "/abs", "C:/abs"] {
            assert!(source.read(path).is_err(), "read '{path}' must fail");
            assert!(
                source.write(path, b"x").is_err(),
                "write '{path}' must fail"
            );
        }
        assert!(source.list("..").is_err());
        assert!(source.list("").is_ok(), "the root itself lists");
    }

    #[test]
    fn non_utf8_writes_and_missing_files_are_errors() {
        let (source, _root) = source();
        let error = source
            .write("scenes/blob.bin", &[0xff, 0xfe])
            .expect_err("binary write");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(
            source.read("missing.txt").expect_err("missing").kind(),
            io::ErrorKind::NotFound
        );
        assert_eq!(
            source.list("missing-dir").expect_err("missing dir").kind(),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn read_only_sources_refuse_writes() {
        let (root_source, root) = source();
        drop(root_source);
        let source = DirectoryContentSource::new(&root, false).expect("open root");
        assert!(!source.is_writable());
        let error = source.write("scenes/new.txt", b"x").expect_err("read-only");
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(source.read("scenes/main.mnsc").is_ok());
    }

    #[test]
    fn the_root_must_be_an_existing_directory() {
        let missing = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/no-such-root");
        let _ = fs::remove_dir_all(&missing);
        assert!(DirectoryContentSource::new(&missing, true).is_err());
        let (_source, root) = source();
        let file = root.join("scenes/main.mnsc");
        assert!(DirectoryContentSource::new(&file, true).is_err());
    }
}
