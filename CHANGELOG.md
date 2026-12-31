# Changelog

## v0.2.7 - 2026-12-31

- Windows 休息窗口在现有工作线程派发创建请求，按会话逐屏确认位置与画面；等待期间不再轮询或重复启动。恢复播放连点合并为一次待处理请求，失败后仍可再试。
- 很晚才完成定位的窗口不再刚开始加载就被误回收。已就绪的屏不重建，反复点击显示也不会无限延长等待。
- 休息页只读取一次初始状态和公共主题；发起屏无需重复接收自己的控制广播。打开休息时提示不再挤动控制中心的其他内容。
- 只有实际播放位置停滞时才尝试原位置恢复；重载不发布临时零进度，不重复消费队列。完成后接入的新屏只等待确认，不重开播放器。
- 统一休息会话、音频负责人和完成状态。首屏失败或移除后由就绪屏接管，迟到和重复指令不再推进或结束另一轮。固定时长到点停止循环，按片长策略等待真实播放结束。
- 专注与推迟使用单调时钟，离席、外出、跨日免打扰和 Windows 会话事件独立处理。专注期延长不会把提醒提前，普通延长与推迟每轮合计最多三次。
- 只保存用户改动的设置字段，原子替换配置，读取失败保护原文件。切换设置不再回滚手选视频，全禁用时保留定时休息，推迟后的预告与实际选片一致。
- 优化多屏绘制、时长探测、长列表、三语键盘操作和小屏倒计时，限定本地视频授权，保留控制中心原生拖动。
- 更新检查超时、下载反馈去重、安装前验证版本与签名。Windows x64 与两种 Mac 架构统一校验后再发布，附 SHA256SUMS 文件摘要。
- Keep manual video selections across settings changes. A postponed break replays the same clip without moving the queue twice.
- Synchronize playback and controls across displays, retry only unavailable windows, and recover stalled video at its last position.
- Validate Windows and both Mac architectures together before publishing signed updates and checksums. See the [release notes](docs/release-notes-v0.2.7.md).

## v0.2.6 - 2026-12-25

- 总览的「临时外出」改用圆角面板，1 至 24 小时按 6 列、4 行排列，深浅主题下都无需滚动即可选择。
- 支持用方向键移动、回车或空格确认，按 Esc 或点击面板外部即可取消。切换到阿拉伯语时，左右方向键会跟随界面方向。
- Choose any duration from 1 to 24 hours in a compact grid on Home. The panel follows the light or dark theme.
- Navigate with the arrow keys, confirm with Enter or Space, and dismiss with Escape or a click outside. Horizontal navigation follows the Arabic layout.

## v0.2.5 - 2026-12-24

- 外出时可在总览暂停自动休息 1 至 24 小时，或通过托盘快捷选择时长，随时提前结束。重启后保留剩余时间。
- 在「节律」中设置每日免打扰时段，支持跨午夜。所有暂停结束后重新计满一个专注周期，不补弹错过的休息。
- Pause automatic breaks for 1 to 24 hours from Home or use a tray preset. Away mode survives a restart and can end early.
- Schedule daily quiet hours in local time, including overnight. A new focus interval starts once both pauses end. You can still start a break manually.

## v0.2.4 - 2026-07-12

- Moved break-window creation off the synchronous Tauri command path, preventing the dashboard and tray “start break” actions from deadlocking while WebView windows are created on multiple displays.
- Made Rust the authoritative source for break media actions, rejected stale multi-screen events, synchronized pause/mute/fullscreen state, and added a fixed-duration fallback when a video is missing or fails to load.
- Preserved the manually selected next video, serialized concurrent config writes, limited system side effects to settings that actually changed, and reduced each video-page refresh to one directory snapshot.
- Lazy-loaded the video library, capped metadata reads at three concurrent videos, cached duration results, and stopped hidden dashboards plus unchanged tray items from receiving unnecessary per-second work.
- Added real Windows fullscreen/presentation detection for DND, separated “reset cycle” from “start break now,” restored per-tab scroll positions, and improved keyboard and screen-reader semantics.
- Promoted the app, Windows installers, updater metadata, dashboard fallback, and macOS bundles to `v0.2.4`.

## v0.2.3 - 2026-06-24

- Added a dedicated GitHub Actions workflow that builds macOS `.app` and `.dmg` bundles on `macos-latest` for both Apple Silicon and Intel targets.
- Added a macOS release workflow guide so the repository can document ad-hoc test builds and the Apple signing secrets required for wider distribution.
- Promoted the app, installer, updater metadata, and dashboard version display to `v0.2.3` to keep release artifacts aligned across Windows and GitHub-hosted macOS packaging.

## v0.2.2 - 2026-05-22

- Replaced the break-page icon dependency with a bundled local fallback so the installed Windows build no longer shows empty action buttons when external icon loading fails.
- Made the “start break now” flow idempotent while a break session is already open, preventing repeated clicks from resetting media state, jumping the playlist, or freezing the break page.
- Added a countdown fallback for video-based breaks before media metadata is ready, so the break page no longer gets stuck on `00:00` while the video is still loading.
- Promoted the Windows app, installer, and updater metadata to `v0.2.2` for the hotfix release.

## v0.2.1 - 2026-05-08

- Reworked the break-session entry flow so both the dashboard action and the tray action use the same Rust-backed start-break path.
- Added sequential video queue playback with persisted `next_video_path`, dashboard “play next” controls, and next-break preview messaging.
- Refined break-window synchronization for multi-display playback, including more resilient break window creation and non-blocking media startup.
- Added Arabic copy refinements, native-script language labels, and system settings polish for shortcut, language, copy-style, and update sections.
- Promoted the Windows app, installer, and updater metadata to `v0.2.1` in preparation for the next GitHub release.

## v0.1.9 - 2026-05-07

- Added Arabic interface support with RTL layout handling across the dashboard, break window, and system-level labels.
- Refined the language picker so each language always displays in its own native script, regardless of the current UI language.
- Reworked the system settings page with clearer grouping for startup, language/copy, and update-related controls.
- Improved the global shortcut flow with editable recording UI, runtime registration feedback, and persisted shortcut configuration.
- Promoted the Windows app and installer version metadata to `v0.1.9` and refreshed the bundled release artifacts.

## v0.1.8 - 2026-04-30

- Added a real global shortcut registration for `Ctrl + Alt + Q`, plus a runtime status badge and manual reset action in the control center.
- Added a configurable copy style switch with a default public tone and an optional Dao-inspired “归元 / Ritual” narrative layer.
- Applied the selected copy style across both the dashboard and the break window so the language stays consistent during recovery.
- Refined the system settings visuals for language, shortcut status, and copy style controls in both dark and light themes.
- Extended the Rust-backed config model and release bundle metadata to carry the new shortcut and copy-style behavior cleanly.

## v0.1.7 - 2026-04-29

- Added dashboard version display and a dedicated update status panel.
- Added GitHub Releases based update checks and installer handoff through Tauri updater.
- Added persisted auto-check update preference in the shared Rust-backed config store.
- Added signed updater manifest generation so Windows release assets can be published consistently.
- Refined dashboard copy, status messaging, and release documentation for the new update flow.

## v0.1.6 - 2026-04-28

- Prepared the first open-source release of Vitality Keeper.
- Promoted the Tauri rewrite to the repository root.
- Updated project metadata, package identity, and MIT license.
- Reworked the Chinese and English README for public users and contributors.
- Refined Chinese product copy while keeping the "筑基令" brand tone.
- Planned Windows release assets: NSIS installer, MSI package, and source archive.
