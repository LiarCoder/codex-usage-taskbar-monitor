//! Widget preferences and tray-icon state synchronization.

use std::time::SystemTime;

use super::*;

pub(super) fn save_state_settings() {
    let state = lock_state();
    if let Some(s) = state.as_ref() {
        save_settings(&SettingsFile {
            tray_offset: s.tray_offset,
            taskbar_index: s.taskbar_index,
            poll_interval_ms: s.poll_interval_ms,
            language: s
                .language_override
                .map(|language| language.code().to_string()),
            last_update_check_unix: s.last_update_check_unix,
            widget_visible: s.widget_visible,
            compact_mode: s.compact_mode,
            usage_display: s.usage_display,
            show_codex: s.show_codex,
            show_gemini: s.show_gemini,
            show_gemini_third_party: s.show_gemini_third_party,
            show_5hour_window: s.show_5hour_window,
            show_7day_window: s.show_7day_window,
            codex_radar_enabled: s.codex_radar_enabled,
            codex_radar_consent_version: s.codex_radar_consent_version,
        });
    }
}

fn tray_icon_data_from_state() -> Option<tray::TrayIconData> {
    let state = lock_state();
    let s = state.as_ref()?;
    let strings = s.language.strings();
    let selected: Vec<_> = s.selected_pools().collect();
    let primary = *selected.first()?;
    let usage = s.provider(primary.provider());
    let data = usage
        .error
        .is_none()
        .then_some(s.pool_data(primary))
        .flatten();
    let section = data.and_then(|data| {
        match preferred_tray_window(
            s.show_5hour_window,
            data.session.is_some(),
            s.show_7day_window,
            data.weekly.is_some(),
        ) {
            Some(TrayUsageWindow::Session) => data.session.as_ref(),
            Some(TrayUsageWindow::Weekly) => data.weekly.as_ref(),
            None => None,
        }
    });
    let tooltip = selected
        .iter()
        .map(|pool| {
            let usage = s.provider(pool.provider());
            if usage.refreshing {
                return format!("{}: ...", pool.name());
            }
            let (session_text, weekly_text) = s.pool_texts(*pool);
            if let Some(error) = usage.error {
                let message = if error == poller::PollError::RequestFailed {
                    "..."
                } else {
                    "!"
                };
                return format!("{}: {message}", pool.name());
            }
            let mut windows = Vec::new();
            if let Some(data) = s.pool_data(*pool) {
                for (shown, label, text, section) in [
                    (
                        s.show_5hour_window,
                        "5h",
                        session_text,
                        data.session.as_ref(),
                    ),
                    (s.show_7day_window, "7d", weekly_text, data.weekly.as_ref()),
                ] {
                    if let Some(section) = section.filter(|_| shown) {
                        windows.push(if selected.len() > 1 {
                            if selected.len() > 2 {
                                format!(
                                    "{label}: {:.0}%",
                                    s.usage_display.display_percentage(section.percentage)
                                )
                            } else {
                                format!("{label}: {text}")
                            }
                        } else {
                            format_usage_tooltip_line(label, text, section.resets_at)
                        });
                    }
                }
            }
            if selected.len() > 1 {
                let text = if windows.is_empty() {
                    strings.no_data.to_string()
                } else {
                    windows.join(" | ")
                };
                format!("{}: {text}", pool.name())
            } else {
                let name = if *pool == UsagePool::Codex {
                    strings.codex_model
                } else {
                    pool.name()
                };
                format_tray_tooltip(name, strings.no_data, &windows)
            }
        })
        .collect::<Vec<_>>()
        .join("\r\n");
    Some(tray::TrayIconData {
        used_percent: section.map(|section| section.percentage),
        display_percent: section
            .map(|section| s.usage_display.display_percentage(section.percentage)),
        tooltip,
    })
}

fn format_tray_tooltip(codex_model: &str, no_data: &str, windows: &[String]) -> String {
    if windows.is_empty() {
        format!("{codex_model}: {no_data}")
    } else {
        windows.join("\r\n")
    }
}

fn format_usage_tooltip_line(
    window: &str,
    usage_text: &str,
    resets_at: Option<SystemTime>,
) -> String {
    match resets_at.and_then(native::format_local_date_time) {
        Some(reset_time) => format!("{window}: {usage_text} → {reset_time}"),
        None => format!("{window}: {usage_text}"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TrayUsageWindow {
    Session,
    Weekly,
}

pub(super) fn preferred_tray_window(
    show_5hour_window: bool,
    session_available: bool,
    show_7day_window: bool,
    weekly_available: bool,
) -> Option<TrayUsageWindow> {
    if show_5hour_window && session_available {
        Some(TrayUsageWindow::Session)
    } else if show_7day_window && weekly_available {
        Some(TrayUsageWindow::Weekly)
    } else {
        None
    }
}

pub(super) fn sync_tray_icons(hwnd: HWND) {
    if let Some(icon) = tray_icon_data_from_state() {
        tray::sync(hwnd, &icon);
    }
}

pub(super) fn toggle_widget_visibility(hwnd: HWND) {
    let new_visible = {
        let mut state = lock_state();
        if let Some(s) = state.as_mut() {
            s.widget_visible = !s.widget_visible;
            s.widget_visible
        } else {
            return;
        }
    };
    save_state_settings();
    unsafe {
        if new_visible {
            position_at_taskbar();
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            start_tray_reconciliation(hwnd);
            render_layered();
            sync_radar_tooltip(hwnd);
        } else {
            stop_tray_reconciliation(hwnd);
            pop_radar_tooltip();
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::format_tray_tooltip;

    #[test]
    fn formats_multiple_usage_windows_on_separate_lines_without_model_prefix() {
        let windows = vec!["5h: 83%".to_string(), "7d: 97%".to_string()];

        assert_eq!(
            format_tray_tooltip("Codex", "No data", &windows),
            "5h: 83%\r\n7d: 97%"
        );
    }

    #[test]
    fn formats_single_usage_window_without_a_trailing_line_break() {
        let windows = vec!["5h: 83%".to_string()];

        assert_eq!(format_tray_tooltip("Codex", "No data", &windows), "5h: 83%");
    }

    #[test]
    fn preserves_model_name_for_the_no_data_state() {
        assert_eq!(
            format_tray_tooltip("Codex", "No data", &[]),
            "Codex: No data"
        );
    }
}
