//! Windows platform plugin: assembles an exported game directory from the
//! export template, packages it as MSIX with the Windows SDK, and signs
//! artifacts with Authenticode. Every external tool invocation is an explicit
//! step with a structured error naming what is missing.

pub mod msix;
pub mod portable;
pub mod sandbox;
pub mod sign;

pub use msix::{MsixError, MsixPackageRequest, package_msix};
pub use portable::{PortableAssemblyProvider, apply_icon_and_version};
pub use sandbox::sandbox_config;
pub use sign::{SigningCredentials, sign_artifact};
