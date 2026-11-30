//! The export content step: copies every project file that matches the
//! project's content globs into the staging content directory, minus the
//! TypeScript sources the script step replaces with compiled JavaScript.
//! Model files are exported as they are: `.fbx` and `.mnec` both load at
//! runtime, so `moni cook` stays an explicit conversion instead of a
//! mandatory build stage.

use moni_core::build::{
    BuildContext, BuildError, BuildProvider, BuildState, BuildStep, StepKind, io_build_error,
};
use moni_core::content::{ContentSource, DirectoryContentSource};

/// The asset content step (`core.assets`).
#[derive(Debug, Default)]
pub struct AssetContentProvider;

impl BuildProvider for AssetContentProvider {
    fn step(&self) -> BuildStep {
        BuildStep {
            id: "assets".to_string(),
            provider: "core.assets".to_string(),
            kind: StepKind::AssetCook,
            after: vec![],
            inputs: vec!["assets/".to_string()],
            outputs: vec!["assets/".to_string()],
        }
    }

    fn run(&self, context: &mut BuildContext, state: &mut BuildState) -> Result<(), BuildError> {
        context.check_cancelled()?;
        let (include, exclude) = context
            .project()
            .build
            .content_matchers()
            .map_err(|error| BuildError::new("invalid_content_globs", format!("{error:#}")))?;
        let source =
            DirectoryContentSource::new(&context.request.project_root, false).map_err(|error| {
                BuildError::new(
                    "project_unreadable",
                    format!(
                        "could not open the project root {}: {error}",
                        context.request.project_root.display()
                    ),
                )
            })?;
        let paths = source.list("").map_err(|error| {
            BuildError::new(
                "project_unreadable",
                format!("could not list the project: {error}"),
            )
        })?;
        state.content.entries.clear();
        for path in paths {
            context.check_cancelled()?;
            if !include.is_match(&path) || exclude.is_match(&path) {
                continue;
            }
            if path.to_ascii_lowercase().ends_with(".ts") {
                continue;
            }
            let bytes = source.read(&path).map_err(|error| {
                BuildError::new(
                    "project_unreadable",
                    format!("could not read project file '{path}': {error}"),
                )
            })?;
            let target = context.content_path(&path)?;
            std::fs::write(&target, &bytes).map_err(|error| {
                io_build_error("could not stage a content file", &target, error)
            })?;
            state.content.record(
                &path,
                &moni_core::build::sha256_hex(&bytes),
                bytes.len() as u64,
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn project_root() -> std::path::PathBuf {
        moni_core::scratch::scratch_dir(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")),
            "asset-step",
        )
    }

    fn request(root: &std::path::Path) -> moni_core::build::BuildRequest {
        moni_core::build::BuildRequest {
            project: moni_core::project::GameProject {
                format: moni_core::project::PROJECT_FORMAT.to_string(),
                version: moni_core::project::PROJECT_VERSION,
                name: "asset-step".to_string(),
                engine: env!("CARGO_PKG_VERSION").to_string(),
                profile: "minimal".to_string(),
                scene: "scenes/main.mnsc".to_string(),
                plugins: Vec::new(),
                patches: Vec::new(),
                dependencies: Default::default(),
                build: Default::default(),
            },
            project_root: root.to_path_buf(),
            target: moni_core::build::TARGET.to_string(),
            configuration: "release".to_string(),
            output_root: root.join("dist"),
            options: Default::default(),
        }
    }

    #[test]
    fn the_step_copies_matching_files_and_skips_typescript_and_excluded_paths() {
        let root = project_root();
        fs::create_dir_all(root.join("scenes")).expect("scenes");
        fs::create_dir_all(root.join("scripts")).expect("scripts");
        fs::create_dir_all(root.join("assets/source")).expect("assets");
        fs::write(root.join("scenes/main.mnsc"), b"{}").expect("scene");
        fs::write(root.join("scripts/main.ts"), b"let x: number = 1;").expect("ts");
        fs::write(root.join("assets/metadata.json"), b"{\"a\":1}").expect("asset");
        fs::write(root.join("assets/source/raw.psd"), b"psd").expect("excluded");
        let mut request = request(&root);
        request.project.build.content.exclude = vec!["assets/source/**".to_string()];
        let staging = root.join(".staging");
        let mut context = moni_core::build::BuildContext::new(request, &staging, 1 << 20);
        let mut state = BuildState::default();
        AssetContentProvider
            .run(&mut context, &mut state)
            .expect("run");

        assert!(context.content_root().join("scenes/main.mnsc").is_file());
        assert!(
            context
                .content_root()
                .join("assets/metadata.json")
                .is_file()
        );
        assert!(
            !context.content_root().join("scripts/main.ts").exists(),
            "TypeScript sources are compiled by the script step"
        );
        assert!(
            !context
                .content_root()
                .join("assets/source/raw.psd")
                .exists(),
            "excluded paths never reach the export"
        );
        assert_eq!(
            state
                .content
                .entries
                .iter()
                .map(|entry| entry.path.as_str())
                .collect::<Vec<_>>(),
            vec!["assets/metadata.json", "scenes/main.mnsc"]
        );
    }
}
