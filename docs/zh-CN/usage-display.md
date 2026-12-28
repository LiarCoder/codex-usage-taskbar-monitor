[返回中文 README](../../README.md) | [English](../en-US/usage-display.md)

# 用量显示

Codex 用量监控把所选服务返回的限额百分比和重置倒计时显示在 Windows 任务栏中。小工具只展示接口当前提供且在设置中启用的窗口。

## 模型选择

“设置 > 模型显示”位于“用量显示”上方，可选择 ChatGPT，并在 Google Gemini 子菜单中独立勾选“Gemini 模型”和“Claude / GPT 模型”。默认仅选择 ChatGPT，至少保留一个额度池。升级时保留原有 Gemini 模型勾选状态，新增 Claude/GPT 池默认关闭。

- ChatGPT 显示 Codex 配额，不是 ChatGPT 网页聊天用量
- Google Gemini 的两个额度池分别显示 Antigravity 的 Gemini 模型组和 Claude/GPT 模型组配额，不能相加或合并为一个百分比；不包含 Gemini 网页聊天或单独计费的 API 用量
- 已选额度池左右并排显示，`C`、`G`、`T` 分别标识 Codex、Gemini 模型和 Antigravity 的 Claude/GPT 模型池；最多显示三列
- “已使用／剩余”、用量窗口、紧凑模式和刷新频率对所有已选服务统一生效

ChatGPT 与 Google Gemini 独立轮询和重试，一个服务登录失效不会暂停另一个服务的更新。Google Gemini 的两个额度池共享一次查询和同一登录状态，缺失配额会显示无数据。Gemini 支持在关闭 Antigravity 后继续获取配额和刷新访问令牌；登录失效时会提示重新登录。

## 用量窗口

- `7d`：7 天用量窗口
- `5h`：5 小时用量窗口。Codex 已弃用该窗口，当前可能不再返回，因此即使设置中已启用也可能不显示；Gemini 则按接口实际返回的窗口显示

可以在“设置 > 用量窗口”中选择需要显示的窗口。至少会保留一个选项，避免两个窗口同时关闭。

## 已使用与剩余

“设置 > 用量显示”提供两种模式：

- **已使用**：百分比和高亮色块表示已经消耗的用量，这是默认模式
- **剩余**：百分比和高亮色块表示仍可使用的用量

两种模式都会显示距离限额重置的时间，并同步影响任务栏小工具、托盘图标徽标和托盘提示文字。

所有语言统一使用紧凑的 ASCII 倒计时格式，最多显示两个非零单位，例如 `4d17h`、`17h25m`、`25m49s` 或 `49s`。仅显示一个模型时，托盘提示还会显示按 Windows 本地时区格式化的精确重置时间，格式为 `YYYY-MM-DD HH:MM`。

![已使用模式](../images/percentage-bar-in-used-display.png)

![剩余模式](../images/percentage-bar-in-remaining-display.png)

## 紧凑模式

紧凑模式会隐藏分段百分比条，仅保留窗口、百分比和重置倒计时，适合任务栏空间较紧张的场景。

![紧凑模式](../images/compact-mode.png)

## 托盘显示

托盘图标按已选额度池依次优先代表 ChatGPT、Gemini 模型、Claude/GPT 模型。在对应池中，优先使用已启用且可用的 5 小时窗口，否则使用 7 天窗口。托盘提示包含所有已选池的用量；选择三个池时仅列百分比，以适应 Windows 托盘提示的长度限制，倒计时仍显示在任务栏各列中。
