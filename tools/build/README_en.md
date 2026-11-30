# moni-build: the build executor

[中文](README.md) | English

`moni-build` executes the engine's export plan: it runs provider-owned steps in dependency order, stages their output, moves the finished export into place in one step, and leaves no new artifact behind when a step fails. The contract types (plan, context, content index, `build.json`, report, `BuildProvider`) live in [`crates/moni-core/src/build.rs`](../../crates/moni-core/src/build.rs); details are in [`sdk/build.md`](../../sdk/build_en.md).

## Modules

| File | Responsibility |
|---|---|
| `executor.rs` | `execute`: staging directory, step loop, `build.json`, size limit, atomic directory move, report; `export_directory_name` and `project_identifier` naming rules |
| `lib.rs` | `ContentPackProvider`: packs staged content into `content.zip` and builds the content index; `stage_files` and `read_staged_content` for steps |

## Execution semantics

- Steps write only into the `content/`, `dist/`, and `work/` staging directories; the output directory gains nothing before every step succeeds.
- Cancellation is checked between steps. A failure removes staging and writes `build-report.json` into the output root, returning the original error.
- The export directory is `<identity>-<productVersion>-windows-x86_64`; the identity uses lower-case letters, digits, and single dashes, falling back to `game`, and MSIX identities are padded with `-game` to three characters.
- The output size limit is 4 GiB (`moni_core::build::MAX_OUTPUT_BYTES`); a larger export fails with `output_too_large`.

## Boundary

The crate defines no contract types and names no concrete plugin; scripting, asset, platform, and build-tool crates implement providers, and the composition root assembles them into the plan. Serialization rejects unknown fields.

## Tests

`cargo test -p moni-build` covers identity and export-directory naming, dependency ordering with cycle/duplicate/unknown errors, packing staged content with index records, empty-content rejection, and path-escape rejection.
