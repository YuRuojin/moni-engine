//! TypeScript build integration for the Scripts panel. The panel compiles the
//! project's scripts through the `script.compiler` service on a worker thread
//! (the panel never blocks the render loop), converts compiler diagnostics
//! into the panel list, and maps a diagnostic's file path back to entities
//! whose script source references that file — selection only, files are never
//! attached.
//!
//! The engine reads scene scripts by path at load time
//! (`RuntimeSession::load_scene` -> `scene::load_script`), so a failed build
//! can also block scene loading with "could not read scene script"; the
//! panel's build status explains that connection.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use moni_core::content::SharedContent;
use moni_core::engine::{EntityId, ScriptState, World};
use moni_core::scripting::{CompiledScript, ScriptCompileError, TypeScriptCompiler};

/// One diagnostic row: file, 1-based line and column, a short code label, and
/// the message.
#[derive(Debug, Clone, PartialEq)]
pub struct TsDiagnostic {
    pub file: String,
    pub line: u32,
    pub col: u32,
    pub code: String,
    pub message: String,
}

/// Converts compiler diagnostics for the panel; `code` labels swc output.
pub fn diagnostics_from_compile_error(error: &ScriptCompileError) -> Vec<TsDiagnostic> {
    let convert = |path: &str, line: u32, column: u32, message: &str| TsDiagnostic {
        file: path.to_string(),
        line,
        col: column,
        code: "SWC".to_string(),
        message: message.to_string(),
    };
    match error {
        ScriptCompileError::Syntax(diagnostics) => diagnostics
            .iter()
            .map(|diagnostic| {
                convert(
                    &diagnostic.path,
                    diagnostic.line,
                    diagnostic.column,
                    &diagnostic.message,
                )
            })
            .collect(),
        ScriptCompileError::ModuleSyntax(diagnostic) => vec![convert(
            &diagnostic.path,
            diagnostic.line,
            diagnostic.column,
            &diagnostic.message,
        )],
        ScriptCompileError::Internal(message) => vec![convert("(compiler)", 1, 1, message)],
    }
}

/// The file path an entity's script references: path-loaded scenes carry the
/// raw `source` path in `source_path`; an attached source counts as a path
/// when it looks like one (single line, no whitespace, script extension)
/// rather than inline code.
fn entity_script_path(script: &ScriptState) -> Option<&str> {
    script
        .source_path
        .as_deref()
        .or_else(|| path_like_source(&script.source))
}

fn path_like_source(source: &str) -> Option<&str> {
    let trimmed = source.trim();
    if trimmed.is_empty() || trimmed.contains([' ', '\t', '\n', '\r']) {
        return None;
    }
    let lowered = trimmed.to_ascii_lowercase();
    if lowered.ends_with(".ts")
        || lowered.ends_with(".js")
        || lowered.ends_with(".mjs")
        || lowered.ends_with(".cjs")
    {
        Some(trimmed)
    } else {
        None
    }
}

/// True when a script source path references the diagnostic's file, matching
/// by path suffix in both directions so `scripts/main.ts` and
/// `project/scripts/main.ts` agree regardless of how deep the scene sits.
fn references_file(source_path: &str, file: &str) -> bool {
    let source = source_path.replace('\\', "/");
    let file = file.replace('\\', "/");
    if source.is_empty() || file.is_empty() {
        return false;
    }
    source == file || source.ends_with(&format!("/{file}")) || file.ends_with(&format!("/{source}"))
}

/// Finds the entity whose script source references `file` (lowest id wins).
/// `None` means no entity can own this error and the panel renders no Locate
/// control for it — files are never attached to entities here.
pub fn find_entity_by_script_source(world: &World, file: &str) -> Option<EntityId> {
    let mut matched = None;
    for (id, entity) in &world.entities {
        let Some(source_path) = entity.script.as_ref().and_then(entity_script_path) else {
            continue;
        };
        if references_file(source_path, file) && matched.is_none_or(|current| *id < current) {
            matched = Some(*id);
        }
    }
    matched
}

/// Characters of raw build output kept for the panel display; older output
/// is dropped and the remainder starts at a line boundary.
pub const OUTPUT_TAIL_CHARS: usize = 4000;

struct BuildOutcome {
    result: Result<Vec<CompiledScript>, ScriptCompileError>,
}

/// Scripts-panel build state: the running build's completion channel, the
/// status line, the parsed diagnostics, and the one-shot auto-build request
/// raised when a project opens.
pub struct ScriptBuild {
    running: bool,
    receiver: Option<Receiver<BuildOutcome>>,
    /// Set when a project opens (or at startup in project mode); the panel
    /// consumes it on the next frame by starting one build.
    pub auto_requested: bool,
    /// Last build status line ("build running", "build finished", ...).
    pub status: Option<String>,
    /// Raw output tail of the last build (diagnostics formatted one per line).
    pub output_tail: String,
    pub diagnostics: Vec<TsDiagnostic>,
}

impl ScriptBuild {
    pub fn new(auto_requested: bool) -> Self {
        Self {
            running: false,
            receiver: None,
            auto_requested,
            status: None,
            output_tail: String::new(),
            diagnostics: Vec::new(),
        }
    }

    pub fn is_running(&self) -> bool {
        self.running
    }

    /// Starts one compile of the project's scripts unless one is already
    /// running. The work happens on a worker thread with the content source
    /// and compiler clones; [`ScriptBuild::poll`] collects the result.
    pub fn request(&mut self, content: SharedContent, compiler: Arc<dyn TypeScriptCompiler>) {
        if self.running {
            return;
        }
        let (sender, receiver) = channel();
        std::thread::spawn(move || {
            let result =
                moni_core::scripting::compile_project_scripts(content.as_ref(), compiler.as_ref());
            let _ = sender.send(BuildOutcome { result });
        });
        self.running = true;
        self.receiver = Some(receiver);
        self.status = Some("build running".to_string());
    }

    /// Drains the completion channel without blocking. A finished build
    /// updates the diagnostics and status; build failures are never fatal to
    /// the editor.
    pub fn poll(&mut self) {
        if !self.running {
            return;
        }
        let Some(receiver) = &self.receiver else {
            self.running = false;
            return;
        };
        match receiver.try_recv() {
            Ok(outcome) => {
                self.running = false;
                self.receiver = None;
                match outcome.result {
                    Ok(compiled) => {
                        self.diagnostics.clear();
                        self.output_tail = format!(
                            "compiled {} script(s): {}",
                            compiled.len(),
                            compiled
                                .iter()
                                .map(|entry| entry.output.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        );
                        self.status = Some(format!("build finished: {} script(s)", compiled.len()));
                    }
                    Err(error) => {
                        self.diagnostics = diagnostics_from_compile_error(&error);
                        let text = self
                            .diagnostics
                            .iter()
                            .map(|diagnostic| {
                                format!(
                                    "{}:{}:{} {}: {}",
                                    diagnostic.file,
                                    diagnostic.line,
                                    diagnostic.col,
                                    diagnostic.code,
                                    diagnostic.message
                                )
                            })
                            .collect::<Vec<_>>()
                            .join("\n");
                        self.output_tail = output_tail(&text, OUTPUT_TAIL_CHARS);
                        self.status = Some("build failed".to_string());
                    }
                }
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                self.running = false;
                self.receiver = None;
                self.status = Some("build worker lost".to_string());
            }
        }
    }
}

/// The last `max_chars` characters of `text`, aligned to a line boundary so
/// the panel never shows a torn first line.
fn output_tail(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_string();
    }
    let mut tail: String = text.chars().skip(count - max_chars).collect();
    if let Some(position) = tail.find('\n') {
        tail.drain(..=position);
    }
    tail
}

#[cfg(test)]
#[path = "scripts_tests.rs"]
mod scripts_tests;
