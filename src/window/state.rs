//! Shared in-process state for the taskbar widget.

use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Accessibility::HWINEVENTHOOK;

use crate::core::models::{Provider, UsageData, UsageDisplayMode, UsagePool};
use crate::localization::LanguageId;
use crate::poller::PollError;
use crate::radar::RadarCache;
use crate::updater::{InstallChannel, ReleaseDescriptor};

/// Wrapper to make HWND sendable across threads (safe for PostMessage usage).
#[derive(Clone, Copy)]
pub(super) struct SendHwnd(isize);

unsafe impl Send for SendHwnd {}

impl SendHwnd {
    pub(super) fn from_hwnd(hwnd: HWND) -> Self {
        Self(hwnd.0 as isize)
    }

    pub(super) fn to_hwnd(self) -> HWND {
        HWND(self.0 as *mut _)
    }
}

/// Shared application state.
pub(super) struct AppState {
    pub(super) hwnd: SendHwnd,
    pub(super) taskbar_hwnd: Option<HWND>,
    pub(super) tray_notify_hwnd: Option<HWND>,
    pub(super) win_event_hook: Option<HWINEVENTHOOK>,
    pub(super) is_dark: bool,
    pub(super) embedded: bool,
    pub(super) language_override: Option<LanguageId>,
    pub(super) language: LanguageId,
    pub(super) install_channel: InstallChannel,

    pub(super) show_codex: bool,
    pub(super) show_gemini: bool,
    pub(super) show_gemini_third_party: bool,
    pub(super) codex: ProviderState,
    pub(super) gemini: ProviderState,
    pub(super) usage_display: UsageDisplayMode,
    pub(super) poll_interval_ms: u32,
    pub(super) update_status: UpdateStatus,
    pub(super) last_update_check_unix: Option<u64>,

    pub(super) taskbar_index: usize,
    pub(super) tray_offset: i32,
    pub(super) dragging: bool,
    pub(super) drag_start_mouse_x: i32,
    pub(super) drag_start_client_x: i32,
    pub(super) drag_start_offset: i32,
    pub(super) widget_click_pending: bool,
    pub(super) widget_click_sequence: WidgetClickSequence,

    pub(super) widget_visible: bool,
    pub(super) compact_mode: bool,
    pub(super) show_5hour_window: bool,
    pub(super) show_7day_window: bool,
    pub(super) codex_radar_enabled: bool,
    pub(super) codex_radar_consent_version: u32,
    pub(super) radar: RadarRuntimeState,
    pub(super) radar_tooltip_hwnd: Option<HWND>,
    pub(super) radar_tooltip_text: Vec<u16>,
    pub(super) radar_tooltip_hover_pending: bool,
}

unsafe impl Send for AppState {}

#[derive(Default)]
pub(super) struct WidgetClickSequence {
    count: u8,
    started_at: Option<Instant>,
    anchor_x: i32,
    anchor_y: i32,
}

impl WidgetClickSequence {
    pub(super) fn record(
        &mut self,
        now: Instant,
        x: i32,
        y: i32,
        max_elapsed: Duration,
        max_x_delta: u32,
        max_y_delta: u32,
    ) -> bool {
        let continues_sequence = self.started_at.is_some_and(|started_at| {
            now.saturating_duration_since(started_at) <= max_elapsed
                && x.abs_diff(self.anchor_x) <= max_x_delta
                && y.abs_diff(self.anchor_y) <= max_y_delta
        });
        if !continues_sequence {
            self.count = 1;
            self.started_at = Some(now);
            self.anchor_x = x;
            self.anchor_y = y;
            return false;
        }

        self.count += 1;
        if self.count < 3 {
            return false;
        }

        self.reset();
        true
    }

    pub(super) fn reset(&mut self) {
        self.count = 0;
        self.started_at = None;
    }
}

impl AppState {
    pub(super) fn provider(&self, provider: Provider) -> &ProviderState {
        match provider {
            Provider::Codex => &self.codex,
            Provider::Gemini => &self.gemini,
        }
    }

    pub(super) fn provider_mut(&mut self, provider: Provider) -> &mut ProviderState {
        match provider {
            Provider::Codex => &mut self.codex,
            Provider::Gemini => &mut self.gemini,
        }
    }

    pub(super) fn provider_enabled(&self, provider: Provider) -> bool {
        match provider {
            Provider::Codex => self.show_codex,
            Provider::Gemini => self.show_gemini || self.show_gemini_third_party,
        }
    }

    pub(super) fn selected_providers(&self) -> impl Iterator<Item = Provider> + '_ {
        Provider::ALL
            .into_iter()
            .filter(|provider| self.provider_enabled(*provider))
    }

    pub(super) fn pool_enabled(&self, pool: UsagePool) -> bool {
        match pool {
            UsagePool::Codex => self.show_codex,
            UsagePool::Gemini => self.show_gemini,
            UsagePool::GeminiThirdParty => self.show_gemini_third_party,
        }
    }

    pub(super) fn selected_pools(&self) -> impl Iterator<Item = UsagePool> + '_ {
        UsagePool::ALL
            .into_iter()
            .filter(|pool| self.pool_enabled(*pool))
    }

    pub(super) fn pool_data(&self, pool: UsagePool) -> Option<&UsageData> {
        let data = self.provider(pool.provider()).data.as_ref()?;
        match pool {
            UsagePool::GeminiThirdParty => data.third_party.as_deref(),
            _ => Some(data),
        }
    }

    pub(super) fn pool_texts(&self, pool: UsagePool) -> (&str, &str) {
        let usage = self.provider(pool.provider());
        match pool {
            UsagePool::GeminiThirdParty => (
                &usage.third_party_session_text,
                &usage.third_party_weekly_text,
            ),
            _ => (&usage.session_text, &usage.weekly_text),
        }
    }

    pub(super) fn display_percentage(&self, used_percentage: f64, available: bool) -> f64 {
        display_percentage_for_availability(self.usage_display, used_percentage, available)
    }
}

#[derive(Default)]
pub(super) struct ProviderState {
    pub(super) data: Option<UsageData>,
    pub(super) error: Option<PollError>,
    pub(super) session_text: String,
    pub(super) weekly_text: String,
    pub(super) third_party_session_text: String,
    pub(super) third_party_weekly_text: String,
    pub(super) retry_count: u32,
    pub(super) force_notify_auth_error: bool,
    pub(super) auth_watch_snapshot: Option<String>,
    pub(super) in_flight: bool,
    // Keep one pending manual refresh while a request is already running
    pub(super) refresh_requested: bool,
    pub(super) refreshing: bool,
    pub(super) next_poll_at: Option<Instant>,
}

pub(super) fn display_percentage_for_availability(
    usage_display: UsageDisplayMode,
    used_percentage: f64,
    available: bool,
) -> f64 {
    if available {
        usage_display.display_percentage(used_percentage)
    } else {
        used_percentage.clamp(0.0, 100.0)
    }
}

#[derive(Clone, Debug)]
pub(super) enum UpdateStatus {
    Idle,
    Checking,
    Applying,
    UpToDate,
    Available(ReleaseDescriptor),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RadarStatus {
    Disabled,
    Loading,
    Ready,
    Error,
}

pub(super) struct RadarRuntimeState {
    pub(super) status: RadarStatus,
    pub(super) cache: RadarCache,
    pub(super) displaying_cached_data: bool,
    pub(super) in_flight: bool,
    pub(super) request_generation: u64,
}

static STATE: Mutex<Option<AppState>> = Mutex::new(None);

/// Lock state safely, recovering from a poisoned mutex.
pub(super) fn lock_state() -> MutexGuard<'static, Option<AppState>> {
    STATE.lock().unwrap_or_else(|error| error.into_inner())
}

pub(super) fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widget_click_sequence_triggers_on_third_nearby_click_and_resets() {
        let mut sequence = WidgetClickSequence::default();
        let started_at = Instant::now();
        let max_elapsed = Duration::from_millis(500);

        assert!(!sequence.record(started_at, 100, 100, max_elapsed, 2, 2));
        assert!(!sequence.record(
            started_at + Duration::from_millis(150),
            102,
            98,
            max_elapsed,
            2,
            2,
        ));
        assert!(sequence.record(
            started_at + Duration::from_millis(300),
            99,
            101,
            max_elapsed,
            2,
            2,
        ));
        assert!(!sequence.record(
            started_at + Duration::from_millis(350),
            100,
            100,
            max_elapsed,
            2,
            2,
        ));
    }

    #[test]
    fn widget_click_sequence_restarts_after_timeout_or_distant_click() {
        let mut sequence = WidgetClickSequence::default();
        let started_at = Instant::now();
        let max_elapsed = Duration::from_millis(500);

        assert!(!sequence.record(started_at, 100, 100, max_elapsed, 2, 2));
        assert!(!sequence.record(
            started_at + Duration::from_millis(600),
            100,
            100,
            max_elapsed,
            2,
            2,
        ));
        assert!(!sequence.record(
            started_at + Duration::from_millis(700),
            103,
            100,
            max_elapsed,
            2,
            2,
        ));
        assert!(!sequence.record(
            started_at + Duration::from_millis(800),
            103,
            100,
            max_elapsed,
            2,
            2,
        ));
        assert!(sequence.record(
            started_at + Duration::from_millis(900),
            103,
            100,
            max_elapsed,
            2,
            2,
        ));
    }
}
