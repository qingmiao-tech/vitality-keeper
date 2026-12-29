//! Window effects are performed after releasing the session lock. Every label is unique
//! for a session and screen attempt, so a delayed destroy cannot close its replacement.
use super::*;
use crate::displays::Display;
use crate::session::{Media, ScreenState, Selection, Session};

const RECONCILE_MS: u64 = 2_000;
const OPEN_TIMEOUT_MS: u64 = 15_000;

fn displays(app: &tauri::AppHandle) -> Result<Vec<Display>, String> {
    let list = app.available_monitors().map_err(|_| "home.failedDisplay")?;
    if list.is_empty() {
        return Err("home.failedDisplay".into());
    }
    Ok(list
        .into_iter()
        .enumerate()
        .map(|(index, m)| Display {
            name: m
                .name()
                .cloned()
                .unwrap_or_else(|| format!("output-{index}")),
            x: m.position().x,
            y: m.position().y,
            width: m.size().width,
            height: m.size().height,
            scale_milli: (m.scale_factor() * 1000.).round() as u32,
        })
        .collect())
}

pub(super) fn warning(app: &tauri::AppHandle, error: &str, reveal: bool) {
    if reveal && !cfg!(feature = "diagnostics") {
        show_dashboard(app);
    }
    let _ = app.emit_to("main", "runtime-warning", error);
}

pub(super) fn opening(app: &tauri::AppHandle, ready: usize, total: usize) {
    let _ = app.emit_to(
        "main",
        "break-opening",
        serde_json::json!({"ready":ready,"total":total}),
    );
}

pub(super) fn publish(app: &tauri::AppHandle, media: &Media) {
    let _=app.emit_filter("break-media-state-changed",media,|target| {
        matches!(target,tauri::EventTarget::WebviewWindow{label} | tauri::EventTarget::Webview{label} if label.starts_with("break_window_"))
    });
}

fn destroy(app: &tauri::AppHandle, label: &str) {
    if let Some(window) = app.get_webview_window(label) {
        let _ = window.hide();
        if window.destroy().is_err() {
            let _ = window.close();
        }
    }
}

pub(super) fn close_session(app: &tauri::AppHandle, session: Option<Session>) {
    if let Some(session) = session {
        let id = session.media.session_id;
        let mut closing = Vec::new();
        for slot in session.roster.slots.into_values() {
            if let Some(window) = app.get_webview_window(&slot.label) {
                let _ = window.emit_to(slot.label.as_str(), "break-closing", id);
                let _ = window.hide();
                closing.push(slot.label);
            }
        }
        if !closing.is_empty() {
            // WebView2 posts the reply back to the originating HWND. Give the last
            // IPC/media callbacks a turn to drain after hiding, never before hiding.
            let handle = app.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(Duration::from_millis(100)).await;
                for label in closing {
                    destroy(&handle, &label);
                }
            });
        }
    }
    opening(app, 0, 0);
    refresh_timer(app);
}

fn authorized(app: &tauri::AppHandle, id: u64, label: &str) -> bool {
    let state = app.state::<RuntimeState>();
    let flow = state.flow.lock().unwrap();
    flow.current.as_ref().is_some_and(|s| {
        s.media.session_id == id
            && s.screens.contains_key(label)
            && !(s.automatic
                && !s.roster.slots.values().any(|v| v.shown)
                && (system_events::unavailable() || flow.timer.status(Clock::now()).paused()))
    })
}

fn builder<'a>(
    app: &'a tauri::AppHandle,
    label: &str,
) -> WebviewWindowBuilder<'a, tauri::Wry, tauri::AppHandle> {
    let config = app.state::<AppConfigState>().snapshot();
    let builder = WebviewWindowBuilder::new(app, label, WebviewUrl::App("break.html".into()))
        .title(break_window_title(&config))
        .decorations(false)
        .shadow(false)
        .always_on_top(!cfg!(feature = "diagnostics"))
        .skip_taskbar(true)
        .resizable(false)
        .visible(false)
        .focused(false);
    #[cfg(not(target_os = "macos"))]
    let builder = builder.transparent(true);
    builder
}

fn build(app: &tauri::AppHandle, id: u64, label: &str) -> Result<tauri::WebviewWindow, String> {
    // Share only the environment, not a controller, DOM or video. WebView2 is
    // apartment-bound: acquire it and create the controller on the same UI thread.
    #[cfg(windows)]
    if let Some(main) = app.get_webview_window("main") {
        let handle = app.clone();
        let label = label.to_string();
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        main.with_webview(move |webview| {
            let created = if authorized(&handle, id, &label) {
                builder(&handle, &label)
                    .with_environment(webview.environment())
                    .build()
                    .map_err(|_| "home.failedDisplay".to_owned())
            } else {
                Err("break.expired".into())
            };
            if let Err(std::sync::mpsc::SendError(Ok(late))) = tx.send(created) {
                let _ = late.destroy();
            }
        })
        .map_err(|_| "home.failedDisplay")?;
        // Only the blocking window worker waits. Never wait on the UI thread.
        return rx
            .recv_timeout(Duration::from_secs(12))
            .map_err(|_| "home.failedDisplay")?;
    }
    if !authorized(app, id, label) {
        return Err("break.expired".into());
    }
    builder(app, label)
        .build()
        .map_err(|_| "home.failedDisplay".into())
}

#[cfg(windows)]
fn verify_client_bounds(
    window: &tauri::WebviewWindow,
    monitor: &Display,
) -> Result<(), &'static str> {
    let position = window.inner_position().map_err(|_| "home.failedDisplay")?;
    let size = window.inner_size().map_err(|_| "home.failedDisplay")?;
    let mut adjusted = false;
    // set_position uses the outer origin. Mixed-DPI windows can acquire a
    // nonzero frame inset when they move from their initial output.
    if position.x != monitor.x || position.y != monitor.y {
        let outer = window.outer_position().map_err(|_| "home.failedDisplay")?;
        let x = outer.x.saturating_add(monitor.x.saturating_sub(position.x));
        let y = outer.y.saturating_add(monitor.y.saturating_sub(position.y));
        window
            .set_position(PhysicalPosition::new(x, y))
            .map_err(|_| "home.failedDisplay")?;
        adjusted = true;
    }
    if size.width != monitor.width || size.height != monitor.height {
        window
            .set_size(PhysicalSize::new(monitor.width, monitor.height))
            .map_err(|_| "home.failedDisplay")?;
        adjusted = true;
    }
    let (position, size) = if adjusted {
        (
            window.inner_position().map_err(|_| "home.failedDisplay")?,
            window.inner_size().map_err(|_| "home.failedDisplay")?,
        )
    } else {
        (position, size)
    };
    let displacement = position
        .x
        .abs_diff(monitor.x)
        .max(position.y.abs_diff(monitor.y));
    let size_error = size
        .width
        .abs_diff(monitor.width)
        .max(size.height.abs_diff(monitor.height));
    #[cfg(feature = "diagnostics")]
    {
        diagnostics::trace("position-error", displacement.into());
        diagnostics::trace("size-error", size_error.into());
    }
    if displacement != 0 || size_error != 0 {
        warning(window.app_handle(), "home.boundsMismatch", false);
    }
    Ok(())
}

fn create(
    app: &tauri::AppHandle,
    id: u64,
    monitor: &Display,
    label: &str,
    focus: bool,
) -> Result<(), String> {
    if !authorized(app, id, label) {
        return Err("break.expired".into());
    }
    #[cfg(feature = "diagnostics")]
    match std::env::var("VK_TEST_MODE").as_deref() {
        Ok("missing") if label.ends_with("_1") => return Err("home.failedDisplay".into()),
        Ok("launch-failure") if id == 1 => return Err("home.failedDisplay".into()),
        Ok("reset-during-open") if id == 1 => std::thread::sleep(Duration::from_millis(350)),
        _ => {}
    }
    #[cfg(feature = "diagnostics")]
    diagnostics::trace("creating", id);
    let window = build(app, id, label)?;
    #[cfg(feature = "diagnostics")]
    diagnostics::trace("created", id);
    apply_app_icon_to_window(app, &window);
    #[cfg(feature = "diagnostics")]
    diagnostics::trace("window-icon", id);
    let result = (|| {
        window
            .set_position(PhysicalPosition::new(monitor.x, monitor.y))
            .map_err(|_| "home.failedDisplay")?;
        #[cfg(feature = "diagnostics")]
        diagnostics::trace("positioned", id);
        window
            .set_size(PhysicalSize::new(monitor.width, monitor.height))
            .map_err(|_| "home.failedDisplay")?;
        #[cfg(feature = "diagnostics")]
        diagnostics::trace("sized", id);
        #[cfg(windows)]
        verify_client_bounds(&window, monitor)?;
        if !authorized(app, id, label) {
            return Err("break.expired");
        }
        #[cfg(feature = "diagnostics")]
        if window.is_visible().unwrap_or(true) {
            return Err("home.failedDisplay");
        }
        if !cfg!(feature = "diagnostics") {
            window.show().map_err(|_| "home.failedDisplay")?;
            #[cfg(windows)]
            if !window.is_visible().unwrap_or(false) {
                return Err("home.failedDisplay");
            }
            if focus {
                let _ = window.set_focus();
            }
        }
        let state = app.state::<RuntimeState>();
        let mut flow = state.flow.lock().unwrap();
        let s = flow
            .current
            .as_mut()
            .filter(|s| s.media.session_id == id && s.screens.contains_key(label))
            .ok_or("break.expired")?;
        s.shown(label);
        #[cfg(feature = "diagnostics")]
        diagnostics::trace("shown", id);
        state.ready.notify_waiters();
        Ok(())
    })();
    if result.is_err() {
        destroy(app, label);
    }
    result.map_err(String::from)
}

pub(super) fn on_destroyed(app: &tauri::AppHandle, label: &str) {
    let Some(state) = app.try_state::<RuntimeState>() else {
        return;
    };
    let now = Clock::now().mono_ms;
    let snapshot = {
        let mut flow = state.flow.lock().unwrap();
        let Some(s) = flow.current.as_mut() else {
            return;
        };
        if !s.lost(label, now) {
            return;
        }
        s.roster.next_check = now;
        s.snapshot(now)
    };
    publish(app, &snapshot);
    state.wake.notify_one();
}

fn reconcile(app: &tauri::AppHandle, id: u64, manual: bool) -> Result<(), String> {
    let monitors = displays(app)?;
    #[cfg(feature = "diagnostics")]
    diagnostics::trace("enumerated", id);
    let state = app.state::<RuntimeState>();
    let (plan, mut shown, total, changed, existing) = {
        let mut flow = state.flow.lock().unwrap();
        let s = flow
            .current
            .as_mut()
            .filter(|s| s.media.session_id == id)
            .ok_or("break.expired")?;
        let plan = s.plan(&monitors, Clock::now().mono_ms, manual);
        let shown = s.roster.slots.values().filter(|slot| slot.shown).count();
        let changed = (!plan.open.is_empty() || !plan.close.is_empty())
            .then(|| s.snapshot(Clock::now().mono_ms));
        let existing = if manual && !cfg!(feature = "diagnostics") {
            s.roster
                .slots
                .values()
                .filter(|slot| slot.shown)
                .map(|slot| slot.label.clone())
                .collect()
        } else {
            Vec::new()
        };
        (plan, shown, s.media.expected_screens, changed, existing)
    };
    for (index, label) in existing.iter().enumerate() {
        if !authorized(app, id, label) {
            continue;
        }
        if let Some(window) = app.get_webview_window(label) {
            if window.show().is_err() {
                on_destroyed(app, label);
                destroy(app, label);
                continue;
            }
            if index == 0 {
                let _ = window.set_focus();
            }
        } else {
            on_destroyed(app, label);
        }
    }
    if !plan.open.is_empty() {
        opening(app, shown, total);
    }
    for label in plan.close {
        destroy(app, &label);
    }
    if let Some(snapshot) = changed {
        publish(app, &snapshot);
    }
    for (display, label) in plan.open {
        match create(app, id, &display, &label, shown == 0) {
            Ok(()) => shown += 1,
            Err(error) if error == "break.expired" => return Err(error),
            Err(_) => on_destroyed(app, &label),
        }
    }
    Ok(())
}

fn attempt(app: &tauri::AppHandle, id: u64, manual: bool) -> Result<(), String> {
    let runtime = app.state::<RuntimeState>();
    {
        let mut flow = runtime.flow.lock().unwrap();
        let s = flow
            .current
            .as_mut()
            .filter(|s| s.media.session_id == id)
            .ok_or("break.expired")?;
        if s.roster.checking {
            return Ok(());
        }
        s.roster.checking = true;
    }
    let result = reconcile(app, id, manual);
    let now = Clock::now().mono_ms;
    let (notice, abort, changed) = {
        let mut flow = runtime.flow.lock().unwrap();
        let Some(s) = flow.current.as_mut().filter(|s| s.media.session_id == id) else {
            return Ok(());
        };
        s.roster.checking = false;
        s.roster.next_check = now + RECONCILE_MS;
        let missing = !s.all_ready() && !s.media.completed;
        let expired = result.as_ref().err().map(String::as_str) == Some("break.expired");
        let exhausted = s.roster.slots.values().any(|slot| {
            slot.attempts >= 3
                && (!slot.shown || s.screens.get(&slot.label) == Some(&ScreenState::Failed))
        });
        let none_visible = !s.roster.slots.values().any(|slot| slot.shown);
        let no_ready_ms = if s.media.ready_screens == 0 && !s.media.completed {
            now.saturating_sub(*s.roster.unready_since.get_or_insert(now))
        } else {
            s.roster.unready_since = None;
            0
        };
        let abort = expired
            || (none_visible && (exhausted || s.roster.slots.is_empty()))
            || no_ready_ms >= OPEN_TIMEOUT_MS;
        let warning = if exhausted && !s.roster.exhausted {
            s.roster.exhausted = true;
            Some("home.failedDisplay")
        } else if (result.is_err() || (missing && now.saturating_sub(s.opened_ms) > 3000))
            && !s.roster.warned
        {
            s.roster.warned = true;
            Some("home.incomplete")
        } else {
            None
        };
        if !missing && result.is_ok() {
            s.roster.warned = false;
            s.roster.exhausted = false;
        }
        (warning, abort, s.snapshot(now))
    };
    if abort {
        abort_start(app, id);
        return Err(
            if result.as_ref().err().map(String::as_str) == Some("break.expired") {
                "break.expired"
            } else {
                "home.launchFailed"
            }
            .into(),
        );
    }
    if let Some(key) = notice {
        warning(app, key, false);
    }
    if changed.completed {
        runtime.ready.notify_waiters();
    }
    if changed.expected_screens != changed.ready_screens && !changed.completed {
        opening(app, changed.ready_screens, changed.expected_screens);
    } else if manual {
        opening(app, 0, 0);
    }
    Ok(())
}

fn abort_start(app: &tauri::AppHandle, id: u64) {
    let runtime = app.state::<RuntimeState>();
    let session = {
        let mut flow = runtime.flow.lock().unwrap();
        if !flow.owns(id) {
            return;
        }
        flow.abort(id, Clock::now())
    };
    close_session(app, session);
    refresh_preview(app);
}

/// Reserve before dispatching I/O. A reset invalidates both the queued work and
/// a later, partially constructed group of windows.
pub(super) async fn start(app: tauri::AppHandle, reserved: Option<u64>) -> Result<(), String> {
    let runtime = app.state::<RuntimeState>();
    let (id, retry) = {
        let mut flow = runtime.flow.lock().unwrap();
        if let Some(id) = reserved {
            (id, false)
        } else if let Some(s) = flow.current.as_ref() {
            (s.media.session_id, true)
        } else if let Some(id) = flow.reserve(false, Clock::now()) {
            (id, false)
        } else {
            return Ok(());
        }
    };
    let handle = app.clone();
    let job = blocking(move || {
        if !retry {
            let config = handle.state::<AppConfigState>().snapshot();
            let mut snapshot = VideoLibrarySnapshot::scan(&config);
            let state = handle.state::<RuntimeState>();
            let mut flow = state.flow.lock().unwrap();
            let current = handle.state::<AppConfigState>().snapshot();
            if current.queue_revision != config.queue_revision {
                return Err("media.staleQueue".into());
            }
            let replay = flow.has_retry();
            flow.preview(&mut snapshot);
            let selection = Selection::from_snapshot(snapshot);
            #[cfg(feature = "diagnostics")]
            diagnostics::trace("selected", id);
            if !flow.open(id, &current, selection, Clock::now()) {
                return Err("break.expired".into());
            }
            if let Some(s) = flow.current.as_mut() {
                s.roster.next_check = u64::MAX;
            }
            drop(flow);
            if replay {
                refresh_preview(&handle);
            }
        }
        attempt(&handle, id, retry)
    });
    let built = tokio::time::timeout(Duration::from_secs(12), async {
        if !retry {
            await_cursor(&runtime).await;
            if !runtime.flow.lock().unwrap().owns(id) {
                return Err("break.expired".into());
            }
        }
        job.await
    })
    .await
    .unwrap_or_else(|_| Err("home.launchFailed".into()));
    if let Err(e) = built {
        let healthy = runtime
            .flow
            .lock()
            .unwrap()
            .current
            .as_ref()
            .is_some_and(|s| {
                s.media.session_id == id && (s.media.ready_screens > 0 || s.media.completed)
            });
        // A slow second WebView must not take an already playing screen down with it.
        if healthy {
            warning(&app, "home.incomplete", false);
            runtime.wake.notify_one();
            return Ok(());
        }
        if !retry {
            abort_start(&app, id);
        }
        if e == "break.expired" {
            return Ok(());
        }
        return Err(e);
    }
    runtime.wake.notify_one();
    let start = Clock::now().mono_ms;
    loop {
        let (ok, some_ready) = {
            let flow = runtime.flow.lock().unwrap();
            let Some(s) = flow.current.as_ref().filter(|s| s.media.session_id == id) else {
                return if flow.failed(id) {
                    Err("home.launchFailed".into())
                } else {
                    Ok(())
                };
            };
            (
                s.all_ready() || s.media.completed,
                s.media.ready_screens > 0,
            )
        };
        if ok {
            opening(&app, 0, 0);
            return Ok(());
        }
        let elapsed = Clock::now().mono_ms.saturating_sub(start);
        if some_ready && elapsed > 3000 {
            warning(&app, "home.incomplete", false);
            return Ok(());
        }
        if elapsed >= OPEN_TIMEOUT_MS {
            abort_start(&app, id);
            return Err("home.launchFailed".into());
        }
        let _ = tokio::time::timeout(Duration::from_millis(250), runtime.ready.notified()).await;
    }
}

pub(super) fn check_displays(app: &tauri::AppHandle, id: u64) {
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if let Err(error) = attempt(&handle, id, false) {
            if error != "break.expired" {
                warning(&handle, &error, true);
            }
        }
    });
}
