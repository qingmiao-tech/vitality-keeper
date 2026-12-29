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
    // A single-output fixture is available only in the hidden diagnostic build.
    #[cfg(feature = "diagnostics")]
    let list = if std::env::var("VK_TEST_MODE").as_deref() == Ok("single") {
        list.into_iter().take(1).collect::<Vec<_>>()
    } else {
        list
    };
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

pub(super) fn report_progress(app: &tauri::AppHandle, media: &Media) {
    if media.completed || media.ready_screens == media.expected_screens {
        opening(app, 0, 0);
    } else {
        opening(app, media.ready_screens, media.expected_screens);
    }
}

pub(super) fn publish(app: &tauri::AppHandle, media: &Media) {
    report_progress(app, media);
    publish_to_peers(app, media, None);
}

// The caller applies the command response. Sending the same snapshot back as
// an event wastes a second full IPC delivery for every playback heartbeat.
pub(super) fn publish_to_peers(app: &tauri::AppHandle, media: &Media, caller: Option<&str>) {
    if caller.is_some() && media.expected_screens <= 1 {
        return;
    }
    let _ = app.emit_filter("break-media-state-changed", media, |target| {
        matches!(target,
            tauri::EventTarget::AnyLabel { label }
            | tauri::EventTarget::WebviewWindow { label }
            | tauri::EventTarget::Webview { label }
            if label.starts_with("break_window_") && Some(label.as_str()) != caller
        )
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
            && s.screens
                .get(label)
                .is_some_and(|v| *v != ScreenState::Unavailable)
            && !(s.automatic
                && !s.roster.slots.values().any(|v| v.is_shown())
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
    #[cfg(feature = "diagnostics")]
    let builder = builder.initialization_script(diagnostics::probe());
    builder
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

fn create(app: &tauri::AppHandle, id: u64, monitor: &Display, label: &str) -> Result<(), String> {
    #[cfg(feature = "diagnostics")]
    match std::env::var("VK_TEST_MODE").as_deref() {
        Ok("missing") if label.ends_with("_1") => return Err("home.failedDisplay".into()),
        Ok("launch-failure") if id == 1 => return Err("home.failedDisplay".into()),
        Ok("reset-during-open") if id == 1 => std::thread::sleep(Duration::from_millis(350)),
        _ => {}
    }
    #[cfg(feature = "diagnostics")]
    diagnostics::trace("creating", id);
    // Already on the blocking window worker. Never call build() from a
    // with_webview event handler: on Windows that can stall the WebView2 pump.
    if !authorized(app, id, label) {
        return Err("break.expired".into());
    }
    let window = builder(app, label)
        .build()
        .map_err(|_| "home.failedDisplay")?;
    #[cfg(feature = "diagnostics")]
    diagnostics::trace("created", id);
    let handle = app.clone();
    let display = monitor.clone();
    // Queue a short placement task immediately after this window's create request.
    // Do not block the window worker on synchronous geometry round trips before
    // it has even dispatched the remaining displays. Build stays off the UI thread.
    let dispatched = app.run_on_main_thread(move || {
        let label = window.label();
        if present(&handle, id, &display, &window).is_err() {
            on_destroyed(&handle, label);
            destroy(&handle, label);
        }
    });
    if dispatched.is_err() {
        destroy(app, label);
        return Err("home.failedDisplay".into());
    }
    Ok(())
}

fn present(
    app: &tauri::AppHandle,
    id: u64,
    monitor: &Display,
    window: &tauri::WebviewWindow,
) -> Result<(), &'static str> {
    let label = window.label();
    if !authorized(app, id, label) {
        return Err("break.expired");
    }
    apply_app_icon_to_window(app, window);
    window
        .set_position(PhysicalPosition::new(monitor.x, monitor.y))
        .map_err(|_| "home.failedDisplay")?;
    window
        .set_size(PhysicalSize::new(monitor.width, monitor.height))
        .map_err(|_| "home.failedDisplay")?;
    #[cfg(windows)]
    verify_client_bounds(window, monitor)?;
    let state = app.state::<RuntimeState>();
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
    }
    let first = {
        let mut flow = state.flow.lock().unwrap();
        let session = flow
            .current
            .as_mut()
            .filter(|s| s.media.session_id == id && s.screens.contains_key(label))
            .ok_or("break.expired")?;
        let first = !session.roster.slots.values().any(|slot| slot.is_shown());
        session.shown(label, Clock::now().mono_ms);
        first
    };
    if first && !cfg!(feature = "diagnostics") {
        let _ = window.set_focus();
    }
    #[cfg(feature = "diagnostics")]
    diagnostics::trace("shown", id);
    state.ready.notify_waiters();
    Ok(())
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
    state.ready.notify_waiters();
    state.wake.notify_one();
}

fn reconcile(app: &tauri::AppHandle, id: u64, manual: bool) -> Result<(), String> {
    let monitors = displays(app)?;
    #[cfg(feature = "diagnostics")]
    diagnostics::trace("enumerated", id);
    let state = app.state::<RuntimeState>();
    let (plan, changed, existing) = {
        let mut flow = state.flow.lock().unwrap();
        let s = flow
            .current
            .as_mut()
            .filter(|s| s.media.session_id == id)
            .ok_or("break.expired")?;
        let plan = s.plan(&monitors, Clock::now().mono_ms, manual);
        let changed = (!plan.open.is_empty() || !plan.close.is_empty())
            .then(|| s.snapshot(Clock::now().mono_ms));
        let existing = if manual && !cfg!(feature = "diagnostics") {
            s.roster
                .slots
                .values()
                .filter(|slot| slot.is_shown())
                .map(|slot| slot.label.clone())
                .collect()
        } else {
            Vec::new()
        };
        (plan, changed, existing)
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
    for label in plan.close {
        destroy(app, &label);
    }
    if let Some(snapshot) = changed {
        publish(app, &snapshot);
        state.ready.notify_waiters();
    }
    for (display, label) in plan.open {
        match create(app, id, &display, &label) {
            Ok(()) => {}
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
    let (notice, abort, completed) = {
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
                && matches!(
                    s.screens.get(&slot.label),
                    Some(ScreenState::Unavailable | ScreenState::Failed)
                )
        });
        let none_visible = !s.roster.slots.values().any(|slot| slot.is_shown());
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
        (warning, abort, s.media.completed)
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
    if completed {
        runtime.ready.notify_waiters();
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
        // Subscribe before reading the state so an acknowledgement racing the
        // lock cannot be missed. No 250 ms polling while a display is pending.
        let changed = runtime.ready.notified();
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
        if some_ready && elapsed >= 3000 {
            warning(&app, "home.incomplete", false);
            return Ok(());
        }
        if elapsed >= OPEN_TIMEOUT_MS {
            abort_start(&app, id);
            return Err("home.launchFailed".into());
        }
        let deadline = if some_ready { 3000 } else { OPEN_TIMEOUT_MS };
        let _ = tokio::time::timeout(
            Duration::from_millis(deadline.saturating_sub(elapsed)),
            changed,
        )
        .await;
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
