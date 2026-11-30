# Windows 平台插件

中文 | [English](README_en.md)

`moni-platform-windows`（crate `moni-platform-windows`，插件 ID `platform.windows`）负责把导出目录变成可分发产物：组装玩家程序、写 MSIX 包、用 Authenticode 签名。契约见 [`sdk/build.md`](../../../sdk/build.md)。

## 能力

- 组装（`portable.rs`，`PortableAssemblyProvider`，步骤 `assemble`）：把导出模板玩家程序复制为 `<工程标识>.exe`；配置了 `build.product.icon` 时用 rcedit 写图标与版本资源，没有 rcedit 则返回 `missing_rcedit`；未配置图标但有 rcedit 时更新版本资源。
- MSIX（`msix.rs`）：生成 `AppxManifest.xml`（`runFullTrust` 能力、应用执行别名 `<身份名>.exe`、x64、Windows.Desktop ≥ 10.0.17763），在暂存副本上调用 `MakeAppx pack`，便携目录保持干净；缺少清单资源时写 1×1 透明 PNG 占位。`updateUrl` 存在时生成 `.appinstaller`。
- 签名（`sign.rs`）：`signtool sign /fd SHA256 /tr <时间戳> /td SHA256`，随后 `signtool verify /pa`。凭据只来自环境变量：`MONI_SIGN_PFX` + `MONI_SIGN_PFX_PASSWORD`，或 `MONI_SIGN_THUMBPRINT`；时间戳服务 `MONI_SIGN_TIMESTAMP_URL`。两类凭据同时设置或 PFX 缺密码都会明确报错。
- Windows Sandbox（`sandbox.rs`）：为导出目录生成 `.wsb`：导出目录只读映射到 `C:\game`、禁用网络、登录命令运行 `--self-check --console`。

## 工具查找

`MakeAppx.exe` 与 `signtool.exe` 先查 PATH，再查 `C:\Program Files (x86)\Windows Kits\10\bin\<版本>\x64` 与 `C:\Program Files\Windows Kits\10\bin\<版本>\x64`（新版本优先）。找不到时返回带安装说明的错误。

## 平台边界

只实现 `windows-x86_64`。不处理 Linux、macOS、HarmonyOS、Android、iOS 或 Web；不生成 `.msixbundle`、`.msixupload` 或商店提交包；不做代码签名证书的申请与分发。

## 测试

`cargo test -p moni-platform-windows` 覆盖：玩家程序复制与标识命名、缺少模板/缺少 rcedit 的结构化错误、四段版本换算、MSIX 清单内容与 XML 转义、身份/应用 ID/版本校验、`.appinstaller` 生成条件、SDK 工具查找的缺失报告、签名凭据的环境变量校验、Sandbox 配置内容。
