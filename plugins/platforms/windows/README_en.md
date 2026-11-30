# Windows platform plugin

[中文](README.md) | English

`moni-platform-windows` (crate `moni-platform-windows`, plugin id `platform.windows`) turns an export directory into distributable artifacts: it assembles the player, writes the MSIX package, and signs with Authenticode. The contracts are in [`sdk/build.md`](../../../sdk/build_en.md).

## Capabilities

- Assembly (`portable.rs`, `PortableAssemblyProvider`, step `assemble`): copies the export-template player to `<identity>.exe`. With `build.product.icon` it writes the icon and version resources through rcedit and fails with `missing_rcedit` when rcedit is unavailable; without an icon but with rcedit it still updates the version resources.
- MSIX (`msix.rs`): writes `AppxManifest.xml` (the `runFullTrust` capability, the `<identity>.exe` execution alias, x64, Windows.Desktop ≥ 10.0.17763) and runs `MakeAppx pack` on a staging copy, so the portable directory stays clean. A 1×1 transparent PNG stands in for missing logo assets. `updateUrl` also produces an `.appinstaller`.
- Signing (`sign.rs`): `signtool sign /fd SHA256 /tr <timestamp> /td SHA256`, followed by `signtool verify /pa`. Credentials come only from the environment: `MONI_SIGN_PFX` plus `MONI_SIGN_PFX_PASSWORD`, or `MONI_SIGN_THUMBPRINT`; the timestamp server is `MONI_SIGN_TIMESTAMP_URL`. Setting both forms, or a PFX without its password, is an error.
- Windows Sandbox (`sandbox.rs`): generates a `.wsb` for an export that maps it read-only to `C:\game`, disables networking, and runs `--self-check --console` at logon.

## Tool discovery

`MakeAppx.exe` and `signtool.exe` are looked up on PATH, then in `C:\Program Files (x86)\Windows Kits\10\bin\<version>\x64` and `C:\Program Files\Windows Kits\10\bin\<version>\x64` (newest first). A missing tool is an error that names the install step.

## Platform boundary

Only `windows-x86_64`. No Linux, macOS, HarmonyOS, Android, iOS, or Web support; no `.msixbundle`, `.msixupload`, or store submission package; no certificate issuance.

## Tests

`cargo test -p moni-platform-windows` covers player copying and identity naming, structured errors for a missing template and missing rcedit, four-part version conversion, manifest content and XML escaping, identity/application-id/version validation, `.appinstaller` generation, missing SDK tools, signing credential validation from the environment, and the sandbox configuration.
