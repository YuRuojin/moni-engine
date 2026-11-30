# Profiles 与 Bundles

中文 | [English](README_en.md)

`profiles/` 按 dsh 的方式管理引擎组合：**profile 是命名组合，bundle 是可复用的插件声明层，patch 是有序覆盖**。这里不包含具体游戏功能；渲染、物理、编辑器等能力始终由插件提供。

## 组合模型

- **Bundle**：一组带标识的插件声明、默认配置和依赖，可被多个 profile 复用。
- **Profile**：选择有序 bundles、额外插件和自身补丁，形成编辑器、玩家、自动化或服务器运行环境。
- **Patch**：按声明标识替换配置或插入插件，不修改 bundle 源码。
- **启动适配器**：只解析命名 profile 并启动宿主，不实现另一条硬编码功能组合。

当前静态组合包括 `minimal`、`default`、`editor`、`headless` 和 `serve`（agent/CLI 控制路径，装配 `core.scripting` 与 `core.simulation`；`core.simulation` 声明对 `core.scripting` 的必需依赖，停用脚本提供方会使包含仿真提供方的组合解析失败）。bundle、命名 profile 与补丁层（含编辑器的 `editor-tools` 工具插件与渲染配置）定义在本目录的 [`profiles.json`](profiles.json) 中，`crates/moni-core` 在构建期通过 `include_str!` 嵌入该文件并据此解析；修改组合只需要改数据文件与组合根的静态清单表。`base`、`player` 和 `server` 是后续组合方向。`headless` 不挂载窗口、GPU、QuickJS 或 FBX 提供方，而不是维护另一套引擎。详细契约见 [`sdk/profiles.md`](../sdk/profiles.md)。

## 有序覆盖

目标解析顺序为：profile 的有序 bundles、项目插件声明、项目补丁、用户补丁、单次运行或 agent 补丁。后层可以覆盖前层配置；最终有效插件树必须可导出、可检查、可复现。

游戏仓库通过 [`templates/`](../templates/README.md) 获得初始 profile；安装和解析插件由 [`tools/`](../tools/README.md) 负责；插件声明与依赖规则由 [`sdk/`](../sdk/README.md) 定义。

## 服务组合

profile 只组合能力，不直接调用具体提供方。每项可替换能力遵循服务定义、服务提供方、消费者的划分；多个提供方按显式配置选择。插件卸载时，其服务、事件、任务和资源注册随生命周期撤销。

## 性能与稳定性

- 当前在有效树和实例化层排除未选择插件；Cargo feature、链接级二进制和发布包裁剪尚未实现（玩家二进制通过 Cargo feature 排除编辑器与 MCP，见 [`src/README.md`](../src/README.md)）。
- 导出游戏使用工程声明的 profile：`build.json` 携带解析后的组合，玩家据此实例化；专用 `player` bundle 仍是后续方向。
- 配置覆盖不得绕过权限、依赖和兼容性校验。
- 每种 profile 分别测量启动、内存、二进制体积和关闭清理；补丁造成失败时报告具体声明层。

## 当前限制

已实现静态清单、目标过滤、依赖解析、最小/默认/无头/编辑器/服务 bundles、有序启停 patch、有效树导出和运行时实例化裁剪，以及工程 profile（`game.mngp` 的 `profile`、`plugins`、`patches` 与 CLI `--plugin-config` 走同一路径）。尚未实现外部清单加载、动态插件仓库、链接级裁剪、专用 `player` bundle 或服务器组合。
