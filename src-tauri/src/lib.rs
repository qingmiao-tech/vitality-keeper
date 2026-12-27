#[cfg(feature = "diagnostics")]
mod diagnostics;
mod library;
mod media_protocol;
mod reminders;
mod settings;
#[cfg(test)]
use library::resolve_playable_videos_from;
use library::VideoLibrarySnapshot;

use reminders::{Clock, FocusTimer, QuietHours, Reminders, Tick, TimerStatus};
use serde::{Deserialize, Serialize};
use settings::{ConfigChange, SettingsFile};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::menu::{Menu, MenuItem, SubmenuBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};
use tauri_plugin_updater::UpdaterExt;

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
        if info.dwTime > 0 && current_tick >= info.dwTime {
            return (current_tick - info.dwTime) as u64 / 1000;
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
fn is_system_presenting() -> bool {
    use windows::Win32::UI::Shell::{
        SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE,
        QUNS_RUNNING_D3D_FULL_SCREEN,
    };

    unsafe {
        SHQueryUserNotificationState()
            .map(|state| {
                state == QUNS_BUSY
                    || state == QUNS_PRESENTATION_MODE
                    || state == QUNS_RUNNING_D3D_FULL_SCREEN
            })
            .unwrap_or(false)
    }
}

#[cfg(not(windows))]
fn is_system_presenting() -> bool {
    false
}

#[cfg(windows)]
fn apply_windows_app_identity() {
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
    // A test binary must never replace the installed startup entry.
    if cfg!(debug_assertions) || app.config().identifier != WINDOWS_APP_USER_MODEL_ID {
        return manager.is_enabled().map_err(|error| error.to_string());
    }
    if enabled {
        manager.enable().map_err(|error| error.to_string())?;
    } else {
        manager.disable().map_err(|error| error.to_string())?;
    }

    manager.is_enabled().map_err(|error| error.to_string())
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

fn tray_timer_label(config: &AppConfig, status: TimerStatus) -> String {
    if status.away_seconds > 0 {
        let minutes = status.away_seconds.div_ceil(60);
        return match config.language.as_str() {
            "en-US" => format!("Away · {minutes} min left"),
            ARABIC_LANGUAGE => format!("خارج المكتب · المتبقي {minutes} د"),
            _ => format!("外出中 · 剩余 {minutes} 分钟"),
        };
    }
    if status.quiet_active {
        let end = status.quiet_end();
        return match config.language.as_str() {
            "en-US" => format!("Quiet hours until {end}"),
            ARABIC_LANGUAGE => format!("عدم الإزعاج حتى {end}"),
            _ => format!("免打扰至 {end}"),
        };
    }
    let mins = status.remaining / 60;
    let secs = status.remaining % 60;
    if is_english(config) {
        format!("⏱ Next break: {:02}:{:02}", mins, secs)
    } else if is_arabic(config) {
        format!("⏱ الاستراحة التالية خلال: {:02}:{:02}", mins, secs)
    } else {
        format!("⏱ 距离休息: {:02}:{:02}", mins, secs)
    }
}

fn tray_away_label(config: &AppConfig, hours: Option<u8>) -> String {
    match (config.language.as_str(), hours) {
        ("en-US", None) => "Away".into(),
        ("en-US", Some(0)) => "End Away Mode".into(),
        ("en-US", Some(1)) => "1 hour".into(),
        ("en-US", Some(n)) => format!("{n} hours"),
        (ARABIC_LANGUAGE, None) => "خارج المكتب".into(),
        (ARABIC_LANGUAGE, Some(0)) => "إنهاء وضع المغادرة".into(),
        (ARABIC_LANGUAGE, Some(1)) => "ساعة واحدة".into(),
        (ARABIC_LANGUAGE, Some(2)) => "ساعتان".into(),
        (ARABIC_LANGUAGE, Some(n)) => format!("{n} ساعات"),
        (_, None) => "临时外出".into(),
        (_, Some(0)) => "结束外出".into(),
        (_, Some(n)) => format!("{n} 小时"),
    }
}

fn tray_show_label(config: &AppConfig) -> &'static str {
    if is_english(config) {
        "Dashboard"
    } else if is_arabic(config) {
        "لوحة التحكم"
    } else {
        "控制中心"
    }
}

fn tray_start_break_label(config: &AppConfig) -> &'static str {
    if is_english(config) {
        "Start Break"
    } else if is_arabic(config) {
        "ابدأ الاستراحة الآن"
    } else {
        "开始筑基休息"
    }
}

fn tray_skip_break_label(config: &AppConfig) -> &'static str {
    if is_english(config) {
        "Skip Current Break"
    } else if is_arabic(config) {
        "تخطي هذه الاستراحة"
    } else {
        "跳过本次休息"
    }
}

fn tray_postpone_menu_label(config: &AppConfig, active: bool, remaining_times: u8) -> String {
    if !active {
        if is_english(config) {
            "Postpone Break".to_string()
        } else if is_arabic(config) {
            "تأجيل الاستراحة".to_string()
        } else {
            "推迟休息".to_string()
        }
    } else if remaining_times > 0 {
        if is_english(config) {
            format!("Postpone Break ({} left)", remaining_times)
        } else if is_arabic(config) {
            format!("تأجيل الاستراحة (متبقي {} مرات)", remaining_times)
        } else {
            format!("推迟休息 (剩余 {} 次)", remaining_times)
        }
    } else if is_english(config) {
        format!("Postpone Break (limit {})", MAX_POSTPONES_PER_FLOW)
    } else if is_arabic(config) {
        format!(
            "تأجيل الاستراحة (الحد الأقصى {} مرات)",
            MAX_POSTPONES_PER_FLOW
        )
    } else {
        format!("推迟休息 (上限 {} 次)", MAX_POSTPONES_PER_FLOW)
    }
}

fn tray_postpone_option_label(config: &AppConfig, minutes: u64) -> String {
    if is_english(config) {
        format!("{} min", minutes)
    } else if is_arabic(config) {
        format!("تأجيل {} دقائق", minutes)
    } else {
        format!("{} 分钟", minutes)
    }
}

fn postpone_limit_reached_message(config: &AppConfig) -> String {
    if is_english(config) {
        format!(
            "This break flow can be postponed at most {} times.",
            MAX_POSTPONES_PER_FLOW
        )
    } else if is_arabic(config) {
        format!(
            "يمكن تأجيل جولة الاستراحة نفسها بحد أقصى {} مرات.",
            MAX_POSTPONES_PER_FLOW
        )
    } else {
        format!("同一轮休息流程最多只能推迟 {} 次。", MAX_POSTPONES_PER_FLOW)
    }
}

fn no_pending_break_message(config: &AppConfig) -> String {
    if is_english(config) {
        "There is no active break flow to postpone.".to_string()
    } else if is_arabic(config) {
        "لا توجد استراحة نشطة يمكن تأجيلها حالياً.".to_string()
    } else {
        "当前没有可推迟的休息流程。".to_string()
    }
}

fn tray_quit_label(config: &AppConfig) -> &'static str {
    if is_english(config) {
        "Quit"
    } else if is_arabic(config) {
        "إنهاء"
    } else {
        "退出"
    }
}

struct TimerState(Mutex<FocusTimer>);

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

fn emit_dashboard_timer_tick(app: &tauri::AppHandle, status: TimerStatus) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let visible = window.is_visible().unwrap_or(false);
    let minimized = window.is_minimized().unwrap_or(false);
    if visible && !minimized {
        let _ = window.emit("timer-tick", status);
    }
}

struct ShortcutRegistrationState {
    reset_cycle_registered: Mutex<bool>,
    current_reset_cycle_shortcut: Mutex<String>,
}

#[derive(Clone, Copy, Debug)]
struct BreakFlowSession {
    active: bool,
    postpone_count: u8,
}

impl Default for BreakFlowSession {
    fn default() -> Self {
        Self {
            active: true,
            postpone_count: 0,
        }
    }
}

struct BreakFlowState {
    current: Mutex<BreakFlowSession>,
}

struct BreakWindowLaunchState {
    launching: Mutex<bool>,
}

fn begin_break_window_launch(state: &BreakWindowLaunchState) -> bool {
    let mut launching = state.launching.lock().unwrap();
    if *launching {
        return false;
    }
    *launching = true;
    true
}

fn finish_break_window_launch(state: &BreakWindowLaunchState) {
    *state.launching.lock().unwrap() = false;
}

fn is_break_window_launching(app: &tauri::AppHandle) -> bool {
    *app.state::<BreakWindowLaunchState>()
        .launching
        .lock()
        .unwrap()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct BreakMediaState {
    video_path: String,
    muted: bool,
    paused: bool,
    fullscreen: bool,
    fullscreen_fit_mode: String,
    current_time: f64,
    break_strategy: String,
    break_duration_seconds: f64,
    session_started_at_ms: u64,
    updated_at_ms: u64,
    revision: u64,
}

impl Default for BreakMediaState {
    fn default() -> Self {
        Self {
            video_path: String::new(),
            muted: false,
            paused: false,
            fullscreen: true,
            fullscreen_fit_mode: "cover".to_string(),
            current_time: 0.0,
            break_strategy: "video".to_string(),
            break_duration_seconds: 0.0,
            session_started_at_ms: 0,
            updated_at_ms: 0,
            revision: 0,
        }
    }
}

impl BreakMediaState {
    fn normalized(mut self) -> Self {
        self.video_path = self.video_path.trim().to_string();
        self.current_time = if self.current_time.is_finite() {
            self.current_time.max(0.0)
        } else {
            0.0
        };
        self.fullscreen_fit_mode = if self.fullscreen_fit_mode == "contain" {
            "contain".to_string()
        } else {
            "cover".to_string()
        };
        self.break_strategy = if self.break_strategy == "fixed" {
            "fixed".to_string()
        } else {
            "video".to_string()
        };
        self.break_duration_seconds = if self.break_duration_seconds.is_finite() {
            self.break_duration_seconds.max(0.0)
        } else {
            0.0
        };
        if self.updated_at_ms == 0 {
            self.updated_at_ms = current_unix_ms();
        }
        self
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BreakMediaIntentRequest {
    session_started_at_ms: u64,
    action: BreakMediaAction,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum BreakMediaAction {
    ToggleMuted,
    SetMuted { muted: bool },
    TogglePaused { current_time: f64 },
    ToggleFullscreen,
    ReportProgress { current_time: f64 },
    ReportDuration { duration: f64 },
    ReportEnded { current_time: f64 },
    ReportLoadFailure { fallback_duration_seconds: f64 },
}

fn apply_break_media_intent(
    state: &mut BreakMediaState,
    request: BreakMediaIntentRequest,
    updated_at_ms: u64,
) -> bool {
    if state.session_started_at_ms == 0
        || state.session_started_at_ms != request.session_started_at_ms
    {
        return false;
    }

    match request.action {
        BreakMediaAction::ToggleMuted => {
            state.muted = !state.muted;
        }
        BreakMediaAction::SetMuted { muted } => {
            if state.muted == muted {
                return false;
            }
            state.muted = muted;
        }
        BreakMediaAction::TogglePaused { current_time } => {
            state.paused = !state.paused;
            if current_time.is_finite() {
                state.current_time = current_time.max(0.0);
            }
        }
        BreakMediaAction::ToggleFullscreen => {
            state.fullscreen = !state.fullscreen;
        }
        BreakMediaAction::ReportProgress { current_time } => {
            if state.paused
                || !current_time.is_finite()
                || current_time + 0.25 < state.current_time
                || (current_time - state.current_time).abs() < 0.05
            {
                return false;
            }
            state.current_time = current_time.max(0.0);
        }
        BreakMediaAction::ReportDuration { duration } => {
            if state.break_strategy != "video"
                || !duration.is_finite()
                || duration <= 0.0
                || (duration - state.break_duration_seconds).abs() < 0.05
            {
                return false;
            }
            state.break_duration_seconds = duration;
        }
        BreakMediaAction::ReportEnded { current_time } => {
            state.paused = true;
            if current_time.is_finite() {
                state.current_time = current_time.max(state.current_time);
            }
        }
        BreakMediaAction::ReportLoadFailure {
            fallback_duration_seconds,
        } => {
            if state.video_path.is_empty() && state.break_strategy == "fixed" {
                return false;
            }
            state.video_path.clear();
            state.paused = false;
            state.current_time = 0.0;
            state.break_strategy = "fixed".to_string();
            state.break_duration_seconds = if fallback_duration_seconds.is_finite() {
                fallback_duration_seconds.max(1.0)
            } else {
                1.0
            };
        }
    }

    state.revision = state.revision.saturating_add(1);
    state.updated_at_ms = updated_at_ms;
    true
}

struct BreakMediaStateStore {
    current: Mutex<BreakMediaState>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RuntimeInfo {
    version: String,
    dnd_supported: bool,
    idle_supported: bool,
    settings_protected: bool,
    reset_cycle_shortcut_registered: bool,
    reset_cycle_shortcut: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct UpdateCheckResult {
    available: bool,
    version: String,
    current_version: String,
    notes: String,
    published_at: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct UpdateInstallResult {
    version: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct UpdateProgressPayload {
    stage: String,
    version: String,
    percent: Option<f64>,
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

fn resolve_window_by_label(
    app: &tauri::AppHandle,
    label: Option<String>,
) -> Result<tauri::WebviewWindow, String> {
    let resolved_label = resolve_window_label(label);
    app.get_webview_window(&resolved_label)
        .ok_or_else(|| format!("未找到窗口: {}", resolved_label))
}

fn get_break_flow_session(app: &tauri::AppHandle) -> BreakFlowSession {
    let state = app.state::<BreakFlowState>();
    let session = *state.current.lock().unwrap();
    session
}

fn ensure_break_flow_active(app: &tauri::AppHandle) -> BreakFlowSession {
    let state = app.state::<BreakFlowState>();
    let mut session = state.current.lock().unwrap();
    if !session.active {
        *session = BreakFlowSession {
            active: true,
            postpone_count: 0,
        };
    }
    *session
}

fn reset_break_flow_state(app: &tauri::AppHandle) {
    let state = app.state::<BreakFlowState>();
    *state.current.lock().unwrap() = BreakFlowSession::default();
}

fn close_break_windows(app: &tauri::AppHandle) {
    for (label, window) in app.webview_windows() {
        if label.starts_with("break_window_") {
            let _ = window.close();
        }
    }
}

fn is_break_window_showing(app: &tauri::AppHandle) -> bool {
    app.webview_windows()
        .keys()
        .any(|label| label.starts_with("break_window_"))
}

fn clear_break_media_state(app: &tauri::AppHandle) {
    let break_state = app.state::<BreakMediaStateStore>();
    *break_state.current.lock().unwrap() = BreakMediaState::default();
}

fn show_break_windows(
    app: &tauri::AppHandle,
    expected_session_started_at_ms: u64,
    automatic: bool,
) -> Result<usize, String> {
    let config = app
        .state::<AppConfigState>()
        .current
        .lock()
        .unwrap()
        .clone();
    let monitors = match app.available_monitors() {
        Ok(monitors) if !monitors.is_empty() => monitors,
        Ok(_) => return Err("未检测到可用显示器，无法打开休息窗口。".to_string()),
        Err(error) => return Err(format!("获取显示器列表失败：{error}")),
    };

    let mut primary_window: Option<tauri::WebviewWindow> = None;
    let mut shown_window_count = 0;

    for (index, monitor) in monitors.iter().enumerate() {
        let label = format!("break_window_{}", index);
        let window = if let Some(window) = app.get_webview_window(&label) {
            window
        } else {
            let position = monitor.position();
            let size = monitor.size();
            let builder =
                WebviewWindowBuilder::new(app, label.clone(), WebviewUrl::App("break.html".into()))
                    .title(break_window_title(&config))
                    .decorations(false)
                    .shadow(false)
                    .always_on_top(true)
                    .skip_taskbar(true)
                    .resizable(false)
                    .visible(false)
                    .focused(false);

            #[cfg(not(target_os = "macos"))]
            let builder = builder.transparent(true);

            let window = match builder.build() {
                Ok(window) => window,
                Err(error) => {
                    eprintln!("创建休息窗口 {label} 失败：{error}");
                    continue;
                }
            };

            apply_app_icon_to_window(app, &window);
            let _ = window.set_position(PhysicalPosition::new(position.x, position.y));
            let _ = window.set_size(PhysicalSize::new(size.width, size.height));
            let _ = window.set_shadow(false);
            window
        };

        let active_session_started_at_ms = app
            .state::<BreakMediaStateStore>()
            .current
            .lock()
            .unwrap()
            .session_started_at_ms;
        if active_session_started_at_ms != expected_session_started_at_ms {
            let _ = window.close();
            continue;
        }

        // Creating the first WebView may take us across a quiet-hours boundary.
        if automatic && shown_window_count == 0 && timer_status(app).paused() {
            let _ = window.close();
            return Ok(0);
        }

        if let Err(error) = window.show() {
            eprintln!("显示休息窗口 {label} 失败：{error}");
            continue;
        }
        shown_window_count += 1;
        if index == 0 {
            primary_window = Some(window);
        }
    }

    if let Some(window) = primary_window {
        let _ = window.set_focus();
    }

    if shown_window_count == 0 {
        Err("休息窗口创建失败，请稍后重试。".to_string())
    } else {
        Ok(shown_window_count)
    }
}

fn begin_break_session(
    app: &tauri::AppHandle,
    config: AppConfig,
    automatic: bool,
) -> Result<(), String> {
    let launch_state = app.state::<BreakWindowLaunchState>();
    if !begin_break_window_launch(&launch_state) {
        return Ok(());
    }

    let result = (|| {
        let mut next_config = config.clone();
        let break_media_state = create_break_media_state(&mut next_config);
        if automatic && (timer_status(app).paused() || is_break_window_showing(app)) {
            return Ok(());
        }
        ensure_break_flow_active(app);
        let break_media_state = replace_break_media_state(app, break_media_state)?;
        if show_break_windows(app, break_media_state.session_started_at_ms, automatic)? == 0 {
            clear_break_media_state(app);
            return Ok(());
        }
        if config.next_video_path != next_config.next_video_path {
            let result = commit_change(
                app,
                ConfigChange::Advance {
                    expected: config.queue_revision,
                    path: next_config.next_video_path,
                },
            );
            if let Err(error) = result {
                if error != "media.staleQueue" {
                    let _ = app.emit_to("main", "runtime-warning", error);
                }
            }
        }
        app.emit("break-media-state-changed", break_media_state)
            .map_err(|error| error.to_string())?;
        Ok(())
    })();

    finish_break_window_launch(&launch_state);
    if result.is_err() {
        clear_break_media_state(app);
        close_break_windows(app);
    }
    result
}

fn start_break_now(app: &tauri::AppHandle) -> Result<(), String> {
    if is_break_window_launching(app) {
        return Ok(());
    }

    if is_break_window_showing(app) {
        let break_state = app.state::<BreakMediaStateStore>();
        let media_state = break_state.current.lock().unwrap().clone();
        if media_state.session_started_at_ms == 0 {
            close_break_windows(app);
        } else {
            show_break_windows(app, media_state.session_started_at_ms, false)?;
            let _ = app.emit("break-media-state-changed", media_state);
            return Ok(());
        }
    }

    let config = app
        .state::<AppConfigState>()
        .current
        .lock()
        .unwrap()
        .clone();
    begin_break_session(app, (*config).clone(), false)?;
    reset_work_timer(app);
    Ok(())
}

#[tauri::command]
async fn start_break_now_command(app: tauri::AppHandle) -> Result<(), String> {
    start_break_now(&app)
}

fn reset_work_timer(app: &tauri::AppHandle) {
    let state = app.state::<TimerState>();
    let mut timer = state.0.lock().unwrap();
    timer.remaining = timer.work_duration;
    let status = timer.status(Clock::now());
    drop(timer);
    emit_dashboard_timer_tick(app, status);
}

fn finalize_break_flow(app: &tauri::AppHandle) {
    reset_work_timer(app);
    clear_break_media_state(app);
    reset_break_flow_state(app);
    close_break_windows(app);
}

fn reset_focus_cycle(app: &tauri::AppHandle) {
    finalize_break_flow(app);
    let _ = app.emit("focus-cycle-reset", timer_status(app).remaining);
}

fn postpone_current_break(app: &tauri::AppHandle, delay_seconds: u64) -> Result<(), String> {
    let config = app
        .state::<AppConfigState>()
        .current
        .lock()
        .unwrap()
        .clone();
    let break_flow_state = app.state::<BreakFlowState>();
    let mut session = break_flow_state.current.lock().unwrap();

    if !session.active {
        return Err(no_pending_break_message(&config));
    }

    if session.postpone_count >= MAX_POSTPONES_PER_FLOW {
        return Err(postpone_limit_reached_message(&config));
    }

    session.postpone_count += 1;
    drop(session);

    let timer_state = app.state::<TimerState>();
    timer_state.0.lock().unwrap().remaining = delay_seconds;

    clear_break_media_state(app);
    close_break_windows(app);

    Ok(())
}

fn sync_timer_state(app: &tauri::AppHandle, config: &AppConfig, reset_to_work_duration: bool) {
    let timer_state = app.state::<TimerState>();
    let mut timer = timer_state.0.lock().unwrap();
    timer.work_duration = config.work_minutes * 60;
    if reset_to_work_duration || timer.remaining > timer.work_duration {
        timer.remaining = timer.work_duration;
    }
}

fn normalize_reset_cycle_shortcut(value: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err("请至少录入一个主键。".to_string());
    }

    let shortcut: Shortcut = trimmed
        .parse()
        .map_err(|error| format!("无效的快捷键组合：{error}"))?;
    let normalized = shortcut.to_string();

    if shortcut.mods.is_empty() {
        return Err("请至少包含一个修饰键，例如 Ctrl、Alt、Shift 或 Win。".to_string());
    }

    Ok(normalized)
}

fn apply_reset_cycle_shortcut_registration(
    app: &tauri::AppHandle,
    next_shortcut: &str,
) -> Result<bool, String> {
    let normalized = normalize_reset_cycle_shortcut(next_shortcut)?;
    if app
        .try_state::<tauri_plugin_global_shortcut::GlobalShortcut<tauri::Wry>>()
        .is_none()
    {
        return Err("system.shortcutUnavailable".into());
    }
    let shortcut_state = app.state::<ShortcutRegistrationState>();
    let previous_shortcut = shortcut_state
        .current_reset_cycle_shortcut
        .lock()
        .unwrap()
        .clone();
    let was_registered = *shortcut_state.reset_cycle_registered.lock().unwrap();

    if was_registered && previous_shortcut == normalized {
        return Ok(true);
    }

    if was_registered && !previous_shortcut.is_empty() {
        app.global_shortcut()
            .unregister(previous_shortcut.as_str())
            .map_err(|error| format!("注销旧快捷键失败：{error}"))?;
    }

    match app.global_shortcut().register(normalized.as_str()) {
        Ok(_) => {
            *shortcut_state.reset_cycle_registered.lock().unwrap() = true;
            *shortcut_state.current_reset_cycle_shortcut.lock().unwrap() = normalized;
            Ok(true)
        }
        Err(error) => {
            if was_registered && !previous_shortcut.is_empty() {
                let rollback_result = app.global_shortcut().register(previous_shortcut.as_str());
                let rollback_registered = rollback_result.is_ok();
                *shortcut_state.reset_cycle_registered.lock().unwrap() = rollback_registered;
                if rollback_registered {
                    *shortcut_state.current_reset_cycle_shortcut.lock().unwrap() =
                        previous_shortcut.clone();
                } else {
                    *shortcut_state.current_reset_cycle_shortcut.lock().unwrap() = String::new();
                }

                if let Err(rollback_error) = rollback_result {
                    return Err(format!(
                        "新快捷键注册失败：{error}；回滚旧快捷键也失败：{rollback_error}"
                    ));
                }
            } else {
                *shortcut_state.reset_cycle_registered.lock().unwrap() = false;
                *shortcut_state.current_reset_cycle_shortcut.lock().unwrap() = String::new();
            }

            Err(format!(
                "新快捷键注册失败，可能已被系统或其他软件占用：{error}"
            ))
        }
    }
}

fn commit_change(app: &tauri::AppHandle, change: ConfigChange) -> Result<AppConfig, String> {
    let state = app.state::<AppConfigState>();
    let writer = state.writer.lock().map_err(|_| "settings.writeFailed")?;
    if state.file.protected() {
        return Err("settings.protected".into());
    }
    let previous = state.snapshot();
    let next = change.apply(&previous)?;
    if next == *previous {
        return Ok(next);
    }
    let changes = classify_app_config_changes(&previous, &next, false);
    let reminders = app.state::<TimerState>().0.lock().unwrap().reminders;
    let old_startup = if changes.autostart {
        Some(read_autostart(app)?)
    } else {
        None
    };
    let old_shortcut_registered = *app
        .state::<ShortcutRegistrationState>()
        .reset_cycle_registered
        .lock()
        .unwrap();
    let mut shortcut_applied = false;
    let result = (|| {
        if changes.shortcut {
            apply_reset_cycle_shortcut_registration(app, &next.reset_cycle_shortcut)?;
            shortcut_applied = true;
        }
        if changes.autostart
            && sync_autostart_state(app, next.autostart_enabled)? != next.autostart_enabled
        {
            return Err("settings.startupFailed".to_string());
        }
        state.file.save(&next, reminders)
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
                *registration.reset_cycle_registered.lock().unwrap() = !removed;
                if removed {
                    *registration.current_reset_cycle_shortcut.lock().unwrap() =
                        previous.reset_cycle_shortcut.clone();
                }
                restored &= removed;
            }
        }
        return Err(if restored {
            reason
        } else {
            "settings.rollbackFailed".into()
        });
    }
    if changes.timer {
        sync_timer_state(app, &next, false);
    }
    *state.current.lock().unwrap() = std::sync::Arc::new(next.clone());
    drop(writer);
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

fn select_break_video(config: &mut AppConfig) -> String {
    let snapshot = VideoLibrarySnapshot::scan(config);
    config.next_video_path = snapshot.successor();
    snapshot.next_video_path
}

fn build_break_media_state(
    config: &AppConfig,
    video_path: String,
    session_started_at_ms: u64,
) -> BreakMediaState {
    let break_strategy = if config.break_strategy == "fixed" || video_path.is_empty() {
        "fixed"
    } else {
        "video"
    };

    BreakMediaState {
        video_path,
        fullscreen: config.fullscreen,
        fullscreen_fit_mode: config.fullscreen_fit_mode.clone(),
        break_strategy: break_strategy.to_string(),
        break_duration_seconds: if break_strategy == "fixed" {
            (config.break_minutes * 60) as f64
        } else {
            0.0
        },
        session_started_at_ms,
        updated_at_ms: session_started_at_ms,
        revision: 1,
        ..BreakMediaState::default()
    }
}

fn create_break_media_state(config: &mut AppConfig) -> BreakMediaState {
    let video_path = select_break_video(config);
    build_break_media_state(config, video_path, current_unix_ms())
}

fn replace_break_media_state(
    app: &tauri::AppHandle,
    state: BreakMediaState,
) -> Result<BreakMediaState, String> {
    let normalized = state.normalized();
    let state_store = app.state::<BreakMediaStateStore>();
    *state_store.current.lock().unwrap() = normalized.clone();
    app.emit("break-media-state-changed", normalized.clone())
        .map_err(|error| error.to_string())?;
    Ok(normalized)
}

#[tauri::command]
fn apply_break_media_intent_command(
    app: tauri::AppHandle,
    request: BreakMediaIntentRequest,
) -> Result<BreakMediaState, String> {
    let state_store = app.state::<BreakMediaStateStore>();
    let mut state = state_store.current.lock().unwrap();
    let changed = apply_break_media_intent(&mut state, request, current_unix_ms());
    let snapshot = state.clone();
    drop(state);

    if changed {
        app.emit("break-media-state-changed", snapshot.clone())
            .map_err(|error| error.to_string())?;
    }

    Ok(snapshot)
}

fn timer_status(app: &tauri::AppHandle) -> TimerStatus {
    app.state::<TimerState>()
        .0
        .lock()
        .unwrap()
        .status(Clock::now())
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
    let state = app.state::<TimerState>();
    let mut next = state.0.lock().unwrap().reminders;
    change(&mut next, Clock::now())?;
    config.file.save(&config.snapshot(), next)?;
    let status = {
        let mut timer = state.0.lock().unwrap();
        let now = Clock::now();
        timer.apply_reminders(next, now);
        timer.status(now)
    };
    drop(writer);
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
fn get_app_config(state: tauri::State<AppConfigState>) -> AppConfig {
    (*state.snapshot()).clone()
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

#[tauri::command]
async fn get_video_library_snapshot(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
) -> Result<VideoLibrarySnapshot, String> {
    main_only(&window)?;
    let config = app.state::<AppConfigState>().snapshot();
    blocking(move || Ok(VideoLibrarySnapshot::scan(&config))).await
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

fn read_autostart(app: &tauri::AppHandle) -> Result<bool, String> {
    use tauri_plugin_autostart::ManagerExt;
    app.autolaunch()
        .is_enabled()
        .map_err(|_| "settings.startupFailed".into())
}

#[tauri::command]
fn get_autostart_enabled(app: tauri::AppHandle) -> Result<bool, String> {
    read_autostart(&app)
}

#[tauri::command]
fn get_runtime_info(app: tauri::AppHandle) -> RuntimeInfo {
    let shortcut_state = app.state::<ShortcutRegistrationState>();
    let reset_cycle_shortcut_registered = *shortcut_state.reset_cycle_registered.lock().unwrap();
    let reset_cycle_shortcut = shortcut_state
        .current_reset_cycle_shortcut
        .lock()
        .unwrap()
        .clone();
    RuntimeInfo {
        version: app.package_info().version.to_string(),
        dnd_supported: cfg!(windows),
        idle_supported: cfg!(windows),
        settings_protected: app.state::<AppConfigState>().file.protected(),
        reset_cycle_shortcut_registered,
        reset_cycle_shortcut,
    }
}

#[tauri::command]
async fn check_for_updates(app: tauri::AppHandle) -> Result<UpdateCheckResult, String> {
    let current_version = app.package_info().version.to_string();
    let update = app
        .updater()
        .map_err(|error| error.to_string())?
        .check()
        .await
        .map_err(|error| error.to_string())?;

    if let Some(update) = update {
        return Ok(UpdateCheckResult {
            available: true,
            version: update.version.clone(),
            current_version: update.current_version.clone(),
            notes: update.body.clone().unwrap_or_default(),
            published_at: update
                .date
                .map(|value| value.to_string())
                .unwrap_or_default(),
        });
    }

    Ok(UpdateCheckResult {
        available: false,
        version: current_version.clone(),
        current_version,
        notes: String::new(),
        published_at: String::new(),
    })
}

#[tauri::command]
async fn install_update(app: tauri::AppHandle) -> Result<UpdateInstallResult, String> {
    let Some(update) = app
        .updater()
        .map_err(|error| error.to_string())?
        .check()
        .await
        .map_err(|error| error.to_string())?
    else {
        return Err("当前没有可安装的新版本。".to_string());
    };

    let version = update.version.clone();
    let progress_app = app.clone();
    let progress_version = version.clone();
    let finished_app = app.clone();
    let finished_version = version.clone();
    let mut downloaded = 0_u64;

    update
        .download_and_install(
            move |chunk_length, content_length| {
                downloaded = downloaded.saturating_add(chunk_length as u64);
                let percent = content_length.and_then(|total| {
                    if total == 0 {
                        None
                    } else {
                        Some((downloaded as f64 / total as f64) * 100.0)
                    }
                });

                let _ = progress_app.emit(
                    "update-download-progress",
                    UpdateProgressPayload {
                        stage: "downloading".to_string(),
                        version: progress_version.clone(),
                        percent,
                    },
                );
            },
            move || {
                let _ = finished_app.emit(
                    "update-download-progress",
                    UpdateProgressPayload {
                        stage: "installing".to_string(),
                        version: finished_version.clone(),
                        percent: Some(100.0),
                    },
                );
            },
        )
        .await
        .map_err(|error| error.to_string())?;

    Ok(UpdateInstallResult { version })
}

#[tauri::command]
fn get_break_media_state(state: tauri::State<BreakMediaStateStore>) -> BreakMediaState {
    state.current.lock().unwrap().clone()
}

#[tauri::command]
fn hide_main_window(app: tauri::AppHandle) -> Result<(), String> {
    let window = resolve_window_by_label(&app, Some("main".to_string()))?;
    window.hide().map_err(|error| error.to_string())
}

#[tauri::command]
fn minimize_main_window(app: tauri::AppHandle) -> Result<(), String> {
    let window = resolve_window_by_label(&app, Some("main".to_string()))?;
    window.minimize().map_err(|error| error.to_string())
}

#[tauri::command]
fn toggle_main_fullscreen(app: tauri::AppHandle) -> Result<bool, String> {
    let window = resolve_window_by_label(&app, Some("main".to_string()))?;
    let next_fullscreen = !window.is_fullscreen().map_err(|error| error.to_string())?;
    window
        .set_fullscreen(next_fullscreen)
        .map_err(|error| error.to_string())?;
    Ok(next_fullscreen)
}

#[tauri::command]
fn control_window(
    app: tauri::AppHandle,
    action: String,
    label: Option<String>,
) -> Result<Option<bool>, String> {
    let window = resolve_window_by_label(&app, label)?;

    match action.as_str() {
        "hide" => {
            window.hide().map_err(|error| error.to_string())?;
            Ok(None)
        }
        "minimize" => {
            window.minimize().map_err(|error| error.to_string())?;
            Ok(None)
        }
        "toggle-fullscreen" => {
            let next_fullscreen = !window.is_fullscreen().map_err(|error| error.to_string())?;
            window
                .set_fullscreen(next_fullscreen)
                .map_err(|error| error.to_string())?;
            Ok(Some(next_fullscreen))
        }
        _ => Err(format!("不支持的窗口操作: {}", action)),
    }
}

#[tauri::command]
fn close_breaks(app: tauri::AppHandle) {
    finalize_break_flow(&app);
}

#[tauri::command]
fn postpone_break(app: tauri::AppHandle, delay_seconds: Option<u64>) -> Result<(), String> {
    postpone_current_break(&app, delay_seconds.unwrap_or(DEFAULT_POSTPONE_SECONDS))
}

#[tauri::command]
fn reset_break_cycle(app: tauri::AppHandle) {
    reset_focus_cycle(&app);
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

    let builder = tauri::Builder::default();
    #[cfg(feature = "diagnostics")]
    let builder = diagnostics::install(builder);
    builder
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            apply_windows_app_identity();
            if let Some(window) = app.get_webview_window("main") {
                apply_app_icon_to_window(app, &window);
                let _ = window.show();
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .register_asynchronous_uri_scheme_protocol("vkmedia", |context, request, responder| {
            let app = context.app_handle().clone();
            let caller = context.webview_label().to_owned();
            tauri::async_runtime::spawn_blocking(move || {
                let grant = if caller == "main" {
                    app.state::<AppConfigState>()
                        .snapshot()
                        .video_source
                        .clone()
                } else if caller.starts_with("break_window_") {
                    app.state::<BreakMediaStateStore>()
                        .current
                        .lock()
                        .unwrap()
                        .video_path
                        .clone()
                } else {
                    String::new()
                };
                responder.respond(media_protocol::serve(
                    &request,
                    std::path::Path::new(&grant),
                ));
            });
        })
        .plugin(tauri_plugin_dialog::init())
        .manage(ShortcutRegistrationState {
            reset_cycle_registered: Mutex::new(false),
            current_reset_cycle_shortcut: Mutex::new(DEFAULT_RESET_CYCLE_SHORTCUT.to_string()),
        })
        .manage(BreakFlowState {
            current: Mutex::new(BreakFlowSession::default()),
        })
        .manage(BreakMediaStateStore {
            current: Mutex::new(BreakMediaState::default()),
        })
        .manage(BreakWindowLaunchState {
            launching: Mutex::new(false),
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
            app.manage(TimerState(Mutex::new(FocusTimer::new(
                initial_config.work_minutes,
                reminders,
                Clock::now(),
            ))));
            let initial_status = timer_status(&app_handle);

            if let Some(main_window) = app_handle.get_webview_window("main") {
                apply_app_icon_to_window(&app_handle, &main_window);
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
                *shortcut_state.reset_cycle_registered.lock().unwrap() = false;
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

            use tauri::menu::PredefinedMenuItem;

            let quit_i = MenuItem::with_id(
                app,
                "quit",
                tray_quit_label(&initial_config),
                true,
                None::<&str>,
            )?;
            let show_i = MenuItem::with_id(
                app,
                "show",
                tray_show_label(&initial_config),
                true,
                None::<&str>,
            )?;
            let timer_i = MenuItem::with_id(
                app,
                "timer_info",
                tray_timer_label(&initial_config, initial_status),
                false,
                None::<&str>,
            )?;
            let start_break_i = MenuItem::with_id(
                app,
                "start_break",
                tray_start_break_label(&initial_config),
                true,
                None::<&str>,
            )?;
            let skip_break_i = MenuItem::with_id(
                app,
                "skip_break",
                tray_skip_break_label(&initial_config),
                true,
                None::<&str>,
            )?;
            let postpone_3_i = MenuItem::with_id(
                app,
                "postpone_3",
                tray_postpone_option_label(&initial_config, 3),
                true,
                None::<&str>,
            )?;
            let postpone_5_i = MenuItem::with_id(
                app,
                "postpone_5",
                tray_postpone_option_label(&initial_config, 5),
                true,
                None::<&str>,
            )?;
            let postpone_10_i = MenuItem::with_id(
                app,
                "postpone_10",
                tray_postpone_option_label(&initial_config, 10),
                true,
                None::<&str>,
            )?;
            let postpone_menu = SubmenuBuilder::with_id(
                app,
                "postpone_menu",
                tray_postpone_menu_label(&initial_config, true, MAX_POSTPONES_PER_FLOW),
            )
            .items(&[&postpone_3_i, &postpone_5_i, &postpone_10_i])
            .enabled(true)
            .build()?;
            let mut away_menu =
                SubmenuBuilder::with_id(app, "away_menu", tray_away_label(&initial_config, None));
            let mut away_items = Vec::new();
            for hours in [1, 2, 3, 4, 8, 0] {
                let item = MenuItem::with_id(
                    app,
                    format!("away_{hours}"),
                    tray_away_label(&initial_config, Some(hours)),
                    hours != 0 || initial_status.away_seconds > 0,
                    None::<&str>,
                )?;
                away_menu = away_menu.item(&item);
                away_items.push((hours, item));
            }
            let away_menu = away_menu.build()?;
            let sep1 = PredefinedMenuItem::separator(app)?;
            let sep2 = PredefinedMenuItem::separator(app)?;
            let sep3 = PredefinedMenuItem::separator(app)?;

            let menu = Menu::with_items(
                app,
                &[
                    &timer_i,
                    &sep1,
                    &show_i,
                    &sep2,
                    &start_break_i,
                    &away_menu,
                    &skip_break_i,
                    &postpone_menu,
                    &sep3,
                    &quit_i,
                ],
            )?;

            let _tray = TrayIconBuilder::new()
                .icon(app.default_window_icon().unwrap().clone())
                .menu(&menu)
                .tooltip(app_display_name(&initial_config))
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "quit" => {
                        std::process::exit(0);
                    }
                    "show" => {
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.show();
                            let _ = window.set_focus();
                        }
                    }
                    "start_break" => {
                        let app = app.clone();
                        tauri::async_runtime::spawn(async move {
                            if let Err(error) = start_break_now(&app) {
                                eprintln!("立即开始休息失败：{error}");
                            }
                        });
                    }
                    "skip_break" => {
                        finalize_break_flow(app);
                    }
                    id if id.starts_with("away_") => {
                        if let Ok(hours) = id[5..].parse() {
                            let app = app.clone();
                            tauri::async_runtime::spawn_blocking(move || {
                                if let Err(error) = change_reminders(&app, |settings, now| {
                                    settings.set_away(hours, now)
                                }) {
                                    let _ = app.emit_to("main", "runtime-warning", error);
                                }
                            });
                        }
                    }
                    "postpone_3" => {
                        let _ = postpone_current_break(app, 3 * 60);
                    }
                    "postpone_5" => {
                        let _ = postpone_current_break(app, 5 * 60);
                    }
                    "postpone_10" => {
                        let _ = postpone_current_break(app, 10 * 60);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| match event {
                    TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } => {
                        let app = tray.app_handle();
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.show();
                            let _ = window.set_focus();
                        }
                    }
                    _ => {}
                })
                .build(app)?;

            let handle = app.handle().clone();
            let menu_handle = menu.clone();
            tauri::async_runtime::spawn(async move {
                let mut last_menu_language = String::new();
                let mut last_can_manage_break = false;
                let mut last_remaining_postpones = u8::MAX;
                let mut last_away = false;
                let mut last_timer_label = String::new();

                loop {
                    tokio::time::sleep(Duration::from_secs(1)).await;

                    let config = handle
                        .state::<AppConfigState>()
                        .current
                        .lock()
                        .unwrap()
                        .clone();
                    let break_window_showing =
                        is_break_window_showing(&handle) || is_break_window_launching(&handle);
                    let idle = !break_window_showing
                        && config.natural_breaks_enabled
                        && get_idle_time() > 600;
                    let (tick, status) = {
                        let state = handle.state::<TimerState>();
                        let mut timer = state.0.lock().unwrap();
                        let now = Clock::now();
                        let tick = timer.tick(now, break_window_showing, idle, || {
                            dnd_should_defer_break(config.dnd_enabled, is_system_presenting())
                        });
                        (tick, timer.status(now))
                    };
                    match tick {
                        Tick::StartBreak => {
                            if let Err(error) =
                                begin_break_session(&handle, (*config).clone(), true)
                            {
                                eprintln!("自动开始休息失败：{error}");
                            }
                        }
                        Tick::Reset => reset_break_flow_state(&handle),
                        Tick::Wait => {}
                    }
                    emit_dashboard_timer_tick(&handle, status);
                    let break_flow = get_break_flow_session(&handle);
                    let remaining_postpones =
                        MAX_POSTPONES_PER_FLOW.saturating_sub(break_flow.postpone_count);
                    let can_manage_current_break =
                        break_flow.active && (!status.paused() || break_window_showing);
                    let away = status.away_seconds > 0;
                    let can_postpone_current_break =
                        can_manage_current_break && remaining_postpones > 0;
                    let menu_state_changed = last_menu_language != config.language
                        || last_away != away
                        || last_can_manage_break != can_manage_current_break
                        || last_remaining_postpones != remaining_postpones;

                    let timer_label = tray_timer_label(&config, status);
                    {
                        use tauri::menu::MenuItemKind;
                        let set_menu_text = |id: &str, text: String| {
                            if let Some(item) = menu_handle.get(id) {
                                if let MenuItemKind::MenuItem(menu_item) = item {
                                    let _ = menu_item.set_text(text);
                                }
                            }
                        };
                        let set_menu_enabled = |id: &str, enabled: bool| {
                            if let Some(item) = menu_handle.get(id) {
                                if let MenuItemKind::MenuItem(menu_item) = item {
                                    let _ = menu_item.set_enabled(enabled);
                                }
                            }
                        };
                        let update_postpone_menu = |text: String, enabled: bool| {
                            if let Some(item) = menu_handle.get("postpone_menu") {
                                if let MenuItemKind::Submenu(submenu) = item {
                                    let _ = submenu.set_text(text);
                                    let _ = submenu.set_enabled(enabled);
                                }
                            }
                        };

                        if timer_label != last_timer_label {
                            let _ = timer_i.set_text(&timer_label);
                            last_timer_label = timer_label;
                        }
                        if menu_state_changed {
                            let _ = away_menu.set_text(tray_away_label(&config, None));
                            for (hours, item) in &away_items {
                                let _ = item.set_text(tray_away_label(&config, Some(*hours)));
                                if *hours == 0 {
                                    let _ = item.set_enabled(away);
                                }
                            }
                            set_menu_text("show", tray_show_label(&config).to_string());
                            set_menu_text(
                                "start_break",
                                tray_start_break_label(&config).to_string(),
                            );
                            set_menu_text("skip_break", tray_skip_break_label(&config).to_string());
                            set_menu_text("postpone_3", tray_postpone_option_label(&config, 3));
                            set_menu_text("postpone_5", tray_postpone_option_label(&config, 5));
                            set_menu_text("postpone_10", tray_postpone_option_label(&config, 10));
                            set_menu_text("quit", tray_quit_label(&config).to_string());
                            set_menu_enabled("skip_break", can_manage_current_break);
                            set_menu_enabled("postpone_3", can_postpone_current_break);
                            set_menu_enabled("postpone_5", can_postpone_current_break);
                            set_menu_enabled("postpone_10", can_postpone_current_break);
                            update_postpone_menu(
                                tray_postpone_menu_label(
                                    &config,
                                    can_manage_current_break,
                                    remaining_postpones,
                                ),
                                can_postpone_current_break,
                            );
                        }
                    }

                    if menu_state_changed {
                        last_away = away;
                        last_menu_language = config.language.clone();
                        last_can_manage_break = can_manage_current_break;
                        last_remaining_postpones = remaining_postpones;
                    }
                }
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            #[cfg(feature = "diagnostics")]
            diagnostics::audit_checkpoint,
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
            check_for_updates,
            install_update,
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
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_break_without_playable_video_falls_back_to_fixed_duration() {
        let mut config = AppConfig::default();
        config.break_strategy = "video".to_string();
        config.break_minutes = 7;

        let state = build_break_media_state(&config, String::new(), 42);

        assert_eq!(state.break_strategy, "fixed");
        assert_eq!(state.break_duration_seconds, 7.0 * 60.0);
        assert_eq!(state.session_started_at_ms, 42);
    }

    #[test]
    fn media_intent_from_previous_session_is_ignored() {
        let mut state = BreakMediaState {
            paused: false,
            revision: 3,
            session_started_at_ms: 100,
            ..BreakMediaState::default()
        };
        let request = BreakMediaIntentRequest {
            session_started_at_ms: 99,
            action: BreakMediaAction::TogglePaused { current_time: 12.0 },
        };

        let changed = apply_break_media_intent(&mut state, request, 200);

        assert!(!changed);
        assert!(!state.paused);
        assert_eq!(state.revision, 3);
    }

    #[test]
    fn media_load_failure_switches_the_active_break_to_fixed_duration() {
        let mut state = BreakMediaState {
            video_path: "D:\\videos\\broken.mp4".to_string(),
            break_strategy: "video".to_string(),
            revision: 1,
            session_started_at_ms: 100,
            ..BreakMediaState::default()
        };
        let request = BreakMediaIntentRequest {
            session_started_at_ms: 100,
            action: BreakMediaAction::ReportLoadFailure {
                fallback_duration_seconds: 300.0,
            },
        };

        let changed = apply_break_media_intent(&mut state, request, 200);

        assert!(changed);
        assert!(state.video_path.is_empty());
        assert_eq!(state.break_strategy, "fixed");
        assert_eq!(state.break_duration_seconds, 300.0);
        assert_eq!(state.revision, 2);
    }

    #[test]
    fn playback_progress_never_moves_the_authoritative_time_backwards() {
        let mut state = BreakMediaState {
            current_time: 10.0,
            revision: 2,
            session_started_at_ms: 100,
            ..BreakMediaState::default()
        };
        let request = BreakMediaIntentRequest {
            session_started_at_ms: 100,
            action: BreakMediaAction::ReportProgress { current_time: 8.0 },
        };

        let changed = apply_break_media_intent(&mut state, request, 200);

        assert!(!changed);
        assert_eq!(state.current_time, 10.0);
        assert_eq!(state.revision, 2);
    }

    #[test]
    fn dnd_defers_breaks_only_when_the_feature_is_enabled_and_system_is_busy() {
        assert!(dnd_should_defer_break(true, true));
        assert!(!dnd_should_defer_break(false, true));
        assert!(!dnd_should_defer_break(true, false));
    }

    #[test]
    fn only_one_break_window_launch_can_run_at_a_time() {
        let state = BreakWindowLaunchState {
            launching: Mutex::new(false),
        };

        assert!(begin_break_window_launch(&state));
        assert!(!begin_break_window_launch(&state));
        finish_break_window_launch(&state);
        assert!(begin_break_window_launch(&state));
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
        let mut config = AppConfig::default();
        config.disabled_videos = vec!["D:\\videos\\b.mp4".to_string()];
        config.custom_video_order = vec![
            "D:\\videos\\c.mp4".to_string(),
            "D:\\videos\\a.mp4".to_string(),
        ];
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
}
