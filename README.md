# 元气守恒·筑基令

休息提醒响了，却还要拿起手机找跟练视频？**元气守恒·筑基令（Vitality Keeper）** 会在休息开始时，直接在各个屏幕上播放你选好的本地视频。做完这一轮，确认返回工作。无需账号，不上传视频。

[下载正式版](https://github.com/qingmiao-tech/vitality-keeper/releases/latest) · [English README](./README.en.md) · [架构与行为规范](./docs/architecture.zh-CN.md)

## 为什么做它

很多休息提醒工具只是在屏幕角落弹一下通知，很容易被忽略。元气守恒·筑基令更像一个温和但坚定的节律守护器：平时安静待在系统托盘里，时间到了就进入“筑基休息”，用全屏视频把注意力从工作里拉出来。

## 第一次使用

1. 打开「本地视频」，选择一个 MP4、WebM 文件或包含它们的文件夹。只扫描这一层，能否解码取决于本机系统组件。
2. 设置专注间隔，选择「按视频时长」或「固定时长」。随后点「立即开始休息」检查每块屏的画面，竖屏推荐「完整显示」。
3. 在列表里查看下一条、切换启用状态、指定下一次视频，或拖动排序。键盘用户可在排序柄上按 `Alt+↑/↓`。到队尾会回到第一条。

## 用起来有什么不同

- **视频结束才结束**。按片长模式下暂停不会吃掉跟练时间。固定模式下视频可以循环，暂停只停视频，休息倒计时继续。结束后停止音画，等待你确认返回。
- **同一轮休息**。多屏共享暂停、静音、全屏与完成状态，只有一个窗口出声。未配置视频、全部禁用或解码失败时提供定时休息，不自动启用已禁用的视频。
- **给长会议和下班时间留空间**。临时外出可选 1 到 24 小时，重启后仍有效。每日免打扰可跨午夜，两种暂停都结束后重新计时，不补弹。仍可手动休息。
- **托盘操作按场景变化**。专注时可延长 3、5 或 10 分钟，休息时可推迟当前一轮，总计最多 3 次。严格模式禁止普通跳过和推迟，保留重置与退出。
- **适合日常使用**。开机自启、可自定义的重置快捷键、深浅主题、两种文案风格。支持简体中文（默认）、English、العربية。离席和演示检测目前只在 Windows 启用。

## 截图

以下为界面示例。本文说明的是当前源码，正式版已经包含哪些改动，请以对应的 [发布说明](https://github.com/qingmiao-tech/vitality-keeper/releases) 为准。

![控制中心总览](./docs/images/dashboard-overview.png)

![本地视频设置](./docs/images/dashboard-media.png)

![筑基休息页面](./docs/images/break-window.png)

## 下载

在 [GitHub Releases](https://github.com/qingmiao-tech/vitality-keeper/releases/latest) 中按设备选择。Windows x64 通常使用 `x64-setup.exe`，需要 MSI 时选择 `x64_en-US.msi`。Apple 芯片 Mac 使用 `aarch64.dmg`，Intel Mac 使用 `x64.dmg`。首次安装无需下载 `.sig`、`.app.tar.gz` 或 `latest.json`。

macOS 的开发者签名与公证情况以当次发布说明为准。Linux 暂不提供正式安装包，欢迎参与源码验证。

## 从源码运行

需要提前安装：

- Node.js 22（与 CI 一致）
- Rust stable
- Windows 上建议安装 Visual Studio Build Tools，包含 MSVC 工具链

```bash
npm ci
npm run dev
```

Windows 开发环境也可以直接运行：

```bat
dev.bat
```

## 测试和构建

```bash
npm test
cargo test --locked --manifest-path src-tauri/Cargo.toml --lib
npm run build
```

正式打包需要配置 Tauri 签名。Windows 的 `npm run build:release` 只生成本地安装包和 Windows 更新预览，不会发布。跨平台工作流会验证三种架构后再生成完整的 `latest.json`。参见[发布指南](./docs/updater-release.zh-CN.md)和[验证记录](./docs/reliability-validation.zh-CN.md)。

## 项目结构

```text
.
├── src/              # 控制中心、休息页和前端配置桥接
├── src-tauri/        # Rust 后端、系统托盘、窗口管理和打包配置
├── docs/             # 架构、产品审阅和发布说明
├── README.md         # 中文说明
└── README.en.md      # English README
```

## 设计取向

这个项目保留了“筑基令”的东方健康隐喻，但所有功能说明都尽量保持清楚直接。我们希望它既有一点记忆点，也能让第一次打开仓库的人马上知道：这是一个轻量、可本地化、可自定义视频的休息提醒工具。

## 贡献

欢迎提交 issue 和 pull request。比较适合参与的方向：

- macOS / Linux 打包验证
- 更稳定的 DND 和全局快捷键支持
- 更多语言翻译
- 更好的无障碍和键盘操作体验
- 更适合公开分发的默认视频素材建议

## 许可证

本项目使用 [MIT License](./LICENSE) 开源。
