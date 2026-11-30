//! MSIX packaging through the Windows SDK: writes `AppxManifest.xml` (with an
//! application execution alias so `--self-check` runs from a shell), packs the
//! staged export with `MakeAppx`, and leaves signing to [`crate::sign`].
//! Missing SDK tools are structured errors naming the missing executable.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Serialize;

/// Everything the manifest needs about the game.
#[derive(Debug, Clone, Serialize)]
pub struct MsixPackageRequest {
    /// Package identity name (`build.project`).
    pub identity_name: String,
    pub display_name: String,
    pub publisher: String,
    /// Four-part version (`Major.Minor.Build.Revision`).
    pub version: String,
    /// Executable inside the package, including `.exe`.
    pub executable: String,
    /// Application ID, lower-case letters and digits.
    pub application_id: String,
    /// Optional address published in the `.appinstaller` for updates.
    pub update_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MsixError {
    /// A required Windows SDK tool is not on PATH.
    MissingTool { tool: String },
    /// `MakeAppx` or another step failed.
    CommandFailed { command: String, message: String },
    /// The request cannot produce a valid manifest.
    InvalidRequest { message: String },
    /// Filesystem work failed.
    Io { message: String },
}

impl std::fmt::Display for MsixError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MsixError::MissingTool { tool } => write!(
                formatter,
                "'{tool}' was not found; install the Windows SDK (10.0.26100 or newer) and add its \
                 x64 bin directory to PATH"
            ),
            MsixError::CommandFailed { command, message } => {
                write!(formatter, "{command} failed: {message}")
            }
            MsixError::InvalidRequest { message } => write!(formatter, "{message}"),
            MsixError::Io { message } => write!(formatter, "{message}"),
        }
    }
}

impl std::error::Error for MsixError {}

impl MsixPackageRequest {
    /// Validates the identity constraints MSIX enforces.
    pub fn validate(&self) -> Result<(), MsixError> {
        let valid_identity = |value: &str, allow_dash: bool| {
            value.len() >= 3
                && value.len() <= 50
                && value.chars().all(|character| {
                    character.is_ascii_lowercase()
                        || character.is_ascii_digit()
                        || (allow_dash && matches!(character, '.' | '-'))
                })
        };
        if !valid_identity(&self.identity_name, true) {
            return Err(MsixError::InvalidRequest {
                message: format!(
                    "MSIX identity name '{}' must be 3-50 lower-case letters, digits, '.', or '-'",
                    self.identity_name
                ),
            });
        }
        if !valid_identity(&self.application_id, false) {
            return Err(MsixError::InvalidRequest {
                message: format!(
                    "MSIX application id '{}' must be 3-50 lower-case letters or digits",
                    self.application_id
                ),
            });
        }
        let parts: Vec<&str> = self.version.split('.').collect();
        if parts.len() != 4 || parts.iter().any(|part| part.parse::<u16>().is_err()) {
            return Err(MsixError::InvalidRequest {
                message: format!(
                    "MSIX version '{}' must be four dot-separated numbers (Major.Minor.Build.Revision)",
                    self.version
                ),
            });
        }
        Ok(())
    }

    /// The package manifest as XML.
    pub fn manifest_xml(&self) -> Result<String, MsixError> {
        self.validate()?;
        let publisher = escape_xml(&self.publisher);
        let display = escape_xml(&self.display_name);
        Ok(format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<Package
  xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10"
  xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10"
  xmlns:uap5="http://schemas.microsoft.com/appx/manifest/uap/windows10/5"
  xmlns:rescap="http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities"
  IgnorableNamespaces="uap uap5 rescap">
  <Identity Name="{name}" Publisher="{publisher}" Version="{version}" ProcessorArchitecture="x64" />
  <Properties>
    <DisplayName>{display}</DisplayName>
    <PublisherDisplayName>{publisher}</PublisherDisplayName>
    <Logo>Assets\StoreLogo.png</Logo>
  </Properties>
  <Dependencies>
    <TargetDeviceFamily Name="Windows.Desktop" MinVersion="10.0.17763.0" MaxVersionTested="10.0.26100.0" />
  </Dependencies>
  <Capabilities>
    <rescap:Capability Name="runFullTrust" />
  </Capabilities>
  <Applications>
    <Application Id="{application_id}" Executable="{executable}" EntryPoint="Windows.FullTrustApplication">
      <uap:VisualElements DisplayName="{display}" Description="{display}"
        BackgroundColor="transparent" Square150x150Logo="Assets\Square150x150Logo.png"
        Square44x44Logo="Assets\Square44x44Logo.png" />
      <Extensions>
        <uap5:Extension Category="windows.appExecutionAlias" Executable="{executable}" EntryPoint="Windows.FullTrustApplication">
          <uap5:AppExecutionAlias>
            <uap5:ExecutionAlias Alias="{alias}.exe" />
          </uap5:AppExecutionAlias>
        </uap5:Extension>
      </Extensions>
    </Application>
  </Applications>
</Package>
"#,
            name = self.identity_name,
            publisher = publisher,
            version = self.version,
            display = display,
            application_id = self.application_id,
            executable = self.executable,
            alias = self.identity_name,
        ))
    }

    /// The `.appinstaller` document for `update_url`; `None` without an
    /// update address.
    pub fn appinstaller_xml(&self, package_url: &str) -> Option<String> {
        self.update_url.as_ref()?;
        Some(format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<AppInstaller
  xmlns="http://schemas.microsoft.com/appx/appinstaller/2018"
  Version="{version}"
  Uri="{uri}">
  <MainPackage Name="{name}" Version="{version}" Publisher="{publisher}" ProcessorArchitecture="x64" Uri="{package}" />
  <UpdateSettings>
    <OnLaunch HoursBetweenUpdateChecks="24" ShowPrompt="true" />
    <AutomaticBackgroundTask />
  </UpdateSettings>
</AppInstaller>
"#,
            version = self.version,
            uri = escape_xml(self.update_url.as_deref().unwrap_or_default()),
            name = self.identity_name,
            publisher = escape_xml(&self.publisher),
            package = escape_xml(package_url),
        ))
    }
}

fn escape_xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// Packs `export_dir` into `<output>.msix`. The export directory must already
/// contain the executable, `content.zip`, `build.json`, and `Assets/`.
pub fn package_msix(
    export_dir: &Path,
    request: &MsixPackageRequest,
    output: &Path,
) -> Result<PathBuf, MsixError> {
    let manifest = request.manifest_xml()?;
    // Pack from a copy: the portable export directory keeps only what the
    // player needs, and a failed packing leaves it untouched.
    let staging = output
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!(".moni-msix-{}", std::process::id()));
    if staging.exists() {
        std::fs::remove_dir_all(&staging).map_err(|error| MsixError::Io {
            message: format!("could not clear {}: {error}", staging.display()),
        })?;
    }
    copy_directory(export_dir, &staging)?;
    let cleanup = |path: &Path| {
        let _ = std::fs::remove_dir_all(path);
    };
    let manifest_path = staging.join("AppxManifest.xml");
    if let Err(error) = std::fs::write(&manifest_path, manifest) {
        cleanup(&staging);
        return Err(MsixError::Io {
            message: format!("could not write {}: {error}", manifest_path.display()),
        });
    }
    if let Err(error) = write_logo_assets(&staging) {
        cleanup(&staging);
        return Err(error);
    }

    let makeappx = match find_tool("MakeAppx.exe") {
        Ok(tool) => tool,
        Err(error) => {
            cleanup(&staging);
            return Err(error);
        }
    };
    if let Some(parent) = output.parent()
        && let Err(error) = std::fs::create_dir_all(parent)
    {
        cleanup(&staging);
        return Err(MsixError::Io {
            message: format!("could not create {}: {error}", parent.display()),
        });
    }
    let status = Command::new(&makeappx)
        .arg("pack")
        .arg("/d")
        .arg(&staging)
        .arg("/p")
        .arg(output)
        .arg("/o")
        .output()
        .map_err(|error| MsixError::CommandFailed {
            command: makeappx.display().to_string(),
            message: error.to_string(),
        })?;
    cleanup(&staging);
    if !status.status.success() {
        return Err(MsixError::CommandFailed {
            command: format!("{} pack", makeappx.display()),
            message: String::from_utf8_lossy(&status.stdout).trim().to_string(),
        });
    }
    Ok(output.to_path_buf())
}

/// Recursively copies `source` into `destination`, creating directories.
fn copy_directory(source: &Path, destination: &Path) -> Result<(), MsixError> {
    std::fs::create_dir_all(destination).map_err(|error| MsixError::Io {
        message: format!("could not create {}: {error}", destination.display()),
    })?;
    let entries = std::fs::read_dir(source).map_err(|error| MsixError::Io {
        message: format!("could not read {}: {error}", source.display()),
    })?;
    for entry in entries {
        let entry = entry.map_err(|error| MsixError::Io {
            message: format!("could not read {}: {error}", source.display()),
        })?;
        let path = entry.path();
        let target = destination.join(entry.file_name());
        if path.is_dir() {
            copy_directory(&path, &target)?;
        } else {
            std::fs::copy(&path, &target).map_err(|error| MsixError::Io {
                message: format!("could not copy {}: {error}", path.display()),
            })?;
        }
    }
    Ok(())
}

/// Writes minimal PNG logos when the export has none, so `MakeAppx` accepts
/// the package. A project-provided `Assets/` directory is left untouched.
fn write_logo_assets(export_dir: &Path) -> Result<(), MsixError> {
    let assets = export_dir.join("Assets");
    std::fs::create_dir_all(&assets).map_err(|error| MsixError::Io {
        message: format!("could not create {}: {error}", assets.display()),
    })?;
    for name in [
        "StoreLogo.png",
        "Square150x150Logo.png",
        "Square44x44Logo.png",
    ] {
        let path = assets.join(name);
        if path.is_file() {
            continue;
        }
        std::fs::write(&path, TRANSPARENT_PNG_1X1).map_err(|error| MsixError::Io {
            message: format!("could not write {}: {error}", path.display()),
        })?;
    }
    Ok(())
}

/// A 1x1 transparent PNG: the placeholder logo MSIX requires.
const TRANSPARENT_PNG_1X1: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae,
    0x42, 0x60, 0x82,
];

/// Locates a Windows SDK tool: PATH first, then the default SDK bin
/// directories (newest version wins).
pub fn find_tool(name: &str) -> Result<PathBuf, MsixError> {
    if let Some(path) = command_on_path(name) {
        return Ok(path);
    }
    for base in [
        r"C:\Program Files (x86)\Windows Kits\10\bin",
        r"C:\Program Files\Windows Kits\10\bin",
    ] {
        let Ok(versions) = std::fs::read_dir(base) else {
            continue;
        };
        let mut candidates: Vec<PathBuf> = versions
            .filter_map(Result::ok)
            .map(|entry| entry.path().join("x64").join(name))
            .filter(|path| path.is_file())
            .collect();
        candidates.sort();
        if let Some(path) = candidates.pop() {
            return Ok(path);
        }
    }
    Err(MsixError::MissingTool {
        tool: name.to_string(),
    })
}

fn command_on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for directory in std::env::split_paths(&path) {
        let candidate = directory.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> MsixPackageRequest {
        MsixPackageRequest {
            identity_name: "demo-game".to_string(),
            display_name: "Demo & Game".to_string(),
            publisher: "CN=Moni".to_string(),
            version: "1.2.3.0".to_string(),
            executable: "demo-game.exe".to_string(),
            application_id: "moniplayer".to_string(),
            update_url: Some("https://example.com/demo.appinstaller".to_string()),
        }
    }

    #[test]
    fn the_manifest_carries_identity_alias_and_escaped_text() {
        let xml = sample().manifest_xml().expect("manifest");
        assert!(xml.contains(r#"Name="demo-game""#));
        assert!(xml.contains(r#"Version="1.2.3.0""#));
        assert!(xml.contains(r#"ProcessorArchitecture="x64""#));
        assert!(xml.contains(r#"Executable="demo-game.exe""#));
        assert!(xml.contains(r#"Alias="demo-game.exe""#));
        assert!(xml.contains("Demo &amp; Game"), "text is XML-escaped");
        assert!(xml.contains(r#"Publisher="CN=Moni""#));
    }

    #[test]
    fn invalid_identities_and_versions_are_rejected() {
        let mut request = sample();
        request.identity_name = "Demo Game".to_string();
        assert!(matches!(
            request.manifest_xml(),
            Err(MsixError::InvalidRequest { .. })
        ));
        let mut request = sample();
        request.application_id = "Moni Player".to_string();
        assert!(request.validate().is_err());
        let mut request = sample();
        request.version = "1.2.3".to_string();
        assert!(request.validate().is_err());
        let mut request = sample();
        request.version = "70000.0.0.0".to_string();
        assert!(request.validate().is_err());
    }

    #[test]
    fn appinstaller_documents_need_an_update_url() {
        let mut request = sample();
        let xml = request
            .appinstaller_xml("https://example.com/demo.msix")
            .expect("appinstaller");
        assert!(xml.contains("demo.appinstaller"));
        assert!(xml.contains(r#"Uri="https://example.com/demo.msix""#));
        assert!(xml.contains("AutomaticBackgroundTask"));
        request.update_url = None;
        assert!(
            request
                .appinstaller_xml("https://example.com/demo.msix")
                .is_none()
        );
    }

    #[test]
    fn the_sdk_tool_lookup_reports_missing_tools() {
        // A tool name that never exists on a developer machine's SDK.
        let error = find_tool("moni-no-such-sdk-tool.exe").expect_err("missing");
        assert!(matches!(error, MsixError::MissingTool { .. }));
        assert!(error.to_string().contains("Windows SDK"));
    }
}
