# Vitality Keeper v0.2.7

## 选好的视频不再被改回去，多屏休息更稳定

- **按预告播放。** 手动选好下一条视频后，换主题或改设置不会重置选择。推迟后仍从本轮视频开始，不会跳过下一条。
- **多个屏幕，同一轮休息。** 在任意屏幕暂停、继续、静音或切换全屏，其他屏幕同步响应。只有一个屏幕负责声音，缺屏时优先恢复那一屏。
- **减少重复启动和播放中断。** 休息正在打开时，连续点击不会反复选片。视频确实停滞时，播放器会尝试从原位置恢复。按视频时长休息会等实际播放结束，固定时长到点则停播。
- **更可靠地保存设置。** 只保存改动的字段，设置文件读取异常时保留原件。隐藏控制中心后减少无用刷新，切出视频列表后停止领取新的时长探测任务。

## 下载与更新

已安装的用户可在控制中心「系统」页检查更新。首次安装请按设备选择：

- Windows 64 位：首选 `vitality-keeper_0.2.7_x64-setup.exe`，也提供 MSI。
- Apple 芯片 Mac：`vitality-keeper_0.2.7_aarch64.dmg`。
- Intel Mac：`vitality-keeper_0.2.7_x64.dmg`。

应用内更新会验证更新包签名。macOS 安装包未使用 Apple Developer ID 签名，也未经过 Apple 公证。可使用 `SHA256SUMS` 核对下载文件。

部分 Windows 设备在显示器响应较慢时，休息画面仍可能需要几秒钟才出现。此时无需重复点击。测试范围与已知限制见[验证记录](https://github.com/qingmiao-tech/vitality-keeper/blob/v0.2.7/docs/x07-first-frame.zh-CN.md)。

## English

- **Keep the next video you picked.** Changing themes or settings no longer resets the queue. Postponing a break replays its clip without skipping the next one.
- **Control all displays together.** Pause, resume, mute or toggle fullscreen from any screen. Only one screen plays audio. A missing display can recover without restarting the others.
- **Resume interrupted playback.** Repeated clicks during startup no longer reselect the clip. If playback stalls, the player tries to resume from the last position. Video-length breaks wait for the video to end, while fixed breaks stop at the deadline.
- **Protect your settings.** Only changed settings are saved. An unreadable settings file is preserved. The hidden dashboard and inactive playlist do less background work.

Check for updates in **System**, or choose the Windows x64 EXE or MSI, the **aarch64** DMG for Apple silicon, or the **x64** DMG for Intel Macs. In-app updates verify package signatures. The Mac builds are not Developer ID signed or notarized by Apple. Use `SHA256SUMS` to check your download.

On some Windows systems, a slow display can still take several seconds to show the break. There is no need to click again while it opens.
