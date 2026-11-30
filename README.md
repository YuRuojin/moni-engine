# Moni Engine

中文 | [English](README_en.md)

Moni Engine 是一个以 Rust 编写的轻量 2D/3D 引擎内核，目标是提供低成本、稳定、可被开发者和 agent 深入定制的游戏运行时。项目采用“精简核心、能力插件化、游戏工程独立”的方向；当前已具备 Windows 便携导出、MSIX 打包与签名、独立玩家程序，插件加载器、完整可视化编辑器的剩余部分和跨平台导出尚未实现。

## 当前可运行能力

- 2D 矩形、圆形、变换、图层和 SVG 输出。
- 基础 3D 立方体、平面和外部 FBX 网格（同源同色的 FBX 网格在 GPU 中按引用共享），支持正交/透视相机、深度测试、方向光和材质基础色。
- `.mnsc` v2 与 v1 迁移、核心组件注册、可撤销的动态组件注册（schema 校验、经实体 extensions 存储）、组件迁移器、会话注册表场景校验（校验失败不替换当前世界）、未知数据保留和 agent 可读 schema。
- 方向光/点光源、基础材质和方向光阴影。
- NDJSON 命令协议、世界快照、固定逻辑帧、持久 QuickJS 脚本（含单 tick 全局时间预算）、统一命令元数据（副作用/事务能力自描述）、原子批处理、单命令与批处理的 revision 乐观并发、dry-run 预览和幂等请求 ID。
- `RuntimeSession` 统一 `serve`/`client`/`editor` 运行路径：同一命令分发、插件生命周期、revision 与事件语义。
- 单线程静态插件宿主：两阶段启动（注册 schema/服务/命令/迁移器 → 启动运行时系统）、依赖调度缓存、运行时访问强制、服务注册表、插件命令注册、级联卸载和启动失败全量回滚。
- 静态清单、运行域/目标过滤、依赖解析、profile/bundle/patch（含 `serve`）和有效树导出。
- `.mngp` 独立游戏工程、锁文件、最小项目模板及 `new/run/doctor` 基础 CLI。
- 有界异步资源加载、引用/取消/超时/缓存管理、`.mnec` cooked mesh 和实际官方插件目录。
- 宿主权限执行、权限差异接受、SHA-256 清单完整性、锁文件回滚、隔离导入、golden 与兼容性/稳定性测试。
- 项目化可编辑场景编辑器（自动项目 profile 与主场景、最近项目、未保存模态、TS 错误定位到实体；egui 层级树与 schema 驱动检查器、撤销/重做、原子保存）、播放模式（进入前快照/退出前向恢复，播放期编辑锁）、资源浏览器和视口编辑（点选同步、三轴移动控件、网格吸附、相机盘旋/平移）。
- Windows 导出与打包：`moni build` 产出便携目录（`<工程标识>.exe`、`content.zip` 内容包、`build.json` 清单）；`--reproducible-check` 两次构建逐字节一致；`build.installer = "msix"` 时用 Windows SDK 生成 MSIX 并可用 Authenticode 签名（凭据只来自环境变量）；`moni dist` 与 `moni engine install` 组装并逐文件校验引擎分发。
- 玩家运行程序 `moni-player`：读取可执行文件旁的 `build.json` 与 `content.zip` 组装运行时；release 构建属于 Windows GUI 子系统，写文件日志与崩溃报告，`--console` 附加父控制台；支持 `--check-content` 与 `--self-check`；`--no-default-features` 构建不链接编辑器、MCP 服务器、tokio、egui 或 TypeScript 编译器（swc）。
- 内嵌 TypeScript 编译器（swc）：`moni run`、编辑器脚本面板与 `moni build` 直接编译 `.ts`，游戏工程不需要 Node.js 或 npm。
- 内容来源契约：会话、场景、脚本、资源加载、编辑器和玩家共用 `ContentSource`，场景与内容包实现同一接口；引擎正式代码不读取进程工作目录。
- `moni mcp` MCP 服务器：控制面薄适配器，15 个高层工具（含 `project_build`）全部经会话命令分发，与 NDJSON 语义一致。
- GitHub Actions CI：格式检查、全仓测试、TypeScript 校验、无显示兼容子集与模板 E2E（ubuntu），Windows 测试对齐。
- TypeScript 类型定义与 2D/3D 示例。

```bash
npm install
npm run demo
npm run demo:3d
```

## Agent 阅读路径

先按任务选择目录，再阅读该目录的 README；不要一开始加载整个仓库。

| 目录 | 职责 | 何时阅读 |
|---|---|---|
| [`src/`](src/README.md) | 组合根：库 `moni`、`moni` 与 `moni-player` 二进制、CLI 和开发客户端 | 修改命令装配、CLI、玩家或开发客户端 |
| [`crates/moni-core/`](crates/moni-core/README.md) | 世界模拟、插件宿主契约、profile、场景格式、协议和内容来源 | 修改核心数据模型、命令协议或插件宿主 |
| [`sdk/`](sdk/README.md) | 服务定义、插件生命周期、清单、权限和版本迁移 | 修改插件公共契约 |
| [`plugins/`](plugins/README.md) | 官方插件的分类、依赖规则和能力接缝 | 新增或修改可插拔能力 |
| [`plugins/rendering/`](plugins/rendering/README.md) | 材质、光照、阴影、后处理和渲染管线 | 修改画面或渲染架构 |
| [`plugins/assets/`](plugins/assets/README.md) | 文件格式读取、资源导入、运行时加载和缓存 | 添加模型、纹理、音频等格式 |
| [`plugins/gameplay/`](plugins/gameplay/README.md) | 物理、动画、音频、输入、UI、网络等游戏系统 | 添加通用游戏机制 |
| [`plugins/scripting/`](plugins/scripting/README.md) | 脚本语言、agent 控制、调试和热重载 | 修改脚本或自动化接口 |
| [`plugins/editor/`](plugins/editor/README.md) | 可视化编辑器、控件和项目操作 | 开发编辑界面 |
| [`plugins/platforms/`](plugins/platforms/README.md) | 平台适配、构建、导出和安装包 | 添加 Windows、Linux、HarmonyOS 等目标 |
| [`plugins/platforms/windows/`](plugins/platforms/windows/README.md) | Windows 导出组装、MSIX 打包与签名 | 修改导出产物、安装包或签名 |
| [`plugins/diagnostics/`](plugins/diagnostics/README.md) | 性能分析、日志、回放和诊断 | 提供运行时测量与诊断 |
| [`profiles/`](profiles/README.md) | 命名 profile、可复用 bundles 和有序补丁 | 修改运行环境的插件组合 |
| [`tools/`](tools/README.md) | 引擎 Hub、项目工具、插件安装和依赖解析 | 修改安装、项目或包管理 |
| [`tools/build/`](tools/build/README.md) | 导出执行器与内容包步骤 | 修改构建执行、暂存或产物移动 |
| [`sdk/build.md`](sdk/build.md) | 构建计划、内容包、`build.json`、MSIX 与签名契约 | 修改导出格式或错误码 |
| [`templates/`](templates/README.md) | 独立游戏仓库模板 | 修改新项目初始内容 |
| [`testing/`](testing/README.md) | 真实组合、兼容性、渲染和性能验收 | 添加测试或回归门槛 |
| [`examples/`](examples/README.md) | 当前可运行的脚本示例 | 验证现有客户端 |

## 仓库与游戏工程边界

本仓库维护引擎内核、SDK、官方插件、组合、工具、模板和测试。游戏不应通过复制或修改引擎源码来制作。

使用方式是由已安装的引擎版本创建独立游戏仓库：

```text
my-game/
  game.mngp          # 工程名、引擎版本、默认 profile、默认场景、插件与依赖
  moni.lock          # moni new 根据实际插件树生成的快照
  scenes/            # 场景文件（.mnsc）
  scripts/           # TypeScript 游戏逻辑
```

`moni new` 复制 [`templates/minimal-game/`](templates/README.md)、生成 `moni.lock` 并初始化独立 Git 仓库；`moni run` 用内嵌编译器编译 TypeScript 并启动客户端；`moni build` 导出便携游戏与安装包；`moni doctor` 校验工程、场景、profile、锁文件与导出前置条件。`game.mngp` 记录的引擎版本与当前引擎不一致时校验失败。工程与锁文件格式契约见 [sdk/project-format.md](sdk/project-format.md)，导出与安装包契约见 [sdk/build.md](sdk/build.md)。第三方通用插件也应拥有独立仓库，由游戏工程按兼容版本安装；只有官方维护的插件放入本仓库的 `plugins/`。

## 性能与稳定性约束

性能和稳定性是功能进入默认配置前的验收条件，而不是完成后的优化项。

- 分别记录 CPU 与 GPU 帧时间，关注 p95、p99 和卡顿，不只看平均帧率。
- 记录稳态内存、资源加载时间、启动时间、包体积和长时间运行后的资源增长。
- 基准使用 release 构建、固定场景、固定逻辑输入、预热阶段和可复现环境。
- 插件未启用时不应产生每帧 CPU/GPU 开销；启停和卸载不得遗留资源或后台任务。
- 高频路径避免无界分配、阻塞文件 I/O、GPU 同步回读和跨进程调用。
- 没有基准数据时，不宣称比 Godot、Unity、UE 或其他实现更快、更省。

已通过 `npm run benchmark` 建立 release CPU 与 GPU 基线，报告保存在 `target/benchmarks/<标签>/`。当前基准从 `testing/assets/` 加载两个 FBX 和正交/透视 `.mnsc` 场景，合计约 198 万顶点；FBX 顶点与模型矩阵在 GPU 中复用，QuickJS 按脚本实体持久运行，主/阴影 pass 在硬件支持时每 30 帧采样。内存曲线和多场景矩阵仍未覆盖，不能据此宣称已达到整体性能目标。

## 迭代顺序

| 阶段 | 交付重点 | 进入下一阶段的条件 |
|---|---|---|
| A. 当前内核 | 现有 2D、基础 3D、协议和脚本 | 真实渲染与协议调用可运行 |
| B. 插件地基 | 性能基线、服务定义/提供方/消费者、可撤销生命周期、版本化清单、profile/bundle/patch、项目锁文件与模板 | 可重复测量，真实 profile 可安全组合和卸载，游戏仓库不依赖引擎源码路径 |
| C. 内容与画面 | 资源导入、模型/纹理、材质、光照、阴影和可替换管线 | 大场景性能和导入稳定性有数据 |
| D. 游戏生产 | 游戏系统、脚本调试与热重载、可视化编辑器 | 编辑器不损害玩家运行时成本 |
| E. 发布 | 各平台导出、依赖收集、签名和可复现打包 | 每个目标分别通过实际安装包验证 |
| F. 后续 | 输入与玩法系统插件、资源与 UI 服务化、纹理/动画/音频、无显示渲染自检、跨平台目标 | 每项有实现与测量 |

Windows 导出、MSIX 打包、签名与可复现构建已按阶段 E 的 Windows 目标实现并有测试；其他平台仍是规划项。

## 文档约定

每个职责目录使用 `README.md` 维护中文、`README_en.md` 维护英文，两份同步更新。README 只描述本层职责、接口、性能要求、当前限制和直接子目录；实现细节放在拥有它的最底层目录。规划能力必须明确标注，不能写成已支持功能。

许可证见 [LICENSE](LICENSE)。
