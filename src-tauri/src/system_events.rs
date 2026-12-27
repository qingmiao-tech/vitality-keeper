//! Wake the existing scheduler from the main window's message loop, without
//! creating a polling thread, a second HWND, or retaining an application handle.
use std::sync::{
    atomic::{AtomicBool, AtomicU32, Ordering},
    Arc, OnceLock, Weak,
};
use tokio::sync::Notify;
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    System::RemoteDesktop::{
        WTSRegisterSessionNotification, WTSUnRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION,
    },
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

static WAKE: OnceLock<Weak<Notify>> = OnceLock::new();
static BLOCKERS: AtomicU32 = AtomicU32::new(0);
static DISPLAYS_CHANGED: AtomicBool = AtomicBool::new(false);
const LOCKED: u32 = 1;
const DISCONNECTED: u32 = 2;
const SUSPENDED: u32 = 4;

pub fn unavailable() -> bool {
    BLOCKERS.load(Ordering::Acquire) != 0
}
pub fn take_display_change() -> bool {
    DISPLAYS_CHANGED.swap(false, Ordering::AcqRel)
}

pub fn install(main: &tauri::WebviewWindow, wake: &Arc<Notify>) -> bool {
    let Ok(handle) = main.hwnd() else {
        return false;
    };
    let hwnd = HWND(handle.0);
    let _ = WAKE.set(Arc::downgrade(wake));
    // setup runs on the window's own thread. No borrowed memory is handed to Win32.
    unsafe {
        SetWindowSubclass(hwnd, Some(on_message), 1, 0).as_bool()
            && WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION).is_ok()
    }
}

unsafe extern "system" fn on_message(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    let flag = match (msg, w.0 as u32) {
        (WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK) => Some((LOCKED, true)),
        (WM_WTSSESSION_CHANGE, WTS_SESSION_UNLOCK) => Some((LOCKED, false)),
        (WM_WTSSESSION_CHANGE, WTS_CONSOLE_DISCONNECT | WTS_REMOTE_DISCONNECT) => {
            Some((DISCONNECTED, true))
        }
        (WM_WTSSESSION_CHANGE, WTS_CONSOLE_CONNECT | WTS_REMOTE_CONNECT) => {
            Some((DISCONNECTED, false))
        }
        (WM_POWERBROADCAST, PBT_APMSUSPEND) => Some((SUSPENDED, true)),
        (
            WM_POWERBROADCAST,
            PBT_APMRESUMEAUTOMATIC
            | PBT_APMRESUMESUSPEND
            | PBT_APMRESUMECRITICAL
            | PBT_APMQUERYSUSPENDFAILED,
        ) => Some((SUSPENDED, false)),
        _ => None,
    };
    if let Some((mask, blocked)) = flag {
        if blocked {
            BLOCKERS.fetch_or(mask, Ordering::AcqRel);
        } else {
            BLOCKERS.fetch_and(!mask, Ordering::AcqRel);
        }
    }
    if msg == WM_DISPLAYCHANGE {
        DISPLAYS_CHANGED.store(true, Ordering::Release);
    }
    if flag.is_some() || matches!(msg, WM_TIMECHANGE | WM_SETTINGCHANGE | WM_DISPLAYCHANGE) {
        if let Some(wake) = WAKE.get().and_then(Weak::upgrade) {
            wake.notify_one();
        }
    }
    if msg == WM_NCDESTROY {
        let _ = WTSUnRegisterSessionNotification(hwnd);
        let _ = RemoveWindowSubclass(hwnd, Some(on_message), id);
    }
    DefSubclassProc(hwnd, msg, w, l)
}
