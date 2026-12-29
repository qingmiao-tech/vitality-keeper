# Vitality Keeper: Architecture and Behavior

The [Chinese specification](./architecture.zh-CN.md) is authoritative. Historical release notes describe their own versions. The Rust, Tauri v2 and plain HTML/CSS/JavaScript rewrite supports one complete break flow. **There is no separate microbreak mode.**

## One Break

1. `reminders.rs` uses monotonic focus and deferral deadlines, a persisted UTC away deadline and local daily quiet hours, including across midnight. Restarting the app starts a new focus interval. When all pauses end, start fresh instead of replaying missed reminders.
2. `flow.rs` reserves a session before file I/O. Manual, tray and scheduled starts share it. Reset invalidates pending work. Late commands cannot close a newer session.
3. `library.rs` orders the enabled playlist once for both preview and playback. Sources are a single local file or the direct children of one folder. The first ready video on a shown screen advances the cursor once, subject to the current queue revision. Postponing replays that selection without a second advance. Explicit user changes win, and missing or disabled files are not forced back on. An empty playable set uses a timed break.
4. `displays.rs` and `windows.rs` track monitor identity, physical bounds and scale. Each display has a separate view. Windows dispatches creation from the window worker, never synchronously in a WebView2 callback. No idle players are kept warm. Retry missing displays independently and report persistent failures. A launch with no usable screen can be retried. Stop media and hide windows before releasing their handles.
5. `session.rs` owns the session, readiness, playback anchor, control versions and completion. The first ready display owns audio, progress and video completion. On departure another ready display takes over. Mute and fullscreen do not move the anchor. Ignore stale progress and distinguish new loop indices from rewinds.
6. `break-player.js` handles loading, pauses, autoplay recovery, stalls, single audio and teardown. `playback.js` projects the timeline and drift. Video mode waits for actual playback to end. A fixed break starts with the first ready acknowledgement and continues while video is paused. All screens stop audio and video at completion and wait for confirmation.

## Actions

| Phase | Ordinary actions | Reset and quit |
| --- | --- | --- |
| Focus or deferred | Start, reset or extend the remaining interval by 3/5/10 minutes | Available |
| Reminders paused | Manual start only. No automatic, catch-up or extension actions | Available |
| Opening | Merge start requests. No skip or defer before a session exists | Can cancel |
| Playing | Skip, pause, mute, resize and defer. Starting again reveals or repairs the same session | Available |
| Awaiting confirmation | Return to work, without further playback or deferral | Available |

Extensions and postponements share a three-action limit per flow. Strict mode hides the control bar and rejects ordinary skips, postponements and playback controls in Rust. Confirmation, emergency reset and quit remain available. Strict mode does not lock the OS. Manual breaks do not cancel away or quiet hours. Unreadable settings are protected and automatic reminders are paused, without disabling manual breaks.

## State and Permissions

- `settings.rs` reads the existing `settings.json` envelope. First launch and no-op changes do not write defaults. Read errors protect the original. Field merges retain unknown fields. A synchronized temporary file in the same directory is atomically substituted, requiring transient disk space for one copy. Shortcut conflicts preserve the previous binding. Failed changes trigger rollback and readback. `app-config.js` serializes field-level changes rather than sending a cached queue.
- `media_protocol.rs` checks every local `vkmedia` request against the selected scope or the current break video. Reads are bounded. Icons and scripts ship locally. Titlebar privileges are scoped to the dashboard.
- `playlist.js` and `video-library.js` check the request generation, source and revision before updating. At most three duration probes run across generations. Stale or hidden views stop dispatching work. Cache entries use path, size and modification time. Selecting a new item updates two rows and the preview.
- `tray.rs` retains second-level focus display and minute-level away display. Quiet periods wake at a boundary or a periodic clock check. `dashboard-clock.js` updates only a visible Home view and resynchronizes on focus. Windows handles session, clock and monitor notifications. Idle and presentation detection are not advertised on unsupported platforms.
- `updates.rs` checks GitHub Releases asynchronously and verifies signatures before installing the user-confirmed version. Offline breaks remain available. Production builds have no diagnostic commands, performance reporting or additional service.

See [validation results](./reliability-validation.zh-CN.md) (Chinese) and [the release guide](./updater-release.en.md).
