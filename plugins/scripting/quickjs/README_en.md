# QuickJS scripting plugin

[中文](README.md) | English

`mod.rs`, `runtime.rs`, and `plugin.rs` form the `core.scripting` plugin: one persistent QuickJS runtime per entity turns JavaScript into engine commands validated by Rust, and `compile.rs` provides the embedded TypeScript compiler (swc) under the `compile` feature. Scripts run on the logic thread inside fixed frames.

## Current behavior

- Source compiles once at host creation and top-level state survives ticks. Hosts are rebuilt only when the whole world is replaced (load or reset); ordinary command revisions never disturb running scripts.
- Pause/resume preserves state; replacement, errors, despawn, reset/load, and shutdown clean the host.
- CPU time, memory, stack, commands, logs, and result size are bounded.
- All scripts within one logic frame share a default 10ms wall-time budget (see below); over-budget scripts are skipped, not disabled, and execution order rotates per tick with one bounded summary event.
- `Date`, `Math.random`, and `performance` are disabled to preserve deterministic engine data.
- World snapshots store source and resource paths, not the JavaScript heap.

QuickJS contexts and `Rc` state never cross threads; other systems interact through command buffers.

## Services

- `script.runtime` (provided at start): `Box<dyn ScriptRuntime>`, consumed by `core.simulation`. Simulation refuses to start without a running provider, and removing the provider cascades to its consumers.
- `script.compiler` (provided at registration, with the `compile` feature): `Arc<dyn TypeScriptCompiler>`, shared by the editor's Scripts panel, `moni run`, and the build steps, so consumers never depend on this crate. A player build without the feature registers no compiler service and links no swc.

## TypeScript compilation

`compile.rs` parses TypeScript with swc and erases types: interfaces, type aliases, enums, generic classes and functions, and parameter properties work, and `import type` counts as having no runtime meaning and is removed. Remaining `import`/`export` statements are rejected with a located error, because script hosts evaluate plain scripts. Diagnostics carry file, line, and column, and all syntax errors are reported at once. The `scripts` build step compiles `scripts/**.ts` into `build/**.js` in the exported content without writing the project directory.

## Per-tick script time budget

All script hosts within one logic frame share a wall-time budget, 10ms by default, adjustable through `QuickJsScriptRuntime::with_tick_budget` / `set_tick_budget`. The budget accumulates the elapsed time of every `run_tick` call within the tick; once exhausted, remaining runnable entities are skipped for that tick rather than disabled: their hosts and `enabled` state stay untouched, execution resumes from the rotated order on the next tick, and one bounded `script_budget_exceeded` summary event is recorded.

The 10ms default follows from the roughly 16.7ms whole-frame budget at 60 FPS: scripting takes only a fraction of it, leaving headroom for the rest of the engine. The per-script 50ms `script_timeout` limit is unchanged; the budget only bounds the combined cost of all scripts within one tick. This is a structural guard against script volume overwhelming the frame; the repo holds no measurements for this budget and claims no performance improvement from it.

## Limitations

QuickJS remains a static built-in provider without a dynamic ABI, breakpoint debugging, hot-reload state migration, Promise job execution, or an independent permission system. Script hosts have no module system: `import`/`export` are rejected, so game scripts are plain scripts defining `onTick`.

## Tests

`cargo test -p moni-script` covers compilation (compiled output running in a real QuickJS host, located syntax errors, module-syntax rejection, output paths), script-state continuity through the host and rebuild on world replacement, and the budget skip with rotation.
