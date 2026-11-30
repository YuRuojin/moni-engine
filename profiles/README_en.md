# Profiles and bundles

[中文](README.md) | English

`profiles/` follows the dsh composition model: **a profile is a named composition, a bundle is a reusable layer of plugin declarations, and a patch is an ordered override**. Concrete game capabilities never live here; rendering, physics, editing, and other features remain plugins.

## Composition model

- **Bundle**: identified plugin declarations, default settings, and dependencies reused by multiple profiles.
- **Profile**: ordered bundles, additional plugins, and its own patches forming an editor, player, automation, or server environment.
- **Patch**: replaces settings or inserts plugins by declaration identity without modifying bundle source.
- **Launch adapter**: resolves a named profile and starts the host rather than implementing a separate hardcoded feature composition.

Current static compositions are `minimal`, `default`, `editor`, `headless`, and `serve` (the agent/CLI control path, wiring `core.scripting` and `core.simulation`; `core.simulation` declares a required dependency on `core.scripting`, so disabling the scripting provider makes any composition containing the simulation provider fail resolution). Bundles, named profiles, and patch layers (including the editor's `editor-tools` tool plugins and render config) are defined in [`profiles.json`](profiles.json) in this directory; `crates/moni-core` embeds the file with `include_str!` at build time and resolves from it. Changing the composition means editing the data file and the composition root's static manifest table. `base`, `player`, and `server` remain future directions. Headless initializes no window, GPU, QuickJS, or FBX provider instead of maintaining another engine. See [`sdk/profiles_en.md`](../sdk/profiles_en.md) for the contract.

## Ordered overrides

The target resolution order is the profile's ordered bundles, project plugin declarations, project patches, user patches, then per-run or agent patches. Later layers may override earlier configuration. The final effective plugin tree must be exportable, inspectable, and reproducible.

Game repositories receive an initial profile through [`templates/`](../templates/README_en.md); [`tools/`](../tools/README_en.md) installs and resolves plugins; [`sdk/`](../sdk/README_en.md) defines declarations and dependency rules.

## Service composition

Profiles compose capabilities without calling concrete providers directly. Every replaceable capability separates service definition, service provider, and consumer, with explicit provider selection. Unloading a plugin reverses its service, event, task, and resource registrations.

## Performance and stability

- Unselected plugins are excluded from the effective tree and instantiation. Cargo features and link-time pruning are not used for the engine tree; the player binary excludes the editor and MCP server through Cargo features (see [`src/README.md`](../src/README_en.md)).
- An exported game uses the project's declared profile: `build.json` carries the resolved composition and the player instantiates from it. A dedicated `player` bundle remains a future direction.
- Configuration overrides cannot bypass permission, dependency, or compatibility validation.
- Measure startup, memory, binary size, and shutdown cleanup for every profile, and identify the declaration layer responsible for a patch failure.

## Current limitations

Static manifests, target filtering, dependency resolution, minimal/default/headless/editor/serve bundles, ordered enable/disable patches, effective-tree export, and runtime instantiation pruning exist, together with project profiles (`game.mngp`'s `profile`, `plugins`, and `patches` share one path with the CLI's `--plugin-config`). External manifest loading, dynamic registries, link-time pruning, a dedicated `player` bundle, and server compositions remain unimplemented.
