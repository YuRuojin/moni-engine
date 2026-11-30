//! The TypeScript compiler service: a provider compiles one source, and the
//! shared driver compiles a project's `scripts/` tree into `build/` through
//! any content source. Consumers (the editor panel, the build steps, the
//! development tool) depend on these types only; the plugin that provides
//! them is chosen by the composition root.

use std::fmt;

use crate::content::ContentSource;

/// The service name under which an `Arc<dyn TypeScriptCompiler>` is provided.
/// The `Arc` lets frontends hand the compiler to a worker thread without
/// reaching into the providing plugin.
pub const SCRIPT_COMPILER_SERVICE: &str = "script.compiler";

/// One compiler diagnostic with its 1-based location.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptDiagnostic {
    pub path: String,
    pub line: u32,
    pub column: u32,
    pub message: String,
}

impl fmt::Display for ScriptDiagnostic {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}:{}:{}: {}",
            self.path, self.line, self.column, self.message
        )
    }
}

/// A failed compilation: every syntax error at once, a use of module syntax
/// a plain script host cannot run, or an internal compiler failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptCompileError {
    Syntax(Vec<ScriptDiagnostic>),
    ModuleSyntax(ScriptDiagnostic),
    Internal(String),
}

impl fmt::Display for ScriptCompileError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ScriptCompileError::Syntax(diagnostics) => {
                for diagnostic in diagnostics {
                    writeln!(formatter, "{diagnostic}")?;
                }
                Ok(())
            }
            ScriptCompileError::ModuleSyntax(diagnostic) => write!(formatter, "{diagnostic}"),
            ScriptCompileError::Internal(message) => {
                write!(formatter, "compiler failure: {message}")
            }
        }
    }
}

impl std::error::Error for ScriptCompileError {}

/// A TypeScript-to-JavaScript compiler. Game scripts are plain scripts that
/// define `onTick`; a provider rejects module syntax with its location.
pub trait TypeScriptCompiler: std::fmt::Debug + Send + Sync {
    fn compile(&self, path: &str, source: &str) -> Result<String, ScriptCompileError>;
}

/// The JavaScript path for a TypeScript source (`scripts/x.ts` →
/// `scripts/x.js`).
pub fn javascript_path(typescript_path: &str) -> Result<String, ScriptCompileError> {
    let stem = typescript_path.strip_suffix(".ts").ok_or_else(|| {
        ScriptCompileError::Syntax(vec![ScriptDiagnostic {
            path: typescript_path.to_string(),
            line: 1,
            column: 1,
            message: "TypeScript scripts use the .ts extension".to_string(),
        }])
    })?;
    Ok(format!("{stem}.js"))
}

/// The content path a compiled script is written to: `scripts/main.ts` →
/// `build/main.js` (scenes reference `build/...`).
pub fn compiled_content_path(typescript_path: &str) -> Result<String, ScriptCompileError> {
    let javascript = javascript_path(typescript_path)?;
    let relative = javascript.strip_prefix("scripts/").unwrap_or(&javascript);
    Ok(format!("build/{relative}"))
}

/// One compiled script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledScript {
    pub source: String,
    pub output: String,
}

/// Compiles every `scripts/**.ts` of `source` and returns the JavaScript in
/// memory, without writing anything: the export step copies it into staging
/// instead of touching the project.
pub fn compile_scripts_in(
    source: &dyn ContentSource,
    compiler: &dyn TypeScriptCompiler,
) -> Result<Vec<(CompiledScript, String)>, ScriptCompileError> {
    let scripts = match ContentSource::list(source, "scripts") {
        Ok(paths) => paths,
        // No scripts directory: nothing to compile.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(ScriptCompileError::Internal(error.to_string())),
    };
    let mut compiled = Vec::new();
    for path in scripts {
        if !path.to_ascii_lowercase().ends_with(".ts") {
            continue;
        }
        let bytes = ContentSource::read(source, &path)
            .map_err(|error| ScriptCompileError::Internal(format!("{path}: {error}")))?;
        let text = String::from_utf8(bytes)
            .map_err(|error| ScriptCompileError::Internal(format!("{path}: {error}")))?;
        let javascript = compiler.compile(&path, &text)?;
        let output = compiled_content_path(&path)?;
        compiled.push((
            CompiledScript {
                source: path,
                output,
            },
            javascript,
        ));
    }
    Ok(compiled)
}

/// Compiles every `scripts/**.ts` of `source` into `build/**.js` through
/// `compiler`, writing the output back through the same source. Stops at the
/// first failing file and returns its diagnostics, so a caller can show them
/// with locations.
pub fn compile_project_scripts(
    source: &dyn ContentSource,
    compiler: &dyn TypeScriptCompiler,
) -> Result<Vec<CompiledScript>, ScriptCompileError> {
    let compiled = compile_scripts_in(source, compiler)?;
    let mut written = Vec::with_capacity(compiled.len());
    for (script, javascript) in compiled {
        source
            .write(&script.output, javascript.as_bytes())
            .map_err(|error| ScriptCompileError::Internal(format!("{}: {error}", script.output)))?;
        written.push(script);
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::DirectoryContentSource;

    #[derive(Debug)]
    struct UpperCaseCompiler;

    impl TypeScriptCompiler for UpperCaseCompiler {
        fn compile(&self, path: &str, source: &str) -> Result<String, ScriptCompileError> {
            if source.contains("error") {
                return Err(ScriptCompileError::Syntax(vec![ScriptDiagnostic {
                    path: path.to_string(),
                    line: 1,
                    column: 1,
                    message: "script says error".to_string(),
                }]));
            }
            Ok(source.to_uppercase())
        }
    }

    fn root() -> std::path::PathBuf {
        crate::scratch::scratch_dir(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")),
            "script-compile",
        )
    }

    #[test]
    fn the_driver_compiles_every_script_into_the_build_directory() {
        let root = root();
        std::fs::create_dir_all(root.join("scripts/ui")).expect("scripts");
        std::fs::write(root.join("scripts/main.ts"), "function onTick() {}").expect("main");
        std::fs::write(root.join("scripts/ui/panel.ts"), "let panel = 1;").expect("panel");
        std::fs::write(root.join("scripts/notes.txt"), "ignored").expect("txt");
        let source = DirectoryContentSource::new(&root, true).expect("source");
        let compiled = compile_project_scripts(&source, &UpperCaseCompiler).expect("compile all");
        assert_eq!(
            compiled
                .iter()
                .map(|entry| entry.output.as_str())
                .collect::<Vec<_>>(),
            vec!["build/main.js", "build/ui/panel.js"]
        );
        assert_eq!(
            ContentSource::read(&source, "build/main.js").expect("read"),
            b"FUNCTION ONTICK() {}"
        );
        assert!(
            !source.exists("build/notes.txt"),
            "non-TypeScript files are not compiled"
        );
    }

    #[test]
    fn a_failing_script_reports_its_location_and_stops_the_run() {
        let root = root();
        std::fs::create_dir_all(root.join("scripts")).expect("scripts");
        std::fs::write(root.join("scripts/broken.ts"), "// error").expect("broken");
        let source = DirectoryContentSource::new(&root, true).expect("source");
        let error = compile_project_scripts(&source, &UpperCaseCompiler).expect_err("fails");
        let ScriptCompileError::Syntax(diagnostics) = error else {
            panic!("expected syntax diagnostics, got {error:?}");
        };
        assert_eq!(diagnostics[0].path, "scripts/broken.ts");
        assert_eq!(diagnostics[0].line, 1);
    }

    #[test]
    fn projects_without_scripts_compile_nothing() {
        let root = root();
        let source = DirectoryContentSource::new(&root, true).expect("source");
        assert!(
            compile_project_scripts(&source, &UpperCaseCompiler)
                .expect("empty")
                .is_empty()
        );
    }

    #[test]
    fn paths_follow_the_scripts_to_build_layout() {
        assert_eq!(
            javascript_path("scripts/main.ts").expect("path"),
            "scripts/main.js"
        );
        assert_eq!(
            compiled_content_path("scripts/ui/panel.ts").expect("path"),
            "build/ui/panel.js"
        );
        assert_eq!(
            compiled_content_path("main.ts").expect("path"),
            "build/main.js"
        );
        assert!(javascript_path("scripts/main.js").is_err());
    }
}
