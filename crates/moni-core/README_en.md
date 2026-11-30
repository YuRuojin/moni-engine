# moni-core

[中文](README.md) | English

`moni-core` is the minimal core library shared by plugins: world simulation, plugin host contracts, static manifests and profile resolution, scene formats, content sources and content packs, build contracts, project and lockfile formats, and the NDJSON protocol. Core never names a concrete plugin; the composition-root binary is the only place that names concrete plugin types.

## File responsibilities

| File | Responsibility |
|---|---|
| `engine.rs` | `World`, entities, commands, events, revisions, the world generation, snapshot rollback, and fixed simulation ticks; built-in data such as 2D sprites and transforms |
| `components.rs` | Built-in component registration, revocable dynamic component registration stored via entity extensions, schema validation, and agent-readable schemas |
| `host.rs` | The plugin host: two-phase startup (register → start), the `LateUpdate` closing stage, dependency scheduling (cached), runtime access enforcement, the service registry, plugin command registration with permission enforcement, cascade unregistration, and startup-failure rollback |
| `plugins.rs` | `core.simulation`: the tick switch, the tick-rate configuration, and the `LateUpdate` system that advances the tick; host-side shared types |
| `profile.rs` | Static `PluginManifest`s, runtime-domain/target filtering, dependency resolution, named profiles, bundles, ordered patches, and effective-tree export |
| `scene.rs` | The `.mnsc` v2 scene format with adjacent v1 migration; scene and script I/O through a content source |
| `scene3d.rs` | 3D scene data types (vectors, cameras, lights, models) |
| `project.rs` | The `.mngp` game project (engine version, profile, scene, plugins, dependencies, the `build` export section), `moni.lock` generation and validation, and SHA-256 manifests |
| `protocol.rs` | The NDJSON command protocol: atomic batches, dry runs, idempotent request IDs, revision-based optimistic concurrency, `capabilities`, and world snapshot I/O |
| `content.rs` | The `ContentSource` contract, the directory implementation, user data roots, atomic writes, and escape protection |
| `pack.rs` | `PackContentSource` (read-only content pack), deterministic `write_content_pack`, and `verify_pack` |
| `build.rs` | Export contracts: the build plan and its ordering, the build context, the content index, `build.json`, the build report, `BuildProvider`, the scene-validation step, and project/MSIX identity naming |
| `frame_clock.rs` | The fixed-step clock: integer tick units, the catch-up cap, the next tick deadline, and the interpolation factor |
| `input.rs` | Input service definitions: key and mouse enums, `InputEvent`, the per-tick `InputState`, and the `InputSink` service name |
| `render.rs` | The 2D SVG output behind the protocol `render` command |
| `session.rs` | `RuntimeSession`: the runtime path shared by `serve`/`client`/`editor`/`moni mcp`/the player; it owns the content and user data sources and unifies command dispatch, plugin lifecycle, and the idempotent request cache |
| `scratch.rs` | Scratch directories for tests and build steps inside the workspace |
| `workspace.rs` | Path rules: rejects absolute paths, drive prefixes, and parent-directory escapes; atomic writes |

## Core boundary

- Core depends on no plugin crate and provides no privileged path that branches on a concrete plugin; replaceable behavior joins through service definitions, events, and revocable effect registrations.
- All file access goes through `ContentSource`: core never reads the process working directory; scene, script, and snapshot paths are relative to a content or user data source.
- Lifecycle registrations are revocable: unregistering a plugin rolls back its services, commands, systems, and component registrations together, and a failed `start` leaves the same state a successful `stop` would.
- Validation completes before the world changes: schema failures, unknown required data, or incompatible permissions return structured errors instead of replacing the current world.
- GPU and window code are outside core; rendering, scripting, editor, and platform implementations live in their plugin directories.

## Performance and stability

- World snapshots and events have explicit ownership; undeclared runtime access by plugins is rejected.
- Simulation ticks stay reproducible; system task counts, request cache bytes, and catch-up ticks all have explicit bounds.
- Protocol writes, scene saves, and lockfiles use an atomic write path so interruptions never corrupt existing files.
- Content packs are written deterministically and read on worker threads.

## Current limitations

There is no dynamic plugin ABI, external plugin repository, or typed storage for third-party components; the SVG output in `render.rs` covers 2D sprites only and is a separate pipeline from windowed wgpu rendering. `input.rs` defines state and events only: the `core.input` provider is not implemented yet. Content pack entries expose no modification time. Bundles and named profiles come from `profiles/profiles.json` (embedded at build time), and concrete plugin manifests live in the composition root's static table, so core code names no plugin.
