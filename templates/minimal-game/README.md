# Moni 最小游戏工程

中文 | [English](README_en.md)

这是由 `moni new` 复制的独立游戏仓库模板。`game.mngp` 保存引擎版本、默认 profile、场景、依赖和导出配置；`moni.lock` 由 `moni new` 根据实际插件树生成。仓库不引用引擎源码路径。

## 开发

```bash
moni run
```

`moni run` 使用引擎自带的 TypeScript 编译器把 `scripts/` 中的源码编译到 `build/`，然后打开客户端窗口。运行游戏不需要 Node.js 或 npm。

场景位于 `scenes/main.mnsc`，脚本位于 `scripts/main.ts`。编译输出 `build/`、导出目录 `dist/` 和编辑器使用的 `.moni/` 不纳入 Git。

## 导出

```bash
moni build
```

`moni build` 产出 `dist/<工程名>-<版本>-windows-x86_64/`：玩家程序、`content.zip` 内容包和 `build.json` 清单。`game.mngp` 的 `build` 段设置产品名称、版本、图标、包含的内容和安装包形式；`build.installer` 为 `msix` 时同时生成 MSIX 安装包。

导出的玩家程序离开本目录后也能独立运行，内容只从内容包读取：

```bash
dist/<工程名>-<版本>-windows-x86_64/<工程名>.exe
```

## 检查

```bash
moni doctor
moni doctor --update-lock
moni doctor --rollback-lock
moni profile dump
```
