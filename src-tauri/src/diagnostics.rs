//! Test builds only. Never log a path, title, setting value or a media URL.
use super::*;
use std::sync::OnceLock;
use std::time::Instant;

pub(super) const IDENTIFIER: &str = "com.kingmo.vitality-keeper.nativeqa";
static START: OnceLock<Instant> = OnceLock::new();

pub(super) fn install(builder: tauri::Builder<tauri::Wry>) -> tauri::Builder<tauri::Wry> {
    START.get_or_init(Instant::now);
    builder.on_page_load(|view, payload| {
        if matches!(payload.event(), tauri::webview::PageLoadEvent::Finished) {
            let _ = view.eval(include_str!("../../tests/native/smoke.js"));
        }
    })
}

pub(super) fn isolate(app: &tauri::AppHandle, mut config: AppConfig) -> Result<AppConfig, String> {
    if app.config().identifier != IDENTIFIER {
        return Err("Diagnostics require the isolated nativeqa identifier".into());
    }
    if let Some(path) = std::env::var_os("VK_TEST_SOURCE") {
        config.video_source = path.into_string().map_err(|_| "Invalid test source")?;
    }
    config.strict_mode = false;
    config.fullscreen = true;
    config.break_strategy = if std::env::var("VK_TEST_MODE").as_deref() == Ok("fixed") {
        "fixed"
    } else {
        "video"
    }
    .into();
    config.break_minutes = 1;
    config.work_minutes = 180;
    config.disabled_videos.clear();
    config.auto_check_updates_enabled = false;
    config.autostart_enabled = false;
    Ok(config)
}

#[tauri::command]
pub(super) fn audit_checkpoint(app: tauri::AppHandle, step: String, value: u64) {
    if step.len() > 40 || !step.chars().all(|c| c.is_ascii_lowercase() || c == '-') {
        return;
    }
    trace(&step, value);
    if step == "done" || step == "failed" {
        app.exit(i32::from(step != "done"));
    }
}

pub(super) fn trace(step: &str, value: u64) {
    use std::sync::atomic::{AtomicU32, Ordering};
    static LINES: AtomicU32 = AtomicU32::new(0);
    if LINES.fetch_add(1, Ordering::Relaxed) < 50_000 || matches!(step, "done" | "failed") {
        println!(
            "VK_QA {} {} {}",
            START.get().unwrap().elapsed().as_millis(),
            step,
            value
        );
    }
}

#[tauri::command]
pub(super) async fn audit_scene(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    action: String,
    sequence: Option<u64>,
) -> Result<serde_json::Value, String> {
    main_only(&window)?;
    let (media, labels) = {
        let runtime = app.state::<RuntimeState>();
        let flow = runtime.flow.lock().unwrap();
        let session = flow.current.as_ref();
        (
            session.map(|s| s.snapshot(Clock::now().mono_ms)),
            session
                .map(|s| s.screens.keys().cloned().collect::<Vec<_>>())
                .unwrap_or_default(),
        )
    };
    let label = match action.as_str() {
        "status" => None,
        "sample" => {
            let sequence = sequence.ok_or("missing sequence")?;
            for name in &labels {
                let view = app.get_webview_window(name).ok_or("missing test view")?;
                view.eval(format!("window.vitalityQAProbe?.({sequence})"))
                    .map_err(|_| "cannot sample")?;
            }
            None
        }
        "mute" => labels
            .iter()
            .find(|label| media.as_ref().and_then(|m| m.leader.as_ref()) != Some(*label))
            .or(labels.first()),
        "pause" | "resume" | "close" | "finish" | "postpone" => labels.last(),
        "fullscreen" | "detach" => media.as_ref().and_then(|m| m.leader.as_ref()),
        _ => return Err("unknown action".into()),
    };
    if let Some(label) = label {
        let view = app.get_webview_window(label).ok_or("missing test view")?;
        let control = match action.as_str() {
            "detach" => {
                view.destroy().map_err(|_| "test detach")?;
                None
            }
            "pause" | "resume" => Some("btn-toggle-play"),
            "fullscreen" => Some("btn-toggle-fullscreen"),
            "mute" => Some("btn-toggle-mute"),
            "close" => Some("skip-btn"),
            "postpone" => Some("btn-postpone"),
            "finish" => Some("finish-btn"),
            _ => None,
        };
        if let Some(control) = control {
            view.eval(format!("document.getElementById('{control}').click()"))
                .map_err(|_| "test control")?;
        }
    }
    let windows = app
        .webview_windows()
        .keys()
        .filter(|k| k.starts_with("break_window_"))
        .count();
    let mode = std::env::var("VK_TEST_MODE").unwrap_or_default();
    Ok(serde_json::json!({"media":media,"windows":windows,"mode":mode}))
}

#[tauri::command]
pub(super) fn audit_sample(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    sample: serde_json::Value,
) {
    if window.label().starts_with("break_window_") {
        let _ = app.emit_to(
            "main",
            "audit-sample",
            serde_json::json!({"label":window.label(),"sample":sample}),
        );
    }
}
