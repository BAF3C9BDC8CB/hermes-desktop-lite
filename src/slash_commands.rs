//! Desktop-local slash commands.
//!
//! Commands the shared gateway refuses as `slash.exec` (or marks desktop-only) are routed
//! here by `slash_menu`: each one either drives an existing Lite capability (themes, pets,
//! wake word, followup queue, rewrite flow) or a dedicated gateway RPC (`session.compress`,
//! `rollback.*`, `config.get`, `learning.frames`, ...). Pure parsing/formatting helpers live
//! above the async state machine so they can be unit-tested without a gpui window.

use std::sync::LazyLock;

use chrono::{DateTime, Local, Utc};
use gpui::{Context, Window};
use regex::Regex;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::i18n::format_text;
use crate::i18n::text as tr;
use crate::pet;
use crate::session::{Row, Session, string, text as content_text};
use crate::settings::{LaunchOptions, Prepared};
use crate::theme::Preset;

use super::{Call, Desktop, rpc_error, settings_view::SettingsPage, slash_menu::Scope};

/// Commands handled by [`Desktop::run_desktop_slash_command`]. Kept in one list so the
/// catalog router and the dispatcher cannot drift apart.
const DESKTOP_COMMANDS: &[&str] = &[
    "history",
    "retry",
    "undo",
    "handoff",
    "compress",
    "rollback",
    "backup",
    "journey",
    "queue",
    "steer",
    "palette",
    "config",
    "timestamps",
    "skin",
    "wake",
    "pet",
    "reload",
    "browser",
    "logs",
    "mouse",
];

pub(super) fn is_desktop_command(name: &str) -> bool {
    let name = name.trim_start_matches('/').to_ascii_lowercase();
    DESKTOP_COMMANDS.contains(&name.as_str())
}

pub(super) fn is_terminal_only_command(name: &str) -> bool {
    matches!(name.trim_start_matches('/').to_ascii_lowercase().as_str(), "logs" | "mouse")
}

#[derive(Clone)]
pub(super) struct Pending {
    scope: Scope,
    command: String,
    step: Step,
}

#[derive(Clone)]
enum Step {
    History,
    Config,
    Compress,
    Handoff { platform: String },
    Rollback { request: RollbackRequest },
    Journey { list: bool },
    JourneyNode(JourneyAction),
    ReloadMcp { always: bool },
    ReloadSkills,
    Browser { action: String },
    Wake(WakeStep),
    Steer { text: String, preview: String },
    UndoCanonical { target_text: String },
    UndoLegacy {
        remaining: usize,
        removed_total: usize,
        target_text: String,
        hint: Option<String>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WakeStep {
    Probe,
    Start,
    Stop,
    Status,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum JourneyAction {
    Detail,
    Delete,
    Edit,
}

// ── Pure parsing / formatting helpers ───────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Eq)]
struct RollbackRequest {
    method: &'static str,
    hash: Option<String>,
    file_path: Option<String>,
    all: bool,
}

/// `/undo [N]`: empty means 1; non-numeric or zero is a usage error, as on the desktop.
fn parse_undo_count(arg: &str) -> Option<usize> {
    let arg = arg.trim();
    if arg.is_empty() {
        return Some(1);
    }
    if !arg.bytes().all(|byte| byte.is_ascii_digit()) || arg.starts_with('0') {
        return None;
    }
    arg.parse::<usize>().ok().filter(|count| *count > 0)
}

/// `/rollback` argument words → the owner verb and its params; `None` is a usage error.
/// Mirrors `rollbackRequest` in the official desktop (the first word may be a number or hash).
fn rollback_request(arg: &str) -> Option<RollbackRequest> {
    let words: Vec<&str> = arg.split_whitespace().collect();
    let all = words.iter().any(|word| *word == "--all");
    let rest: Vec<&str> = words.iter().copied().filter(|word| *word != "--all").collect();
    let first = rest.first().map(|word| word.to_ascii_lowercase()).unwrap_or_default();
    if first.is_empty() || first == "list" || first == "ls" {
        return (rest.len() <= 1 && !all).then_some(RollbackRequest {
            method: "rollback.list",
            hash: None,
            file_path: None,
            all: false,
        });
    }
    if first == "diff" {
        return (rest.len() == 2 && !all).then(|| RollbackRequest {
            method: "rollback.diff",
            hash: Some(rest[1].to_owned()),
            file_path: None,
            all: false,
        });
    }
    let file_path = if rest.len() > 1 {
        let path = rest[1..].join(" ");
        (!path.is_empty()).then_some(path)
    } else {
        None
    };
    Some(RollbackRequest {
        method: "rollback.restore",
        hash: Some(rest[0].to_owned()),
        file_path,
        all,
    })
}

fn format_checkpoints(result: &Value) -> String {
    if result["enabled"] == false {
        return tr("此会话未启用检查点（在 config.yaml 中设置 checkpoints.enabled）。").to_owned();
    }
    let rows = result["checkpoints"].as_array().map_or(&[][..], Vec::as_slice);
    if rows.is_empty() {
        return tr("此工作目录还没有检查点。").to_owned();
    }
    let mut lines = vec![tr("检查点（最新的在前）：").to_owned()];
    for (index, row) in rows.iter().enumerate() {
        let hash: String = string(row, "hash").chars().take(8).collect();
        let timestamp = string(row, "timestamp");
        let message = string(row, "message");
        lines.push(
            format!("{}. {}  {}  {}", index + 1, hash, timestamp, message)
                .trim_end()
                .to_owned(),
        );
    }
    lines.push(String::new());
    lines.push(tr("使用 /rollback <n> [file] 恢复（加 --all 会同时覆盖你自己的修改）；使用 /rollback diff <n> 预览。").to_owned());
    lines.join("\n")
}

fn format_diff(result: &Value) -> String {
    let parts = [string(result, "stat"), string(result, "diff")]
        .into_iter()
        .filter(|part| !part.trim().is_empty())
        .collect::<Vec<_>>();
    if parts.is_empty() {
        tr("自该检查点以来没有更改。").to_owned()
    } else {
        parts.join("\n")
    }
}

fn format_restore(result: &Value) -> String {
    if result["success"] != true {
        let error = string(result, "error").trim();
        let error = if error.is_empty() { tr("未知错误") } else { error };
        return format_text!("回滚失败：{error}", "Rollback failed: {error}");
    }
    let restored = string(result, "restored_to");
    let mut lines = vec![if restored.is_empty() {
        tr("已恢复检查点。").to_owned()
    } else {
        format_text!("已恢复检查点 {restored}。", "Restored checkpoint {restored}.")
    }];
    let reason = string(result, "reason").trim();
    if !reason.is_empty() {
        lines.push(reason.to_owned());
    }
    let removed = result["history_removed"].as_u64().unwrap_or(0);
    if removed > 0 {
        lines.push(format_text!(
            "已从此对话中回退 {removed} 条消息。",
            "Removed {removed} message(s) from this conversation."
        ));
    }
    lines.join("\n")
}

fn history_turns(messages: &[Value]) -> Vec<(String, String, Option<f64>)> {
    let mut turns = Vec::new();
    for row in messages {
        let role = string(row, "role");
        if !matches!(role, "user" | "assistant") {
            continue;
        }
        if row["display_kind"] == "hidden" || row["hidden"] == true {
            continue;
        }
        let value = row
            .get("display_content")
            .filter(|value| !value.is_null())
            .or_else(|| row.get("text").filter(|value| !value.is_null()))
            .unwrap_or(&row["content"]);
        let text = content_text(value);
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        let clipped: String = if text.chars().count() > 400 {
            format!("{}…", text.chars().take(400).collect::<String>())
        } else {
            text.to_owned()
        };
        let role = if role == "user" {
            tr("你").to_owned()
        } else {
            "Hermes".to_owned()
        };
        turns.push((role, clipped, row["timestamp"].as_f64().filter(|at| at.is_finite())));
    }
    turns
}

fn format_history(messages: &Value, timestamps: bool) -> String {
    let rows = messages.as_array().map_or(&[][..], Vec::as_slice);
    let turns = history_turns(rows);
    if turns.is_empty() {
        return tr("还没有消息。").to_owned();
    }
    let mut lines = vec![format_text!(
        "对话历史（{count} 条消息）：",
        "Conversation history ({count} messages):",
        count = turns.len()
    )];
    for (role, text, timestamp) in turns {
        let prefix = if timestamps {
            timestamp
                .and_then(|seconds| DateTime::<Utc>::from_timestamp(seconds.trunc() as i64, 0))
                .map(|at| format!("[{}] ", at.with_timezone(&Local).format("%H:%M")))
                .unwrap_or_default()
        } else {
            String::new()
        };
        lines.push(format!("{prefix}{role}: {text}"));
    }
    lines.join("\n")
}

fn format_compress(result: &Value) -> String {
    if result["status"] == "preview" {
        let lines = result["lines"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|line| !line.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        if !lines.is_empty() {
            return lines;
        }
        let host_output = result["host_ack"]["output"].as_str().unwrap_or_default().trim();
        if !host_output.is_empty() {
            return host_output.to_owned();
        }
    }
    if result["status"] == "pending" {
        let message = string(result, "message").trim();
        return if message.is_empty() {
            tr("压缩仍在后台进行，完成后会更新会话。").to_owned()
        } else {
            message.to_owned()
        };
    }
    if result["lock_held"] == true {
        let message = string(result, "message").trim();
        return if message.is_empty() {
            tr("压缩正在其他地方进行，请稍后再试。").to_owned()
        } else {
            message.to_owned()
        };
    }
    let summary = &result["summary"];
    let headline = string(summary, "headline").trim();
    if !headline.is_empty() {
        let token_line = string(summary, "token_line").trim();
        let note = string(summary, "note").trim();
        return [headline, token_line, note]
            .into_iter()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
    }
    let host_output = result["host_ack"]["output"].as_str().unwrap_or_default().trim();
    if !host_output.is_empty() {
        return host_output.to_owned();
    }
    // Canonical `session.mutate(compress)` receipts carry counts, not the retained transcript.
    if let Some(count) = result["message_count"].as_u64() {
        return format_text!(
            "上下文已压缩，保留 {count} 条消息",
            "Context compressed: {count} messages retained"
        );
    }
    let removed = result["removed"].as_u64().unwrap_or(0);
    if removed > 0 {
        format_text!("已压缩 {removed} 条消息", "Compressed {removed} messages")
    } else {
        tr("没有可压缩的内容").to_owned()
    }
}

fn format_handoff(response: &Value, requested: &str) -> String {
    let platform = Some(string(response, "platform"))
        .filter(|value| !value.trim().is_empty())
        .unwrap_or(requested);
    let home = string(response, "home_name").trim();
    if response["queued"] == true {
        if home.is_empty() {
            format_text!("已排队转接到 {platform}", "Handoff queued for {platform}")
        } else {
            format_text!(
                "已排队转接到 {platform}（{home}）",
                "Handoff queued for {platform} ({home})"
            )
        }
    } else {
        format_text!("已请求转接到 {platform}", "Handoff requested for {platform}")
    }
}

fn format_browser(action: &str, response: &Value) -> String {
    let mut lines: Vec<String> = response["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    match action {
        "status" => {
            let text = if response["connected"] == true {
                let url = Some(string(response, "url"))
                    .filter(|value| !value.is_empty())
                    .unwrap_or("(url unavailable)");
                format_text!("浏览器已连接：{url}", "browser connected: {url}")
            } else {
                tr("浏览器未连接（尝试 /browser connect <url>，或在 config.yaml 中设置 browser.cdp_url）").to_owned()
            };
            lines.push(text);
        }
        "disconnect" => lines.push(tr("浏览器已断开连接").to_owned()),
        _ => {
            if response["connected"] == true {
                let url = Some(string(response, "url"))
                    .filter(|value| !value.is_empty())
                    .unwrap_or("(url unavailable)");
                lines.push("Browser connected to live Chromium-family browser via CDP".to_owned());
                lines.push(format!("Endpoint: {url}"));
                lines.push("next browser tool call will use this CDP endpoint".to_owned());
            } else if lines.is_empty() {
                lines.push(tr("浏览器未连接").to_owned());
            }
        }
    }
    lines.join("\n")
}

fn format_reload_mcp(response: &Value, always: bool) -> String {
    let message = string(response, "message").trim();
    match string(response, "status") {
        "confirm_required" => {
            if message.is_empty() {
                tr("⚠️ /reload mcp 会使提示词缓存失效（下一条消息会重新发送全部输入 token）。回复 `/reload mcp now` 继续，或 `/reload mcp always` 继续并永久不再提示。").to_owned()
            } else {
                message.to_owned()
            }
        }
        "reloaded" => {
            if always {
                format_text!(
                    "MCP 已重新加载，之后不再提示。",
                    "MCP reloaded; this prompt is now off."
                )
            } else if response["coalesced"] == true {
                format_text!("MCP 已重新加载（已合并并发请求）。", "MCP reloaded (coalesced).")
            } else {
                tr("MCP 已重新加载。").to_owned()
            }
        }
        _ => {
            if message.is_empty() {
                tr("重新加载完成。").to_owned()
            } else {
                message.to_owned()
            }
        }
    }
}

fn format_reload_skills(response: &Value) -> String {
    let output = string(response, "output").trim();
    if !output.is_empty() {
        return output.to_owned();
    }
    let result = &response["result"];
    let added = result["added"].as_array().map_or(&[][..], Vec::as_slice);
    let removed = result["removed"].as_array().map_or(&[][..], Vec::as_slice);
    let mut lines = vec!["Reloading skills...".to_owned()];
    if added.is_empty() && removed.is_empty() {
        lines.push("No new skills detected.".to_owned());
    }
    for (label, rows) in [("Added skills:", added), ("Removed skills:", removed)] {
        if !rows.is_empty() {
            lines.push(label.to_owned());
            for row in rows {
                lines.push(format!("  - {}", string(row, "name")));
            }
        }
    }
    let total = result["total"].as_u64().unwrap_or(0);
    lines.push(format!("{total} skill(s) available"));
    lines.join("\n")
}

fn strip_ansi(text: &str) -> String {
    static ESCAPES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\x1b(?:\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\))")
            .expect("terminal escape pattern")
    });
    ESCAPES.replace_all(text, "").into_owned()
}

fn journey_grid(frame: &Value) -> String {
    let rows = frame["grid"].as_array().map_or(&[][..], Vec::as_slice);
    let lines: Vec<String> = rows
        .iter()
        .map(|row| {
            row.as_array()
                .into_iter()
                .flatten()
                .filter_map(|run| run.as_array()?.first()?.as_str())
                .collect::<String>()
        })
        .collect();
    strip_ansi(&lines.join("\n"))
        .lines()
        .map(|line| line.trim_end().to_owned())
        .collect::<Vec<_>>()
        .join("\n")
}

fn journey_legend(response: &Value) -> String {
    let items: Vec<String> = response["legend"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|item| {
            let glyph = string(item, "glyph");
            let label = string(item, "label");
            format!("{glyph} {label}").trim().to_owned()
        })
        .filter(|item| !item.is_empty())
        .collect();
    items.join(" · ")
}

fn format_journey_overview(response: &Value) -> String {
    let count = response["count"].as_u64().unwrap_or(0);
    if count == 0 {
        return tr("还没有学习记录。").to_owned();
    }
    let mut lines = Vec::new();
    for line in response["summary"].as_array().into_iter().flatten() {
        if let Some(line) = line.as_str().filter(|line| !line.trim().is_empty()) {
            lines.push(line.trim().to_owned());
        }
    }
    let legend = journey_legend(response);
    if !legend.is_empty() {
        lines.push(legend);
    }
    let axis = &response["axis"];
    let start = string(axis, "start").trim();
    let end = string(axis, "end").trim();
    if !start.is_empty() || !end.is_empty() {
        lines.push(format!("{start} → {end}"));
    }
    if let Some(frame) = response["frames"].as_array().and_then(|frames| frames.last()) {
        let date = string(frame, "date").trim();
        if !date.is_empty() {
            lines.push(format!("— {date} —"));
        }
        let grid = journey_grid(frame);
        if !grid.trim().is_empty() {
            lines.push(grid);
        }
    }
    if lines.is_empty() {
        tr("还没有学习记录。").to_owned()
    } else {
        lines.join("\n")
    }
}

fn format_journey_list(response: &Value) -> String {
    let buckets = response["buckets"].as_array().map_or(&[][..], Vec::as_slice);
    if buckets.is_empty() {
        return tr("还没有学习记录。").to_owned();
    }
    let mut lines = vec![format_text!(
        "学习时间线（{count} 条记录）：",
        "Learning timeline ({count} entries):",
        count = response["count"].as_u64().unwrap_or(0)
    )];
    for bucket in buckets {
        let label = string(bucket, "label").trim();
        let date = string(bucket, "date").trim();
        let skills = bucket["skills"].as_u64().unwrap_or(0);
        let memories = bucket["memories"].as_u64().unwrap_or(0);
        lines.push(format!(
            "{label} · {date} · {} {skills} · {} {memories}",
            tr("技能"),
            tr("记忆")
        ));
        for node in bucket["nodes"].as_array().into_iter().flatten() {
            let glyph = string(node, "glyph");
            let node_label = string(node, "label").trim();
            let meta = string(node, "meta").trim();
            lines.push(format!("  {glyph} {node_label} — {meta}").trim_end().to_owned());
        }
    }
    lines.join("\n")
}

fn format_journey_node(action: JourneyAction, response: &Value) -> String {
    let ok = response["ok"].as_bool().unwrap_or(false);
    let message = string(response, "message").trim().to_owned();
    if !ok {
        return if message.is_empty() {
            tr("学习节点操作失败，请检查 id 是否存在").to_owned()
        } else {
            message
        };
    }
    match action {
        JourneyAction::Delete => {
            if message.is_empty() {
                tr("已删除该学习节点").to_owned()
            } else {
                message
            }
        }
        JourneyAction::Edit => {
            if message.is_empty() {
                tr("已更新该学习节点").to_owned()
            } else {
                message
            }
        }
        JourneyAction::Detail => {
            let kind = match string(response, "kind") {
                "skill" => tr("技能"),
                "memory" => tr("记忆"),
                _ => tr("节点"),
            };
            let id = string(response, "id").trim();
            let content = string(response, "content").trim_end();
            if id.is_empty() {
                content.to_owned()
            } else if content.is_empty() {
                format!("{kind} · {id}")
            } else {
                format!("{kind} · {id}\n{content}")
            }
        }
    }
}

fn wake_device_label(device: &Value) -> String {
    if !device.is_object() {
        return tr("系统默认").to_owned();
    }
    let selector = device
        .get("selector")
        .and_then(|value| (!value.is_null()).then(|| value.to_string()))
        .unwrap_or_else(|| tr("系统默认").to_owned());
    let name = string(device, "name").trim();
    let name = if name.is_empty() { selector } else { name.to_owned() };
    let hostapi = string(device, "hostapi").trim();
    if hostapi.is_empty() {
        name
    } else {
        format!("{name} ({hostapi})")
    }
}

fn format_wake_status(status: &Value) -> String {
    let listening = status["listening"] == true;
    let phrase = Some(string(status, "phrase"))
        .map(str::trim)
        .filter(|phrase| !phrase.is_empty())
        .unwrap_or("hey hermes");
    let provider = Some(string(status, "provider"))
        .map(str::trim)
        .filter(|provider| !provider.is_empty())
        .unwrap_or("unknown");
    let owner_surface = string(status, "owner_surface").trim();
    let configured_surface = string(status, "configured_surface").trim();
    let surface = if !owner_surface.is_empty() {
        owner_surface
    } else if !configured_surface.is_empty() {
        configured_surface
    } else {
        "auto"
    };
    let mut lines = vec![
        tr("语音唤醒状态").to_owned(),
        format!(
            "{}: {}",
            tr("状态"),
            if listening { tr("正在监听") } else { tr("已关闭") }
        ),
        format!("{}: \"{phrase}\"", tr("唤醒词")),
        format!("{}: {provider}", tr("提供方")),
        format!("{}: {surface}", tr("界面")),
        format!("{}: {}", tr("输入"), wake_device_label(&status["input_device"])),
    ];
    if status["audio_silent"] == true {
        lines.push(format!("{}: {}", tr("音频"), tr("静音")));
    }
    let input_error = string(&status["input_device"], "error").trim();
    if !input_error.is_empty() {
        lines.push(format!("{}: {input_error}", tr("输入错误")));
    }
    let hint = string(status, "hint").trim();
    if !hint.is_empty() {
        lines.push(format!("{}: {hint}", tr("提示")));
    }
    lines.join("\n")
}

fn format_wake_failure(result: &Value) -> String {
    let reason = [string(result, "hint").trim(), string(result, "reason").trim()]
        .into_iter()
        .find(|value| !value.is_empty())
        .unwrap_or(tr("未知错误"));
    format_text!("无法启动语音唤醒：{reason}", "Failed to start wake word: {reason}")
}

fn format_wake_probe_failure(err: &str) -> String {
    format_text!(
        "无法读取语音唤醒状态：{err}",
        "Could not read wake word status: {err}"
    )
}

// ── /skin parsing ───────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Eq)]
enum SkinAction {
    Switch(String),
    List,
    Unknown,
}

fn resolve_skin(current: &str, arg: &str) -> SkinAction {
    let arg = arg.trim();
    if arg.is_empty() || arg.eq_ignore_ascii_case("next") {
        let next = match Preset::ALL
            .iter()
            .position(|preset| preset.id().eq_ignore_ascii_case(current))
        {
            Some(index) => Preset::ALL[(index + 1) % Preset::ALL.len()],
            None => Preset::ALL[1 % Preset::ALL.len()],
        };
        return SkinAction::Switch(next.id().to_owned());
    }
    let lower = arg.to_ascii_lowercase();
    if matches!(lower.as_str(), "list" | "ls" | "status") {
        return SkinAction::List;
    }
    match Preset::named(&lower).or_else(|| {
        Preset::ALL
            .into_iter()
            .find(|preset| preset.name().eq_ignore_ascii_case(arg))
    }) {
        Some(preset) => SkinAction::Switch(preset.id().to_owned()),
        None => SkinAction::Unknown,
    }
}

fn skin_list_text(current: &str) -> String {
    let mut lines = vec![tr("可用主题：").to_owned()];
    for preset in Preset::ALL {
        let marker = if preset.id() == current { "*" } else { " " };
        lines.push(format!("{marker} {:<10} {}", preset.id(), preset.name()));
    }
    lines.push(String::new());
    lines.push(tr("使用 /skin <id> 切换，或 /skin 循环到下一个主题。").to_owned());
    lines.join("\n")
}

fn skin_unknown_text(current: &str, arg: &str) -> String {
    let available = Preset::ALL
        .into_iter()
        .map(|preset| format!("{} ({})", preset.id(), preset.name()))
        .collect::<Vec<_>>()
        .join(", ");
    format_text!(
        "未知主题：{arg}\n可用主题：{available}\n当前主题：{current}",
        "Unknown desktop theme: {arg}\nAvailable: {available}\nCurrent: {current}"
    )
}

// ── /pet parsing ────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
enum PetAction {
    Toggle,
    Off,
    List,
    Scale(Option<f32>),
    Hatch(String),
    Select(String),
}

fn parse_pet_action(arg: &str) -> PetAction {
    let arg = arg.trim();
    let (word, rest) = arg.split_once(char::is_whitespace).unwrap_or((arg, ""));
    let rest = rest.trim();
    match word.to_ascii_lowercase().as_str() {
        "" | "toggle" => PetAction::Toggle,
        "off" => PetAction::Off,
        "list" | "gallery" | "browse" | "all" => PetAction::List,
        "scale" => {
            let value = rest.parse::<f32>().ok().filter(|value| value.is_finite());
            PetAction::Scale(value)
        }
        "hatch" => PetAction::Hatch(rest.to_owned()),
        _ => PetAction::Select(word.to_owned()),
    }
}

// ── queue / steer helpers ───────────────────────────────────────────────────

fn preview_of(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count > max {
        format!("{}…", text.chars().take(max).collect::<String>())
    } else {
        text.to_owned()
    }
}

fn format_queue_count(count: usize) -> String {
    format_text!("{count} 条排队消息", "{count} queued message(s)")
}

fn queue_count(session: Option<&Session>, local: usize) -> usize {
    local + session.map_or(0, |session| session.queued.len())
}

fn backup_usage(arg: &str) -> String {
    let sub = arg.split_whitespace().next().unwrap_or_default().to_ascii_lowercase();
    match sub.as_str() {
        "export" => format_text!(
            "Lite 不支持 /backup export 的本地归档文件选择器。请在终端运行：\n  hermes profile export [name] -o <file>",
            "Lite does not provide the /backup export archive picker. Run in a terminal:\n  hermes profile export [name] -o <file>"
        ),
        "import" => format_text!(
            "Lite 不支持 /backup import 的本地归档文件选择器。请在终端运行：\n  hermes profile import <archive> [--name <name>]",
            "Lite does not provide the /backup import archive picker. Run in a terminal:\n  hermes profile import <archive> [--name <name>]"
        ),
        "snapshot" => format_text!(
            "/backup snapshot 仅在终端可用。请在终端运行：\n  hermes backup --quick",
            "/backup snapshot runs in a terminal only. Run:\n  hermes backup --quick"
        ),
        _ => format_text!(
            "Lite 不支持本地归档或快照。请在终端运行：\n  hermes profile export [name] -o <file>\n  hermes profile import <archive> [--name <name>]\n  hermes backup --quick",
            "Lite does not support local archives or snapshots. Run in a terminal:\n  hermes profile export [name] -o <file>\n  hermes profile import <archive> [--name <name>]\n  hermes backup --quick"
        ),
    }
}

// ── config projection / YAML rendering ──────────────────────────────────────

fn is_secret_config_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase().replace('-', "_");
    if matches!(
        key.as_str(),
        "api_key"
            | "apikey"
            | "key"
            | "auth"
            | "cookie"
            | "token"
            | "access_token"
            | "refresh_token"
            | "id_token"
            | "secret"
            | "client_secret"
            | "password"
            | "passwd"
            | "authorization"
            | "private_key"
            | "bearer"
            | "jwt"
    ) {
        return true;
    }
    ["_api_key", "_token", "_secret", "_password", "_key", "_access_key"]
        .iter()
        .any(|suffix| key.ends_with(suffix))
}

fn strip_userinfo(value: &str) -> String {
    static USERINFO: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)([a-z][a-z\d+.-]*://)[^/?#\s@]*@").expect("url userinfo pattern")
    });
    USERINFO.replace_all(value, "${1}").into_owned()
}

fn scrub_json(value: &Value) -> Value {
    match value {
        Value::String(text) => Value::String(strip_userinfo(text)),
        Value::Array(items) => Value::Array(items.iter().map(scrub_json).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(key, _)| !is_secret_config_key(key))
                .map(|(key, child)| (key.clone(), scrub_json(child)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn projected_config(config: &Value) -> Value {
    let Some(config) = config.as_object() else {
        return json!({});
    };
    let mut out = serde_json::Map::new();
    for key in ["display", "approvals", "paste_collapse_threshold", "paste_collapse_char_threshold"] {
        if let Some(value) = config.get(key) {
            out.insert(key.to_owned(), value.clone());
        }
    }
    if let Some(Value::Object(voice)) = config.get("voice") {
        let mut picked = serde_json::Map::new();
        for key in ["record_key", "submit_mode"] {
            if let Some(value) = voice.get(key) {
                picked.insert(key.to_owned(), value.clone());
            }
        }
        out.insert("voice".to_owned(), Value::Object(picked));
    }
    Value::Object(out)
}

fn scalar_text(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(value) => value.to_string(),
        Value::Number(value) => value.to_string(),
        Value::String(value) => strip_userinfo(value),
        Value::Array(_) | Value::Object(_) => serde_json::to_string(&scrub_json(value)).unwrap_or_default(),
    }
}

fn yaml_lines(value: &Value, indent: &str, path: &str, out: &mut Vec<String>) {
    let Some(map) = value.as_object() else {
        out.push(format!("{indent}{}", scalar_text(value)));
        return;
    };
    for (key, child) in map {
        let full_path = format!("{path}{key}");
        if is_secret_config_key(key) && full_path != "voice.record_key" {
            continue;
        }
        match child {
            Value::Object(object) if !object.is_empty() => {
                out.push(format!("{indent}{key}:"));
                let child_path = format!("{path}{key}.");
                yaml_lines(child, &format!("{indent}  "), &child_path, out);
            }
            Value::Object(_) => {}
            Value::Array(_) => out.push(format!("{indent}{key}: {}", scalar_text(child))),
            other => out.push(format!("{indent}{key}: {}", scalar_text(other))),
        }
    }
}

fn format_config(config: Option<&Value>) -> String {
    let body = config
        .map(projected_config)
        .map(|projected| {
            let mut lines = Vec::new();
            yaml_lines(&projected, "", "", &mut lines);
            lines
        })
        .unwrap_or_default();
    let mut lines = vec![tr("配置（显示、审批、粘贴和语音设置；其他内容不显示）：").to_owned()];
    if body.is_empty() {
        lines.push(tr("（默认值）").to_owned());
    } else {
        lines.extend(body);
    }
    lines.push(String::new());
    lines.push(tr("在“设置”中更改，或在网关主机上用 `hermes config edit` 编辑 config.yaml。").to_owned());
    lines.join("\n")
}

// ── user turn lookup ────────────────────────────────────────────────────────

fn nth_newest_user_turn(session: &Session, turns_back: usize) -> Option<(String, Option<u64>)> {
    let mut seen = 0;
    for (index, row) in session.rows.iter().enumerate().rev() {
        let Row::User(message) = row else {
            continue;
        };
        seen += 1;
        if seen == turns_back {
            return Some((message.raw().to_string(), session.user_row_ids.get(&index).copied()));
        }
    }
    None
}

fn session_params(scope: &Scope) -> Value {
    let mut params = json!({"session_id": scope.runtime});
    if !scope.profile.is_empty() {
        params["profile"] = json!(scope.profile);
    }
    params
}

fn profile_params(scope: &Scope) -> Value {
    let mut params = json!({});
    if !scope.profile.is_empty() {
        params["profile"] = json!(scope.profile);
    }
    params
}

fn format_undo(count: usize, hint: Option<&str>) -> String {
    let undid = format_text!(
        "已撤销 {count} 条消息 — 被移除的消息已放回输入框",
        "Undid {count} message(s) — the removed message is back in the composer."
    );
    match hint.map(str::trim).filter(|hint| !hint.is_empty()) {
        Some(hint) => format!("{undid}\n{hint}"),
        None => undid,
    }
}

impl Desktop {
    fn ensure_slash_session(&mut self, scope: &Scope, command: &str) -> bool {
        let problem = if self.selected.is_none() {
            Some(tr("请先打开一个会话"))
        } else if scope.runtime.is_empty()
            || self
                .sessions
                .get(&scope.draft)
                .is_none_or(|session| !session.attached || session.loading)
        {
            Some(tr("请等待会话恢复后再执行此命令"))
        } else {
            None
        };
        if let Some(problem) = problem {
            self.store_slash_output(scope.draft.clone(), command.to_owned(), problem.to_owned());
            false
        } else {
            true
        }
    }

    fn finish_slash(&mut self, scope: &Scope, command: &str, text: String, cx: &mut Context<Self>) {
        self.store_slash_output(scope.draft.clone(), command.to_owned(), text);
        cx.notify();
    }

    fn slash_call(
        &mut self,
        scope: &Scope,
        command: &str,
        step: Step,
        method: &str,
        params: Value,
    ) -> bool {
        let pending = Pending {
            scope: scope.clone(),
            command: command.to_owned(),
            step,
        };
        if self.call(method, params, Call::SlashCommand(pending)) {
            true
        } else {
            self.store_slash_output(
                scope.draft.clone(),
                command.to_owned(),
                tr("网关请求失败").to_owned(),
            );
            false
        }
    }

    fn enqueue_local_followup(
        &mut self,
        key: &str,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let id = Uuid::new_v4().to_string();
        let prepared = Prepared {
            id: id.clone(),
            text: text.to_owned(),
            legacy: false,
            launch: LaunchOptions::default(),
            files: Vec::new(),
            file_refs: Vec::new(),
            pictures: Default::default(),
            picture_urls: Default::default(),
            staging: true,
            queued: true,
            skill: None,
        };
        self.enqueue_followup(key, prepared, window, cx);
        let queued = self
            .workspace()
            .and_then(|workspace| workspace.followups.get(key))
            .is_some_and(|queue| queue.iter().any(|entry| entry.id == id));
        if queued {
            // An idle session has no next turn to ride on; start the queued prompt now.
            // A busy session leaves it in the queue until the running turn settles.
            self.drain_followups(key, cx);
        }
        queued
    }

    /// Handles desktop-local slash commands. Returns false when the command is not one of ours.
    pub(super) fn run_desktop_slash_command(
        &mut self,
        command: &str,
        arg: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let name = command.trim_start_matches('/').to_ascii_lowercase();
        if !is_desktop_command(&name) {
            return false;
        }
        let scope = self.command_scope();
        self.clear_command_composer(window, cx);
        let command = name.as_str();
        let arg = arg.trim();
        match command {
            "logs" | "mouse" => {
                self.store_slash_output(
                    scope.draft,
                    command.to_owned(),
                    tr("此命令仅在终端（TUI）中可用").to_owned(),
                );
            }
            "backup" => {
                self.store_slash_output(scope.draft, command.to_owned(), backup_usage(arg));
            }
            "palette" => {
                self.toggle_palette(window, cx);
                let text = if self.palette.open {
                    tr("已打开命令面板").to_owned()
                } else {
                    tr("已关闭命令面板").to_owned()
                };
                self.store_slash_output(scope.draft, command.to_owned(), text);
            }
            "skin" => match resolve_skin(&self.settings.display.theme, arg) {
                SkinAction::Switch(id) => {
                    let label = Preset::named(&id).map(|preset| preset.name()).unwrap_or(&id);
                    self.select_theme(&id, window, cx);
                    let text = format_text!(
                        "已切换主题：{label}（{id}）",
                        "Desktop theme switched to {label} ({id})"
                    );
                    self.store_slash_output(scope.draft, command.to_owned(), text);
                }
                SkinAction::List => {
                    let text = skin_list_text(&self.settings.display.theme);
                    self.store_slash_output(scope.draft, command.to_owned(), text);
                }
                SkinAction::Unknown => {
                    let text = skin_unknown_text(&self.settings.display.theme, arg);
                    self.store_slash_output(scope.draft, command.to_owned(), text);
                }
            },
            "timestamps" => {
                let word = arg.to_ascii_lowercase();
                let current = self.settings.display.timestamps;
                let next = match word.as_str() {
                    "on" => Some(true),
                    "off" => Some(false),
                    "" | "toggle" => Some(!current),
                    "status" => None,
                    _ => {
                        self.store_slash_output(
                            scope.draft,
                            command.to_owned(),
                            tr("用法：/timestamps [on|off|status]").to_owned(),
                        );
                        cx.notify();
                        return true;
                    }
                };
                if let Some(next) = next {
                    self.settings.display.timestamps = next;
                    self.persist(cx);
                    self.timeline_raw_count = None;
                    self.sync_list();
                    self.remeasure_transcript();
                }
                let value = next.unwrap_or(current);
                let text = if value {
                    tr("时间戳：开").to_owned()
                } else {
                    tr("时间戳：关").to_owned()
                };
                self.store_slash_output(scope.draft, command.to_owned(), text);
            }
            "history" => {
                if self.ensure_slash_session(&scope, command) {
                    let mut params = session_params(&scope);
                    params["session_id"] = json!(scope.runtime);
                    self.slash_call(&scope, command, Step::History, "session.resume", params);
                }
            }
            "config" => {
                if self.ensure_slash_session(&scope, command) {
                    let mut params = session_params(&scope);
                    params["key"] = json!("full");
                    self.slash_call(&scope, command, Step::Config, "config.get", params);
                }
            }
            "compress" => {
                if !self.ensure_slash_session(&scope, command) {
                    cx.notify();
                    return true;
                }
                let already = self.pending.values().any(|call| {
                    matches!(
                        call,
                        Call::SlashCommand(pending)
                            if pending.scope.draft == scope.draft
                                && matches!(pending.step, Step::Compress)
                    )
                });
                if already {
                    self.store_slash_output(
                        scope.draft,
                        command.to_owned(),
                        tr("正在压缩上下文，请稍候…").to_owned(),
                    );
                } else if self.canonical {
                    // The session-authority route intentionally has no legacy `session.compress`:
                    // desktop clients fence compression as a canonical `session.mutate`.
                    let Some(session) = self.sessions.get(&scope.draft) else {
                        self.store_slash_output(
                            scope.draft,
                            command.to_owned(),
                            tr("请等待会话恢复后再执行此命令").to_owned(),
                        );
                        cx.notify();
                        return true;
                    };
                    let Some(revision) = session.revision else {
                        self.store_slash_output(
                            scope.draft,
                            command.to_owned(),
                            tr("会话状态尚未同步，请稍后再试").to_owned(),
                        );
                        cx.notify();
                        return true;
                    };
                    let focus = arg.trim();
                    let payload = if focus.is_empty() {
                        json!({})
                    } else {
                        json!({"focus": focus})
                    };
                    let mut params = json!({
                        "session_id": scope.runtime,
                        "request_id": Uuid::new_v4().to_string(),
                        "operation": "compress",
                        "expected_revision": revision,
                        "expected_generation": session.generation,
                        "payload": payload,
                    });
                    if !session.profile.is_empty() {
                        params["profile"] = json!(session.profile);
                    }
                    self.slash_call(&scope, command, Step::Compress, "session.mutate", params);
                } else {
                    let mut params = session_params(&scope);
                    let focus = arg.trim();
                    if !focus.is_empty() {
                        params["focus_topic"] = json!(focus);
                    }
                    self.slash_call(&scope, command, Step::Compress, "session.compress", params);
                }
            }
            "handoff" => {
                let platform = arg.trim();
                if platform.is_empty() {
                    self.store_slash_output(
                        scope.draft,
                        command.to_owned(),
                        tr("请指定平台，例如 /handoff telegram").to_owned(),
                    );
                } else if self.ensure_slash_session(&scope, command) {
                    // The response repeats the platform; keep the request text for fallbacks.
                    let mut params = session_params(&scope);
                    params["platform"] = json!(platform);
                    self.slash_call(
                        &scope,
                        command,
                        Step::Handoff {
                            platform: platform.to_owned(),
                        },
                        "handoff.request",
                        params,
                    );
                }
            }
            "rollback" => {
                let Some(request) = rollback_request(arg) else {
                    self.store_slash_output(
                        scope.draft,
                        command.to_owned(),
                        tr("用法：/rollback [list] | diff <n|hash> | <n|hash> [file] [--all]").to_owned(),
                    );
                    cx.notify();
                    return true;
                };
                if !self.ensure_slash_session(&scope, command) {
                    cx.notify();
                    return true;
                }
                let mut params = session_params(&scope);
                if let Some(hash) = &request.hash {
                    params["hash"] = json!(hash);
                }
                if let Some(file_path) = &request.file_path {
                    params["file_path"] = json!(file_path);
                }
                if request.all {
                    params["all"] = json!(true);
                }
                let method = request.method;
                self.slash_call(
                    &scope,
                    command,
                    Step::Rollback { request },
                    method,
                    params,
                );
            }
            "journey" => {
                let mut words = arg.splitn(2, char::is_whitespace);
                let sub = words.next().unwrap_or_default().to_ascii_lowercase();
                let rest = words.next().unwrap_or_default().trim();
                let usage = || {
                    tr("/journey 查看学习时间线，/journey list 列出记录，/journey detail <id> 查看，/journey delete <id> 删除，/journey edit <id> <新内容> 修改")
                };
                match sub.as_str() {
                    "" | "list" | "ls" => {
                        let params = json!({"cols": 76, "rows": 18, "frames": 2});
                        self.slash_call(
                            &scope,
                            command,
                            Step::Journey { list: !sub.is_empty() },
                            "learning.frames",
                            params,
                        );
                    }
                    "detail" | "show" => {
                        let id = rest.split_whitespace().next().unwrap_or_default().trim();
                        if id.is_empty() {
                            self.store_slash_output(scope.draft, command.to_owned(), usage().to_owned());
                        } else {
                            self.slash_call(
                                &scope,
                                command,
                                Step::JourneyNode(JourneyAction::Detail),
                                "learning.detail",
                                json!({"id": id}),
                            );
                        }
                    }
                    "delete" | "rm" => {
                        let id = rest.split_whitespace().next().unwrap_or_default().trim();
                        if id.is_empty() {
                            self.store_slash_output(scope.draft, command.to_owned(), usage().to_owned());
                        } else {
                            self.slash_call(
                                &scope,
                                command,
                                Step::JourneyNode(JourneyAction::Delete),
                                "learning.delete",
                                json!({"id": id}),
                            );
                        }
                    }
                    "edit" => {
                        let mut parts = rest.splitn(2, char::is_whitespace);
                        let id = parts.next().unwrap_or_default().trim();
                        let content = parts.next().unwrap_or_default().trim();
                        if id.is_empty() || content.is_empty() {
                            self.store_slash_output(scope.draft, command.to_owned(), usage().to_owned());
                        } else {
                            self.slash_call(
                                &scope,
                                command,
                                Step::JourneyNode(JourneyAction::Edit),
                                "learning.edit",
                                json!({"id": id, "content": content}),
                            );
                        }
                    }
                    _ => {
                        self.store_slash_output(scope.draft, command.to_owned(), usage().to_owned());
                    }
                }
            }
            "queue" => {
                if !self.ensure_slash_session(&scope, command) {
                    cx.notify();
                    return true;
                }
                let text = arg.trim();
                if text.is_empty() {
                    let local = self
                        .workspace()
                        .and_then(|workspace| workspace.followups.get(&scope.draft))
                        .map_or(0, Vec::len);
                    let session = self.sessions.get(&scope.draft);
                    let text = format_queue_count(queue_count(session, local));
                    self.store_slash_output(scope.draft, command.to_owned(), text);
                } else {
                    let preview = preview_of(text, 50);
                    if self.enqueue_local_followup(&scope.draft, text, window, cx) {
                        let text = format_text!("已排队：“{preview}”", "Queued: “{preview}”");
                        self.store_slash_output(scope.draft, command.to_owned(), text);
                    } else {
                        self.store_slash_output(
                            scope.draft,
                            command.to_owned(),
                            tr("无法将消息加入队列").to_owned(),
                        );
                    }
                }
            }
            "steer" => {
                let text = arg.trim();
                if text.is_empty() {
                    self.store_slash_output(
                        scope.draft,
                        command.to_owned(),
                        tr("用法：/steer <提示>").to_owned(),
                    );
                    cx.notify();
                    return true;
                }
                if !self.ensure_slash_session(&scope, command) {
                    cx.notify();
                    return true;
                }
                let preview = preview_of(text, 50);
                let running = self
                    .sessions
                    .get(&scope.draft)
                    .is_some_and(|session| session.running);
                if !running {
                    if self.enqueue_local_followup(&scope.draft, text, window, cx) {
                        let queued = format_text!(
                            "当前没有进行中的回合 — 已排队到下一回合：“{preview}”",
                            "No active turn — queued for the next turn: “{preview}”"
                        );
                        self.store_slash_output(scope.draft, command.to_owned(), queued);
                    } else {
                        self.store_slash_output(
                            scope.draft,
                            command.to_owned(),
                            tr("无法将消息加入队列").to_owned(),
                        );
                    }
                } else {
                    let mut params = session_params(&scope);
                    params["text"] = json!(text);
                    self.slash_call(
                        &scope,
                        command,
                        Step::Steer {
                            text: text.to_owned(),
                            preview,
                        },
                        "session.steer",
                        params,
                    );
                }
            }
            "retry" => {
                if !self.ensure_slash_session(&scope, command) {
                    cx.notify();
                    return true;
                }
                let text = match self.retry_last_user_message(&scope.draft, window, cx) {
                    Ok(()) => tr("已重新提交上一条消息").to_owned(),
                    Err(error) => error,
                };
                self.store_slash_output(scope.draft, command.to_owned(), text);
            }
            "undo" => {
                let Some(count) = parse_undo_count(arg) else {
                    self.store_slash_output(
                        scope.draft,
                        command.to_owned(),
                        tr("用法：/undo [N]").to_owned(),
                    );
                    cx.notify();
                    return true;
                };
                if !self.ensure_slash_session(&scope, command) {
                    cx.notify();
                    return true;
                }
                let target = self
                    .sessions
                    .get(&scope.draft)
                    .and_then(|session| nth_newest_user_turn(session, count));
                let Some((target_text, row_id)) = target else {
                    self.store_slash_output(
                        scope.draft,
                        command.to_owned(),
                        tr("没有可撤销的内容").to_owned(),
                    );
                    cx.notify();
                    return true;
                };
                if self.workspace().is_some_and(|workspace| {
                    workspace.pending_rewrites.contains_key(&scope.draft)
                        || workspace.pending_submissions.contains_key(&scope.draft)
                }) {
                    self.store_slash_output(
                        scope.draft,
                        command.to_owned(),
                        tr("上一条发送尚未确认，请先处理待确认消息").to_owned(),
                    );
                    cx.notify();
                    return true;
                }
                if self.canonical {
                    let Some(row_id) = row_id else {
                        self.store_slash_output(
                            scope.draft,
                            command.to_owned(),
                            tr("请等待会话恢复后再执行此命令").to_owned(),
                        );
                        cx.notify();
                        return true;
                    };
                    let session = self.sessions.get(&scope.draft);
                    let Some(revision) = session.and_then(|session| session.revision) else {
                        self.store_slash_output(
                            scope.draft,
                            command.to_owned(),
                            tr("请等待会话恢复后再执行此命令").to_owned(),
                        );
                        cx.notify();
                        return true;
                    };
                    let generation = session.map_or(0, |session| session.generation);
                    let mut params = session_params(&scope);
                    params["request_id"] = json!(format!("slash-undo-{}", Uuid::new_v4()));
                    params["operation"] = json!("rewind");
                    params["expected_revision"] = json!(revision);
                    params["expected_generation"] = json!(generation);
                    params["payload"] = json!({"target_message_id": row_id});
                    self.slash_call(
                        &scope,
                        command,
                        Step::UndoCanonical { target_text },
                        "session.mutate",
                        params,
                    );
                } else {
                    let mut params = session_params(&scope);
                    params["intent"] = json!("undo");
                    self.slash_call(
                        &scope,
                        command,
                        Step::UndoLegacy {
                            remaining: count,
                            removed_total: 0,
                            target_text,
                            hint: None,
                        },
                        "session.undo",
                        params,
                    );
                }
            }
            "reload" => {
                let mut words = arg.split_whitespace();
                let sub = words.next().unwrap_or_default().to_ascii_lowercase();
                let mode = words.next().unwrap_or_default().to_ascii_lowercase();
                match sub.as_str() {
                    "mcp" => {
                        let mut params = profile_params(&scope);
                        if !scope.runtime.is_empty() {
                            params["session_id"] = json!(scope.runtime);
                        }
                        let always = mode == "always";
                        if matches!(mode.as_str(), "now" | "always" | "approve" | "once" | "yes") {
                            params["confirm"] = json!(true);
                        }
                        if always {
                            params["always"] = json!(true);
                        }
                        self.slash_call(
                            &scope,
                            command,
                            Step::ReloadMcp { always },
                            "reload.mcp",
                            params,
                        );
                    }
                    "skills" => {
                        let mut params = profile_params(&scope);
                        if !scope.runtime.is_empty() {
                            params["session_id"] = json!(scope.runtime);
                        }
                        self.slash_call(
                            &scope,
                            command,
                            Step::ReloadSkills,
                            "skills.reload",
                            params,
                        );
                    }
                    _ => {
                        self.store_slash_output(
                            scope.draft,
                            command.to_owned(),
                            tr("用法：/reload mcp [now|always] | /reload skills（.env 仅终端可用）").to_owned(),
                        );
                    }
                }
            }
            "browser" => {
                let (raw_action, rest) = arg.split_once(char::is_whitespace).unwrap_or((arg, ""));
                let action = raw_action.trim().to_ascii_lowercase();
                let action = if action.is_empty() { "status".to_owned() } else { action };
                if !matches!(action.as_str(), "connect" | "disconnect" | "status") {
                    self.store_slash_output(
                        scope.draft,
                        command.to_owned(),
                        tr("用法：/browser [connect|disconnect|status] [url] · 可持久化设置 config.yaml 的 browser.cdp_url").to_owned(),
                    );
                    cx.notify();
                    return true;
                }
                if !self.ensure_slash_session(&scope, command) {
                    cx.notify();
                    return true;
                }
                let mut params = session_params(&scope);
                params["action"] = json!(action);
                if action == "connect" {
                    let url = rest.trim();
                    let url = if url.is_empty() { "http://127.0.0.1:9222" } else { url };
                    params["url"] = json!(url);
                }
                self.slash_call(
                    &scope,
                    command,
                    Step::Browser {
                        action: action.clone(),
                    },
                    "browser.manage",
                    params,
                );
            }
            "wake" => {
                let requested = arg.to_ascii_lowercase();
                let params = json!({"client_capture": true, "surface": "gui"});
                match requested.as_str() {
                    "status" => {
                        self.slash_call(&scope, command, Step::Wake(WakeStep::Status), "wake.status", params);
                    }
                    "" => {
                        self.slash_call(&scope, command, Step::Wake(WakeStep::Probe), "wake.status", params);
                    }
                    "on" => {
                        let params = json!({"surface": "gui", "client_capture": true, "persist": true});
                        self.slash_call(&scope, command, Step::Wake(WakeStep::Start), "wake.start", params);
                    }
                    "off" => {
                        let params = json!({"persist": true});
                        self.slash_call(&scope, command, Step::Wake(WakeStep::Stop), "wake.stop", params);
                    }
                    _ => {
                        self.store_slash_output(
                            scope.draft,
                            command.to_owned(),
                            tr("用法：/wake [on|off|status]").to_owned(),
                        );
                    }
                }
            }
            "pet" => match parse_pet_action(arg) {
                PetAction::Toggle => {
                    let show = !self.settings.display.pet.show;
                    self.pet_set_shown(show, cx);
                    let text = if show {
                        tr("宠物已显示").to_owned()
                    } else {
                        tr("宠物已隐藏").to_owned()
                    };
                    self.store_slash_output(scope.draft, command.to_owned(), text);
                }
                PetAction::Off => {
                    self.pet_set_shown(false, cx);
                    self.store_slash_output(
                        scope.draft,
                        command.to_owned(),
                        tr("宠物已隐藏").to_owned(),
                    );
                }
                PetAction::List => {
                    self.open_settings(SettingsPage::Pet, window, cx);
                    self.store_slash_output(
                        scope.draft,
                        command.to_owned(),
                        tr("已打开宠物图鉴").to_owned(),
                    );
                }
                PetAction::Scale(value) => {
                    let Some(value) = value else {
                        self.store_slash_output(
                            scope.draft,
                            command.to_owned(),
                            tr("用法：/pet scale <factor>  (e.g. /pet scale 0.5)").to_owned(),
                        );
                        cx.notify();
                        return true;
                    };
                    let scale = ((value * 100.).round() / 100.).clamp(pet::MIN_SCALE, pet::MAX_SCALE);
                    self.pet_resize_to(scale, cx);
                    let text = format_text!("宠物缩放：{scale}", "Pet scale: {scale}");
                    self.store_slash_output(scope.draft, command.to_owned(), text);
                }
                PetAction::Hatch(concept) => {
                    self.pet_open_generator(window, cx);
                    self.pet_generator_seed(&concept, window, cx);
                    self.store_slash_output(
                        scope.draft,
                        command.to_owned(),
                        tr("已打开宠物生成器").to_owned(),
                    );
                }
                PetAction::Select(slug) => {
                    if self.out.is_none() {
                        self.store_slash_output(
                            scope.draft,
                            command.to_owned(),
                            tr("请先连接网关").to_owned(),
                        );
                    } else if self.pet.gallery.loaded
                        && !self.pet.gallery.unsupported
                        && !self.pet.gallery.pets.iter().any(|entry| entry.slug == slug)
                    {
                        let text = format_text!(
                            "未找到宠物 {slug}，使用 /pet list 查看可用宠物",
                            "No pet named {slug}; use /pet list to see available pets"
                        );
                        self.store_slash_output(scope.draft, command.to_owned(), text);
                    } else {
                        self.pet_select(slug.clone(), cx);
                        let text = format_text!("正在切换到宠物：{slug}", "Switching to pet: {slug}");
                        self.store_slash_output(scope.draft, command.to_owned(), text);
                    }
                }
            },
            _ => unreachable!(),
        }
        cx.notify();
        true
    }

    pub(super) fn slash_command_lost(&mut self, pending: Pending, cx: &mut Context<Self>) {
        let Pending { scope, command, step } = pending;
        if matches!(step, Step::UndoLegacy { removed_total, .. } if removed_total > 0) {
            self.attach(&scope.draft, true);
        }
        self.store_slash_output(
            scope.draft,
            command,
            tr("未收到网关确认").to_owned(),
        );
        cx.notify();
    }

    pub(super) fn slash_command_response(
        &mut self,
        pending: Pending,
        response: &Value,
        error: Option<&Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Pending { scope, command, step } = pending;
        match step {
            Step::History => {
                let text = if let Some(error) = error {
                    rpc_error(error)
                } else {
                    let empty = Value::Null;
                    let messages = response.get("messages").unwrap_or(&empty);
                    format_history(messages, self.settings.display.timestamps)
                };
                self.finish_slash(&scope, &command, text, cx);
            }
            Step::Config => {
                let text = if let Some(error) = error {
                    rpc_error(error)
                } else {
                    format_config(response.get("config"))
                };
                self.finish_slash(&scope, &command, text, cx);
            }
            Step::Compress => {
                if let Some(error) = error {
                    self.finish_slash(&scope, &command, rpc_error(error), cx);
                } else {
                    let pending = response["status"] == "pending";
                    let lock_held = response["lock_held"] == true;
                    let text = format_compress(response);
                    if !pending && !lock_held {
                        self.attach(&scope.draft, true);
                    }
                    self.finish_slash(&scope, &command, text, cx);
                }
            }
            Step::Handoff { platform } => {
                let text = if let Some(error) = error {
                    rpc_error(error)
                } else {
                    format_handoff(response, &platform)
                };
                self.finish_slash(&scope, &command, text, cx);
            }
            Step::Rollback { request } => {
                if let Some(error) = error {
                    self.finish_slash(&scope, &command, rpc_error(error), cx);
                } else {
                    let text = match request.method {
                        "rollback.list" => format_checkpoints(response),
                        "rollback.diff" => format_diff(response),
                        _ => {
                            let text = format_restore(response);
                            let removed = response["history_removed"].as_u64().unwrap_or(0);
                            if response["success"] == true
                                && removed > 0
                                && request.file_path.is_none()
                            {
                                self.attach(&scope.draft, true);
                            }
                            text
                        }
                    };
                    self.finish_slash(&scope, &command, text, cx);
                }
            }
            Step::Journey { list } => {
                let text = if let Some(error) = error {
                    rpc_error(error)
                } else if list {
                    format_journey_list(response)
                } else {
                    format_journey_overview(response)
                };
                self.finish_slash(&scope, &command, text, cx);
            }
            Step::JourneyNode(action) => {
                let text = if let Some(error) = error {
                    rpc_error(error)
                } else {
                    format_journey_node(action, response)
                };
                self.finish_slash(&scope, &command, text, cx);
            }
            Step::ReloadMcp { always } => {
                let text = if let Some(error) = error {
                    rpc_error(error)
                } else {
                    format_reload_mcp(response, always)
                };
                self.finish_slash(&scope, &command, text, cx);
            }
            Step::ReloadSkills => {
                let text = if let Some(error) = error {
                    rpc_error(error)
                } else {
                    format_reload_skills(response)
                };
                self.finish_slash(&scope, &command, text, cx);
            }
            Step::Browser { action } => {
                let text = if let Some(error) = error {
                    rpc_error(error)
                } else {
                    format_browser(&action, response)
                };
                self.finish_slash(&scope, &command, text, cx);
            }
            Step::Wake(stage) => {
                self.handle_wake_response(&scope, &command, stage, response, error, cx);
            }
            Step::Steer { text, preview } => {
                let accepted = error.is_none() && response["status"] == "queued";
                if accepted {
                    let message = format_text!(
                        "引导已排队 — 将在下一次工具调用后送达：“{preview}”",
                        "Steer queued — injected after the next tool call: “{preview}”"
                    );
                    self.finish_slash(&scope, &command, message, cx);
                } else if self.enqueue_local_followup(&scope.draft, &text, window, cx) {
                    let message = format_text!(
                        "引导被拒绝 — 没有进行中的回合，已排队到下一回合：“{preview}”",
                        "Steer rejected — no active turn, queued for the next turn: “{preview}”"
                    );
                    self.finish_slash(&scope, &command, message, cx);
                } else {
                    self.finish_slash(&scope, &command, tr("无法将消息加入队列").to_owned(), cx);
                }
            }
            Step::UndoCanonical { target_text } => {
                self.handle_undo_canonical(&scope, &command, target_text, response, error, window, cx);
            }
            Step::UndoLegacy {
                remaining,
                removed_total,
                target_text,
                hint,
            } => {
                self.handle_undo_legacy(
                    &scope,
                    &command,
                    remaining,
                    removed_total,
                    target_text,
                    hint,
                    response,
                    error,
                    window,
                    cx,
                );
            }
        }
    }

    fn handle_wake_response(
        &mut self,
        scope: &Scope,
        command: &str,
        stage: WakeStep,
        response: &Value,
        error: Option<&Value>,
        cx: &mut Context<Self>,
    ) {
        if let Some(error) = error {
            let text = match stage {
                WakeStep::Probe | WakeStep::Status => format_wake_probe_failure(&rpc_error(error)),
                WakeStep::Start | WakeStep::Stop => rpc_error(error),
            };
            self.finish_slash(scope, command, text, cx);
            return;
        }
        match stage {
            WakeStep::Probe => {
                let listening = response["listening"] == true;
                if listening {
                    self.slash_call(
                        scope,
                        command,
                        Step::Wake(WakeStep::Stop),
                        "wake.stop",
                        json!({"persist": true}),
                    );
                } else {
                    self.slash_call(
                        scope,
                        command,
                        Step::Wake(WakeStep::Start),
                        "wake.start",
                        json!({"surface": "gui", "client_capture": true, "persist": true}),
                    );
                }
            }
            WakeStep::Start => {
                if response["started"] != true {
                    let text = format_wake_failure(response);
                    self.finish_slash(scope, command, text, cx);
                } else {
                    self.wake_slash_started(response, cx);
                    self.slash_call(
                        scope,
                        command,
                        Step::Wake(WakeStep::Status),
                        "wake.status",
                        json!({"client_capture": true, "surface": "gui"}),
                    );
                }
            }
            WakeStep::Stop => {
                self.wake_slash_stopped(cx);
                self.slash_call(
                    scope,
                    command,
                    Step::Wake(WakeStep::Status),
                    "wake.status",
                    json!({"client_capture": true, "surface": "gui"}),
                );
            }
            WakeStep::Status => {
                let text = format_wake_status(response);
                self.finish_slash(scope, command, text, cx);
            }
        }
    }

    fn prefill_after_undo(&mut self, scope: &Scope, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if text.trim().is_empty() || self.selected.as_deref() != Some(scope.draft.as_str()) {
            return;
        }
        self.composer
            .update(cx, |field, cx| field.set_value(text, window, cx));
        self.draft_changed(cx);
    }

    fn handle_undo_canonical(
        &mut self,
        scope: &Scope,
        command: &str,
        target_text: String,
        response: &Value,
        error: Option<&Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(error) = error {
            self.finish_slash(scope, command, rpc_error(error), cx);
            return;
        }
        let count = response["rewound_count"].as_u64().unwrap_or(0) as usize;
        if count == 0 || response["status"] == "nothing" {
            self.finish_slash(scope, command, tr("没有可撤销的内容").to_owned(), cx);
            return;
        }
        let response_text = response["target_message"]["content"]
            .as_str()
            .map(str::to_owned)
            .filter(|text| !text.trim().is_empty());
        let text = response_text.unwrap_or(target_text);
        self.attach(&scope.draft, true);
        self.prefill_after_undo(scope, &text, window, cx);
        let hint = response["undo_hint"]["text"].as_str();
        self.finish_slash(scope, command, format_undo(count, hint), cx);
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_undo_legacy(
        &mut self,
        scope: &Scope,
        command: &str,
        remaining: usize,
        removed_total: usize,
        target_text: String,
        hint: Option<String>,
        response: &Value,
        error: Option<&Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(error) = error {
            if removed_total > 0 {
                self.attach(&scope.draft, true);
                let mut text = rpc_error(error);
                text.push('\n');
                text.push_str(&format_undo(removed_total, hint.as_deref()));
                self.finish_slash(scope, command, text, cx);
            } else {
                self.finish_slash(scope, command, rpc_error(error), cx);
            }
            return;
        }
        let removed = response["removed"].as_u64().unwrap_or(0) as usize;
        let total = removed_total + removed;
        let hint = response["undo_hint"]["text"]
            .as_str()
            .map(str::to_owned)
            .filter(|value| !value.trim().is_empty())
            .or(hint);
        if removed > 0 && remaining > 1 {
            let mut params = session_params(scope);
            params["intent"] = json!("undo");
            self.slash_call(
                scope,
                command,
                Step::UndoLegacy {
                    remaining: remaining - 1,
                    removed_total: total,
                    target_text,
                    hint,
                },
                "session.undo",
                params,
            );
            return;
        }
        if total == 0 {
            self.finish_slash(scope, command, tr("没有可撤销的内容").to_owned(), cx);
            return;
        }
        self.attach(&scope.draft, true);
        self.prefill_after_undo(scope, &target_text, window, cx);
        self.finish_slash(scope, command, format_undo(total, hint.as_deref()), cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_count_parses_positive_numbers_only() {
        assert_eq!(parse_undo_count(""), Some(1));
        assert_eq!(parse_undo_count(" 3 "), Some(3));
        assert_eq!(parse_undo_count("0"), None);
        assert_eq!(parse_undo_count("abc"), None);
        assert_eq!(parse_undo_count("-1"), None);
    }

    #[test]
    fn rollback_arguments_match_the_desktop_grammar() {
        let list = rollback_request("").expect("bare is list");
        assert_eq!(list.method, "rollback.list");
        assert_eq!(list.hash, None);
        assert!(list.file_path.is_none());
        assert!(!list.all);
        assert_eq!(rollback_request("ls").map(|r| r.method), Some("rollback.list"));
        assert!(rollback_request("list --all").is_none());

        let diff = rollback_request("diff abc123").expect("diff with hash");
        assert_eq!(diff.method, "rollback.diff");
        assert_eq!(diff.hash.as_deref(), Some("abc123"));
        assert!(rollback_request("diff").is_none());
        assert!(rollback_request("diff abc --all").is_none());

        let restore = rollback_request("3 src/main.rs --all").expect("restore");
        assert_eq!(restore.method, "rollback.restore");
        assert_eq!(restore.hash.as_deref(), Some("3"));
        assert_eq!(restore.file_path.as_deref(), Some("src/main.rs"));
        assert!(restore.all);

        let simple = rollback_request("abc").expect("hash only");
        assert_eq!(simple.hash.as_deref(), Some("abc"));
        assert!(simple.file_path.is_none());
        assert!(!simple.all);
    }

    #[test]
    fn checkpoint_and_restore_texts_are_readable() {
        let disabled = format_checkpoints(&json!({"enabled": false, "checkpoints": []}));
        assert!(disabled.contains("未启用检查点"));
        let empty = format_checkpoints(&json!({"enabled": true, "checkpoints": []}));
        assert!(empty.contains("还没有检查点"));
        let list = format_checkpoints(&json!({
            "enabled": true,
            "checkpoints": [
                {"hash": "abcdef123456", "timestamp": "2026-01-01 10:00", "message": "before edit"}
            ]
        }));
        assert!(list.contains("1. abcdef12  2026-01-01 10:00  before edit"));
        assert!(list.contains("/rollback diff"));

        let failed = format_restore(&json!({"success": false, "error": "denied"}));
        assert!(failed.contains("回滚失败：denied"));
        let restored = format_restore(&json!({
            "success": true,
            "restored_to": "abc",
            "reason": "kept hand edits",
            "history_removed": 2
        }));
        assert!(restored.contains("已恢复检查点 abc。"));
        assert!(restored.contains("kept hand edits"));
        assert!(restored.contains("回退 2 条消息"));

        assert!(format_diff(&json!({"stat": "1 file changed", "diff": "+x"})).contains("+x"));
        assert!(format_diff(&json!({})).contains("没有更改"));
    }

    #[test]
    fn history_skips_hidden_rows_and_prefers_display_content() {
        let messages = json!([
            {"role": "user", "content": "hi", "timestamp": 1_700_000_000.0},
            {"role": "assistant", "content": "hidden", "display_kind": "hidden"},
            {"role": "system", "content": "system note"},
            {"role": "tool", "content": "tool output"},
            {"role": "assistant", "content": "visible"},
            {"role": "user", "content": "raw", "display_content": "shown"},
            {"role": "assistant", "content": "x".repeat(450)}
        ]);
        let text = format_history(&messages, false);
        assert!(text.contains("对话历史（4 条消息）："));
        assert!(text.contains("你: hi"));
        assert!(text.contains("Hermes: visible"));
        assert!(text.contains("你: shown"));
        assert!(!text.contains("raw"));
        assert!(!text.contains("hidden"));
        assert!(!text.contains("system note"));
        assert!(!text.contains("tool output"));
        assert!(text.contains('…'));
        let stamped = format_history(&messages, true);
        let stamped_line = stamped.lines().find(|line| line.contains("你: hi")).unwrap();
        assert!(stamped_line.starts_with('['), "{stamped_line}");
        assert!(stamped_line.contains("] 你: hi"));
        assert!(format_history(&json!([]), false).contains("还没有消息"));
    }

    #[test]
    fn compress_text_covers_pending_lock_summary_and_removed() {
        assert!(format_compress(&json!({"status": "pending", "message": "still working"}))
            .contains("still working"));
        assert!(format_compress(&json!({"lock_held": true, "message": "busy lock"}))
            .contains("busy lock"));
        assert!(format_compress(&json!({"lock_held": true})).contains("压缩正在其他地方进行"));
        let summary = format_compress(&json!({
            "status": "compressed",
            "summary": {
                "headline": "Compressed 12 messages",
                "token_line": "12,000 → 3,000 tokens",
                "note": "summary saved"
            }
        }));
        assert_eq!(
            summary,
            "Compressed 12 messages\n12,000 → 3,000 tokens\nsummary saved"
        );
        assert!(format_compress(&json!({"removed": 3})).contains("已压缩 3 条消息"));
        assert!(format_compress(&json!({"removed": 0})).contains("没有可压缩的内容"));
        assert!(format_compress(&json!({"host_ack": {"output": "done on host"}}))
            .contains("done on host"));
        let preview = format_compress(&json!({
            "status": "preview",
            "lines": ["would compress 8 messages", "12,000 → 4,000 tokens"]
        }));
        assert!(preview.contains("would compress 8 messages"));
        assert!(preview.contains("12,000 → 4,000 tokens"));
        assert!(format_compress(&json!({
            "operation": "compress",
            "revision": 9,
            "message_count": 5
        }))
        .contains("上下文已压缩，保留 5 条消息"));
        let noop = format_compress(&json!({
            "status": "noop",
            "summary": {"headline": "No changes from compression"}
        }));
        assert!(noop.contains("No changes from compression"));
    }

    #[test]
    fn config_projection_keeps_only_allowlisted_sections_and_scrubs_secrets() {
        let config = json!({
            "display": {
                "theme": "dark",
                "api_key": "sk-secret",
                "web_url": "https://alice:pw@example.com/x",
                "list": ["https://bob:pw@example.org/a", "plain"]
            },
            "approvals": {"mode": "smart", "token": "approval-token", "mcp_reload_confirm": true},
            "paste_collapse_threshold": 12,
            "paste_collapse_char_threshold": 500,
            "voice": {"record_key": "ctrl+space", "submit_mode": "enter", "secret": "voice-secret"},
            "gateway": {"token": "gateway-secret"},
            "base_url": "https://user:pass@api.example.com"
        });
        let text = format_config(Some(&config));
        assert!(text.contains("display:"));
        assert!(text.contains("theme: dark"));
        assert!(text.contains("web_url: https://example.com/x"));
        assert!(!text.contains("alice:pw"));
        assert!(!text.contains("bob:pw"));
        assert!(!text.contains("approval-token"));
        assert!(!text.contains("voice-secret"));
        assert!(!text.contains("gateway-secret"));
        assert!(!text.contains("gateway:"));
        assert!(!text.contains("base_url"));
        assert!(text.contains("voice:"));
        assert!(text.contains("record_key: ctrl+space"));
        assert!(text.contains("submit_mode: enter"));
        assert!(text.contains("paste_collapse_threshold: 12"));
        assert!(text.contains("paste_collapse_char_threshold: 500"));
        let defaults = format_config(None);
        assert!(defaults.contains("（默认值）"));
        // A projected config with no allowlisted keys also falls back to defaults.
        let other = format_config(Some(&json!({"gateway": {"token": "x"}})));
        assert!(other.contains("（默认值）"));
    }

    #[test]
    fn skin_resolution_cycles_switches_lists_and_reports_unknown() {
        assert_eq!(resolve_skin("default", ""), SkinAction::Switch("pink".into()));
        assert_eq!(
            resolve_skin("cloud-post", "next"),
            SkinAction::Switch("default".into())
        );
        assert_eq!(
            resolve_skin("default", "winter"),
            SkinAction::Switch("winter".into())
        );
        assert_eq!(resolve_skin("default", "list"), SkinAction::List);
        assert_eq!(resolve_skin("default", "nope"), SkinAction::Unknown);
        let list = skin_list_text("default");
        assert!(list.contains("* default"));
        assert!(list.contains("winter"));
        let unknown = skin_unknown_text("default", "nope");
        assert!(unknown.contains("未知主题：nope"));
        assert!(unknown.contains("default ("));
    }

    #[test]
    fn pet_arguments_parse_like_the_desktop_table() {
        assert_eq!(parse_pet_action(""), PetAction::Toggle);
        assert_eq!(parse_pet_action("toggle"), PetAction::Toggle);
        assert_eq!(parse_pet_action("off"), PetAction::Off);
        assert_eq!(parse_pet_action("list"), PetAction::List);
        assert_eq!(parse_pet_action("scale 0.5"), PetAction::Scale(Some(0.5)));
        assert_eq!(parse_pet_action("scale nope"), PetAction::Scale(None));
        assert_eq!(parse_pet_action("hatch cyber fox"), PetAction::Hatch("cyber fox".into()));
        assert_eq!(parse_pet_action("boba"), PetAction::Select("boba".into()));
    }

    #[test]
    fn wake_status_renders_listening_state_and_hints() {
        let text = format_wake_status(&json!({
            "listening": true,
            "phrase": "hey hermes",
            "provider": "openai",
            "owner_surface": "gui",
            "input_device": {"name": "USB Mic", "hostapi": "ALSA"},
            "audio_silent": true,
            "hint": "keep quiet"
        }));
        assert!(text.contains("正在监听"));
        assert!(text.contains("hey hermes"));
        assert!(text.contains("USB Mic (ALSA)"));
        assert!(text.contains("静音"));
        assert!(text.contains("keep quiet"));
        let off = format_wake_status(&json!({"listening": false}));
        assert!(off.contains("已关闭"));
        assert!(off.contains("系统默认"));
        let failure = format_wake_failure(&json!({"hint": "no microphone"}));
        assert!(failure.contains("no microphone"));
    }

    #[test]
    fn journey_formats_summary_and_last_frame_without_ansi() {
        let response = json!({
            "count": 2,
            "summary": ["2 learned skills · 1 memories"],
            "legend": [{"glyph": "●", "label": "skills (1)"}, {"glyph": "◆", "label": "memories (1)"}],
            "axis": {"start": "1 Jan 2026", "end": "now"},
            "frames": [
                {"date": "1 Jan", "grid": [[["old", "skill", 1.0]]]},
                {"date": "2 Jan", "grid": [
                    [["\u{001b}[31m2 Jan\u{001b}[0m", "label", 1.0]],
                    [["● ", "skill", 1.0], ["skill", "skill", 1.0]]
                ]}
            ],
            "buckets": [{
                "label": "2 Jan", "date": "2 Jan 2026", "skills": 1, "memories": 1,
                "nodes": [{"glyph": "●", "label": "rust", "meta": "coding · 2 Jan"}]
            }]
        });
        let overview = format_journey_overview(&response);
        assert!(overview.contains("2 learned skills"));
        assert!(overview.contains("● skills (1) · ◆ memories (1)"));
        assert!(overview.contains("1 Jan 2026 → now"));
        assert!(overview.contains("2 Jan"));
        assert!(overview.contains("● skill"));
        assert!(!overview.contains('\u{1b}'));
        let list = format_journey_list(&response);
        assert!(list.contains("2 Jan · 2 Jan 2026"));
        assert!(list.contains("rust — coding · 2 Jan"));
        assert!(format_journey_overview(&json!({"count": 0})).contains("还没有学习记录"));
    }

    #[test]
    fn reload_and_browser_texts_render_gateway_results() {
        assert!(format_reload_mcp(
            &json!({"status": "confirm_required", "message": "Reply /reload mcp now"}),
            false
        )
        .contains("/reload mcp now"));
        assert!(format_reload_mcp(&json!({"status": "reloaded"}), true).contains("不再提示"));
        assert!(format_reload_mcp(&json!({"status": "reloaded"}), false).contains("已重新加载"));
        assert!(format_reload_skills(&json!({"output": "Reloading skills...\n2 skill(s) available"}))
            .contains("2 skill(s)"));
        let status = format_browser("status", &json!({"connected": true, "url": "http://127.0.0.1:9222"}));
        assert!(status.contains("浏览器已连接"));
        assert!(status.contains("http://127.0.0.1:9222"));
        assert!(format_browser("status", &json!({"connected": false})).contains("浏览器未连接"));
        assert!(format_browser("disconnect", &json!({"connected": false})).contains("已断开"));
        let connect = format_browser(
            "connect",
            &json!({"connected": true, "url": "ws://x/devtools/browser/1", "messages": ["launching"]}),
        );
        assert!(connect.contains("launching"));
        assert!(connect.contains("Endpoint: ws://x/devtools/browser/1"));
    }

    #[test]
    fn handoff_and_backup_texts_are_actionable() {
        let handoff = format_handoff(
            &json!({"queued": true, "platform": "telegram", "home_name": "Home Chat"}),
            "",
        );
        assert!(handoff.contains("telegram"));
        assert!(handoff.contains("Home Chat"));
        assert!(backup_usage("provider").contains("hermes profile export"));
        assert!(backup_usage("import").contains("hermes profile import"));
        assert!(backup_usage("snapshot").contains("hermes backup --quick"));
        assert!(backup_usage("snapshot 1").contains("hermes backup --quick"));
    }

    #[test]
    fn preview_clips_long_queue_text() {
        assert_eq!(preview_of("short", 50), "short");
        let long = "a".repeat(60);
        assert_eq!(preview_of(&long, 50), format!("{}…", "a".repeat(50)));
        assert!(format_queue_count(1).contains("1 条"));
        assert_eq!(queue_count(None, 2), 2);
    }

    #[test]
    fn journey_node_texts_cover_detail_delete_edit_and_failures() {
        let detail = format_journey_node(
            JourneyAction::Detail,
            &json!({"ok": true, "kind": "memory", "id": "mem-1", "content": "remember this"}),
        );
        assert!(detail.contains("记忆"));
        assert!(detail.contains("mem-1"));
        assert!(detail.contains("remember this"));
        let deleted = format_journey_node(
            JourneyAction::Delete,
            &json!({"ok": true, "message": "deleted 'mem-1'"}),
        );
        assert!(deleted.contains("deleted 'mem-1'"));
        assert!(format_journey_node(JourneyAction::Delete, &json!({"ok": true})).contains("已删除"));
        let edited = format_journey_node(
            JourneyAction::Edit,
            &json!({"ok": false, "message": "skill is pinned"}),
        );
        assert!(edited.contains("pinned"));
        assert!(format_journey_node(JourneyAction::Edit, &json!({"ok": true})).contains("已更新"));
        assert!(format_journey_node(JourneyAction::Detail, &json!({"ok": false}))
            .contains("失败"));
    }
}
