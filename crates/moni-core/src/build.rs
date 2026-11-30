//! Build contracts: the build plan, the staging context, the content index,
//! the `build.json` export manifest, the build report, and the provider
//! trait every build step implements. Plugin crates implement providers
//! (script compilation, asset cooking, platform packaging) against these
//! types alone; the executor that runs a plan lives in `tools/build`.

use std::fmt;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::profile::Profile;
use crate::project::GameProject;

/// The one export target this engine ships: a 64-bit Windows player.
pub const TARGET: &str = "windows-x86_64";

/// The two export configurations; every artifact path embeds the name.
pub const CONFIGURATIONS: [&str; 2] = ["release", "shipping"];

pub fn is_valid_configuration(name: &str) -> bool {
    CONFIGURATIONS.contains(&name)
}

pub const PLAN_FORMAT: &str = "moni-build-plan";
pub const MANIFEST_FORMAT: &str = "moni-build-manifest";
pub const MANIFEST_VERSION: u32 = 1;
/// The packed game content inside an export directory.
pub const CONTENT_FILE: &str = "content.zip";
/// The export manifest read by the player at startup.
pub const MANIFEST_FILE: &str = "build.json";
/// The machine-readable report `moni build` writes next to the outputs.
pub const REPORT_FILE: &str = "build-report.json";
/// Upper bound for one export directory; a larger output fails the build.
pub const MAX_OUTPUT_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// Structured build failure; codes are part of the contract in `sdk/build.md`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildError {
    pub code: String,
    pub message: String,
}

impl BuildError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for BuildError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for BuildError {}

/// The categories of build steps. Kinds fix execution semantics: script
/// compilation validates sources, asset cooking hashes everything it writes,
/// scene validation never writes project files, packing produces the content
/// archive, assembly produces the distributable directory, and verification
/// runs the finished artifacts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    ScriptCompile,
    AssetCook,
    SceneValidate,
    Pack,
    Assemble,
    Verify,
}

/// One build step. `id` is unique inside a plan, `provider` names the plugin
/// that executes it, `after` lists step IDs that must complete first, and
/// `inputs`/`outputs` name project-relative artifacts for dry runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildStep {
    pub id: String,
    pub provider: String,
    pub kind: StepKind,
    #[serde(default)]
    pub after: Vec<String>,
    #[serde(default)]
    pub inputs: Vec<String>,
    #[serde(default)]
    pub outputs: Vec<String>,
}

/// The serialized build plan: ordered steps with dependency edges.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildPlan {
    pub format: String,
    pub version: u32,
    pub project: String,
    pub target: String,
    pub configuration: String,
    pub steps: Vec<BuildStep>,
}

impl BuildPlan {
    pub fn new(
        project: impl Into<String>,
        target: impl Into<String>,
        configuration: impl Into<String>,
    ) -> Self {
        Self {
            format: PLAN_FORMAT.to_string(),
            version: MANIFEST_VERSION,
            project: project.into(),
            target: target.into(),
            configuration: configuration.into(),
            steps: Vec::new(),
        }
    }

    /// Validates and returns the steps in dependency order: duplicate IDs,
    /// unknown `after` references, and cycles are structured errors, and
    /// equal-rank steps keep declaration order so plans are byte-stable.
    pub fn sorted_steps(&self) -> Result<Vec<&BuildStep>, BuildError> {
        let mut seen = std::collections::BTreeSet::new();
        for step in &self.steps {
            if !seen.insert(step.id.as_str()) {
                return Err(BuildError::new(
                    "duplicate_step",
                    format!("step '{}' is declared twice", step.id),
                ));
            }
        }
        for step in &self.steps {
            for dependency in &step.after {
                if dependency == &step.id {
                    return Err(BuildError::new(
                        "cyclic_build_plan",
                        format!("step '{}' depends on itself", step.id),
                    ));
                }
                if !seen.contains(dependency.as_str()) {
                    return Err(BuildError::new(
                        "unknown_step_dependency",
                        format!("step '{}' depends on unknown step '{dependency}'", step.id),
                    ));
                }
            }
        }

        // Kahn's algorithm over the declaration order: every pass resolves
        // the currently-ready steps in declaration order, so equal-rank steps
        // keep their declared sequence and the result is byte-stable.
        let mut resolved = vec![false; self.steps.len()];
        let mut order: Vec<&BuildStep> = Vec::with_capacity(self.steps.len());
        let mut remaining = self.steps.len();
        while remaining > 0 {
            let mut progressed = false;
            for (index, step) in self.steps.iter().enumerate() {
                if resolved[index] {
                    continue;
                }
                let ready = step.after.iter().all(|dependency| {
                    self.steps
                        .iter()
                        .enumerate()
                        .any(|(other, candidate)| candidate.id == *dependency && resolved[other])
                });
                if ready {
                    resolved[index] = true;
                    order.push(step);
                    remaining -= 1;
                    progressed = true;
                }
            }
            if !progressed {
                let names: Vec<&str> = self
                    .steps
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| !resolved[*index])
                    .map(|(_, step)| step.id.as_str())
                    .collect();
                return Err(BuildError::new(
                    "cyclic_build_plan",
                    format!("the build plan contains a cycle among {names:?}"),
                ));
            }
        }
        Ok(order)
    }
}

/// Options of one `moni build` invocation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildOptions {
    /// Run the finished player's windowed self-check after assembly.
    pub verify: bool,
    /// Run the self-check inside Windows Sandbox instead of on this machine.
    pub sandbox: bool,
    /// Build twice and compare every output file hash.
    pub reproducible_check: bool,
}

/// Everything a build needs to know about the project being exported.
#[derive(Debug, Clone)]
pub struct BuildRequest {
    pub project: GameProject,
    pub project_root: PathBuf,
    pub target: String,
    pub configuration: String,
    pub output_root: PathBuf,
    pub options: BuildOptions,
}

/// The staging area of one build. Nothing is written into the output
/// directory until every step succeeded; the executor then moves the
/// finished `dist` tree into place in one step.
#[derive(Debug)]
pub struct BuildContext {
    pub request: BuildRequest,
    /// Root of the staging area (inside the output root, removed on failure).
    pub staging_dir: PathBuf,
    pub size_limit_bytes: u64,
    cancelled: AtomicBool,
}

impl BuildContext {
    pub fn new(
        request: BuildRequest,
        staging_dir: impl Into<PathBuf>,
        size_limit_bytes: u64,
    ) -> Self {
        Self {
            request,
            staging_dir: staging_dir.into(),
            size_limit_bytes,
            cancelled: AtomicBool::new(false),
        }
    }

    pub fn project(&self) -> &GameProject {
        &self.request.project
    }

    /// The staging area of this build.
    pub fn staging_dir(&self) -> &Path {
        &self.staging_dir
    }

    pub fn target(&self) -> &str {
        &self.request.target
    }

    pub fn configuration(&self) -> &str {
        &self.request.configuration
    }

    /// Directory whose files become the content archive.
    pub fn content_root(&self) -> PathBuf {
        self.staging_dir.join("content")
    }

    /// Directory that is moved into the output root on success.
    pub fn dist_root(&self) -> PathBuf {
        self.staging_dir.join("dist")
    }

    /// Scratch space for intermediates that are not part of the output.
    pub fn work_root(&self) -> PathBuf {
        self.staging_dir.join("work")
    }

    /// Marks the build cancelled; the next check between steps fails.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    /// Fails with `build_cancelled` once cancellation was requested.
    pub fn check_cancelled(&self) -> Result<(), BuildError> {
        if self.cancelled.load(Ordering::Acquire) {
            return Err(BuildError::new(
                "build_cancelled",
                "the build was cancelled",
            ));
        }
        Ok(())
    }

    /// A path inside the content directory; the directory is created.
    pub fn content_path(&self, relative: &str) -> Result<PathBuf, BuildError> {
        self.staging_path(self.content_root(), relative)
    }

    /// A path inside the dist directory; the directory is created.
    pub fn dist_path(&self, relative: &str) -> Result<PathBuf, BuildError> {
        self.staging_path(self.dist_root(), relative)
    }

    /// A path inside the work directory; the directory is created.
    pub fn work_path(&self, relative: &str) -> Result<PathBuf, BuildError> {
        self.staging_path(self.work_root(), relative)
    }

    /// A path inside the project being exported (read-only by convention).
    pub fn project_path(&self, relative: &str) -> Result<PathBuf, BuildError> {
        validate_relative(relative)?;
        Ok(self.request.project_root.join(relative))
    }

    fn staging_path(&self, root: PathBuf, relative: &str) -> Result<PathBuf, BuildError> {
        validate_relative(relative)?;
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| {
                io_build_error("could not create a staging directory", &path, error)
            })?;
        }
        Ok(path)
    }
}

/// The single workspace-relative path rule for build paths: no absolute
/// paths, drive prefixes, or parent components.
pub fn validate_relative(relative: &str) -> Result<(), BuildError> {
    let path = Path::new(relative);
    let forbidden = path.components().any(|component| {
        matches!(
            component,
            Component::Prefix(_) | Component::RootDir | Component::ParentDir
        )
    });
    if relative.trim().is_empty() || path.is_absolute() || forbidden {
        return Err(BuildError::new(
            "invalid_build_path",
            format!("'{relative}' is not a workspace-relative path"),
        ));
    }
    Ok(())
}

/// A structured error for a failed filesystem operation on a build path.
pub fn io_build_error(action: &str, path: &Path, error: std::io::Error) -> BuildError {
    BuildError::new(
        "io_error",
        format!("{action} '{}': {error}", path.display()),
    )
}

/// One content-index entry: a content-relative path with its SHA-256 and size.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContentEntry {
    pub path: String,
    pub sha256: String,
    pub size: u64,
}

/// The content index of one export, sorted by path so serialization is
/// deterministic regardless of the order steps produced files in.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContentIndex {
    #[serde(default)]
    pub entries: Vec<ContentEntry>,
}

impl ContentIndex {
    /// Adds or replaces an entry and keeps the list sorted by path.
    pub fn add(&mut self, entry: ContentEntry) {
        self.entries.retain(|existing| existing.path != entry.path);
        self.entries.push(entry);
        self.entries
            .sort_by(|left, right| left.path.cmp(&right.path));
    }

    /// Records a staged content file with its digest and size.
    pub fn record(&mut self, path: &str, sha256: &str, size: u64) {
        self.add(ContentEntry {
            path: path.to_string(),
            sha256: sha256.to_string(),
            size,
        });
    }

    pub fn get(&self, path: &str) -> Option<&ContentEntry> {
        self.entries.iter().find(|entry| entry.path == path)
    }

    /// SHA-256 over the canonical (sorted) JSON serialization of the index;
    /// the manifest and verification reference this digest.
    pub fn content_sha256(&self) -> Result<String, BuildError> {
        let canonical = serde_json::to_vec(self)
            .map_err(|error| BuildError::new("serialization_error", error.to_string()))?;
        Ok(hex(&Sha256::digest(&canonical)))
    }
}

/// The `build.json` manifest written into every export directory and read by
/// the player at startup.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct BuildManifest {
    pub format: String,
    pub version: u32,
    /// File-system safe project identifier (also the MSIX identity name).
    pub project: String,
    pub product_name: String,
    pub product_version: String,
    pub target: String,
    pub configuration: String,
    pub engine_version: String,
    /// Content-relative path of the scene the player loads first.
    pub entry_scene: String,
    pub content_file: String,
    pub content_sha256: String,
    pub content: ContentIndex,
    /// The runtime composition of the exported game.
    pub profile: Profile,
    /// `unsigned` or `authenticode`.
    pub signature: String,
    /// IDs of the steps that produced the export, in execution order.
    pub steps: Vec<String>,
}

impl BuildManifest {
    pub fn to_json(&self) -> Result<String, BuildError> {
        serde_json::to_string_pretty(self)
            .map(|serialized| serialized + "\n")
            .map_err(|error| BuildError::new("serialization_error", error.to_string()))
    }

    pub fn from_json(text: &str) -> Result<Self, BuildError> {
        let manifest: Self = serde_json::from_str(text)
            .map_err(|error| BuildError::new("invalid_build_manifest", error.to_string()))?;
        if manifest.format != MANIFEST_FORMAT {
            return Err(BuildError::new(
                "invalid_build_manifest",
                format!(
                    "build manifest format must be '{MANIFEST_FORMAT}', got '{}'",
                    manifest.format
                ),
            ));
        }
        if manifest.version != MANIFEST_VERSION {
            return Err(BuildError::new(
                "invalid_build_manifest",
                format!(
                    "unsupported build manifest version {}; expected {}",
                    manifest.version, MANIFEST_VERSION
                ),
            ));
        }
        Ok(manifest)
    }
}

/// One compiled game script: the TypeScript source and its JavaScript output
/// path inside the content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledScript {
    pub source: String,
    pub output: String,
}

/// Results the steps hand to each other.
#[derive(Debug, Default)]
pub struct BuildState {
    pub content: ContentIndex,
    pub compiled_scripts: Vec<CompiledScript>,
    /// Content-relative `.mnsc` path the player loads first.
    pub entry_scene: String,
}

/// A build step implementation. `step` is the descriptor the plan is built
/// from; `run` performs the work inside the staging context.
pub trait BuildProvider: Send + Sync {
    fn step(&self) -> BuildStep;
    fn run(&self, context: &mut BuildContext, state: &mut BuildState) -> Result<(), BuildError>;
}

/// One output file of a finished build, relative to the output root.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct OutputFile {
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
}

/// The scene-validation step: reads the project's entry scene through the
/// project content, migrates and validates it against the core component
/// registry, and records it as the export's entry scene. It writes nothing,
/// so a project whose scene is broken fails before any output exists.
#[derive(Debug, Default)]
pub struct SceneValidateProvider;

impl BuildProvider for SceneValidateProvider {
    fn step(&self) -> BuildStep {
        BuildStep {
            id: "scenes".to_string(),
            provider: "core".to_string(),
            kind: StepKind::SceneValidate,
            after: vec![],
            inputs: vec!["scenes/".to_string()],
            outputs: vec![],
        }
    }

    fn run(&self, context: &mut BuildContext, state: &mut BuildState) -> Result<(), BuildError> {
        context.check_cancelled()?;
        let entry = context.project().scene.clone();
        let source =
            crate::content::DirectoryContentSource::new(&context.request.project_root, false)
                .map_err(|error| {
                    BuildError::new(
                        "project_unreadable",
                        format!(
                            "could not open the project root {}: {error}",
                            context.request.project_root.display()
                        ),
                    )
                })?;
        let entities = crate::scene::validate_scene_from(&source, &entry).map_err(|error| {
            BuildError::new(
                "invalid_scene",
                format!("entry scene '{entry}' is invalid: {error:#}"),
            )
        })?;
        // Every scene the content includes must validate, not just the entry.
        let scenes = crate::content::ContentSource::list(&source, "scenes").unwrap_or_default();
        for path in scenes {
            if path.to_ascii_lowercase().ends_with(".mnsc") && path != entry {
                crate::scene::validate_scene_from(&source, &path).map_err(|error| {
                    BuildError::new(
                        "invalid_scene",
                        format!("scene '{path}' is invalid: {error:#}"),
                    )
                })?;
            }
        }
        let _ = entities;
        state.entry_scene = entry;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct StepReport {
    pub id: String,
    pub provider: String,
    pub ok: bool,
    /// Wall-clock duration in milliseconds.
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// The machine-readable build report, written on success and on failure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct BuildReport {
    pub ok: bool,
    pub project: String,
    pub target: String,
    pub configuration: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_sha256: Option<String>,
    #[serde(default)]
    pub steps: Vec<StepReport>,
    #[serde(default)]
    pub outputs: Vec<OutputFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl BuildReport {
    pub fn new(project: &str, target: &str, configuration: &str) -> Self {
        Self {
            ok: false,
            project: project.to_string(),
            target: target.to_string(),
            configuration: configuration.to_string(),
            content_sha256: None,
            steps: Vec::new(),
            outputs: Vec::new(),
            error: None,
        }
    }

    /// `ok` mirrors whether any step failed or a top-level error exists.
    pub fn finish(&mut self) {
        self.ok = self.error.is_none() && self.steps.iter().all(|step| step.ok);
    }
}

/// Lower-case hex of a digest.
pub fn hex(digest: &[u8]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The MSIX identity name for a project: [`project_identifier`] padded to
/// the three-character minimum the package schema requires.
pub fn msix_identity(name: &str) -> String {
    let mut identity = project_identifier(name);
    while identity.len() < 3 {
        identity.push('-');
    }
    // Trailing dashes are legal in the identity but read badly; use a
    // deterministic suffix instead.
    let identity = identity.trim_end_matches('-').to_string();
    if identity.len() >= 3 {
        identity
    } else {
        format!("{identity}-game")
    }
}

/// A file-system safe identifier derived from a project name: lower-case
/// ASCII letters, digits, and single dashes (the export executable name and
/// the MSIX identity name).
pub fn project_identifier(name: &str) -> String {
    let mut identifier = String::new();
    let mut last_dash = true;
    for character in name.chars() {
        if character.is_ascii_alphanumeric() {
            identifier.push(character.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash {
            identifier.push('-');
            last_dash = true;
        }
    }
    let identifier = identifier.trim_matches('-').to_string();
    if identifier.is_empty() {
        "game".to_string()
    } else {
        identifier
    }
}

/// SHA-256 of `bytes` as lower-case hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(id: &str, provider: &str, kind: StepKind, after: &[&str]) -> BuildStep {
        BuildStep {
            id: id.to_string(),
            provider: provider.to_string(),
            kind,
            after: after.iter().map(|entry| (*entry).to_string()).collect(),
            inputs: Vec::new(),
            outputs: Vec::new(),
        }
    }

    #[test]
    fn steps_sort_in_dependency_order_and_keep_declaration_order() {
        let mut plan = BuildPlan::new("demo", TARGET, "release");
        plan.steps = vec![
            step(
                "assemble",
                "platform.windows",
                StepKind::Assemble,
                &["cook", "compile"],
            ),
            step("cook", "core.assets", StepKind::AssetCook, &["compile"]),
            step("compile", "core.scripting", StepKind::ScriptCompile, &[]),
        ];
        let order: Vec<&str> = plan
            .sorted_steps()
            .expect("plan resolves")
            .into_iter()
            .map(|step| step.id.as_str())
            .collect();
        assert_eq!(order, vec!["compile", "cook", "assemble"]);
    }

    #[test]
    fn duplicate_ids_unknown_dependencies_and_cycles_are_structured_errors() {
        let mut plan = BuildPlan::new("demo", TARGET, "release");
        plan.steps = vec![
            step("a", "x", StepKind::Pack, &[]),
            step("a", "y", StepKind::Pack, &[]),
        ];
        assert_eq!(
            plan.sorted_steps().expect_err("duplicate").code,
            "duplicate_step"
        );

        let mut plan = BuildPlan::new("demo", TARGET, "release");
        plan.steps = vec![step(
            "compile",
            "core.scripting",
            StepKind::ScriptCompile,
            &["ghost"],
        )];
        assert_eq!(
            plan.sorted_steps().expect_err("unknown dependency").code,
            "unknown_step_dependency"
        );

        let mut plan = BuildPlan::new("demo", TARGET, "release");
        plan.steps = vec![
            step("a", "core.assets", StepKind::AssetCook, &["b"]),
            step("b", "core.assets", StepKind::AssetCook, &["a"]),
        ];
        assert_eq!(
            plan.sorted_steps().expect_err("cycle").code,
            "cyclic_build_plan"
        );

        let mut plan = BuildPlan::new("demo", TARGET, "release");
        plan.steps = vec![step("self", "core.assets", StepKind::AssetCook, &["self"])];
        assert_eq!(
            plan.sorted_steps().expect_err("self cycle").code,
            "cyclic_build_plan"
        );
    }

    #[test]
    fn plans_round_trip_through_json() {
        let mut plan = BuildPlan::new("demo", TARGET, "shipping");
        plan.steps = vec![
            step("compile", "core.scripting", StepKind::ScriptCompile, &[]),
            step(
                "assemble",
                "platform.windows",
                StepKind::Assemble,
                &["compile"],
            ),
        ];
        let serialized = serde_json::to_string_pretty(&plan).expect("serialize");
        let parsed: BuildPlan = serde_json::from_str(&serialized).expect("parse back");
        assert_eq!(parsed, plan);

        // Unknown fields are rejected so a plan written by a newer engine is
        // an error instead of silently losing information.
        let mut value: serde_json::Value = serde_json::from_str(&serialized).expect("value");
        value["futureField"] = serde_json::json!(true);
        assert!(serde_json::from_value::<BuildPlan>(value).is_err());
    }

    #[test]
    fn staging_paths_refuse_escapes_and_create_their_directories() {
        let root =
            crate::scratch::scratch_dir(Path::new(env!("CARGO_MANIFEST_DIR")), "build-context");
        let request = BuildRequest {
            project: crate::project::GameProject {
                format: "moni-game-project".into(),
                version: 1,
                name: "demo".into(),
                engine: "0.1.0".into(),
                profile: "minimal".into(),
                scene: "scenes/main.mnsc".into(),
                plugins: vec![],
                patches: vec![],
                dependencies: Default::default(),
                build: Default::default(),
            },
            project_root: root.clone(),
            target: TARGET.into(),
            configuration: "release".into(),
            output_root: root.clone(),
            options: BuildOptions::default(),
        };
        let context = BuildContext::new(request, root.join("staging"), 1024);
        let content = context
            .content_path("scripts/main.js")
            .expect("content path");
        assert_eq!(
            content,
            root.join("staging").join("content").join("scripts/main.js")
        );
        assert!(
            content.parent().expect("parent").is_dir(),
            "the directory exists"
        );
        assert!(context.content_path("").is_err());
        assert!(context.content_path("../outside").is_err());
        assert!(context.content_path("C:/outside").is_err());
        assert!(context.dist_path("game/readme.txt").is_ok());
        assert!(context.work_path("symbols/player.pdb").is_ok());
        assert_eq!(
            context
                .project_path("scenes/main.mnsc")
                .expect("project path"),
            root.join("scenes/main.mnsc")
        );
    }

    #[test]
    fn cancellation_fails_between_steps() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/no-staging");
        let request = BuildRequest {
            project: crate::project::GameProject {
                format: "moni-game-project".into(),
                version: 1,
                name: "demo".into(),
                engine: "0.1.0".into(),
                profile: "minimal".into(),
                scene: "scenes/main.mnsc".into(),
                plugins: vec![],
                patches: vec![],
                dependencies: Default::default(),
                build: Default::default(),
            },
            project_root: root.clone(),
            target: TARGET.into(),
            configuration: "release".into(),
            output_root: root,
            options: BuildOptions::default(),
        };
        let context = BuildContext::new(request, PathBuf::from("target/staging"), 0);
        context.check_cancelled().expect("not cancelled yet");
        context.cancel();
        assert_eq!(
            context.check_cancelled().expect_err("cancelled").code,
            "build_cancelled"
        );
    }

    #[test]
    fn content_index_stays_sorted_replaces_and_hashes_deterministically() {
        let mut index = ContentIndex::default();
        index.add(ContentEntry {
            path: "scenes/main.mnsc".to_string(),
            sha256: "aa".to_string(),
            size: 2,
        });
        index.record("build/main.js", "bb", 3);
        assert_eq!(
            index
                .entries
                .iter()
                .map(|entry| entry.path.as_str())
                .collect::<Vec<_>>(),
            vec!["build/main.js", "scenes/main.mnsc"],
            "entries sort by path regardless of insertion order"
        );
        index.record("build/main.js", "cc", 4);
        assert_eq!(index.entries.len(), 2, "recording again replaces the entry");
        assert_eq!(index.get("build/main.js").expect("entry").sha256, "cc");
        let first = index.content_sha256().expect("hash");
        let second = index.content_sha256().expect("hash");
        assert_eq!(first, second, "repeated hashing is byte-stable");
        let serialized = serde_json::to_string(&index).expect("serialize");
        assert_eq!(
            serde_json::from_str::<ContentIndex>(&serialized).expect("parse"),
            index
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    fn sample_manifest() -> BuildManifest {
        BuildManifest {
            format: MANIFEST_FORMAT.to_string(),
            version: MANIFEST_VERSION,
            project: "demo".to_string(),
            product_name: "Demo Game".to_string(),
            product_version: "0.2.0".to_string(),
            target: TARGET.to_string(),
            configuration: "shipping".to_string(),
            engine_version: "0.1.0".to_string(),
            entry_scene: "scenes/main.mnsc".to_string(),
            content_file: CONTENT_FILE.to_string(),
            content_sha256: "abc123".to_string(),
            content: ContentIndex::default(),
            profile: Profile::named("minimal").expect("minimal profile"),
            signature: "unsigned".to_string(),
            steps: vec!["compile".to_string(), "assemble".to_string()],
        }
    }

    #[test]
    fn build_manifest_round_trips_through_json() {
        let manifest = sample_manifest();
        let text = manifest.to_json().expect("serialize");
        let parsed = BuildManifest::from_json(&text).expect("parse");
        assert_eq!(parsed, manifest);
        assert!(text.starts_with('{') && text.ends_with("}\n"));
        assert!(
            text.contains("\"profile\""),
            "the runtime composition travels with the export"
        );
    }

    #[test]
    fn build_manifest_rejects_wrong_format_and_version() {
        let mut manifest = sample_manifest();
        manifest.format = "something-else".to_string();
        assert_eq!(
            BuildManifest::from_json(&manifest.to_json().expect("serialize"))
                .expect_err("wrong format")
                .code,
            "invalid_build_manifest"
        );
        let mut manifest = sample_manifest();
        manifest.version = 2;
        assert_eq!(
            BuildManifest::from_json(&manifest.to_json().expect("serialize"))
                .expect_err("future version")
                .code,
            "invalid_build_manifest"
        );
    }

    #[test]
    fn reports_track_failure_and_output_files() {
        let mut report = BuildReport::new("demo", TARGET, "release");
        report.steps.push(StepReport {
            id: "compile".to_string(),
            provider: "core.scripting".to_string(),
            ok: true,
            duration_ms: 12,
            error: None,
        });
        report.steps.push(StepReport {
            id: "cook".to_string(),
            provider: "core.assets".to_string(),
            ok: false,
            duration_ms: 3,
            error: Some("fbx parse failed".to_string()),
        });
        report.error = Some("fbx parse failed".to_string());
        report.finish();
        assert!(!report.ok, "a failed step fails the report");

        let mut report = BuildReport::new("demo", TARGET, "shipping");
        report.content_sha256 = Some("abc".to_string());
        report.outputs.push(OutputFile {
            path: "demo-windows-x86_64/content.zip".to_string(),
            bytes: 10,
            sha256: "cc".to_string(),
        });
        report.finish();
        assert!(report.ok, "all steps passing finishes ok");
        let serialized = serde_json::to_string_pretty(&report).expect("serialize");
        assert_eq!(
            serde_json::from_str::<BuildReport>(&serialized).expect("parse"),
            report
        );
    }
}
