//! Tray actions and the adaptive scheduler. Calls into the pure flow controller are
//! kept separate from UI updates so a menu failure cannot stop reminders.
use super::*;
use tauri::menu::{Menu, MenuItem, SubmenuBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

fn tray_timer_label(config: &AppConfig, status: TimerStatus) -> String {
    if status.protected || status.idle && !status.paused() {
        return match config.language.as_str() {
            "en-US" => "Reminders paused",
            ARABIC_LANGUAGE => "التذكيرات متوقفة مؤقتًا",
            _ => "自动提醒已暂停",
        }
        .into();
    }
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

fn tray_quit_label(config: &AppConfig) -> &'static str {
    if is_english(config) {
        "Quit"
    } else if is_arabic(config) {
        "إنهاء"
    } else {
        "退出"
    }
}

fn tray_skip_label(c: &AppConfig, phase: Phase) -> &'static str {
    match phase {
        Phase::Focus | Phase::Postponed => match c.language.as_str() {
            "en-US" => "Reset Focus Interval",
            ARABIC_LANGUAGE => "إعادة ضبط فترة التركيز",
            _ => "重置专注周期",
        },
        Phase::Completed => match c.language.as_str() {
            "en-US" => "Return to Work",
            ARABIC_LANGUAGE => "العودة إلى العمل",
            _ => "返回工作",
        },
        _ => tray_skip_break_label(c),
    }
}

fn tray_delay_label(c: &AppConfig, actions: Actions) -> String {
    if matches!(actions.phase, Phase::Focus | Phase::Postponed) {
        let left = actions.remaining;
        match c.language.as_str() {
            "en-US" => format!("Extend Focus ({left} left)"),
            ARABIC_LANGUAGE => format!("تمديد التركيز (المتبقي {left})"),
            _ => format!("延长专注 (剩余 {left} 次)"),
        }
    } else {
        tray_postpone_menu_label(c, actions.session.is_some(), actions.remaining)
    }
}

fn tray_command(app: &tauri::AppHandle, id: &str) {
    let runtime = app.state::<RuntimeState>();
    let actions = runtime.flow.lock().unwrap().actions(Clock::now());
    let result = match id {
        "quit" => {
            app.exit(0);
            Ok(())
        }
        "show" => {
            show_dashboard(app);
            Ok(())
        }
        "start_break" => {
            schedule_start(app, None);
            Ok(())
        }
        "skip_break" if actions.can_skip => {
            if let Some(id) = actions.session {
                finish(app, id)
            } else {
                reset_focus_cycle(app);
                Ok(())
            }
        }
        id if id.starts_with("away_") => {
            if let Ok(hours) = id[5..].parse() {
                let handle = app.clone();
                tauri::async_runtime::spawn_blocking(move || {
                    if let Err(e) =
                        change_reminders(&handle, |settings, now| settings.set_away(hours, now))
                    {
                        break_windows::warning(&handle, &e, true);
                    }
                });
            }
            Ok(())
        }
        "postpone_3" | "postpone_5" | "postpone_10" if actions.can_postpone => {
            let delay = match id {
                "postpone_3" => 180,
                "postpone_5" => 300,
                _ => 600,
            };
            postpone_current_break(app, actions.session, delay)
        }
        _ => Ok(()),
    };
    if let Err(error) = result {
        break_windows::warning(app, &error, true);
    }
}

pub(super) fn install(app: &tauri::App, initial_config: AppConfig) -> tauri::Result<()> {
    let initial_status = timer_status(app.handle());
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

    let tray = TrayIconBuilder::new()
        .icon(
            app.default_window_icon()
                .expect("Bundled application icon")
                .clone(),
        )
        .menu(&menu)
        .tooltip(app_display_name(&initial_config))
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| tray_command(app, event.id.as_ref()))
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_dashboard(tray.app_handle());
            }
        })
        .build(app)?;

    let handle = app.handle().clone();
    tauri::async_runtime::spawn(async move {
        let mut last_menu = None;
        let mut menu_failed = false;
        let mut last_label = String::new();
        let mut last_status: Option<TimerStatus> = None;
        let mut blocked_since = None;
        let runtime = handle.state::<RuntimeState>();
        loop {
            let config = handle.state::<AppConfigState>().snapshot();
            let now = Clock::now();
            let blocked = system_events::unavailable();
            let long_absence = if blocked {
                now.mono_ms
                    .saturating_sub(*blocked_since.get_or_insert(now.mono_ms))
                    >= 600_000
            } else {
                blocked_since
                    .take()
                    .is_some_and(|since| now.mono_ms.saturating_sub(since) >= 600_000)
            };
            let idle = config.natural_breaks_enabled && (long_absence || get_idle_time() >= 600);
            let display_changed = system_events::take_display_change();
            let (status, tick, actions, launch, check, media, sleep_ms, replay_changed) = {
                let mut flow = runtime.flow.lock().unwrap();
                let replay = flow.has_retry();
                flow.timer.unavailable = blocked;
                let tick = flow.tick(now, idle, || system_defers(config.dnd_enabled));
                let launch = if tick == Tick::StartBreak {
                    flow.reserve(true, now)
                } else {
                    None
                };
                let mut check = None;
                let mut media = None;
                let controls_changed = flow.sync_actions(now);
                let mut delay = flow.timer.next_wake_ms(now);
                if let Some(session) = flow.current.as_mut() {
                    if session.expire(now.mono_ms) || controls_changed {
                        media = Some(session.snapshot(now.mono_ms));
                    }
                    if let Some(end) = session.deadline.filter(|_| !session.media.completed) {
                        delay = delay.min(end.saturating_sub(now.mono_ms).max(1));
                    }
                    if !session.roster.checking
                        && !blocked
                        && (display_changed || now.mono_ms >= session.roster.next_check)
                    {
                        session.roster.next_check = now.mono_ms + 2_000;
                        check = Some(session.media.session_id);
                    }
                }
                (
                    flow.timer.status(now),
                    tick,
                    flow.actions(now),
                    launch,
                    check,
                    media,
                    delay,
                    replay != flow.has_retry(),
                )
            };
            if replay_changed {
                refresh_preview(&handle);
            }
            if let Some(id) = launch {
                schedule_start(&handle, Some(id));
            }
            if let Some(id) = check {
                break_windows::check_displays(&handle, id);
            }
            if let Some(snapshot) = media {
                break_windows::publish(&handle, &snapshot);
            }
            if tick != Tick::Wait || last_status.is_none_or(|prior| status.needs_sync(prior)) {
                emit_dashboard_timer_tick(&handle, status);
                last_status = Some(status);
            }
            let away = status.away_seconds > 0;
            let label = match actions.phase {
                Phase::Opening | Phase::Playing | Phase::Completed => {
                    match (config.language.as_str(), actions.phase) {
                        ("en-US", Phase::Opening) => "Preparing break",
                        ("en-US", Phase::Playing) => "On break",
                        ("en-US", _) => "Break completed",
                        (ARABIC_LANGUAGE, Phase::Opening) => "جارٍ التحضير",
                        (ARABIC_LANGUAGE, Phase::Playing) => "استراحة",
                        (ARABIC_LANGUAGE, _) => "اكتملت الاستراحة",
                        (_, Phase::Opening) => "正在准备休息",
                        (_, Phase::Playing) => "休息中",
                        _ => "本轮已完成",
                    }
                    .to_string()
                }
                _ => tray_timer_label(&config, status),
            };
            if last_label != label && timer_i.set_text(&label).is_ok() {
                last_label = label;
            }
            let menu_key = (config.revision, actions, away);
            if last_menu != Some(menu_key) {
                let result = (|| -> tauri::Result<()> {
                    tray.set_tooltip(Some(app_display_name(&config)))?;
                    show_i.set_text(tray_show_label(&config))?;
                    quit_i.set_text(tray_quit_label(&config))?;
                    start_break_i.set_text(if actions.session.is_some() {
                        match config.language.as_str() {
                            "en-US" => "Show Break Screens",
                            ARABIC_LANGUAGE => "عرض شاشات الاستراحة",
                            _ => "显示休息窗口",
                        }
                    } else {
                        tray_start_break_label(&config)
                    })?;
                    start_break_i.set_enabled(actions.phase != Phase::Opening)?;
                    skip_break_i.set_text(tray_skip_label(&config, actions.phase))?;
                    skip_break_i.set_enabled(actions.can_skip)?;
                    postpone_menu.set_text(tray_delay_label(&config, actions))?;
                    postpone_menu.set_enabled(actions.can_postpone)?;
                    for (mins, item) in
                        [(3, &postpone_3_i), (5, &postpone_5_i), (10, &postpone_10_i)]
                    {
                        item.set_text(tray_postpone_option_label(&config, mins))?;
                        item.set_enabled(actions.can_postpone)?;
                    }
                    away_menu.set_text(tray_away_label(&config, None))?;
                    for (hours, item) in &away_items {
                        item.set_text(tray_away_label(&config, Some(*hours)))?;
                        if *hours == 0 {
                            item.set_enabled(away)?;
                        }
                    }
                    Ok(())
                })();
                if result.is_ok() {
                    last_menu = Some(menu_key);
                    menu_failed = false;
                } else if !menu_failed {
                    break_windows::warning(&handle, "system.trayFailed", false);
                    menu_failed = true;
                }
            }
            let elapsed = Clock::now().mono_ms.saturating_sub(now.mono_ms);
            let sleep = Duration::from_millis(sleep_ms.saturating_sub(elapsed).max(1));
            let _ = tokio::time::timeout(sleep, runtime.wake.notified()).await;
        }
    });
    Ok(())
}
