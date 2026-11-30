# src: the composition root

[中文](README.md) | English

`src/` is the composition root: the `moni` library plus two binaries (the development tool `moni` and the player `moni-player`), and the only place allowed to name concrete plugin types. Kernel facts — world data, command dispatch, the plugin host, and profile resolution — live in [`crates/moni-core/`](../crates/moni-core/); game mechanics, the editor, file-format importers, and platform packaging belong to their own plugin crates, and this layer only composes and hosts the frontends.

## Modules

| File | Responsibility |
|---|---|
| `lib.rs` | Library entry and feature split: `build` (export), `editor`, `mcp`, `developer-tools` |
| `main.rs` | CLI subcommands: `new/run/doctor/build/dist/engine`, `cook`, `scene`, `serve`, `mcp`, `headless`, `profile`, `client`, `editor`, `benchmark`, `fuzz`, `demo`, `capabilities` |
| `bootstrap.rs` | The static plugin manifest table, plugin factories, `Workspace` (content and user data sources), and the `serve`/`mcp`/`client`/`headless` session builders |
| `build_support.rs` | `moni build`: export template resolution, provider assembly, the executor, MSIX packaging and signing, `--verify`/`--sandbox`/`--reproducible-check` |
| `dist_support.rs` | `moni dist` and `moni engine install/verify`: the engine distribution zip and per-file verification |
| `player_runner.rs` | The player path: reads `build.json` and `content.zip`, composes the session, runs the window loop, `--check-content`/`--self-check`, logging and crash reports |
| `player.rs` | The `moni-player` entry: the GUI subsystem attribute and the startup-failure dialog fallback |
| `logging.rs` | stderr logging for the tool and file logging for the player |
| `client.rs` | The development client: `winit` window, redraw, catch-up stepping, and render-benchmark capture on top of `RuntimeSession` |
| `mcp.rs` | `moni mcp`: the MCP server and its 15 high-level tools, a thin control-plane adapter dispatching everything through `RuntimeSession` |
| `benchmark.rs` | `moni benchmark`: release simulation-tick benchmark capture and reports |
| `fuzz.rs` | Structured in-process parser fuzzing |
| [`crates/moni-core/src/session.rs`](../crates/moni-core/README.md) | `RuntimeSession`: the runtime path shared by every frontend, plus the idempotent request cache |
| [`crates/moni-core/src/host.rs`](../crates/moni-core/README.md) | Plugin host: dependency-scheduled systems (cached), access enforcement, service registry, plugin commands, and cascade unregistration |
| [`plugins/rendering/wgpu/`](../plugins/rendering/wgpu/README_en.md) | `wgpu` device, 2D/3D/shadow pipelines, FBX loading, model matrices, culling, and GPU timestamps |
| [`plugins/editor/scene-viewer/`](../plugins/editor/scene-viewer/README_en.md) | Editable scene editor (project detection, panels, play mode) |
| [`plugins/scripting/quickjs/`](../plugins/scripting/quickjs/README_en.md) | Persistent QuickJS hosts, the embedded TypeScript compiler, limits, and command collection |
| [`plugins/platforms/windows/`](../plugins/platforms/windows/README_en.md) | Export assembly, MSIX packaging, and signing |
| [`tools/build/`](../tools/build/README_en.md) | The export executor and content-pack step |
| [`profiles/`](../profiles/README.md) | Named profiles (including `serve`), bundles, and effective trees |

## Core boundary

`serve`, `client`, `editor`, `moni mcp`, and the player share one `RuntimeSession`: one command dispatch, one plugin lifecycle, one revision and event semantics. GUI input (such as viewer camera moves) goes through the public command API, so human and agent scene edits stay interchangeable.

The session owns a content source and a user data source: the development tool's `Workspace` points at the project directory, and the player combines a content pack with `%LOCALAPPDATA%\Moni\games\<identity>`. Opening another project replaces the content sources and never changes the process working directory.

Plugins are statically registered in Rust; the manifest table and factories in `bootstrap.rs` are the only assembly point, and no other crate names a concrete plugin type.

## Performance and stability

- World snapshots and events need clear ownership; plugins must not corrupt core state through undeclared access, which the host rejects at runtime.
- Simulation must remain reproducible. Expensive systems must not create unbounded catch-up or task queues.
- A `--no-default-features` player links neither the editor, the MCP server, tokio, egui, nor the TypeScript compiler (swc); verify with `cargo tree -p moni --no-default-features`.
- Exports are assembled in a staging directory and moved into place in one step, so a failure leaves no half-finished artifact; two builds are proven byte-identical by `--reproducible-check`.
- Measure core hot paths with the fixed external FBX scenes in `npm run benchmark`, and exercise orthographic, perspective, and protocol paths. One scene's results must not be extrapolated to other workloads.

## Current limitations

In a session without an interactive desktop the player's window loop blocks in present: `--self-check` writes a timeout report and exits with code 2 instead of hanging, but display-free self-checks (offscreen rendering) are not implemented. The development client still advances fixed ticks from `RedrawRequested`. SVG output in `render.rs` covers only 2D sprites and is not the windowed wgpu pipeline.
