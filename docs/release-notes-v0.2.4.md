# v0.2.4 版本更新说明

Vitality Keeper v0.2.4 是一次围绕核心休息流程、双屏稳定性与后台性能的集中优化版本，重点解决“立即休息无响应、多屏状态不同步、视频异常时像卡死”这几类直接影响可用性的问题。

## Highlights

- 修复同步 Tauri 命令创建多屏 WebView 时的线程死锁，“立即开始休息”和托盘入口现在都会通过异步链路稳定创建休息窗口。
- Rust 成为休息媒体状态的唯一真相源，统一同步多屏静音、暂停、全屏和播放进度，并拒绝旧会话或倒退状态。
- 视频缺失、损坏或元数据加载超时时自动降级为固定时长休息，不再停留在黑屏或 `00:00` 状态。
- 保留用户手动选择的下一段视频，顺序播放游标可持续保存，并避免并发配置写入互相覆盖。
- 视频页改为首次进入时按需加载，单次刷新只扫描一次目录，最多并发读取 3 个视频时长并缓存结果。
- 勿扰模式在 Windows 上接入真实的全屏游戏、Direct3D 与演示模式检测，系统忙碌时每 60 秒重新判断。
- 明确区分“立即重置周期”和“立即开始休息”，优化系统设置分组、页签滚动记忆、键盘操作与屏幕阅读器语义。
- 减少隐藏控制中心的秒级事件广播和托盘菜单重复更新，降低后台常驻时的无效 CPU 消耗。

## Downloads

### Windows

- `vitality-keeper_0.2.4_x64-setup.exe`
- `vitality-keeper_0.2.4_x64_en-US.msi`
- 对应 updater 签名文件与 `latest.json`

### macOS

- Apple Silicon（`aarch64`）`.app` 与 `.dmg`
- Intel（`x86_64`）`.app` 与 `.dmg`

## Verification

- Rust 8 项核心测试通过。
- 前端 4 项配置与控制中心契约测试通过。
- Windows 双显示器实测：两屏能同时创建休息页、播放同一视频，并同步暂停与倒计时。
- `npm audit --omit=dev` 未发现依赖漏洞。

## Release Notes

- Windows 安装包与自动更新清单由本地签名构建生成。
- macOS 双架构安装包由 GitHub Actions 的 `macos-latest` runner 构建并上传到同一个 GitHub Release。
- 如果仓库未配置 Apple Developer 证书，macOS 产物会使用 ad-hoc 签名，首次运行时可能需要用户在系统安全设置中手动允许。

## English Summary

Vitality Keeper v0.2.4 hardens the core break flow with asynchronous multi-display window creation, Rust-authoritative media synchronization, safe video fallback, persistent sequential playback, real Windows presentation detection, lazy video metadata loading, and lower background CPU overhead.
