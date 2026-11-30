//! `moni build`: exports a game project. The command resolves the export
//! template, assembles the provider step list, runs the executor, and (when
//! the project asks for it) packages and signs MSIX. `--dry-run` prints the
//! plan without touching the disk; `--verify` runs the finished player's
//! self-check; `--reproducible-check` builds twice and compares digests.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, bail};
use moni_core::build::{BuildOptions, BuildProvider, BuildRequest};
use serde_json::{Value, json};

use crate::bootstrap::Workspace;

/// Runs `moni build` with the given arguments.
pub fn build_command(args: Vec<String>) -> anyhow::Result<()> {
    let mut dry_run = false;
    let mut json_output = false;
    let mut verify = false;
    let mut sandbox = false;
    let mut reproducible = false;
    let mut configuration: Option<String> = None;
    let mut output: Option<String> = None;
    let mut target: Option<String> = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--dry-run" => dry_run = true,
            "--json" => json_output = true,
            "--verify" => verify = true,
            "--sandbox" => sandbox = true,
            "--reproducible-check" => reproducible = true,
            "--configuration" => {
                index += 1;
                configuration = Some(
                    args.get(index)
                        .ok_or_else(|| anyhow::anyhow!("--configuration requires a value"))?
                        .clone(),
                );
            }
            "--output" => {
                index += 1;
                output = Some(
                    args.get(index)
                        .ok_or_else(|| anyhow::anyhow!("--output requires a path"))?
                        .clone(),
                );
            }
            "--target" => {
                index += 1;
                target = Some(
                    args.get(index)
                        .ok_or_else(|| anyhow::anyhow!("--target requires a value"))?
                        .clone(),
                );
            }
            unknown => bail!("unknown build option '{unknown}'"),
        }
        index += 1;
    }
    if sandbox && !verify {
        bail!("--sandbox requires --verify");
    }

    let root = std::env::current_dir().context("could not resolve the working directory")?;
    let project = moni_core::project::GameProject::load(&root)?;
    project.check_lockfile(&root, &crate::bootstrap::plugin_registry())?;
    let configuration = configuration.unwrap_or_else(|| project.build.configuration.clone());
    if !moni_core::build::is_valid_configuration(&configuration) {
        bail!(
            "unknown configuration '{configuration}'; use one of {:?}",
            moni_core::build::CONFIGURATIONS
        );
    }
    let target = target.unwrap_or_else(|| {
        project
            .build
            .targets
            .first()
            .cloned()
            .unwrap_or_else(|| moni_core::build::TARGET.to_string())
    });
    if target != moni_core::build::TARGET {
        bail!(
            "unsupported target '{target}'; this engine exports {}",
            moni_core::build::TARGET
        );
    }
    let output_root = match output {
        Some(relative) => {
            if !moni_core::workspace::is_workspace_relative(&relative) {
                bail!("--output must be a workspace-relative path");
            }
            root.join(relative)
        }
        None => root.join("dist"),
    };
    let request = BuildRequest {
        project: project.clone(),
        project_root: root.clone(),
        target: target.clone(),
        configuration: configuration.clone(),
        output_root: output_root.clone(),
        options: BuildOptions {
            verify,
            sandbox,
            reproducible_check: reproducible,
        },
    };
    let players = ExportTemplate::resolve(&configuration)?;
    let providers = provider_list(&players);
    let plan = moni_build::plan_from_providers(&request, &providers)?;

    if dry_run {
        let report = json!({
            "ok": true,
            "dryRun": true,
            "plan": plan,
            "exportDirectory": moni_build::export_directory_name(&request),
            "outputRoot": output_root.display().to_string(),
            "playerTemplate": players.player.display().to_string(),
        });
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    if reproducible {
        let first = moni_build::execute(request.clone(), &provider_list(&players))?;
        let second = moni_build::execute(request.clone(), &provider_list(&players))?;
        if first.outputs != second.outputs {
            bail!(
                "the two builds are not reproducible; outputs differ: {} vs {}",
                digest_summary(&first.outputs),
                digest_summary(&second.outputs)
            );
        }
        let installer = package_installers(&request, &players, &first)?;
        return emit(&first, installer, json_output);
    }

    let report = moni_build::execute(request.clone(), &providers)?;
    if verify {
        let export = output_root.join(moni_build::export_directory_name(&request));
        let player = export.join(format!(
            "{}.exe",
            moni_core::build::project_identifier(&project.name)
        ));
        run_self_check(&player, &export, sandbox)?;
    }
    let installer = package_installers(&request, &players, &report)?;
    emit(&report, installer, json_output)
}

/// Prints one JSON document: the build report, plus the installer block when
/// an installer was produced.
fn emit(
    report: &moni_core::build::BuildReport,
    installer: Option<Value>,
    json_output: bool,
) -> anyhow::Result<()> {
    if json_output {
        let mut document = serde_json::to_value(report)?;
        if let Some(installer) = installer
            && let Some(object) = document.as_object_mut()
        {
            object.insert("installer".to_string(), installer);
        }
        println!("{}", serde_json::to_string_pretty(&document)?);
        return Ok(());
    }
    emit_report(report, false)?;
    if let Some(installer) = installer {
        println!("{}", serde_json::to_string_pretty(&installer)?);
    }
    Ok(())
}

/// Where the player executable used as the export template lives: an engine
/// distribution ships `export-templates/windows-x86_64/<configuration>/
/// player.exe` next to the tool; a development build uses the sibling
/// `moni-player.exe` in the same target directory.
#[derive(Debug, Clone)]
pub struct ExportTemplate {
    pub player: PathBuf,
    pub rcedit: Option<PathBuf>,
}

impl ExportTemplate {
    pub fn resolve(configuration: &str) -> anyhow::Result<Self> {
        let executable = std::env::current_exe()?;
        let directory = executable
            .parent()
            .context("the moni executable has no parent directory")?;
        let installed = directory
            .join("export-templates")
            .join(moni_core::build::TARGET)
            .join(configuration)
            .join("player.exe");
        let player = if installed.is_file() {
            installed
        } else {
            let sibling = directory.join(format!("moni-player{}", std::env::consts::EXE_SUFFIX));
            if sibling.is_file() {
                sibling
            } else {
                bail!(
                    "no export template found: neither {} nor {} exists; install an engine \
                     distribution or build the player with \
                     `cargo build --release --bin moni-player`",
                    installed.display(),
                    sibling.display()
                );
            }
        };
        let rcedit = [
            directory.join("tools").join("rcedit.exe"),
            directory.join("rcedit.exe"),
        ]
        .into_iter()
        .find(|path| path.is_file());
        Ok(Self { player, rcedit })
    }
}

fn provider_list(template: &ExportTemplate) -> Vec<Box<dyn BuildProvider>> {
    vec![
        Box::new(moni_core::build::SceneValidateProvider),
        Box::new(moni_script::compile::ScriptCompileProvider),
        Box::new(moni_assets::AssetContentProvider),
        Box::new(moni_build::ContentPackProvider),
        Box::new(moni_platform_windows::PortableAssemblyProvider::new(
            template.player.clone(),
            template.rcedit.clone(),
        )),
    ]
}

fn digest_summary(outputs: &[moni_core::build::OutputFile]) -> String {
    outputs
        .iter()
        .map(|output| format!("{}={}", output.path, output.sha256))
        .collect::<Vec<_>>()
        .join(", ")
}

fn emit_report(report: &moni_core::build::BuildReport, json_output: bool) -> anyhow::Result<()> {
    if json_output {
        println!("{}", serde_json::to_string_pretty(report)?);
    } else {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "ok": report.ok,
                "project": report.project,
                "target": report.target,
                "configuration": report.configuration,
                "contentSha256": report.content_sha256,
                "steps": report.steps.iter().map(|step| json!({
                    "id": step.id,
                    "provider": step.provider,
                    "ok": step.ok,
                    "durationMs": step.duration_ms,
                })).collect::<Vec<_>>(),
                "outputs": report.outputs,
            }))?
        );
    }
    Ok(())
}

/// Packages (and signs) the MSIX when the project asks for an installer and
/// returns its report block, or `None` for a portable-only export.
fn package_installers(
    request: &BuildRequest,
    template: &ExportTemplate,
    report: &moni_core::build::BuildReport,
) -> anyhow::Result<Option<Value>> {
    let _ = template;
    let _ = report;
    let export_name = moni_build::export_directory_name(request);
    let export = request.output_root.join(&export_name);
    let installer = request.project.build.installer.as_str();
    if installer == "msix" {
        let package_request = moni_platform_windows::MsixPackageRequest {
            identity_name: moni_core::build::msix_identity(&request.project.name),
            display_name: request
                .project
                .build
                .product_name(&request.project.name)
                .to_string(),
            publisher: request
                .project
                .build
                .product
                .publisher
                .clone()
                .unwrap_or_else(|| "CN=Moni".to_string()),
            version: request.project.build.msix_version()?,
            executable: format!(
                "{}.exe",
                moni_core::build::project_identifier(&request.project.name)
            ),
            application_id: moni_core::build::msix_identity(&request.project.name)
                .chars()
                .filter(|character| character.is_ascii_alphanumeric())
                .collect(),
            update_url: request.project.build.update_url.clone(),
        };
        let output = request.output_root.join(format!("{export_name}.msix"));
        let msix = moni_platform_windows::package_msix(&export, &package_request, &output)
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        if let Some(appinstaller) = package_request
            .appinstaller_xml(&request.project.build.update_url.clone().unwrap_or_default())
        {
            std::fs::write(
                request
                    .output_root
                    .join(format!("{export_name}.appinstaller")),
                appinstaller,
            )?;
        }
        let credentials = moni_platform_windows::SigningCredentials::from_environment()
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        let mut signed_files: Vec<Value> = Vec::new();
        let signature = match &credentials {
            Some(credentials) => {
                let mut paths = vec![msix.clone()];
                let exe = export.join(&package_request.executable);
                if exe.is_file() {
                    paths.push(exe);
                }
                let mut signed = Vec::new();
                for path in paths {
                    let certificate = moni_platform_windows::sign_artifact(&path, credentials)
                        .map_err(|error| anyhow::anyhow!("{error}"))?;
                    signed.push(json!({
                        "path": path.display().to_string(),
                        "certificate": certificate,
                    }));
                }
                signed_files = signed;
                "authenticode".to_string()
            }
            None => {
                if request.project.build.update_url.is_some() {
                    bail!(
                        "build.updateUrl is set but no signing credentials are configured; set \
                         MONI_SIGN_PFX and MONI_SIGN_PFX_PASSWORD (or MONI_SIGN_THUMBPRINT)"
                    );
                }
                "unsigned".to_string()
            }
        };
        return Ok(Some(json!({
            "ok": true,
            "installer": msix.display().to_string(),
            "signature": signature,
            "signed": signed_files,
        })));
    }
    Ok(None)
}

/// Runs the finished player's self-check, directly or inside Windows Sandbox.
fn run_self_check(player: &Path, export: &Path, sandbox: bool) -> anyhow::Result<()> {
    if sandbox {
        let config = moni_platform_windows::sandbox_config(export)?;
        let path = export.with_extension("wsb");
        std::fs::write(&path, &config)?;
        let status = Command::new("WindowsSandbox.exe")
            .arg(&path)
            .status()
            .context("could not start WindowsSandbox.exe; enable the Windows Sandbox feature")?;
        if !status.success() {
            bail!("Windows Sandbox exited with {status}");
        }
        return Ok(());
    }
    let status = Command::new(player)
        .arg("--self-check")
        .arg("--report")
        .arg(export.join("self-check.json"))
        .current_dir(export)
        .status()
        .with_context(|| format!("could not run {}", player.display()))?;
    if !status.success() {
        bail!("the export self-check failed with {status}");
    }
    Ok(())
}

/// Resolves the project workspace for build-time reads.
pub fn project_workspace(root: &Path) -> anyhow::Result<Workspace> {
    Workspace::at(root)
}

/// Serialised plan for `--dry-run` output in tests.
pub fn plan_json(root: &Path) -> anyhow::Result<Value> {
    let project = moni_core::project::GameProject::load(root)?;
    let template = ExportTemplate::resolve(&project.build.configuration)?;
    let providers = provider_list(&template);
    let request = BuildRequest {
        project: project.clone(),
        project_root: root.to_path_buf(),
        target: moni_core::build::TARGET.to_string(),
        configuration: project.build.configuration.clone(),
        output_root: root.join("dist"),
        options: BuildOptions::default(),
    };
    Ok(json!(moni_build::plan_from_providers(
        &request, &providers
    )?))
}
