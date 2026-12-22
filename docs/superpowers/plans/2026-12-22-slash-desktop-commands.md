# 桌面端本地斜杠命令实现（M2）

当前 Lite 客户端在 `/` 菜单里能看到网关 catalog 标为 `desktop=None`、`slash_exec=false` 的命令，
但执行时一律落到 `Route::LocalOrUnavailable`，只弹一句「此命令需要桌面端本地处理，当前客户端暂不支持」。
本文把这些命令按官方桌面端（`apps/desktop/src/.../slash.ts`、`slash-session-commands.ts`、
`slash-desktop-commands.ts`）的语义接到 Lite 已有的能力或网关 RPC 上，并修正路由分类。

## 背景

网关 `gateway/session_commands.py::command_verdict` 会把一批只能由客户端本地执行的命令判为 `refused`，
因此 `commands.catalog` 里这些命令 `slash_exec=false`。官方 Electron 桌面端在
`apps/desktop/src/lib/desktop-slash-commands.ts` 的 `DESKTOP_COMMAND_SPECS` 里给它们各自指派了
`action`（本地动作）或专用 RPC；Ink TUI 走 `ui-tui/src/app/slash/commands/core.ts` 的 canonical 路径。

Lite 没有 Electron 的 overlay / 文件对话框体系，但大多已有对应模块（`rewrite.rs`、`busy_input.rs`、
`followups.rs`、`palette.rs`、`theme.rs`、`voice_wake.rs`、`pet_*.rs`、`session_export.rs` 等），
其余可以通过网关现成 RPC 完成。

## 待处理命令清单

以下 21 条来自真实 catalog（`desktop=None`、`slash_exec≠true`，已排除 `/btw`、`/bg` 两条已有 SidePrompt 路由的命令）。

| 命令 | 官方桌面端做法 | Lite 目标行为 | 依赖 |
| --- | --- | --- | --- |
| `/history` | `session.resume` 取快照后拼文本（user/assistant，跳过 hidden，400 字预览） | 调 `session.resume`，渲染成命令回执文本 | RPC `session.resume` |
| `/retry` | rewind 最后一个用户回合后重发原文本 | 复用 `rewrite.rs` 的 rewind+resend 流程（`RewriteKind` 语义按官方 /retry：回退最后一条用户消息并再次提交） | `rewrite.rs` 现有流程 |
| `/undo [N]` | 回退第 N 新的用户回合，文本放回输入框 | 走 `rewrite.rs` 的 canonical rewind 协议（`session.mutate` operation=`rewind`；legacy 用 `session.undo`）；成功后刷新会话并把被撤销的用户文本填回 composer | `rewrite.rs` / `session.mutate` |
| `/handoff <platform>` | `handoff.request`（session_id + platform），空参提示选平台 | 同上 RPC；空参提示「请指定平台，例如 /handoff telegram」；成功后显示返回的 platform/home_name | RPC `handoff.request` |
| `/compress [focus]` | `session.compress`（可带 `focus_topic`），用返回的 `summary` 行/`removed` 渲染，并用返回 `messages` 替换 transcript | 同上 RPC，长超时；成功刷新会话并把 summary/output 存成回执；`pending`/`lock_held` 原样提示 | RPC `session.compress` |
| `/rollback [list\|diff <n>\|<n> [file] [--all]]` | `rollback.list` / `rollback.diff` / `rollback.restore`，按官方格式渲染；整树恢复后重新拉历史 | 同上 RPC 与参数解析（数字/哈希均可，与官方一致取首词）；恢复成功且 `history_removed` 且无 `file_path` 时刷新会话 | RPC `rollback.*` |
| `/backup [..]` | 桌面只支持 `export`/`import` 原生流程，其余提示用法；`snapshot` 是 CLI-only | 不支持本地归档/快照时返回清晰的中文提示：列出 `hermes profile export|import` / `hermes backup --quick` 的用法（对齐官方/`REFUSAL_HINTS`），不再弹「暂不支持本地处理」 | 无 |
| `/journey [..]` | 打开记忆图谱 overlay | 调 `learning.frames`（cols≈76、rows≈18、frames=1..2）取 `summary`/`legend`/`buckets`/最后一帧文本（剥 ANSI），渲染为文本；失败给出网关错误。`list/delete/edit` 子命令若无法支持，至少 `/journey` 与 `/journey list` 返回可读文本，其余给用法提示 | RPC `learning.frames` |
| `/queue [text]` | 把 text 排到下一回合；空参显示队列数量 | 空参：显示当前会话待发队列数量；带参：复用 `followups.rs` 的本地队列（alternatively busy 时走现有队列逻辑），渲染「已排队：<预览>」 | `followups.rs` |
| `/steer <text>` | 忙碌时 `session.steer`，空闲/失败时落队列 | 复用 `busy_input.rs`：忙碌时走 steer（`session.steer`，回执「已在下一次工具调用后插入」），空闲时落本地队列并提示；空参提示用法 | `busy_input.rs` / `followups.rs` |
| `/palette` | 打开命令面板 | `toggle_palette`（现有 Ctrl+P 面板） | `palette.rs` |
| `/config` | `config.get {key:"full"}`，按白名单投影（display、approvals、paste_collapse_threshold、paste_collapse_char_threshold、voice.record_key/submit_mode），屏蔽敏感 key 与 URL 用户信息 | 同 RPC、同投影规则，输出 YAML 风格文本（无配置时按官方提示默认值） | RPC `config.get` |
| `/timestamps [on\|off\|status]` | 本地开关消息时间戳（持久化），`/history` 与消息头显示 `[HH:MM]` | 在 `settings.display` 增持久化开关；切换后重绘。至少 `/history` 输出与消息行时间前缀受控；`status` 输出「时间戳：开/关」 | `settings.rs` / view |
| `/skin [name]` | 本地切换主题或循环到下一个 | 基于 `theme.rs::Theme::ALL`：空参循环下一个、`/skin <id>` 切换并持久化（`settings.display.theme`）、未知名称列出可用主题（`id` + 名称）；输出当前主题名 | `theme.rs` |
| `/wake [on\|off\|status]` | `wake.status`/`wake.start`/`wake.stop`，带 `surface:"gui"`、`client_capture:true`、`persist:true` | 复用 `voice_wake.rs`：`status` 调 `wake.status` 并渲染监听状态；`on`/`off` 走既有启动/停止逻辑；空参按当前状态切换；失败输出 hint/reason | `voice_wake.rs` |
| `/pet [toggle\|off\|list\|scale <n>\|hatch\|<slug>]` | 本地宠物 UI：开关/列表/缩放/孵化/切换 | 映射 Lite 宠物模块：`toggle`/空参切换显示，`off` 隐藏，`list` 打开宠物设置/图鉴页（`settings_view.rs:270` 的 `pet_gallery_opened` 路径），`scale <n>` 修改现有宠物缩放设置，`hatch` 打开生成入口（若已有），`<slug>` 切换/领养（能用现有 API 就用，否则提示） | `pet_*.rs` / `settings` |
| `/reload [mcp\|skills]` | 官方桌面标记 `advanced` 不提供；但网关有 RPC | 实现 `/reload mcp` → `reload.mcp`（遇 `confirm_required` 时提示 `/reload mcp now` 或 `always` 并二次确认）、`/reload skills` → `skills.reload`，裸 `/reload` 提示用法/依次执行；输出结果文本 | RPC `reload.mcp` / `skills.reload` |
| `/browser [connect\|disconnect\|status]` | `browser.manage`（action/url/session_id）并渲染 `messages`/connected/url | 同上 RPC；`connect` 默认 `http://127.0.0.1:9222`；`status` 显示是否连接与端点 | RPC `browser.manage` |
| `/logs` | 终端专用，桌面端不可用 | 提示「此命令仅在终端（TUI）中可用」，不进入本地 RPC | 无 |
| `/mouse` | 终端专用，桌面端不可用 | 同上 | 无 |
| `/delegation ...` | catalog 中来自 plugin command，`slash.exec` 实际可跑 | 路由修正：catalog `commands` 项没有 `slash_exec` 字段（插件/扩展命令）时按 `Exec` 处理，而不是 `LocalOrUnavailable`；`/delegation` 走 `slash.exec` 正常执行 | `slash_menu.rs` 路由 |

补充：

- `/save`、`/agents`、`/title`、`/branch` 等已是本地命令，不在本次范围。
- `/compact` 是 `/compress` 的别名（`canon`），已由别名解析到 `/compress`，无需单独处理。
- `/reset`、`/fork` 等别名由 `canon` 解析到已存在的本地命令。
- 网关当前版本没有 `session.rewind` RPC；可用的回退/撤销 RPC 是 `session.undo` 与 `session.mutate`（operation=`rewind`，见 `rewrite.rs` 的 canonical 实现）。

## 架构改动

1. 新增 `src/slash_commands.rs`（`mod slash_commands;` 挂到 `app.rs`，使用 `#[path = "slash_commands.rs"] mod slash_commands;` 同现有风格）。
   - 纯函数：参数解析与文本格式化（`config` 投影与脱敏、`rollback` 请求解析与结果格式化、`history` 文本、`skin` 目标解析、`compress` 摘要行、`reload` 子命令解析等），配套单元测试。
   - `Desktop::run_desktop_slash_command(&mut self, command: &str, arg: &str, window: &mut Window, cx: &mut Context<Self>) -> bool`：分发这 19 条命令（不含 SidePrompt/日志鼠标/delegation）。
   - 新增 `Call` 变体（建议单个 `Call::SlashCommand(slash_commands::Pending)` 或按需两三个变体），在 `app.rs` 的 `lost` 与响应分发里处理；错误用 `rpc_error(error)`；成功文本统一用 `self.store_slash_output(self.key(), command, text)` 写入命令回执（草稿态会自动存到 `slash_menu.outputs`）。
   - 需要异步链式调用的命令（`undo` 先取快照再 rewind；`compress` 后刷新会话；`rollback restore` 后刷新）用小状态机，避免阻塞 UI 线程。
2. `src/slash_menu.rs`
   - `command_meta`：`slash_exec` 字段缺失（插件/扩展命令）按 `Exec`；显式 `false` 才 `LocalOrUnavailable`。
   - `run_catalog_command`：`Route::LocalOrUnavailable` 先尝试 `self.run_desktop_slash_command(...)`；返回 false 时才保留原提示（确保 `/logs` `/mouse` 给出终端专用提示）。
   - 确保 Tap 到菜单里不再展示这两条终端专用命令（若当前 catalog 过滤未排除，可复用 `desktop` 字段/名称表隐藏）。
3. `src/settings.rs` / 视图：如实现 `/timestamps`，新增持久化布尔字段与渲染开关（默认关闭，避免改变现有界面行为）。

## 每个 RPC 命令的行为约定

- 没有打开会话 / 会话已断开（`scope.runtime` 为空且命令需要会话）时：提示「请先打开一个会话」或「请等待会话恢复后再执行此命令」，不要发 RPC。
- 所有 RPC 失败：把 `rpc_error(error)`（或 `error.message`）文本写回执，不静默丢弃。
- 草稿标签页（无 runtime）：需要会话的命令同样提示先打开/发送首条消息（与 M1 行为一致）。
- 文本统一简体中文，沿用现有 `tr(...)` / `format_text!` 风格；命令名称保持 `/xxx` 原样。
- 输出必须能在会话内作为命令回执展示（`store_slash_output`），并清空 composer。

## 验收

1. `CARGO_TARGET_DIR=/home/luis/.cache/hermes-desktop-lite-target cargo test --release` 全部通过（新增纯函数测试与路由测试）。
2. `CARGO_TARGET_DIR=/home/luis/.cache/hermes-desktop-lite-target cargo build --release` 通过，无新增 warning 阻塞。
3. 路由层测试覆盖：
   - 插件命令（无 `slash_exec` 字段）→ `Exec`
   - `desktop=advanced` 的 `/reload` 不再落 `LocalOrUnavailable`
   - 草稿会话与已连接会话的菜单一致性保持
4. 提交到 `feat/slash-command-completion` 分支（不 push），不改 `Cargo.toml` / `Cargo.lock`，不动 `main`。

## 非目标

- 不改网关侧 `hermes-agent` 代码。
- 不实现 `/backup export|import` 的归档文件选择器，不实现 `/hatch` 的完整生成向导（若 Lite 已有入口则复用）。
- 不重做记忆图谱图形界面，`/journey` 用文本降级。

## 参考文件

- 官方桌面端：`apps/desktop/src/lib/desktop-slash-commands.ts`、`apps/desktop/src/app/session/hooks/use-prompt-actions/slash.ts`、`slash-session-commands.ts`、`slash-desktop-commands.ts`
- 网关 RPC：`tui_gateway/methods_session.py`（`session.compress`、`session.undo`、`handoff.request`）、`tui_gateway/methods_tools.py`（`rollback.*`、`browser.manage`、`reload.mcp`、`learning.frames`）、`tui_gateway/methods_config.py`（`config.get`）
- Lite 现有模块：`src/slash_menu.rs`、`src/app.rs`、`src/rewrite.rs`、`src/busy_input.rs`、`src/followups.rs`、`src/palette.rs`、`src/theme.rs`、`src/voice_wake.rs`、`src/pet_*.rs`、`src/settings.rs`
