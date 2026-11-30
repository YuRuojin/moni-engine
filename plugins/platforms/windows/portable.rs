//! The portable export step (`platform.windows`): copies the player binary
//! from the export template into the staged export under the project's
//! identifier, applying the configured icon and version when the resources
//! are available.

use std::path::{Path, PathBuf};
use std::process::Command;

use moni_core::build::{
    BuildContext, BuildError, BuildProvider, BuildState, BuildStep, StepKind, io_build_error,
};

/// The assembly step. `player_binary` is the template player executable the
/// composition root resolved (installed engine template or the sibling
/// development binary).
#[derive(Debug)]
pub struct PortableAssemblyProvider {
    player_binary: PathBuf,
    /// The `rcedit` tool used for icon and version resources. `None` skips
    /// resource editing; a project that asks for an icon then fails with a
    /// structured error instead of exporting the wrong icon.
    rcedit: Option<PathBuf>,
}

impl PortableAssemblyProvider {
    pub fn new(player_binary: impl Into<PathBuf>, rcedit: Option<PathBuf>) -> Self {
        Self {
            player_binary: player_binary.into(),
            rcedit,
        }
    }

    /// The executable name inside the export: `<identifier>.exe`.
    pub fn executable_name(context: &BuildContext) -> String {
        format!(
            "{}.exe",
            moni_core::build::project_identifier(&context.project().name)
        )
    }
}

impl BuildProvider for PortableAssemblyProvider {
    fn step(&self) -> BuildStep {
        BuildStep {
            id: "assemble".to_string(),
            provider: "platform.windows".to_string(),
            kind: StepKind::Assemble,
            after: vec!["pack".to_string()],
            inputs: vec![self.player_binary.to_string_lossy().into_owned()],
            outputs: vec!["<project>.exe".to_string()],
        }
    }

    fn run(&self, context: &mut BuildContext, _state: &mut BuildState) -> Result<(), BuildError> {
        context.check_cancelled()?;
        if !self.player_binary.is_file() {
            return Err(BuildError::new(
                "missing_player_binary",
                format!(
                    "the export template player '{}' does not exist; install an engine \
                     distribution or build the player with `cargo build --release --bin \
                     moni-player --no-default-features`",
                    self.player_binary.display()
                ),
            ));
        }
        let name = Self::executable_name(context);
        let target = context.dist_path(&name)?;
        std::fs::copy(&self.player_binary, &target)
            .map_err(|error| io_build_error("could not copy the player binary", &target, error))?;

        let product = &context.project().build.product;
        // Only an icon needs a resource edit; without rcedit the executable
        // keeps the template's icon. Product name and version still reach
        // the manifest and MSIX identity; the executable's own version
        // resources are updated when rcedit is available.
        if let Some(icon) = &product.icon {
            let Some(rcedit) = &self.rcedit else {
                return Err(BuildError::new(
                    "missing_rcedit",
                    "the project sets build.product.icon but rcedit is not available; install the \
                     engine distribution that ships tools/rcedit.exe",
                ));
            };
            let icon = context.project_path(icon)?;
            apply_icon_and_version(
                rcedit,
                &target,
                Some(&icon),
                context
                    .project()
                    .build
                    .product_name(&context.project().name),
                context.project().build.product_version(),
            )?;
        } else if let Some(rcedit) = &self.rcedit {
            apply_icon_and_version(
                rcedit,
                &target,
                None,
                context
                    .project()
                    .build
                    .product_name(&context.project().name),
                context.project().build.product_version(),
            )?;
        }
        Ok(())
    }
}

/// Sets the executable's icon and version resources through `rcedit`.
pub fn apply_icon_and_version(
    rcedit: &Path,
    executable: &Path,
    icon: Option<&Path>,
    product_name: &str,
    product_version: &str,
) -> Result<(), BuildError> {
    let file_version = msix_file_version(product_version);
    let mut command = Command::new(rcedit);
    command.arg(executable);
    if let Some(icon) = icon {
        command.arg("--set-icon").arg(icon);
    }
    command
        .arg("--set-file-version")
        .arg(&file_version)
        .arg("--set-product-version")
        .arg(&file_version)
        .arg("--set-version-string")
        .arg("ProductName")
        .arg(product_name)
        .arg("--set-version-string")
        .arg("FileDescription")
        .arg(product_name);
    let output = command.output().map_err(|error| {
        BuildError::new(
            "rcedit_failed",
            format!("could not run {}: {error}", rcedit.display()),
        )
    })?;
    if !output.status.success() {
        return Err(BuildError::new(
            "rcedit_failed",
            format!(
                "rcedit failed for {}: {}",
                executable.display(),
                String::from_utf8_lossy(&output.stderr).trim()
            ),
        ));
    }
    Ok(())
}

/// The four-part version Windows resources and MSIX store.
pub fn msix_file_version(version: &str) -> String {
    let core = version.split(['-', '+']).next().unwrap_or(version);
    let mut parts = core.split('.');
    let major = parts.next().unwrap_or("0");
    let minor = parts.next().unwrap_or("0");
    let patch = parts.next().unwrap_or("0");
    format!("{major}.{minor}.{patch}.0")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(root: &Path) -> moni_core::build::BuildRequest {
        moni_core::build::BuildRequest {
            project: moni_core::project::GameProject {
                format: moni_core::project::PROJECT_FORMAT.to_string(),
                version: moni_core::project::PROJECT_VERSION,
                name: "Assemble Test".to_string(),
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
    fn assembly_copies_the_player_under_the_project_identifier() {
        let root =
            moni_core::scratch::scratch_dir(Path::new(env!("CARGO_MANIFEST_DIR")), "assemble");
        let player = root.join("player.exe");
        std::fs::write(&player, b"MZ fake player").expect("fake player");
        let mut context =
            moni_core::build::BuildContext::new(request(&root), root.join(".staging"), 1 << 20);
        let mut state = BuildState::default();
        PortableAssemblyProvider::new(&player, None)
            .run(&mut context, &mut state)
            .expect("assemble");
        let exe = context.dist_path("assemble-test.exe").expect("path");
        assert_eq!(std::fs::read(&exe).expect("read exe"), b"MZ fake player");
        assert_eq!(
            PortableAssemblyProvider::executable_name(&context),
            "assemble-test.exe"
        );
    }

    #[test]
    fn a_missing_player_binary_is_a_structured_error() {
        let root = moni_core::scratch::scratch_dir(
            Path::new(env!("CARGO_MANIFEST_DIR")),
            "assemble-missing",
        );
        let mut context =
            moni_core::build::BuildContext::new(request(&root), root.join(".staging"), 1 << 20);
        let mut state = BuildState::default();
        let error = PortableAssemblyProvider::new(root.join("nope.exe"), None)
            .run(&mut context, &mut state)
            .expect_err("missing player");
        assert_eq!(error.code, "missing_player_binary");
    }

    #[test]
    fn a_configured_icon_without_rcedit_is_a_structured_error() {
        let root =
            moni_core::scratch::scratch_dir(Path::new(env!("CARGO_MANIFEST_DIR")), "assemble-icon");
        let player = root.join("player.exe");
        std::fs::write(&player, b"MZ fake player").expect("fake player");
        let mut request = request(&root);
        request.project.build.product.icon = Some("assets/icon.ico".to_string());
        let mut context =
            moni_core::build::BuildContext::new(request, root.join(".staging"), 1 << 20);
        let mut state = BuildState::default();
        let error = PortableAssemblyProvider::new(&player, None)
            .run(&mut context, &mut state)
            .expect_err("missing rcedit");
        assert_eq!(error.code, "missing_rcedit");
    }

    #[test]
    fn resource_versions_are_four_part_numbers() {
        assert_eq!(msix_file_version("1.2.3"), "1.2.3.0");
        assert_eq!(msix_file_version("1.2"), "1.2.0.0");
        assert_eq!(msix_file_version("2"), "2.0.0.0");
        assert_eq!(msix_file_version("1.2.3-beta.1"), "1.2.3.0");
        assert_eq!(msix_file_version("1.2.3+build"), "1.2.3.0");
    }
}
