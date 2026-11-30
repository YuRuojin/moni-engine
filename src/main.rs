use std::env;
use std::fs;
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, ExitCode, Stdio};
use std::sync::Arc;

use anyhow::{Context as AnyhowContext, bail};
use moni::bootstrap;
#[cfg(feature = "build")]
use moni::build_support;
#[cfg(feature = "mcp")]
use moni::mcp;
#[cfg(feature = "developer-tools")]
use moni::{benchmark, client, fuzz};
use moni_assets::{cooked, fbx};
use moni_core::engine::{Engine, EngineError};
use moni_core::host::{CORE_RENDER, CORE_SIMULATION};
use moni_core::profile::{self, Profile};
use moni_core::protocol::Response;
use moni_core::{project, protocol, scene, workspace_path};
use serde_json::{Value, json};

fn main() -> ExitCode {
    moni::logging::init_console();
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!(
                "{}",
                json!({
                    "ok": false,
                    "error": {
                        "code": "cli_error",
                        "message": format!("{error:#}")
                    }
                })
            );
            ExitCode::FAILURE
        }
    }
}

/// Installs the stderr tracing subscriber. Protocol JSON stays on stdout;
/// every diagnostic line goes to stderr with crate-target and level.
fn run() -> anyhow::Result<()> {
    let mut args = env::args().skip(1);
    match args.next().as_deref() {
        None | Some("help") | Some("--help") | Some("-h") => print_help(),
        Some("--version") | Some("-V") => {
            println!("moni {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some("capabilities") => {
            // The capability dump takes no options; reject everything else so
            // a mistyped flag fails loudly instead of being ignored.
            let unexpected = args.next();
            match unexpected {
                None => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&protocol::capabilities())?
                    );
                    Ok(())
                }
                Some(arg) => bail!("unknown capabilities option '{arg}'"),
            }
        }
        Some("cook") => cook_mesh(args.collect()),
        Some("compile") => compile_command(args.collect()),
        Some("new") => project_new(args.collect()),
        Some("run") => project_run(args.collect()),
        Some("doctor") => project_doctor(args.collect()),
        Some("serve") => serve(args.collect()),
        #[cfg(feature = "mcp")]
        Some("mcp") => mcp::run(args.collect()),
        #[cfg(not(feature = "mcp"))]
        Some("mcp") => bail!("this build was compiled without the mcp feature"),
        #[cfg(feature = "build")]
        Some("build") => build_support::build_command(args.collect()),
        #[cfg(not(feature = "build"))]
        Some("build") => bail!("this build was compiled without the build feature"),
        #[cfg(feature = "build")]
        Some("dist") => moni::dist_support::dist_command(args.collect()),
        #[cfg(not(feature = "build"))]
        Some("dist") => bail!("this build was compiled without the build feature"),
        #[cfg(feature = "build")]
        Some("engine") => engine_command(args.collect()),
        #[cfg(not(feature = "build"))]
        Some("engine") => bail!("this build was compiled without the build feature"),
        Some("headless") => headless(args.collect()),
        #[cfg(feature = "developer-tools")]
        Some("fuzz") => fuzz::run(args.collect()),
        #[cfg(not(feature = "developer-tools"))]
        Some("fuzz") => bail!("this build was compiled without the developer-tools feature"),
        Some("profile") => profile_command(args.collect()),
        Some("client") => client::run(args.collect()),
        #[cfg(feature = "editor")]
        Some("editor") => editor_command(args.collect()),
        #[cfg(not(feature = "editor"))]
        Some("editor") => bail!("this build was compiled without the editor feature"),
        Some("scene") => scene_roundtrip(args.collect()),
        #[cfg(feature = "developer-tools")]
        Some("benchmark") => benchmark::run(args.collect()),
        #[cfg(not(feature = "developer-tools"))]
        Some("benchmark") => bail!("this build was compiled without the developer-tools feature"),
        #[cfg(feature = "developer-tools")]
        Some("demo") => demo(args.collect()),
        #[cfg(not(feature = "developer-tools"))]
        Some("demo") => bail!("this build was compiled without the developer-tools feature"),
        Some(command) => bail!("unknown command '{command}'"),
    }
}

fn print_help() -> anyhow::Result<()> {
    println!(
        "moni\n\nCommands:\n  --version                 Print the engine version\n  cook INPUT [--output PATH] [--isolate]
                            Convert FBX to a cooked .mnec mesh
  new PATH                  Create an independent game repository\n  run [--frames N]          Compile the project and run it in the current directory\n  compile                   Compile the project's TypeScript to build/ without a window\n  doctor [--update-lock] [--rollback-lock] [--accept-permissions]
                            Validate project, scene, profile, lockfile, and export readiness\n  build [--configuration release|shipping] [--output PATH] [--dry-run] [--json]
        [--verify] [--sandbox] [--reproducible-check]
                            Export the portable game and, when configured, an MSIX package\n  dist [--output PATH] [--skip-build]
                            Assemble an engine distribution zip\n  engine install PACKAGE.zip | engine verify DIRECTORY
                            Install or verify an engine distribution\n  fuzz [--target cooked|scene|fbx] [--iterations N] [--seed S]
                            Structured in-process parser fuzzing
  capabilities              Print the machine-readable control schema\n  serve                     Serve NDJSON requests on stdin/stdout\n  mcp [--scene PATH] [--project]\n                            Serve MCP tools over stdio (thin adapter over the\n                            same RuntimeSession command path as serve)\n  headless [--profile NAME] [--scene PATH]\n                            Resolve and inspect a headless profile\n  profile [list|dump] [--profile NAME] [--patch ID=on|off] [--plugin-config ID=JSON]\n                            Inspect profiles and effective plugin trees\n  client [--scene 2d|3d] [--frames N]\n         [--benchmark --warmup N --output PATH] [--hot-reload]\n                            Open the winit/wgpu client\n  editor [--project PATH] [--scene PATH] [--frames N] [--hot-reload]\n                            Open the editable .mnsc scene editor; uses a\n                            game.mngp project in the working directory\n  scene PATH [--output PATH] [--name NAME]\n                            Migrate and round-trip a .mnsc scene\n  benchmark [--scene 2d|3d] [--script PATH] [--frames N]\n            [--warmup N] [--output PATH]\n                            Measure release simulation ticks\n  demo [--ticks N] [--output PATH] [--snapshot PATH] [--script PATH]\n\nEngine example workflow:\n  npm install\n  npm run build\n  cargo run -- client\n  cargo run -- client --scene 3d\n  npm run benchmark"
    );
    Ok(())
}

/// Upper bound for one NDJSON request line, so a runaway client cannot make
/// the server buffer unbounded input.
const MAX_REQUEST_LINE_BYTES: u64 = 16 * 1024 * 1024;

/// `moni engine install <zip>` / `moni engine verify <dir>`.
#[cfg(feature = "build")]
fn engine_command(args: Vec<String>) -> anyhow::Result<()> {
    match args.first().map(String::as_str) {
        Some("install") => moni::dist_support::engine_install(args[1..].to_vec()),
        Some("verify") => {
            let directory = args.get(1).ok_or_else(|| {
                anyhow::anyhow!("engine verify requires an installed engine directory")
            })?;
            let report = moni::dist_support::verify_installation(Path::new(directory))?;
            println!("{}", serde_json::to_string_pretty(&report)?);
            if report["ok"] != json!(true) {
                bail!("the installed engine does not match its manifest");
            }
            Ok(())
        }
        Some(other) => bail!("unknown engine command '{other}'; use install or verify"),
        None => bail!("engine requires a command: install <zip> or verify <dir>"),
    }
}

/// `moni serve`: the NDJSON control server on stdin/stdout.
fn serve(args: Vec<String>) -> anyhow::Result<()> {
    // The NDJSON server takes no options; a stray flag is a caller bug and
    // must fail loudly instead of being silently ignored.
    if let Some(unexpected) = args.first() {
        bail!("unknown serve option '{unexpected}'");
    }
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut output = stdout.lock();
    // The agent path runs through the same RuntimeSession as the windowed
    // client and editor: profile resolution, plugin lifecycle, script
    // runtime, revisions, and event sequencing all apply. The workspace is
    // the directory the server was started in.
    let mut session = bootstrap::serve_session(&bootstrap::Workspace::current()?)?;

    let mut reader = stdin.lock();
    loop {
        let mut line = String::new();
        let bytes = reader
            .by_ref()
            .take(MAX_REQUEST_LINE_BYTES + 1)
            .read_line(&mut line)?;
        if bytes == 0 {
            break;
        }
        // `take` caps the read at the bound; a line that fills it without a
        // terminating newline has exceeded the limit, and nothing after it
        // can be resynchronized.
        if bytes as u64 > MAX_REQUEST_LINE_BYTES && !line.ends_with('\n') {
            let response = Response::error(
                Value::Null,
                EngineError::new(
                    "request_too_large",
                    format!("request line exceeds the {MAX_REQUEST_LINE_BYTES}-byte limit"),
                ),
                Vec::new(),
                session.revision(),
                session.event_seq(),
            );
            writeln!(output, "{}", serde_json::to_string(&response)?)?;
            output.flush()?;
            break;
        }
        let line = line.trim_end_matches(['\n', '\r']);
        if line.trim().is_empty() {
            continue;
        }
        let (response, quit) = session.handle_line(line);
        writeln!(output, "{}", serde_json::to_string(&response)?)?;
        output.flush()?;
        if quit {
            break;
        }
    }
    Ok(())
}

fn cook_mesh(args: Vec<String>) -> anyhow::Result<()> {
    let mut input = None;
    let mut output = None;
    let mut isolate = false;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--isolate" => isolate = true,
            "--output" => {
                index += 1;
                output = Some(
                    args.get(index)
                        .ok_or_else(|| anyhow::anyhow!("--output requires a path"))?
                        .clone(),
                );
            }
            value if !value.starts_with('-') && input.is_none() => input = Some(value.to_string()),
            unknown => bail!("unknown cook option '{unknown}'"),
        }
        index += 1;
    }
    let input = input.ok_or_else(|| anyhow::anyhow!("cook requires an FBX path"))?;
    let output = output.unwrap_or_else(|| input.replace(".fbx", ".mnec"));
    if isolate {
        return cook_mesh_isolated(&input, &output);
    }
    let mesh = fbx::load_fbx(&workspace_path(&input)?)?;
    cooked::write_cooked_mesh(&workspace_path(&output)?, &mesh)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "ok": true,
            "input": input,
            "output": output,
            "vertices": mesh.vertices.len(),
        }))?
    );
    Ok(())
}

fn cook_mesh_isolated(input: &str, output: &str) -> anyhow::Result<()> {
    workspace_path(input)?;
    workspace_path(output)?;
    let executable = env::current_exe()?;
    let mut child = ProcessCommand::new(executable)
        .args(["cook", input, "--output", output])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("could not start isolated FBX importer")?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        if let Some(status) = child.try_wait()? {
            if !status.success() {
                bail!("isolated FBX importer failed with status {status}");
            }
            break;
        }
        if std::time::Instant::now() >= deadline {
            child.kill()?;
            child.wait()?;
            bail!("isolated FBX importer timed out");
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "ok": true,
            "input": input,
            "output": output,
            "isolated": true,
        }))?
    );
    Ok(())
}

/// `moni compile`: compiles the project's TypeScript into `build/` without
/// opening a window, so scripts are ready for scene loading in headless
/// tools and agents.
fn compile_command(args: Vec<String>) -> anyhow::Result<()> {
    if let Some(unexpected) = args.first() {
        bail!("unknown compile option '{unexpected}'");
    }
    let root = env::current_dir()?;
    let outputs = compile_project_scripts(&root)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "ok": true,
            "compiled": outputs.len(),
            "outputs": outputs,
        }))?
    );
    Ok(())
}

fn project_new(args: Vec<String>) -> anyhow::Result<()> {
    if args.len() != 1 || args[0].starts_with('-') {
        bail!("new requires exactly one project path");
    }
    let raw = PathBuf::from(&args[0]);
    let root = if raw.is_absolute() {
        raw
    } else {
        env::current_dir()?.join(raw)
    };
    // Only clean up directories this command created; a failure against a
    // pre-existing directory (e.g. "destination must be empty") must never
    // delete user content.
    let existed = root.exists();
    if let Err(error) = initialize_project(&root) {
        if !existed && root.exists() {
            fs::remove_dir_all(&root)
                .with_context(|| format!("could not clean failed project {}", root.display()))?;
        }
        return Err(error);
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "ok": true,
            "project": root.display().to_string(),
            "files": ["game.mngp", "moni.lock", "scenes/main.mnsc", "scripts/main.ts"],
            "gitInitialized": true,
        }))?
    );
    Ok(())
}

fn initialize_project(root: &Path) -> anyhow::Result<()> {
    let template = template_directory()?;
    project::copy_template(&template, root)?;
    // The template ships a placeholder version; the project is pinned to the
    // engine that created it, and validation runs once that is written.
    let manifest_path = root.join("game.mngp");
    let mut manifest: Value = serde_json::from_str(&fs::read_to_string(&manifest_path)?)?;
    manifest["engine"] = json!(env!("CARGO_PKG_VERSION"));
    fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest)? + "\n",
    )?;
    let mut project = project::GameProject::load(root)?;
    project.name = root
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("game")
        .to_string();
    fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&project)? + "\n",
    )?;
    project.write_lockfile(root, &bootstrap::plugin_registry())?;
    let status = ProcessCommand::new("git")
        .arg("init")
        .current_dir(root)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if !status.success() {
        bail!("git init failed in {}", root.display());
    }
    Ok(())
}

fn template_directory() -> anyhow::Result<PathBuf> {
    if let Ok(executable) = env::current_exe()
        && let Some(parent) = executable.parent()
    {
        let packaged = parent.join("templates/minimal-game");
        if packaged.is_dir() {
            return Ok(packaged);
        }
    }
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("templates/minimal-game");
    if source.is_dir() {
        Ok(source)
    } else {
        bail!("minimal-game template is not installed")
    }
}

fn project_run(args: Vec<String>) -> anyhow::Result<()> {
    let mut frames = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--frames" => {
                index += 1;
                frames = args.get(index).cloned();
            }
            unknown => bail!("unknown run option '{unknown}'"),
        }
        index += 1;
    }
    let root = env::current_dir()?;
    let project = project::GameProject::load(&root)?;
    project.check_lockfile(&root, &bootstrap::plugin_registry())?;
    // The engine compiles the project's TypeScript itself, so a machine with
    // the engine needs no Node.js or npm to run a game.
    let compiled = compile_project_scripts(&root)?;
    let mut client_args = vec![
        "--world".to_string(),
        project.scene.clone(),
        "--profile".to_string(),
        project.profile.clone(),
    ];
    if let Some(frames) = frames {
        client_args.push("--frames".to_string());
        client_args.push(frames);
    }
    eprintln!(
        "{}",
        json!({ "compiledScripts": compiled.len(), "outputs": compiled })
    );
    client::run_with_profile(client_args, project.profile()?)
}

/// Compiles every `scripts/**.ts` of the project into `build/**.js` through
/// the shared compiler driver, writing through the project's content source.
fn compile_project_scripts(root: &Path) -> anyhow::Result<Vec<String>> {
    let workspace = bootstrap::Workspace::at(root)?;
    let compiled = moni_core::scripting::compile_project_scripts(
        workspace.content().as_ref(),
        &moni_script::compile::SwcTypeScriptCompiler,
    )
    .map_err(|error| anyhow::anyhow!("{error}"))?;
    Ok(compiled
        .into_iter()
        .map(|entry| entry.output)
        .collect::<Vec<_>>())
}

fn project_doctor(args: Vec<String>) -> anyhow::Result<()> {
    let report = project_doctor_in(env::current_dir()?, args)?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

fn project_doctor_in(root: PathBuf, args: Vec<String>) -> anyhow::Result<Value> {
    let mut update_lock = false;
    let mut rollback_lock = false;
    let mut accept_permissions = false;
    for arg in args {
        match arg.as_str() {
            "--update-lock" => update_lock = true,
            "--rollback-lock" => rollback_lock = true,
            "--accept-permissions" => accept_permissions = true,
            _ => bail!("unknown doctor option '{arg}'"),
        }
    }
    let project = project::GameProject::load(&root)?;
    // A corrupted lockfile must not block --rollback-lock: the rollback path
    // exists precisely to restore the backup, while the permission diff
    // (which parses the current lockfile) only matters for the other modes.
    let permission_changes = if rollback_lock {
        json!({ "added": {}, "removed": {} })
    } else {
        project.permission_diff(&root, &bootstrap::plugin_registry())?
    };
    if rollback_lock {
        project.rollback_lockfile(&root, &bootstrap::plugin_registry())?;
    } else if update_lock {
        let has_added_permissions = permission_changes["added"]
            .as_object()
            .is_some_and(|added| !added.is_empty());
        if has_added_permissions && !accept_permissions {
            bail!("permission update requires explicit --accept-permissions");
        }
        project.write_lockfile(&root, &bootstrap::plugin_registry())?;
    } else {
        project.check_lockfile(&root, &bootstrap::plugin_registry())?;
    }
    let workspace = bootstrap::Workspace::at(&root)?;
    let entities = scene::validate_scene_from(workspace.content().as_ref(), &project.scene)?;
    let effective = project
        .profile()?
        .resolve(&profile::Target::current(), &bootstrap::plugin_registry())?;
    project.check_direct_dependencies(&effective)?;
    let export = doctor_export_readiness(&project, &root)?;
    Ok(json!({
        "ok": true,
        "project": project.name,
        "engine": project.engine,
        "entities": entities,
        "plugins": effective.manifests().count(),
        "lockUpdated": update_lock,
        "lockRolledBack": rollback_lock,
        "permissionChanges": permission_changes,
        "export": export,
    }))
}

/// Checks what `moni build` would need, without building: the export
/// template player, the icon file, the Windows SDK tools required for MSIX
/// packaging, and the signing configuration. Every missing piece is reported
/// with the reason and the fix; nothing here fails the whole command, so a
/// project that never exports still passes `moni doctor`.
#[cfg(feature = "build")]
fn doctor_export_readiness(project: &project::GameProject, root: &Path) -> anyhow::Result<Value> {
    let mut issues: Vec<Value> = Vec::new();
    let mut template = Value::Null;
    match build_support::ExportTemplate::resolve(&project.build.configuration) {
        Ok(player) => {
            template = json!({
                "player": player.player.display().to_string(),
                "rcedit": player.rcedit.as_ref().map(|path| path.display().to_string()),
            });
        }
        Err(error) => issues.push(json!({
            "code": "missing_export_template",
            "message": format!("{error:#}"),
        })),
    }
    if let Some(icon) = &project.build.product.icon {
        if !root.join(icon).is_file() {
            issues.push(json!({
                "code": "missing_icon",
                "message": format!("build.product.icon '{icon}' does not exist"),
            }));
        }
        if template["rcedit"].is_null() {
            issues.push(json!({
                "code": "missing_rcedit",
                "message": "an icon is configured but rcedit is not available; install an engine \
                            distribution that ships tools/rcedit.exe",
            }));
        }
    }
    if project.build.installer == "msix" {
        for tool in ["MakeAppx.exe", "signtool.exe"] {
            if moni_platform_windows::msix::find_tool(tool).is_err() {
                issues.push(json!({
                    "code": "missing_sdk_tool",
                    "message": format!("{tool} was not found; install the Windows SDK"),
                }));
            }
        }
    }
    let signing = match moni_platform_windows::SigningCredentials::from_environment() {
        Ok(Some(credentials)) => json!({
            "configured": true,
            "certificate": credentials.thumbprint.clone().unwrap_or_else(|| "pfx".to_string()),
            "timestampUrl": credentials.timestamp_url,
        }),
        Ok(None) => {
            if project.build.update_url.is_some() {
                issues.push(json!({
                    "code": "missing_signing",
                    "message": "build.updateUrl is set but no signing credentials are configured",
                }));
            }
            json!({ "configured": false })
        }
        Err(error) => {
            issues.push(json!({
                "code": "invalid_signing",
                "message": format!("{error}"),
            }));
            json!({ "configured": false })
        }
    };
    Ok(json!({
        "ready": issues.is_empty(),
        "template": template,
        "signing": signing,
        "issues": issues,
    }))
}

#[cfg(not(feature = "build"))]
fn doctor_export_readiness(_project: &project::GameProject, _root: &Path) -> anyhow::Result<Value> {
    Ok(json!({ "ready": false, "issues": [{ "code": "build_feature_disabled" }] }))
}

fn headless(args: Vec<String>) -> anyhow::Result<()> {
    let mut profile_name = "headless".to_string();
    let mut scene_path = "testing/assets/benchmark-3d.mnsc".to_string();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--profile" => {
                index += 1;
                profile_name = args
                    .get(index)
                    .ok_or_else(|| anyhow::anyhow!("--profile requires a name"))?
                    .clone();
            }
            "--scene" => {
                index += 1;
                scene_path = args
                    .get(index)
                    .ok_or_else(|| anyhow::anyhow!("--scene requires a path"))?
                    .clone();
            }
            unknown => bail!("unknown headless option '{unknown}'"),
        }
        index += 1;
    }
    // Registration phase only: even a non-empty profile never starts runtime
    // providers here. The headless profile is empty, so has_plugin checks
    // below keep their original meaning.
    let mut session = bootstrap::headless_session(
        &profile_name,
        &scene_path,
        &bootstrap::Workspace::current()?,
    )?;
    let effective = Profile::named(&profile_name)?.resolve(
        &moni_core::profile::Target::current(),
        &bootstrap::plugin_registry(),
    )?;
    let gpu_initialized = session.host_mut().has_plugin(CORE_RENDER);
    let quickjs_initialized = session.host_mut().has_plugin(CORE_SIMULATION)
        || session.host_mut().script_host_count() != 0;
    if gpu_initialized || quickjs_initialized {
        bail!("headless profile initialized a forbidden runtime provider");
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "ok": true,
            "profile": profile_name,
            "entities": session.world().entities.len(),
            "gpuInitialized": gpu_initialized,
            "quickjsInitialized": quickjs_initialized,
            "fbxLoaded": false,
            "loadedMeshVertices": 0,
            "effectiveProfile": effective.dump(),
        }))?
    );
    Ok(())
}

fn profile_command(args: Vec<String>) -> anyhow::Result<()> {
    let mut action = "dump";
    let mut profile_name = None;
    let mut target = profile::Target::current();
    let mut patches: Vec<(String, bool)> = Vec::new();
    let mut configs: Vec<(String, Value)> = Vec::new();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "list" | "dump" => action = args[index].as_str(),
            "--profile" => {
                index += 1;
                profile_name = Some(
                    args.get(index)
                        .ok_or_else(|| anyhow::anyhow!("--profile requires a name"))?
                        .clone(),
                );
            }
            "--patch" => {
                index += 1;
                let raw = args
                    .get(index)
                    .ok_or_else(|| anyhow::anyhow!("--patch requires ID=on|off"))?;
                let (id, enabled) = raw
                    .rsplit_once('=')
                    .ok_or_else(|| anyhow::anyhow!("--patch must use ID=on|off"))?;
                let enabled = match enabled {
                    "on" => true,
                    "off" => false,
                    _ => bail!("--patch must use ID=on|off"),
                };
                patches.push((id.to_string(), enabled));
            }
            "--plugin-config" => {
                index += 1;
                let raw = args
                    .get(index)
                    .ok_or_else(|| anyhow::anyhow!("--plugin-config requires ID=JSON"))?;
                let (id, json) = raw
                    .split_once('=')
                    .ok_or_else(|| anyhow::anyhow!("--plugin-config must use ID=JSON"))?;
                let value: Value = serde_json::from_str(json)
                    .with_context(|| format!("--plugin-config '{id}' has invalid JSON"))?;
                configs.push((id.to_string(), value));
            }
            "--os" => {
                index += 1;
                target.os = args
                    .get(index)
                    .ok_or_else(|| anyhow::anyhow!("--os requires a value"))?
                    .clone();
            }
            "--arch" => {
                index += 1;
                target.arch = args
                    .get(index)
                    .ok_or_else(|| anyhow::anyhow!("--arch requires a value"))?
                    .clone();
            }
            "--config" => {
                index += 1;
                target.configuration = match args.get(index).map(String::as_str) {
                    Some("debug") => profile::BuildConfiguration::Debug,
                    Some("release") => profile::BuildConfiguration::Release,
                    Some("shipping") => profile::BuildConfiguration::Shipping,
                    Some("test") => profile::BuildConfiguration::Test,
                    _ => bail!("--config must be debug, release, shipping, or test"),
                };
            }
            unknown => bail!("unknown profile option '{unknown}'"),
        }
        index += 1;
    }
    if action == "list" {
        // The list comes from the same committed profiles data the resolver
        // uses, so a data change shows up here without code changes.
        let bundles: serde_json::Map<String, Value> = profile::named_bundles()
            .into_iter()
            .map(|name| {
                (
                    name.to_string(),
                    json!(profile::bundle_plugins(name).unwrap_or_default()),
                )
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "profiles": profile::named_profiles(),
                "bundles": bundles,
            }))?
        );
        return Ok(());
    }
    let mut profile = if let Some(name) = profile_name {
        profile::Profile::named(&name)?
    } else if env::current_dir()?.join("game.mngp").is_file() {
        project::GameProject::load(&env::current_dir()?)?.profile()?
    } else {
        profile::Profile::named("default")?
    };
    for (id, enabled) in patches {
        profile = profile.with_patch(&id, enabled);
    }
    for (id, value) in configs {
        profile = profile.with_config(&id, value);
    }
    let effective = profile.resolve(&target, &bootstrap::plugin_registry())?;
    println!("{}", serde_json::to_string_pretty(&effective.dump())?);
    Ok(())
}

fn editor_command(args: Vec<String>) -> anyhow::Result<()> {
    // Split the composition-root option (--project) from the editor's own
    // flags; everything else forwards verbatim to the editor's parser.
    let mut project_arg = None;
    let mut editor_args = Vec::new();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--project" => {
                index += 1;
                project_arg =
                    Some(PathBuf::from(args.get(index).ok_or_else(|| {
                        anyhow::anyhow!("--project requires a path")
                    })?));
            }
            value => editor_args.push(value.to_string()),
        }
        index += 1;
    }
    let hot_reload = editor_args.iter().any(|arg| arg == "--hot-reload");
    let auto_build = !editor_args.iter().any(|arg| arg == "--frames");
    let plan = resolve_editor_launch(project_arg.as_deref(), &env::current_dir()?, hot_reload)?;
    // The project root (or the working directory in workspace mode) becomes
    // the session's content and user data source; the process working
    // directory is never changed.
    let workspace = bootstrap::Workspace::at(
        plan.project_root
            .as_deref()
            .unwrap_or(plan.launch_directory.as_path()),
    )?;
    let content = workspace.content().clone();
    let profile = plan.profile;
    moni_editor::run(
        moni_editor::EditorLaunch {
            profile: profile.clone(),
            scene_path: plan.scene,
            project: plan.project,
            auto_build,
            content: workspace.content().clone(),
            user_data: workspace.user_data().clone(),
        },
        editor_args,
        Box::new(move |session, window, _hot_reload| {
            // The scripting plugin owns the script runtime and installs it as
            // the script.runtime service during its start phase; outside play
            // no ticks run, so game scripts stay inert.
            // Registration phase only, with the window attached to the render
            // plugin: scene loading and render startup stay inside the editor
            // so they run after its event loop has a surface. The profile is
            // fully resolved up front (project patches + editor tool plugins
            // + render config), so the session and the registration agree.
            bootstrap::register_profile(
                &profile,
                session.host_mut(),
                Some(Arc::clone(window)),
                &content,
            )?;
            let crash_reports = session
                .user_data()
                .physical_path("target/crash-reports")
                .context("could not resolve the crash report directory")?;
            if let Some(render) = session
                .host_mut()
                .plugin_mut::<moni_render::plugin::RenderPlugin>(CORE_RENDER)
            {
                render.set_crash_report_dir(crash_reports);
            }
            Ok(())
        }),
    )
}

/// Default editor scene in workspace mode (no project detected).
const DEFAULT_EDITOR_SCENE: &str = "testing/assets/benchmark-3d.mnsc";

/// The resolved editor launch state, produced by [`resolve_editor_launch`]:
/// the merged profile, the default scene, the detected project, and the
/// directory whose content the session edits.
#[derive(Debug)]
pub(crate) struct EditorLaunchPlan {
    pub profile: Profile,
    pub scene: String,
    pub project: Option<moni_editor::EditorProject>,
    /// Project root given through `--project`.
    pub project_root: Option<PathBuf>,
    /// The directory the session edits: the project root, or the working
    /// directory in workspace mode.
    pub launch_directory: PathBuf,
}

/// The editor's own tool plugins, from the `editor-tools` patch layer in
/// `profiles/profiles.json`: play mode needs the simulation provider, the
/// viewport needs render (which pulls FBX assets), and the panels need the
/// editor capability grant. Test-only: production code applies the layer
/// through [`editor_tool_profile`].
#[cfg(test)]
fn editor_tool_plugins() -> Vec<&'static str> {
    let layer = profile::patch_layer("editor-tools").expect("the committed editor-tools layer");
    layer
        .iter()
        .filter(|patch| patch.enabled)
        .map(|patch| patch.plugin.as_str())
        .collect()
}

/// Builds the editor profile from a base profile: the base's patches/config
/// apply first, the `editor-tools` patch layer follows (so a project patch
/// disabling a tool is overridden), and the CLI hot-reload flag comes last
/// (its keys win over the data file's defaults).
fn editor_tool_profile(base: Profile, hot_reload: bool) -> Profile {
    let mut profile = base;
    let layer = profile::patch_layer("editor-tools").expect("the committed editor-tools layer");
    for patch in layer {
        profile = profile.with_patch(&patch.plugin, patch.enabled);
        if let Some(config) = &patch.config {
            profile = profile.with_config(&patch.plugin, config.clone());
        }
    }
    if hot_reload {
        profile = profile.with_config("core.render", json!({ "hotReload": true }));
    }
    profile
}

/// Resolves the editor launch from the command line and the working
/// directory. With `--project PATH` the project is loaded from that
/// directory (and the caller chdirs to it); otherwise a `game.mngp` in the
/// working directory is adopted as-is. Without a project the editor falls
/// back to workspace mode: the `editor` profile and the benchmark scene.
/// The editor accepts no `--profile` today, so the project's profile is
/// always the base.
pub(crate) fn resolve_editor_launch(
    project_arg: Option<&Path>,
    cwd: &Path,
    hot_reload: bool,
) -> anyhow::Result<EditorLaunchPlan> {
    let (project, project_root) = match project_arg {
        Some(raw) => {
            let root = if raw.is_absolute() {
                raw.to_path_buf()
            } else {
                cwd.join(raw)
            };
            let project = moni_editor::EditorProject::load_at(&root)?;
            (Some(project), Some(root))
        }
        None => {
            if cwd.join("game.mngp").is_file() {
                (Some(moni_editor::EditorProject::load_at(cwd)?), None)
            } else {
                (None, None)
            }
        }
    };
    let (profile, scene) = match &project {
        Some(project) => {
            // Reload the manifest for the profile merge: two small file reads
            // at startup, and `load_at` keeps validating before any chdir.
            let game = project::GameProject::load(&project.root)?;
            let base = game.profile()?;
            (
                editor_tool_profile(base, hot_reload),
                project.main_scene.clone(),
            )
        }
        None => (
            editor_tool_profile(Profile::named("editor")?, hot_reload),
            DEFAULT_EDITOR_SCENE.to_string(),
        ),
    };
    let launch_directory = project_root.clone().unwrap_or_else(|| cwd.to_path_buf());
    Ok(EditorLaunchPlan {
        profile,
        scene,
        project,
        project_root,
        launch_directory,
    })
}

fn scene_roundtrip(args: Vec<String>) -> anyhow::Result<()> {
    let mut input = None;
    let mut output = "target/scene-roundtrip.mnsc".to_string();
    let mut name = "roundtrip".to_string();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--output" => {
                index += 1;
                output = args
                    .get(index)
                    .ok_or_else(|| anyhow::anyhow!("--output requires a path"))?
                    .clone();
            }
            "--name" => {
                index += 1;
                name = args
                    .get(index)
                    .ok_or_else(|| anyhow::anyhow!("--name requires a value"))?
                    .clone();
            }
            value if !value.starts_with('-') && input.is_none() => input = Some(value.to_string()),
            unknown => bail!("unknown scene option '{unknown}'"),
        }
        index += 1;
    }
    let input = input.ok_or_else(|| anyhow::anyhow!("scene requires a .mnsc path"))?;
    let workspace = bootstrap::Workspace::current()?;
    let world = scene::load_scene_from(workspace.content().as_ref(), &input)?;
    let mut engine = Engine::new();
    engine.load_world(world)?;
    scene::save_scene_to(workspace.content().as_ref(), engine.world(), &name, &output)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "ok": true,
            "input": input,
            "output": output,
            "sceneVersion": scene::SCENE_VERSION,
            "entities": engine.world().entities.len(),
        }))?
    );
    Ok(())
}

fn demo(args: Vec<String>) -> anyhow::Result<()> {
    let mut ticks = 120_u64;
    let mut output = "target/demo.svg".to_string();
    let mut snapshot = "target/demo-snapshot.json".to_string();

    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--ticks" => {
                index += 1;
                ticks = args
                    .get(index)
                    .ok_or_else(|| anyhow::anyhow!("--ticks requires a value"))?
                    .parse()
                    .context("--ticks must be a positive integer")?;
            }
            "--output" => {
                index += 1;
                output = args
                    .get(index)
                    .ok_or_else(|| anyhow::anyhow!("--output requires a path"))?
                    .clone();
            }
            "--snapshot" => {
                index += 1;
                snapshot = args
                    .get(index)
                    .ok_or_else(|| anyhow::anyhow!("--snapshot requires a path"))?
                    .clone();
            }
            unknown => bail!("unknown demo option '{unknown}'"),
        };
        index += 1;
    }
    if ticks == 0 || ticks > moni_core::engine::MAX_STEP_COUNT {
        bail!(
            "--ticks must be between 1 and {}",
            moni_core::engine::MAX_STEP_COUNT
        );
    }

    // The demo runs through the same plugin-host composition as the rest of
    // the engine: the scripting plugin owns the runtime, so its hosts and
    // event plumbing follow the service lifecycle.
    let workspace = bootstrap::Workspace::current()?;
    let mut session = bootstrap::serve_session(&workspace)?;
    session.load_scene("testing/assets/benchmark-2d.mnsc")?;
    let step_result = session.step(ticks)?;
    let svg = moni_core::render::render_svg(session.world());

    workspace
        .content()
        .write(&output, svg.as_bytes())
        .context("could not write the demo SVG")?;
    workspace
        .content()
        .write(
            &snapshot,
            serde_json::to_string_pretty(session.world())?.as_bytes(),
        )
        .context("could not write the demo snapshot")?;

    let events = session.host_mut().take_events();
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "ok": true,
            "player": { "entity": 1 },
            "simulation": step_result,
            "svg": output,
            "snapshot": snapshot,
            "events": events.len()
        }))?
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh scratch directory inside the workspace's ignored target
    /// directory; project-creation tests build their game repositories here.
    fn temp_root(label: &str) -> PathBuf {
        moni_core::scratch::scratch_dir(Path::new(env!("CARGO_MANIFEST_DIR")), label)
    }

    fn collect_files(root: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(root).expect("read dir") {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                if path.file_name().is_some_and(|name| name == ".git") {
                    continue;
                }
                collect_files(&path, out);
            } else {
                out.push(path);
            }
        }
    }

    /// Detects `E:\path` / `E:/path` drive paths while ignoring URL schemes
    /// such as `https://registry.npmjs.org` in lockfiles.
    fn contains_drive_path(value: &str) -> bool {
        let bytes = value.as_bytes();
        for index in 0..bytes.len().saturating_sub(2) {
            if bytes[index].is_ascii_alphabetic()
                && bytes[index + 1] == b':'
                && (bytes[index + 2] == b'/' || bytes[index + 2] == b'\\')
                && bytes.get(index + 3) != Some(&b'/')
                && bytes.get(index + 3) != Some(&b'\\')
            {
                return true;
            }
        }
        false
    }

    #[test]
    fn new_creates_independent_project_without_engine_paths() {
        let root = temp_root("independent");
        initialize_project(&root).expect("initialize project");
        assert!(root.join("game.mngp").is_file());
        assert!(root.join("moni.lock").is_file());
        assert!(root.join("scenes/main.mnsc").is_file());
        assert!(root.join("scripts/main.ts").is_file());
        assert!(root.join(".git").is_dir());

        let expected_name = root
            .file_name()
            .and_then(std::ffi::OsStr::to_str)
            .expect("temp root has a name")
            .to_string();
        let project = project::GameProject::load(&root).expect("load generated project");
        assert_eq!(project.name, expected_name);
        project
            .check_lockfile(&root, &bootstrap::plugin_registry())
            .expect("fresh lockfile");

        let mut files = Vec::new();
        collect_files(&root, &mut files);
        assert!(!files.is_empty());
        for file in files {
            let extension = file.extension().and_then(|value| value.to_str());
            if matches!(
                extension,
                Some("exe") | Some("dll") | Some("png") | Some("ico")
            ) {
                continue;
            }
            let contents = std::fs::read_to_string(&file).expect("template files are text");
            for needle in ["CARGO_MANIFEST_DIR", "workspace\\code", "workspace/code"] {
                assert!(
                    !contents.contains(needle),
                    "{} references engine path '{needle}'",
                    file.display()
                );
            }
            assert!(
                !contains_drive_path(&contents),
                "{} contains an absolute Windows drive path",
                file.display()
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }
    #[test]
    fn fuzz_smoke_completes_without_panics() {
        fuzz::run(vec![
            "--iterations".to_string(),
            "60".to_string(),
            "--seed".to_string(),
            "7".to_string(),
        ])
        .expect("fuzz smoke run should not catch parser panics");
    }

    /// A failed `moni new` against a pre-existing directory must never delete
    /// user content; only directories the command itself created are cleaned.
    #[test]
    fn new_preserves_pre_existing_directories_on_failure() {
        let root = temp_root("new-preserve");
        fs::create_dir_all(&root).expect("create target directory");
        fs::write(root.join("precious.txt"), "keep me").expect("write user file");

        let error = project_new(vec![root.display().to_string()])
            .expect_err("a non-empty destination must fail");
        assert!(
            error.to_string().contains("destination must be empty"),
            "the error explains the refusal: {error}"
        );
        assert_eq!(
            fs::read_to_string(root.join("precious.txt")).expect("user file survives"),
            "keep me",
            "the pre-existing directory is untouched"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// `moni doctor --rollback-lock` restores the lockfile backup even when
    /// the current lockfile is not valid JSON; the rollback path must never
    /// require parsing the file it is about to replace.
    #[test]
    fn doctor_rollback_lock_restores_a_corrupted_lockfile() {
        let root = temp_root("rollback-lock");
        initialize_project(&root).expect("initialize project");
        let project = project::GameProject::load(&root).expect("load project");
        project
            .write_lockfile(&root, &bootstrap::plugin_registry())
            .expect("refresh lockfile and backup");
        fs::write(root.join("moni.lock"), "{ not valid json").expect("corrupt lockfile");

        let report = project_doctor_in(root.clone(), vec!["--rollback-lock".to_string()])
            .expect("rollback succeeds despite the corrupted lockfile");
        assert_eq!(report["lockRolledBack"], json!(true));
        project
            .check_lockfile(&root, &bootstrap::plugin_registry())
            .expect("the restored lockfile passes validation again");
        let _ = fs::remove_dir_all(&root);
    }

    /// `moni editor` inside a project directory adopts it: the project
    /// profile (with the editor's tool plugins forced on top) is the base,
    /// the main scene is the default document scene, and `--project` plans a
    /// chdir while in-directory detection does not.
    #[test]
    fn editor_detection_adopts_project_profile_scene_and_tool_plugins() {
        let root = temp_root("editor-project");
        initialize_project(&root).expect("initialize project");
        let cwd = temp_root("editor-cwd");

        let plan = resolve_editor_launch(Some(&root), &cwd, false).expect("project launch plan");
        let project = plan.project.as_ref().expect("project detected");
        assert_eq!(
            project.name,
            root.file_name()
                .and_then(std::ffi::OsStr::to_str)
                .expect("name")
        );
        assert_eq!(project.main_scene, "scenes/main.mnsc");
        assert_eq!(project.profile_name, "default");
        assert_eq!(project.root, root);
        assert_eq!(
            plan.profile.name, "default",
            "the project profile is the base"
        );
        assert_eq!(
            plan.scene, "scenes/main.mnsc",
            "the default document scene is the project main scene"
        );
        assert_eq!(
            plan.project_root.as_deref(),
            Some(root.as_path()),
            "--project plans the process-wide chdir"
        );
        let effective = plan
            .profile
            .resolve(&profile::Target::current(), &bootstrap::plugin_registry())
            .expect("resolve project profile");
        for id in editor_tool_plugins() {
            assert!(
                effective.contains(id),
                "the editor forces {id} on the project profile"
            );
        }

        // Running inside the project directory needs no chdir.
        let in_place = resolve_editor_launch(None, &root, false).expect("in-directory detection");
        assert!(in_place.project.is_some());
        assert!(in_place.project_root.is_none());

        // Workspace mode: no project, editor profile, benchmark scene.
        let workspace = resolve_editor_launch(None, &cwd, false).expect("workspace launch plan");
        assert!(workspace.project.is_none());
        assert_eq!(workspace.scene, DEFAULT_EDITOR_SCENE);
        assert_eq!(workspace.profile.name, "editor");
        assert!(workspace.project_root.is_none());

        // A --project directory without game.mngp is rejected up front.
        let error = resolve_editor_launch(Some(&cwd), &cwd, false)
            .expect_err("a non-project directory must be rejected");
        assert!(
            error.to_string().contains("game.mngp"),
            "the error names the missing manifest: {error}"
        );
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&cwd);
    }

    /// The project's patches apply under the forced tool patches: a
    /// project-disabled core.render is re-enabled for the editor, project
    /// config survives the merge, and the render config patch carries the
    /// editor's GPU timestamps plus the hot-reload flag.
    #[test]
    fn editor_project_patches_apply_with_tool_plugins_and_render_config() {
        let root = temp_root("editor-patches");
        fs::create_dir_all(root.join("scenes")).expect("scenes dir");
        fs::write(
            root.join("scenes/main.mnsc"),
            r#"{"format":"moni-scene","version":2,"name":"patched","entities":[]}"#,
        )
        .expect("write scene");
        fs::write(
            root.join("game.mngp"),
            json!({
                "format": "moni-game-project",
                "version": 1,
                "name": "patched",
                "engine": env!("CARGO_PKG_VERSION"),
                "profile": "default",
                "scene": "scenes/main.mnsc",
                "patches": [
                    { "plugin": "core.simulation", "config": { "tickRate": 120 } },
                    { "plugin": "core.render", "enabled": false }
                ],
            })
            .to_string(),
        )
        .expect("write game.mngp");

        let plan = resolve_editor_launch(Some(&root), &root, true).expect("launch plan");
        let effective = plan
            .profile
            .resolve(&profile::Target::current(), &bootstrap::plugin_registry())
            .expect("resolve patched profile");
        assert!(
            effective.contains("core.render"),
            "the editor's tool patch re-enables a project-disabled core.render"
        );
        assert_eq!(
            effective.config_for("core.simulation"),
            Some(&json!({ "tickRate": 120 })),
            "the project's config patches survive the merge"
        );
        assert_eq!(
            effective.config_for("core.render"),
            Some(&json!({ "collectGpuTimestamps": false, "hotReload": true })),
            "GPU sampling stays off until the performance panel turns it on, and hot reload follows the flag"
        );
        let _ = fs::remove_dir_all(&root);
    }
}
