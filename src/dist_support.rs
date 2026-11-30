//! `moni dist` and `moni engine install`: produce an engine distribution
//! (the development tool, both export templates, the project template, the
//! TypeScript contract, and a hash manifest) and install one atomically.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The distribution manifest: every file with its SHA-256, so an install and
/// `moni doctor` can prove the tree is intact.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct EngineManifest {
    format: String,
    version: String,
    target: String,
    files: Vec<EngineFile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EngineFile {
    path: String,
    bytes: u64,
    sha256: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct EngineManifestLoose {
    format: String,
    version: String,
    target: String,
    files: Vec<EngineFile>,
}

const MANIFEST_FORMAT: &str = "moni-engine-distribution";

/// Runs `moni dist`.
pub fn dist_command(args: Vec<String>) -> anyhow::Result<()> {
    let mut output = None;
    let mut skip_build = false;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--output" => {
                index += 1;
                output =
                    Some(PathBuf::from(args.get(index).ok_or_else(|| {
                        anyhow::anyhow!("--output requires a path")
                    })?));
            }
            "--skip-build" => skip_build = true,
            unknown => bail!("unknown dist option '{unknown}'"),
        }
        index += 1;
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let version = moni_core::ENGINE_VERSION.to_string();
    let output = output.unwrap_or_else(|| {
        root.join("target")
            .join("dist")
            .join(format!("moni-{version}-windows-x86_64.zip"))
    });
    if !skip_build {
        let builds: [&[&str]; 2] = [
            &["build", "--release", "--bin", "moni"],
            &[
                "build",
                "--release",
                "--profile",
                "player",
                "--bin",
                "moni-player",
                "--no-default-features",
            ],
        ];
        for build in builds {
            let status = Command::new(env!("CARGO"))
                .args(build)
                .current_dir(&root)
                .status()
                .context("could not run cargo build")?;
            if !status.success() {
                bail!("cargo {} failed with {status}", build.join(" "));
            }
        }
    }
    let moni = artifact(&root, "release", "moni.exe")?;
    let player = artifact(&root, "player", "moni-player.exe")?;
    let staging = root
        .join("target")
        .join("dist")
        .join(format!(".staging-{}", std::process::id()));
    if staging.exists() {
        std::fs::remove_dir_all(&staging)?;
    }
    let files: Vec<(String, PathBuf)> = vec![
        ("bin/moni.exe".to_string(), moni),
        (
            "export-templates/windows-x86_64/release/player.exe".to_string(),
            player.clone(),
        ),
        (
            "export-templates/windows-x86_64/shipping/player.exe".to_string(),
            player,
        ),
        (
            "types/engine-api.d.ts".to_string(),
            root.join("examples/engine-api.d.ts"),
        ),
        (
            "schemas/capabilities.json".to_string(),
            write_capabilities(&staging)?,
        ),
        ("LICENSE".to_string(), root.join("LICENSE")),
        ("README.md".to_string(), root.join("README.md")),
    ];
    for (relative, source) in &files {
        let target = staging.join(relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(source, &target)
            .with_context(|| format!("could not copy {}", source.display()))?;
    }
    // The project template is copied into every installed engine.
    copy_tree(
        &root.join("templates/minimal-game"),
        &staging.join("templates/minimal-game"),
    )?;

    let manifest = EngineManifest {
        format: MANIFEST_FORMAT.to_string(),
        version: version.clone(),
        target: moni_core::build::TARGET.to_string(),
        files: collect(&staging)?,
    };
    std::fs::write(
        staging.join("engine.json"),
        serde_json::to_string_pretty(&manifest)? + "\n",
    )?;

    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = std::fs::File::create(&output)?;
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .last_modified_time(zip::DateTime::default())
        .unix_permissions(0o644);
    for entry in &manifest.files {
        let path = staging.join(&entry.path);
        zip.start_file(&entry.path, options)?;
        std::io::Write::write_all(&mut zip, &std::fs::read(&path)?)?;
    }
    zip.start_file("engine.json", options)?;
    std::io::Write::write_all(&mut zip, &std::fs::read(staging.join("engine.json"))?)?;
    zip.finish()?;
    std::fs::remove_dir_all(&staging)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "ok": true,
            "version": version,
            "output": output.display().to_string(),
            "files": manifest.files.len() + 1,
        }))?
    );
    Ok(())
}

/// Runs `moni engine install <zip>`.
pub fn engine_install(args: Vec<String>) -> anyhow::Result<()> {
    let Some(package) = args.first() else {
        bail!("engine install requires a distribution zip");
    };
    if args.len() > 1 {
        bail!("unknown engine install option '{}'", args[1]);
    }
    let install_root = engine_root()?;
    let result = install_into(Path::new(package), &install_root)?;
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}

/// Installs `package` under `install_root`, verifying every file first. Any
/// failure leaves the previous installation of that version untouched: the
/// tree is unpacked and checked in a temporary directory, then renamed.
pub fn install_into(package: &Path, install_root: &Path) -> anyhow::Result<Value> {
    std::fs::create_dir_all(install_root)?;
    let temporary = install_root.join(format!(".install-{}", std::process::id()));
    if temporary.exists() {
        std::fs::remove_dir_all(&temporary)?;
    }
    std::fs::create_dir_all(&temporary)?;
    let file = std::fs::File::open(package)
        .with_context(|| format!("could not open {}", package.display()))?;
    let mut archive = zip::ZipArchive::new(file)
        .with_context(|| format!("{} is not a distribution zip", package.display()))?;
    // Refuse escaping entry names before writing anything.
    for index in 0..archive.len() {
        let entry = archive.by_index(index)?;
        if entry.is_dir() {
            continue;
        }
        let name = entry
            .name()
            .map_err(|error| anyhow::anyhow!("unreadable entry name: {error}"))?
            .into_owned();
        if !moni_core::workspace::is_workspace_relative(&name) {
            bail!("the distribution contains an unsafe path '{name}'");
        }
    }
    let mut manifest: Option<EngineManifestLoose> = None;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        if entry.is_dir() {
            continue;
        }
        let name = entry
            .name()
            .map_err(|error| anyhow::anyhow!("unreadable entry name: {error}"))?
            .into_owned();
        let target = temporary.join(&name);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut bytes)?;
        if name == "engine.json" {
            manifest =
                Some(serde_json::from_slice(&bytes).with_context(|| {
                    format!("{} has an unparsable engine.json", package.display())
                })?);
        }
        std::fs::write(&target, &bytes)?;
    }
    let Some(manifest) = manifest else {
        bail!("{} has no engine.json", package.display());
    };
    if manifest.format != MANIFEST_FORMAT {
        bail!(
            "engine.json format '{}' is not '{MANIFEST_FORMAT}'",
            manifest.format
        );
    }
    // Every listed file must exist with the recorded digest.
    for entry in &manifest.files {
        let path = temporary.join(&entry.path);
        let bytes = std::fs::read(&path)
            .with_context(|| format!("the distribution is missing '{}'", entry.path))?;
        if bytes.len() as u64 != entry.bytes || moni_core::build::sha256_hex(&bytes) != entry.sha256
        {
            bail!(
                "the distribution file '{}' does not match engine.json",
                entry.path
            );
        }
    }
    let version_directory = install_root.join(&manifest.version);
    if version_directory.exists() {
        std::fs::remove_dir_all(&version_directory)?;
    }
    std::fs::rename(&temporary, &version_directory)?;
    Ok(json!({
        "ok": true,
        "version": manifest.version,
        "target": manifest.target,
        "installed": version_directory.display().to_string(),
        "files": manifest.files.len(),
    }))
}

/// `%LOCALAPPDATA%\Moni\engines` (or the platform equivalent).
pub fn engine_root() -> anyhow::Result<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_DATA_HOME").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .context("no user data directory (LOCALAPPDATA, XDG_DATA_HOME, or HOME) is set")?;
    Ok(base.join("Moni").join("engines"))
}

fn artifact(root: &Path, profile: &str, name: &str) -> anyhow::Result<PathBuf> {
    let path = root.join("target").join(profile).join(name);
    if !path.is_file() {
        bail!(
            "{} is missing; build it first (`cargo build --profile {} --bin {}`)",
            path.display(),
            profile,
            name.trim_end_matches(".exe")
        );
    }
    Ok(path)
}

fn write_capabilities(staging: &Path) -> anyhow::Result<PathBuf> {
    let path = staging.join("schemas/capabilities.json");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let capabilities = moni_core::protocol::capabilities();
    std::fs::write(&path, serde_json::to_string_pretty(&capabilities)? + "\n")?;
    Ok(path)
}

fn copy_tree(source: &Path, destination: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(destination)?;
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let target = destination.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn collect(root: &Path) -> anyhow::Result<Vec<EngineFile>> {
    let mut files = Vec::new();
    let mut pending = vec![(root.to_path_buf(), PathBuf::new())];
    while let Some((directory, relative)) = pending.pop() {
        for entry in std::fs::read_dir(&directory)? {
            let entry = entry?;
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let relative = relative.join(&name);
            if entry.file_type()?.is_dir() {
                pending.push((path, relative));
            } else {
                let bytes = std::fs::read(&path)?;
                files.push(EngineFile {
                    path: relative.to_string_lossy().replace('\\', "/"),
                    bytes: bytes.len() as u64,
                    sha256: moni_core::build::sha256_hex(&bytes),
                });
            }
        }
    }
    files.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(files)
}

/// Validates an installed engine tree against its manifest.
pub fn verify_installation(directory: &Path) -> anyhow::Result<Value> {
    let manifest: EngineManifestLoose =
        serde_json::from_str(&std::fs::read_to_string(directory.join("engine.json"))?)?;
    let mut mismatches = Vec::new();
    for entry in &manifest.files {
        let path = directory.join(&entry.path);
        match std::fs::read(&path) {
            Ok(bytes)
                if bytes.len() as u64 == entry.bytes
                    && moni_core::build::sha256_hex(&bytes) == entry.sha256 => {}
            Ok(_) => mismatches.push(entry.path.clone()),
            Err(_) => mismatches.push(entry.path.clone()),
        }
    }
    Ok(json!({
        "version": manifest.version,
        "target": manifest.target,
        "ok": mismatches.is_empty(),
        "mismatches": mismatches,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes a distribution zip with a correct manifest by hand, without
    /// building anything.
    fn write_distribution(root: &Path) -> PathBuf {
        let files = [
            ("bin/moni.exe", b"MZ moni".to_vec()),
            ("templates/minimal-game/game.mngp", b"{}".to_vec()),
        ];
        let manifest = EngineManifest {
            format: MANIFEST_FORMAT.to_string(),
            version: "9.9.9".to_string(),
            target: moni_core::build::TARGET.to_string(),
            files: files
                .iter()
                .map(|(path, bytes)| EngineFile {
                    path: (*path).to_string(),
                    bytes: bytes.len() as u64,
                    sha256: moni_core::build::sha256_hex(bytes),
                })
                .collect(),
        };
        let package = root.join("dist.zip");
        let file = std::fs::File::create(&package).expect("create zip");
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        for (path, bytes) in &files {
            zip.start_file(*path, options).expect("entry");
            std::io::Write::write_all(&mut zip, bytes).expect("write");
        }
        zip.start_file("engine.json", options)
            .expect("manifest entry");
        std::io::Write::write_all(
            &mut zip,
            serde_json::to_vec_pretty(&manifest)
                .expect("manifest json")
                .as_slice(),
        )
        .expect("write manifest");
        zip.finish().expect("finish");
        package
    }

    #[test]
    fn installations_are_verified_and_placed_by_version() {
        let root =
            moni_core::scratch::scratch_dir(Path::new(env!("CARGO_MANIFEST_DIR")), "dist-install");
        let package = write_distribution(&root);
        let install_root = root.join("engines");
        let report = install_into(&package, &install_root).expect("install");
        assert_eq!(report["ok"], json!(true), "{report}");
        assert_eq!(report["version"], json!("9.9.9"));
        let installed = install_root.join("9.9.9");
        assert!(installed.join("bin/moni.exe").is_file());
        assert!(installed.join("engine.json").is_file());

        let verified = verify_installation(&installed).expect("verify");
        assert_eq!(verified["ok"], json!(true), "{verified}");

        // A tampered file is reported, not silently ignored.
        std::fs::write(installed.join("bin/moni.exe"), b"tampered").expect("tamper");
        let verified = verify_installation(&installed).expect("verify");
        assert_eq!(verified["ok"], json!(false));
        assert_eq!(verified["mismatches"], json!(["bin/moni.exe"]));
    }

    #[test]
    fn a_package_without_a_manifest_is_rejected() {
        let root = moni_core::scratch::scratch_dir(
            Path::new(env!("CARGO_MANIFEST_DIR")),
            "dist-no-manifest",
        );
        let package = root.join("broken.zip");
        let file = std::fs::File::create(&package).expect("create zip");
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file("bin/moni.exe", zip::write::SimpleFileOptions::default())
            .expect("entry");
        std::io::Write::write_all(&mut zip, b"MZ").expect("write");
        zip.finish().expect("finish");
        let error = install_into(&package, &root.join("engines")).expect_err("no manifest");
        assert!(error.to_string().contains("engine.json"), "{error}");
        assert!(
            !root.join("engines").join(".install").exists(),
            "a rejected package leaves no partial tree"
        );
    }
}
