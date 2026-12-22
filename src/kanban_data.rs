//! 看板接口的路径与数据解析。
//!
//! 网关的 kanban 插件把接口挂在 `/api/plugins/kanban/` 下；Lite 通过
//! `Gateway::api`（本地网关票据）访问，和 `cron_tasks.rs` 用的是同一条路。
//! 这里只放数据结构和纯函数，方便单测；网络与状态在 `kanban.rs`。

#![allow(dead_code)]

use serde::Deserialize;
use serde_json::Value;

use crate::i18n::text as tr;

/// 插件 API 的公共前缀（`Gateway::api` 里的路径不带前导斜杠）。
pub(super) const API: &str = "api/plugins/kanban";

pub(super) fn boards_path() -> String {
    format!("{API}/boards")
}

pub(super) fn board_path() -> String {
    format!("{API}/board")
}

pub(super) fn task_path(id: &str) -> String {
    format!("{API}/tasks/{}", crate::encode_path(id))
}

pub(super) fn tasks_path() -> String {
    format!("{API}/tasks")
}

pub(super) fn comments_path(id: &str) -> String {
    format!("{API}/tasks/{}/comments", crate::encode_path(id))
}

/// 触发一次调度器（与官方桌面端在写操作后 nudge 的行为一致）。
pub(super) fn dispatch_path() -> String {
    format!("{API}/dispatch")
}

pub(super) fn board_meta_path(slug: &str) -> String {
    format!("{API}/boards/{}", crate::encode_path(slug))
}

pub(super) fn log_path(id: &str) -> String {
    format!("{API}/tasks/{}/log", crate::encode_path(id))
}

/// `GET /tasks/{id}/log` 的响应：worker 的 stdout/stderr 尾部。
#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct WorkerLog {
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub exists: bool,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub truncated: bool,
}

/// 看板列的折叠状态：用户手动设置优先；未设置时空白列默认折叠、有任务的列默认展开。
pub(super) fn column_collapsed(override_state: Option<bool>, empty: bool) -> bool {
    override_state.unwrap_or(empty)
}

/// 看板标识（slug）：1-64 位小写字母/数字/`-`/`_`，不能以 `-` 或 `_` 开头。
pub(super) fn parse_board_slug(text: &str) -> Result<String, String> {
    let slug = text.trim().to_ascii_lowercase();
    let valid = !slug.is_empty()
        && slug.len() <= 64
        && slug
            .starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && slug
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if valid {
        Ok(slug)
    } else {
        Err(tr("看板标识需要是 1-64 位小写字母、数字、连字符或下划线，且不能以 - 或 _ 开头").to_owned())
    }
}

/// 详情抽屉里可移动到的列（不含 `running`，后端拒绝直接设置）。
/// 与 `PATCH /tasks/{id}` 的 status 动词一致；`archived` 走归档。
pub(super) const ACTION_STATUSES: [&str; 8] = [
    "triage",
    "todo",
    "scheduled",
    "ready",
    "blocked",
    "review",
    "done",
    "archived",
];

/// 新建任务可选的初始列：分诊（triage 标志）、待办、就绪。
pub(super) const CREATE_TARGETS: [&str; 3] = ["triage", "todo", "ready"];

/// 状态的中文名：`archived` 不在 `COLUMNS`（列顺序表）里，单独映射到「归档」。
pub(super) fn status_label(name: &str) -> &str {
    if name == "archived" {
        tr("归档")
    } else {
        column_label(name)
    }
}

/// 解析优先级输入（空 → 0；必须是 ≥ 0 的整数）。
pub(super) fn parse_priority(text: &str) -> Result<i64, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(0);
    }
    text.parse::<i64>()
        .ok()
        .filter(|value| *value >= 0)
        .ok_or_else(|| tr("优先级需要是非负整数").to_owned())
}

/// 看板的列顺序与中文名（与插件 `BOARD_COLUMNS` 一致；归档视图另算）。
pub(super) const COLUMNS: [(&str, &str); 8] = [
    ("triage", "分诊"),
    ("todo", "待办"),
    ("scheduled", "已排期"),
    ("ready", "就绪"),
    ("running", "运行中"),
    ("blocked", "受阻"),
    ("review", "审查"),
    ("done", "完成"),
];

pub(super) fn column_label(name: &str) -> &str {
    COLUMNS
        .iter()
        .find(|(key, _)| *key == name)
        .map(|(_, label)| tr(label))
        .unwrap_or(name)
}

/// 列与状态点的颜色（沿用 Lite 的浅色主题色板）。
pub(super) fn column_color(name: &str) -> u32 {
    match name {
        "triage" => 0x8b93a1,
        "todo" => 0x6b7a90,
        "scheduled" => 0x7b6bb5,
        "ready" => 0x3f7cac,
        "running" => 0x2f8f6a,
        "blocked" => 0xb8605d,
        "review" => 0xc08430,
        "done" => 0x9ba3ad,
        _ => 0x9ba3ad,
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct LinkCounts {
    #[serde(default)]
    pub parents: u32,
    #[serde(default)]
    pub children: u32,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
pub(super) struct Progress {
    #[serde(default)]
    pub done: u32,
    #[serde(default)]
    pub total: u32,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct Warnings {
    #[serde(default)]
    pub count: u32,
    #[serde(default)]
    pub highest_severity: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct Task {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub assignee: Option<String>,
    #[serde(default)]
    pub priority: Option<i64>,
    #[serde(default)]
    pub tenant: Option<String>,
    #[serde(default)]
    pub created_by: Option<String>,
    #[serde(default)]
    pub created_at: Option<f64>,
    #[serde(default)]
    pub started_at: Option<f64>,
    #[serde(default)]
    pub completed_at: Option<f64>,
    #[serde(default)]
    pub latest_summary: Option<String>,
    #[serde(default)]
    pub result: Option<String>,
    #[serde(default)]
    pub comment_count: u32,
    #[serde(default)]
    pub link_counts: Option<LinkCounts>,
    #[serde(default)]
    pub progress: Option<Progress>,
    #[serde(default)]
    pub warnings: Option<Warnings>,
    #[serde(default)]
    pub worker_pid: Option<i64>,
    #[serde(default)]
    pub last_heartbeat_at: Option<f64>,
    #[serde(default)]
    pub current_run_started_at: Option<f64>,
    #[serde(default)]
    pub workspace_kind: Option<String>,
    #[serde(default)]
    pub workspace_path: Option<String>,
    #[serde(default)]
    pub branch_name: Option<String>,
    #[serde(default)]
    pub consecutive_failures: Option<u32>,
    #[serde(default)]
    pub last_failure_error: Option<String>,
    #[serde(default)]
    pub max_runtime_seconds: Option<i64>,
    /// 详情接口才有；卡片上忽略。
    #[serde(default)]
    pub diagnostics: Vec<Value>,
}

impl Task {
    /// 卡片上显示的一行摘要：去掉多余空白并截断。
    pub fn summary_preview(&self, limit: usize) -> Option<String> {
        let text = self
            .latest_summary
            .as_deref()
            .or(self.result.as_deref())
            .or(self.body.as_deref())?;
        let clean = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if clean.is_empty() {
            return None;
        }
        Some(truncate_chars(&clean, limit))
    }

    pub fn branches_links(&self) -> u32 {
        let Some(counts) = &self.link_counts else {
            return 0;
        };
        counts.parents + counts.children
    }
}

/// 截断到 `limit` 个字符，超出时加省略号。
pub(super) fn truncate_chars(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(limit.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct Column {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub tasks: Vec<Task>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct Board {
    #[serde(default)]
    pub columns: Vec<Column>,
    #[serde(default)]
    pub tenants: Vec<String>,
    #[serde(default)]
    pub assignees: Vec<String>,
    #[serde(default)]
    pub latest_event_id: u64,
    #[serde(default)]
    pub now: f64,
}

impl Board {
    pub fn column(&self, name: &str) -> Option<&Column> {
        self.columns.iter().find(|column| column.name == name)
    }

    pub fn task(&self, id: &str) -> Option<&Task> {
        self.columns
            .iter()
            .flat_map(|column| column.tasks.iter())
            .find(|task| task.id == id)
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct BoardSummary {
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub is_current: bool,
    #[serde(default)]
    pub total: u64,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub counts: std::collections::HashMap<String, u64>,
    #[serde(default)]
    pub project_name: Option<String>,
    #[serde(default)]
    pub default_workdir: Option<String>,
    #[serde(default)]
    pub default_workspace_kind: Option<String>,
}

impl BoardSummary {
    pub fn label(&self) -> String {
        self.name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(&self.slug)
            .to_owned()
    }

    /// 看板计数摘要：只提非零的列，避免一堆 0。
    pub fn counts_label(&self) -> String {
        let mut parts = Vec::new();
        for (key, _) in COLUMNS {
            if let Some(count) = self.counts.get(key).filter(|count| **count > 0) {
                parts.push(format!("{} {}", tr(column_label(key)), count));
            }
        }
        if self.counts.get("archived").is_some_and(|count| *count > 0) {
            parts.push(format!(
                "{} {}",
                tr("归档"),
                self.counts["archived"]
            ));
        }
        parts.join(" · ")
    }
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct BoardsResponse {
    #[serde(default)]
    pub boards: Vec<BoardSummary>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct Comment {
    #[serde(default)]
    pub id: Value,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub created_at: f64,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct Event {
    #[serde(default)]
    pub id: Value,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub payload: Value,
    #[serde(default)]
    pub created_at: f64,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct Run {
    #[serde(default)]
    pub id: Value,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub outcome: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub started_at: Option<f64>,
    #[serde(default)]
    pub ended_at: Option<f64>,
}

impl Run {
    pub fn state_label(&self) -> String {
        match self.outcome.as_deref().filter(|outcome| !outcome.is_empty()) {
            Some(outcome) => format!("{} · {}", self.status, outcome),
            None => self.status.clone(),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct Links {
    #[serde(default)]
    pub parents: Vec<String>,
    #[serde(default)]
    pub children: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct LinkTask {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub status: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct Attachment {
    #[serde(default)]
    pub id: Value,
    #[serde(default)]
    pub filename: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct Detail {
    #[serde(default)]
    pub task: Task,
    #[serde(default)]
    pub comments: Vec<Comment>,
    #[serde(default)]
    pub events: Vec<Event>,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub links: Links,
    #[serde(default)]
    pub link_tasks: Vec<LinkTask>,
    #[serde(default)]
    pub runs: Vec<Run>,
}

impl Detail {
    /// 括号里链到别的任务时的标题：优先 link_tasks，其次 id。
    pub fn link_title(&self, id: &str) -> String {
        self.link_tasks
            .iter()
            .find(|task| task.id == id)
            .map(|task| task.title.clone())
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| id.to_owned())
    }
}

pub(super) fn parse_boards(value: &Value) -> Result<Vec<BoardSummary>, anyhow::Error> {
    let response: BoardsResponse = serde_json::from_value(value.clone()).map_err(|error| {
        anyhow::anyhow!(crate::i18n::format_text!(
            "网关返回了无法解析的看板列表：{}",
            "The gateway returned an unreadable board list: {}",
            error
        ))
    })?;
    Ok(response.boards)
}

pub(super) fn parse_board(value: &Value) -> Result<Board, anyhow::Error> {
    serde_json::from_value(value.clone()).map_err(|error| {
        anyhow::anyhow!(crate::i18n::format_text!(
            "网关返回了无法解析的看板：{}",
            "The gateway returned an unreadable board: {}",
            error
        ))
    })
}

pub(super) fn parse_detail(value: &Value) -> Result<Detail, anyhow::Error> {
    serde_json::from_value(value.clone()).map_err(|error| {
        anyhow::anyhow!(crate::i18n::format_text!(
            "网关返回了无法解析的任务详情：{}",
            "The gateway returned unreadable task details: {}",
            error
        ))
    })
}

pub(super) fn parse_log(value: &Value) -> Result<WorkerLog, anyhow::Error> {
    serde_json::from_value(value.clone()).map_err(|error| {
        anyhow::anyhow!(crate::i18n::format_text!(
            "网关返回了无法解析的运行日志：{}",
            "The gateway returned an unreadable worker log: {}",
            error
        ))
    })
}

/// 任务优先级（0 或无值不展示；与官方桌面端一致：琥珀色向上箭头 + 数字）。
pub(super) fn priority_label(priority: Option<i64>) -> Option<String> {
    priority
        .filter(|priority| *priority > 0)
        .map(|priority| format!("↑ {priority}"))
}

/// 时间戳（秒）→ 本地时间标签。
pub(super) fn clock_label(timestamp: Option<f64>) -> String {
    let Some(timestamp) = timestamp.filter(|value| *value > 0.0) else {
        return "—".to_owned();
    };
    chrono::DateTime::from_timestamp(timestamp as i64, 0)
        .map(|at| {
            at.with_timezone(&chrono::Local)
                .format("%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "—".to_owned())
}

/// 已运行时长（秒 → 人话）。`now` 用看板快照里的 `now`，缺失时退回当前时间。
pub(super) fn elapsed_label(start: Option<f64>, now: f64) -> Option<String> {
    let start = start.filter(|value| *value > 0.0)?;
    let now = if now > 0.0 {
        now
    } else {
        chrono::Utc::now().timestamp() as f64
    };
    let seconds = (now - start).max(0.0) as u64;
    Some(match seconds {
        0..=59 => format!("{seconds} {}", tr("秒")),
        60..=3599 => format!("{} {}", seconds / 60, tr("分钟")),
        3600..=86399 => format!("{} {}", seconds / 3600, tr("小时")),
        _ => format!("{} {}", seconds / 86400, tr("天")),
    })
}

pub(super) fn running_clock(task: &Task, now: f64) -> Option<String> {
    if task.status != "running" {
        return None;
    }
    let start = task.current_run_started_at.or(task.started_at);
    elapsed_label(start, now)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board_sample() -> Value {
        serde_json::json!({
            "columns": [
                {"name": "triage", "tasks": []},
                {"name": "todo", "tasks": []},
                {"name": "scheduled", "tasks": []},
                {"name": "ready", "tasks": []},
                {
                    "name": "running",
                    "tasks": [{
                        "id": "t_abcd1234",
                        "title": "实现看板",
                        "status": "running",
                        "assignee": "default",
                        "priority": 2,
                        "started_at": 1000.0,
                        "current_run_started_at": 1600.0,
                        "latest_summary": "正在  写 UI\n第二行",
                        "link_counts": {"parents": 1, "children": 2},
                        "progress": {"done": 1, "total": 3},
                        "warnings": {"count": 1, "highest_severity": "warning"},
                        "worker_pid": 4242,
                        "last_heartbeat_at": 1700.0
                    }]
                },
                {"name": "blocked", "tasks": []},
                {"name": "review", "tasks": []},
                {
                    "name": "done",
                    "tasks": [{
                        "id": "t_done0001",
                        "title": "旧任务",
                        "status": "done",
                        "completed_at": 1200.0,
                        "result": "已完成"
                    }]
                }
            ],
            "tenants": [],
            "assignees": ["default", "reviewer"],
            "latest_event_id": 9006,
            "now": 1900.0
        })
    }

    #[test]
    fn parses_board_columns_and_task_fields() {
        let board = parse_board(&board_sample()).unwrap();
        assert_eq!(board.columns.len(), 8);
        assert_eq!(board.latest_event_id, 9006);
        assert_eq!(board.assignees, ["default", "reviewer"]);
        let running = board.column("running").unwrap();
        assert_eq!(running.tasks.len(), 1);
        let task = &running.tasks[0];
        assert_eq!(task.id, "t_abcd1234");
        assert_eq!(task.assignee.as_deref(), Some("default"));
        assert_eq!(task.branches_links(), 3);
        assert_eq!(task.progress.unwrap().total, 3);
        assert_eq!(task.warnings.as_ref().unwrap().count, 1);
        let done = board.task("t_done0001").unwrap();
        assert_eq!(done.result.as_deref(), Some("已完成"));
        assert!(board.task("missing").is_none());
    }

    #[test]
    fn parses_boards_and_summarizes_counts() {
        let value = serde_json::json!({
            "boards": [
                {"slug": "default", "name": "Default", "is_current": true, "total": 239,
                 "counts": {"done": 239, "archived": 10}, "description": "", "archived": false},
                {"slug": "love-prompts", "name": "恋爱话术提示词工程", "is_current": false, "total": 53,
                 "counts": {"blocked": 40, "done": 7, "todo": 6}}
            ]
        });
        let boards = parse_boards(&value).unwrap();
        assert_eq!(boards.len(), 2);
        assert_eq!(boards[0].label(), "Default");
        assert!(boards[0].is_current);
        assert_eq!(boards[0].counts_label(), "完成 239 · 归档 10");
        assert_eq!(boards[1].label(), "恋爱话术提示词工程");
        assert_eq!(boards[1].counts_label(), "待办 6 · 受阻 40 · 完成 7");
    }

    #[test]
    fn parses_task_detail_with_siblings() {
        let value = serde_json::json!({
            "task": {"id": "t_1", "title": "详情", "status": "blocked", "body": "正文"},
            "comments": [{"id": 1, "author": "luis", "body": "评论", "created_at": 100.0}],
            "events": [{"id": 2, "kind": "created", "payload": {}, "created_at": 90.0}],
            "attachments": [{"id": 3, "filename": "log.txt"}],
            "links": {"parents": ["t_0"], "children": []},
            "link_tasks": [{"id": "t_0", "title": "父任务", "status": "done"}],
            "runs": [{"id": 7, "status": "done", "outcome": "ok", "started_at": 50.0, "ended_at": 60.0}]
        });
        let detail = parse_detail(&value).unwrap();
        assert_eq!(detail.task.id, "t_1");
        assert_eq!(detail.comments.len(), 1);
        assert_eq!(detail.events.len(), 1);
        assert_eq!(detail.attachments[0].filename, "log.txt");
        assert_eq!(detail.link_title("t_0"), "父任务");
        assert_eq!(detail.link_title("missing"), "missing");
        assert_eq!(detail.runs[0].state_label(), "done · ok");
    }

    #[test]
    fn formats_labels_and_times() {
        assert_eq!(column_label("running"), tr("运行中"));
        assert_eq!(column_label("unknown"), "unknown");
        assert_ne!(column_color("blocked"), column_color("done"));
        assert_eq!(priority_label(None), None);
        assert_eq!(priority_label(Some(0)), None);
        assert_eq!(priority_label(Some(4)).as_deref(), Some("↑ 4"));
        assert_eq!(priority_label(Some(30)).as_deref(), Some("↑ 30"));
        assert_eq!(truncate_chars("abcdef", 4), "abc…");
        assert_eq!(truncate_chars("abc", 4), "abc");
        assert!(clock_label(None).contains('—'));
        assert_eq!(elapsed_label(Some(1600.0), 1900.0).as_deref(), Some("5 分钟"));
        assert_eq!(elapsed_label(None, 1900.0), None);
        let task = Task {
            status: "running".into(),
            started_at: Some(1000.0),
            current_run_started_at: Some(1600.0),
            ..Task::default()
        };
        assert_eq!(running_clock(&task, 1900.0).as_deref(), Some("5 分钟"));
        let idle = Task {
            status: "done".into(),
            ..task
        };
        assert_eq!(running_clock(&idle, 1900.0), None);
    }

    #[test]
    fn summary_preview_collapses_whitespace_and_prefers_summary() {
        let task = Task {
            latest_summary: Some("正在  写 UI\n第二行".into()),
            result: Some("结果".into()),
            body: Some("正文".into()),
            ..Task::default()
        };
        assert_eq!(task.summary_preview(100).as_deref(), Some("正在 写 UI 第二行"));
        let result_only = Task {
            result: Some("完成了".into()),
            ..Task::default()
        };
        assert_eq!(result_only.summary_preview(100).as_deref(), Some("完成了"));
        let body_only = Task {
            body: Some("   ".into()),
            ..Task::default()
        };
        assert_eq!(body_only.summary_preview(100), None);
    }

    #[test]
    fn parse_errors_name_the_problem() {
        assert!(parse_board(&serde_json::json!({"columns": "not-a-list"})).is_err());
        assert!(parse_detail(&serde_json::json!({"task": 5})).is_err());
    }

    #[test]
    fn priority_input_and_status_labels() {
        assert_eq!(parse_priority(""), Ok(0));
        assert_eq!(parse_priority("  "), Ok(0));
        assert_eq!(parse_priority(" 12 "), Ok(12));
        assert_eq!(parse_priority("0"), Ok(0));
        assert!(parse_priority("-1").is_err());
        assert!(parse_priority("high").is_err());
        assert_eq!(status_label("archived"), tr("归档"));
        assert_eq!(status_label("ready"), tr("就绪"));
        assert_eq!(status_label("unknown"), "unknown");
        assert!(tasks_path().ends_with("/tasks"));
        assert!(comments_path("t_1").ends_with("/tasks/t_1/comments"));
        assert!(dispatch_path().ends_with("/dispatch"));
    }

    #[test]
    fn board_slugs_and_worker_logs_parse() {
        assert_eq!(parse_board_slug("  My-Board_2 "), Ok("my-board_2".into()));
        assert_eq!(parse_board_slug("a"), Ok("a".into()));
        assert!(parse_board_slug("").is_err());
        assert!(parse_board_slug("-bad").is_err());
        assert!(parse_board_slug("_bad").is_err());
        assert!(parse_board_slug("has space").is_err());
        assert!(parse_board_slug("中文").is_err());
        assert!(parse_board_slug(&"a".repeat(65)).is_err());
        assert_eq!(parse_board_slug(&"a".repeat(64)).unwrap().len(), 64);
        assert!(board_meta_path("love-prompts").ends_with("/boards/love-prompts"));
        assert!(log_path("t_1").ends_with("/tasks/t_1/log"));
        assert!(column_collapsed(None, true));
        assert!(!column_collapsed(None, false));
        assert!(!column_collapsed(Some(false), true));
        assert!(column_collapsed(Some(true), false));
        let log = parse_log(&serde_json::json!({
            "task_id": "t_1", "path": "/tmp/t_1.log", "exists": true,
            "size_bytes": 2048, "content": "line1\nline2", "truncated": true
        }))
        .unwrap();
        assert!(log.exists);
        assert_eq!(log.size_bytes, 2048);
        assert!(log.truncated);
        assert_eq!(log.content, "line1\nline2");
        assert!(parse_log(&serde_json::json!({"content": 5})).is_err());
    }
}
