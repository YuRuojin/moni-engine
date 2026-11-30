# moni-core

中文 | [English](README_en.md)

`moni-core` 是插件共同需要的最小核心库：世界模拟、插件宿主契约、静态清单与 profile 解析、场景格式、内容来源与内容包、构建契约、工程与锁文件格式和 NDJSON 协议。核心从不命名具体插件；组合根二进制是唯一命名具体插件类型的位置。

## 文件职责

| 文件 | 职责 |
|---|---|
| `engine.rs` | `World`、实体、命令、事件、revision、世界代数、快照回滚和固定逻辑帧；2D 精灵与变换等内置数据 |
| `components.rs` | 内置组件注册、经实体 extensions 存储的可撤销动态组件注册、schema 校验和 agent 可读 schema |
| `host.rs` | 插件宿主：两阶段启动（注册相 → 启动相）、`LateUpdate` 收尾阶段、依赖调度（含缓存）、运行时访问强制、服务注册表、插件命令注册（含权限执行）、级联卸载和启动失败回滚 |
| `plugins.rs` | `core.simulation`：逻辑帧开关、tick 率配置，并在 `LateUpdate` 推进 tick；`Plugin` 相关的宿主侧公共类型 |
| `profile.rs` | `PluginManifest` 静态清单、运行域/目标过滤、依赖解析、命名 profile、bundles 与有序 patch 的解析和有效树导出 |
| `scene.rs` | `.mnsc` v2 场景格式与 v1 相邻迁移；经内容来源读写场景与脚本 |
| `scene3d.rs` | 3D 场景数据类型（向量、相机、光源、模型） |
| `project.rs` | `.mngp` 游戏工程（引擎版本、profile、场景、插件、依赖、`build` 导出配置）、`moni.lock` 生成与校验、SHA-256 清单 |
| `protocol.rs` | NDJSON 命令协议：原子批处理、dry-run、幂等请求 ID、revision 乐观并发、`capabilities` 与世界快照读写 |
| `content.rs` | `ContentSource` 契约、目录实现（`res://` 别名解析在外层）、用户数据根、原子写与越界防护 |
| `pack.rs` | `PackContentSource`（只读内容包）与 `write_content_pack`（确定性 zip）、`verify_pack` |
| `build.rs` | 导出契约：构建计划与排序、构建上下文、内容索引、`build.json`、构建报告、`BuildProvider`、场景校验步骤、工程标识与 MSIX 身份命名 |
| `frame_clock.rs` | 固定逻辑帧时钟：整数 tick 单位、追帧上限、下一逻辑帧截止时间与插值系数 |
| `input.rs` | 输入服务定义：按键/鼠标枚举、`InputEvent`、按逻辑帧重建的 `InputState`、`InputSink` 服务名 |
| `render.rs` | 协议 `render` 命令的 2D SVG 输出 |
| `session.rs` | `RuntimeSession`：`serve`/`client`/`editor`/`moni mcp`/玩家共用的运行时路径，持有内容来源与用户数据来源，统一命令分发、插件生命周期与幂等请求缓存 |
| `scratch.rs` | 测试与构建步骤使用的工程内临时目录 |
| `workspace.rs` | 路径规则：拒绝绝对路径、盘符前缀和父目录越界；原子写 |

## 核心边界

- 核心不依赖任何插件 crate，不提供按具体插件分支的特权路径；可替换行为经服务定义、事件和可撤销效果注册接入。
- 文件访问只经 `ContentSource`：核心不读取进程工作目录，场景、脚本与快照路径都相对内容来源或用户数据来源。
- 生命周期注册可撤销：注销插件时服务、命令、系统和组件注册一并回退；`start` 失败后的状态与 `stop` 成功后一致。
- 校验在世界修改前完成：schema 校验失败、未知必需数据或权限不兼容都会返回结构化错误，不替换当前世界。
- GPU 与窗口代码不属于核心；渲染、脚本、编辑器和平台实现位于各自插件目录。

## 性能与稳定性

- 世界快照和事件的所有权明确，插件运行时未声明的访问被拒绝。
- 逻辑帧保持可复现；系统任务数量、请求缓存字节数与追帧数量都有明确上限。
- 协议写入、场景保存与锁文件使用原子写路径，中断不破坏已有文件内容。
- 内容包写入确定性可重复，读取在工作线程上进行。

## 当前限制

没有动态插件 ABI、外部插件仓库或第三方组件的类型化存储；`render.rs` 的 SVG 输出只覆盖 2D 精灵，与窗口 wgpu 渲染属于不同管线。`input.rs` 只定义状态与事件，`core.input` 提供方尚未实现。内容包条目不支持修改时间查询。bundle 与命名 profile 来自 `profiles/profiles.json`（构建期嵌入），具体插件清单由组合根的静态表提供，核心代码不命名任何插件。
