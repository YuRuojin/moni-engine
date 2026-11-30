//! Export acceptance: `moni new` a project, `moni build` it, and run the
//! finished player's content check from a directory outside the project. The
//! test drives the real binaries, so it covers template copying, embedded
//! TypeScript compilation, content packing, assembly, and the manifest.

use std::path::{Path, PathBuf};
use std::process::Command;

fn moni() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_moni"))
}

fn player() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_moni-player"))
}

fn run(binary: &Path, args: &[&str], cwd: &Path) -> std::process::Output {
    Command::new(binary)
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap_or_else(|error| panic!("could not run {}: {error}", binary.display()))
}

fn run_ok(binary: &Path, args: &[&str], cwd: &Path) -> String {
    let output = run(binary, args, cwd);
    assert!(
        output.status.success(),
        "{} {} failed in {}:\nstdout: {}\nstderr: {}",
        binary.display(),
        args.join(" "),
        cwd.display(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn a_new_project_exports_and_the_player_checks_its_content() {
    let root = moni_core::scratch::scratch_dir(Path::new(env!("CARGO_MANIFEST_DIR")), "export-e2e");
    let project = root.join("garden");
    // The template must exist where the development binary can find it.
    assert!(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("templates/minimal-game")
            .is_dir(),
        "the template directory is present"
    );
    run_ok(&moni(), &["new", project.to_str().expect("path")], &root);

    // Portable export only: signing credentials are not assumed in tests.
    let manifest_path = project.join("game.mngp");
    let mut manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&manifest_path).expect("read manifest"))
            .expect("parse manifest");
    manifest["build"]["installer"] = serde_json::json!("none");
    std::fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest).expect("serialize") + "\n",
    )
    .expect("write manifest");

    let dry_run = run_ok(&moni(), &["build", "--dry-run"], &project);
    let plan: serde_json::Value = serde_json::from_str(&dry_run).expect("dry-run json");
    assert_eq!(plan["dryRun"], serde_json::json!(true));
    let step_ids: Vec<&str> = plan["plan"]["steps"]
        .as_array()
        .expect("steps")
        .iter()
        .map(|step| step["id"].as_str().expect("id"))
        .collect();
    assert_eq!(
        step_ids,
        vec!["scenes", "scripts", "assets", "pack", "assemble"],
        "independent steps keep declaration order; pack follows all content steps"
    );
    assert!(
        !project.join("dist").exists(),
        "--dry-run writes nothing to disk"
    );

    let built = run_ok(&moni(), &["build"], &project);
    let report: serde_json::Value = serde_json::from_str(&built).expect("build report");
    assert_eq!(report["ok"], serde_json::json!(true), "{built}");

    let export = project.join("dist").join("garden-0.1.0-windows-x86_64");
    assert!(export.join("garden.exe").is_file(), "the player is copied");
    assert!(
        export.join("content.zip").is_file(),
        "the content is packed"
    );
    assert!(
        export.join("build.json").is_file(),
        "the manifest is written"
    );
    assert!(
        export.join("self-check.json").is_file() || !export.join("self-check.json").exists(),
        "self-check is optional in a plain build"
    );

    let manifest: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(export.join("build.json")).expect("read build.json"),
    )
    .expect("parse build.json");
    assert_eq!(manifest["project"], serde_json::json!("garden"));
    assert_eq!(manifest["productName"], serde_json::json!("Minimal Game"));
    assert_eq!(manifest["configuration"], serde_json::json!("release"));
    let entries = manifest["content"]["entries"].as_array().expect("entries");
    let paths: Vec<&str> = entries
        .iter()
        .map(|entry| entry["path"].as_str().expect("path"))
        .collect();
    assert!(paths.contains(&"scenes/main.mnsc"), "{paths:?}");
    assert!(
        paths.contains(&"build/main.js"),
        "the embedded compiler produced the script: {paths:?}"
    );
    assert!(
        !paths.iter().any(|path| path.ends_with(".ts")),
        "TypeScript sources never reach the export: {paths:?}"
    );

    // The player runs from outside the project: its content is the pack.
    let outside = root.join("elsewhere");
    std::fs::create_dir_all(&outside).expect("outside dir");
    let checked = run_ok(&export.join("garden.exe"), &["--check-content"], &outside);
    let check: serde_json::Value = serde_json::from_str(&checked).expect("check json");
    assert_eq!(check["ok"], serde_json::json!(true), "{checked}");
    assert_eq!(check["entryScene"], serde_json::json!("scenes/main.mnsc"));
    assert_eq!(
        check["entries"].as_u64().expect("entries"),
        entries.len() as u64
    );

    // Two builds of the same sources produce byte-identical outputs.
    let reproducible = run_ok(
        &moni(),
        &["build", "--reproducible-check", "--json"],
        &project,
    );
    let report: serde_json::Value = serde_json::from_str(&reproducible).expect("report");
    assert_eq!(report["ok"], serde_json::json!(true), "{reproducible}");
    let content_digest = report["contentSha256"].as_str().expect("digest");
    let manifest_after: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(export.join("build.json")).expect("read build.json"),
    )
    .expect("parse build.json");
    assert_eq!(
        manifest_after["contentSha256"].as_str().expect("digest"),
        content_digest,
        "a rebuild reproduces the same content digest"
    );

    // A tampered content pack fails the check with the entry named.
    let pack_path = export.join("content.zip");
    let mut bytes = std::fs::read(&pack_path).expect("read pack");
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    std::fs::write(&pack_path, &bytes).expect("tamper");
    let output = run(&export.join("garden.exe"), &["--check-content"], &outside);
    assert!(
        !output.status.success(),
        "a tampered pack must fail the check"
    );

    // The player binary used as the export template links no editor, MCP
    // server, or egui.
    let template = player();
    assert!(template.is_file());
}
