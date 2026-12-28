use std::time::SystemTime;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    Codex,
    Gemini,
}

impl Provider {
    pub const ALL: [Self; 2] = [Self::Codex, Self::Gemini];

    pub fn name(self) -> &'static str {
        match self {
            Self::Codex => "ChatGPT",
            Self::Gemini => "Google Gemini",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsagePool {
    Codex,
    Gemini,
    GeminiThirdParty,
}

impl UsagePool {
    pub const ALL: [Self; 3] = [Self::Codex, Self::Gemini, Self::GeminiThirdParty];

    pub fn provider(self) -> Provider {
        match self {
            Self::Codex => Provider::Codex,
            Self::Gemini | Self::GeminiThirdParty => Provider::Gemini,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::GeminiThirdParty => "Gemini Claude/GPT",
            _ => self.provider().name(),
        }
    }

    pub fn short_name(self) -> &'static str {
        match self {
            Self::Codex => "C",
            Self::Gemini => "G",
            Self::GeminiThirdParty => "T",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UsageDisplayMode {
    #[default]
    Used,
    Remaining,
}

impl UsageDisplayMode {
    pub fn display_percentage(self, used_percentage: f64) -> f64 {
        let used_percentage = used_percentage.clamp(0.0, 100.0);
        match self {
            Self::Used => used_percentage,
            Self::Remaining => 100.0 - used_percentage,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct UsageSection {
    pub percentage: f64,
    pub resets_at: Option<SystemTime>,
}

#[derive(Clone, Debug, Default)]
pub struct UsageData {
    pub session: Option<UsageSection>,
    pub weekly: Option<UsageSection>,
    pub third_party: Option<Box<UsageData>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_display_mode_converts_and_clamps_percentages() {
        for (used, expected_used, expected_remaining) in [
            (-5.0, 0.0, 100.0),
            (0.0, 0.0, 100.0),
            (42.0, 42.0, 58.0),
            (100.0, 100.0, 0.0),
            (105.0, 100.0, 0.0),
        ] {
            assert_eq!(
                UsageDisplayMode::Used.display_percentage(used),
                expected_used
            );
            assert_eq!(
                UsageDisplayMode::Remaining.display_percentage(used),
                expected_remaining
            );
        }
    }
}
