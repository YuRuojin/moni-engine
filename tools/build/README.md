# moni-build：构建执行器

中文 | [English](README_en.md)

`moni-build` 执行引擎的导出计划：按依赖顺序运行各提供方步骤，把结果写进暂存目录，成功后一次性移动到输出目录，失败时不留新产物。契约类型（计划、上下文、内容索引、`build.json`、报告、`BuildProvider`）位于 [`crates/moni-core/src/build.rs`](../../crates/moni-core/src/build.rs)，细节见 [`sdk/build.md`](../../sdk/build.md)。

## 模块

| 文件 | 职责 |
|---|---|
| `executor.rs` | `execute`：创建暂存目录、按计划运行步骤、写 `build.json`、检查体积上限、原子移动导出目录、写构建报告；`export_directory_name` 与 `project_identifier` 命名规则 |
| `lib.rs` | `ContentPackProvider`：把暂存内容写成 `content.zip` 并建立内容索引；`stage_files` 与 `read_staged_content` 供步骤共用 |

## 执行语义

- 步骤只写 `content/`、`dist/`、`work/` 三个暂存子目录；输出目录在全部步骤成功之前不出现新内容。
- 步骤之间检查取消；任一失败删除暂存目录并在输出根写 `build-report.json`，错误原样返回。
- 导出目录名 `<工程标识>-<产品版本>-windows-x86_64`；工程标识只含小写字母、数字和单连字符，空名用 `game`，MSIX 身份不足三字符补 `-game`。
- 体积上限 4 GiB（`moni_core::build::MAX_OUTPUT_BYTES`），超限返回 `output_too_large`。

## 边界

本 crate 不定义契约类型，也不命名具体插件；提供方由脚本、资源、平台和构建工具 crate 实现，组合根把它们装配进计划。序列化拒绝未知字段。

## 测试

`cargo test -p moni-build` 覆盖：工程标识与导出目录命名、依赖排序与环/重复/未知依赖错误、暂存内容打包与索引记录、空内容拒绝、路径逃逸拒绝。
