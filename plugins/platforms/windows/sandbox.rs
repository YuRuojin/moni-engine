//! Windows Sandbox configuration for export verification: maps the export
//! directory read-only, disables networking, and runs the player's
//! self-check inside the sandbox, so a package is proven to run on a machine
//! without the source tree or the development tools.

use std::path::Path;

/// Builds the `.wsb` document for `export`. The sandbox maps the export
/// read-only and runs `--self-check`, writing its report back through the log
/// folder it can write to.
pub fn sandbox_config(export: &Path) -> anyhow::Result<String> {
    let export = std::fs::canonicalize(export).map_err(|error| {
        anyhow::anyhow!(
            "could not resolve the export directory {}: {error}",
            export.display()
        )
    })?;
    let executable = export.join(format!(
        "{}.exe",
        export
            .file_name()
            .and_then(|name| name.to_str())
            .map(|name| name.split('-').next().unwrap_or(name))
            .unwrap_or("game")
    ));
    let host_folder = export.to_string_lossy().replace('"', "");
    Ok(format!(
        r#"<Configuration>
  <Networking>Disable</Networking>
  <MappedFolders>
    <MappedFolder>
      <HostFolder>{host_folder}</HostFolder>
      <SandboxFolder>C:\game</SandboxFolder>
      <ReadOnly>true</ReadOnly>
    </MappedFolder>
  </MappedFolders>
  <LogonCommand>
    <Command>cmd /c "cd /d C:\game && {exe} --self-check --console --report C:\Users\WDAGUtilityAccount\Desktop\self-check.json &amp;&amp; copy C:\Users\WDAGUtilityAccount\Desktop\self-check.json C:\game\self-check.json"</Command>
  </LogonCommand>
</Configuration>
"#,
        exe = executable
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "game.exe".to_string()),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sandbox_configs_map_the_export_read_only_without_networking() {
        let root =
            moni_core::scratch::scratch_dir(Path::new(env!("CARGO_MANIFEST_DIR")), "sandbox");
        let export = root.join("demo-1.0.0-windows-x86_64");
        std::fs::create_dir_all(&export).expect("export dir");
        std::fs::write(export.join("demo.exe"), b"MZ").expect("exe");
        let config = sandbox_config(&export).expect("config");
        assert!(config.contains("<Networking>Disable</Networking>"));
        assert!(config.contains("<ReadOnly>true</ReadOnly>"));
        assert!(config.contains("C:\\game"));
        assert!(config.contains("demo.exe --self-check --console"));
        assert!(config.contains("--report"));
    }

    #[test]
    fn a_missing_export_directory_is_an_error() {
        let missing = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/no-such-export");
        assert!(sandbox_config(&missing).is_err());
    }
}
