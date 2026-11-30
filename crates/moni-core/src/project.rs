use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::profile::{PluginManifest, Profile, ProfilePatch};

pub const PROJECT_FORMAT: &str = "moni-game-project";
pub const PROJECT_VERSION: u32 = 1;
pub const LOCK_FORMAT: &str = "moni-project-lock";
pub const LOCK_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GameProject {
    pub format: String,
    pub version: u32,
    pub name: String,
    pub engine: String,
    pub profile: String,
    pub scene: String,
    #[serde(default)]
    pub plugins: Vec<String>,
    #[serde(default)]
    pub patches: Vec<ProfilePatch>,
    #[serde(default)]
    pub dependencies: BTreeMap<String, ProjectDependency>,
    /// Export settings. Every field has a default, so projects without a
    /// `build` section build unchanged.
    #[serde(default)]
    pub build: BuildSettings,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectDependency {
    pub version: String,
}

/// Export settings of a game project (`game.mngp` → `build`). Missing
/// fields take the defaults of [`BuildSettings::default`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct BuildSettings {
    /// Export targets, for example `windows-x86_64`.
    pub targets: Vec<String>,
    /// `release` or `shipping`.
    pub configuration: String,
    pub product: ProductSettings,
    pub content: ContentSettings,
    /// `msix` (installer plus portable output) or `none` (portable only).
    pub installer: String,
    /// Address of the `.appinstaller` file used for updates; requires the
    /// `msix` installer.
    pub update_url: Option<String>,
}

impl Default for BuildSettings {
    fn default() -> Self {
        Self {
            targets: default_build_targets(),
            configuration: default_build_configuration(),
            product: ProductSettings::default(),
            content: ContentSettings::default(),
            installer: default_installer(),
            update_url: None,
        }
    }
}

/// Identity written into the exported executable and the installer.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ProductSettings {
    /// Display name; defaults to the project name.
    #[serde(default)]
    pub name: Option<String>,
    /// Semantic version; defaults to `0.1.0`.
    #[serde(default)]
    pub version: Option<String>,
    /// Publisher shown by the installer.
    #[serde(default)]
    pub publisher: Option<String>,
    /// Workspace-relative `.ico` file for the executable and the installer.
    #[serde(default)]
    pub icon: Option<String>,
}

/// The project files that become the content of the export.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ContentSettings {
    /// Glob patterns (relative to the project root) of files to export.
    #[serde(default = "default_content_include")]
    pub include: Vec<String>,
    /// Glob patterns excluded after `include`; `.ts` outputs and build
    /// caches never need to be listed, they are excluded on their own.
    #[serde(default)]
    pub exclude: Vec<String>,
}

impl Default for ContentSettings {
    fn default() -> Self {
        Self {
            include: default_content_include(),
            exclude: Vec::new(),
        }
    }
}

/// The default product version when a project declares none.
pub const DEFAULT_PRODUCT_VERSION: &str = "0.1.0";

/// Installers a build can produce.
pub const INSTALLERS: [&str; 2] = ["none", "msix"];

fn default_build_targets() -> Vec<String> {
    vec![crate::build::TARGET.to_string()]
}

fn default_build_configuration() -> String {
    "release".to_string()
}

fn default_installer() -> String {
    "msix".to_string()
}

fn default_content_include() -> Vec<String> {
    vec![
        "scenes/**".to_string(),
        "scripts/**".to_string(),
        "assets/**".to_string(),
    ]
}

impl BuildSettings {
    /// The product display name: the override, or the project name.
    pub fn product_name<'a>(&'a self, project_name: &'a str) -> &'a str {
        self.product
            .name
            .as_deref()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or(project_name)
    }

    /// The product version: the override, or the default.
    pub fn product_version(&self) -> &str {
        self.product
            .version
            .as_deref()
            .unwrap_or(DEFAULT_PRODUCT_VERSION)
    }

    /// The four-part version MSIX requires (`Major.Minor.Build.Revision`)
    /// for a semantic version; the revision is always 0.
    pub fn msix_version(&self) -> anyhow::Result<String> {
        let version = semver::Version::parse(self.product_version()).map_err(|error| {
            anyhow::anyhow!(
                "build.product.version '{}' is not a semantic version: {error}",
                self.product_version()
            )
        })?;
        for (name, part) in [
            ("major", version.major),
            ("minor", version.minor),
            ("patch", version.patch),
        ] {
            if part > u16::MAX as u64 {
                anyhow::bail!(
                    "build.product.version has a {name} part above 65535, which MSIX cannot store"
                );
            }
        }
        Ok(format!(
            "{}.{}.{}.0",
            version.major, version.minor, version.patch
        ))
    }

    /// Builds the include/exclude matchers for the content globs.
    pub fn content_matchers(&self) -> anyhow::Result<(globset::GlobSet, globset::GlobSet)> {
        let include = compile_globs("build.content.include", &self.content.include)?;
        let exclude = compile_globs("build.content.exclude", &self.content.exclude)?;
        Ok((include, exclude))
    }

    fn validate(&self) -> anyhow::Result<()> {
        if self.targets.is_empty() {
            bail!("build.targets must list at least one target");
        }
        for target in &self.targets {
            if target != crate::build::TARGET {
                bail!(
                    "unsupported export target '{target}'; this engine exports {}",
                    crate::build::TARGET
                );
            }
        }
        if !crate::build::is_valid_configuration(&self.configuration) {
            bail!(
                "build.configuration must be one of {:?}, got '{}'",
                crate::build::CONFIGURATIONS,
                self.configuration
            );
        }
        if !INSTALLERS.contains(&self.installer.as_str()) {
            bail!(
                "build.installer must be one of {INSTALLERS:?}, got '{}'",
                self.installer
            );
        }
        if self.update_url.is_some() && self.installer != "msix" {
            bail!("build.updateUrl requires build.installer = \"msix\"");
        }
        if let Some(name) = &self.product.name
            && name.trim().is_empty()
        {
            bail!("build.product.name must not be empty");
        }
        self.msix_version()?;
        if let Some(icon) = &self.product.icon {
            validate_relative_path(icon, "build.product.icon")?;
            if !icon.to_ascii_lowercase().ends_with(".ico") {
                bail!("build.product.icon must point at a .ico file, got '{icon}'");
            }
        }
        if self.content.include.is_empty() {
            bail!("build.content.include must list at least one glob");
        }
        self.content_matchers()?;
        Ok(())
    }
}

/// Compiles glob patterns into one matcher; a malformed pattern is an error
/// that names the field.
fn compile_globs(field: &str, patterns: &[String]) -> anyhow::Result<globset::GlobSet> {
    let mut builder = globset::GlobSetBuilder::new();
    for pattern in patterns {
        let glob = globset::GlobBuilder::new(pattern)
            .literal_separator(true)
            .build()
            .with_context(|| format!("{field} pattern '{pattern}' is not a valid glob"))?;
        builder.add(glob);
    }
    builder
        .build()
        .with_context(|| format!("{field} could not be compiled"))
}

impl GameProject {
    pub fn load(root: &Path) -> anyhow::Result<Self> {
        let path = root.join("game.mngp");
        let contents = fs::read_to_string(&path)
            .with_context(|| format!("could not read project {}", path.display()))?;
        let project: Self = serde_json::from_str(&contents)
            .with_context(|| format!("could not parse project {}", path.display()))?;
        project.validate()?;
        Ok(project)
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        if self.format != PROJECT_FORMAT {
            bail!("project format must be '{PROJECT_FORMAT}'");
        }
        if self.version != PROJECT_VERSION {
            bail!("unsupported project version {}; expected 1", self.version);
        }
        if self.name.trim().is_empty() {
            bail!("project name must not be empty");
        }
        if self.engine != crate::ENGINE_VERSION {
            bail!(
                "project requires engine {} but current engine is {}",
                self.engine,
                crate::ENGINE_VERSION
            );
        }
        validate_relative_path(&self.scene, "scene")?;
        self.build.validate()?;
        for (id, dependency) in &self.dependencies {
            crate::profile::validate_version_requirement(&dependency.version)
                .with_context(|| format!("dependency '{id}' has an invalid version requirement"))?;
        }
        Profile::named(&self.profile)?;
        Ok(())
    }

    pub fn profile(&self) -> anyhow::Result<Profile> {
        let mut profile = Profile::named(&self.profile)?;
        profile.plugins = self.plugins.clone();
        profile.patches = self.patches.clone();
        Ok(profile)
    }

    /// Validates declared direct dependency version constraints against the
    /// resolved effective profile manifest versions.
    pub fn check_direct_dependencies(
        &self,
        effective: &crate::profile::EffectiveProfile,
    ) -> anyhow::Result<()> {
        for (id, dependency) in &self.dependencies {
            let Some(manifest) = effective.manifests().find(|m| m.id == *id) else {
                bail!(
                    "project depends on plugin '{id}' version '{}' but it is not in the effective profile",
                    dependency.version
                );
            };
            if !crate::profile::version_matches(&dependency.version, &manifest.version)? {
                bail!(
                    "project depends on plugin '{id}' version {} but the profile resolves '{}'",
                    dependency.version,
                    manifest.version
                );
            }
        }
        Ok(())
    }

    pub fn scene_path(&self, root: &Path) -> anyhow::Result<PathBuf> {
        validate_relative_path(&self.scene, "scene")?;
        Ok(root.join(&self.scene))
    }

    pub fn lock_value(
        &self,
        registry: &crate::profile::PluginRegistrySource,
    ) -> anyhow::Result<Value> {
        let effective = self
            .profile()?
            .resolve(&crate::profile::Target::current(), registry)?;
        let plugins: serde_json::Map<String, Value> = effective
            .manifests()
            .map(|manifest| {
                (
                    manifest.id.clone(),
                    json!({
                        "version": manifest.version,
                        "apiVersion": manifest.api_version,
                        "permissions": manifest.permissions,
                        "resources": manifest.resources,
                        "integrity": manifest_integrity(manifest),
                    }),
                )
            })
            .collect();
        Ok(json!({
            "format": LOCK_FORMAT,
            "version": LOCK_VERSION,
            "engine": self.engine,
            "profile": self.profile,
            "plugins": plugins,
            "directDependencies": self.dependencies,
        }))
    }

    pub fn write_lockfile(
        &self,
        root: &Path,
        registry: &crate::profile::PluginRegistrySource,
    ) -> anyhow::Result<()> {
        let value = self.lock_value(registry)?;
        let path = root.join("moni.lock");
        if path.is_file() {
            fs::copy(&path, root.join("moni.lock.backup"))?;
        }
        crate::workspace::write_file_atomic(
            &path,
            &(serde_json::to_string_pretty(&value)? + "\n"),
        )?;
        Ok(())
    }

    pub fn rollback_lockfile(
        &self,
        root: &Path,
        registry: &crate::profile::PluginRegistrySource,
    ) -> anyhow::Result<()> {
        let backup = root.join("moni.lock.backup");
        if !backup.is_file() {
            bail!("no lockfile backup exists");
        }
        fs::copy(&backup, root.join("moni.lock"))?;
        self.check_lockfile(root, registry)
    }

    pub fn permission_diff(
        &self,
        root: &Path,
        registry: &crate::profile::PluginRegistrySource,
    ) -> anyhow::Result<Value> {
        let expected = self.lock_value(registry)?;
        let path = root.join("moni.lock");
        let actual: Value = if path.is_file() {
            serde_json::from_str(&fs::read_to_string(&path)?)
                .with_context(|| format!("could not parse lockfile {}", path.display()))?
        } else {
            json!({ "plugins": {} })
        };
        let mut added = BTreeMap::<String, BTreeSet<String>>::new();
        let mut removed = BTreeMap::<String, BTreeSet<String>>::new();
        let expected_plugins = expected["plugins"].as_object().cloned().unwrap_or_default();
        let actual_plugins = actual["plugins"].as_object().cloned().unwrap_or_default();
        let ids: BTreeSet<String> = expected_plugins
            .keys()
            .chain(actual_plugins.keys())
            .cloned()
            .collect();
        for id in ids {
            let expected_permissions = plugin_permissions(expected_plugins.get(&id));
            let actual_permissions = plugin_permissions(actual_plugins.get(&id));
            let added_set: BTreeSet<String> = expected_permissions
                .difference(&actual_permissions)
                .cloned()
                .collect();
            let removed_set: BTreeSet<String> = actual_permissions
                .difference(&expected_permissions)
                .cloned()
                .collect();
            if !added_set.is_empty() {
                added.insert(id.clone(), added_set);
            }
            if !removed_set.is_empty() {
                removed.insert(id.clone(), removed_set);
            }
        }
        Ok(json!({ "added": added, "removed": removed }))
    }

    pub fn check_lockfile(
        &self,
        root: &Path,
        registry: &crate::profile::PluginRegistrySource,
    ) -> anyhow::Result<()> {
        let path = root.join("moni.lock");
        let contents = fs::read_to_string(&path)
            .with_context(|| format!("could not read project lockfile {}", path.display()))?;
        let actual: Value = serde_json::from_str(&contents)
            .with_context(|| format!("could not parse lockfile {}", path.display()))?;
        let expected = self.lock_value(registry)?;
        if actual != expected {
            bail!("moni.lock is stale or incompatible; run moni doctor --update-lock");
        }
        Ok(())
    }
}

fn manifest_integrity(manifest: &PluginManifest) -> String {
    let serialized = serde_json::to_vec(manifest).expect("manifest serialization cannot fail");
    let digest = Sha256::digest(&serialized);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn plugin_permissions(plugin: Option<&Value>) -> BTreeSet<String> {
    plugin
        .and_then(|plugin| plugin["permissions"].as_array())
        .map(|permissions| {
            permissions
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

pub fn copy_template(source: &Path, destination: &Path) -> anyhow::Result<()> {
    if destination.exists() {
        let mut entries = fs::read_dir(destination)
            .with_context(|| format!("could not inspect {}", destination.display()))?;
        if entries.next().is_some() {
            bail!(
                "project destination must be empty: {}",
                destination.display()
            );
        }
    }
    copy_directory(source, destination)
}

fn copy_directory(source: &Path, destination: &Path) -> anyhow::Result<()> {
    fs::create_dir_all(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let source_path = entry.path();
        let destination_path = destination.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_directory(&source_path, &destination_path)?;
        } else {
            fs::copy(&source_path, &destination_path)?;
        }
    }
    Ok(())
}

fn validate_relative_path(value: &str, field: &str) -> anyhow::Result<()> {
    if value.is_empty() {
        bail!("project {field} path must not be empty");
    }
    if !crate::workspace::is_workspace_relative(value) {
        bail!("project {field} path must stay inside the project");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Test manifest table: tests may name concrete plugins; production code
    /// goes through the composition root's table.
    fn test_registry() -> crate::profile::PluginRegistrySource {
        static MANIFESTS: std::sync::OnceLock<Vec<crate::profile::PluginManifest>> =
            std::sync::OnceLock::new();
        crate::profile::PluginRegistrySource::new(MANIFESTS.get_or_init(|| {
            let module = |domain: crate::profile::ModuleDomain| crate::profile::ModuleDescriptor {
                domain,
                platforms: vec![],
                architectures: vec![],
                configurations: vec![],
            };
            vec![
                crate::profile::PluginManifest {
                    id: "core.scripting".into(),
                    version: "0.1.0".into(),
                    api_version: crate::profile::PLUGIN_API_VERSION,
                    dependencies: vec![],
                    conflicts: vec![],
                    permissions: vec!["script.execute".into()],
                    resources: vec![],
                    modules: vec![module(crate::profile::ModuleDomain::Runtime)],
                },
                crate::profile::PluginManifest {
                    id: "core.simulation".into(),
                    version: "0.1.0".into(),
                    api_version: crate::profile::PLUGIN_API_VERSION,
                    dependencies: vec![],
                    conflicts: vec![],
                    permissions: vec!["script.execute".into()],
                    resources: vec![],
                    modules: vec![module(crate::profile::ModuleDomain::Runtime)],
                },
                crate::profile::PluginManifest {
                    id: "core.render".into(),
                    version: "0.1.0".into(),
                    api_version: crate::profile::PLUGIN_API_VERSION,
                    dependencies: vec![],
                    conflicts: vec![],
                    permissions: vec!["gpu.create".into()],
                    resources: vec![],
                    modules: vec![module(crate::profile::ModuleDomain::Runtime)],
                },
                crate::profile::PluginManifest {
                    id: "core.fbx".into(),
                    version: "0.1.0".into(),
                    api_version: crate::profile::PLUGIN_API_VERSION,
                    dependencies: vec![],
                    conflicts: vec![],
                    permissions: vec!["asset.read.workspace".into()],
                    resources: vec![],
                    modules: vec![module(crate::profile::ModuleDomain::Runtime)],
                },
            ]
        }))
    }

    fn sample_project() -> GameProject {
        GameProject {
            format: PROJECT_FORMAT.to_string(),
            version: PROJECT_VERSION,
            name: "sample".to_string(),
            engine: env!("CARGO_PKG_VERSION").to_string(),
            profile: "default".to_string(),
            scene: "scenes/main.mnsc".to_string(),
            plugins: Vec::new(),
            patches: Vec::new(),
            dependencies: BTreeMap::new(),
            build: BuildSettings::default(),
        }
    }

    #[test]
    fn build_settings_default_and_validate() {
        // A project without a `build` section parses with the defaults.
        let mut project = sample_project();
        project.build = BuildSettings::default();
        project.validate().expect("defaults are valid");
        assert_eq!(project.build.targets, vec![crate::build::TARGET]);
        assert_eq!(project.build.configuration, "release");
        assert_eq!(project.build.installer, "msix");
        assert_eq!(project.build.product_name("sample"), "sample");
        assert_eq!(project.build.product_version(), "0.1.0");
        assert_eq!(project.build.msix_version().expect("version"), "0.1.0.0");

        let json = serde_json::to_value(&project).expect("serialize");
        assert!(json.get("build").is_some(), "the build section is written");
        let parsed: GameProject = serde_json::from_value(json).expect("parse");
        assert_eq!(parsed.build, BuildSettings::default());

        let mut without = serde_json::to_value(&project).expect("serialize");
        without.as_object_mut().expect("object").remove("build");
        let parsed: GameProject = serde_json::from_value(without).expect("parse");
        assert_eq!(parsed.build, BuildSettings::default());

        // Overrides are honoured.
        project.build.product.name = Some("My Game".to_string());
        project.build.product.version = Some("1.2.3".to_string());
        project.build.configuration = "shipping".to_string();
        project.build.installer = "none".to_string();
        project.validate().expect("valid overrides");
        assert_eq!(project.build.product_name("sample"), "My Game");
        assert_eq!(project.build.msix_version().expect("version"), "1.2.3.0");

        // Invalid values are rejected with a message naming the field.
        let mut broken = sample_project();
        broken.build.targets = vec!["linux-arm64".to_string()];
        assert!(
            broken
                .validate()
                .unwrap_err()
                .to_string()
                .contains("target")
        );
        let mut broken = sample_project();
        broken.build.configuration = "debug".to_string();
        assert!(
            broken
                .validate()
                .unwrap_err()
                .to_string()
                .contains("configuration")
        );
        let mut broken = sample_project();
        broken.build.installer = "dmg".to_string();
        assert!(
            broken
                .validate()
                .unwrap_err()
                .to_string()
                .contains("installer")
        );
        let mut broken = sample_project();
        broken.build.installer = "none".to_string();
        broken.build.update_url = Some("https://example.com/game.appinstaller".to_string());
        assert!(
            broken
                .validate()
                .unwrap_err()
                .to_string()
                .contains("updateUrl")
        );
        let mut broken = sample_project();
        broken.build.product.version = Some("one.two.three".to_string());
        assert!(
            broken
                .validate()
                .unwrap_err()
                .to_string()
                .contains("version")
        );
        let mut broken = sample_project();
        broken.build.product.version = Some("70000.0.0".to_string());
        assert!(broken.validate().unwrap_err().to_string().contains("65535"));
        let mut broken = sample_project();
        broken.build.product.icon = Some("../logo.ico".to_string());
        assert!(broken.validate().unwrap_err().to_string().contains("icon"));
        let mut broken = sample_project();
        broken.build.product.icon = Some("assets/logo.png".to_string());
        assert!(broken.validate().unwrap_err().to_string().contains(".ico"));
        let mut broken = sample_project();
        broken.build.content.include = Vec::new();
        assert!(
            broken
                .validate()
                .unwrap_err()
                .to_string()
                .contains("include")
        );
        let mut broken = sample_project();
        broken.build.content.include = vec!["scenes/**".to_string(), "[invalid".to_string()];
        assert!(
            broken
                .validate()
                .unwrap_err()
                .to_string()
                .contains("include")
        );
        assert!(serde_json::from_value::<BuildSettings>(json!({ "unknown": 1 })).is_err());
    }

    #[test]
    fn content_matchers_follow_include_and_exclude_globs() {
        let mut settings = BuildSettings::default();
        settings.content.exclude = vec!["assets/**/source/**".to_string(), "**/*.psd".to_string()];
        let (include, exclude) = settings.content_matchers().expect("compile");
        let is_content = |path: &str| include.is_match(path) && !exclude.is_match(path);
        assert!(is_content("scenes/main.mnsc"));
        assert!(is_content("scripts/ui/panel.ts"));
        assert!(is_content("assets/models/hero.fbx"));
        assert!(!is_content("game.mngp"), "project files are not content");
        assert!(
            !is_content("scriptsx/other.ts"),
            "globs do not cross separators"
        );
        assert!(!is_content("assets/textures/source/rock.psd"));
        assert!(
            !is_content("assets/concept.psd"),
            "exclude wins over include"
        );
    }

    /// A fresh scratch directory inside the crate's ignored target directory.
    fn temp_root(label: &str) -> PathBuf {
        crate::scratch::scratch_dir(Path::new(env!("CARGO_MANIFEST_DIR")), label)
    }

    #[test]
    fn lockfile_roundtrip_detects_drift_and_rolls_back() {
        let project = sample_project();
        let root = temp_root("lockfile");
        project
            .write_lockfile(&root, &test_registry())
            .expect("write lockfile");
        project
            .write_lockfile(&root, &test_registry())
            .expect("rewrite creates a backup");
        project
            .check_lockfile(&root, &test_registry())
            .expect("fresh lockfile passes");

        let mut drifted = project.lock_value(&test_registry()).expect("lock value");
        drifted["plugins"]["core.render"]["permissions"] = json!([]);
        fs::write(
            root.join("moni.lock"),
            serde_json::to_string_pretty(&drifted).expect("serialize drift") + "\n",
        )
        .expect("write drifted lockfile");
        assert!(project.check_lockfile(&root, &test_registry()).is_err());

        project
            .rollback_lockfile(&root, &test_registry())
            .expect("rollback");
        project
            .check_lockfile(&root, &test_registry())
            .expect("rollback restores the lockfile");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn permission_diff_reports_added_permissions() {
        let project = sample_project();
        let root = temp_root("diff");
        let mut stale = project.lock_value(&test_registry()).expect("lock value");
        stale["plugins"]["core.render"]["permissions"] = json!([]);
        fs::write(
            root.join("moni.lock"),
            serde_json::to_string_pretty(&stale).expect("serialize stale") + "\n",
        )
        .expect("write stale lockfile");
        let diff = project
            .permission_diff(&root, &test_registry())
            .expect("permission diff");
        let added = diff["added"]["core.render"].as_array().expect("added list");
        assert!(
            added.contains(&json!("gpu.create")),
            "expected gpu.create in added permissions, got {added:?}"
        );
        assert!(
            diff["removed"]
                .as_object()
                .expect("removed object")
                .is_empty()
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn project_paths_must_stay_inside_the_project() {
        let mut project = sample_project();
        project.scene = "../outside.mnsc".to_string();
        assert!(project.validate().is_err());
        project.scene = "C:/outside.mnsc".to_string();
        assert!(project.validate().is_err());
        project.scene = "scenes/main.mnsc".to_string();
        project.validate().expect("relative scene passes");
    }

    #[test]
    fn direct_dependency_constraints_are_checked_against_the_profile() {
        let effective = sample_project()
            .profile()
            .expect("default profile")
            .resolve(&crate::profile::Target::current(), &test_registry())
            .expect("resolve default");

        let mut project = sample_project();
        project.dependencies.insert(
            "core.render".to_string(),
            ProjectDependency {
                version: ">=0.1.0".to_string(),
            },
        );
        project
            .check_direct_dependencies(&effective)
            .expect("satisfied constraint");

        project.dependencies.insert(
            "core.render".to_string(),
            ProjectDependency {
                version: "^9.0.0".to_string(),
            },
        );
        let error = project
            .check_direct_dependencies(&effective)
            .expect_err("unsatisfiable constraint must fail");
        assert!(error.to_string().contains("resolves"));

        project.dependencies.insert(
            "core.editor".to_string(),
            ProjectDependency {
                version: "*".to_string(),
            },
        );
        let error = project
            .check_direct_dependencies(&effective)
            .expect_err("plugin outside the effective tree must fail");
        assert!(error.to_string().contains("not in the effective profile"));

        project.dependencies.clear();
        project.dependencies.insert(
            "core.render".to_string(),
            ProjectDependency {
                version: "banana".to_string(),
            },
        );
        assert!(project.validate().is_err());
    }
}
