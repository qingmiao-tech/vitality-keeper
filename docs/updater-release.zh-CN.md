# 发布与自动更新

客户端读取 [GitHub 最新稳定版清单](https://github.com/qingmiao-tech/vitality-keeper/releases/latest/download/latest.json)。检查有超时限制，失败不影响离线休息。下载前再次核对用户确认的版本和项目发布路径，使用 Tauri 内置验签后才调用安装。下载完成不等于验签通过。休息进行中不会启动安装。

## 维护者流程

1. 同步 `package.json`、`package-lock.json`、`src-tauri/Cargo.toml`、`src-tauri/Cargo.lock`、`src-tauri/tauri.conf.json`（包括 WiX 第四段版本）和控制中心的备用版本号。更新变更日志和 `docs/release-notes-vX.Y.Z.md`。执行 `node scripts/release-assets.mjs version vX.Y.Z`、`npm test` 和 Rust 及桌面回归。
2. 仓库 Actions Secret 需要 `TAURI_SIGNING_PRIVATE_KEY` 和相应的 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`。信任锚在 Tauri 配置中；不要把私钥、口令、本机路径或含密钥的日志提交到仓库。Apple 开发者证书和公证凭据是独立的，见[构建工作流](./macos-release-workflow.md)。
3. 只在批准发布后推送对应的 `vX.Y.Z` 标签。原路径 `.github/workflows/macos-release.yml` 现在是一条跨平台工作流。标签触发默认正式发布；手动运行默认只生成草稿，且必须选中同一标签的提交。不要同时手工发布 Windows 包。预发布不会切换稳定版。
4. 三个构建作业各自检查版本和可执行文件架构，保存 Windows x64 的 NSIS、MSI 和 macOS arm64、x64 的 DMG 及应用更新包。都成功后，汇总作业用 `verify_update` 按客户端相同的公钥与 minisign 库验证两份 Windows 安装包和两份 Mac 更新归档，再一次性生成包含五个兼容键的 `latest.json` 和 `SHA256SUMS`。
5. 先创建草稿并上传，再核对 GitHub 返回的文件数、名称、下载地址、上传状态、大小和 SHA-256。仅核对通过并允许公开时才发布。发布后仍需从上一个正式版分别验证检查、下载、升级、配置和快捷键保留。Apple 公证、Windows 代码签名与应用更新签名互不替代。

## 本地验证

`npm run build:release` 只做当前 Windows 安装包以及 `bundle/updater/latest.windows.json` 本地预览，禁止把它改名后上传为全平台清单。使用下载到空目录的三个构建产物进行独立复核：

```powershell
cargo build --locked --manifest-path src-tauri/Cargo.toml --example verify_update
node scripts/release-assets.mjs prepare staged src-tauri/target/debug/examples/verify_update.exe
node scripts/release-assets.mjs verify-remote staged
```

`prepare` 要求 `staged` 仅含新构建的安装包、更新包及签名，拒绝覆盖已有清单。`verify-remote` 只读同版本草稿，在上传后运行。GitHub 可能给草稿分配 `untagged-…` 临时地址；所有附件必须和该草稿使用同一地址段。更新清单始终使用正式标签。公开后执行 `node scripts/release-assets.mjs verify-published staged`，复核正式地址和所有附件摘要，不再接受临时地址。

若上传中断，先查看草稿和 CI 保存的原始产物；下载原有清单和摘要并复核，避免重新生成不同时间戳的清单。缺失或不匹配的文件必须定位原因、经维护者确认后修复，不能自动覆盖既有公开版本。若稳定版已错误发布，先将上一个经验证的版本重新设为 Latest，再以更高版本修复。
