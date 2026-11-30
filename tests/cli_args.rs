//! CLI argument contract checks run as a real subprocess: unknown options
//! fail loudly on every subcommand, and `--version` prints the version.

use std::process::Command;

fn moni(args: &[&str]) -> (i32, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_moni"))
        .args(args)
        .output()
        .expect("spawn moni");
    (
        output.status.code().expect("exit code"),
        format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ),
    )
}

#[test]
fn unknown_options_fail_with_a_nonzero_exit_code() {
    let (code, output) = moni(&["serve", "--bogus"]);
    assert_ne!(code, 0, "serve --bogus must exit nonzero");
    assert!(output.contains("unknown serve option"), "{output}");

    let (code, output) = moni(&["capabilities", "--bogus"]);
    assert_ne!(code, 0, "capabilities --bogus must exit nonzero");
    assert!(output.contains("unknown capabilities option"), "{output}");

    let (code, output) = moni(&["profile", "--bogus"]);
    assert_ne!(code, 0, "profile --bogus must exit nonzero");
    assert!(output.contains("unknown"), "{output}");

    let (code, output) = moni(&["mcp", "--bogus"]);
    assert_ne!(code, 0, "mcp --bogus must exit nonzero");
    assert!(output.contains("unknown mcp option"), "{output}");
}

#[test]
fn version_prints_the_engine_version() {
    let (code, output) = moni(&["--version"]);
    assert_eq!(code, 0, "--version must succeed");
    assert!(
        output.trim().starts_with("moni "),
        "--version prints 'moni <version>': {output}"
    );
}
