//! Test builds only. Never log a path, title, setting value or a media URL.
use super::*;
use std::sync::OnceLock;
use std::time::Instant;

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
    if app.config().identifier != "com.kingmo.vitality-keeper.nativeqa" {
        return Err("Diagnostics require the isolated nativeqa identifier".into());
    }
    if let Some(path) = std::env::var_os("VK_TEST_SOURCE") {
        config.video_source = path.into_string().map_err(|_| "Invalid test source")?;
    }
    config.auto_check_updates_enabled = false;
    config.autostart_enabled = false;
    Ok(config)
}

#[tauri::command]
pub(super) fn audit_checkpoint(app: tauri::AppHandle, step: String, value: u64) {
    if step.len() > 40 || !step.chars().all(|c| c.is_ascii_lowercase() || c == '-') {
        return;
    }
    println!(
        "VK_QA {} {} {}",
        START.get().unwrap().elapsed().as_millis(),
        step,
        value
    );
    if step == "done" || step == "failed" {
        app.exit(i32::from(step != "done"));
    }
}
