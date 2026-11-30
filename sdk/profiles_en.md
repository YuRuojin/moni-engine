# Plugin manifests and profile composition

[中文](profiles.md) | English

`crates/moni-core/src/profile.rs` provides the static manifest contract, dependency resolution, target filtering, profile patches, and effective plugin-tree export. Bundles and named profiles live in [`profiles/profiles.json`](../profiles/README_en.md) (embedded at build time), and the concrete plugin manifests are provided by the composition root's static table (`plugin_manifests` in `src/bootstrap.rs`) through `PluginRegistrySource`; core depends on no plugin crate, and `core.simulation` is provided by core itself. Adding a plugin means adding its manifest and factory to the composition-root table plus the target bundle in the data file. No dynamic registry or dynamic-library ABI is involved.

## Plugin manifests

A `PluginManifest` contains:

- `id`, `version`, and `api_version`
- direct dependencies with `optional` markers
- conflicting plugins
- permission declarations
- resource declarations
- module descriptors

`PLUGIN_API_VERSION` is currently 1. Unknown plugins, missing required dependencies, conflicts, and incompatible API versions fail explicitly.

## Modules and target filtering

Module domains are `runtime`, `editor`, `build`, `developer`, and `test`. Modules may restrict OS, CPU architecture, and `debug`, `release`, `shipping`, or `test` build configuration; empty lists mean unrestricted.

`Target::current()` uses the current OS, architecture, and configuration. Plugins without a matching module are excluded from the effective tree.

## Dependency resolution

The resolver:

1. Expands ordered bundles and explicit plugin declarations.
2. Applies ordered enable/disable patches, merges plugin configuration, and rejects unknown targets.
3. Recursively includes required dependencies; optional dependencies are included only when explicitly requested, and dependency version constraints are verified.
4. Reports missing dependencies, disabled required dependencies, dependency cycles, and unsatisfied version constraints with concrete paths.
5. Applies target filtering and conflict checks after topological sorting.

A required dependency disabled by a patch is an error rather than a silent skip. Version requirements support `*` (any), `X.Y.Z` (exact), `^X.Y.Z` (semver caret: same major; for `0.x`, same minor), and comma-separated `>=`/`<=`/`>`/`<`/`=` comparators; an unparseable requirement rejects every version (fail closed).

## Ordered patches and plugin configuration

Patches apply in declaration order. Besides the `enabled` switch, a patch may carry a `config` object handed to the plugin's `configure` before instantiation; later patches override keys set by earlier ones. Config on a disabled plugin or on capability-only plugins (`core.fbx`/`core.editor`) is an explicit error. Project `game.mngp` patch arrays and the CLI `--plugin-config ID=JSON` flow through the same ordered merge, and the merged configuration is exported with the effective tree.

```json
{
  "plugin": "core.simulation",
  "enabled": true,
  "config": { "tickRate": 250 }
}
```

## Current bundles

- `minimal`: empty composition.
- `default`: `core.simulation`, `core.render`, and `core.fbx`.
- `headless`: empty composition with no window, GPU, QuickJS, or FBX initialization.
- `editor`: `core.simulation`, `core.render`, `core.fbx`, and `core.editor`. `core.simulation` is registered with the bundle but stays unstarted until the editor's play mode starts it; the QuickJS runtime is installed by the composition root when building the editor session — script components stay inert data outside play mode and execute with the simulation ticks during play.
- `serve`: `core.simulation`, used by the agent/CLI control path; the composition root installs the QuickJS runtime when building the session.

## Instantiation and pruning boundary

`Profile::instantiate` creates only plugins in the effective tree that have static factories. `core.render` fails without a window and cannot be used for headless execution. Without `core.fbx`, no FBX parsing or upload occurs.

Current pruning happens in the **effective tree and runtime instantiation layer**: unselected modules are not initialized. Cargo features, link-time binary pruning, and target-package pruning are not implemented, so binary-size optimization must not be claimed.

## Inspection commands

```bash
cargo run -- profile list
cargo run -- profile dump --profile default
cargo run -- profile dump --profile default --patch core.render=off
cargo run -- headless --profile headless
cargo run -- headless --profile minimal
```

`profile dump` exposes the target, dependency order, modules, permissions, and resources for agents and build tools.
