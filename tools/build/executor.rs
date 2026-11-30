//! The build executor: runs an ordered plan of provider-owned steps inside a
//! staging directory, enforces the output size limit and cancellation, and
//! moves the finished export into place in one rename. Contracts (plan,
//! context, content index, manifest, report, provider trait) live in
//! `moni_core::build`; this crate only executes them.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use moni_core::build::{
    BuildContext, BuildError, BuildPlan, BuildProvider, BuildReport, BuildRequest, BuildState,
    MANIFEST_FILE, OutputFile, REPORT_FILE, StepReport, io_build_error, sha256_hex,
};
use moni_core::content::{ContentSource, DirectoryContentSource};

/// The export directory name: `<project>-<version>-<target>`.
pub fn export_directory_name(request: &BuildRequest) -> String {
    format!(
        "{}-{}-{}",
        moni_core::build::project_identifier(&request.project.name),
        request.project.build.product_version(),
        request.target
    )
}

pub use moni_core::build::project_identifier;

/// Builds the plan from the providers' step descriptors and returns it in
/// dependency order. A provider list whose steps conflict is an error.
pub fn plan_from_providers(
    request: &BuildRequest,
    providers: &[Box<dyn BuildProvider>],
) -> Result<BuildPlan, BuildError> {
    let mut plan = BuildPlan::new(
        request.project.name.clone(),
        request.target.clone(),
        request.configuration.clone(),
    );
    for provider in providers {
        plan.steps.push(provider.step());
    }
    plan.sorted_steps()?;
    Ok(plan)
}

/// Runs a build. On success the export directory is renamed into
/// `request.output_root`; on failure the staging directory is removed and no
/// export appears. The report is written into the output root either way.
pub fn execute(
    request: BuildRequest,
    providers: &[Box<dyn BuildProvider>],
) -> Result<BuildReport, BuildError> {
    let plan = plan_from_providers(&request, providers)?;
    let output_root = request.output_root.clone();
    fs::create_dir_all(&output_root)
        .map_err(|error| io_build_error("could not create the output root", &output_root, error))?;
    let staging = output_root.join(format!(".moni-build-{}", std::process::id()));
    if staging.exists() {
        fs::remove_dir_all(&staging).map_err(|error| {
            io_build_error("could not clear the previous staging area", &staging, error)
        })?;
    }
    let mut context = BuildContext::new(request, &staging, moni_core::build::MAX_OUTPUT_BYTES);
    fs::create_dir_all(context.staging_dir()).map_err(|error| {
        io_build_error(
            "could not create the staging area",
            context.staging_dir(),
            error,
        )
    })?;

    let mut report = BuildReport::new(
        &context.project().name,
        context.target(),
        context.configuration(),
    );
    let mut state = BuildState::default();
    let mut providers_by_id: BTreeMap<String, &dyn BuildProvider> = providers
        .iter()
        .map(|provider| (provider.step().id, provider.as_ref()))
        .collect();

    let outcome = run_steps(
        &plan,
        &mut context,
        &mut state,
        &mut report,
        &mut providers_by_id,
    )
    .and_then(|()| finish(&mut context, &mut state, &mut report));

    match outcome {
        Ok(outputs) => {
            report.outputs = outputs;
            report.content_sha256 = state.content.content_sha256().ok();
            report.finish();
            write_report(&output_root, &report)?;
            Ok(report)
        }
        Err(error) => {
            cleanup(context.staging_dir());
            report.error = Some(format!("{error}"));
            report.finish();
            write_report(&output_root, &report)?;
            Err(error)
        }
    }
}

fn run_steps(
    plan: &BuildPlan,
    context: &mut BuildContext,
    state: &mut BuildState,
    report: &mut BuildReport,
    providers: &mut BTreeMap<String, &dyn BuildProvider>,
) -> Result<(), BuildError> {
    for step in plan.sorted_steps()? {
        context.check_cancelled()?;
        let provider = providers.remove(&step.id).ok_or_else(|| {
            BuildError::new(
                "unknown_build_provider",
                format!("no provider is registered for step '{}'", step.id),
            )
        })?;
        let started = Instant::now();
        let result = provider.run(context, state);
        let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        match result {
            Ok(()) => report.steps.push(StepReport {
                id: step.id.clone(),
                provider: step.provider.clone(),
                ok: true,
                duration_ms,
                error: None,
            }),
            Err(error) => {
                report.steps.push(StepReport {
                    id: step.id.clone(),
                    provider: step.provider.clone(),
                    ok: false,
                    duration_ms,
                    error: Some(format!("{error}")),
                });
                return Err(error);
            }
        }
    }
    Ok(())
}

/// Writes `build.json`, checks the size limit, and moves the finished export
/// directory into place. Returns every output file with its digest.
fn finish(
    context: &mut BuildContext,
    state: &mut BuildState,
    report: &mut BuildReport,
) -> Result<Vec<OutputFile>, BuildError> {
    let export_name = export_directory_name(&context.request);
    let dist = context.dist_root();
    if !dist.is_dir() {
        return Err(BuildError::new(
            "missing_export_directory",
            "the assemble step did not produce a dist directory",
        ));
    }
    let profile = context
        .project()
        .profile()
        .map_err(|error| BuildError::new("invalid_profile", format!("{error:#}")))?;
    let manifest = moni_core::build::BuildManifest {
        format: moni_core::build::MANIFEST_FORMAT.to_string(),
        version: moni_core::build::MANIFEST_VERSION,
        project: project_identifier(&context.project().name),
        product_name: context
            .project()
            .build
            .product_name(&context.project().name)
            .to_string(),
        product_version: context.project().build.product_version().to_string(),
        target: context.target().to_string(),
        configuration: context.configuration().to_string(),
        engine_version: moni_core::ENGINE_VERSION.to_string(),
        entry_scene: state.entry_scene.clone(),
        content_file: moni_core::build::CONTENT_FILE.to_string(),
        content_sha256: state.content.content_sha256()?,
        content: state.content.clone(),
        profile,
        signature: "unsigned".to_string(),
        steps: report.steps.iter().map(|step| step.id.clone()).collect(),
    };
    let manifest_path = dist.join(MANIFEST_FILE);
    fs::write(&manifest_path, manifest.to_json()?).map_err(|error| {
        io_build_error("could not write the export manifest", &manifest_path, error)
    })?;

    let total = directory_size(&dist)?;
    if total > context.size_limit_bytes {
        return Err(BuildError::new(
            "output_too_large",
            format!(
                "the export is {total} bytes, above the {} byte limit",
                context.size_limit_bytes
            ),
        ));
    }

    let outputs = collect_outputs(&dist)?;
    let target = context.request.output_root.join(export_name);
    if target.exists() {
        fs::remove_dir_all(&target).map_err(|error| {
            io_build_error("could not replace the previous export", &target, error)
        })?;
    }
    fs::rename(&dist, &target)
        .map_err(|error| io_build_error("could not move the export into place", &target, error))?;
    cleanup(context.staging_dir());
    Ok(outputs)
}

fn write_report(output_root: &Path, report: &BuildReport) -> Result<(), BuildError> {
    let path = output_root.join(REPORT_FILE);
    let text = serde_json::to_string_pretty(report)
        .map_err(|error| BuildError::new("serialization_error", error.to_string()))?;
    fs::write(&path, text + "\n")
        .map_err(|error| io_build_error("could not write the build report", &path, error))
}

fn cleanup(staging: &Path) {
    let _ = fs::remove_dir_all(staging);
}

fn directory_size(root: &Path) -> Result<u64, BuildError> {
    let mut total = 0_u64;
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let entries = fs::read_dir(&directory)
            .map_err(|error| io_build_error("could not read the export", &directory, error))?;
        for entry in entries {
            let entry = entry
                .map_err(|error| io_build_error("could not read the export", &directory, error))?;
            let kind = entry.file_type().map_err(|error| {
                io_build_error("could not inspect the export", &entry.path(), error)
            })?;
            if kind.is_dir() {
                pending.push(entry.path());
            } else {
                total = total.saturating_add(
                    entry
                        .metadata()
                        .map_err(|error| {
                            io_build_error("could not measure the export", &entry.path(), error)
                        })?
                        .len(),
                );
            }
        }
    }
    Ok(total)
}

fn collect_outputs(root: &Path) -> Result<Vec<OutputFile>, BuildError> {
    let mut outputs = Vec::new();
    let mut pending = vec![(root.to_path_buf(), PathBuf::new())];
    while let Some((directory, relative)) = pending.pop() {
        let entries = fs::read_dir(&directory)
            .map_err(|error| io_build_error("could not read the export", &directory, error))?;
        for entry in entries {
            let entry = entry
                .map_err(|error| io_build_error("could not read the export", &directory, error))?;
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let relative_path = relative.join(&name);
            let kind = entry
                .file_type()
                .map_err(|error| io_build_error("could not inspect the export", &path, error))?;
            if kind.is_dir() {
                pending.push((path, relative_path));
            } else {
                let bytes = fs::read(&path)
                    .map_err(|error| io_build_error("could not read the export", &path, error))?;
                outputs.push(OutputFile {
                    path: relative_path.to_string_lossy().replace('\\', "/"),
                    bytes: bytes.len() as u64,
                    sha256: sha256_hex(&bytes),
                });
            }
        }
    }
    outputs.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(outputs)
}

/// The project files that become the export content: every file matching
/// `build.content.include` and not `build.content.exclude`, minus the
/// TypeScript sources (the script step replaces them with compiled
/// JavaScript).
pub fn collect_project_content(
    context: &BuildContext,
) -> Result<Vec<moni_core::pack::PackFile>, BuildError> {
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
    let mut files = Vec::new();
    for path in source.list("").map_err(|error| {
        BuildError::new(
            "project_unreadable",
            format!("could not list the project: {error}"),
        )
    })? {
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
        files.push(moni_core::pack::PackFile { path, bytes });
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_identifiers_are_file_system_safe() {
        assert_eq!(project_identifier("My Game"), "my-game");
        assert_eq!(project_identifier("minimal-game"), "minimal-game");
        assert_eq!(project_identifier("  Spaces  "), "spaces");
        assert_eq!(project_identifier("游戏"), "game");
        assert_eq!(project_identifier("a--b__c"), "a-b-c");
        assert_eq!(project_identifier(""), "game");
    }

    #[test]
    fn export_directories_carry_the_product_version_and_target() {
        let request = sample_request("Demo");
        assert_eq!(export_directory_name(&request), "demo-1.2.3-windows-x86_64");
    }

    fn sample_request(name: &str) -> BuildRequest {
        let root = moni_core::scratch::scratch_dir(
            Path::new(env!("CARGO_MANIFEST_DIR")),
            "build-executor",
        );
        let mut project = moni_core::project::GameProject {
            format: moni_core::project::PROJECT_FORMAT.to_string(),
            version: moni_core::project::PROJECT_VERSION,
            name: name.to_string(),
            engine: env!("CARGO_PKG_VERSION").to_string(),
            profile: "minimal".to_string(),
            scene: "scenes/main.mnsc".to_string(),
            plugins: Vec::new(),
            patches: Vec::new(),
            dependencies: Default::default(),
            build: Default::default(),
        };
        project.build.product.version = Some("1.2.3".to_string());
        BuildRequest {
            project,
            project_root: root.clone(),
            target: moni_core::build::TARGET.to_string(),
            configuration: "release".to_string(),
            output_root: root.join("dist"),
            options: Default::default(),
        }
    }
}
