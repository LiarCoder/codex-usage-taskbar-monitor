//! Polling, retry, countdown, and display-refresh behavior.

use super::*;

pub(super) fn do_poll(send_hwnd: SendHwnd) {
    for provider in Provider::ALL {
        let previous_snapshot = {
            let mut state = lock_state();
            let Some(s) = state.as_mut() else { return };
            if !s.provider_enabled(provider) {
                continue;
            }
            let usage = s.provider_mut(provider);
            if usage.in_flight || usage.next_poll_at.is_some_and(|due| due > Instant::now()) {
                continue;
            }
            usage.in_flight = true;
            if std::mem::take(&mut usage.refresh_requested) {
                None
            } else {
                usage.auth_watch_snapshot.clone()
            }
        };
        std::thread::spawn(move || {
            let snapshot = poller::provider_credential_snapshot(provider);
            if previous_snapshot.as_ref() == Some(&snapshot) {
                let mut state = lock_state();
                if let Some(s) = state.as_mut() {
                    let interval = s.poll_interval_ms;
                    let usage = s.provider_mut(provider);
                    usage.in_flight = false;
                    usage.next_poll_at = if usage.refresh_requested {
                        None
                    } else {
                        Some(Instant::now() + Duration::from_millis(interval as u64))
                    };
                }
            } else {
                complete_poll(
                    send_hwnd,
                    provider,
                    poller::poll_provider(provider),
                    snapshot,
                );
            }
            unsafe {
                let _ = PostMessageW(
                    send_hwnd.to_hwnd(),
                    WM_APP_USAGE_UPDATED,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
    }
}

fn complete_poll(
    send_hwnd: SendHwnd,
    provider: Provider,
    result: Result<crate::core::models::UsageData, poller::PollError>,
    attempt_snapshot: String,
) {
    // A new login during the request must not be marked as the failed credential
    let snapshot = match &result {
        Err(error) if *error != poller::PollError::RequestFailed => Some(attempt_snapshot),
        _ => None,
    };
    let mut state = lock_state();
    let Some(s) = state.as_mut() else { return };
    let strings = s.language.strings();
    let language = s.language;
    let enabled = s.provider_enabled(provider);
    let interval = s.poll_interval_ms;
    let usage = s.provider_mut(provider);
    usage.in_flight = false;
    usage.refreshing = usage.refresh_requested;
    let mut notify = false;
    let delay = match result {
        Ok(data) => {
            diagnose::log(format!(
                "{provider:?} usage succeeded: session={:?} weekly={:?}",
                data.session.as_ref().map(|v| v.percentage),
                data.weekly.as_ref().map(|v| v.percentage)
            ));
            usage.data = Some(data);
            usage.error = None;
            usage.retry_count = 0;
            usage.auth_watch_snapshot = None;
            interval
        }
        Err(error) => {
            diagnose::log(format!("{provider:?} usage failed: {error:?}"));
            notify = snapshot.is_some()
                && (usage.auth_watch_snapshot.is_none() || usage.force_notify_auth_error);
            usage.error = Some(error);
            usage.auth_watch_snapshot = snapshot;
            usage.retry_count = usage.retry_count.saturating_add(1);
            if usage.auth_watch_snapshot.is_some() {
                interval
            } else {
                RETRY_BASE_MS
                    .saturating_mul(1u32.checked_shl(usage.retry_count - 1).unwrap_or(u32::MAX))
                    .min(interval)
            }
        }
    };
    usage.force_notify_auth_error = usage.refresh_requested;
    usage.next_poll_at = if usage.refresh_requested {
        None
    } else {
        Some(Instant::now() + Duration::from_millis(delay as u64))
    };
    refresh_usage_texts(s);
    drop(state);
    if notify && enabled {
        let (title, body) = match provider {
            Provider::Codex => (
                strings.codex_token_expired_title,
                strings.codex_token_expired_body,
            ),
            Provider::Gemini => localization::gemini_auth_error(language),
        };
        tray::notify_balloon(send_hwnd.to_hwnd(), title, body);
    }
}

pub(super) fn schedule_poll_timer(hwnd: HWND) {
    let state = lock_state();
    let Some(s) = state.as_ref() else { return };
    let delay = s
        .selected_providers()
        .filter_map(|provider| {
            let usage = s.provider(provider);
            if usage.in_flight {
                None
            } else {
                Some(
                    usage
                        .next_poll_at
                        .map(|due| due.saturating_duration_since(Instant::now()))
                        .unwrap_or(Duration::ZERO),
                )
            }
        })
        .min();
    unsafe {
        match delay {
            Some(delay) => {
                SetTimer(
                    hwnd,
                    TIMER_POLL,
                    delay.as_millis().clamp(1000, u32::MAX as u128) as u32,
                    None,
                );
            }
            None => {
                let _ = KillTimer(hwnd, TIMER_POLL);
            }
        }
    }
}

pub(super) fn request_usage_refresh() {
    let mut state = lock_state();
    let Some(s) = state.as_mut() else { return };
    for provider in Provider::ALL {
        if !s.provider_enabled(provider) {
            continue;
        }
        let usage = s.provider_mut(provider);
        usage.refresh_requested = true;
        usage.refreshing = true;
        usage.next_poll_at = None;
        usage.auth_watch_snapshot = None;
        usage.force_notify_auth_error = true;
    }
    refresh_usage_texts(s);
}

pub(super) fn poll_past_resets(send_hwnd: SendHwnd) {
    {
        let mut state = lock_state();
        let Some(s) = state.as_mut() else { return };
        for provider in Provider::ALL {
            if !s.provider_enabled(provider) {
                continue;
            }
            let past_reset = s.selected_pools().any(|pool| {
                pool.provider() == provider && s.pool_data(pool).is_some_and(poller::is_past_reset)
            });
            let usage = s.provider_mut(provider);
            if usage.error.is_none() && past_reset {
                usage.next_poll_at = None;
            }
        }
    }
    do_poll(send_hwnd);
}

pub(super) fn schedule_countdown_timer() {
    let state = lock_state();
    let Some(s) = state.as_ref() else { return };
    let hwnd = s.hwnd.to_hwnd();
    let data: Vec<_> = s
        .selected_pools()
        .filter_map(|pool| {
            let usage = s.provider(pool.provider());
            usage.error.is_none().then_some(s.pool_data(pool)).flatten()
        })
        .collect();
    unsafe {
        if data.is_empty() {
            let _ = KillTimer(hwnd, TIMER_COUNTDOWN);
            let _ = KillTimer(hwnd, TIMER_RESET_POLL);
            return;
        }
        if data.iter().any(|data| poller::is_past_reset(data)) {
            SetTimer(hwnd, TIMER_RESET_POLL, 5_000, None);
        } else {
            let _ = KillTimer(hwnd, TIMER_RESET_POLL);
        }
        let delay = data
            .iter()
            .flat_map(|data| [data.session.as_ref(), data.weekly.as_ref()])
            .flatten()
            .filter_map(|section| poller::time_until_display_change(section.resets_at))
            .min()
            .unwrap_or(Duration::from_secs(60));
        SetTimer(
            hwnd,
            TIMER_COUNTDOWN,
            delay.as_millis().clamp(1000, u32::MAX as u128) as u32,
            None,
        );
    }
}

pub(super) fn check_theme_change() {
    let new_dark = theme::is_dark_mode();
    let changed = {
        let mut state = lock_state();
        if let Some(s) = state.as_mut() {
            if s.is_dark != new_dark {
                s.is_dark = new_dark;
                true
            } else {
                false
            }
        } else {
            false
        }
    };
    if changed {
        render_layered();
    }
}

pub(super) fn check_language_change() {
    if update_language_change() {
        let hwnd = {
            let state = lock_state();
            state.as_ref().map(|app_state| app_state.hwnd.to_hwnd())
        };
        if let Some(hwnd) = hwnd {
            sync_radar_tooltip(hwnd);
        }
        render_layered();
    }
}

pub(super) fn update_display() {
    let mut state = lock_state();
    let s = match state.as_mut() {
        Some(s) => s,
        None => return,
    };

    refresh_usage_texts(s);
}

pub(super) fn suppress_tray_reposition_for(duration: Duration) {
    let mut until = SUPPRESS_TRAY_REPOSITION_UNTIL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    *until = Some(Instant::now() + duration);
}

pub(super) fn tray_reposition_is_suppressed() -> bool {
    let now = Instant::now();
    let mut until = SUPPRESS_TRAY_REPOSITION_UNTIL
        .lock()
        .unwrap_or_else(|e| e.into_inner());

    match *until {
        Some(deadline) if now < deadline => true,
        Some(_) => {
            *until = None;
            false
        }
        None => false,
    }
}

pub(super) fn refresh_usage_texts(state: &mut AppState) {
    let strings = state.language.strings();
    let mode = state.usage_display;
    for provider in Provider::ALL {
        let usage = state.provider_mut(provider);
        if usage.refreshing {
            usage.session_text = "...".to_string();
            usage.weekly_text = "...".to_string();
            usage.third_party_session_text = "...".to_string();
            usage.third_party_weekly_text = "...".to_string();
            continue;
        }
        let placeholder = match usage.error {
            Some(poller::PollError::RequestFailed) => "...",
            Some(_) => "!",
            None => "--",
        };
        let third_party = usage
            .data
            .as_ref()
            .and_then(|data| data.third_party.as_deref());
        for (text, section) in [
            (
                &mut usage.session_text,
                usage.data.as_ref().and_then(|data| data.session.as_ref()),
            ),
            (
                &mut usage.weekly_text,
                usage.data.as_ref().and_then(|data| data.weekly.as_ref()),
            ),
            (
                &mut usage.third_party_session_text,
                third_party.and_then(|data| data.session.as_ref()),
            ),
            (
                &mut usage.third_party_weekly_text,
                third_party.and_then(|data| data.weekly.as_ref()),
            ),
        ] {
            *text = if usage.error.is_none() {
                section
                    .map(|section| poller::format_line(section, strings, mode))
                    .unwrap_or_else(|| placeholder.to_string())
            } else {
                placeholder.to_string()
            };
        }
    }
}

pub(super) fn set_window_title(hwnd: HWND, strings: Strings) {
    unsafe {
        let title = native::wide_str(strings.window_title);
        let _ = SetWindowTextW(hwnd, PCWSTR::from_raw(title.as_ptr()));
    }
}

pub(super) fn show_info_message(hwnd: HWND, title: &str, message: &str) {
    unsafe {
        let title_wide = native::wide_str(title);
        let message_wide = native::wide_str(message);
        let _ = MessageBoxW(
            hwnd,
            PCWSTR::from_raw(message_wide.as_ptr()),
            PCWSTR::from_raw(title_wide.as_ptr()),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

pub(super) fn show_error_message(hwnd: HWND, title: &str, message: &str) {
    unsafe {
        let title_wide = native::wide_str(title);
        let message_wide = native::wide_str(message);
        let _ = MessageBoxW(
            hwnd,
            PCWSTR::from_raw(message_wide.as_ptr()),
            PCWSTR::from_raw(title_wide.as_ptr()),
            MB_OK | MB_ICONERROR,
        );
    }
}

pub(super) fn show_update_prompt(
    hwnd: HWND,
    strings: Strings,
    release: &ReleaseDescriptor,
) -> bool {
    let message = strings
        .update_prompt_now
        .replace("{version}", &release.latest_version);

    unsafe {
        let title_wide = native::wide_str(strings.update_available);
        let message_wide = native::wide_str(&message);
        MessageBoxW(
            hwnd,
            PCWSTR::from_raw(message_wide.as_ptr()),
            PCWSTR::from_raw(title_wide.as_ptr()),
            MB_YESNO | MB_ICONQUESTION,
        ) == IDYES
    }
}

pub(super) fn apply_language_to_state(state: &mut AppState, language_override: Option<LanguageId>) {
    state.language_override = language_override;
    state.language = localization::resolve_language(language_override);
    set_window_title(state.hwnd.to_hwnd(), state.language.strings());
    refresh_usage_texts(state);
}

pub(super) fn update_language_change() -> bool {
    let mut state = lock_state();
    let Some(app_state) = state.as_mut() else {
        return false;
    };

    if app_state.language_override.is_some() {
        return false;
    }

    let new_language = localization::detect_system_language();
    if new_language == app_state.language {
        return false;
    }

    apply_language_to_state(app_state, None);
    true
}
