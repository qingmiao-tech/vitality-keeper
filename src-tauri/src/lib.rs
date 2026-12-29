#[path = "windows.rs"]
mod break_windows;
#[cfg(feature = "diagnostics")]
mod diagnostics;
mod displays;
mod flow;
mod library;
use flow::{Actions, Flow, Phase};
mod media_protocol;
mod reminders;
mod session;
mod settings;
#[cfg(windows)]
mod system_events;
mod tray;
mod updates;
#[cfg(not(windows))]
mod system_events {
    pub fn unavailable() -> bool {
        false
    }
    pub fn take_display_change() -> bool {
        false
    }
}
#[cfg(test)]
use library::resolve_playable_videos_from;
use library::VideoLibrarySnapshot;

use reminders::{Clock, FocusTimer, QuietHours, Reminders, Tick, TimerStatus};
use serde::{Deserialize, Serialize};
use settings::{ConfigChange, SettingsFile};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

const APP_CONFIG_STORE_PATH: &str = "settings.json";
const APP_CONFIG_KEY: &str = "app-config";
const REMINDERS_KEY: &str = "reminders";
const DEFAULT_WORK_MINUTES: u64 = 45;
const DEFAULT_BREAK_MINUTES: u64 = 5;
const DEFAULT_POSTPONE_SECONDS: u64 = 5 * 60;
const DEFAULT_LANGUAGE: &str = "zh-CN";
const MAX_POSTPONES_PER_FLOW: u8 = 3;
const DND_RECHECK_SECONDS: u64 = 60;
const WINDOWS_APP_USER_MODEL_ID: &str = "com.kingmo.vitality-keeper";
const DEFAULT_RESET_CYCLE_SHORTCUT: &str = "control+alt+KeyQ";
const ARABIC_LANGUAGE: &str = "ar";

fn current_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[cfg(windows)]
fn get_idle_time() -> u64 {
    use std::mem;
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

    let mut info = LASTINPUTINFO {
        cbSize: mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };

    unsafe {
        let _ = GetLastInputInfo(&mut info);
        let current_tick = GetTickCount();
        if info.dwTime > 0 {
            return current_tick.wrapping_sub(info.dwTime) as u64 / 1000;
        }
    }

    0
}

#[cfg(not(windows))]
fn get_idle_time() -> u64 {
    0
}

fn dnd_should_defer_break(enabled: bool, system_busy: bool) -> bool {
    enabled && system_busy
}

#[cfg(windows)]
fn system_defers(enabled: bool) -> bool {
    use windows::Win32::UI::Shell::{
        SHQueryUserNotificationState, QUNS_BUSY, QUNS_NOT_PRESENT, QUNS_PRESENTATION_MODE,
        QUNS_RUNNING_D3D_FULL_SCREEN,
    };

    unsafe {
        SHQueryUserNotificationState()
            .map(|state| {
                state == QUNS_NOT_PRESENT
                    || dnd_should_defer_break(
                        enabled,
                        state == QUNS_BUSY
                            || state == QUNS_PRESENTATION_MODE
                            || state == QUNS_RUNNING_D3D_FULL_SCREEN,
                    )
            })
            .unwrap_or(false)
    }
}

#[cfg(not(windows))]
fn system_defers(enabled: bool) -> bool {
    dnd_should_defer_break(enabled, false)
}

#[cfg(windows)]
fn apply_windows_app_identity() {
    if cfg!(feature = "diagnostics") {
        return;
    }
    use windows::core::HSTRING;
    use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;

    let _ = unsafe {
        SetCurrentProcessExplicitAppUserModelID(&HSTRING::from(WINDOWS_APP_USER_MODEL_ID))
    };
}

#[cfg(not(windows))]
fn apply_windows_app_identity() {}

fn apply_app_icon_to_window<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    window: &tauri::WebviewWindow<R>,
) {
    if let Some(icon) = app.default_window_icon() {
        let _ = window.set_icon(icon.clone());
    }
}

fn sync_autostart_state<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    enabled: bool,
) -> Result<bool, String> {
    use tauri_plugin_autostart::ManagerExt;

    let manager = app.autolaunch();
    // Dev builds depend on a temporary server. Neither they nor isolated test
    // builds may replace the installed release in the system startup entry.
    if cfg!(debug_assertions) || app.config().identifier != WINDOWS_APP_USER_MODEL_ID {
        return manager.is_enabled().map_err(|error| error.to_string());
    }
    let enabled_in_system = manager.is_enabled().map_err(|_| "settings.startupFailed")?;
    if enabled_in_system == enabled && (!enabled || read_autostart(app)?) {
        return Ok(enabled);
    }
    if enabled {
        manager.enable().map_err(|error| error.to_string())?;
    } else {
        manager.disable().map_err(|error| error.to_string())?;
    }

    read_autostart(app)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
struct AppConfig {
    #[serde(skip_deserializing)]
    revision: u64,
    #[serde(skip_deserializing)]
    queue_revision: u64,
    strict_mode: bool,
    fullscreen: bool,
    fullscreen_fit_mode: String,
    autostart_enabled: bool,
    auto_check_updates_enabled: bool,
    dnd_enabled: bool,
    natural_breaks_enabled: bool,
    work_minutes: u64,
    break_minutes: u64,
    video_source: String,
    break_strategy: String,
    disabled_videos: Vec<String>,
    custom_video_order: Vec<String>,
    next_video_path: String,
    theme: String,
    language: String,
    copy_style: String,
    reset_cycle_shortcut: String,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            revision: 0,
            queue_revision: 0,
            strict_mode: false,
            fullscreen: true,
            fullscreen_fit_mode: "cover".to_string(),
            autostart_enabled: true,
            auto_check_updates_enabled: true,
            dnd_enabled: false,
            natural_breaks_enabled: true,
            work_minutes: DEFAULT_WORK_MINUTES,
            break_minutes: DEFAULT_BREAK_MINUTES,
            video_source: String::new(),
            break_strategy: "video".to_string(),
            disabled_videos: Vec::new(),
            custom_video_order: Vec::new(),
            next_video_path: String::new(),
            theme: "dao".to_string(),
            language: DEFAULT_LANGUAGE.to_string(),
            copy_style: "balanced".to_string(),
            reset_cycle_shortcut: DEFAULT_RESET_CYCLE_SHORTCUT.to_string(),
        }
    }
}

impl AppConfig {
    fn normalized(mut self) -> Self {
        self.work_minutes = self.work_minutes.clamp(5, 180);
        self.break_minutes = self.break_minutes.clamp(1, 60);
        self.break_strategy = if self.break_strategy == "fixed" {
            "fixed".to_string()
        } else {
            "video".to_string()
        };
        self.fullscreen_fit_mode = if self.fullscreen_fit_mode == "contain" {
            "contain".to_string()
        } else {
            "cover".to_string()
        };
        self.theme = if self.theme == "light" {
            "light".to_string()
        } else {
            "dao".to_string()
        };
        self.language = match self.language.as_str() {
            "en-US" => "en-US".to_string(),
            ARABIC_LANGUAGE => ARABIC_LANGUAGE.to_string(),
            _ => DEFAULT_LANGUAGE.to_string(),
        };
        self.copy_style = if self.copy_style == "tao" {
            "tao".to_string()
        } else {
            "balanced".to_string()
        };
        self.reset_cycle_shortcut = normalize_reset_cycle_shortcut(&self.reset_cycle_shortcut)
            .unwrap_or_else(|_| DEFAULT_RESET_CYCLE_SHORTCUT.to_string());
        self.video_source = self.video_source.trim().to_string();
        self.next_video_path = self.next_video_path.trim().to_string();
        self
    }
}

fn is_english(config: &AppConfig) -> bool {
    config.language == "en-US"
}

fn is_arabic(config: &AppConfig) -> bool {
    config.language == ARABIC_LANGUAGE
}

fn app_display_name(config: &AppConfig) -> &'static str {
    if is_english(config) {
        "Vitality Keeper"
    } else if is_arabic(config) {
        "حارس الحيوية"
    } else {
        "元气守恒·筑基令"
    }
}

fn break_window_title(config: &AppConfig) -> &'static str {
    if is_english(config) {
        "Break Time - Vitality Keeper"
    } else if is_arabic(config) {
        "وقت الاستراحة - حارس الحيوية"
    } else {
        "筑基休息中 - 元气守恒"
    }
}

struct AppConfigState {
    current: Mutex<std::sync::Arc<AppConfig>>,
    // Serialize writers only. Reads, tray callbacks and playback never wait for disk I/O.
    writer: Mutex<()>,
    file: SettingsFile,
}

impl AppConfigState {
    fn snapshot(&self) -> std::sync::Arc<AppConfig> {
        self.current.lock().unwrap().clone()
    }
}

fn main_only(window: &tauri::WebviewWindow) -> Result<(), String> {
    if window.label() == "main" {
        Ok(())
    } else {
        Err("settings.denied".into())
    }
}

async fn blocking<T: Send + 'static>(
    job: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(job)
        .await
        .map_err(|_| "system.taskFailed".to_string())?
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct AppConfigChanges {
    autostart: bool,
    shortcut: bool,
    timer: bool,
    video_queue: bool,
}

fn classify_app_config_changes(
    previous: &AppConfig,
    next: &AppConfig,
    reset_timer: bool,
) -> AppConfigChanges {
    AppConfigChanges {
        autostart: previous.autostart_enabled != next.autostart_enabled,
        shortcut: previous.reset_cycle_shortcut != next.reset_cycle_shortcut,
        timer: reset_timer
            || previous.work_minutes != next.work_minutes
            || previous.break_minutes != next.break_minutes,
        video_queue: previous.video_source != next.video_source
            || previous.disabled_videos != next.disabled_videos
            || previous.custom_video_order != next.custom_video_order,
    }
}

fn dashboard_visible(app: &tauri::AppHandle) -> bool {
    app.get_webview_window("main")
        .is_some_and(|w| w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false))
}

fn emit_dashboard_timer_tick(app: &tauri::AppHandle, status: TimerStatus) {
    if dashboard_visible(app) {
        let _ = app.emit_to("main", "timer-tick", status);
    }
}

struct ShortcutRegistrationState {
    current_reset_cycle_shortcut: Mutex<String>,
}

struct RuntimeState {
    flow: Mutex<Flow>,
    wake: std::sync::Arc<tokio::sync::Notify>,
    ready: tokio::sync::Notify,
}

fn show_dashboard(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
        let _ = window.emit_to("main", "dashboard-visibility", true);
    }
    if let Some(state) = app.try_state::<RuntimeState>() {
        state.wake.notify_one();
    }
}

fn timer_status(app: &tauri::AppHandle) -> TimerStatus {
    app.state::<RuntimeState>()
        .flow
        .lock()
        .unwrap()
        .timer
        .status(Clock::now())
}

fn refresh_timer(app: &tauri::AppHandle) {
    let runtime = app.state::<RuntimeState>();
    runtime.wake.notify_one();
    runtime.ready.notify_waiters();
    emit_dashboard_timer_tick(app, timer_status(app));
}

fn refresh_preview(app: &tauri::AppHandle) {
    let _ = app.emit_to("main", "queue-preview-invalidated", ());
}

fn reset_focus_cycle(app: &tauri::AppHandle) {
    let (old, replay) = {
        let runtime = app.state::<RuntimeState>();
        let mut flow = runtime.flow.lock().unwrap();
        let replay = flow.has_retry();
        (flow.reset(Clock::now()), replay)
    };
    if replay {
        refresh_preview(app);
    }
    break_windows::close_session(app, old);
}

fn postpone_current_break(
    app: &tauri::AppHandle,
    id: Option<u64>,
    delay: u64,
) -> Result<(), String> {
    let previous =
        app.state::<RuntimeState>()
            .flow
            .lock()
            .unwrap()
            .postpone(id, delay, Clock::now())?;
    if previous.is_some() {
        refresh_preview(app);
    }
    break_windows::close_session(app, previous);
    Ok(())
}

fn finish(app: &tauri::AppHandle, id: u64) -> Result<(), String> {
    let old = app
        .state::<RuntimeState>()
        .flow
        .lock()
        .unwrap()
        .finish(id, Clock::now())?;
    break_windows::close_session(app, Some(old));
    Ok(())
}

#[tauri::command]
async fn start_break_now_command(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
) -> Result<(), String> {
    main_only(&window)?;
    #[cfg(feature = "diagnostics")]
    {
        diagnostics::trace("start-command", 1);
        if std::env::var("VK_TEST_MODE").as_deref() == Ok("repeat") {
            tokio::time::sleep(Duration::from_millis(1200)).await;
        }
    }
    break_windows::start(app, None).await
}

fn schedule_start(app: &tauri::AppHandle, id: Option<u64>) {
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(error) = break_windows::start(handle.clone(), id).await {
            break_windows::warning(&handle, &error, true);
        }
    });
}

fn verify_window(
    session: &session::Session,
    window: &tauri::WebviewWindow,
    id: u64,
) -> Result<(), String> {
    if session.media.session_id != id || !session.screens.contains_key(window.label()) {
        return Err("break.expired".into());
    }
    Ok(())
}

// Immutable presentation settings travel on initial readback only, never on progress events.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BreakBootstrap {
    #[serde(flatten)]
    media: session::Media,
    language: String,
    copy_style: String,
}

#[tauri::command]
async fn get_break_media_state(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, RuntimeState>,
) -> Result<BreakBootstrap, String> {
    // A page may load while its physical window is still being positioned. Do not
    // allow a hidden or failed attempt to select the leader or consume the queue.
    let until = tokio::time::Instant::now() + Duration::from_secs(12);
    loop {
        let changed = state.ready.notified();
        {
            let flow = state.flow.lock().unwrap();
            let session = flow.current.as_ref().ok_or("break.expired")?;
            verify_window(session, &window, session.media.session_id)?;
            if session.is_shown(window.label()) {
                return Ok(BreakBootstrap {
                    media: session.snapshot(Clock::now().mono_ms),
                    language: session.language.clone(),
                    copy_style: session.copy_style.clone(),
                });
            }
        }
        tokio::time::timeout_at(until, changed)
            .await
            .map_err(|_| "home.launchFailed")?;
    }
}

#[tauri::command]
async fn apply_break_media_intent_command(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    request: session::Intent,
) -> Result<session::Media, String> {
    let runtime = app.state::<RuntimeState>();
    let id = request.session_id;
    let (outcome, snapshot, ready_changed) = {
        let mut flow = runtime.flow.lock().unwrap();
        let s = flow.current.as_mut().ok_or("break.expired")?;
        verify_window(s, &window, id)?;
        if !s.is_shown(window.label()) {
            return Err("break.expired".into());
        }
        let before = s.media.ready_screens;
        let now = Clock::now().mono_ms;
        #[cfg(feature = "diagnostics")]
        match &request.action {
            session::Action::Ready { .. } => diagnostics::trace("ready-request", id),
            session::Action::Failed { reason } => diagnostics::trace(
                match reason.as_str() {
                    "stall" => "media-stalled",
                    "firstFrame" => "no-frame",
                    "metadata" => "no-metadata",
                    _ => "decode-failed",
                },
                id,
            ),
            _ => {}
        }
        let result = s.apply(window.label(), request, now);
        let snapshot = s.snapshot(now);
        if result.advance.is_some() {
            flow.begin_advance(id);
        }
        let changed = before != snapshot.ready_screens;
        (result, snapshot, changed)
    };
    if outcome.changed {
        break_windows::publish_to_peers(&app, &snapshot, Some(window.label()));
        if ready_changed || snapshot.completed {
            break_windows::report_progress(&app, &snapshot);
            runtime.ready.notify_waiters();
            runtime.wake.notify_one();
        }
    }
    if let Some((expected, path)) = outcome.advance {
        // The other displays may acknowledge readiness immediately. Only future
        // cursor readers wait for this write, even if the originating view closes.
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(feature = "diagnostics")]
            diagnostics::trace("cursor-write", id);
            #[cfg(feature = "diagnostics")]
            if std::env::var("VK_TEST_MODE").as_deref() == Ok("cursor-delay") {
                diagnostics::trace("write-held", id);
                std::thread::sleep(Duration::from_millis(1200));
            }
            let saved = commit_change(&app, ConfigChange::Advance { expected, path });
            let runtime = app.state::<RuntimeState>();
            let replay = {
                let mut flow = runtime.flow.lock().unwrap();
                flow.finish_advance(id, expected, saved.as_ref().ok().map(|v| v.queue_revision));
                flow.has_retry()
            };
            runtime.ready.notify_waiters();
            if replay {
                refresh_preview(&app);
            }
            if let Err(error) = saved {
                if error != "media.staleQueue" {
                    break_windows::warning(&app, &error, false);
                }
            }
        });
    }
    Ok(snapshot)
}

#[tauri::command]
async fn close_breaks(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    session_id: u64,
) -> Result<(), String> {
    {
        let flow = app.state::<RuntimeState>();
        let current = flow.flow.lock().unwrap();
        verify_window(
            current.current.as_ref().ok_or("break.expired")?,
            &window,
            session_id,
        )?;
    }
    finish(&app, session_id)
}

#[tauri::command]
async fn postpone_break(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    session_id: u64,
    delay_seconds: Option<u64>,
) -> Result<(), String> {
    {
        let runtime = app.state::<RuntimeState>();
        let flow = runtime.flow.lock().unwrap();
        verify_window(
            flow.current.as_ref().ok_or("break.expired")?,
            &window,
            session_id,
        )?;
    }
    postpone_current_break(
        &app,
        Some(session_id),
        delay_seconds.unwrap_or(DEFAULT_POSTPONE_SECONDS),
    )
}

#[tauri::command]
async fn reset_break_cycle(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
) -> Result<(), String> {
    main_only(&window)?;
    reset_focus_cycle(&app);
    Ok(())
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RuntimeInfo {
    dashboard_visible: bool,
    version: String,
    dnd_supported: bool,
    idle_supported: bool,
    settings_protected: bool,
    reset_cycle_shortcut_registered: bool,
    reset_cycle_shortcut: String,
}

fn resolve_window_label(label: Option<String>) -> String {
    let resolved = label.unwrap_or_else(|| "main".to_string());
    let trimmed = resolved.trim();
    if trimmed.is_empty() {
        "main".to_string()
    } else {
        trimmed.to_string()
    }
}

fn normalize_reset_cycle_shortcut(value: &str) -> Result<String, String> {
    let shortcut: Shortcut = value.trim().parse().map_err(|_| "system.shortcutInvalid")?;
    if shortcut.mods.is_empty() {
        return Err("system.shortcutInvalid".into());
    }
    Ok(shortcut.to_string())
}

fn shortcut_registered(app: &tauri::AppHandle, shortcut: &str) -> bool {
    app.try_state::<tauri_plugin_global_shortcut::GlobalShortcut<tauri::Wry>>()
        .is_some_and(|api| api.is_registered(shortcut))
}

fn apply_reset_cycle_shortcut_registration(
    app: &tauri::AppHandle,
    next: &str,
) -> Result<bool, String> {
    let next = normalize_reset_cycle_shortcut(next)?;
    let api = app
        .try_state::<tauri_plugin_global_shortcut::GlobalShortcut<tauri::Wry>>()
        .ok_or("system.shortcutUnavailable")?;
    let state = app.state::<ShortcutRegistrationState>();
    let previous = state.current_reset_cycle_shortcut.lock().unwrap().clone();
    // Reserve the replacement before releasing the old combination. A conflicting
    // system shortcut must never silently remove the user's working shortcut.
    let result = settings::switch_shortcut(
        &previous,
        &next,
        |key| api.is_registered(key),
        |key| api.register(key).is_ok(),
        |key| api.unregister(key).is_ok(),
    );
    let active = if result.is_ok() { next } else { previous };
    *state.current_reset_cycle_shortcut.lock().unwrap() = active;
    result.map(|_| true)
}

fn commit_change(app: &tauri::AppHandle, change: ConfigChange) -> Result<AppConfig, String> {
    let state = app.state::<AppConfigState>();
    if state.file.protected() {
        return Err("settings.protected".into());
    }
    // Filesystem scans can block on disconnected drives. Prepare them outside
    // the writer and revalidate before committing a snapshot or a system change.
    let edit = change.edits_library();
    let explicit_startup = change.requested("autostartEnabled");
    let explicit_shortcut = change.requested("resetCycleShortcut");
    let (writer, previous, next) = if edit {
        let mut attempts = 0;
        loop {
            let previous = state.snapshot();
            let next = change.clone().apply(&previous)?;
            let writer = state.writer.lock().map_err(|_| "settings.writeFailed")?;
            if state.snapshot().revision == previous.revision {
                break (writer, previous, next);
            }
            attempts += 1;
            if attempts >= 4 {
                return Err("media.staleQueue".into());
            }
        }
    } else {
        let writer = state.writer.lock().map_err(|_| "settings.writeFailed")?;
        let previous = state.snapshot();
        let next = change.apply(&previous)?;
        (writer, previous, next)
    };
    let mut changes = classify_app_config_changes(&previous, &next, false);
    if explicit_startup {
        changes.autostart |= read_autostart(app)? != next.autostart_enabled;
    }
    if explicit_shortcut {
        changes.shortcut |= !shortcut_registered(app, &next.reset_cycle_shortcut);
    }
    if next == *previous && !changes.autostart && !changes.shortcut {
        if edit {
            let runtime = app.state::<RuntimeState>();
            let mut flow = runtime.flow.lock().unwrap();
            let replay = flow.has_retry();
            flow.clear_retry();
            drop(flow);
            drop(writer);
            if replay {
                refresh_preview(app);
            }
        }
        return Ok(next);
    }
    let reminders = app
        .state::<RuntimeState>()
        .flow
        .lock()
        .unwrap()
        .timer
        .reminders;
    let old_startup = if changes.autostart {
        Some(read_autostart(app)?)
    } else {
        None
    };
    let old_shortcut_registered =
        changes.shortcut && shortcut_registered(app, &previous.reset_cycle_shortcut);
    let mut shortcut_applied = false;
    let result = (|| {
        if changes.shortcut {
            apply_reset_cycle_shortcut_registration(app, &next.reset_cycle_shortcut)?;
            shortcut_applied = true;
        }
        if changes.autostart
            && sync_autostart_state(app, next.autostart_enabled)
                .map_err(|_| "settings.startupFailed")?
                != next.autostart_enabled
        {
            return Err("settings.startupFailed".to_string());
        }
        if next == *previous {
            Ok(())
        } else {
            state.file.save(&next, reminders)
        }
    })();
    if let Err(reason) = result {
        let mut restored = true;
        if let Some(enabled) = old_startup {
            restored &= sync_autostart_state(app, enabled) == Ok(enabled);
        }
        if shortcut_applied {
            if old_shortcut_registered {
                restored &=
                    apply_reset_cycle_shortcut_registration(app, &previous.reset_cycle_shortcut)
                        == Ok(true);
            } else {
                let removed = app
                    .global_shortcut()
                    .unregister(next.reset_cycle_shortcut.as_str())
                    .is_ok();
                let registration = app.state::<ShortcutRegistrationState>();
                if removed {
                    *registration.current_reset_cycle_shortcut.lock().unwrap() =
                        previous.reset_cycle_shortcut.clone();
                }
                restored &= removed && !shortcut_registered(app, &next.reset_cycle_shortcut);
            }
        }
        return Err(if restored {
            reason
        } else {
            "settings.rollbackFailed".into()
        });
    }
    let runtime = app.state::<RuntimeState>();
    let committed = std::sync::Arc::new(next.clone());
    {
        let mut flow = runtime.flow.lock().unwrap();
        if previous.work_minutes != next.work_minutes {
            flow.timer.set_work_minutes(next.work_minutes, Clock::now());
        }
        if edit {
            flow.clear_retry();
        }
        *state.current.lock().unwrap() = committed;
    }
    drop(writer);
    if changes.timer {
        refresh_timer(app);
    } else {
        runtime.wake.notify_one();
    }
    if previous.queue_revision != next.queue_revision {
        let _ = app.emit_to(
            "main",
            "queue-changed",
            serde_json::json!({
                "queueRevision":next.queue_revision, "revision":next.revision,
                "nextVideoPath":next.next_video_path, "libraryChanged":changes.video_queue
            }),
        );
    }
    Ok(next)
}

#[tauri::command]
fn get_timer_status(app: tauri::AppHandle) -> TimerStatus {
    timer_status(&app)
}

fn change_reminders(
    app: &tauri::AppHandle,
    change: impl FnOnce(&mut Reminders, Clock) -> Result<(), String>,
) -> Result<TimerStatus, String> {
    let config = app.state::<AppConfigState>();
    let writer = config.writer.lock().map_err(|_| "settings.writeFailed")?;
    let state = app.state::<RuntimeState>();
    let mut next = state.flow.lock().unwrap().timer.reminders;
    change(&mut next, Clock::now())?;
    config.file.save(&config.snapshot(), next)?;
    let status = {
        let mut flow = state.flow.lock().unwrap();
        let timer = &mut flow.timer;
        let now = Clock::now();
        timer.apply_reminders(next, now);
        timer.status(now)
    };
    drop(writer);
    state.wake.notify_one();
    emit_dashboard_timer_tick(app, status);
    Ok(status)
}

#[tauri::command]
async fn set_away(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    hours: u8,
) -> Result<TimerStatus, String> {
    main_only(&window)?;
    blocking(move || change_reminders(&app, |settings, now| settings.set_away(hours, now))).await
}

#[tauri::command]
async fn set_quiet_hours(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    quiet_hours: QuietHours,
) -> Result<TimerStatus, String> {
    main_only(&window)?;
    if !quiet_hours.valid() {
        return Err("quiet.invalid".into());
    }
    blocking(move || {
        change_reminders(&app, |settings, _| {
            settings.quiet_hours = quiet_hours;
            Ok(())
        })
    })
    .await
}

#[tauri::command]
fn get_app_config(
    window: tauri::WebviewWindow,
    state: tauri::State<AppConfigState>,
) -> Result<std::sync::Arc<AppConfig>, String> {
    main_only(&window)?;
    Ok(state.snapshot())
}

#[tauri::command]
async fn update_app_config(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    config: serde_json::Value,
    queue_revision: Option<u64>,
) -> Result<AppConfig, String> {
    main_only(&window)?;
    blocking(move || {
        commit_change(
            &app,
            ConfigChange::Patch {
                values: config,
                expected: queue_revision,
            },
        )
    })
    .await
}

async fn await_cursor(runtime: &RuntimeState) {
    loop {
        let ready = runtime.ready.notified();
        if !runtime.flow.lock().unwrap().advancing() {
            return;
        }
        ready.await;
    }
}

#[tauri::command]
async fn get_video_library_snapshot(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
) -> Result<VideoLibrarySnapshot, String> {
    main_only(&window)?;
    tokio::time::timeout(
        Duration::from_secs(8),
        await_cursor(&app.state::<RuntimeState>()),
    )
    .await
    .map_err(|_| "settings.writeFailed")?;
    let config = app.state::<AppConfigState>().snapshot();
    let mut snapshot = blocking(move || Ok(VideoLibrarySnapshot::scan(&config))).await?;
    app.state::<RuntimeState>()
        .flow
        .lock()
        .unwrap()
        .preview(&mut snapshot);
    Ok(snapshot)
}

#[tauri::command]
async fn set_next_video_path(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    video_path: String,
    queue_revision: u64,
) -> Result<AppConfig, String> {
    main_only(&window)?;
    blocking(move || {
        commit_change(
            &app,
            ConfigChange::Choose {
                path: video_path,
                expected: queue_revision,
            },
        )
    })
    .await
}

#[tauri::command]
async fn select_video_source(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    directory: bool,
) -> Result<Option<AppConfig>, String> {
    use tauri_plugin_dialog::DialogExt;
    main_only(&window)?;
    blocking(move || {
        let dialog = app.dialog().file().set_parent(&window);
        let selected = if directory {
            dialog.blocking_pick_folder()
        } else {
            dialog
                .add_filter("Video", &["mp4", "webm"])
                .blocking_pick_file()
        };
        let Some(file) = selected else {
            return Ok(None);
        };
        let path = file.into_path().map_err(|_| "media.unavailable")?;
        if !path.is_absolute() || (!directory && !library::is_video(&path)) {
            return Err("media.unavailable".into());
        }
        let path = path
            .into_os_string()
            .into_string()
            .map_err(|_| "media.unavailable")?;
        commit_change(&app, ConfigChange::Source { path }).map(Some)
    })
    .await
}

#[cfg(any(windows, test))]
fn startup_target_matches(entry: &str, executable: &str) -> bool {
    let entry = entry.trim();
    let path = entry
        .strip_prefix('"')
        .and_then(|p| p.strip_suffix('"'))
        .unwrap_or(entry);
    !path.is_empty() && path.eq_ignore_ascii_case(executable)
}

fn read_autostart<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Result<bool, String> {
    use tauri_plugin_autostart::ManagerExt;
    let enabled = app
        .autolaunch()
        .is_enabled()
        .map_err(|_| "settings.startupFailed")?;
    // auto-launch 0.5 only checks the value name and Task Manager approval.
    // An entry left behind by an old install may still point to the wrong binary.
    #[cfg(windows)]
    if enabled && !cfg!(debug_assertions) && app.config().identifier == WINDOWS_APP_USER_MODEL_ID {
        use winreg::{
            enums::{HKEY_CURRENT_USER, KEY_READ},
            RegKey,
        };
        let run = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(r"Software\Microsoft\Windows\CurrentVersion\Run", KEY_READ)
            .map_err(|_| "settings.startupFailed")?;
        let entry: String = run
            .get_value(&app.package_info().name)
            .map_err(|_| "settings.startupFailed")?;
        let exe = std::env::current_exe().map_err(|_| "settings.startupFailed")?;
        return Ok(startup_target_matches(&entry, &exe.to_string_lossy()));
    }
    Ok(enabled)
}

#[tauri::command]
fn get_autostart_enabled(app: tauri::AppHandle) -> Result<bool, String> {
    read_autostart(&app)
}

#[tauri::command]
fn get_runtime_info(app: tauri::AppHandle) -> RuntimeInfo {
    let shortcut_state = app.state::<ShortcutRegistrationState>();
    let reset_cycle_shortcut = shortcut_state
        .current_reset_cycle_shortcut
        .lock()
        .unwrap()
        .clone();
    RuntimeInfo {
        dashboard_visible: dashboard_visible(&app),
        version: app.package_info().version.to_string(),
        dnd_supported: cfg!(windows),
        idle_supported: cfg!(windows),
        settings_protected: app.state::<AppConfigState>().file.protected(),
        reset_cycle_shortcut_registered: shortcut_registered(&app, &reset_cycle_shortcut),
        reset_cycle_shortcut,
    }
}

fn apply_window_control(
    window: &tauri::WebviewWindow,
    action: &str,
) -> Result<Option<bool>, String> {
    main_only(window)?;
    let result = match action {
        "hide" => window.hide().map(|_| None),
        "minimize" => window.minimize().map(|_| None),
        "toggle-fullscreen" => window
            .is_fullscreen()
            .and_then(|current| window.set_fullscreen(!current).map(|_| Some(!current))),
        _ => return Err("settings.invalid".into()),
    }
    .map_err(|_| "system.taskFailed")?;
    if matches!(action, "hide" | "minimize") {
        let _ = window.emit_to("main", "dashboard-visibility", false);
    }
    Ok(result)
}

// Compatibility names all use the caller's own trusted main window.
#[tauri::command]
fn hide_main_window(window: tauri::WebviewWindow) -> Result<(), String> {
    apply_window_control(&window, "hide").map(|_| ())
}

#[tauri::command]
fn minimize_main_window(window: tauri::WebviewWindow) -> Result<(), String> {
    apply_window_control(&window, "minimize").map(|_| ())
}

#[tauri::command]
fn toggle_main_fullscreen(window: tauri::WebviewWindow) -> Result<bool, String> {
    apply_window_control(&window, "toggle-fullscreen")?.ok_or_else(|| "system.taskFailed".into())
}

#[tauri::command]
fn control_window(
    window: tauri::WebviewWindow,
    action: String,
    label: Option<String>,
) -> Result<Option<bool>, String> {
    if resolve_window_label(label) != "main" {
        return Err("settings.denied".into());
    }
    apply_window_control(&window, &action)
}

#[tauri::command]
async fn update_timer_settings(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    work_mins: u64,
    break_mins: u64,
) -> Result<AppConfig, String> {
    update_app_config(
        window,
        app,
        serde_json::json!({"workMinutes":work_mins,"breakMinutes":break_mins}),
        None,
    )
    .await
}

fn selected_source(
    state: &AppConfigState,
    path: &str,
) -> Result<std::sync::Arc<AppConfig>, String> {
    let config = state.snapshot();
    if config.video_source != path {
        return Err("media.staleQueue".into());
    }
    Ok(config)
}

#[tauri::command]
async fn get_video_list(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, AppConfigState>,
    source_path: String,
) -> Result<Vec<String>, String> {
    main_only(&window)?;
    let config = selected_source(&state, &source_path)?;
    blocking(move || Ok(VideoLibrarySnapshot::scan(&config).videos)).await
}

#[tauri::command]
async fn get_random_video(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, AppConfigState>,
    source_path: String,
) -> Result<String, String> {
    main_only(&window)?;
    let config = selected_source(&state, &source_path)?;
    blocking(move || {
        let videos = VideoLibrarySnapshot::scan(&config).playable_videos;
        Ok(videos
            .get(current_unix_ms() as usize % videos.len().max(1))
            .cloned()
            .unwrap_or_default())
    })
    .await
}

#[tauri::command]
async fn get_video_count(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, AppConfigState>,
    source_path: String,
) -> Result<usize, String> {
    main_only(&window)?;
    selected_source(&state, &source_path)?;
    blocking(move || Ok(library::count(&source_path))).await
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    apply_windows_app_identity();

    let context = tauri::generate_context!();
    #[cfg(feature = "diagnostics")]
    assert_eq!(
        context.config().identifier,
        diagnostics::IDENTIFIER,
        "Diagnostics require the isolated test profile"
    );
    let builder = tauri::Builder::default();
    #[cfg(feature = "diagnostics")]
    let builder = diagnostics::install(builder);
    builder
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if cfg!(feature = "diagnostics") {
                return;
            }
            apply_windows_app_identity();
            if let Some(window) = app.get_webview_window("main") {
                apply_app_icon_to_window(app, &window);
            }
            show_dashboard(app);
        }))
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(updates::UpdateGate::default())
        .register_asynchronous_uri_scheme_protocol("vkmedia", |context, request, responder| {
            let app = context.app_handle().clone();
            let caller = context.webview_label().to_owned();
            #[cfg(feature = "diagnostics")]
            diagnostics::requested(&caller);
            tauri::async_runtime::spawn_blocking(move || {
                let (grant, only) = if caller == "main" {
                    (
                        app.state::<AppConfigState>()
                            .snapshot()
                            .video_source
                            .clone(),
                        None,
                    )
                } else if caller.starts_with("break_window_") {
                    app.state::<RuntimeState>()
                        .flow
                        .lock()
                        .unwrap()
                        .current
                        .as_ref()
                        .filter(|s| s.is_shown(&caller) && !s.media.video_path.is_empty())
                        .map(|s| (s.source.clone(), Some(s.media.video_path.clone())))
                        .unwrap_or_default()
                } else {
                    (String::new(), None)
                };
                let response = media_protocol::serve_scoped(
                    &request,
                    std::path::Path::new(&grant),
                    only.as_deref().map(std::path::Path::new),
                );
                #[cfg(feature = "diagnostics")]
                if caller.starts_with("break_window_") {
                    diagnostics::trace_media(&caller, &response);
                }
                responder.respond(response);
            });
        })
        .plugin(tauri_plugin_dialog::init())
        .manage(ShortcutRegistrationState {
            current_reset_cycle_shortcut: Mutex::new(DEFAULT_RESET_CYCLE_SHORTCUT.to_string()),
        })
        .on_window_event(|window, event| {
            if window.label().starts_with("break_window_")
                && matches!(event, tauri::WindowEvent::Destroyed)
            {
                break_windows::on_destroyed(window.app_handle(), window.label());
            }
            if window.label() == "main" && matches!(event, tauri::WindowEvent::Focused(true)) {
                let _ = window.emit_to("main", "dashboard-visibility", true);
                if let Some(state) = window.app_handle().try_state::<RuntimeState>() {
                    state.wake.notify_one();
                }
            }
        })
        .setup(|app| {
            let app_handle = app.handle().clone();
            let path = app.path().app_data_dir()?.join(APP_CONFIG_STORE_PATH);
            let (file, initial_config, reminders) = SettingsFile::load(path);
            #[cfg(feature = "diagnostics")]
            let initial_config = diagnostics::isolate(&app_handle, initial_config)?;
            let protected = file.protected();
            app.manage(AppConfigState {
                current: Mutex::new(std::sync::Arc::new(initial_config.clone())),
                writer: Mutex::new(()),
                file,
            });
            let mut flow = Flow::new(initial_config.work_minutes, reminders, Clock::now());
            flow.timer.protected = protected;
            app.manage(RuntimeState {
                flow: Mutex::new(flow),
                wake: Default::default(),
                ready: Default::default(),
            });

            if let Some(main_window) = app_handle.get_webview_window("main") {
                apply_app_icon_to_window(&app_handle, &main_window);
                #[cfg(windows)]
                if !system_events::install(&main_window, &app_handle.state::<RuntimeState>().wake) {
                    eprintln!("System session notifications unavailable, using deadline checks");
                }
            }

            #[cfg(desktop)]
            {
                let shortcut_plugin = tauri_plugin_global_shortcut::Builder::new()
                    .with_handler(|app, shortcut, event| {
                        if event.state == ShortcutState::Pressed {
                            let shortcut_state = app.state::<ShortcutRegistrationState>();
                            let current_shortcut = shortcut_state
                                .current_reset_cycle_shortcut
                                .lock()
                                .unwrap()
                                .clone();
                            if current_shortcut == shortcut.to_string() {
                                reset_focus_cycle(app);
                            }
                        }
                    })
                    .build();

                let plugin_loaded = match app_handle.plugin(shortcut_plugin) {
                    Ok(_) => true,
                    Err(error) => {
                        eprintln!("全局热键插件初始化失败，运行时热键能力不可用: {error}");
                        false
                    }
                };
                let shortcut_state = app_handle.state::<ShortcutRegistrationState>();
                *shortcut_state.current_reset_cycle_shortcut.lock().unwrap() =
                    initial_config.reset_cycle_shortcut.clone();

                if plugin_loaded && !cfg!(feature = "diagnostics") && !protected {
                    if let Err(error) = apply_reset_cycle_shortcut_registration(
                        &app_handle,
                        &initial_config.reset_cycle_shortcut,
                    ) {
                        eprintln!(
                            "全局热键 {} 注册失败: {error}",
                            initial_config.reset_cycle_shortcut
                        );
                    }
                }
            }

            if !protected {
                if let Err(error) =
                    sync_autostart_state(&app_handle, initial_config.autostart_enabled)
                {
                    eprintln!("Startup registration failed: {error}");
                }
            }

            tray::install(app, initial_config)?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            #[cfg(feature = "diagnostics")]
            diagnostics::audit_checkpoint,
            #[cfg(feature = "diagnostics")]
            diagnostics::audit_scene,
            #[cfg(feature = "diagnostics")]
            diagnostics::audit_sample,
            get_timer_status,
            set_away,
            set_quiet_hours,
            get_app_config,
            update_app_config,
            get_video_library_snapshot,
            set_next_video_path,
            select_video_source,
            get_autostart_enabled,
            get_runtime_info,
            updates::check_for_updates,
            updates::install_update,
            get_break_media_state,
            apply_break_media_intent_command,
            hide_main_window,
            minimize_main_window,
            toggle_main_fullscreen,
            control_window,
            start_break_now_command,
            close_breaks,
            postpone_break,
            reset_break_cycle,
            update_timer_settings,
            get_random_video,
            get_video_count,
            get_video_list
        ])
        .run(context)
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dnd_defers_breaks_only_when_the_feature_is_enabled_and_system_is_busy() {
        assert!(dnd_should_defer_break(true, true));
        assert!(!dnd_should_defer_break(false, true));
        assert!(!dnd_should_defer_break(true, false));
    }

    #[test]
    fn config_changes_only_schedule_the_required_runtime_side_effects() {
        let previous = AppConfig::default();
        let mut unrelated = previous.clone();
        unrelated.strict_mode = !previous.strict_mode;

        assert_eq!(
            classify_app_config_changes(&previous, &unrelated, false),
            AppConfigChanges::default()
        );

        let mut video_changed = previous.clone();
        video_changed.video_source = "D:\\videos".to_string();
        assert_eq!(
            classify_app_config_changes(&previous, &video_changed, false),
            AppConfigChanges {
                video_queue: true,
                ..AppConfigChanges::default()
            }
        );

        let mut cursor_changed = previous.clone();
        cursor_changed.next_video_path = "D:\\videos\\next.mp4".to_string();
        assert_eq!(
            classify_app_config_changes(&previous, &cursor_changed, false),
            AppConfigChanges::default()
        );

        let mut system_changed = previous.clone();
        system_changed.autostart_enabled = !previous.autostart_enabled;
        system_changed.reset_cycle_shortcut = "Control+Shift+KeyQ".to_string();
        system_changed.work_minutes += 5;
        assert_eq!(
            classify_app_config_changes(&previous, &system_changed, false),
            AppConfigChanges {
                autostart: true,
                shortcut: true,
                timer: true,
                video_queue: false,
            }
        );
    }

    #[test]
    fn disabling_every_video_preserves_a_break_without_reenabling_files() {
        let files = vec!["a.mp4".into(), "b.webm".into()];
        let config = AppConfig {
            disabled_videos: files.clone(),
            ..AppConfig::default()
        };
        assert!(resolve_playable_videos_from(&config, &files).is_empty());
    }

    #[test]
    fn playable_video_resolution_uses_the_configured_order_without_rescanning() {
        let config = AppConfig {
            disabled_videos: vec!["D:\\videos\\b.mp4".to_string()],
            custom_video_order: vec![
                "D:\\videos\\c.mp4".to_string(),
                "D:\\videos\\a.mp4".to_string(),
            ],
            ..Default::default()
        };
        let videos = vec![
            "D:\\videos\\a.mp4".to_string(),
            "D:\\videos\\b.mp4".to_string(),
            "D:\\videos\\c.mp4".to_string(),
        ];

        assert_eq!(
            resolve_playable_videos_from(&config, &videos),
            vec![
                "D:\\videos\\c.mp4".to_string(),
                "D:\\videos\\a.mp4".to_string(),
            ]
        );
    }

    #[test]
    fn startup_check_distinguishes_installs_even_when_the_value_name_is_the_same() {
        let current = r"C:\Program Files\休息\vitality-keeper.exe";
        assert!(startup_target_matches(&format!("\"{current}\" "), current));
        assert!(startup_target_matches(
            &current.to_ascii_uppercase(),
            current
        ));
        assert!(!startup_target_matches(
            r"D:\Old Install\vitality-keeper.exe",
            current
        ));
        assert!(!startup_target_matches(
            &format!("{current} --other"),
            current
        ));
    }
}
