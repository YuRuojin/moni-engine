//! The shipped player. Reads `build.json` and `content.zip` from the
//! executable's directory and runs the game. In release builds it belongs to
//! the Windows GUI subsystem: launching it from Explorer opens no console
//! window, and `--console` attaches to a parent console for diagnostics.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = moni::player_runner::main_entry(args.clone());
    if code != std::process::ExitCode::SUCCESS && reports_on_its_own(&args) {
        // A GUI-subsystem build has no console for a startup failure: show a
        // dialog where a person can see it. Automated runs (`--check-content`,
        // `--self-check`, `--version`) report through stdout/stderr and the
        // exit code, and never block on a window.
        moni::player_runner::show_fatal_dialog(
            "The game could not start.\nSee the log file in the game's data directory.",
        );
    }
    code
}

fn reports_on_its_own(args: &[String]) -> bool {
    !args.iter().any(|arg| {
        matches!(
            arg.as_str(),
            "--check-content" | "--self-check" | "--console" | "--version" | "--help" | "-h"
        )
    })
}
