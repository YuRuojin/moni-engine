# Build and export contracts

[中文](build.md) | English

The export pipeline turns an independent game project into a distributable directory and an installer. The contract types live in `crates/moni-core/src/build.rs`, the executor in `tools/build`, and the step providers in the scripting, asset, platform, and build-tool crates. This document defines the formats and error codes; the owning directory READMEs hold implementation detail.

## Build plan

- `BuildPlan`: format tag `moni-build-plan`, version 1, fields `project`, `target`, `configuration`, `steps`.
- `BuildStep`: unique `id`, executing `provider`, `kind`, `after` dependencies, project-relative `inputs`/`outputs`.
- Step kinds: `script_compile`, `asset_cook` (content collection), `scene_validate` (read-only), `pack` (content archive), `assemble` (distributable directory), `verify` (reserved).
- Ordering is a dependency topological sort: unknown dependencies fail with `unknown_step_dependency`, self-dependencies or cycles with `cyclic_build_plan`, duplicate IDs with `duplicate_step`. Equal-rank steps keep declaration order, so `--dry-run` output is byte-stable.

The steps `moni build` composes today:

| ID | Provider | Kind | After | Effect |
|---|---|---|---|---|
| `scenes` | `core` | `scene_validate` | — | Validates the entry scene and every `.mnsc` the content includes; records the entry scene |
| `scripts` | `core.scripting` | `script_compile` | — | Compiles `scripts/**.ts` to `build/**.js` in the content with the embedded compiler |
| `assets` | `core.assets` | `asset_cook` | — | Collects project files matching `build.content` (no `.ts`) and records their digests |
| `pack` | `moni-build` | `pack` | `scenes`, `scripts`, `assets` | Writes `content.zip` and the content index |
| `assemble` | `platform.windows` | `assemble` | `pack` | Copies the player as `<identity>.exe` and applies icon and version resources |

## Build context

- `BuildContext`: project root, target (`windows-x86_64`), configuration (`release`/`shipping`), staging directory, cancellation token, output size limit (4 GiB).
- Steps write only into staging: `content/` (becomes the pack), `dist/` (becomes the export), `work/` (intermediates).
- Paths are project-relative; absolute paths, drive prefixes, and `..` fail with `invalid_build_path`. Cancellation is checked between steps and fails with `build_cancelled`.
- After every step succeeds the executor writes `build.json`, checks the size limit, and renames `dist/` into the output directory in one move. A failed build removes staging and leaves the output directory without a new or replaced export.

## Content index and content pack

- The content index (`ContentIndex`) records path, SHA-256, and byte size per file, sorted by path; `contentSha256` covers the canonical serialization.
- The content pack is a zip (`content.zip`): sorted entry paths, fixed timestamps, deflate for text entries and stored for the rest, so two builds of the same sources are byte-identical.
- At runtime `moni-core`'s `PackContentSource` reads it: random reads, listing, size queries. Writes fail with `PermissionDenied`; modification times and on-disk paths fail with `Unsupported`. `--check-content` compares size and SHA-256 per entry (`content_missing`/`content_mismatch`).

## Export directory and `build.json`

The directory is `<identity>-<productVersion>-windows-x86_64`, where the identity derives from the project name (lower-case letters, digits, single dashes; `game` when empty). Contents:

```text
<dir>/
  <ident>.exe      the player (icon and version resources when rcedit is available)
  content.zip      the content pack
  build.json       the export manifest
```

`build.json` (`moni-build-manifest` version 1, camelCase, unknown fields rejected):

| Field | Meaning |
|---|---|
| `project` | Project identity, also the MSIX identity name |
| `productName`, `productVersion` | Product name and semantic version |
| `target`, `configuration`, `engineVersion` | Target, configuration, engine version |
| `entryScene` | Content-relative entry scene |
| `contentFile`, `contentSha256`, `content` | Pack name, overall digest, per-file index |
| `profile` | Runtime composition of the exported game (bundles, explicit plugins, patches) |
| `signature` | `unsigned` or `authenticode` |
| `steps` | Step IDs that produced the export, in execution order |

The player reads `build.json` and `content.zip`, composes its plugins from `profile`, loads `entryScene`, and never reads a source directory.

## The `build` section of `game.mngp`

Every field has a default, so a project without the section behaves exactly as before:

| Field | Default | Meaning |
|---|---|---|
| `targets` | `["windows-x86_64"]` | Export targets; other targets are rejected |
| `configuration` | `release` | `release` or `shipping` |
| `product.name` | project name | Display name |
| `product.version` | `0.1.0` | Semantic version; MSIX needs four parts, revision filled with 0 |
| `product.publisher` | `CN=Moni` | Installer publisher |
| `product.icon` | none | Project-relative `.ico`; requires rcedit |
| `content.include` | `scenes/**`, `scripts/**`, `assets/**` | Content globs |
| `content.exclude` | empty | Excluded after include |
| `installer` | `msix` | `msix` (portable directory plus package) or `none` |
| `updateUrl` | none | `.appinstaller` update address; requires `msix` and signing credentials |

## Commands

```bash
moni build [--target windows-x86_64] [--configuration release|shipping]
           [--output PATH] [--dry-run] [--json] [--verify] [--sandbox]
           [--reproducible-check]
moni dist [--output PATH] [--skip-build]
moni engine install PACKAGE.zip
moni engine verify DIRECTORY
```

- `--dry-run` prints the plan, export directory name, output root, and player template path; it writes nothing.
- `--json` prints one JSON document: the build report plus an `installer` block (package path, signature kind, signed files).
- `--verify` runs the player's `--self-check` after the export; `--sandbox` runs it inside Windows Sandbox (a generated `.wsb` maps the export read-only and disables networking).
- `--reproducible-check` builds twice and compares every output digest, failing on any difference.

## Build report

`build-report.json` is written into the output root on success and failure: `ok`, `project`, `target`, `configuration`, `contentSha256`, `steps` (`id`, `provider`, `ok`, `durationMs`, `error`), `outputs` (`path`, `bytes`, `sha256`), `error`. The MCP `project_build` tool returns the same structure.

## MSIX and signing

- The identity is the project identity (padded to 3 characters with `-game`), the application id is its alphanumeric form, and the version is four-part `Major.Minor.Build.0`.
- The manifest requires `runFullTrust` and declares the execution alias `<identity>.exe`. `MakeAppx pack` runs on a staging copy, so the portable directory stays clean.
- Missing `MakeAppx.exe`/`signtool.exe` are structured errors; tools are looked up on PATH and in `Windows Kits\10\bin\<version>\x64`.
- Signing uses Authenticode SHA-256 with an RFC 3161 timestamp: `MONI_SIGN_PFX` plus `MONI_SIGN_PFX_PASSWORD`, or `MONI_SIGN_THUMBPRINT`; the timestamp server is `MONI_SIGN_TIMESTAMP_URL` (default `http://timestamp.digicert.com`). Signatures are verified with `signtool verify` immediately; credentials never reach the repository, logs, or artifacts.
- `updateUrl` without signing credentials fails the build.

## Error codes

| Code | Meaning |
|---|---|
| `unknown_step_dependency` | A step depends on an unknown step |
| `cyclic_build_plan` | Dependency cycle (including self-dependency) |
| `duplicate_step` | Duplicate step ID |
| `invalid_build_path` | Path is not project-relative |
| `build_cancelled` | Build cancelled |
| `invalid_build_manifest` | `build.json` tag or version mismatch |
| `serialization_error` | Plan, index, or manifest cannot be serialized |
| `project_unreadable` | Project directory or file unreadable |
| `invalid_scene` | Entry or content scene validation failed |
| `script_compile_error` | TypeScript compilation failed (file, line, column) |
| `invalid_script` | Script is not UTF-8 text |
| `empty_content` | Content directory is empty |
| `pack_failed` | Content pack write failed |
| `missing_player_binary` | Player template not found |
| `missing_rcedit` | An icon is configured but rcedit is unavailable |
| `rcedit_failed` | rcedit failed |
| `output_too_large` | Export exceeds the size limit |
| `missing_export_directory` | Assembly produced no `dist/` |
| `unknown_build_provider` | No provider for a planned step |
| `invalid_profile` | Export composition does not resolve |
| `invalid_content_globs` | Content globs do not compile |
| `project_build_failed` | An external tool (e.g. MSIX) failed |
| `content_missing` / `content_mismatch` | Pack and index disagree |

## Engine distribution

`moni dist` assembles the distribution zip: `bin/moni.exe`, `export-templates/windows-x86_64/{release,shipping}/player.exe`, `templates/minimal-game/`, `types/engine-api.d.ts`, `schemas/capabilities.json`, `LICENSE`, `README.md`, and `engine.json` (version, target, per-file SHA-256). `moni engine install` unpacks into a temporary directory, verifies every digest, then renames the tree to `%LOCALAPPDATA%\Moni\engines\<version>`; `moni engine verify` rechecks an installed directory.

## Current limits

- The only target is `windows-x86_64`; `shipping` and `release` share one player build (the profile differs at the Cargo layer).
- Icon and executable version resources need rcedit, which the repository does not distribute; without it the export proceeds and the executable keeps the template resources.
- MSIX is x64 only; no `.msixbundle`, `.msixupload`, or store submission package.
- The content pack does not convert assets: `.fbx` is exported as-is (the runtime reads it) and `.mnec` is produced explicitly with `moni cook`.
- Reproducibility is verified by two builds on the same machine; different machines or rustc versions are not guaranteed byte-identical.
