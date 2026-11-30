# Moni 游戏工程与锁文件

中文 | [English](project-format_en.md)

`.mngp` 是独立游戏工程的源配置，`moni.lock` 是当前 profile 的确定性依赖解析结果。引擎安装和游戏仓库分离，项目不保存引擎源码路径。

## `game.mngp`

```json
{
  "format": "moni-game-project",
  "version": 1,
  "name": "my-game",
  "engine": "0.2.0",
  "profile": "default",
  "scene": "scenes/main.mnsc",
  "plugins": [],
  "patches": [],
  "dependencies": {},
  "build": {
    "targets": ["windows-x86_64"],
    "configuration": "release",
    "product": { "name": "My Game", "version": "0.1.0", "publisher": "CN=Moni" },
    "content": { "include": ["scenes/**", "scripts/**", "assets/**"], "exclude": [] },
    "installer": "msix"
  }
}
```

- `format` 必须为 `moni-game-project`，`version` 当前为 1。
- `engine` 必须与当前引擎版本精确匹配。
- `profile` 使用静态 profile 名称；`plugins` 添加显式插件，`patches` 应用有序启停覆盖。
- `scene` 必须是项目内相对路径，禁止绝对路径和 `..`。
- `dependencies` 保存项目的直接依赖及版本；当前模板为空。
- `build` 保存导出设置，全部字段有默认值：目标、配置、产品名称/版本/发布者/图标、内容包含与排除规则、安装包形式（`msix` 或 `none`）和更新地址。字段语义与默认值见 [build.md](build.md)。

## `moni.lock`

锁文件包含：

- `format: "moni-project-lock"` 和锁格式版本 1。
- 引擎版本和 profile。
- 每个有效插件的精确版本、API 版本、权限、资源声明和清单 SHA-256。
- 项目的直接依赖。

`moni new` 在复制模板后生成锁文件。`moni run` 在启动前比较锁文件与当前 profile 解析结果；不一致时拒绝运行。`moni doctor --update-lock` 报告权限差异，新增权限需要 `--accept-permissions`，更新前保存 `moni.lock.backup`。`moni doctor --rollback-lock` 恢复备份并重新校验。哈希用于完整性检查，不代表发布者签名。

## 基础命令

```bash
moni new my-game
cd my-game
moni run
moni compile
moni build
moni doctor
moni editor
moni profile dump
```

`moni new` 复制 `templates/minimal-game/`、把 `engine` 固定为当前引擎版本、设置项目名、生成锁文件并初始化独立 Git 仓库。`moni run` 用内嵌 TypeScript 编译器把 `scripts/**.ts` 编译到 `build/**.js`（不需要 npm），然后使用项目的 profile 和 `.mnsc` 场景启动客户端。`moni build` 导出便携游戏与安装包，见 [build.md](build.md)。

`moni new` 优先从可执行文件旁的 `templates/minimal-game/` 读取模板（`moni dist` 组装的分发包含它），开发构建回退到源码树模板。`moni doctor` 除工程、场景、profile 与锁文件外，还检查导出前置条件（玩家模板、图标文件、Windows SDK 工具、签名配置）并以结构化的 `export` 段报告，缺失项不阻塞非导出用途。

## 编辑器中的工程

- `moni editor` 在含 `game.mngp` 的目录运行时自动采用该工程：会话以工程声明的 profile 为基础，默认文档场景是工程主场景（`--scene` 仍可覆盖）。编辑器随后强制启用自己的工具插件（`core.render`、`core.editor`、`core.simulation`、`core.fbx`，覆盖工程停用工具插件的补丁），并追加渲染配置补丁（`collectGpuTimestamps`、`hotReload`）；工程的其余 patches/config 按声明顺序保留。编辑器不提供 `--profile` 覆盖。
- `moni editor --project PATH` 打开其他目录的工程，并把进程工作目录**全局**切换到工程根；此后所有 workspace 相对路径（文档、资产、脚本、保存）都解析到工程根内。在工程目录内运行不需要 chdir。打开工程会验证 `game.mngp` 与主场景文件存在。
- 编辑器面板内的项目打开/创建（`moni new` 子进程）、最近工程列表（用户配置目录 `.moni/editor-recent.json`）和 Scripts 构建面板属于编辑器职责，详见 [`plugins/editor/scene-viewer/`](../plugins/editor/scene-viewer/README.md)；本文只定义工程格式与命令语义。
