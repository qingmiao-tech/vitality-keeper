# Desktop Release：Windows 和 macOS

[工作流](../.github/workflows/macos-release.yml)沿用原文件名，避免已有 Actions 链接失效。完整步骤见[中文发布指南](./updater-release.zh-CN.md)和 [English guide](./updater-release.en.md)。不再由多个作业分别写正式 Release 或 `latest.json`。

| 目标 | Runner | 安装包 | 应用内更新 |
| --- | --- | --- | --- |
| x86_64-pc-windows-msvc | windows-latest | x64-setup.exe、x64_en-US.msi | NSIS 与签名，MSI 也验签 |
| aarch64-apple-darwin | macos-latest | aarch64.dmg | aarch64.app.tar.gz 与签名 |
| x86_64-apple-darwin | macos-latest | x64.dmg | x64.app.tar.gz 与签名 |

每个目标提供独立的 Actions artifact。任何架构排队失败、签名不可用、版本错误或远端校验不通过时，不发布部分清单。标签必须已存在，名称为 `vX.Y.Z`，指向当前构建提交。推送标签默认正式发布。手动触发时 `release_draft` 默认开启，`prerelease` 仅在允许公开时生效，`release_name` 可选。

## 签名和公证

- 所有目标都需要与客户端公钥匹配的 `TAURI_SIGNING_PRIVATE_KEY`，以及密钥口令 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`（如适用）。
- Apple 代码签名使用 `APPLE_CERTIFICATE` 和 `APPLE_CERTIFICATE_PASSWORD`，公证使用 `APPLE_ID`、`APPLE_PASSWORD`、`APPLE_TEAM_ID`。只向 macOS 构建步骤提供，避免将空的证书参数传给打包器。
- 未设置 Apple 凭据时仍可构建并验签更新包；这不代表完成 Apple Developer ID 代码签名或公证。发布前应注明状态，分别在 Apple Silicon 和 Intel 机器测试安装、首次启动、系统权限、多屏、升级及退出。
- CI 使用仓库默认令牌；只有汇总发布任务需要 `contents: write`。同一标签禁止并行发布。不要打印任何密钥内容。

对于只在 Windows 本地修改界面、跑测试的贡献者，不需要上述发布凭据。
