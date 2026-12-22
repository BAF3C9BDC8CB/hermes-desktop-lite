use crate::i18n::text as tr;

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    time::Instant,
};

use crate::{
    background_notice::BackgroundNotice,
    media::{ChatImage, Message, image_part_reference},
    session_timing::{TranscriptTimings, TurnClock, tool_duration},
    settings::ModelChoice,
};
use gpui::SharedString;
use serde_json::Value;

pub fn string<'a>(object: &'a Value, field: &str) -> &'a str {
    object[field].as_str().unwrap_or_default()
}

pub fn compact_preview(value: &str, max: usize) -> SharedString {
    let mut chars = value
        .split_whitespace()
        .flat_map(|part| part.chars().chain(std::iter::once(' ')));
    let mut result: String = chars.by_ref().take(max).collect();
    if chars.any(|ch| ch != ' ') {
        result.push('…');
    }
    result.trim_end().to_owned().into()
}

pub fn text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(value) => value.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| {
                if let Some(value) = part.as_str().or_else(|| part["text"].as_str()) {
                    Some(value.to_owned())
                } else {
                    let kind = string(part, "type");
                    if kind.is_empty() {
                        None
                    } else if kind.contains("image") {
                        Some("[图片]".into())
                    } else {
                        Some(format!("[{kind}]"))
                    }
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
        value => serde_json::to_string_pretty(value).unwrap_or_default(),
    }
}

#[derive(Clone)]
pub struct Summary {
    pub id: String,
    pub title: SharedString,
    pub pinned: bool,
    pub archived: bool,
    pub unread: bool,
    pub profile: String,
    pub updated_at: i64,
    pub lineage_root: String,
    pub branch_parent: String,
}

#[derive(Clone)]
pub struct SessionTarget {
    pub id: String,
    pub title: String,
    pub profile: String,
}

impl From<&Summary> for SessionTarget {
    fn from(row: &Summary) -> Self {
        Self {
            id: row.id.clone(),
            title: row.title.to_string(),
            profile: row.profile.clone(),
        }
    }
}

impl Summary {
    pub fn pin_order_key(&self) -> &str {
        if self.lineage_root.is_empty() {
            &self.id
        } else {
            &self.lineage_root
        }
    }

    pub fn from_wire(row: &Value) -> Option<Self> {
        let id = ["id", "session_id"]
            .into_iter()
            .find_map(|key| row[key].as_str().filter(|id| !id.is_empty()))?;
        let title = ["title", "preview", "snippet"]
            .into_iter()
            .find_map(|key| {
                row[key]
                    .as_str()
                    .map(str::trim)
                    .filter(|title| !title.is_empty())
            })
            .unwrap_or(tr("未命名会话"));
        let updated_at = ["last_active", "started_at"]
            .iter()
            .filter_map(|key| row[key].as_f64())
            .find(|timestamp| timestamp.is_finite() && *timestamp > 0.)
            .map_or(0, |timestamp| timestamp as i64);
        let lineage_root = string(row, "_lineage_root_id").trim().to_owned();
        let branch_parent = if string(row, "_reset_from").trim().is_empty() {
            ["_branched_from", "parent_session_id"]
                .iter()
                .map(|key| string(row, key).trim())
                .find(|value| !value.is_empty())
                .unwrap_or_default()
                .to_owned()
        } else {
            String::new()
        };
        Some(Self {
            id: id.to_owned(),
            title: title.to_owned().into(),
            pinned: row["pinned"] == true,
            archived: row["archived"] == true,
            unread: row["unread"] == true,
            profile: string(row, "profile").to_owned(),
            updated_at,
            lineage_root,
            branch_parent,
        })
    }
}

#[derive(Clone)]
pub enum Row {
    User(Message),
    Answer(Answer),
    Reasoning(ReasoningBlock),
    Tool(Tool),
    Notice(SharedString),
    Background(BackgroundNotice),
    Command(crate::command_receipt::CommandReceipt),
}

#[derive(Clone)]
pub struct ReasoningBlock {
    pub text: SharedString,
    pub duration: Option<u64>,
    pub timing_key: Option<String>,
}

impl Row {
    fn wire_prompt(text: &str, metadata: &Value) -> Self {
        BackgroundNotice::project(text, metadata)
            .map_or_else(|| Self::User(text.to_owned().into()), Self::Background)
    }

    fn prompt_text(&self) -> Option<&str> {
        match self {
            Self::User(message) => Some(message.raw().as_ref()),
            Self::Background(notice) => Some(notice.raw.as_ref()),
            _ => None,
        }
    }
}

#[derive(Clone)]
pub struct QueuedTurn {
    pub id: String,
    pub text: SharedString,
    pub sequence: u64,
    pub can_replace: bool,
    pub automation: bool,
}

impl QueuedTurn {
    pub(crate) fn preview(&self) -> SharedString {
        if self.automation {
            if let Some(preview) = background_batch_preview(&self.text) {
                return preview.into();
            }
            if self.text.starts_with("[IMPORTANT: Background process ") {
                let mut lines = self.text.lines();
                let header = lines.next().unwrap_or_default();
                if let Some(command) = lines.next().and_then(|line|line.strip_prefix("Command: ")) {
                    let status = if header.contains("(exit code 0)") {
                        tr("后台命令已完成")
                    } else {
                        tr("后台命令已结束")
                    };
                    return format!("{status} · {}", command.chars().take(120).collect::<String>()).into();
                }
            }
        }
        self.text.clone()
    }
}

/// 会话忙时 gateway 会把多条后台进程结果合并成一条通知排队
/// （`[IMPORTANT: N background process results arrived while this session was busy. …]`）。
/// 这种批量通知同样不该把原文整段摊开在待处理队列里。
fn background_batch_preview(text: &str) -> Option<String> {
    let header = text.lines().next()?;
    if !header.starts_with("[IMPORTANT: ") || !header.contains("background process results arrived") {
        return None;
    }
    let count = header
        .trim_start_matches("[IMPORTANT: ")
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_owned();
    let command = text
        .lines()
        .find_map(|line| line.strip_prefix("Command: "))
        .unwrap_or_default();
    let command: String = command.chars().take(120).collect();
    Some(crate::i18n::format_text!(
        "后台命令已结束 · {count} 项 · {command}",
        "Background command ended · {count} result(s) · {command}"
    ))
}

#[derive(Clone)]
pub struct Answer {
    pub body: Message,
    pub timestamp: Option<f64>,
    pub stored_id: Option<u64>,
    pub duration: Option<u64>,
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct BranchPoint {
    pub row_id: Option<u64>,
    pub timestamp_bits: Option<u64>,
    pub text: SharedString,
}

impl Answer {
    fn live(body: Message) -> Self {
        Self {
            body,
            timestamp: None,
            stored_id: None,
            duration: None,
        }
    }

    pub fn branch_point(&self) -> Option<BranchPoint> {
        (self.stored_id.is_some() || self.timestamp.is_some()).then(|| BranchPoint {
            row_id: self.stored_id,
            timestamp_bits: self.timestamp.map(f64::to_bits),
            text: self.body.raw().clone(),
        })
    }
}

#[derive(Clone)]
pub struct Tool {
    pub id: String,
    pub name: SharedString,
    pub context: SharedString,
    pub args: SharedString,
    pub output: SharedString,
    pub image: Option<ChatImage>,
    pub input_image: Option<ChatImage>,
    pub done: bool,
    pub failed: bool,
    pub duration: Option<u64>,
    pub diff: SharedString,
}

impl Tool {
    pub(crate) fn from_payload(value: &Value, done: bool) -> Self {
        let name = ["name", "tool_name"]
            .into_iter()
            .find_map(|key| value[key].as_str().filter(|name| !name.is_empty()))
            .unwrap_or(tr("工具"));
        let id = value["tool_id"]
            .as_str()
            .or_else(|| value["tool_call_id"].as_str())
            .or_else(|| value["id"].as_str())
            .unwrap_or_default();
        let output = ["result", "content", "result_text", "text"]
            .into_iter()
            .map(|key| text(&value[key]))
            .find(|output| !output.is_empty())
            .unwrap_or_default();
        let image = (name == "image_generate" && done)
            .then(|| ChatImage::from_tool_result(&output))
            .flatten();
        let args = ["args", "args_text", "arguments"]
            .into_iter()
            .map(|field| text(&value[field]))
            .find(|value| !value.is_empty())
            .unwrap_or_default();
        let input_image = if name == "vision_analyze" {
            let input = |args: &Value| args["image_url"].as_str().and_then(ChatImage::from_reference);
            if value["args"].is_object() {
                input(&value["args"])
            } else {
                serde_json::from_str::<Value>(&args).ok().as_ref().and_then(input)
            }
            .or_else(|| value["image_path"].as_str().and_then(ChatImage::from_reference))
        } else {
            None
        };
        let context = if name == "skill_view" {
            skill_target(&args).or_else(|| skill_target(&output))
        } else {
            None
        };
        Self {
            id: id.to_owned(),
            name: name.to_owned().into(),
            context: context.unwrap_or_else(|| {
                value["context"]
                    .as_str()
                    .or_else(|| value["summary"].as_str())
                    .unwrap_or_default()
                    .to_owned()
                    .into()
            }),
            args: args.into(),
            done,
            failed: tool_failed(&value["result"]) || check_tool_output(&output),
            output: output.into(),
            image,
            input_image,
            duration: tool_duration(value),
            diff: string(value, "inline_diff").to_owned().into(),
        }
    }
    fn finish(&mut self, update: Tool) {
        self.done = true;
        if self.args.is_empty() {
            self.args = update.args;
        }
        if self.input_image.is_none() {
            self.input_image = update.input_image;
        }
        if self.context.is_empty() {
            self.context = update.context;
        }
        if !update.output.is_empty() {
            self.set_output(update.output);
        }
        self.failed |= update.failed;
        self.duration = update.duration.or(self.duration);
        if !update.diff.is_empty() {
            self.diff = update.diff;
        }
    }

    fn set_output(&mut self, output: SharedString) {
        self.failed |= check_tool_output(&output);
        if self.name.as_ref() == "image_generate" {
            self.image = ChatImage::from_tool_result(&output);
        }
        if self.name.as_ref() == "skill_view"
            && self.context.is_empty()
            && let Some(target) = skill_target(&output)
        {
            self.context = target;
        }
        self.output = output;
    }
}

fn skill_target(json: &str) -> Option<SharedString> {
    #[derive(serde::Deserialize)]
    struct Target {
        name: String,
        #[serde(alias = "file")]
        file_path: Option<String>,
    }
    let target: Target = serde_json::from_str(json).ok()?;
    let name = target.name.trim();
    if name.is_empty() {
        return None;
    }
    Some(match target.file_path.as_deref().map(str::trim) {
        Some(file) if !file.is_empty() => format!("{name} → {file}").into(),
        _ => name.to_owned().into(),
    })
}

fn check_tool_output(output: &str) -> bool {
    output.len() <= 64 * 1024
        && serde_json::from_str(output).is_ok_and(|result| tool_failed(&result))
}

fn tool_failed(result: &Value) -> bool {
    result["success"] == false
        || result["ok"] == false
        || result["error"]
            .as_str()
            .is_some_and(|message| !message.trim().is_empty())
        || result["exit_code"].as_i64().is_some_and(|code| code != 0)
}

#[derive(Clone)]
pub enum PromptRoute {
    Canonical {
        id: String,
        generation: u64,
        kind: String,
    },
    Request(Value),
    LegacyApproval(String),
}

#[derive(Clone)]
pub struct Prompt {
    pub route: PromptRoute,
    pub label: SharedString,
    pub detail: SharedString,
    pub choices: Vec<String>,
    pub questions: Vec<ClarifyQuestion>,
    pub clarify: bool,
    pub submitted_answers: BTreeMap<String, String>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ClarifyQuestion {
    pub id: String,
    pub text: String,
    pub choices: Vec<String>,
    pub multi: bool,
}

fn choices(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

impl Prompt {
    pub fn from_wire(kind: &str, value: &Value, route: PromptRoute) -> Self {
        let approval = kind == "approval";
        let mut questions: Vec<_> = value["questions"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|question| ClarifyQuestion {
                id: string(question, "qid").to_owned(),
                text: string(question, "question").to_owned(),
                choices: choices(&question["choices"]),
                multi: question["multi_select"] == true,
            })
            .collect();
        let mut options = choices(&value["choices"]);
        if approval && options.is_empty() {
            options = vec!["once".into(), "deny".into()];
        }
        let detail = ["command", "question", "description"]
            .into_iter()
            .find_map(|key| value[key].as_str().filter(|text| !text.is_empty()))
            .unwrap_or_default();
        let clarify = kind == "clarify";
        if clarify && questions.is_empty() {
            questions.push(ClarifyQuestion {
                id: "answer".into(),
                text: detail.to_owned(),
                choices: std::mem::take(&mut options),
                multi: value["multi_select"] == true,
            });
        }
        let submitted_answers = value["answers"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(qid, value)| Some((qid.clone(), value.as_str()?.to_owned())))
            .collect();
        let label = match kind {
            "approval" => tr("工具审批"),
            "clarify" => tr("Hermes 想确认"),
            "connection" => tr("连接请求"),
            _ => tr("输入请求"),
        };
        Self {
            route,
            label: label.into(),
            detail: detail.to_owned().into(),
            choices: options,
            questions,
            clarify,
            submitted_answers,
        }
    }
}

#[derive(Default)]
pub struct Session {
    pub(crate) upload: Option<crate::upload_progress::Display>,
    pub(super) uploading_draft_file: Option<std::path::PathBuf>,
    pub(super) staged_draft_files: HashMap<std::path::PathBuf, String>,
    pub(super) draft_upload_errors: HashMap<std::path::PathBuf, String>,
    pub(super) waiting_for_draft_upload: bool,
    pub runtime: String,
    pub profile: String,
    pub model: SharedString,
    pub provider: SharedString,
    pub branch: SharedString,
    pub cwd: SharedString,
    pub effort: SharedString,
    pub effort_on_wire: SharedString,
    pub speed: SharedString,
    pub context: Option<ContextUsage>,
    pub cache_warm_until: Option<i64>,
    pub next_model: Option<ModelChoice>,
    pub next_effort: Option<String>,
    pub rows: Vec<Row>,
    pub user_row_ids: HashMap<usize, u64>,
    pub(crate) reactions: crate::app::message_reactions::Reactions,
    pub live: Vec<Row>,
    pub prompts: BTreeMap<String, Prompt>,
    pub running: bool,
    pub last_turn_activity: Option<std::time::Instant>,
    pub loading: bool,
    pub history_via_rest: bool,
    pub history_rest_unavailable: bool,
    pub awaiting_first_history: bool,
    pub history_partial: bool,
    pub history_window: crate::app::session_history::HistoryWindow,
    pub history_error: Option<String>,
    pub attached: bool,
    pub epoch: String,
    pub seq: u64,
    pub generation: u64,
    pub revision: Option<u64>,
    pub error: Option<String>,
    pub turn_error: Option<String>,
    pub todos: crate::session_todos::SessionTodos,
    pub activity: crate::session_activity::Activity,
    pub controls: crate::app::session_control::Controls,
    pub command_receipts: Vec<crate::command_receipt::CommandReceipt>,
    pub side_tasks: HashSet<String>,
    pub side_results: Vec<crate::command_receipt::CommandReceipt>,
    pub clock: TurnClock,
    pub recorded_timings: TranscriptTimings,
    pub timing_lineage: String,
    pub parked: Vec<(Value, Instant)>,
    pub submitting: bool,
    pub uncertain: bool,
    pub queued: Vec<QueuedTurn>,
    pub unknown: BTreeMap<String, (u64, SharedString)>,
    pub refresh: bool,
    stream: String,
    reasoning: String,
    reasoning_duration: Option<u64>,
    offset: usize,
    segment: Option<u64>,
    turn: String,
    missing_prompt: Option<(u64, usize)>,
    /// The running admission the last pending list named, with its row: a
    /// canonical `message.start` carries no text, and a re-attach clears the
    /// queue that held it before its replay reaches that start.
    started_input: Option<(String, Value)>,
}

impl Session {
    pub fn timing_key<'a>(&'a self, session_key: &'a str) -> &'a str {
        if self.timing_lineage.is_empty() {
            session_key
        } else {
            &self.timing_lineage
        }
    }

    pub fn display_row_id(&self, index: usize, row: &Row) -> Option<u64> {
        match row {
            Row::User(message) => self.user_row_ids.get(&index).copied().or(message.live_row_id),
            Row::Answer(answer) => answer.stored_id.or(answer.body.live_row_id),
            _ => None,
        }
    }

    pub fn has_streaming_reasoning(&self) -> bool {
        !self.reasoning.is_empty()
    }

    pub fn store_tool_result(&mut self, id: &str, result: SharedString) {
        for row in self.rows.iter_mut().chain(&mut self.live) {
            if let Row::Tool(tool) = row
                && tool.id == id
                && tool.done
                && tool.output.is_empty()
            {
                tool.set_output(result.clone());
            }
        }
    }

    pub fn count(&self) -> usize {
        self.rows.len()
            + self.live.len()
            + usize::from(!self.stream.is_empty())
            + usize::from(!self.reasoning.is_empty())
    }

    pub fn row(&self, index: usize) -> Option<Row> {
        if index < self.rows.len() {
            return self.rows.get(index).cloned();
        }
        let index = index - self.rows.len();
        if index < self.live.len() {
            return self.live.get(index).cloned();
        }
        let index = index - self.live.len();
        if !self.reasoning.is_empty() {
            if index == 0 {
                return Some(Row::Reasoning(ReasoningBlock {
                    text: self.reasoning.clone().into(),
                    duration: self.reasoning_duration,
                    timing_key: None,
                }));
            }
            return (index == 1 && !self.stream.is_empty()).then(|| {
                Row::Answer(Answer::live(Message::streaming(self.stream.clone().into())))
            });
        }
        (index == 0 && !self.stream.is_empty())
            .then(|| Row::Answer(Answer::live(Message::streaming(self.stream.clone().into()))))
    }

    pub fn accept_correction(&mut self, text: &str) {
        self.seal(Some(Instant::now()), None);
        self.live.push(Row::User(text.to_owned().into()));
    }

    fn seal_reasoning(&mut self, received: Option<Instant>, timing_key: Option<String>) {
        let duration = self.reasoning_duration.take().or(self.clock.finish_reasoning(received));
        if !self.reasoning.is_empty() {
            if let (Some(key), Some(duration)) = (&timing_key, duration) {
                self.recorded_timings.reasoning.insert(key.clone(), duration);
            }
            self.live.push(Row::Reasoning(ReasoningBlock {
                text: std::mem::take(&mut self.reasoning).into(),
                duration,
                timing_key,
            }));
        }
    }

    fn seal(&mut self, received: Option<Instant>, reasoning_key: Option<String>) {
        self.seal_reasoning(received, reasoning_key);
        if !self.stream.is_empty() {
            self.live.push(Row::Answer(Answer::live(Message::new(
                std::mem::take(&mut self.stream).into(),
                false,
            ))));
        }
    }

    pub fn replace_snapshot(&mut self, response: &Value, canonical: bool, keep_stream: bool) {
        let same_runtime = self.runtime == string(response, "session_id");
        if !same_runtime {
            self.activity = Default::default();
            self.controls = Default::default();
            self.reactions.reset_updates();
            self.cache_warm_until = None;
        }
        self.runtime = string(response, "session_id").to_owned();
        self.update_workspace(&response["info"]);
        self.update_model(string(&response["info"], "model"));
        self.update_context(&response["info"]);
        self.clear_applied_choices();
        let deferred = response["messages_omitted"] == true || response["hydrating"] == true;
        let has_history = !deferred
            || response["messages"]
                .as_array()
                .is_some_and(|rows| !rows.is_empty())
            || response["display_messages"]
                .as_array()
                .is_some_and(|rows| !rows.is_empty());
        if has_history {
            self.replace_history(
                response["messages"].as_array(),
                response["display_messages"].as_array(),
            );
            self.history_via_rest = false;
            self.history_partial = false;
            self.history_window = Default::default();
        }
        if !keep_stream {
            self.clock = TurnClock::default();
            self.live.clear();
            self.stream.clear();
            self.reasoning.clear();
            self.reasoning_duration = None;
            self.turn.clear();
            self.missing_prompt = None;
            self.segment = None;
            self.offset = 0;
        }
        self.deduplicate_live_prompt();
        self.prompts.clear();
        self.queued.clear();
        self.unknown.clear();
        self.error = None;
        self.attached = true;
        self.running = response["running"] == true || response["inflight"]["streaming"] == true;
        self.revision = response["revision"].as_u64();
        if canonical {
            self.epoch = string(response, "replay_epoch").to_owned();
            if !keep_stream {
                self.seq = response["last_sequence"].as_u64().unwrap_or_default();
            }
            self.generation = response["execution_generation"]
                .as_u64()
                .unwrap_or_default();
            self.update_pending(&response["pending"]);
            if !keep_stream && self.running {
                self.restore_started_prompt();
            }
            for prompt in response["prompts"].as_array().into_iter().flatten() {
                self.canonical_prompt(string(prompt, "kind"), prompt);
            }
        } else {
            let inflight = &response["inflight"];
            let user = string(inflight, "user");
            if !user.is_empty()
                && inflight["display_kind"] != "hidden"
                && self.rows.last().and_then(Row::prompt_text) != Some(user)
            {
                self.live.push(Row::wire_prompt(user, inflight));
            }
            self.project_inflight(inflight);
            let queued = string(&response["queued"], "user");
            if !queued.is_empty() {
                self.record_queue(String::new(), queued.to_owned().into(), u64::MAX, false, false);
            }
            let error = string(inflight, "error");
            if !error.is_empty() {
                self.seal(None, None);
                self.live.push(Row::Notice(error.to_owned().into()));
            }
            let approval = &response["pending_approval"];
            if approval.is_object() {
                let id = string(approval, "request_id").to_owned();
                self.prompts.insert(
                    id.clone(),
                    Prompt::from_wire("approval", approval, PromptRoute::LegacyApproval(id)),
                );
            }
        }
        for request in response["open_requests"].as_array().into_iter().flatten() {
            self.server_request(request);
        }
        self.running |= !self.prompts.is_empty();
        self.todos.restore(
            &response["todo_state"],
            same_runtime,
            self.running,
            !deferred,
        );
    }

    pub fn replace_history(&mut self, messages: Option<&Vec<Value>>, display: Option<&Vec<Value>>) {
        self.todos
            .replace_history(messages.map(Vec::as_slice), display.map(Vec::as_slice));
        let observed_tools: HashMap<_, _> = self
            .rows
            .iter()
            .chain(&self.live)
            .filter_map(|row| match row {
                Row::Tool(tool) if !tool.id.is_empty() && !tool.output.is_empty() => {
                    Some((tool.id.clone(), tool.output.clone()))
                }
                _ => None,
            })
            .collect();
        self.rows.clear();
        self.user_row_ids.clear();
        self.reactions.restore(messages, display);
        let raw_tools: HashMap<_, _> = messages
            .into_iter()
            .flatten()
            .filter(|row| row["role"] == "tool")
            .filter_map(|row| row["tool_call_id"].as_str().map(|id| (id, &row["content"])))
            .collect();
        self.rows_from(display.or(messages), &raw_tools, &observed_tools);
        self.deduplicate_live_prompt();
    }

    fn deduplicate_live_prompt(&mut self) {
        while self
            .rows
            .last()
            .and_then(Row::prompt_text)
            .zip(self.live.first().and_then(Row::prompt_text))
            .is_some_and(|(saved, live)| saved == live)
        {
            self.live.remove(0);
        }
    }

    fn project_inflight(&mut self, inflight: &Value) {
        let assistant = string(inflight, "assistant");
        let corrections = inflight["corrections"]
            .as_array()
            .map_or(&[][..], Vec::as_slice);
        let positions: Vec<_> = assistant
            .char_indices()
            .map(|(index, _)| index)
            .chain(std::iter::once(assistant.len()))
            .collect();
        let mut start = 0;
        for (index, correction) in corrections.iter().enumerate() {
            let Some(correction) = correction.as_str().filter(|text| !text.trim().is_empty())
            else {
                continue;
            };
            let end = inflight["correction_offsets"][index]
                .as_u64()
                .and_then(|position| positions.get(position as usize))
                .copied()
                .unwrap_or(assistant.len())
                .max(start);
            if start < end {
                self.live.push(Row::Answer(Answer::live(Message::new(
                    assistant[start..end].to_owned().into(),
                    false,
                ))));
            }
            if !matches!(self.rows.last().filter(|_| start == 0), Some(Row::User(last)) if last.raw().as_ref() == correction)
            {
                self.live.push(Row::User(correction.to_owned().into()));
            }
            start = end;
        }
        self.stream = assistant[start..].to_owned();
        self.offset = self.stream.encode_utf16().count();
    }

    pub fn recover_running(&mut self, response: &Value, through: u64) {
        if response["snapshot_required"] == true || response["truncated"] == true {
            return;
        }
        let events = response["events"].as_array().map_or(&[][..], Vec::as_slice);
        let start = events.iter().rposition(|event| {
            event["type"] == "message.start"
                && event["seq"].as_u64().unwrap_or_default() <= through
                && event["execution_generation"]
                    .as_u64()
                    .is_none_or(|generation| generation == self.generation)
        });
        if let Some(start) = start {
            self.seq = events[start]["seq"]
                .as_u64()
                .unwrap_or_default()
                .saturating_sub(1);
            for event in &events[start..] {
                self.apply(event);
            }
        }
        if let Some(requests) = response["open_requests"].as_array() {
            for request in requests {
                self.server_request(request);
            }
        }
    }

    fn rows_from(
        &mut self,
        messages: Option<&Vec<Value>>,
        raw_tools: &HashMap<&str, &Value>,
        observed_tools: &HashMap<String, SharedString>,
    ) {
        let mut tool_indices = HashMap::new();
        let mut turn_start = None;
        for row in messages.into_iter().flatten() {
            let role = string(row, "role");
            let timestamp = row["timestamp"].as_f64().filter(|at| at.is_finite() && *at > 0.);
            if role == "user" {
                turn_start = timestamp.map(|at| (row["session_id"].as_str(), at));
            }
            let duration = if role == "assistant"
                && matches!(row["finish_reason"].as_str(), Some("stop" | "end_turn" | "length"))
                && !row["tool_calls"].as_array().is_some_and(|calls| !calls.is_empty())
            {
                turn_start.take().and_then(|(session_id, start)| {
                    if session_id != row["session_id"].as_str() { return None; }
                    let seconds = timestamp? - start;
                    (seconds > 0.).then(|| (seconds * 1000.).round() as u64)
                })
            } else {
                None
            };
            if row["display_kind"] == "hidden" {
                continue;
            }
            let value = row
                .get("display_content")
                .or_else(|| row.get("text"))
                .filter(|value| !value.is_null())
                .unwrap_or(&row["content"]);
            let mut body = text(value);
            if role == "system"
                && let Some(receipt) = crate::command_receipt::CommandReceipt::from_system(&body)
            {
                self.rows.push(Row::Command(receipt));
                continue;
            }
            if matches!(role, "user" | "assistant")
                && let Some(parts) = value.as_array()
            {
                for source in parts.iter().filter_map(image_part_reference) {
                    if source.contains(['\n', '\r']) {
                        continue;
                    }
                    body.push_str("\n@image:");
                    body.push_str(source);
                }
            }
            if matches!(role, "user" | "system") {
                let original = row["content"].as_str().unwrap_or_default();
                if let Some(notice) = BackgroundNotice::project(
                    if original.trim().is_empty() {
                        &body
                    } else {
                        original
                    },
                    row,
                ) {
                    self.rows.push(Row::Background(notice));
                    continue;
                }
            }
            match role {
                "user" if !body.is_empty() => {
                    if let Some(id) = row["row_id"]
                        .as_u64()
                        .or_else(|| row["id"].as_u64())
                        .filter(|id| *id > 0)
                    {
                        self.user_row_ids.insert(self.rows.len(), id);
                    }
                    self.rows.push(Row::User(body.into()));
                }
                "assistant" => {
                    let reasoning = crate::reasoning::message_reasoning(row);
                    if !reasoning.is_empty() {
                        let timing_key = row["tool_calls"].get(0)
                            .and_then(|call| call["id"].as_str())
                            .filter(|id| !id.is_empty())
                            .map(|id| format!("tool:{id}"))
                            .or_else(|| row["row_id"].as_u64().or_else(|| row["id"].as_u64())
                                .filter(|id| *id > 0).map(|id| format!("reply:{id}")));
                        self.rows.push(Row::Reasoning(ReasoningBlock {
                            text: reasoning.into(), duration: None, timing_key,
                        }));
                    }
                    if !body.is_empty() {
                        let stored_id = row["row_id"]
                            .as_u64()
                            .or_else(|| row["id"].as_u64())
                            .filter(|id| *id > 0);
                        self.rows.push(Row::Answer(Answer {
                            body: Message::new(body.into(), false),
                            timestamp,
                            stored_id,
                            duration,
                        }));
                    }
                    for call in row["tool_calls"].as_array().into_iter().flatten() {
                        let tool = &call["function"];
                        let mut row = Tool::from_payload(tool, false);
                        row.id = string(call, "id").to_owned();
                        if !row.id.is_empty() {
                            tool_indices.insert(row.id.clone(), self.rows.len());
                        }
                        self.rows.push(Row::Tool(row));
                    }
                }
                "tool" => {
                    let mut update = Tool::from_payload(row, true);
                    if let Some(content) = raw_tools
                        .get(update.id.as_str())
                        .filter(|content| !content.is_null())
                    {
                        update.set_output(text(content).into());
                    }
                    if update.output.is_empty() {
                        if let Some(output) = observed_tools.get(&update.id) {
                            update.set_output(output.clone());
                        }
                    }
                    if let Some(Row::Tool(tool)) = tool_indices
                        .remove(&update.id)
                        .and_then(|index| self.rows.get_mut(index))
                    {
                        tool.finish(update);
                    } else {
                        self.rows.push(Row::Tool(update));
                    }
                }
                _ => {}
            }
        }
    }

    /// A snapshot taken mid-turn cleared the live rows. Show the running input
    /// now rather than from the replay of its `message.start`: a long turn's
    /// replay comes back truncated and is skipped, and that start has no text.
    fn restore_started_prompt(&mut self) {
        let Some((_, row)) = &self.started_input else { return };
        let text = string(row, "text");
        if text.is_empty() || row["display_kind"] == "hidden" {
            return;
        }
        let saved = self
            .rows
            .iter()
            .rev()
            .take_while(|row| !matches!(row, Row::Answer(_)))
            .any(|row| row.prompt_text() == Some(text));
        if !saved {
            let prompt = Row::wire_prompt(text, row);
            self.live.push(prompt);
        }
    }

    pub fn missing_prompt_sequence(&self) -> Option<u64> {
        self.missing_prompt.map(|(sequence, _)| sequence)
    }

    pub fn supply_turn_prompt(&mut self, sequence: u64, text: &str, source: &Value) {
        let Some((start, index)) = self.missing_prompt else { return };
        if start == sequence && self.running && !text.is_empty() && index <= self.live.len() {
            self.missing_prompt = None;
            if source["display_kind"] != "hidden" {
                self.live.insert(index, Row::wire_prompt(text, source));
                self.deduplicate_live_prompt();
            }
        }
    }

    fn update_pending(&mut self, pending: &Value) {
        let Some(pending) = pending.as_array() else {
            return;
        };
        self.queued.clear();
        self.unknown.clear();
        self.started_input = None;
        for item in pending {
            let id = string(item, "admission_id").to_owned();
            let body = string(item, "text").to_owned().into();
            match string(item, "status") {
                "queued" if item["display_kind"] != "hidden" => {
                    let can_replace = item["controls"].as_array().is_some_and(|controls| {
                        controls.iter().any(|control| control == "replace")
                    });
                    self.record_queue(
                        id,
                        body,
                        item["sequence"].as_u64().unwrap_or(u64::MAX),
                        can_replace,
                        item["automation"] == true || matches!(string(item,"display_kind"), "process_complete" | "async_delegation_complete" | "internal_notification"),
                    );
                }
                "started" if item["steering"] != true => {
                    self.started_input = Some((id.clone(), item.clone()));
                    if let Some(sequence) = self.missing_prompt_sequence() {
                        self.supply_turn_prompt(sequence, string(item, "text"), item);
                    }
                }
                "unknown" => {
                    if let Some(generation) = item["execution_generation"].as_u64() {
                        let label = if item["display_kind"] == "hidden" {
                            tr("隐藏的请求").into()
                        } else {
                            body
                        };
                        self.unknown.insert(id, (generation, label));
                    }
                }
                _ => {}
            }
        }
    }

    pub fn record_queue(
        &mut self,
        id: String,
        text: SharedString,
        sequence: u64,
        can_replace: bool,
        automation: bool,
    ) {
        self.queued.retain(|entry| entry.id != id);
        self.queued.push(QueuedTurn {
            id,
            text,
            sequence,
            can_replace,
            automation,
        });
        self.queued.sort_by_key(|entry| entry.sequence);
    }

    pub fn take_queued(&mut self, id: &str) -> Option<QueuedTurn> {
        let index = self.queued.iter().position(|entry| entry.id == id)?;
        Some(self.queued.remove(index))
    }

    pub fn canonical_prompt(&mut self, kind: &str, value: &Value) {
        let id = string(value, "prompt_id").to_owned();
        if id.is_empty() {
            return;
        }
        let route = PromptRoute::Canonical {
            id: id.clone(),
            generation: value["execution_generation"]
                .as_u64()
                .unwrap_or(self.generation),
            kind: kind.to_owned(),
        };
        self.prompts
            .insert(id, Prompt::from_wire(kind, value, route));
    }

    pub fn server_request(&mut self, frame: &Value) -> bool {
        let kind = string(frame, "method");
        if !matches!(kind, "approval" | "clarify") {
            return false;
        }
        let params = &frame["params"];
        let id = frame["id"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| frame["id"].to_string());
        let key = params["request_id"].as_str().unwrap_or(&id).to_owned();
        self.prompts.insert(
            key,
            Prompt::from_wire(kind, params, PromptRoute::Request(frame["id"].clone())),
        );
        true
    }

    pub fn has_side_result(&self, id: &str) -> bool {
        self.command_receipts
            .iter()
            .chain(&self.side_results)
            .any(|receipt| receipt.task_id.as_deref() == Some(id))
    }

    pub fn apply(&mut self, event: &Value) {
        // Replayed frames have sequence numbers but no occurrence time.
        self.apply_received(event, None);
    }

    pub fn apply_received(&mut self, event: &Value, received: Option<Instant>) {
        let seq = event["seq"].as_u64().unwrap_or(0);
        let kind = string(event, "type");
        let payload = &event["payload"];
        if matches!(kind, "session.control.update" | "message.reaction")
            && (event["session_id"].as_str().is_some_and(|id| id != self.runtime)
                || event["profile"].as_str().is_some_and(|p| {
                    !p.is_empty() && !self.profile.is_empty() && p != self.profile
                }))
        {
            return;
        }
        // Side agents outlive the turn that launched them. Their results are absent
        // from snapshots, even when a parked event falls below the snapshot cursor.
        if matches!(kind, "btw.complete" | "background.complete") {
            let profile = string(event, "profile");
            if profile.is_empty() || self.profile.is_empty() || profile == self.profile {
                self.seq = self.seq.max(seq);
                let id = string(payload, "task_id").trim();
                self.side_tasks.remove(id);
                if !self.has_side_result(id)
                    && let Some(result) = crate::command_receipt::CommandReceipt::side_result(kind, payload)
                {
                    self.side_results.push(result);
                }
            }
            return;
        }
        if seq > 0 && seq <= self.seq {
            return;
        }
        self.seq = self.seq.max(seq);
        if kind == "message.reaction" {
            self.reaction_event(payload);
            return;
        }
        if kind == "session.control.update" {
            self.controls.update(payload);
            return;
        }
        if matches!(kind, "message.start" | "message.delta" | "message.complete" | "tool.start" | "tool.complete") {
            self.last_turn_activity = Some(std::time::Instant::now());
        }
        let agent_event = matches!(
            kind,
            "subagent.spawn_requested"
                | "subagent.start"
                | "subagent.progress"
                | "subagent.tool"
                | "subagent.complete"
        );
        if agent_event {
            self.activity.agent_event(kind, payload);
            return;
        }
        if let Some(generation) = event["execution_generation"].as_u64() {
            if generation < self.generation && !matches!(kind, "session.title" | "session.updated")
            {
                return;
            }
            if generation > self.generation {
                self.clock = TurnClock::default();
            }
            self.generation = generation;
        }
        match kind {
            "message.start" => {
                let turn = string(payload, "turn_id");
                if !turn.is_empty() && self.turn == turn {
                    return;
                }
                self.seal(received, None);
                self.clock.start_turn(received);
                self.turn = turn.to_owned();
                self.segment = None;
                self.offset = 0;
                self.running = true;
                self.todos.live_in_turn = false;
                let id = event["admission_id"]
                    .as_str()
                    .or_else(|| payload["admission_id"].as_str());
                let queued = self.take_queued(id.unwrap_or_default());
                let started = self
                    .started_input
                    .take()
                    .filter(|(started, _)| id.is_some_and(|id| id == started))
                    .map(|(_, row)| row);
                let given = string(payload, "text");
                let (user, payload) = if !given.is_empty() {
                    (given, payload)
                } else if let Some(row) = &queued {
                    (row.text.as_ref(), payload)
                } else if let Some(row) = &started {
                    (string(row, "text"), row)
                } else {
                    ("", payload)
                };
                self.missing_prompt = (user.is_empty()
                    && !self.live.last().is_some_and(|last| last.prompt_text().is_some()))
                    .then_some((seq, self.live.len()));
                if !user.is_empty()
                    && payload["display_kind"] != "hidden"
                    && !self.live.last().or_else(|| self.rows.last()).is_some_and(|last| {
                        last.prompt_text() == Some(user) ||
                            matches!(last, Row::User(last) if last.display().as_ref() == user)
                    })
                {
                    self.live.push(Row::wire_prompt(user, payload));
                }
            }
            "message.delta" => {
                self.running = true;
                let segment = payload["segment"].as_u64();
                if let (Some(last), Some(next)) = (self.segment, segment) {
                    if next < last {
                        return;
                    }
                    if next > last {
                        self.seal(received, None);
                        self.offset = 0;
                    }
                }
                if segment.is_some() {
                    self.segment = segment;
                }
                if let Some(chunk) = payload["text"].as_str() {
                    let offset = payload["offset"]
                        .as_u64()
                        .map(|n| n as usize)
                        .unwrap_or(self.offset);
                    if offset > self.offset {
                        // The next snapshot must rebuild this stream even if its generation is unchanged.
                        self.seq = 0;
                        self.refresh = true;
                        return;
                    }
                    let mut remaining = self.offset.saturating_sub(offset);
                    let mut start = 0;
                    for ch in chunk.chars() {
                        if remaining == 0 {
                            break;
                        }
                        remaining = remaining.saturating_sub(ch.len_utf16());
                        start += ch.len_utf8();
                    }
                    if start < chunk.len() && self.reasoning_duration.is_none() {
                        self.reasoning_duration = self.clock.finish_reasoning(received);
                    }
                    self.stream.push_str(&chunk[start..]);
                    self.offset = self.offset.max(offset + chunk.encode_utf16().count());
                }
            }
            "message.interim" => {
                let segment = payload["segment"].as_u64();
                if matches!((segment, self.segment), (Some(a), Some(b)) if a < b) {
                    return;
                }
                let value = string(payload, "text");
                if !value.is_empty() {
                    self.stream = value.to_owned();
                }
                self.seal(received, None);
                self.offset = 0;
                self.segment = segment.map(|n| n + 1);
            }
            "reasoning.delta" | "thinking.delta" => {
                let chunk = string(payload, "text");
                if !chunk.is_empty() {
                    if self.reasoning.is_empty() {
                        self.clock.start_reasoning(received);
                    }
                    self.reasoning.push_str(chunk);
                }
            }
            "reasoning.available" => {
                let value = string(payload, "text");
                if !value.trim().is_empty() {
                    if self.reasoning_duration.is_none() {
                        self.reasoning_duration = self.clock.finish_reasoning(received);
                    }
                    self.reasoning = value.to_owned();
                }
            }
            "tool.start" => {
                let tool = Tool::from_payload(payload, false);
                let key = (!tool.id.is_empty()).then(|| format!("tool:{}", tool.id));
                self.seal_reasoning(received, key);
                self.clock.start_tool(&tool.id, received);
                self.live.push(Row::Tool(tool));
            }
            "todo.updated" => {
                if self.todos.apply(payload) {
                    self.todos.live_in_turn = self.running;
                }
            }
            "tool.complete" => {
                if crate::session_todos::is_todo_tool(
                    payload["name"]
                        .as_str()
                        .or_else(|| payload["tool_name"].as_str())
                        .unwrap_or_default(),
                    payload.get("args").unwrap_or(&payload["arguments"]),
                ) && self.todos.apply(payload)
                {
                    self.todos.live_in_turn = self.running;
                }
                let mut update = Tool::from_payload(payload, true);
                let measured = self.clock.finish_tool(&update.id, received);
                update.duration = update.duration.or(measured);
                if !update.id.is_empty()
                    && let Some(duration) = update.duration
                {
                    self.recorded_timings.tools.insert(update.id.clone(), duration);
                }
                if let Some(Row::Tool(tool)) = self.live.iter_mut().rev()
                    .find(|row| matches!(row, Row::Tool(tool) if !tool.id.is_empty() && tool.id == update.id))
                {
                    tool.finish(update);
                } else {
                    self.live.push(Row::Tool(update));
                }
            }
            "message.complete" => {
                self.update_context(payload);
                let final_text = text(&payload["text"]);
                if !final_text.is_empty() && payload["response_reused"] != true {
                    self.stream = final_text;
                }
                let answer_index = self.live.len() + usize::from(!self.reasoning.is_empty());
                let final_id = payload["persisted_turn"]["final_assistant_row_id"]
                    .as_u64().filter(|id| *id > 0);
                self.seal(received, final_id.map(|id| format!("reply:{id}")));
                if let Some(Row::Answer(answer)) = self.live.get_mut(answer_index) {
                    answer.body.live_row_id = final_id;
                }
                if let Some(duration) = self.clock.finish_turn(received)
                    && matches!(payload["status"].as_str(), None | Some("complete"))
                {
                    if let Some(Row::Answer(answer)) = self.live.get_mut(answer_index) {
                        answer.duration = Some(duration);
                    }
                    if let Some(id) = final_id {
                        self.recorded_timings.replies.insert(id, duration);
                    }
                }
                self.running = false;
                self.missing_prompt = None;
                self.todos.live_in_turn = false;
                self.prompts.clear();
                let error = payload["error"]
                    .as_str()
                    .or_else(|| payload["warning"].as_str())
                    .unwrap_or_default();
                self.turn_error = (!error.is_empty()).then(|| error.to_owned());
                self.refresh = true;
            }
            "approval.request" if payload["prompt_id"].is_null() => {
                let id = string(payload, "request_id").to_owned();
                self.prompts.entry(id.clone()).or_insert_with(|| {
                    Prompt::from_wire("approval", payload, PromptRoute::LegacyApproval(id))
                });
            }
            "approval.request" => self.canonical_prompt("approval", payload),
            "clarify.request" => self.canonical_prompt("clarify", payload),
            "approval.settled" | "clarify.settled" => {
                self.prompts.remove(string(payload, "prompt_id"));
            }
            "approval.cancelled" => {
                self.prompts.remove(string(payload, "request_id"));
            }
            "request.cancel" => {
                let id = &payload["id"];
                self.prompts.retain(|_, prompt| !matches!(&prompt.route, PromptRoute::Request(other) if id == other));
            }
            "session.info" | "session.updated" => {
                self.update_workspace(payload);
                if let Some(model) = payload["model"]
                    .as_str()
                    .or_else(|| payload["committed_model"].as_str())
                {
                    self.update_model(model);
                }
                self.update_context(payload);
                self.clear_applied_choices();
                self.update_pending(&payload["pending"]);
                if kind == "session.info" && self.running && payload["running"] == false {
                    // Confirm the idle edge (and the queue) together in a fresh owner snapshot.
                    self.refresh = true;
                }
                if let Some(generation) = payload["execution_generation"].as_u64() {
                    self.generation = self.generation.max(generation);
                }
            }
            "session.usage" => self.update_context(payload),
            "error" | "notice" => {
                if let Some(message) = payload["message"]
                    .as_str()
                    .or_else(|| payload["text"].as_str())
                {
                    self.live.push(Row::Notice(message.to_owned().into()));
                }
            }
            _ => {}
        }
    }

    fn update_workspace(&mut self, info: &Value) {
        if let Some(provider) = info["provider"].as_str()
            && !provider.is_empty()
            && provider != self.provider.as_ref()
        {
            self.context = None;
            self.cache_warm_until = None;
        }
        if !info
            .as_object()
            .is_some_and(|info| info.contains_key("service_tier"))
            && let Some(fast) = info["fast"].as_bool()
        {
            self.speed = if fast { "fast".into() } else { "normal".into() };
        }
        for (field, key) in [
            (&mut self.branch, "branch"),
            (&mut self.cwd, "cwd"),
            (&mut self.provider, "provider"),
            (&mut self.effort, "reasoning_effort"),
            (&mut self.effort_on_wire, "reasoning_effort_wire"),
            (&mut self.speed, "service_tier"),
        ] {
            if let Some(value) = info.get(key) {
                *field = SharedString::from(value.as_str().unwrap_or_default().to_owned());
            }
        }
    }

    pub fn update_model(&mut self, model: &str) {
        if !model.is_empty() && model != self.model.as_ref() {
            self.model = model.to_owned().into();
            self.context = None;
            self.cache_warm_until = None;
        }
    }

    pub fn update_context(&mut self, value: &Value) {
        let stats = value.get("usage").unwrap_or(value);
        let model = stats["model"].as_str().or_else(|| value["model"].as_str());
        if model.is_some_and(|model| {
            !model.is_empty() && !self.model.is_empty() && model != self.model.as_ref()
        }) {
            return;
        }
        if let Some(deadline) = stats["cache_warm_until"].as_f64()
            .or_else(|| value["prompt_cache_warm_until"].as_f64())
        {
            self.cache_warm_until = Some(deadline.ceil() as i64);
        } else if stats["calls"].is_number() {
            // Complete usage snapshots omit the deadline when this route no longer has a known window.
            self.cache_warm_until = None;
        }
        let Some(used) = stats["context_used"]
            .as_u64()
            .or_else(|| stats["last_prompt_tokens"].as_u64())
        else {
            return;
        };
        let Some(maximum) = stats["context_max"]
            .as_u64()
            .or_else(|| stats["context_length"].as_u64())
            .filter(|value| *value > 0)
        else {
            return;
        };
        let estimated = stats["context_estimated"] == true
            || stats["context_source"]
                .as_str()
                .is_some_and(|source| !source.is_empty() && source != "provider_usage");
        if used == 0 && (self.context.is_some() || stats["estimated_total"] == 0) {
            return;
        }
        self.context = Some(ContextUsage {
            used,
            maximum,
            estimated,
            cache_hit: stats["cache_hit_pct"].as_f64(),
        });
    }

    fn clear_applied_choices(&mut self) {
        if self.next_model.as_ref().is_some_and(|model| {
            self.model.as_ref() == model.id
                && (self.provider.is_empty() || self.provider.as_ref() == model.provider)
        }) {
            self.next_model = None;
        }
        if self
            .next_effort
            .as_ref()
            .is_some_and(|effort| self.effort.as_ref() == effort)
        {
            self.next_effort = None;
        }
    }
}

#[derive(Clone, Copy)]
pub struct ContextUsage {
    pub used: u64,
    pub maximum: u64,
    pub estimated: bool,
    pub cache_hit: Option<f64>,
}

#[cfg(test)]
mod side_prompt_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn side_results_survive_replay_without_changing_the_main_turn() {
        let mut session = Session {
            profile: "work".into(),
            running: true,
            generation: 5,
            stream: "partial".into(),
            seq: 10,
            ..Default::default()
        };
        session.side_tasks.insert("bg_1".into());
        let question = json!({
            "type":"btw.complete", "seq":9, "execution_generation":4,
            "payload":{"task_id":"btw_2","question":"Which file?", "text":" src/main.rs "}
        });
        session.apply(&question);
        session.apply(&question);
        assert_eq!(session.side_results.len(), 1);
        assert_eq!(session.side_results[0].output, "Which file?\nsrc/main.rs");
        session.command_receipts.append(&mut session.side_results);
        session.apply(&question);
        assert!(session.side_results.is_empty());
        session.apply(&json!({
            "type":"background.complete", "seq":11, "execution_generation":6,
            "profile":"work", "payload":{"task_id":"bg_1", "text":"done"}
        }));
        assert_eq!(session.side_results[0].command, "background");
        assert!(session.has_side_result("bg_1"));
        assert!(session.side_tasks.is_empty());
        assert_eq!(session.seq, 11);
        assert_eq!(session.generation, 5);
        assert!(session.running);
        assert_eq!(session.stream, "partial");
        assert!(session.live.is_empty() && session.queued.is_empty());
    }

    #[test]
    fn ignore_foreign_and_empty_results_and_keep_task_errors_local() {
        let mut session = Session::default();
        session.profile = "work".into();
        session.apply(&json!({
            "type":"background.complete", "profile":"other",
            "payload":{"task_id":"bg_1", "text":"private"}
        }));
        session.apply(&json!({"type":"btw.complete", "payload":{"task_id":"btw_2","text":" "}}));
        assert!(session.side_results.is_empty());
        session.apply(&json!({
            "type":"background.complete", "payload":{"task_id":"bg_1", "text":"error: timeout"}
        }));
        assert!(session.side_results[0].output.contains("timeout"));
        assert!(session.error.is_none() && session.turn_error.is_none());
    }
}

#[cfg(test)]
mod queued_preview_tests {
    use super::*;

    fn automation_turn(text: &str) -> QueuedTurn {
        QueuedTurn {
            id: "a".into(),
            text: text.to_owned().into(),
            sequence: 1,
            can_replace: false,
            automation: true,
        }
    }

    #[test]
    fn batch_process_notice_previews_count_and_first_command() {
        let text = concat!(
            "[IMPORTANT: 3 background process results arrived while this session was busy. ",
            "Treat them as one batch and give one consolidated response; preserve failures and actionable results.]\n\n",
            "[IMPORTANT: Background process proc_e51ab9beeca6 exited (exit code -15, SIGTERM).\n",
            "Command: cd /home/luis/.hermes/cache/scratch && DISPLAY=:99 /tmp/app\n",
            "Output:\nbash: 此 shell 中无任务控制\n]\n\n",
            "[IMPORTANT: Background process proc_6f886399cde4 completed normally (exit code 0).\n",
            "Command: Xvfb :99 -screen 0 1600x1000x24\nOutput:\n]\n"
        );
        let preview = automation_turn(text).preview();
        assert!(preview.contains("3 项"), "{preview}");
        assert!(preview.contains("DISPLAY=:99 /tmp/app"), "{preview}");
        assert!(!preview.contains("[IMPORTANT:"), "{preview}");
    }

    #[test]
    fn single_process_notice_preview_still_uses_its_own_command() {
        let text = concat!(
            "[IMPORTANT: Background process proc_25a507ae49c1 exited (exit code -15, SIGTERM).\n",
            "Command: Xvfb :99\nOutput:\n]\n"
        );
        let preview = automation_turn(text).preview();
        assert!(preview.ends_with("· Xvfb :99"), "{preview}");
        assert!(!preview.contains("[IMPORTANT:"), "{preview}");
    }
}
