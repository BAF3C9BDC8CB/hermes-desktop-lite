# Slash Command Completion (M1) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 把 Lite 的 `/` 命令菜单和路由从硬编码白名单切换为 `commands.catalog` 元数据驱动，补齐 31 条 `desktop=null` 命令，支持别名、retired 提示、按模式的参数校验与 `slash.exec` 的 `type` 指令。

**Architecture:** 在 `src/slash_menu.rs` 新增 `Catalog`/`CommandMeta` 解析（纯函数，可单测），把 `slash_menu.catalogs` 的值从 `Vec<Choice>` 换成 `Catalog`；菜单行由 `desktop` 元数据过滤；`run_local_command` 依次做别名归一、retired 提示、本地动作、元数据路由；`slash_result` 按响应 `type` 分派。`src/app.rs` 只改 `slash_result` 调用签名与未知斜杠拦截。

**Tech Stack:** Rust 2024、GPUI、serde_json、Cargo。

**Spec:** `docs/superpowers/specs/2026-12-21-slash-command-completion-design.md`

## Global Constraints

- 构建/测试一律带 `CARGO_TARGET_DIR=/home/luis/.cache/hermes-desktop-lite-target`（`/data` 是 NTFS）。
- 全量测试命令：`cd /data/myProject/hermes-desktop-lite && CARGO_TARGET_DIR=/home/luis/.cache/hermes-desktop-lite-target cargo test --locked --release`（基线：282 passed / 0 failed / 2 ignored）。
- 不新增 crate 依赖；不改 `Cargo.lock` 版本；不触碰 `mobile/`。
- 每个 task 一个 commit；在分支 `feat/slash-command-completion` 上工作；不 push。
- 用 `git status --short` 确认工作区里没有别人的改动再提交。
- 翻译字符串用现有 `tr()` / `i18n::format_text!` 风格，中文为主。

## Review Focus

- 旧网关响应无 `commands` 元数据时，菜单必须退回现有的 `REMOTE_COMMANDS` 白名单行为，不得变空。
- `desktop` 为 `terminal`/`settings`/`composer-voice`/`messaging`/`hidden` 的命令不得进入 `/` 菜单；`advanced` 只在输入前缀时出现。
- 技能命令（`skill` 标记）与插件/自定义命令的现有展示、排序、`command.dispatch` 路径不得回归。
- `slash.exec` 返回 `type: "send"` 时，`/plan` 等命令生成的 prompt 必须被真正提交，而不是只显示「命令已完成」。
- 未知 `/xxx`（含 `/home/luis/...` 这类路径形态）不能再被当普通消息发给模型；路径形态不拦截。

---

### Task 1: Catalog 元数据模型与解析

**Files:**
- Modify: `src/slash_menu.rs`（新增类型与 `build_catalog`，替换 `catalog_choices`/`remote_choice` 的过滤逻辑）
- Test: `src/slash_menu.rs` 底部新增 `mod catalog_tests`

**Interfaces:**
- Produces:
```rust
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Route { Local, Side(SidePrompt), Exec, LocalOrUnavailable, Skill }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ArgumentMode { Bare, Options, Text, Mixed }

#[derive(Clone, Debug)]
struct CommandMeta {
    route: Route,
    mode: ArgumentMode,
    allowed: Vec<String>,   // 首参白名单（desktop_subcommands 优先，其次 sub）；空 = 不限制
    choices: Vec<String>,   // 补全候选（valid_name 过滤后）
    desktop: Option<String>,
}

#[derive(Default, Clone)]
struct Catalog {
    choices: Vec<Choice>,
    aliases: HashMap<String, String>,   // 小写去斜杠 -> 规范名（去斜杠）
    retired: HashMap<String, String>,   // 小写去斜杠 -> 提示文本
    meta: HashMap<String, CommandMeta>, // 小写规范名（去斜杠）
}

fn build_catalog(response: &Value) -> Catalog
fn catalog_choices(response: &Value) -> Vec<Choice>   // 保留，返回 build_catalog(response).choices
```
- 解析规则：
  - `aliases`：`response["canon"]` 中 key≠value 的条目，两侧都去 `/`、转小写。
  - `retired`：`response["retired"]`，key 去 `/` 转小写，value 为提示文本。
  - `meta`：对 `response["commands"]` 每个 `/x`（含别名）建一条：
    - `route`：`desktop` 为 `Some("advanced")` 或 `None` 时，`slash_exec == true` → `Exec`，否则 `LocalOrUnavailable`；
    - `mode`：`argument_mode == "options"` → `Options`；`"text"` → `Text`；`"mixed"` → `Mixed`；`null`/缺失 → `Bare`；
    - `allowed`：取 `desktop_subcommands`（若有）否则 `response["sub"]["/x"]`；`choices` 为 `allowed` 或 `sub` 中通过 `valid_name` 的项；
    - `desktop` 原样保留；`desktop` 为 `Some(d)` 且 `d != "advanced"` 时该命令不加入 `choices`。
  - 菜单行（`choices`）：
    - 跳过 `LOCAL_COMMANDS` 中的名字与 `!valid_name` 的名字；
    - `User commands` / `Plugin commands` 分类照旧整体作为 `skill=true` 的 `Choice`；
    - `skills` 分类判定照旧（`response["skills"]` 命中的走技能循环）；
    - `SidePrompt::parse(name)`（`btw`/`bg`/`background`）照旧生成 `btw` / `background` 行；
    - `desktop == "advanced"` 的行 `browse = false`，其余 `desktop=None` 的行 `browse = true`；
    - hint：名字在现有 `REMOTE_COMMANDS` 表中的用原中文提示，否则用 `pair[1]`（网关给的本地化描述）；
    - `options`：`meta.choices` 中在 `allowed` 内的项。
  - 技能循环（`response["pairs"]` + `response["skills"]`）与 `choices` 的去重保持原逻辑。
  - **旧网关兜底**：`response.get("commands")` 缺失时，等价旧行为——只保留 `LOCAL_COMMANDS`（由 `collect_slash_rows` 提供）、`REMOTE_COMMANDS` 名单、SidePrompt、扩展命令与技能，`options` 仍按旧 `remote_argument` 过滤 `sub`。

- [ ] **Step 1: 写失败测试**（`catalog_tests`）
```rust
#[test]
fn catalog_offers_desktop_commands_and_hides_non_desktop() {
    let response = json!({
        "categories": [
            {"name": "Session", "pairs": [["/goal", "目标"], ["/compress", "压缩"], ["/quit", "退出"]]},
            {"name": "Configuration", "pairs": [["/fast", "快速"], ["/approvals", "审批"]]}
        ],
        "pairs": [],
        "commands": {
            "/goal": {"argument_mode": "mixed", "desktop": null, "slash_exec": true},
            "/compress": {"argument_mode": "text", "desktop": null, "slash_exec": false},
            "/quit": {"argument_mode": null, "desktop": "terminal", "slash_exec": false},
            "/fast": {"argument_mode": "options", "desktop": "advanced", "slash_exec": true},
            "/approvals": {"argument_mode": "options", "desktop": null, "slash_exec": true,
                           "desktop_subcommands": ["manual", "smart", "off"]}
        },
        "sub": {"/approvals": ["manual", "smart", "off", "bogus"], "/fast": ["fast", "normal"]}
    });
    let catalog = build_catalog(&response);
    let names: Vec<_> = catalog.choices.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["goal", "compress", "approvals", "fast"]);
    assert!(catalog.choices[0].browse);
    assert!(!catalog.choices[3].browse);
    let approvals = &catalog.meta["approvals"];
    assert_eq!(approvals.route, Route::Exec);
    assert_eq!(approvals.mode, ArgumentMode::Options);
    assert_eq!(approvals.allowed, ["manual", "smart", "off"]);
    assert_eq!(catalog.meta["goal"].mode, ArgumentMode::Mixed);
    assert_eq!(catalog.meta["compress"].route, Route::LocalOrUnavailable);
}

#[test]
fn catalog_reads_aliases_and_retired_notices() {
    let response = json!({
        "canon": {"/compact": "/compress", "/compress": "/compress"},
        "retired": {"/snapshot": "`/snapshot` 现在是 `/backup snapshot`。"},
        "commands": {}, "categories": [], "pairs": []
    });
    let catalog = build_catalog(&response);
    assert_eq!(catalog.aliases.get("compact").map(String::as_str), Some("compress"));
    assert!(catalog.retired.contains_key("snapshot"));
}
```
Run: `CARGO_TARGET_DIR=/home/luis/.cache/hermes-desktop-lite-target cargo test --locked --release catalog_tests` → 预期编译失败或断言失败。

- [ ] **Step 2: 实现** `Route` / `ArgumentMode` / `CommandMeta` / `Catalog` / `build_catalog`；`catalog_choices` 改为薄包装；删除旧的 `remote_choice` 过滤逻辑（旧实现保留在一个 `legacy_choices` 辅助函数或直接在 `build_catalog` 的旧网关分支内）。
- [ ] **Step 3: 跑测试** 上述两条通过；再跑一次现有 `side_prompt_tests`（现有的 `catalog_offers_one_text_action_per_advertised_command` 断言 `catalog_choices` 对 `{"pairs": [["/help",""]]}` 为空——保持在旧网关分支）。
- [ ] **Step 4: Commit** `git add src/slash_menu.rs && git commit -m "feat(slash): parse catalog desktop metadata and routes"`

### Task 2: `slash_menu.catalogs` 存 `Catalog`，菜单与执行查询切换到它

**Files:**
- Modify: `src/slash_menu.rs`（`SlashMenu.catalogs` 类型、`slash_response` 存储、`collect_slash_rows` 读 `catalog.choices`、`skill_command` 的 `choices` 查询、`slash_argument`/`run_local_command` 查询）

**Interfaces:**
- `catalogs: VecDeque<(Scope, Catalog)>`
- `slash_response` 中 `lookup.catalog` 时存入 `build_catalog(response)`；非 catalog 时按 name 合并 `Choice` 到现有 `Catalog.choices`（保留 aliases/retired/meta）。
- `slash_menu.rows` 的筛选：`lookup.preserve_draft`、`needs_session`、`unavailable` 侧提示逻辑不变。

- [ ] **Step 1: 写失败测试**：新增 `catalog_menu_tests::advanced_is_hidden_until_typed`——用 `build_catalog` 的 `advanced` 行（`browse=false`）断言空查询过滤掉、`/fa` 查询保留；以及 `catalog` 查找能返回 `meta`。
- [ ] **Step 2: 改类型与调用点**直到编译通过。
- [ ] **Step 3: 跑全量测试** `cargo test --locked --release` → 282+ 通过。
- [ ] **Step 4: Commit** `git commit -m "feat(slash): store full catalog per scope"`

### Task 3: 别名、retired、不可用与未知命令

**Files:**
- Modify: `src/slash_menu.rs`（`run_local_command`、新增纯函数）
- Modify: `src/app.rs`（`send()`：未知斜杠拦截）

**Interfaces:**
```rust
fn resolve_alias(catalog: Option<&Catalog>, name: &str) -> String  // 小写、去斜杠；catalog.aliases 优先，其次现有静态映射
fn retired_notice(catalog: Option<&Catalog>, name: &str) -> Option<String>
fn is_command_shape(text: &str) -> bool  // text.trim_start().starts_with('/') 且 slash_parts 的 name 是 valid_name（不含 '/'）
```
`run_local_command` 顺序：SidePrompt → `resolve_alias` → `retired_notice`（命中：`banner = notice`，清空 composer，返回 true）→ `LOCAL_COMMANDS` 本地动作（含原 `reasoning` 特例与 `title`/`resume`/`save` 参数规则）→ 查 catalog `meta`：
- 无 meta → 返回 false（交给技能路径；仍无技能时由 `send()` 的未知拦截兜底）；
- `meta.desktop` 为 `Some(d)` 且 `d != "advanced"` → `banner = "此命令在桌面端不可用"`，返回 true；
- `meta.route == Route::Exec` → `run_remote_slash(canonical, arg)`，返回 true；
- `meta.route == Route::LocalOrUnavailable` → `banner = "此命令需要桌面端本地处理，当前客户端暂不支持"`，返回 true。
`send()`（`src/app.rs` 2714 起）：在 `run_local_command` 返回 false 且 `skill_command(&text)` 为 `None` 时，若 `is_command_shape(&text)` → `banner = 未知命令提示`，清空 composer 并返回，不再 `send_text`。

- [ ] **Step 1: 写失败测试**：`alias_and_retired_tests` 覆盖 `resolve_alias(Some(&catalog), "compact") == "compress"`、无 catalog 时静态 `"reset" → "new"`、`retired_notice` 命中 `/snapshot`；`is_command_shape("/goal x") == true`、`is_command_shape("/home/luis/x") == false`、`is_command_shape("hello") == false`。
- [ ] **Step 2: 实现**上述函数与 `run_local_command` 分支；`send()` 拦截。
- [ ] **Step 3: 跑全量测试**。
- [ ] **Step 4: Commit** `git commit -m "feat(slash): route by catalog meta with aliases and retired notices"`

### Task 4: 参数校验按 `argument_mode` 与白名单

**Files:**
- Modify: `src/slash_menu.rs`（`run_remote_slash` 的参数校验、新增 `validated_argument`；旧 `remote_argument` 改名为 `legacy_remote_argument` 只用于无 meta 回退）

**Interfaces:**
```rust
fn validated_argument(meta: &CommandMeta, name: &str, arg: &str) -> Option<String>
fn remote_argument_for(&self, command: &str, arg: &str) -> Option<String>
```
规则（`validated_argument`）：
- `arg.trim().is_empty()`：`mode == Bare` → `Some("")`；否则 `Some(if matches!(name, "skills" | "memory") { "pending".into() } else { String::new() })`。
- 非空：`allowed` 非空且首词不在 `allowed` → `None`；`mode == Bare` → `None`；`Options` 首词命中 `allowed`（`allowed` 为空时不限制）→ 原样 `Some(arg)`；`Text`/`Mixed` → `Some(arg)`。
`run_remote_slash` 改为通过 `remote_argument_for`（catalog meta 优先，无 catalog/无 meta 用 `legacy_remote_argument`）；校验失败时 banner 文案保持「此命令只支持菜单中列出的选项」。

- [ ] **Step 1: 写失败测试**：`argument_mode_tests` 覆盖：`skills`+`approve 12` 通过、`skills`+`search x` 失败、`skills`+空参 → `pending`、`memory`+`reject 3` 通过、`goal`+任意文本通过、`status`+非空参数失败、旧网关（`meta` 由旧白名单合成）行为保持。
- [ ] **Step 2: 实现**并接进 `run_remote_slash`。
- [ ] **Step 3: 跑全量测试**。
- [ ] **Step 4: Commit** `git commit -m "feat(slash): validate arguments from catalog mode and subcommands"`

### Task 5: `slash.exec` 响应 `type` 指令处理

**Files:**
- Modify: `src/slash_menu.rs`（`slash_result` 签名加 `window: Option<&mut Window>`；按 `type` 分派）
- Modify: `src/app.rs`（`response()` 调用传 `Some(window)`；`lost()` 传 `None`）

**Interfaces:**
- `pub(super) fn slash_result(&mut self, scope: Scope, command: String, response: &Value, error: Option<&Value>, window: Option<&mut Window>, cx: &mut Context<Self>)`
- 分派：
  - `error` 存在 → 现有 error 文本；
  - `type == "send"`：`message = string(response,"message")`；非空且 `window` 为 Some 且 `self.selected == Some(scope.draft)` → `self.send_text(message, Vec::new(), None, None, window, cx)`；同时把 `notice`（如有）作为命令回执写入；
  - `type == "alias" | "prefill"`：`target`/`message` 写回 composer（`self.composer.update(cx, |field, cx| field.set_value(..))`），并写入回执；
  - 其它/缺省 → 现有 `warning/output/notice` 拼接。
- `send_text` 的 busy/queue 行为不复制，直接复用现有函数；`window` 为 `None` 时退回写入回执文本。

- [ ] **Step 1: 写失败测试**：纯函数 `fn slash_directive(response: &Value) -> SlashDirective`（`Text(String) | Send(String, Option<String>) | Prefill(String)`），覆盖 `{"type":"send","message":"plan prompt","notice":"ok"}` → `Send`；`{"output":"hello"}` → `Text("hello")`。
- [ ] **Step 2: 实现** `slash_directive` 与 `slash_result` 分派；改 `src/app.rs` 两处调用。
- [ ] **Step 3: 跑全量测试**。
- [ ] **Step 4: Commit** `git commit -m "feat(slash): handle slash.exec send and prefill directives"`

### Task 6: 回归与构建验证

**Files:**
- Test: 仅运行，不改代码（如需修 bug 回到对应 task 的 commit）。

- [ ] **Step 1:** `cd /data/myProject/hermes-desktop-lite && CARGO_TARGET_DIR=/home/luis/.cache/hermes-desktop-lite-target cargo test --locked --release` → 全绿（≥287 tests）。
- [ ] **Step 2:** `CARGO_TARGET_DIR=/home/luis/.cache/hermes-desktop-lite-target cargo build --release --locked` → 成功，产物时间戳更新。
- [ ] **Step 3:** 用真实 catalog 样本跑一次解析：`python3 - <<'EOF'` 读 `/home/luis/.hermes/cache/scratch/real-catalog.json` 只是参考，不提交；或用 Rust 测试的 JSON 覆盖。检查 `build_catalog` 对真实字段（`desktop_subcommands`、`canon`、`retired`、无 `sub` 的 `/usage`）不 panic。
- [ ] **Step 4:** 手动冒烟（由主代理做）：`DISPLAY=:0` 启动新构建二进制，输入 `/` 观察行数从 27 → 58，检查 `/goal`、`/approvals smart`、`/compact`、`/quit` 结论。

---

## Self-Review

- Spec coverage: 数据流表（Task 1）、菜单规则（Task 1/2）、路由（Task 3/4）、`type` 指令（Task 5）、别名与 retired（Task 3）、旧网关兜底（Task 1 老分支 + Task 4 `legacy_remote_argument`）、验收（Task 6）。
- 未覆盖：M2 的 17 条本地动作、i18n 新文案的英文镜像（实现时 `tr()` 双语同写）、移动端同步——均在 spec 中明确为非本次范围。
- 类型一致性：`Route`、`ArgumentMode`、`CommandMeta`、`Catalog` 名字在 Task 1–5 一致。
