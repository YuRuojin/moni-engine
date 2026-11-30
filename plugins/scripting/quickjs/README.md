# QuickJS 脚本插件

中文 | [English](README_en.md)

`mod.rs`、`runtime.rs` 与 `plugin.rs` 组成 `core.scripting` 插件：每实体持久 QuickJS 运行时把 JavaScript 转换为经过 Rust 校验的引擎命令，`compile.rs` 在 `compile` feature 下提供内嵌 TypeScript 编译器（swc）。脚本在逻辑线程的固定帧中运行。

## 当前行为

- 源码在宿主创建时编译一次，顶层状态跨逻辑帧保留；只有整个世界被替换（加载、重置）时才重建宿主，普通命令引起的 revision 变化不影响脚本状态。
- 暂停/恢复保留状态，替换脚本、报错、despawn、reset/load 和关闭会清理宿主。
- CPU 时间、内存、栈、命令、日志和结果大小均有限制。
- 单个逻辑帧内所有脚本共享默认 10ms 的墙钟预算（见下文），超限时跳过剩余脚本而不是禁用；实体执行顺序按逻辑帧轮转，跳过事件每帧合并为有上限的汇总。
- `Date`、`Math.random` 和 `performance` 被禁用，以保留确定性引擎数据。
- 世界快照保存源码和资源路径，不保存 JavaScript 堆。

QuickJS 上下文与 `Rc` 状态不跨线程共享；其他系统通过命令缓冲交互。

## 服务

- `script.runtime`（启动相提供）：`Box<dyn ScriptRuntime>`，`core.simulation` 消费；模拟插件启动前必须已有提供方，注销提供方会级联注销消费者。
- `script.compiler`（注册相提供，`compile` feature 下）：`Arc<dyn TypeScriptCompiler>`，编辑器 Scripts 面板、`moni run` 和构建步骤共用，消费者不依赖具体 crate。关闭该 feature 的玩家构建不注册此服务，也不链接 swc。

## TypeScript 编译

`compile.rs` 用 swc 解析 TypeScript 并擦除类型：支持接口、类型别名、枚举、泛型类与函数、参数属性，`import type` 被视为无运行时含义而移除；保留的 `import`/`export` 以带行列位置的错误拒绝（脚本宿主执行的是普通脚本）。诊断带文件、行、列，语法错误一次返回全部。构建步骤 `scripts` 把 `scripts/**.ts` 编译为内容里的 `build/**.js`，不写项目目录。

## 每 tick 脚本时间预算

单个逻辑帧内所有脚本宿主共享一个墙钟时间预算，默认 10ms，可用 `QuickJsScriptRuntime::with_tick_budget` / `set_tick_budget` 调整。预算按该 tick 内各 `run_tick` 调用的累计耗时计算；耗尽后，剩余可运行实体在本 tick 被跳过而不是禁用：宿主与 `enabled` 状态保持不变，下一 tick 按轮转顺序从头继续，并产生一条 `script_budget_exceeded` 汇总事件。单脚本 50ms 的 `script_timeout` 限制保持不变。默认 10ms 的依据是 60 FPS 下约 16.7ms 的整帧预算；仓库中没有针对该预算的测量数据，不据此声称任何性能提升。

## 限制

QuickJS 仍是静态内置提供方，没有动态 ABI、断点调试、热重载状态迁移、Promise 任务执行或独立权限系统。脚本宿主不支持模块系统：`import`/`export` 被拒绝，游戏脚本是定义 `onTick` 的普通脚本。

## 测试

`cargo test -p moni-script` 覆盖编译（真实 QuickJS 宿主运行编译产物、语法错误定位、模块语法拒绝、输出路径）、插件经宿主的脚本状态连续性与世界替换重建、时间预算跳过与轮转。
