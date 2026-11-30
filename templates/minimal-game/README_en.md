# Minimal Moni game project

[中文](README.md) | English

This independent game repository template is copied by `moni new`. `game.mngp` stores the engine version, default profile, scene, dependencies, and export settings; `moni.lock` is generated from the effective plugin tree by `moni new`. The repository never references engine source paths.

## Develop

```bash
moni run
```

`moni run` compiles the TypeScript sources in `scripts/` to `build/` with the engine's embedded compiler, then opens the client window. Running a game needs no Node.js or npm.

The scene is `scenes/main.mnsc`, and scripts live in `scripts/main.ts`. Generated `build/`, the export directory `dist/`, and the editor's `.moni/` stay out of Git.

## Export

```bash
moni build
```

`moni build` writes `dist/<project>-<version>-windows-x86_64/`: the player, the `content.zip` pack, and the `build.json` manifest. The `build` section of `game.mngp` sets the product name, version, icon, exported content, and installer form; `build.installer = "msix"` also produces an MSIX package.

The exported player runs on its own, reading content only from the pack:

```bash
dist/<project>-<version>-windows-x86_64/<project>.exe
```

## Verify

```bash
moni doctor
moni doctor --update-lock
moni doctor --rollback-lock
moni profile dump
```
