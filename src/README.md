# src：组合根

中文 | [English](README_en.md)

`src/` 是组合根：库 `moni` 加上两个二进制（开发工具 `moni`、玩家 `moni-player`），也是唯一允许命名具体插件类型的位置。世界数据、命令分发、插件宿主、profile 解析等内核事实位于 [`crates/moni-core/`](../crates/moni-core/)；具体游戏机制、编辑器、文件格式导入与平台打包的实现属于各自的插件 crate，这里只做装配和前端。

## 模块

| 文件 | 职责 |
|---|---|
| `lib.rs` | 库入口与 feature 划分：`build`（导出）、`editor`、`mcp`、`developer-tools` |
| `main.rs` | CLI 子命令：`new/run/doctor/build/dist/engine`、`cook`、`scene`、`serve`、`mcp`、`headless`、`profile`、`client`、`editor`、`benchmark`、`fuzz`、`demo`、`capabilities` |
| `bootstrap.rs` | 静态插件清单表、插件工厂、`Workspace`（内容与用户数据来源）以及 `serve`/`mcp`/`client`/`headless` 会话构造 |
| `build_support.rs` | `moni build`：解析导出模板、装配提供方、调用执行器、MSIX 打包与签名、`--verify`/`--sandbox`/`--reproducible-check` |
| `dist_support.rs` | `moni dist` 与 `moni engine install/verify`：引擎分发 zip 与逐文件校验 |
| `player_runner.rs` | 玩家运行路径：读取 `build.json` 与 `content.zip`、组装会话、窗口循环、`--check-content`/`--self-check`、日志与崩溃报告 |
| `player.rs` | `moni-player` 二进制入口：GUI 子系统属性、退回到对话框的启动失败提示 |
| `logging.rs` | 开发工具的 stderr 日志与玩家的文件日志 |
| `client.rs` | 开发客户端：`winit` 窗口、重绘、追帧推进和渲染基准采集，基于 `RuntimeSession` |
| `mcp.rs` | `moni mcp`：MCP 服务器与 15 个高层工具，控制面薄适配器，全部经 `RuntimeSession` 命令分发 |
| `benchmark.rs` | `moni benchmark`：release 逻辑 tick 基准采集与报告 |
| `fuzz.rs` | 结构化进程内解析器模糊测试 |
| [`crates/moni-core/src/session.rs`](../crates/moni-core/README.md) | `RuntimeSession`：所有前端共用的运行时路径与幂等请求缓存 |
| [`crates/moni-core/src/host.rs`](../crates/moni-core/README.md) | 插件宿主：依赖调度（含缓存）、访问强制、服务注册表、插件命令和级联卸载 |
| [`plugins/rendering/wgpu/`](../plugins/rendering/wgpu/README.md) | `wgpu` 设备、2D/3D/阴影管线、FBX 加载、模型矩阵、剔除和 GPU 时间戳 |
| [`plugins/editor/scene-viewer/`](../plugins/editor/scene-viewer/README.md) | 可编辑场景编辑器（工程检测、面板、播放模式） |
| [`plugins/scripting/quickjs/`](../plugins/scripting/quickjs/README.md) | 持久 QuickJS 宿主、内嵌 TypeScript 编译、限制和命令收集 |
| [`plugins/platforms/windows/`](../plugins/platforms/windows/README.md) | 导出组装、MSIX 打包与签名 |
| [`tools/build/`](../tools/build/README.md) | 导出执行器与内容包步骤 |
| [`profiles/`](../profiles/README.md) | 命名 profile（含 `serve`）、bundles 和有效树 |

## 核心边界

`serve`、`client`、`editor`、`moni mcp` 与玩家共用 `RuntimeSession`：同一条命令分发、同一套插件生命周期、同一套 revision 与事件语义。GUI 输入（如查看器相机）走公开命令 API，保证人与 agent 修改场景的结果可互换。

会话持有内容来源与用户数据来源：开发工具的 `Workspace` 指向工程目录，玩家使用内容包加 `%LOCALAPPDATA%\Moni\games\<标识>`。打开其他工程时替换内容来源，不修改进程工作目录。

插件由 Rust 静态注册；`bootstrap.rs` 的清单表与工厂是唯一装配点，其余 crate 不命名具体插件类型。

## 性能与稳定性

- 世界快照和事件必须有明确所有权，插件不能绕过声明访问直接破坏核心状态；宿主在运行时拒绝未声明的访问。
- 逻辑帧保持可复现；耗时系统不得制造无界追帧或无界任务队列。
- 玩家使用 `--no-default-features` 构建时不链接编辑器、MCP、tokio、egui 或 TypeScript 编译器（swc）；依赖树由 `cargo tree -p moni --no-default-features` 验证。
- 导出在暂存目录完成并一次性移动，失败不留半成品；两次构建逐字节一致由 `--reproducible-check` 验证。
- 修改核心热路径时使用 `npm run benchmark` 的外部 FBX 固定场景测量，并同时验证正交、透视与协议路径；单一场景结果不能外推到其他负载。

## 当前限制

玩家窗口循环在无交互桌面的会话中会阻塞在呈现上：`--self-check` 的超时会写出报告并以退出码 2 结束，而不是无限挂起；无显示的自检（离屏渲染）尚未实现。开发客户端仍由 `RedrawRequested` 驱动固定帧推进。`render.rs` 的 SVG 输出只覆盖 2D 精灵，与窗口 wgpu 渲染不是同一管线。
