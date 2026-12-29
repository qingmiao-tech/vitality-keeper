# Vitality Keeper

**Start stretching when the reminder arrives.** Vitality Keeper opens the local video you chose on each display, so you do not have to find it on your phone first. Confirm when you are ready to return to work. No account or video upload is required.

[Download](https://github.com/qingmiao-tech/vitality-keeper/releases/latest) · [中文说明](./README.md) · [Architecture and behavior](./docs/architecture.en.md)

## Why It Exists

Many break reminders are easy to dismiss. Vitality Keeper is designed to be calm but firm: it runs in the background, starts a full break flow at the right time, and helps you step away from long sitting sessions with local video guidance.

## First Run

1. Choose an MP4, a WebM or a folder in the video settings. Only direct children are scanned. Codec support depends on the system webview.
2. Choose a focus interval and a video-based or fixed break. Click **Start break now** to check your displays. Use **Fit** on a portrait display to avoid cropping.
3. Preview what comes next, disable clips or choose a different next video. Drag to reorder, or press `Alt+Up/Down` on a drag handle. The sequence wraps at the end.

## Features

- **Finish on your terms.** In video mode, pausing does not cut the exercise short. Fixed breaks loop the video and keep counting down even when playback is paused. All screens stop and wait for confirmation at the end.
- **One break across displays.** Share mute, pause, fullscreen and completion, with one audio owner. Missing, disabled or unplayable media can fall back to a timed break without enabling disabled clips.
- **Away and quiet hours.** Pause reminders for 1 to 24 hours, including across a restart. Schedule quiet hours across midnight. A fresh interval starts after both conditions clear. No catch-up reminders. Manual breaks are still available.
- **Contextual tray actions.** Extend focus or postpone the current break by 3, 5 or 10 minutes, at most three times in a cycle. Strict mode blocks ordinary skip and postpone actions. Reset and quit remain available.
- **Personal settings.** Launch at startup, a configurable reset shortcut, light and dark themes, two writing styles, 简体中文 (default), English and العربية. Idle and presentation detection are currently Windows-only.

## Screenshots

These are illustrative. This README describes the working source tree. See [release notes](https://github.com/qingmiao-tech/vitality-keeper/releases) for what is available in each published version.

![Dashboard overview](./docs/images/dashboard-overview.png)

![Local video settings](./docs/images/dashboard-media.png)

![Break window](./docs/images/break-window.png)

## Download

Open the [latest GitHub Release](https://github.com/qingmiao-tech/vitality-keeper/releases/latest). Choose `x64-setup.exe` or `x64_en-US.msi` for Windows x64. Use `aarch64.dmg` for Apple Silicon or `x64.dmg` for an Intel Mac. You do not need `.sig`, `.app.tar.gz` or `latest.json` for a first install.

Check the release notes for Apple signing and notarization status. Linux packages are not distributed yet. Source validation is welcome.

## Run From Source

Prerequisites:

- Node.js 22 (as used in CI)
- Rust stable
- On Windows, Visual Studio Build Tools with the MSVC toolchain

```bash
npm ci
npm run dev
```

On Windows, you can also run:

```bat
dev.bat
```

## Test and Build

```bash
npm test
cargo test --locked --manifest-path src-tauri/Cargo.toml --lib
npm run build
```

Configure Tauri signing for release bundles. On Windows, `npm run build:release` outputs installers and a Windows-only update preview, not a public release. CI checks all three targets before producing `latest.json`. See the [publishing guide](./docs/updater-release.en.md) and [validation results](./docs/reliability-validation.zh-CN.md) (Chinese).

## Project Layout

```text
.
├── src/              # Dashboard, break page, and frontend config bridge
├── src-tauri/        # Rust backend, tray, window management, and packaging
├── docs/             # Architecture, product review, and release notes
├── README.md         # Chinese README
└── README.en.md      # English README
```

## Product Tone

The Chinese name keeps a memorable wellness metaphor, while the product itself stays practical: a local-first, lightweight, customizable break reminder for people who spend long hours at the computer.

## Contributing

Issues and pull requests are welcome. Good areas to help with:

- macOS and Linux packaging validation
- More reliable DND and global shortcut support
- Additional translations
- Accessibility and keyboard interaction improvements
- Better default guidance for public wellness video workflows

## License

Vitality Keeper is open source under the [MIT License](./LICENSE).
