//! Authenticode signing through `signtool`. Credentials come from the
//! environment only — never from project files, logs, or artifacts — and a
//! signature is verified right after it is applied.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::msix::{MsixError, find_tool};

/// Signing credentials. Exactly one of `pfx` or `thumbprint` is required;
/// constructing credentials without either is an error at the call site.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SigningCredentials {
    /// Path to a PFX file (environment `MONI_SIGN_PFX`).
    pub pfx: Option<PathBuf>,
    /// Password of the PFX (environment `MONI_SIGN_PFX_PASSWORD`).
    pub pfx_password: Option<String>,
    /// Thumbprint of a certificate in the user's store (environment
    /// `MONI_SIGN_THUMBPRINT`).
    pub thumbprint: Option<String>,
    /// RFC 3161 timestamp server (environment `MONI_SIGN_TIMESTAMP_URL`,
    /// default `http://timestamp.digicert.com`).
    pub timestamp_url: String,
}

impl SigningCredentials {
    /// The default timestamp server used when the environment names none.
    pub const DEFAULT_TIMESTAMP_URL: &'static str = "http://timestamp.digicert.com";

    /// Reads the credentials from the environment. `Ok(None)` means signing
    /// is not configured at all.
    pub fn from_environment() -> Result<Option<Self>, MsixError> {
        let pfx = std::env::var_os("MONI_SIGN_PFX").map(PathBuf::from);
        let pfx_password = std::env::var("MONI_SIGN_PFX_PASSWORD").ok();
        let thumbprint = std::env::var("MONI_SIGN_THUMBPRINT").ok();
        if pfx.is_none() && thumbprint.is_none() {
            return Ok(None);
        }
        if pfx.is_some() && thumbprint.is_some() {
            return Err(MsixError::InvalidRequest {
                message: "set either MONI_SIGN_PFX or MONI_SIGN_THUMBPRINT, not both".to_string(),
            });
        }
        if pfx.is_some() && pfx_password.is_none() {
            return Err(MsixError::InvalidRequest {
                message: "MONI_SIGN_PFX requires MONI_SIGN_PFX_PASSWORD".to_string(),
            });
        }
        Ok(Some(Self {
            pfx,
            pfx_password,
            thumbprint,
            timestamp_url: std::env::var("MONI_SIGN_TIMESTAMP_URL")
                .unwrap_or_else(|_| Self::DEFAULT_TIMESTAMP_URL.to_string()),
        }))
    }
}

/// Signs `artifact` and verifies the signature. Returns a short description
/// of the certificate used (thumbprint when available), which the build
/// report records — never the password.
pub fn sign_artifact(
    artifact: &Path,
    credentials: &SigningCredentials,
) -> Result<String, MsixError> {
    let signtool = find_tool("signtool.exe")?;
    let mut command = Command::new(&signtool);
    command.arg("sign").arg("/fd").arg("SHA256");
    match (&credentials.pfx, &credentials.thumbprint) {
        (Some(pfx), None) => {
            command
                .arg("/f")
                .arg(pfx)
                .arg("/p")
                .arg(credentials.pfx_password.as_deref().unwrap_or_default());
        }
        (None, Some(thumbprint)) => {
            command.arg("/sha1").arg(thumbprint);
        }
        _ => {
            return Err(MsixError::InvalidRequest {
                message: "signing requires exactly one of a PFX file or a certificate thumbprint"
                    .to_string(),
            });
        }
    }
    command
        .arg("/tr")
        .arg(&credentials.timestamp_url)
        .arg("/td")
        .arg("SHA256")
        .arg(artifact);
    let output = command.output().map_err(|error| MsixError::CommandFailed {
        command: signtool.display().to_string(),
        message: error.to_string(),
    })?;
    if !output.status.success() {
        return Err(MsixError::CommandFailed {
            command: format!("{} sign", signtool.display()),
            message: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        });
    }

    let verify = Command::new(&signtool)
        .arg("verify")
        .arg("/pa")
        .arg(artifact)
        .output()
        .map_err(|error| MsixError::CommandFailed {
            command: signtool.display().to_string(),
            message: error.to_string(),
        })?;
    if !verify.status.success() {
        return Err(MsixError::CommandFailed {
            command: format!("{} verify", signtool.display()),
            message: String::from_utf8_lossy(&verify.stdout).trim().to_string(),
        });
    }
    Ok(credentials
        .thumbprint
        .clone()
        .unwrap_or_else(|| "pfx".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn environment_credentials_need_a_complete_configuration() {
        // The test binary owns its process environment; restore it after.
        let keys = [
            "MONI_SIGN_PFX",
            "MONI_SIGN_PFX_PASSWORD",
            "MONI_SIGN_THUMBPRINT",
            "MONI_SIGN_TIMESTAMP_URL",
        ];
        let previous: Vec<Option<std::ffi::OsString>> = keys.iter().map(std::env::var_os).collect();
        // SAFETY-adjacent: tests run single-threaded per key here; the values
        // are restored below.
        for key in keys {
            unsafe { std::env::remove_var(key) };
        }

        assert_eq!(
            SigningCredentials::from_environment().expect("no configuration"),
            None
        );

        unsafe { std::env::set_var("MONI_SIGN_PFX", "cert.pfx") };
        let error = SigningCredentials::from_environment().expect_err("password missing");
        assert!(error.to_string().contains("MONI_SIGN_PFX_PASSWORD"));

        unsafe { std::env::set_var("MONI_SIGN_PFX_PASSWORD", "secret") };
        let credentials = SigningCredentials::from_environment()
            .expect("complete")
            .expect("configured");
        assert_eq!(credentials.pfx, Some(PathBuf::from("cert.pfx")));
        assert_eq!(
            credentials.timestamp_url,
            SigningCredentials::DEFAULT_TIMESTAMP_URL
        );

        unsafe { std::env::set_var("MONI_SIGN_THUMBPRINT", "ABC") };
        let error = SigningCredentials::from_environment().expect_err("both configured");
        assert!(error.to_string().contains("not both"));

        for (key, value) in keys.iter().zip(previous) {
            match value {
                Some(value) => unsafe { std::env::set_var(key, value) },
                None => unsafe { std::env::remove_var(key) },
            }
        }
    }
}
