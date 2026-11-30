# Moni Engine

[中文](README.md) | English

Moni Engine is a lightweight 2D/3D engine kernel written in Rust. Its goal is a low-cost, stable game runtime that developers and agents can customize deeply. The architecture moves toward a small core, pluggable capabilities, and independent game repositories. Windows portable export, MSIX packaging and signing, and an independent player exist today; the plugin loader, the remaining editor work, and cross-platform exporters are not implemented yet.

## Currently runnable

- 2D rectangles, circles, transforms, layers, and SVG output.
- Basic 3D cubes, planes, and external FBX meshes (FBX meshes with the same source and color are shared by reference on the GPU) with orthographic/perspective cameras, depth testing, directional lighting, and material base colors.
- `.mnsc` v2 with v1 migration, core component registration, revocable dynamic component registration (schema-validated, stored via entity extensions), component migrators, session-registry scene validation (a failed validation never replaces the current world), unknown-data preservation, and agent-readable schemas.
- Directional/point lights, basic materials, and directional shadows.
- An NDJSON command protocol, world snapshots, fixed simulation ticks, persistent QuickJS scripting (with a global per-tick time budget), unified command metadata (self-described side effects and transactional capabilities), atomic batches, single-command and batch revision-based optimistic concurrency, dry-run previews, and idempotent request IDs.
- One `RuntimeSession` for `serve`/`client`/`editor`/`moni mcp`/the player: the same command dispatch, plugin lifecycle, and revision/event semantics.
- A single-thread static plugin host: two-phase startup (register schemas/services/commands/migrators, then start runtime systems), a `LateUpdate` closing stage, cached dependency scheduling, runtime access enforcement, a service registry, plugin command registration, cascade unregistration, and startup-failure rollback.
- Static manifests, domain/target filtering, dependency resolution, profiles/bundles/patches (including `serve`), and effective-tree export.
- Independent `.mngp` game projects, lockfiles, a minimal template, and the `new/run/doctor` CLI.
- Bounded asynchronous assets, reference/cancellation/timeout/cache management, `.mnec` cooked meshes, and concrete official plugin directories.
- Host-enforced permissions, permission-diff acceptance, SHA-256 manifest integrity, lockfile rollback, isolated imports, golden and compatibility/stability tests.
- A project-based editable scene editor (automatic project profile and main scene, recent projects, unsaved-changes modal, TypeScript errors located to entities; egui hierarchy tree, schema-driven inspector, undo/redo, atomic saves), play mode (pre-play snapshot with forward restore and a play-time editing lock), an asset browser, and viewport editing (click-select sync, 3-axis move gizmo, grid snapping, camera orbit/pan).
- Windows export and packaging: `moni build` produces a portable directory (`<identity>.exe`, a `content.zip` pack, and the `build.json` manifest); `--reproducible-check` proves two builds are byte-identical; `build.installer = "msix"` generates an MSIX package with the Windows SDK and Authenticode signing (credentials from the environment only); `moni dist` and `moni engine install` assemble and verify an engine distribution file by file.
- The `moni-player` runtime: it composes the game from the `build.json` and `content.zip` next to its executable. Release builds belong to the Windows GUI subsystem, log to a file, write crash reports, and support `--console`, `--check-content`, and `--self-check`. A `--no-default-features` build links neither the editor, the MCP server, tokio, egui, nor the TypeScript compiler (swc).
- An embedded TypeScript compiler (swc): `moni run`, the editor's scripts panel, and `moni build` compile `.ts` directly, so game projects need no Node.js or npm.
- The content source contract: sessions, scenes, scripts, asset loading, the editor, and the player share `ContentSource`; a pack implements the same interface as a directory; production engine code never reads the process working directory.
- A `moni mcp` MCP server: a thin control-plane adapter whose 15 high-level tools (including `project_build`) all route through session command dispatch with NDJSON-identical semantics.
- GitHub Actions CI: format check, workspace tests, TypeScript checks, the display-free compatibility subset and template E2E (ubuntu), plus a Windows test-parity job.
- TypeScript declarations and 2D/3D examples.

```bash
npm install
npm run demo
npm run demo:3d
```

## Reading path for agents

Choose the directory that owns the task and read its README before loading more of the repository.

| Directory | Responsibility | Read it when |
|---|---|---|
| [`src/`](src/README_en.md) | Composition root: the `moni` library, the `moni` and `moni-player` binaries, the CLI, and the development client | Changing command composition, the CLI, the player, or the development client |
| [`crates/moni-core/`](crates/moni-core/README_en.md) | World simulation, plugin-host contracts, profiles, scene formats, the protocol, and content sources | Changing core data models, command dispatch, or the plugin host |
| [`sdk/`](sdk/README_en.md) | Service definitions, plugin lifecycle, manifests, permissions, and migrations | Changing public plugin contracts |
| [`plugins/`](plugins/README_en.md) | Official plugin taxonomy, dependency rules, and capability seams | Adding or changing a pluggable capability |
| [`plugins/rendering/`](plugins/rendering/README_en.md) | Materials, lighting, shadows, post-processing, and render pipelines | Changing visuals or render architecture |
| [`plugins/assets/`](plugins/assets/README_en.md) | File readers, asset import, runtime loading, and caching | Adding model, texture, audio, or other formats |
| [`plugins/gameplay/`](plugins/gameplay/README_en.md) | Physics, animation, audio, input, UI, networking, and other game systems | Adding reusable game mechanics |
| [`plugins/scripting/`](plugins/scripting/README_en.md) | Script languages, agent control, debugging, and hot reload | Changing scripting or automation interfaces |
| [`plugins/editor/`](plugins/editor/README_en.md) | Visual editor, controls, and project operations | Building the editing interface |
| [`plugins/platforms/`](plugins/platforms/README_en.md) | Platform support, builds, exports, and installable packages | Adding Windows, Linux, HarmonyOS, or other targets |
| [`plugins/platforms/windows/`](plugins/platforms/windows/README_en.md) | Windows export assembly, MSIX packaging, and signing | Changing export artifacts, installers, or signing |
| [`plugins/diagnostics/`](plugins/diagnostics/README_en.md) | Profiling, logging, replay, and diagnostics | Providing runtime measurement and diagnostics |
| [`profiles/`](profiles/README_en.md) | Named profiles, reusable bundles, and ordered patches | Changing plugin composition for a runtime environment |
| [`tools/`](tools/README_en.md) | Engine Hub, project tools, plugin installation, and dependency resolution | Changing installation, projects, or package management |
| [`tools/build/`](tools/build/README_en.md) | The export executor and content-pack step | Changing build execution, staging, or artifact moves |
| [`sdk/build.md`](sdk/build_en.md) | Build plans, content packs, `build.json`, MSIX, and signing contracts | Changing export formats or error codes |
| [`templates/`](templates/README_en.md) | Independent game repository templates | Changing initial project contents |
| [`testing/`](testing/README_en.md) | Real-composition, compatibility, rendering, and performance acceptance | Adding tests or regression requirements |
| [`examples/`](examples/README_en.md) | Runnable script examples | Exercising the existing client |

## Engine and game repository boundary

This repository contains the engine kernel, SDK, official plugins, compositions, tools, templates, and tests. Creating a game must not require copying or modifying engine source.

The workflow uses an installed engine version to create an independent game repository:

```text
my-game/
  game.mngp          # Project name, engine version, default profile, default scene, plugins, and dependencies
  moni.lock          # Snapshot of the actual plugin tree generated by `moni new`
  scenes/            # Scene files (.mnsc)
  scripts/           # TypeScript game logic
```

`moni new` copies [`templates/minimal-game/`](templates/README_en.md), generates `moni.lock`, and initializes an independent Git repository; `moni run` compiles the TypeScript with the embedded compiler and starts the client inside the project directory; `moni build` exports the portable game and installer; `moni doctor` validates the project, scene, profile, lockfile, and export prerequisites. Validation fails when the engine version recorded in `game.mngp` differs from the running engine. The project and lockfile format contract is in [sdk/project-format_en.md](sdk/project-format_en.md); the export and installer contract is in [sdk/build_en.md](sdk/build_en.md). Reusable third-party plugins also belong in their own repositories and are installed by compatible version. Only officially maintained plugins live under `plugins/` in this repository.

## Performance and stability requirements

Performance and stability are acceptance requirements for default-enabled features, not cleanup work after feature completion.

- Measure CPU and GPU frame time separately, including p95, p99, and stutters rather than average frame rate alone.
- Track steady-state memory, asset loading time, startup time, package size, and resource growth during long runs.
- Benchmarks use release builds, fixed scenes and simulation input, warmup, and a reproducible environment.
- A disabled plugin must add no per-frame CPU/GPU work. Activation, deactivation, and unloading must not leak resources or background work.
- Hot paths must avoid unbounded allocation, blocking file I/O, synchronous GPU readbacks, and cross-process calls.
- Do not claim better performance or lower cost than Godot, Unity, Unreal Engine, or another implementation without benchmark data.

Release CPU and GPU baselines are available through `npm run benchmark`, with reports under `target/benchmarks/<label>/`. Benchmarks load two FBX files and orthographic/perspective `.mnsc` scenes from `testing/assets/`, totaling about 1.98 million vertices. FBX vertices and model matrices are reused on the GPU, QuickJS persists per scripted entity, and main/shadow passes are sampled every 30 frames when supported. Memory curves and a multi-scene matrix remain uncovered, so these results do not establish overall performance goals.

## Iteration order

| Stage | Deliverables | Exit condition |
|---|---|---|
| A. Current kernel | Existing 2D, basic 3D, protocol, and scripting | Real rendering and protocol calls run successfully |
| B. Plugin foundation | Performance baseline, service definitions/providers/consumers, reversible lifecycle, versioned manifests, profiles/bundles/patches, and project lockfiles/templates | Repeatable measurements, safe real-profile composition and disposal, and no game dependency on engine source paths |
| C. Content and visuals | Asset import, models/textures, materials, lighting, shadows, and replaceable pipelines | Measured large-scene performance and stable imports |
| D. Game production | Game systems, script debugging/hot reload, and the visual editor | The editor adds no cost to player builds |
| E. Publishing | Platform exports, dependency collection, signing, and reproducible packaging | Every target passes testing with its actual installable artifact |
| F. Follow-up | Input and gameplay plugins, service-based assets and UI, textures/animation/audio, display-free render self-checks, and further platform targets | Each item has an implementation and measurements |

Windows export, MSIX packaging, signing, and reproducible builds are implemented and tested for stage E's Windows target; other platforms remain planned.

## Documentation convention

Each responsibility directory keeps Chinese in `README.md` and English in `README_en.md`; update both together. A README covers its own responsibilities, interfaces, performance requirements, current limitations, and direct children. Keep implementation detail in the lowest owning directory. Mark planned capabilities explicitly and never present them as supported features.

See [LICENSE](LICENSE).
