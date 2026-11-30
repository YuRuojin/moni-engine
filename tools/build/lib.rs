//! The build executor crate. Contract types (plan, context, content index,
//! `build.json`, report, provider trait) live in `moni_core::build` so plugin
//! crates can implement providers without depending on this crate; here are
//! the executor that runs a plan and the generic content-pack step.

use moni_core::build::{
    BuildContext, BuildError, BuildProvider, BuildState, BuildStep, CONTENT_FILE, StepKind,
};
use moni_core::content::ContentSource;
use moni_core::pack::{PackFile, write_content_pack};

pub mod executor;

pub use executor::{
    collect_project_content, execute, export_directory_name, plan_from_providers,
    project_identifier,
};

/// Packs the staged content directory into `content.zip` and records every
/// entry in the content index. The pack is the last content step before
/// assembly, so every earlier step contributes through the staging
/// directory.
#[derive(Debug, Default)]
pub struct ContentPackProvider;

impl BuildProvider for ContentPackProvider {
    fn step(&self) -> BuildStep {
        BuildStep {
            id: "pack".to_string(),
            provider: "moni-build".to_string(),
            kind: StepKind::Pack,
            after: vec![
                "scripts".to_string(),
                "assets".to_string(),
                "scenes".to_string(),
            ],
            inputs: vec!["content/".to_string()],
            outputs: vec![CONTENT_FILE.to_string()],
        }
    }

    fn run(&self, context: &mut BuildContext, state: &mut BuildState) -> Result<(), BuildError> {
        let root = context.content_root();
        let files = read_staged_content(&root)?;
        if files.is_empty() {
            return Err(BuildError::new(
                "empty_content",
                "the content directory is empty; nothing would be exported",
            ));
        }
        let mut index = moni_core::build::ContentIndex::default();
        for file in &files {
            index.record(
                &file.path,
                &moni_core::build::sha256_hex(&file.bytes),
                file.bytes.len() as u64,
            );
        }
        let target = context.dist_path(CONTENT_FILE)?;
        write_content_pack(&target, &files).map_err(|error| {
            BuildError::new(
                "pack_failed",
                format!("could not write {CONTENT_FILE}: {error}"),
            )
        })?;
        state.content = index;
        Ok(())
    }
}

/// Reads every file below the staged content directory as pack files.
pub fn read_staged_content(root: &std::path::Path) -> Result<Vec<PackFile>, BuildError> {
    if !root.is_dir() {
        return Ok(Vec::new());
    }
    let source = moni_core::content::DirectoryContentSource::new(root, false).map_err(|error| {
        BuildError::new(
            "staging_unreadable",
            format!("could not open the staging content: {error}"),
        )
    })?;
    let mut files = Vec::new();
    for path in source.list("").map_err(|error| {
        BuildError::new(
            "staging_unreadable",
            format!("could not list the staging content: {error}"),
        )
    })? {
        let bytes = source.read(&path).map_err(|error| {
            BuildError::new(
                "staging_unreadable",
                format!("could not read staged file '{path}': {error}"),
            )
        })?;
        files.push(PackFile { path, bytes });
    }
    Ok(files)
}

/// Copies `files` (project content) into the staging content directory.
pub fn stage_files(context: &BuildContext, files: &[PackFile]) -> Result<(), BuildError> {
    for file in files {
        let target = context.content_path(&file.path)?;
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| {
                moni_core::build::io_build_error(
                    "could not create a content directory",
                    parent,
                    error,
                )
            })?;
        }
        std::fs::write(&target, &file.bytes).map_err(|error| {
            moni_core::build::io_build_error("could not stage content", &target, error)
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use moni_core::build::{BuildOptions, BuildRequest};

    fn request() -> BuildRequest {
        let root = moni_core::scratch::scratch_dir(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")),
            "pack-provider",
        );
        BuildRequest {
            project: moni_core::project::GameProject {
                format: moni_core::project::PROJECT_FORMAT.to_string(),
                version: moni_core::project::PROJECT_VERSION,
                name: "pack-test".to_string(),
                engine: env!("CARGO_PKG_VERSION").to_string(),
                profile: "minimal".to_string(),
                scene: "scenes/main.mnsc".to_string(),
                plugins: Vec::new(),
                patches: Vec::new(),
                dependencies: Default::default(),
                build: Default::default(),
            },
            project_root: root.clone(),
            target: moni_core::build::TARGET.to_string(),
            configuration: "release".to_string(),
            output_root: root.join("dist"),
            options: BuildOptions::default(),
        }
    }

    #[test]
    fn the_pack_step_records_and_writes_every_staged_file() {
        let request = request();
        let staging = request.output_root.join(".staging");
        let mut context = moni_core::build::BuildContext::new(request, &staging, 1024 * 1024);
        stage_files(
            &context,
            &[
                PackFile {
                    path: "scenes/main.mnsc".to_string(),
                    bytes: b"{\"format\":\"moni-scene\"}".to_vec(),
                },
                PackFile {
                    path: "build/main.js".to_string(),
                    bytes: b"function onTick() {}".to_vec(),
                },
            ],
        )
        .expect("stage");
        let mut state = BuildState::default();
        ContentPackProvider
            .run(&mut context, &mut state)
            .expect("pack");
        assert_eq!(state.content.entries.len(), 2);
        assert_eq!(state.content.entries[0].path, "build/main.js");
        let pack = moni_core::pack::PackContentSource::open(
            context.dist_path(CONTENT_FILE).expect("path"),
        )
        .expect("open pack");
        assert!(pack.exists("scenes/main.mnsc"));
        assert!(pack.exists("build/main.js"));
    }

    #[test]
    fn an_empty_content_directory_is_a_structured_error() {
        let request = request();
        let staging = request.output_root.join(".staging-empty");
        let mut context = moni_core::build::BuildContext::new(request, &staging, 1024);
        std::fs::create_dir_all(context.content_root()).expect("content dir");
        let mut state = BuildState::default();
        let error = ContentPackProvider
            .run(&mut context, &mut state)
            .expect_err("empty content");
        assert_eq!(error.code, "empty_content");
    }
}
