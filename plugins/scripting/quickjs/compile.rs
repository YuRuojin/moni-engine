//! TypeScript-to-JavaScript compilation for development runs and exports,
//! built on swc's parser and TypeScript transform. Game scripts are plain
//! scripts that define `onTick`: module syntax (`import`/`export`) is
//! rejected with its source location, because script hosts evaluate plain
//! scripts. Every diagnostic carries the file, line, and column.

use std::fmt;

use swc_common::{FileName, GLOBALS, Globals, Mark, SourceMap, Spanned, sync::Lrc};
use swc_ecma_ast::{EsVersion, ImportSpecifier, ModuleDecl, ModuleItem, Pass, Program};
use swc_ecma_codegen::{Config, Emitter, text_writer::JsWriter};
use swc_ecma_parser::{StringInput, Syntax, TsSyntax, lexer::Lexer};

/// One compile diagnostic with its location (line and column are 1-based).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompileDiagnostic {
    pub path: String,
    pub line: u32,
    pub column: u32,
    pub message: String,
}

impl fmt::Display for CompileDiagnostic {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}:{}:{}: {}",
            self.path, self.line, self.column, self.message
        )
    }
}

/// A failed compilation: every syntax error at once, or the first module
/// syntax use, or an internal failure of the compiler pipeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompileError {
    Syntax(Vec<CompileDiagnostic>),
    ModuleSyntax(CompileDiagnostic),
    Internal(String),
}

impl fmt::Display for CompileError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CompileError::Syntax(diagnostics) => {
                for diagnostic in diagnostics {
                    writeln!(formatter, "{diagnostic}")?;
                }
                Ok(())
            }
            CompileError::ModuleSyntax(diagnostic) => write!(formatter, "{diagnostic}"),
            CompileError::Internal(message) => write!(formatter, "compiler failure: {message}"),
        }
    }
}

impl std::error::Error for CompileError {}

/// The JavaScript output path for a TypeScript source: the same path with a
/// `.js` extension. Paths without a `.ts` extension are rejected.
pub fn javascript_output_path(typescript_path: &str) -> Result<String, CompileError> {
    let stem = typescript_path.strip_suffix(".ts").ok_or_else(|| {
        CompileError::Syntax(vec![CompileDiagnostic {
            path: typescript_path.to_string(),
            line: 1,
            column: 1,
            message: "TypeScript scripts use the .ts extension".to_string(),
        }])
    })?;
    Ok(format!("{stem}.js"))
}

/// Compiles one TypeScript source to JavaScript. `path` names the source for
/// diagnostics; it is not read from disk.
pub fn compile_typescript(path: &str, source: &str) -> Result<String, CompileError> {
    GLOBALS.set(&Globals::new(), || compile_in_globals(path, source))
}

fn compile_in_globals(path: &str, source: &str) -> Result<String, CompileError> {
    let cm: Lrc<SourceMap> = Default::default();
    let file = cm.new_source_file(
        FileName::Custom(path.to_string()).into(),
        source.to_string(),
    );
    let lexer = Lexer::new(
        Syntax::Typescript(TsSyntax {
            tsx: false,
            decorators: true,
            ..Default::default()
        }),
        EsVersion::Es2020,
        StringInput::from(&*file),
        None,
    );
    let mut parser = swc_ecma_parser::Parser::new_from(lexer);
    let parsed = parser.parse_module();
    let mut diagnostics: Vec<CompileDiagnostic> = parser
        .take_errors()
        .into_iter()
        .chain(parsed.as_ref().err().cloned())
        .map(|error| diagnostic(&cm, path, error))
        .collect();
    if !diagnostics.is_empty() {
        diagnostics.sort_by_key(|entry| (entry.line, entry.column));
        return Err(CompileError::Syntax(diagnostics));
    }
    let module = parsed.map_err(|error| CompileError::Internal(error.kind().msg().into_owned()))?;

    let mut program = Program::Module(module);
    let mut strip =
        swc_ecma_transforms_typescript::typescript(Default::default(), Mark::new(), Mark::new());
    strip.process(&mut program);

    // The transform runs first: it applies TypeScript's own import
    // elision (type-only and unused imports disappear) and may leave an
    // empty `export {}` module marker behind, which is dropped here.
    // Whatever module syntax remains is a real import or export, which a
    // plain script host cannot evaluate.
    if let Program::Module(module) = &mut program {
        module
            .body
            .retain(|item| !matches!(item, ModuleItem::ModuleDecl(ModuleDecl::ExportNamed(export)) if export.specifiers.is_empty() && export.src.is_none()));
        for item in &module.body {
            let ModuleItem::ModuleDecl(declaration) = item else {
                continue;
            };
            let type_only_import = match declaration {
                ModuleDecl::Import(import) => {
                    import.type_only
                        || (!import.specifiers.is_empty()
                            && import.specifiers.iter().all(ImportSpecifier::is_type_only))
                }
                _ => false,
            };
            if type_only_import {
                continue;
            }
            let location = cm.lookup_char_pos(declaration.span().lo);
            return Err(CompileError::ModuleSyntax(CompileDiagnostic {
                path: path.to_string(),
                line: location.line as u32,
                column: location.col_display as u32 + 1,
                message: "module syntax (import/export) is not available in game scripts; define onTick as a plain script"
                    .to_string(),
            }));
        }
    }

    let mut bytes = Vec::new();
    {
        let mut emitter = Emitter {
            cfg: Config::default()
                .with_minify(false)
                .with_target(EsVersion::Es2020),
            cm: cm.clone(),
            comments: None,
            wr: JsWriter::new(cm.clone(), "\n", &mut bytes, None),
        };
        emitter
            .emit_program(&program)
            .map_err(|error| CompileError::Internal(error.to_string()))?;
    }
    let javascript =
        String::from_utf8(bytes).map_err(|error| CompileError::Internal(error.to_string()))?;
    Ok(javascript)
}

fn diagnostic(
    cm: &SourceMap,
    path: &str,
    error: swc_ecma_parser::error::Error,
) -> CompileDiagnostic {
    let location = cm.lookup_char_pos(error.span().lo);
    CompileDiagnostic {
        path: path.to_string(),
        line: location.line as u32,
        column: location.col_display as u32 + 1,
        message: error.kind().msg().into_owned(),
    }
}

/// The swc-backed compiler behind [`moni_core::scripting::TypeScriptCompiler`].
/// The scripting plugin publishes it as the `script.compiler` service, so the
/// editor, the build steps, and the development tool share one
/// implementation.
#[derive(Debug, Default)]
pub struct SwcTypeScriptCompiler;

impl moni_core::scripting::TypeScriptCompiler for SwcTypeScriptCompiler {
    fn compile(
        &self,
        path: &str,
        source: &str,
    ) -> Result<String, moni_core::scripting::ScriptCompileError> {
        compile_typescript(path, source).map_err(|error| match error {
            CompileError::Syntax(diagnostics) => moni_core::scripting::ScriptCompileError::Syntax(
                diagnostics.into_iter().map(script_diagnostic).collect(),
            ),
            CompileError::ModuleSyntax(diagnostic) => {
                moni_core::scripting::ScriptCompileError::ModuleSyntax(script_diagnostic(
                    diagnostic,
                ))
            }
            CompileError::Internal(message) => {
                moni_core::scripting::ScriptCompileError::Internal(message)
            }
        })
    }
}

fn script_diagnostic(diagnostic: CompileDiagnostic) -> moni_core::scripting::ScriptDiagnostic {
    moni_core::scripting::ScriptDiagnostic {
        path: diagnostic.path,
        line: diagnostic.line,
        column: diagnostic.column,
        message: diagnostic.message,
    }
}

/// The script-compilation step: compiles every TypeScript file under the
/// project's `scripts/` directory and stages the JavaScript at the mirrored
/// `build/` path (`scripts/ui/panel.ts` → `build/ui/panel.js`), which is the
/// layout scenes reference. The project itself is never written.
#[derive(Debug, Default)]
pub struct ScriptCompileProvider;

impl moni_core::build::BuildProvider for ScriptCompileProvider {
    fn step(&self) -> moni_core::build::BuildStep {
        moni_core::build::BuildStep {
            id: "scripts".to_string(),
            provider: "core.scripting".to_string(),
            kind: moni_core::build::StepKind::ScriptCompile,
            after: vec![],
            inputs: vec!["scripts/".to_string()],
            outputs: vec!["build/".to_string()],
        }
    }

    fn run(
        &self,
        context: &mut moni_core::build::BuildContext,
        state: &mut moni_core::build::BuildState,
    ) -> Result<(), moni_core::build::BuildError> {
        context.check_cancelled()?;
        let source =
            moni_core::content::DirectoryContentSource::new(&context.request.project_root, false)
                .map_err(|error| {
                moni_core::build::BuildError::new(
                    "project_unreadable",
                    format!("could not open the project root: {error}"),
                )
            })?;
        let compiled = moni_core::scripting::compile_scripts_in(&source, &SwcTypeScriptCompiler)
            .map_err(|error| {
                moni_core::build::BuildError::new("script_compile_error", format!("{error}"))
            })?;
        state.compiled_scripts.clear();
        for (script, javascript) in compiled {
            let target = context.content_path(&script.output)?;
            std::fs::write(&target, javascript.as_bytes()).map_err(|error| {
                moni_core::build::io_build_error(
                    "could not stage a compiled script",
                    &target,
                    error,
                )
            })?;
            state
                .compiled_scripts
                .push(moni_core::build::CompiledScript {
                    source: script.source,
                    output: script.output,
                });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ScriptHost;
    use moni_core::engine::{Entity, ScriptState, Transform};

    const COUNTER: &str = r#"
interface Counter { value: number }

enum Step { Slow, Fast }

class Box<T> {
  constructor(public inner: T) {}
  get(): T { return this.inner; }
}

let count: number = 0;
const step: Step = Step.Fast;

function onTick(ctx: ScriptContext, dt: number): void {
  count += step;
  const boxed = new Box<Counter>({ value: count });
  ctx.log(`count-${boxed.get().value}`);
  ctx.setTransform({ x: ctx.entity.transform.x + (dt as number), y: 0, rotation: 0 });
}
"#;

    fn entity(source: &str) -> Entity {
        Entity {
            id: 1,
            name: "counter".to_string(),
            transform: Transform::default(),
            sprite: None,
            model: None,
            script: Some(ScriptState {
                source: source.to_string(),
                source_path: None,
                enabled: true,
                last_error: None,
            }),
            extensions: Default::default(),
        }
    }

    #[test]
    fn compiled_typescript_runs_in_the_real_script_host() {
        let javascript = compile_typescript("scripts/counter.ts", COUNTER).expect("compiles");
        assert!(
            javascript.contains("class Box"),
            "classes survive: {javascript}"
        );
        assert!(!javascript.contains("interface"), "types are erased");
        assert!(!javascript.contains(": number"), "annotations are erased");

        // The output is a plain script the QuickJS host executes, and the
        // script's state survives across ticks.
        let mut host = ScriptHost::new(&javascript).expect("the host accepts the output");
        let entity = entity(&javascript);
        let first = host.run_tick(&entity, 0, 0.5).expect("first tick");
        let second = host.run_tick(&entity, 1, 0.5).expect("second tick");
        assert_eq!(first.logs, vec!["count-1".to_string()]);
        assert_eq!(second.logs, vec!["count-2".to_string()]);
        assert_eq!(first.commands.len(), 1, "the script issued one command");
        assert!(
            first.commands[0].contains("\"x\":0.5"),
            "the transform command carries the compiled arithmetic: {}",
            first.commands[0]
        );
    }

    #[test]
    fn syntax_errors_report_every_location() {
        let error = compile_typescript(
            "scripts/broken.ts",
            "let a: number = ;\nfunction onTick(ctx) {\n  ctx.log(`x${`);\n}\n",
        )
        .expect_err("two syntax errors");
        let CompileError::Syntax(diagnostics) = &error else {
            panic!("expected syntax diagnostics, got {error:?}");
        };
        assert!(!diagnostics.is_empty(), "at least one diagnostic");
        for diagnostic in diagnostics {
            assert_eq!(diagnostic.path, "scripts/broken.ts");
            assert!(diagnostic.line >= 1 && diagnostic.column >= 1);
            assert!(!diagnostic.message.is_empty());
        }
        assert_eq!(
            diagnostics[0].line, 1,
            "diagnostics are ordered by location: {:?}",
            diagnostics
        );
        let text = error.to_string();
        assert!(text.starts_with("scripts/broken.ts:1:"), "{text}");
    }

    #[test]
    fn module_syntax_is_rejected_with_its_location() {
        // An import whose value is actually used is real module syntax.
        let error = compile_typescript(
            "scripts/imported.ts",
            "let ready: boolean = true;\nimport { helper } from \"./helper\";\nfunction onTick(ctx) { ctx.log(helper(ready)); }\n",
        )
        .expect_err("a used runtime import is module syntax");
        let CompileError::ModuleSyntax(diagnostic) = error else {
            panic!("expected a module syntax diagnostic, got {error:?}");
        };
        assert_eq!(diagnostic.path, "scripts/imported.ts");
        assert_eq!(diagnostic.line, 2);
        assert!(diagnostic.message.contains("import/export"));

        // Type-only imports carry no runtime meaning and are erased.
        let javascript = compile_typescript(
            "scripts/typed.ts",
            "import type { Nothing } from \"./nothing\";\nfunction onTick(ctx) { ctx.log(\"ok\"); }\n",
        )
        .expect("type-only import is erased");
        assert!(!javascript.contains("import"), "{javascript}");
    }

    #[test]
    fn output_paths_follow_the_source_paths() {
        assert_eq!(
            javascript_output_path("scripts/main.ts").expect("ts path"),
            "scripts/main.js"
        );
        assert_eq!(
            javascript_output_path("scripts/ui/panel.ts").expect("nested ts path"),
            "scripts/ui/panel.js"
        );
        let error = javascript_output_path("scripts/main.js").expect_err("not TypeScript");
        assert!(matches!(error, CompileError::Syntax(_)));
    }
}
