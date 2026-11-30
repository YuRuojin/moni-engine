# 构建与导出契约

中文 | [English](build_en.md)

导出管线把独立游戏工程变成可分发目录和安装包。契约类型位于 `crates/moni-core/src/build.rs`，执行器位于 `tools/build`，步骤提供方分别属于脚本、资源、平台和构建工具。本文定义格式与错误码，不重复各目录 README 的实现细节。

## 构建计划

- `BuildPlan`：格式标签 `moni-build-plan`，版本 1，字段 `project`、`target`、`configuration`、`steps`。
- `BuildStep`：唯一 `id`、执行方 `provider`、类别 `kind`、依赖 `after`、项目相对 `inputs`/`outputs`。
- 步骤类别：`script_compile`（脚本编译）、`asset_cook`（内容收集）、`scene_validate`（场景校验，只读）、`pack`（内容包）、`assemble`（组装可分发包）、`verify`（产物验证，保留类别）。
- 排序按依赖做拓扑排序：未知依赖 `unknown_step_dependency`、自依赖或环 `cyclic_build_plan`、重复 ID `duplicate_step`；同级步骤保持声明顺序，`--dry-run` 输出因此逐字节稳定。

当前官方步骤（`moni build` 的固定组合）：

| ID | 提供方 | 类别 | 依赖 | 作用 |
|---|---|---|---|---|
| `scenes` | `core` | `scene_validate` | — | 校验入口场景和内容包含的每个 `.mnsc`；写入入口场景路径 |
| `scripts` | `core.scripting` | `script_compile` | — | 用内嵌编译器把 `scripts/**.ts` 编译到内容里的 `build/**.js` |
| `assets` | `core.assets` | `asset_cook` | — | 按 `build.content` 规则收集项目文件（不含 `.ts`），记录摘要 |
| `pack` | `moni-build` | `pack` | `scenes`、`scripts`、`assets` | 写 `content.zip` 并建立内容索引 |
| `assemble` | `platform.windows` | `assemble` | `pack` | 复制玩家程序为 `<工程标识>.exe`，应用图标与版本资源 |

## 构建上下文

- `BuildContext`：工程根、目标（`windows-x86_64`）、配置（`release`/`shipping`）、暂存目录、取消令牌、输出体积上限（4 GiB）。
- 步骤只写暂存目录：`content/`（成为内容包）、`dist/`（成为导出目录）、`work/`（中间物）。
- 路径一律项目相对；绝对路径、盘符、`..` 返回 `invalid_build_path`。步骤之间检查取消，取消返回 `build_cancelled`。
- 全部步骤成功后执行器写 `build.json`、检查体积上限、把 `dist/` 一次性重命名到输出目录；任一步失败删除暂存目录，输出目录不出现新产物、不覆盖旧产物。

## 内容索引与内容包

- 内容索引（`ContentIndex`）每个文件一条：内容相对路径、SHA-256、字节数，按路径排序，摘要 `contentSha256` 覆盖规范序列化。
- 内容包是 zip：`content.zip`，条目路径排序、时间戳固定、文本条目 deflate、其余 stored，因此同源两次构建逐字节一致。
- 运行时由 `moni-core` 的 `PackContentSource` 读取：随机读、列举、大小查询；写入返回 `PermissionDenied`，修改时间与磁盘路径返回 `Unsupported`。`--check-content` 逐条比较大小与 SHA-256（`content_missing`/`content_mismatch`）。

## 导出目录与 `build.json`

目录名 `<工程标识>-<产品版本>-windows-x86_64`，工程标识由工程名生成（小写字母、数字、单连字符；空名用 `game`）。目录内容：

```text
<dir>/
  <ident>.exe      玩家程序（含图标与版本资源，若可用 rcedit）
  content.zip      内容包
  build.json       导出清单
```

`build.json`（`moni-build-manifest` 版本 1，camelCase，未知字段拒绝）：

| 字段 | 含义 |
|---|---|
| `project` | 工程标识，同时是 MSIX 身份名 |
| `productName`、`productVersion` | 产品名称与语义版本 |
| `target`、`configuration`、`engineVersion` | 目标、配置、引擎版本 |
| `entryScene` | 内容相对的入口场景 |
| `contentFile`、`contentSha256`、`content` | 内容包名、整体摘要、逐条索引 |
| `profile` | 导出游戏的运行时组合（bundle、显式插件、补丁） |
| `signature` | `unsigned` 或 `authenticode` |
| `steps` | 产生该导出的步骤 ID，按执行顺序 |

玩家读取 `build.json` 与 `content.zip`，以 `profile` 组合插件、加载 `entryScene`，不读取任何源码目录。

## `game.mngp` 的 `build` 段

全部字段有默认值，缺少该段时行为不变：

| 字段 | 默认 | 说明 |
|---|---|---|
| `targets` | `["windows-x86_64"]` | 导出目标；其他目标明确拒绝 |
| `configuration` | `release` | `release` 或 `shipping` |
| `product.name` | 工程名 | 产品显示名 |
| `product.version` | `0.1.0` | 语义版本；MSIX 需要四段版本，修订号补 0 |
| `product.publisher` | `CN=Moni` | 安装包发布者 |
| `product.icon` | 无 | 项目相对 `.ico`；配置后需要 rcedit |
| `content.include` | `scenes/**`、`scripts/**`、`assets/**` | 导出内容规则 |
| `content.exclude` | 空 | 在 include 之后排除 |
| `installer` | `msix` | `msix`（同时产出便携目录）或 `none` |
| `updateUrl` | 无 | `.appinstaller` 更新地址；要求 `msix` 与签名凭据 |

## 命令

```bash
moni build [--target windows-x86_64] [--configuration release|shipping]
           [--output PATH] [--dry-run] [--json] [--verify] [--sandbox]
           [--reproducible-check]
moni dist [--output PATH] [--skip-build]
moni engine install PACKAGE.zip
moni engine verify DIRECTORY
```

- `--dry-run` 只输出计划、导出目录名、输出根和玩家模板路径，不写入任何文件。
- `--json` 输出一份 JSON 文档：构建报告，附带 `installer` 块（安装包路径、签名方式、已签名文件）。
- `--verify` 在导出后运行玩家的 `--self-check`；`--sandbox` 改为在 Windows Sandbox 中运行（生成 `.wsb`，导出目录只读映射、禁用网络）。
- `--reproducible-check` 构建两次并比较每个输出文件的摘要，不一致时失败。

## 构建报告

`build-report.json` 写在输出根，成功与失败都写：`ok`、`project`、`target`、`configuration`、`contentSha256`、`steps`（`id`、`provider`、`ok`、`durationMs`、`error`）、`outputs`（`path`、`bytes`、`sha256`）、`error`。MCP 的 `project_build` 工具返回同一结构。

## MSIX 与签名

- 身份名 = 工程标识（不足 3 字符补 `-game`），应用 ID 为身份名的字母数字形式；版本为四段 `Major.Minor.Build.0`。
- 清单强制 `runFullTrust`，带应用执行别名 `<身份名>.exe`；`MakeAppx pack` 在暂存副本上执行，便携目录保持干净。
- 缺少 `MakeAppx.exe`/`signtool.exe` 时返回结构化错误；工具查找顺序是 PATH、`Windows Kits\10\bin\<版本>\x64`。
- 签名使用 Authenticode SHA-256 与 RFC 3161 时间戳：`MONI_SIGN_PFX` + `MONI_SIGN_PFX_PASSWORD` 或 `MONI_SIGN_THUMBPRINT`，时间戳服务 `MONI_SIGN_TIMESTAMP_URL`（默认 `http://timestamp.digicert.com`）。签名后立即 `signtool verify`；凭据不写入仓库、日志或产物。
- `updateUrl` 配置但无签名凭据时构建失败。

## 错误码

| 码 | 含义 |
|---|---|
| `unknown_step_dependency` | 依赖了计划中不存在的步骤 |
| `cyclic_build_plan` | 依赖成环（含自依赖） |
| `duplicate_step` | 步骤 ID 重复 |
| `invalid_build_path` | 路径不是项目相对路径 |
| `build_cancelled` | 构建被取消 |
| `invalid_build_manifest` | `build.json` 格式标签或版本不匹配 |
| `serialization_error` | 计划、索引或清单无法序列化 |
| `project_unreadable` | 工程目录或文件不可读 |
| `invalid_scene` | 入口场景或内容场景校验失败 |
| `script_compile_error` | TypeScript 编译失败（含文件、行、列） |
| `invalid_script` | 脚本不是 UTF-8 文本 |
| `empty_content` | 内容目录为空 |
| `pack_failed` | 内容包写入失败 |
| `missing_player_binary` | 找不到玩家模板 |
| `missing_rcedit` | 配置了图标但没有 rcedit |
| `rcedit_failed` | rcedit 执行失败 |
| `output_too_large` | 导出超过体积上限 |
| `missing_export_directory` | 组装步骤没有产出 `dist/` |
| `unknown_build_provider` | 计划中的步骤没有提供方 |
| `invalid_profile` | 导出组合无法解析 |
| `invalid_content_globs` | 内容规则无法编译 |
| `project_build_failed` | MSIX 等外部工具失败 |
| `content_missing` / `content_mismatch` | 内容包与索引不符 |

## 引擎分发

`moni dist` 组装分发 zip：`bin/moni.exe`、`export-templates/windows-x86_64/{release,shipping}/player.exe`、`templates/minimal-game/`、`types/engine-api.d.ts`、`schemas/capabilities.json`、`LICENSE`、`README.md`、`engine.json`（版本、目标、逐文件 SHA-256）。`moni engine install` 先解包到临时目录并校验全部摘要，再按版本重命名到 `%LOCALAPPDATA%\Moni\engines\<版本>`；`moni engine verify` 复核已安装目录。

## 当前限制

- 目标只有 `windows-x86_64`；`shipping` 与 `release` 使用同一玩家构建（profile 在 Cargo 层区分）。
- 图标与可执行文件版本资源需要 rcedit，仓库不分发该工具；没有 rcedit 时导出继续，可执行文件保留模板资源。
- MSIX 只生成 x64；不生成 `.msixbundle`、`.msixupload` 或商店提交包。
- 内容包不做资源转换：`.fbx` 原样导出（运行时可读），`.mnec` 通过 `moni cook` 显式生成。
- 可重现性以同机两次构建验证；不同机器、不同 rustc 的产物无法保证逐字节一致。
