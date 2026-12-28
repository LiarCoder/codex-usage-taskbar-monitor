[中文](../zh-CN/usage-display.md) | [Back to English README](../../README_EN.md)

# Usage display

Codex Usage Monitor places quota percentages and reset countdowns from the selected services directly in the Windows taskbar. The Widget shows only windows that are currently available from the API and enabled in settings.

## Model selection

**Settings > Model Display** appears above Usage Display. Select ChatGPT, or independently select Gemini Models and Claude and GPT models in the Google Gemini submenu. Only ChatGPT is enabled by default, and at least one pool must remain selected. Existing Gemini selections are preserved on upgrade; the new Claude/GPT pool is disabled by default.

- ChatGPT reports Codex quota, rather than ChatGPT web-chat usage
- Google Gemini exposes Antigravity's independent Gemini and Claude/GPT model-group allowances; their percentages are never added or merged, and exclude Gemini web-chat usage and separately billed API usage
- Selected pools appear side by side, with `C` identifying Codex, `G` identifying Gemini models, and `T` identifying Antigravity's Claude/GPT pool, for up to three columns
- Used/Remaining mode, usage windows, Compact Mode, and refresh frequency apply to all selected services

ChatGPT and Google Gemini poll and retry independently, so an authentication failure does not pause the other service. Google's two pools share one query and one sign-in state; missing quota remains unavailable. Gemini can continue fetching quota and refreshing its access token after Antigravity closes. An expired login prompts you to sign in again.

## Usage windows

- `7d`: the 7-day usage window
- `5h`: the 5-hour usage window. Codex has deprecated it and might no longer return it, so it can remain hidden even when enabled; Gemini shows the windows returned by its quota endpoint

Choose the windows to show under **Settings > Usage windows**. At least one option remains selected so both windows cannot be disabled at the same time.

## Used and Remaining

**Settings > Usage Display** provides two modes:

- **Used**: the percentage and highlighted segments represent consumed usage; this is the default
- **Remaining**: the percentage and highlighted segments represent usage still available

Both modes include the time until reset and apply consistently to the taskbar Widget, tray-icon badge, and tray tooltip.

Reset countdowns use the same compact ASCII notation in every language. They show up to two non-zero units, such as `4d17h`, `17h25m`, `25m49s`, or `49s`. With a single service enabled, the tray tooltip also shows the exact reset time in the Windows local time zone, formatted as `YYYY-MM-DD HH:MM`.

![Used mode](../images/percentage-bar-in-used-display.png)

![Remaining mode](../images/percentage-bar-in-remaining-display.png)

## Compact Mode

Compact Mode hides the segmented percentage bar and keeps only the window, percentage, and reset countdown. It is useful when taskbar space is limited.

![Compact Mode](../images/compact-mode.png)

## Tray display

The tray icon prefers the first selected pool in this order: ChatGPT, Gemini models, Claude/GPT models. Within that pool, an enabled and available 5-hour window takes priority, otherwise the 7-day window is used. The tooltip includes every selected pool. With all three selected, it shows percentages only to fit the Windows tooltip length limit; reset countdowns remain visible in the taskbar columns.
