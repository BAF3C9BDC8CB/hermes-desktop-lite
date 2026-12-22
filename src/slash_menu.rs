use crate::theme::{ink, rgb, rgba};

use crate::i18n::text as tr;

use std::{
    collections::{HashMap, HashSet, VecDeque},
    time::Duration,
};

use gpui::{
    ClipboardItem, Context, Div, EntityInputHandler, Focusable, ScrollHandle, SharedString, Task,
    Window, div, prelude::*, px,
};
use serde_json::{Value, json};

use crate::{
    command_receipt::CommandReceipt,
    session::{Row, SessionTarget, Summary, string},
    settings::{LaunchOptions, Prepared, SkillSubmission},
    style::{ACCENT, INK, MUTED},
};

use super::{Call, Desktop, model_controls::Picker, rpc_error};

const SKILL_GROUP: &str = "技能";

const GROUPS: &[&str] = &[
    "会话",
    "配置",
    "工具与技能",
    "信息",
    "自定义命令",
    "插件命令",
    SKILL_GROUP,
];
const LOCAL_COMMANDS: &[(&str, &str, &str)] = &[
    ("new", "新开一个聊天标签", "会话"),
    ("resume", "查找并打开历史会话", "会话"),
    ("find", "在当前会话中查找", "会话"),
    ("branch", "将当前会话分叉到新标签", "会话"),
    ("title", "重命名当前会话", "会话"),
    ("save", "保存当前会话", "会话"),
    ("stop", "停止当前回复", "会话"),
    ("agents", "查看当前会话的后台工作", "会话"),
    ("kanban", "打开任务看板", "工具与技能"),
    ("model", "选择对话模型", "配置"),
    ("reasoning", "设置推理强度和思考显示", "配置"),
    ("settings", "打开设置", "配置"),
    ("files", "查看工作区文件", "工具与技能"),
    ("review", "审查工作区改动", "工具与技能"),
    ("cron", "管理当前配置档案的定时任务", "工具与技能"),
    ("copy", "复制最后一条助手回复", "信息"),
    ("version", "查看网关版本", "信息"),
    ("help", "浏览会话和快捷操作", "信息"),
    ("commands", "浏览斜杠命令和技能", "信息"),
];

const REMOTE_COMMANDS: &[(&str, &str, &str)] = &[
    ("status", "查看会话和模型状态", "会话"),
    ("context", "查看上下文用量和压缩信息", "会话"),
    ("personality", "查看或选择会话人格", "配置"),
    ("profile", "查看当前配置档案", "信息"),
    ("usage", "查看用量和限额", "信息"),
    ("whoami", "查看当前命令权限", "信息"),
    ("diff", "查看工作区差异", "信息"),
    ("bundles", "列出技能组合", "工具与技能"),
    ("skills", "查看待审核的技能", "工具与技能"),
    ("memory", "查看待审核的记忆", "工具与技能"),
    ("suggestions", "查看自动化建议", "工具与技能"),
];

const REASONING_EFFORTS: &[&str] = &[
    "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
];
const REASONING_DISPLAY: &[&str] = &["show", "hide", "on", "off", "full", "clamp"];

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum SidePrompt {
    Btw,
    Background,
}

impl SidePrompt {
    fn parse(name: &str) -> Option<Self> {
        if name.eq_ignore_ascii_case("btw") {
            Some(Self::Btw)
        } else if name.eq_ignore_ascii_case("background") || name.eq_ignore_ascii_case("bg") {
            Some(Self::Background)
        } else {
            None
        }
    }

    fn method(self) -> &'static str {
        match self {
            Self::Btw => "prompt.btw",
            Self::Background => "prompt.background",
        }
    }

    fn command(self) -> &'static str {
        match self {
            Self::Btw => "btw",
            Self::Background => "background",
        }
    }
}

fn slash_parts(text: &str) -> Option<(&str, &str)> {
    let body = text.trim().strip_prefix('/')?;
    let (name, arg) = body.split_once(char::is_whitespace).unwrap_or((body, ""));
    Some((name, arg.trim()))
}

pub(super) fn is_side_prompt(text: &str) -> bool {
    slash_parts(text).is_some_and(|(name, _)| SidePrompt::parse(name).is_some())
}

pub(super) struct SideRequest {
    scope: Scope,
    kind: SidePrompt,
    text: String,
}

impl SideRequest {
    fn params(&self) -> Value {
        let mut params = json!({"session_id": self.scope.runtime, "text": self.text});
        if !self.scope.profile.is_empty() {
            params["profile"] = json!(self.scope.profile);
        }
        params
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Scope {
    pub(super) draft: String,
    pub(super) runtime: String,
    pub(super) profile: String,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Lookup {
    scope: Scope,
    text: String,
    catalog: bool,
    arguments: bool,
    preserve_draft: bool,
}

#[derive(Clone)]
struct Choice {
    name: String,
    hint: SharedString,
    skill: bool,
    group: &'static str,
    options: Vec<String>,
    browse: bool,
}

impl Choice {
    fn new(name: &str, hint: &str, group: &'static str, skill: bool) -> Self {
        Self {
            name: name.to_owned(),
            hint: hint.to_owned().into(),
            skill,
            group,
            options: Vec::new(),
            browse: true,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Route {
    Local,
    Side(SidePrompt),
    Exec,
    Desktop,
    LocalOrUnavailable,
    Skill,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ArgumentMode {
    Bare,
    Options,
    Text,
    Mixed,
}

#[derive(Clone, Debug)]
struct CommandMeta {
    route: Route,
    mode: ArgumentMode,
    /// First-word whitelist (`desktop_subcommands`, otherwise `sub`); empty means unrestricted.
    allowed: Vec<String>,
    /// Completion candidates after `valid_name` filtering.
    choices: Vec<String>,
    desktop: Option<String>,
}

#[derive(Default, Clone)]
struct Catalog {
    choices: Vec<Choice>,
    /// Lowercase name without `/` to canonical name without `/`.
    aliases: HashMap<String, String>,
    /// Lowercase name without `/` to the notice shown instead of running it.
    retired: HashMap<String, String>,
    meta: HashMap<String, CommandMeta>,
}

#[derive(Default)]
enum CatalogStatus {
    #[default]
    Loading,
    Ready,
    Unavailable,
}

#[derive(Default)]
pub(super) struct SlashMenu {
    query: Option<Lookup>,
    dismissed: Option<Lookup>,
    rows: Vec<Choice>,
    cursor: usize,
    explicit: bool,
    scroll: ScrollHandle,
    debounce: Option<Task<()>>,
    catalogs: VecDeque<(Scope, Catalog)>,
    catalog_status: CatalogStatus,
    unavailable: HashSet<SidePrompt>,
    outputs: HashMap<String, (String, SharedString)>,
}

impl Desktop {
    pub(super) fn command_scope(&self) -> Scope {
        let session = self
            .selected
            .as_ref()
            .and_then(|key| self.sessions.get(key))
            .filter(|session| session.attached && !session.loading);
        Scope {
            draft: self.key(),
            runtime: session
                .map(|session| session.runtime.clone())
                .unwrap_or_default(),
            profile: session
                .map(|session| session.profile.clone())
                .unwrap_or_else(|| self.model_profile()),
        }
    }

    fn current_catalog(&self) -> Option<&Catalog> {
        catalog_for(&self.slash_menu.catalogs, &self.command_scope())
    }

    /// Whether the gateway catalog for the current scope has arrived.
    pub(super) fn catalog_loaded(&self) -> bool {
        self.current_catalog().is_some()
    }

    /// Fetches `commands.catalog` for the current scope before the user types `/`, so catalog
    /// commands stay routable and `/` never opens with only the static local list. A scope flip
    /// (draft → attached, session reload) changes the runtime id, and an on-demand lookup during
    /// typing loses the race against a pasted `/goal ...`: without this the command falls through
    /// to `send_text` as plain prompt.
    pub(super) fn ensure_slash_catalog(&mut self, cx: &mut Context<Self>) {
        if self.out.is_none() {
            return;
        }
        let scope = self.command_scope();
        if self.slash_menu.catalogs.iter().any(|(owner, _)| owner == &scope) {
            return;
        }
        if self.pending.values().any(|call| {
            matches!(call, Call::SlashSuggestions(lookup)
                if lookup.catalog && lookup.scope == scope)
        }) {
            return;
        }
        let mut params = json!({});
        if !scope.runtime.is_empty() {
            params["session_id"] = json!(scope.runtime);
        }
        if !scope.profile.is_empty() {
            params["profile"] = json!(scope.profile);
        }
        let lookup = Lookup {
            scope,
            text: "/".to_owned(),
            catalog: true,
            arguments: false,
            preserve_draft: false,
        };
        if self.call(
            "commands.catalog",
            params,
            Call::SlashSuggestions(lookup.clone()),
        ) {
            cx.notify();
        } else {
            self.slash_lookup_failed(&lookup);
        }
    }

    /// Whether `send_text` will submit into `key` instead of returning without a word.
    fn session_can_submit(&self, key: &str) -> bool {
        !self.busy_input_saving()
            && !self
                .workspace()
                .is_some_and(|workspace| workspace.pending_rewrites.contains_key(key))
            && self.sessions.get(key).is_some_and(|session| {
                session_submittable(session.attached, session.loading, session.submitting)
            })
    }

    pub(super) fn slash_changed(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(query) = text.strip_prefix('/').filter(|query| query.len() < 100) else {
            self.slash_menu.query = None;
            self.slash_menu.debounce = None;
            self.slash_menu.dismissed = None;
            return;
        };
        let arguments = self.slash_argument(text).is_some();
        if !arguments && !query.is_empty() && !valid_name(query) {
            self.slash_menu.query = None;
            self.slash_menu.debounce = None;
            self.slash_menu.dismissed = None;
            return;
        }
        let scope = self.command_scope();
        let lookup = Lookup {
            scope,
            text: text.to_owned(),
            catalog: query.is_empty(),
            arguments,
            preserve_draft: false,
        };
        if self.slash_menu.query.as_ref() == Some(&lookup) {
            return;
        }
        self.start_slash_lookup(lookup, cx);
    }

    pub(super) fn open_slash_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.out.is_none() {
            return;
        }
        let value = self.composer.read(cx).value();
        self.composer.update(cx, |field, cx| {
            if value.is_empty() {
                field.replace("/", window, cx);
            }
            field.focus(window, cx);
        });
        self.dismiss_reference(cx);
        if value.is_empty()
            || self.slash_argument(&value).is_some()
            || value
                .strip_prefix('/')
                .is_some_and(|query| query.is_empty() || valid_name(query))
        {
            self.slash_changed(if value.is_empty() { "/" } else { &value }, cx);
            self.slash_menu.dismissed = None;
        } else {
            self.start_slash_lookup(
                Lookup {
                    scope: self.command_scope(),
                    text: "/".to_owned(),
                    catalog: true,
                    arguments: false,
                    preserve_draft: true,
                },
                cx,
            );
        }
        cx.notify();
    }

    fn start_slash_lookup(&mut self, lookup: Lookup, cx: &mut Context<Self>) {
        self.slash_menu.query = Some(lookup.clone());
        self.slash_menu.dismissed = None;
        self.slash_menu.cursor = 0;
        self.slash_menu.explicit = false;
        self.slash_menu.scroll = ScrollHandle::new();
        self.slash_menu.debounce = None;
        self.slash_menu.catalog_status = CatalogStatus::Loading;
        self.collect_slash_rows(&lookup, Vec::new());
        if self.out.is_some() {
            self.slash_menu.debounce = Some(cx.spawn(async move |handle, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(70))
                    .await;
                let _ = handle.update(cx, |this, _| this.request_slash(lookup));
            }));
        }
    }

    pub(super) fn refresh_slash_connection(&mut self, cx: &mut Context<Self>) {
        self.slash_menu.unavailable.clear();
        self.slash_menu.catalogs.clear();
        self.slash_menu.query = None;
        let text = self.composer.read(cx).value();
        self.slash_changed(&text, cx);
        self.ensure_slash_catalog(cx);
    }

    pub(super) fn refresh_slash_scope(&mut self, cx: &mut Context<Self>) {
        let scope = self.command_scope();
        if let Some(query) = self
            .slash_menu
            .query
            .clone()
            .filter(|query| query.scope.draft == scope.draft && query.scope != scope)
        {
            self.start_slash_lookup(Lookup { scope, ..query }, cx);
            cx.notify();
            return;
        }
        self.ensure_slash_catalog(cx);
    }

    fn request_slash(&mut self, lookup: Lookup) {
        if self.slash_menu.query.as_ref() != Some(&lookup) || self.command_scope() != lookup.scope {
            return;
        }
        let mut params = json!({});
        if !lookup.scope.runtime.is_empty() {
            params["session_id"] = json!(lookup.scope.runtime);
        }
        if !lookup.scope.profile.is_empty() {
            params["profile"] = json!(lookup.scope.profile);
        }
        if !lookup.catalog
            && !lookup.arguments
            && !self
                .slash_menu
                .catalogs
                .iter()
                .any(|(scope, _)| scope == &lookup.scope)
        {
            let mut catalog = lookup.clone();
            catalog.catalog = true;
            self.call(
                "commands.catalog",
                params.clone(),
                Call::SlashSuggestions(catalog),
            );
        }
        let method = if lookup.catalog {
            "commands.catalog"
        } else {
            params["text"] = json!(lookup.text);
            "complete.slash"
        };
        if !self.call(method, params, Call::SlashSuggestions(lookup.clone())) {
            self.slash_lookup_failed(&lookup);
        }
    }

    fn slash_argument<'a>(&self, text: &'a str) -> Option<(&'a str, &'a str)> {
        let (command, tail) = split_argument(text)?;
        let name = command.trim_start_matches('/');
        let offers = command.eq_ignore_ascii_case("/reasoning")
            || command.eq_ignore_ascii_case("/save")
            || catalog_for(&self.slash_menu.catalogs, &self.command_scope()).is_some_and(
                |catalog| {
                    catalog.choices.iter().any(|row| {
                        row.name.eq_ignore_ascii_case(name) && !row.options.is_empty()
                    })
                },
            );
        offers.then_some((command, tail))
    }

    pub(super) fn slash_lookup_failed(&mut self, lookup: &Lookup) {
        if self.slash_menu.query.as_ref() == Some(lookup) {
            self.slash_menu.catalog_status = CatalogStatus::Unavailable;
        }
    }

    pub(super) fn slash_response(
        &mut self,
        lookup: Lookup,
        response: &Value,
        cx: &mut Context<Self>,
    ) {
        if lookup.arguments {
            if self.slash_menu.query.as_ref() != Some(&lookup)
                || self.command_scope() != lookup.scope
            {
                return;
            }
            let args: Vec<_> = response["items"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|item| {
                    let name = item["text"].as_str()?;
                    valid_name(name).then(|| Choice::new(name, string(item, "meta"), "", false))
                })
                .collect();
            self.slash_menu.catalog_status = CatalogStatus::Ready;
            self.collect_slash_rows(&lookup, args);
            cx.notify();
            return;
        }
        let items: Vec<Choice> = if lookup.catalog {
            Vec::new()
        } else {
            response["items"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|item| {
                    let name = item["text"].as_str()?.trim_start_matches('/');
                    (item["kind"] == "skill" && valid_name(name))
                        .then(|| Choice::new(name, string(item, "meta"), SKILL_GROUP, true))
                })
                .collect()
        };
        let previous = self
            .slash_menu
            .catalogs
            .iter()
            .position(|(scope, _)| scope == &lookup.scope);
        if lookup.catalog || previous.is_some() || !items.is_empty() {
            let mut known = previous
                .and_then(|index| self.slash_menu.catalogs.remove(index))
                .map(|(_, catalog)| catalog)
                .unwrap_or_default();
            if lookup.catalog {
                known = build_catalog(response);
            } else {
                for choice in items {
                    if !known
                        .choices
                        .iter()
                        .any(|row| row.name.eq_ignore_ascii_case(&choice.name))
                    {
                        known.choices.push(choice);
                    }
                }
            }
            self.slash_menu
                .catalogs
                .push_back((lookup.scope.clone(), known));
            if self.slash_menu.catalogs.len() > 12 {
                self.slash_menu.catalogs.pop_front();
            }
        }
        let current = self.slash_menu.query.clone().filter(|current| {
            !current.arguments
                && current.scope == lookup.scope
                && (lookup.catalog || current == &lookup)
                && self.command_scope() == lookup.scope
        });
        if let Some(current) = current {
            self.slash_menu.catalog_status = CatalogStatus::Ready;
            self.collect_slash_rows(&current, Vec::new());
            cx.notify();
        }
    }

    fn collect_slash_rows(&mut self, lookup: &Lookup, matched: Vec<Choice>) {
        let old = self
            .slash_menu
            .rows
            .get(self.slash_menu.cursor)
            .map(|row| row.name.clone());
        let catalog = catalog_for(&self.slash_menu.catalogs, &lookup.scope)
            .map(|catalog| catalog.choices.as_slice())
            .unwrap_or_default();
        let rows = slash_rows(lookup, catalog, &self.slash_menu.unavailable, &matched);
        self.slash_menu.cursor = old
            .as_ref()
            .and_then(|name| rows.iter().position(|row| &row.name == name))
            .unwrap_or(0);
        self.slash_menu.rows = rows;
    }

    pub(super) fn slash_is_open(&self, window: &Window, cx: &Context<Self>) -> bool {
        self.out.is_some()
            && self.slash_menu.query != self.slash_menu.dismissed
            && self.slash_menu.query.as_ref().is_some_and(|query| {
                query.scope.draft == self.key()
                    && (query.preserve_draft || !self.slash_menu.rows.is_empty())
            })
            && self.composer.read(cx).focus_handle(cx).is_focused(window)
            && !self.settings_open
            && !self.palette.open
            && !self.media.is_open()
            && self.rewrite_editor.is_none()
    }

    pub(super) fn move_slash(&mut self, previous: bool, cx: &mut Context<Self>) {
        let count = self.slash_menu.rows.len();
        if count == 0 {
            return;
        }
        let cursor = self.slash_menu.cursor;
        self.slash_menu.cursor = if previous {
            (cursor + count - 1) % count
        } else {
            (cursor + 1) % count
        };
        self.slash_menu.explicit = true;
        let headers = self
            .slash_menu
            .rows
            .iter()
            .take(self.slash_menu.cursor + 1)
            .enumerate()
            .filter(|(index, row)| {
                !row.group.is_empty()
                    && (*index == 0 || self.slash_menu.rows[*index - 1].group != row.group)
            })
            .count();
        self.slash_menu
            .scroll
            .scroll_to_item(1 + self.slash_menu.cursor + headers);
        cx.notify();
    }

    pub(super) fn dismiss_slash(&mut self, cx: &mut Context<Self>) {
        self.slash_menu.dismissed = self.slash_menu.query.clone();
        cx.notify();
    }

    pub(super) fn choose_slash(
        &mut self,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.slash_is_open(window, cx) {
            return;
        }
        let Some(choice) = self
            .slash_menu
            .rows
            .get(index.unwrap_or(self.slash_menu.cursor))
            .cloned()
        else {
            return;
        };
        if choice.skill {
            let key = self.key();
            self.workspace_mut()
                .draft_skills
                .insert(key, choice.name.clone());
        }
        let query = self
            .slash_menu
            .query
            .as_ref()
            .expect("checked by slash_is_open");
        let value = if query.arguments {
            let (command, _) = split_argument(&query.text).unwrap_or_default();
            format!("{command} {} ", choice.name)
        } else {
            format!("/{} ", choice.name)
        };
        let preserve = query.preserve_draft;
        let expand = !query.arguments
            && !preserve
            && !choice.skill
            && (matches!(choice.name.as_str(), "reasoning" | "save") || !choice.options.is_empty());
        self.slash_menu.query = None;
        self.slash_menu.debounce = None;
        self.composer.update(cx, |field, cx| {
            if preserve {
                field.replace_text_in_range(Some(0..0), &value, window, cx);
            } else {
                let end = gpui_component::input::Position::new(0, value.chars().count() as u32);
                field.replace_all(value, window, cx);
                field.set_cursor_position(end, window, cx);
            }
            field.focus(window, cx);
        });
        if expand {
            let value = self.composer.read(cx).value();
            self.slash_changed(&value, cx);
        }
        cx.notify();
    }

    pub(super) fn complete_slash_before_send(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.slash_is_open(window, cx) {
            return false;
        }
        if self
            .slash_menu
            .query
            .as_ref()
            .is_some_and(|query| query.arguments)
        {
            let (_, word) = split_argument(text).unwrap_or_default();
            if !self.slash_menu.explicit
                && self
                    .slash_menu
                    .rows
                    .iter()
                    .any(|row| row.name.eq_ignore_ascii_case(word))
            {
                return false;
            }
            self.choose_slash(None, window, cx);
            return true;
        }
        let typed = text.trim().trim_start_matches('/');
        if enter_accepts_completion(
            text,
            self.slash_menu.explicit,
            self.slash_menu
                .query
                .as_ref()
                .is_some_and(|query| query.preserve_draft),
            &self.slash_menu.rows,
            self.slash_menu.cursor,
            self.current_catalog(),
        ) {
            self.choose_slash(None, window, cx);
            return true;
        }
        typed.is_empty()
    }

    pub(super) fn run_local_command(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((name, arg)) = slash_parts(text) else {
            return false;
        };
        if let Some(kind) = SidePrompt::parse(name) {
            self.run_side_prompt(kind, arg, window, cx);
            return true;
        }
        if !self.draft_files().is_empty() {
            return false;
        }
        let name = name.to_ascii_lowercase();
        if !is_local_command(&name)
            && let Some(notice) = retired_notice(self.current_catalog(), &name)
        {
            self.banner = Some(notice.into());
            self.composer
                .update(cx, |field, cx| field.set_value("", window, cx));
            self.draft_changed(cx);
            cx.notify();
            return true;
        }
        let command = resolve_alias(self.current_catalog(), &name);
        if !is_local_command(&command) {
            return self.run_catalog_command(&command, arg, window, cx);
        }
        if command == "reasoning" && !arg.is_empty() {
            let value = arg.to_ascii_lowercase();
            let value = value.as_str();
            if REASONING_EFFORTS.contains(&value) {
                self.choose_slash_effort(value, window, cx);
            } else if REASONING_DISPLAY.contains(&value) {
                if !self.set_reasoning_display(value) {
                    return true;
                }
            } else {
                self.banner = Some(tr("未知的推理选项").into());
                cx.notify();
                return true;
            }
            self.composer
                .update(cx, |field, cx| field.set_value("", window, cx));
            self.draft_changed(cx);
            return true;
        }
        if !arg.is_empty() && !matches!(command.as_str(), "title" | "resume" | "save") {
            self.banner = Some(tr("此命令不需要参数").into());
            cx.notify();
            return true;
        }
        let summary = self.slash_session_summary();
        if needs_session(&command) && summary.is_none() {
            self.banner = Some(tr("请先打开一个会话").into());
            cx.notify();
            return true;
        }
        if command == "save" && !matches!(arg.to_ascii_lowercase().as_str(), "" | "md" | "json") {
            self.banner = Some(tr("请输入 /save md 或 /save json").into());
            cx.notify();
            return true;
        }
        self.composer
            .update(cx, |field, cx| field.set_value("", window, cx));
        self.draft_changed(cx);
        self.slash_menu.query = None;
        match command.as_str() {
            "new" => {
                if !self.compact_bot_chat(window, cx) {
                    self.new_chat_tab(window, cx)
                }
            }
            "model" => self.picker_opened(Picker::Model, true, window, cx),
            "reasoning" => self.picker_opened(Picker::Effort, true, window, cx),
            "find" => self.open_transcript_find(window, cx),
            "files" => self.toggle_files(window, cx),
            "review" => self.toggle_review(window, cx),
            "settings" => self.toggle_settings(window, cx),
            "help" => self.toggle_palette(window, cx),
            "commands" => self.open_slash_picker(window, cx),
            "resume" => {
                self.toggle_palette(window, cx);
                if !arg.is_empty() && self.palette.open {
                    self.palette
                        .input
                        .update(cx, |field, cx| field.replace_all(arg, window, cx));
                }
            }
            "cron" => self.open_cron(None, window, cx),
            "branch" => self.branch_session(
                SessionTarget::from(summary.as_ref().unwrap()),
                None,
                window,
                cx,
            ),
            "title" => {
                let summary = summary.unwrap();
                if arg.is_empty() {
                    self.begin_rename(SessionTarget::from(&summary), window, cx);
                } else {
                    self.patch_session(
                        &summary.id,
                        &summary.profile,
                        json!({"title":arg}),
                        window,
                        cx,
                    );
                }
            }
            "copy" => {
                if let Some(text) = self.sessions.get(&self.key()).and_then(|session| {
                    session
                        .rows
                        .iter()
                        .chain(&session.live)
                        .rev()
                        .find_map(|row| match row {
                            Row::Answer(answer) => Some(answer.body.raw().to_string()),
                            _ => None,
                        })
                }) {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                } else {
                    self.banner = Some(tr("暂无可复制的回复").into());
                }
            }
            "save" => self.export_session(
                SessionTarget::from(summary.as_ref().unwrap()),
                if arg.eq_ignore_ascii_case("json") {
                    super::session_export::ExportFormat::Json
                } else {
                    super::session_export::ExportFormat::Markdown
                },
                cx,
            ),
            "agents" => {
                if let Some(session) = self.sessions.get_mut(&self.key()) {
                    session.activity.processes_open = true;
                    session.activity.agents_open = true;
                    if !session.activity.has_work() {
                        self.banner = Some(tr("当前会话没有运行中的后台进程或子代理").into());
                    }
                }
                self.poll_work();
            }
            "kanban" => self.open_kanban(window, cx),
            "version" => {
                let text = crate::i18n::format_text!(
                    "Hermes 网关 {}",
                    "Hermes gateway {}",
                    self.gateway_version.as_deref().unwrap_or(tr("版本未知"))
                );
                self.store_slash_output(self.key(), "version".into(), text);
            }
            "stop" => self.stop(),
            _ => unreachable!(),
        }
        cx.notify();
        true
    }

    /// Clear the composer and close the slash menu after a catalog command handled locally.
    pub(super) fn clear_command_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer
            .update(cx, |field, cx| field.set_value("", window, cx));
        self.draft_changed(cx);
        self.slash_menu.query = None;
    }

    /// Routes a name that is not a local command through the catalog metadata, falling back
    /// to the old `REMOTE_COMMANDS` whitelist on gateways that send no `commands` map.
    fn run_catalog_command(
        &mut self,
        command: &str,
        arg: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(meta) = self
            .current_catalog()
            .and_then(|catalog| catalog.meta.get(command))
            .cloned()
        else {
            if self.run_desktop_slash_command(command, arg, window, cx) {
                return true;
            }
            if REMOTE_COMMANDS.iter().any(|(name, _, _)| *name == command) {
                self.run_remote_slash(command, arg, window, cx);
                return true;
            }
            return false;
        };
        if super::slash_commands::is_terminal_only_command(command)
            && self.run_desktop_slash_command(command, arg, window, cx)
        {
            return true;
        }
        if meta
            .desktop
            .as_deref()
            .is_some_and(|desktop| desktop != "advanced")
        {
            self.banner = Some(tr("此命令在桌面端不可用").into());
            cx.notify();
            return true;
        }
        match meta.route {
            Route::Exec => {
                self.run_remote_slash(command, arg, window, cx);
                true
            }
            Route::Desktop => {
                if self.run_desktop_slash_command(command, arg, window, cx) {
                    true
                } else {
                    self.banner = Some(tr("此命令需要桌面端本地处理，当前客户端暂不支持").into());
                    cx.notify();
                    true
                }
            }
            Route::LocalOrUnavailable => {
                if self.run_desktop_slash_command(command, arg, window, cx) {
                    return true;
                }
                self.banner = Some(tr("此命令需要桌面端本地处理，当前客户端暂不支持").into());
                cx.notify();
                true
            }
            // Local names are handled before this point; skills are dispatched by `send`.
            Route::Local | Route::Side(_) | Route::Skill => false,
        }
    }

    fn slash_session_summary(&self) -> Option<Summary> {
        let id = self.selected.as_ref()?;
        let profile = self.model_profile();
        if let Some(row) = self
            .rows
            .iter()
            .find(|row| &row.id == id && row.profile == profile)
        {
            return Some(row.clone());
        }
        let tab = self
            .workspace()?
            .tabs
            .iter()
            .find(|tab| tab.session.as_ref() == Some(id))?;
        Summary::from_wire(&json!({"id":id,"profile":profile,"title":tab.title}))
    }

    fn run_side_prompt(
        &mut self,
        kind: SidePrompt,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scope = self.command_scope();
        let problem = if self.slash_menu.unavailable.contains(&kind) {
            Some(tr("当前网关不支持此操作"))
        } else if text.is_empty() {
            Some(match kind {
                SidePrompt::Btw => tr("请在 /btw 后输入问题"),
                SidePrompt::Background => tr("请在 /background 或 /bg 后输入任务内容"),
            })
        } else if !self.draft_files().is_empty() {
            Some(tr("此命令不支持附件，请先移除附件"))
        } else if self.selected.is_none() {
            Some(tr("请先打开一个会话"))
        } else if scope.runtime.is_empty() {
            Some(tr("请等待会话恢复后再执行此命令"))
        } else {
            None
        };
        if let Some(problem) = problem {
            self.banner = Some(problem.into());
            cx.notify();
            return;
        }
        let request = SideRequest {
            scope,
            kind,
            text: text.to_owned(),
        };
        if self.call(kind.method(), request.params(), Call::SidePrompt(request)) {
            self.composer
                .update(cx, |field, cx| field.set_value("", window, cx));
            self.draft_changed(cx);
        } else {
            self.banner = Some(tr("网关请求失败").into());
            cx.notify();
        }
    }

    pub(super) fn side_prompt_response(
        &mut self,
        request: SideRequest,
        response: &Value,
        error: Option<&Value>,
    ) {
        let SideRequest { scope, kind, text } = request;
        let unsupported = error.is_some_and(|error| error["code"] == -32601);
        if unsupported {
            self.slash_menu.unavailable.insert(kind);
            if let Some(query) = self.slash_menu.query.clone().filter(|q| !q.arguments) {
                self.collect_slash_rows(&query, Vec::new());
            }
        }
        let Some(session) = self
            .sessions
            .get_mut(&scope.draft)
            .filter(|s| s.profile == scope.profile)
        else {
            return;
        };
        let id = string(response, "task_id").trim();
        let status = if unsupported {
            tr("当前网关不支持此操作").to_owned()
        } else if let Some(error) = error {
            rpc_error(error)
        } else if id.is_empty() {
            tr("未收到网关确认").to_owned()
        } else {
            // The worker can finish before the RPC reply reaches us.
            if session.has_side_result(id) {
                return;
            }
            session.side_tasks.insert(id.to_owned());
            let started = match kind {
                SidePrompt::Btw => tr("正在根据当前会话快照回答问题"),
                SidePrompt::Background => tr("后台任务已启动，完成后将在此显示结果"),
            };
            format!("{started} · {id}")
        };
        self.store_slash_output(
            scope.draft,
            kind.command().into(),
            format!("{status}\n{text}"),
        );
    }

    fn remote_argument_for(&self, command: &str, arg: &str) -> Option<String> {
        argument_for(self.current_catalog(), command, arg)
    }

    fn run_remote_slash(
        &mut self,
        command: &str,
        arg: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scope = self.command_scope();
        let Some(arg) = self.remote_argument_for(command, arg) else {
            self.banner = Some(tr("此命令只支持菜单中列出的选项").into());
            cx.notify();
            return;
        };
        if scope.runtime.is_empty() {
            let message = if self.selected.is_none() {
                tr("请先发送一条消息创建会话，再执行此命令")
            } else {
                tr("请等待会话恢复后再执行此命令")
            };
            self.banner = Some(message.into());
            cx.notify();
            return;
        }
        if self
            .pending
            .values()
            .any(|call| matches!(call, Call::CatalogSlash(pending, _) if *pending == scope))
        {
            return;
        }
        let params = json!({"session_id":scope.runtime,"profile":scope.profile,"command":format!("/{command} {arg}")});
        if self.call(
            "slash.exec",
            params,
            Call::CatalogSlash(scope, command.to_owned()),
        ) {
            self.composer
                .update(cx, |field, cx| field.set_value("", window, cx));
            self.draft_changed(cx);
        }
    }

    pub(super) fn slash_result(
        &mut self,
        scope: Scope,
        command: String,
        response: &Value,
        error: Option<&Value>,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        if self
            .sessions
            .get(&scope.draft)
            .is_none_or(|session| session.profile != scope.profile)
        {
            return;
        }
        if let Some(error) = error {
            self.store_slash_output(scope.draft, command, rpc_error(error));
            return;
        }
        if response.is_null() {
            self.store_slash_output(
                scope.draft,
                command,
                tr("未收到网关返回的命令结果").into(),
            );
            return;
        }
        match slash_directive(response) {
            SlashDirective::Text(text) => self.store_slash_output(scope.draft, command, text),
            SlashDirective::Send(message, notice) => {
                if let Some(notice) = notice {
                    self.store_slash_output(scope.draft.clone(), command.clone(), notice);
                }
                let selected = self.selected.as_deref() == Some(scope.draft.as_str());
                let session_exists = self.sessions.contains_key(&scope.draft);
                let can_submit = selected
                    && window.is_some()
                    && self.session_can_submit(&scope.draft);
                match send_delivery(&message, selected, can_submit, session_exists) {
                    SendDelivery::Empty => {
                        self.store_slash_output(scope.draft, command, message);
                    }
                    SendDelivery::SubmitNow => {
                        if let Some(window) = window {
                            self.send_text(message, Vec::new(), None, None, window, cx);
                        } else {
                            self.queue_slash_prompt(&scope.draft, message, cx);
                            self.drain_followups(&scope.draft, cx);
                        }
                    }
                    SendDelivery::Queue => {
                        self.queue_slash_prompt(&scope.draft, message, cx);
                        self.drain_followups(&scope.draft, cx);
                    }
                    SendDelivery::Draft => {
                        self.workspace_mut()
                            .drafts
                            .insert(scope.draft.clone(), message);
                        self.persist(cx);
                        if let Some(window) = window.filter(|_| selected) {
                            self.restore_draft(window, cx);
                        }
                        self.banner =
                            Some(tr("命令产生的消息已放回输入框，请手动发送").into());
                        cx.notify();
                    }
                }
            }
            SlashDirective::Prefill(text) => {
                let active = !text.trim().is_empty()
                    && self.selected.as_deref() == Some(scope.draft.as_str());
                let Some(window) = window.filter(|_| active) else {
                    self.store_slash_output(scope.draft, command, text);
                    return;
                };
                self.composer
                    .update(cx, |field, cx| field.set_value(text, window, cx));
                self.draft_changed(cx);
                self.store_slash_output(scope.draft, command, String::new());
            }
        }
    }

    /// Parks a `send`-directive prompt that could not be submitted right now as a queued
    /// follow-up, so a `/goal` kickoff (or `/plan` prompt) is not lost after the command already
    /// took effect on the gateway. `drain_followups` submits it once the session is idle.
    fn queue_slash_prompt(&mut self, key: &str, text: String, cx: &mut Context<Self>) {
        let prepared = Prepared {
            id: uuid::Uuid::new_v4().to_string(),
            text,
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
        self.workspace_mut()
            .followups
            .entry(key.to_owned())
            .or_default()
            .push(prepared);
        self.persist(cx);
        self.banner = Some(tr("命令产生的消息已排队，将在会话空闲后自动发送").into());
        cx.notify();
    }

    pub(super) fn store_slash_output(&mut self, key: String, command: String, text: String) {
        let text = if text.trim().is_empty() {
            tr("命令已完成").into()
        } else {
            text
        };
        if self.sessions.contains_key(&key) {
            self.store_command_receipt(&key, CommandReceipt::recorded(None, command, &text));
            return;
        }
        let end = text.floor_char_boundary(text.len().min(32_000));
        self.slash_menu
            .outputs
            .insert(key, (command, text[..end].to_owned().into()));
    }

    pub(super) fn store_command_receipt(&mut self, key: &str, mut receipt: CommandReceipt) {
        let session = self.sessions.get_mut(key).unwrap();
        receipt.after = session
            .rows
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, row)| session.display_row_id(index, row));
        let profile = session.profile.clone();
        session.command_receipts.push(receipt.clone());
        self.workspace_mut()
            .command_receipts
            .entry(profile)
            .or_default()
            .entry(key.to_owned())
            .or_default()
            .push(receipt);
        if let Err(error) = self.settings.save() {
            self.banner = Some(
                crate::i18n::format_text!(
                    "无法保存命令回执 · {error}",
                    "Could not save command result · {error}"
                )
                .into(),
            );
        }
        if self.selected.as_deref() == Some(key) {
            self.timeline_raw_count = None;
            self.sync_list();
        }
    }

    fn set_reasoning_display(&mut self, value: &str) -> bool {
        let scope = self.command_scope();
        let mut params = json!({"key":"reasoning","value":value});
        if !scope.runtime.is_empty() {
            params["session_id"] = json!(scope.runtime);
        } else if self.selected.is_some() {
            self.banner = Some(tr("会话仍在恢复，请稍后再试").into());
            return false;
        }
        if !scope.profile.is_empty() {
            params["profile"] = json!(scope.profile);
        }
        self.call("config.set", params, Call::ReasoningDisplay(scope))
    }

    pub(super) fn skill_command(&self, text: &str) -> Option<SkillSubmission> {
        let text = text.trim().strip_prefix('/')?;
        let (name, argument) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
        if !valid_name(name) || name.contains('/') {
            return None;
        }
        let scope = self.command_scope();
        let selected = self
            .workspace()
            .and_then(|workspace| workspace.draft_skills.get(&scope.draft))
            .is_some_and(|skill| skill.eq_ignore_ascii_case(name));
        let discovered = self
            .slash_menu
            .query
            .as_ref()
            .is_some_and(|query| query.scope == scope)
            && self
                .slash_menu
                .rows
                .iter()
                .any(|row| row.skill && row.name.eq_ignore_ascii_case(name))
            || self.slash_menu.catalogs.iter().any(|(owner, catalog)| {
                owner == &scope
                    && catalog
                        .choices
                        .iter()
                        .any(|row| row.skill && row.name.eq_ignore_ascii_case(name))
            });
        (selected || discovered).then(|| SkillSubmission {
            name: name.to_owned(),
            argument: argument.trim().to_owned(),
            prompt: None,
        })
    }

    pub(super) fn remember_draft_skill(&mut self, key: &str, text: &str) {
        let skill = self.skill_command(text);
        let workspace_key = self.settings.workspace_key().to_owned();
        let Some(workspace) = self.settings.workspaces.get_mut(&workspace_key) else {
            return;
        };
        if let Some(skill) = skill {
            workspace.draft_skills.insert(key.to_owned(), skill.name);
        } else {
            workspace.draft_skills.remove(key);
        }
    }

    pub(super) fn dispatch_skill(
        &mut self,
        key: String,
        prepared: Prepared,
        cx: &mut Context<Self>,
    ) {
        let Some(skill) = prepared.skill.as_ref() else {
            return;
        };
        let Some(session) = self.sessions.get(&key) else {
            return;
        };
        let mut params =
            json!({"session_id":session.runtime, "name":skill.name, "arg":skill.argument});
        if !session.profile.is_empty() {
            params["profile"] = json!(session.profile);
        }
        if self.call(
            "command.dispatch",
            params,
            Call::SkillDispatch(key.clone(), prepared.clone()),
        ) {
            let session = self.sessions.get_mut(&key).unwrap();
            session.submitting = true;
            session.error = None;
            self.workspace_mut()
                .pending_submissions
                .insert(key, prepared);
            self.persist(cx);
            cx.notify();
        }
    }

    pub(super) fn finish_skill(
        &mut self,
        key: String,
        mut prepared: Prepared,
        response: &Value,
        error: Option<&Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.sessions.get_mut(&key) else {
            return;
        };
        session.submitting = false;
        let prompt = string(response, "message");
        if error.is_none()
            && matches!(string(response, "type"), "skill" | "send")
            && !prompt.trim().is_empty()
        {
            if let Some(skill) = prepared.skill.as_mut() {
                skill.prompt = Some(prompt.to_owned());
            }
            self.start_submission(key, prepared, cx);
        } else if error.is_none() && matches!(string(response, "type"), "exec" | "plugin") {
            let command = prepared
                .skill
                .as_ref()
                .map_or(tr("命令"), |skill| skill.name.as_str())
                .to_owned();
            self.accept_draft(&key, window, cx);
            self.store_slash_output(key, command, string(response, "output").to_owned());
        } else if error.is_none() && matches!(string(response, "type"), "alias" | "prefill") {
            let replacement = if response["type"] == "alias" {
                string(response, "target")
            } else {
                prompt
            };
            let unchanged = self
                .workspace()
                .and_then(|workspace| workspace.drafts.get(&key))
                == Some(&prepared.text);
            if unchanged && !replacement.trim().is_empty() {
                let workspace = self.workspace_mut();
                workspace.pending_submissions.remove(&key);
                workspace.draft_skills.remove(&key);
                workspace.drafts.insert(key.clone(), replacement.to_owned());
                if self.key() == key {
                    self.restore_draft(window, cx);
                }
                self.persist(cx);
            } else {
                self.workspace_mut().pending_submissions.remove(&key);
                self.persist(cx);
            }
        } else {
            session.error =
                Some(error.map_or_else(|| tr("网关未返回可发送的技能请求").into(), rpc_error));
        }
        cx.notify();
    }

    pub(super) fn slash_element(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let arguments = self
            .slash_menu
            .query
            .as_ref()
            .is_some_and(|query| query.arguments);
        let title = if arguments {
            tr("选项")
        } else if self
            .slash_menu
            .query
            .as_ref()
            .is_some_and(|query| query.preserve_draft)
        {
            match self.slash_menu.catalog_status {
                _ if !self.slash_menu.rows.is_empty() => tr("选择技能"),
                CatalogStatus::Loading => tr("正在读取技能…"),
                CatalogStatus::Ready => tr("没有可选技能"),
                CatalogStatus::Unavailable => tr("无法读取技能"),
            }
        } else {
            tr("命令与技能")
        };
        let mut rows = Vec::new();
        let mut previous = "";
        for (index, item) in self.slash_menu.rows.iter().enumerate() {
            if !item.group.is_empty() && item.group != previous {
                previous = item.group;
                rows.push(
                    div()
                        .id(SharedString::from(format!("slash-group-{index}")))
                        .px_2()
                        .pt(px(6.))
                        .pb(px(3.))
                        .text_size(px(10.5))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(ink(MUTED))
                        .child(tr(item.group)),
                );
            }
            rows.push(
                completion_row(
                    index,
                    self.slash_menu.cursor,
                    if arguments {
                        item.name.clone().into()
                    } else {
                        format!("/{}", item.name).into()
                    },
                    tr(item.hint.as_ref()).to_owned().into(),
                    item.skill,
                )
                .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                    if *over && this.slash_menu.cursor != index {
                        this.slash_menu.cursor = index;
                        cx.notify();
                    }
                }))
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.choose_slash(Some(index), window, cx)
                    }),
                ),
            );
        }
        completion_popup(
            if arguments {
                "slash-options"
            } else {
                "slash-menu"
            },
            title,
            width,
            &self.slash_menu.scroll,
            rows,
        )
    }

    pub(super) fn slash_output(&self, cx: &mut Context<Self>) -> Option<Div> {
        let key = self.key();
        let (command, output) = self.slash_menu.outputs.get(&key)?;
        Some(
            super::view::panel()
                .bg(rgb(0xf8f9fb))
                .child(
                    div()
                        .h(px(28.))
                        .px_2()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(11.))
                                .text_color(ink(MUTED))
                                .child(format!("/{command}")),
                        )
                        .child(
                            super::view::icon_button(
                                "dismiss-slash-output",
                                crate::icons::TAB_CLOSE,
                                tr("关闭命令结果"),
                            )
                            .size(px(21.))
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.slash_menu.outputs.remove(&key);
                                    if this.following {
                                        this.sync_list();
                                    }
                                    cx.notify();
                                },
                            )),
                        ),
                )
                .child(
                    div()
                        .id("slash-output")
                        .max_h(px(152.))
                        .overflow_y_scroll()
                        .px_2()
                        .pb_2()
                        .font_family(crate::theme::code_family())
                        .text_size(px(11.5))
                        .line_height(px(17.))
                        .text_color(ink(INK))
                        .child(output.clone()),
                ),
        )
    }
}

/// Compiled catalog for `scope`: an exact match first, then any catalog for the same profile.
///
/// Commands, aliases and retired notices are profile-wide; only skills depend on the session's
/// workspace. A draft→attached transition or session reload changes the runtime id in `Scope`, so
/// keying only on exact equality would forget `/goal` while the new scope's catalog is in flight
/// (the command then fell through to the model as a plain prompt).
fn catalog_for<'a>(
    catalogs: &'a VecDeque<(Scope, Catalog)>,
    scope: &Scope,
) -> Option<&'a Catalog> {
    catalogs
        .iter()
        .find(|(owner, _)| owner == scope)
        .or_else(|| {
            catalogs
                .iter()
                .rev()
                .find(|(owner, catalog)| owner.profile == scope.profile && !catalog.meta.is_empty())
        })
        .or_else(|| {
            catalogs
                .iter()
                .rev()
                .find(|(owner, _)| owner.profile == scope.profile)
        })
        .map(|(_, catalog)| catalog)
}

/// A pasted `/goal ...` whose scope has no catalog yet must wait for `commands.catalog` instead
/// of being submitted as a plain prompt: the gateway's plain-prompt path runs the command but a
/// local session has no adapter FIFO, so the goal activates with 0 turns and never starts.
pub(super) fn needs_catalog(
    has_draft_files: bool,
    catalog_loaded: bool,
    text: &str,
) -> bool {
    !has_draft_files && !catalog_loaded && is_command_shape(text)
}

/// How a `slash.exec` response's `send` directive reaches the session.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SendDelivery {
    /// Nothing to send.
    Empty,
    /// Submit through `send_text` right now.
    SubmitNow,
    /// Queue as a follow-up; `drain_followups` sends it when the session is idle.
    Queue,
    /// No session exists for the tab: park the prompt in its composer draft.
    Draft,
}

fn send_delivery(
    message: &str,
    selected: bool,
    can_submit: bool,
    session_exists: bool,
) -> SendDelivery {
    if message.trim().is_empty() {
        return SendDelivery::Empty;
    }
    if selected && can_submit {
        return SendDelivery::SubmitNow;
    }
    if session_exists {
        SendDelivery::Queue
    } else {
        SendDelivery::Draft
    }
}

/// Rows the slash menu offers for `lookup`, preferring local commands over catalog
/// duplicates. A draft session has no runtime id yet, but the gateway still binds the
/// session-less catalog to the profile and returns every command, so the menu shows
/// the same rows as an attached session.
fn slash_rows(
    lookup: &Lookup,
    catalog: &[Choice],
    unavailable: &HashSet<SidePrompt>,
    matched: &[Choice],
) -> Vec<Choice> {
    if lookup.arguments {
        let (command, needle) = split_argument(&lookup.text).unwrap_or_default();
        let name = command.trim_start_matches('/');
        let needle = needle.to_lowercase();
        let options: Vec<&str> = match name.to_ascii_lowercase().as_str() {
            "reasoning" => REASONING_EFFORTS
                .iter()
                .chain(REASONING_DISPLAY)
                .copied()
                .collect(),
            "save" => vec!["md", "json"],
            _ => catalog
                .iter()
                .find(|row| row.name.eq_ignore_ascii_case(name))
                .map(|row| row.options.iter().map(String::as_str).collect())
                .unwrap_or_default(),
        };
        return options
            .into_iter()
            .filter(|option| option.to_lowercase().starts_with(&needle))
            .map(|option| {
                let hint = matched
                    .iter()
                    .find(|row| row.name == option && !row.hint.is_empty())
                    .map_or_else(|| reasoning_option_hint(option), |row| row.hint.as_ref());
                Choice::new(option, hint, "", false)
            })
            .collect();
    }
    let needle = lookup.text[1..].to_lowercase();
    let local = LOCAL_COMMANDS
        .iter()
        .filter(|_| !lookup.preserve_draft)
        .map(|&(name, hint, group)| Choice::new(name, hint, group, false));
    let server = catalog
        .iter()
        .filter(|row| !lookup.preserve_draft || row.group == SKILL_GROUP)
        .filter(|row| {
            SidePrompt::parse(&row.name).is_none_or(|kind| {
                !row.skill && !unavailable.contains(&kind)
            })
        })
        .cloned();
    let mut visible: Vec<Choice> = Vec::new();
    for row in local
        .chain(server)
        .filter(|row| row_visible(row, &needle))
    {
        if !visible
            .iter()
            .any(|other| other.name.eq_ignore_ascii_case(&row.name))
        {
            visible.push(row);
        }
    }
    visible.sort_by_key(|row| {
        GROUPS
            .iter()
            .position(|group| *group == row.group)
            .unwrap_or(GROUPS.len())
    });
    visible
}

pub(super) fn completion_popup(
    id: &'static str,
    title: &'static str,
    width: f32,
    scroll: &ScrollHandle,
    rows: impl IntoIterator<Item = gpui::Stateful<Div>>,
) -> Div {
    div()
        .absolute()
        .bottom_full()
        .left(px(7.))
        .pb_1()
        .w(px((width - 42.).clamp(240., 411.)))
        .child(
            div()
                .id(id)
                .occlude()
                .track_scroll(scroll)
                .max_h(px(match id {
                    "slash-menu" => 390.,
                    "slash-options" => 316.,
                    _ => 248.,
                }))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .p_1()
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(0xe0e6ef))
                .shadow_lg()
                .bg(rgba(0xfcfcfef8))
                .child(
                    div()
                        .px_2()
                        .py_1()
                        .text_size(px(11.))
                        .text_color(ink(MUTED))
                        .child(title),
                )
                .children(rows),
        )
}

fn split_argument(text: &str) -> Option<(&str, &str)> {
    let (command, tail) = text.split_once([' ', '\t'])?;
    let query = tail.trim_start_matches([' ', '\t']);
    (command.starts_with('/') && (query.is_empty() || valid_name(query)))
        .then_some((command, query))
}

fn needs_session(command: &str) -> bool {
    matches!(
        command,
        "find" | "branch" | "title" | "save" | "stop" | "agents" | "copy"
    )
}

/// Aliases the gateway used to send before it advertised a canonical command map.
fn static_alias(name: &str) -> Option<&'static str> {
    Some(match name {
        "reset" => "new",
        "fork" => "branch",
        "sessions" | "switch" => "resume",
        "palette" => "help",
        "tasks" => "agents",
        "ctx" => "context",
        "v" => "version",
        _ => return None,
    })
}

/// Lowercase the typed name and resolve it through the catalog aliases, then the static table.
fn resolve_alias(catalog: Option<&Catalog>, name: &str) -> String {
    let name = name.trim().trim_start_matches('/').to_ascii_lowercase();
    if let Some(target) = catalog.and_then(|catalog| catalog.aliases.get(&name)) {
        return target.clone();
    }
    // `/palette` used to stand in for the inline help alias; once the catalog advertises it,
    // keep it as its own desktop command instead of rewriting it to `help`.
    if name == "palette" && catalog.is_some_and(|catalog| catalog.meta.contains_key("palette")) {
        return name;
    }
    static_alias(&name).map_or_else(|| name.clone(), str::to_owned)
}

fn retired_notice(catalog: Option<&Catalog>, name: &str) -> Option<String> {
    let name = name.trim().trim_start_matches('/').to_ascii_lowercase();
    catalog.and_then(|catalog| catalog.retired.get(&name)).cloned()
}

/// Whether `text` names a retired command, which must reach its rename notice untouched.
fn is_retired_command(catalog: Option<&Catalog>, text: &str) -> bool {
    slash_parts(text).is_some_and(|(name, _)| retired_notice(catalog, name).is_some())
}

/// A slash command as opposed to a path such as `/home/luis/notes`.
pub(super) fn is_command_shape(text: &str) -> bool {
    slash_parts(text).is_some_and(|(name, _)| !name.contains('/') && valid_name(name))
}

/// Whether `send()` may reject `text` as an unknown command instead of sending it.
///
/// Without a loaded catalog there is nothing to judge the name against (a pasted
/// `/goal ship it` never triggers a lookup), and attached files make `run_local_command`
/// bail out before it routes anything, so both keep the old path.
pub(super) fn should_reject_unknown(
    catalog_loaded: bool,
    has_draft_files: bool,
    text: &str,
) -> bool {
    catalog_loaded && !has_draft_files && is_command_shape(text)
}

/// Mirrors the guard `send_text` applies before it accepts a prompt for a session.
fn session_submittable(attached: bool, loading: bool, submitting: bool) -> bool {
    attached && !loading && !submitting
}

fn legacy_remote_argument<'a>(command: &str, arg: &'a str) -> Option<&'a str> {
    match command {
        "skills" | "memory" if arg.is_empty() => Some("pending"),
        "skills" if arg == "pending" || arg == "diff" || arg.starts_with("diff ") => Some(arg),
        "memory" if arg == "pending" => Some(arg),
        "context" if arg == "all" => Some(arg),
        "diff" | "personality" => Some(arg),
        _ if arg.is_empty() => Some(arg),
        _ => None,
    }
}

/// Validates a `slash.exec` argument against the catalog mode and subcommand whitelist.
fn validated_argument(meta: &CommandMeta, name: &str, arg: &str) -> Option<String> {
    let arg = arg.trim();
    if arg.is_empty() {
        // `skills`/`memory` default to their pending list even when the gateway omits a mode.
        return Some(match name {
            "skills" | "memory" => "pending".to_owned(),
            _ => String::new(),
        });
    }
    let word = arg.split_whitespace().next().unwrap_or_default();
    if !meta.allowed.is_empty()
        && !meta.allowed.iter().any(|allowed| allowed.eq_ignore_ascii_case(word))
    {
        return None;
    }
    match meta.mode {
        ArgumentMode::Bare => None,
        ArgumentMode::Options | ArgumentMode::Text | ArgumentMode::Mixed => Some(arg.to_owned()),
    }
}

/// `remote_argument_for` without a `Desktop`: catalog metadata first, static rules otherwise.
fn argument_for(catalog: Option<&Catalog>, command: &str, arg: &str) -> Option<String> {
    let name = resolve_alias(catalog, command);
    if let Some(meta) = catalog.and_then(|catalog| catalog.meta.get(&name)) {
        return validated_argument(meta, &name, arg);
    }
    legacy_remote_argument(&name, arg).map(str::to_owned)
}

/// What a `slash.exec` response asks the client to do next.
#[derive(Clone, PartialEq, Eq, Debug)]
enum SlashDirective {
    /// Receipt text: `exec` / `plugin` responses and anything without a directive.
    Text(String),
    /// A prompt the command produced, plus the notice shown as its receipt.
    Send(String, Option<String>),
    /// Text to put back into the composer.
    Prefill(String),
}

fn slash_directive(response: &Value) -> SlashDirective {
    match string(response, "type") {
        "send" | "skill" => {
            let notice = string(response, "notice").trim();
            SlashDirective::Send(
                string(response, "message").to_owned(),
                (!notice.is_empty()).then(|| notice.to_owned()),
            )
        }
        "alias" => SlashDirective::Prefill(string(response, "target").to_owned()),
        "prefill" => SlashDirective::Prefill(string(response, "message").to_owned()),
        _ => SlashDirective::Text(
            [
                string(response, "warning"),
                string(response, "output"),
                string(response, "notice"),
            ]
            .into_iter()
            .filter(|text| !text.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n\n"),
        ),
    }
}

/// Test-facing view of the catalog rows; the menu itself stores the whole [`Catalog`].
#[cfg(test)]
fn catalog_choices(response: &Value) -> Vec<Choice> {
    build_catalog(response).choices
}

fn build_catalog(response: &Value) -> Catalog {
    // An empty `commands` map carries no metadata either, so it falls back like a missing one.
    let commands = response["commands"]
        .as_object()
        .filter(|commands| !commands.is_empty());
    let mut meta = commands.map_or_else(HashMap::new, |commands| command_meta(response, commands));
    let mut choices = if commands.is_some() {
        metadata_choices(response, &meta)
    } else {
        legacy_choices(response)
    };
    append_skills(response, &mut choices, commands.is_none(), &mut meta);
    choices.retain(|choice| {
        !super::slash_commands::is_terminal_only_command(&choice.name.to_ascii_lowercase())
    });
    Catalog {
        choices,
        aliases: alias_map(response),
        retired: retired_map(response),
        meta,
    }
}

fn alias_map(response: &Value) -> HashMap<String, String> {
    let mut aliases = HashMap::new();
    for (from, to) in response["canon"].as_object().into_iter().flatten() {
        let Some(to) = to.as_str() else {
            continue;
        };
        let from = from.trim_start_matches('/').to_ascii_lowercase();
        let to = to.trim_start_matches('/').to_ascii_lowercase();
        if !from.is_empty() && !to.is_empty() && from != to {
            aliases.insert(from, to);
        }
    }
    aliases
}

fn retired_map(response: &Value) -> HashMap<String, String> {
    let mut retired = HashMap::new();
    for (name, notice) in response["retired"].as_object().into_iter().flatten() {
        let name = name.trim_start_matches('/').to_ascii_lowercase();
        let notice = notice.as_str().unwrap_or_default().trim();
        if !name.is_empty() && !notice.is_empty() {
            retired.insert(name, notice.to_owned());
        }
    }
    retired
}

fn command_meta(
    response: &Value,
    commands: &serde_json::Map<String, Value>,
) -> HashMap<String, CommandMeta> {
    let mut meta = HashMap::new();
    for (key, command) in commands {
        let name = key.trim_start_matches('/').to_ascii_lowercase();
        if !valid_name(&name) {
            continue;
        }
        let desktop = command["desktop"].as_str().map(str::to_owned);
        let route = if is_local_command(&name) {
            Route::Local
        } else if let Some(kind) = SidePrompt::parse(&name) {
            Route::Side(kind)
        } else if super::slash_commands::is_desktop_command(&name)
            && desktop.as_deref() == Some("advanced")
            && command["slash_exec"] == false
        {
            // Advanced desktop-local commands (e.g. /reload) are neither offered to the
            // generic slash worker nor reported as unavailable.
            Route::Desktop
        } else if command["slash_exec"] == false {
            Route::LocalOrUnavailable
        } else {
            // `slash_exec: true` or a missing field (plugin / extension commands) both run
            // through slash.exec; only an explicit `false` means desktop-local.
            Route::Exec
        };
        let mode = match command["argument_mode"].as_str() {
            Some("options") => ArgumentMode::Options,
            Some("text") => ArgumentMode::Text,
            Some("mixed") => ArgumentMode::Mixed,
            _ => ArgumentMode::Bare,
        };
        let subcommands: Vec<String> = command["desktop_subcommands"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        let allowed = if subcommands.is_empty() {
            sub_options(response, key)
        } else {
            subcommands
        };
        let choices = allowed
            .iter()
            .filter(|choice| valid_name(choice))
            .cloned()
            .collect();
        meta.insert(
            name,
            CommandMeta {
                route,
                mode,
                allowed,
                choices,
                desktop,
            },
        );
    }
    meta
}

fn sub_options(response: &Value, key: &str) -> Vec<String> {
    response["sub"][key]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

fn category_group(category: &Value) -> Option<&'static str> {
    Some(match string(category, "name") {
        "Session" => "会话",
        "Configuration" => "配置",
        "Tools & Skills" => "工具与技能",
        "Info" => "信息",
        "User commands" => "自定义命令",
        "Plugin commands" => "插件命令",
        _ => return None,
    })
}

fn is_local_command(name: &str) -> bool {
    LOCAL_COMMANDS.iter().any(|(local, _, _)| *local == name)
}

fn remote_hint(name: &str) -> Option<&'static str> {
    REMOTE_COMMANDS
        .iter()
        .find(|(command, _, _)| *command == name)
        .map(|(_, hint, _)| *hint)
}

fn metadata_choices(response: &Value, meta: &HashMap<String, CommandMeta>) -> Vec<Choice> {
    let mut choices = Vec::new();
    for category in response["categories"].as_array().into_iter().flatten() {
        let Some(group) = category_group(category) else {
            continue;
        };
        let extension = matches!(group, "自定义命令" | "插件命令");
        for pair in category["pairs"].as_array().into_iter().flatten() {
            let name = pair[0].as_str().unwrap_or_default().trim_start_matches('/');
            if !valid_name(name) || is_local_command(name) {
                continue;
            }
            let info = meta.get(&name.to_ascii_lowercase());
            let desktop = info.and_then(|info| info.desktop.as_deref());
            if desktop.is_some_and(|surface| surface != "advanced") {
                continue;
            }
            if extension {
                choices.push(Choice::new(
                    name,
                    pair[1].as_str().unwrap_or_default(),
                    group,
                    true,
                ));
                continue;
            }
            if let Some(kind) = SidePrompt::parse(name) {
                let hint = match kind {
                    SidePrompt::Btw => "根据当前会话提问，不打断回复",
                    SidePrompt::Background => "在后台独立执行任务（/bg）",
                };
                choices.push(Choice::new(kind.command(), hint, "会话", false));
                continue;
            }
            let hint = remote_hint(name).unwrap_or_else(|| pair[1].as_str().unwrap_or_default());
            let mut choice = Choice::new(name, hint, group, false);
            choice.browse = desktop != Some("advanced");
            choice.options = info.map(|info| info.choices.clone()).unwrap_or_default();
            choices.push(choice);
        }
    }
    // `advanced` rows stay searchable but sort below the ones the bare menu offers.
    choices.sort_by_key(|choice| !choice.browse);
    choices
}

/// Gateways without `commands` metadata keep the old `REMOTE_COMMANDS` whitelist.
fn legacy_choices(response: &Value) -> Vec<Choice> {
    let mut choices = Vec::new();
    for category in response["categories"].as_array().into_iter().flatten() {
        let Some(group) = category_group(category) else {
            continue;
        };
        let extension = matches!(group, "自定义命令" | "插件命令");
        for pair in category["pairs"].as_array().into_iter().flatten() {
            let name = pair[0].as_str().unwrap_or_default().trim_start_matches('/');
            if !valid_name(name) || is_local_command(name) {
                continue;
            }
            if extension {
                choices.push(Choice::new(
                    name,
                    pair[1].as_str().unwrap_or_default(),
                    group,
                    true,
                ));
            } else if let Some(choice) = remote_choice(response, name) {
                choices.push(choice);
            }
        }
    }
    choices
}

fn append_skills(
    response: &Value,
    choices: &mut Vec<Choice>,
    legacy: bool,
    meta: &mut HashMap<String, CommandMeta>,
) {
    let mut skills = Vec::new();
    for pair in response["pairs"].as_array().into_iter().flatten() {
        let wire = pair[0].as_str().unwrap_or_default();
        let name = wire.trim_start_matches('/');
        if !valid_name(name) {
            continue;
        }
        let skill = response["skills"]
            .get(wire)
            .or_else(|| response["skills"].get(name));
        if let Some(skill) = skill {
            let mut row = Choice::new(
                name,
                pair[1].as_str().unwrap_or_default(),
                SKILL_GROUP,
                true,
            );
            let usage = skill["usage"].as_u64().unwrap_or(0);
            row.browse = usage > 0 || skill["origin"] != "bundled";
            skills.push((usage, row));
        } else if legacy
            && let Some(choice) = remote_choice(response, name)
            && !choices.iter().any(|row| row.name == choice.name)
        {
            choices.push(choice);
        }
    }
    skills.sort_by(|(a, left), (b, right)| b.cmp(a).then_with(|| left.name.cmp(&right.name)));
    for (_, row) in skills {
        meta.entry(row.name.to_ascii_lowercase())
            .or_insert(CommandMeta {
                route: Route::Skill,
                mode: ArgumentMode::Text,
                allowed: Vec::new(),
                choices: Vec::new(),
                desktop: None,
            });
        choices.push(row);
    }
}

fn remote_choice(response: &Value, name: &str) -> Option<Choice> {
    let key = format!("/{name}");
    if response["commands"][&key]["desktop"]
        .as_str()
        .is_some_and(|surface| surface != "advanced")
    {
        return None;
    }
    // The gateway lists /bg. Offer the long spelling and make the alias searchable.
    if let Some(kind) = SidePrompt::parse(name) {
        let hint = match kind {
            SidePrompt::Btw => "根据当前会话提问，不打断回复",
            SidePrompt::Background => "在后台独立执行任务（/bg）",
        };
        return Some(Choice::new(kind.command(), hint, "会话", false));
    }
    let &(_, hint, group) = REMOTE_COMMANDS
        .iter()
        .find(|(command, _, _)| *command == name)?;
    let mut choice = Choice::new(name, hint, group, false);
    choice.options = response["sub"][&key]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|opt| valid_name(opt) && legacy_remote_argument(name, opt).is_some())
        .map(str::to_owned)
        .collect();
    Some(choice)
}

fn reasoning_option_hint(name: &str) -> &'static str {
    match name {
        "show" | "on" => tr("显示思考过程"),
        "hide" | "off" => tr("隐藏思考过程"),
        "full" => tr("默认展开"),
        "clamp" => tr("默认折叠"),
        _ => "",
    }
}

pub(super) fn completion_row(
    index: usize,
    cursor: usize,
    title: SharedString,
    detail: SharedString,
    accent: bool,
) -> gpui::Stateful<Div> {
    div()
        .id(("completion-choice", index))
        .min_h(px(28.))
        .px_2()
        .gap_2()
        .flex()
        .items_center()
        .rounded(px(5.))
        .cursor_pointer()
        .when(index == cursor, |row| row.bg(rgb(0xe7eefc)))
        .hover(|row| row.bg(rgb(0xe7eefc)))
        .child(
            div()
                .min_w_0()
                .max_w(px(255.))
                .truncate()
                .text_size(px(13.))
                .text_color(ink(if accent { ACCENT } else { INK }))
                .child(title),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(11.5))
                .text_color(ink(MUTED))
                .child(detail),
        )
}

fn valid_name(value: &str) -> bool {
    !value.is_empty()
        && value
            .chars()
            .all(|character| character.is_alphanumeric() || matches!(character, '-' | '_' | '.'))
}

/// Whether a menu row is offered for the typed `/query` (already lowercase, `/` stripped).
fn row_visible(row: &Choice, needle: &str) -> bool {
    if needle.is_empty() {
        row.browse
    } else {
        row.name.to_lowercase().contains(needle)
            || tr(row.hint.as_ref()).to_lowercase().contains(needle)
    }
}

/// Whether Enter accepts the cursor row as a completion for `text` in the command menu.
///
/// A name the gateway retired keeps its saved rename notice: a fuzzy row whose hint merely
/// mentions it must not replace the typed command before `run_local_command` explains it.
fn enter_accepts_completion(
    text: &str,
    explicit: bool,
    preserve_draft: bool,
    rows: &[Choice],
    cursor: usize,
    catalog: Option<&Catalog>,
) -> bool {
    if explicit || preserve_draft {
        return true;
    }
    if is_retired_command(catalog, text) {
        return false;
    }
    let typed = text.trim().trim_start_matches('/');
    if typed.is_empty() {
        return false;
    }
    let needle = typed.to_lowercase();
    rows.get(cursor).is_some_and(|row| {
        (row.name.to_lowercase().contains(&needle)
            || row.hint.to_lowercase().contains(&needle))
            && !rows.iter().any(|row| row.name.eq_ignore_ascii_case(typed))
    })
}

#[cfg(test)]
mod side_prompt_tests {
    use super::*;

    #[test]
    fn catalog_offers_one_text_action_per_advertised_command() {
        let pairs = json!([["/btw", ""], ["/bg", ""]]);
        let choices = catalog_choices(&json!({
            "categories": [{"name":"Session", "pairs":pairs}],
            "pairs": pairs,
            "commands": {"/btw":{"desktop":null}, "/bg":{"desktop":null}}
        }));
        assert_eq!(choices.len(), 2);
        assert_eq!(choices[0].name, "btw");
        assert_eq!(choices[1].name, "background");
        assert!(choices.iter().all(|c| !c.skill && c.options.is_empty()));
        assert!(catalog_choices(&json!({"pairs":[["/help",""]]})).is_empty());
        assert!(remote_choice(&json!({"commands":{"/bg":{"desktop":"hidden"}}}), "bg").is_none());
    }

    #[test]
    fn both_background_spellings_and_btw_use_the_live_session() {
        for (input, method) in [
            ("/bg", "prompt.background"),
            ("/BACKGROUND", "prompt.background"),
            ("/btw", "prompt.btw"),
        ] {
            let draft = format!("  {input}\t first\nsecond  ");
            assert!(is_side_prompt(&draft));
            let (name, arg) = slash_parts(&draft).unwrap();
            let request = SideRequest {
                scope: Scope {
                    draft: "tab".into(),
                    runtime: "live".into(),
                    profile: "work".into(),
                },
                kind: SidePrompt::parse(name).unwrap(),
                text: arg.into(),
            };
            assert_eq!(request.kind.method(), method);
            assert_eq!(
                request.params(),
                json!({
                    "session_id":"live", "profile":"work", "text":"first\nsecond"
                })
            );
        }
        assert_eq!(slash_parts("/btw  "), Some(("btw", "")));
        assert!(!is_side_prompt("/bgjob hello"));
        assert!(!is_side_prompt("mention /btw"));
    }
}

#[cfg(test)]
mod catalog_tests {
    use super::*;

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

    #[test]
    fn an_empty_commands_map_falls_back_to_the_old_whitelist() {
        let response = json!({
            "categories": [{"name": "Info", "pairs": [["/usage", "用量"], ["/quit", "退出"]]}],
            "pairs": [],
            "commands": {}
        });
        let catalog = build_catalog(&response);
        let names: Vec<_> = catalog.choices.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["usage"]);
        assert!(catalog.meta.is_empty());
    }

    #[test]
    fn extension_commands_respect_the_desktop_surface() {
        let response = json!({
            "categories": [{
                "name": "Plugin commands",
                "pairs": [["/delegation", "委托"], ["/hidden-plugin", "隐藏"]]
            }],
            "pairs": [],
            "commands": {
                "/delegation": {"argument_mode": "text", "desktop": null, "slash_exec": true},
                "/hidden-plugin": {"argument_mode": "text", "desktop": "terminal", "slash_exec": false}
            }
        });
        let catalog = build_catalog(&response);
        let names: Vec<_> = catalog.choices.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["delegation"]);
        assert!(catalog.choices[0].skill);
    }

    #[test]
    fn plugin_commands_without_slash_exec_route_to_exec() {
        let response = json!({
            "categories": [{
                "name": "Plugin commands",
                "pairs": [["/delegation", "委托"]]
            }],
            "pairs": [],
            "commands": {
                "/delegation": {"argument_mode": "text", "desktop": null}
            }
        });
        let catalog = build_catalog(&response);
        assert_eq!(catalog.meta["delegation"].route, Route::Exec);
    }

    #[test]
    fn advanced_desktop_commands_skip_local_or_unavailable_and_terminal_commands_stay_hidden() {
        let response = json!({
            "categories": [{
                "name": "Tools & Skills",
                "pairs": [["/reload", "重载"], ["/logs", "日志"], ["/mouse", "鼠标"], ["/compress", "压缩"]]
            }],
            "pairs": [],
            "commands": {
                "/reload": {"argument_mode": "text", "desktop": "advanced", "slash_exec": false},
                "/logs": {"argument_mode": null, "desktop": null, "slash_exec": false},
                "/mouse": {"argument_mode": "options", "desktop": null, "slash_exec": false},
                "/compress": {"argument_mode": "text", "desktop": null, "slash_exec": false}
            }
        });
        let catalog = build_catalog(&response);
        assert_eq!(catalog.meta["reload"].route, Route::Desktop);
        assert_ne!(catalog.meta["reload"].route, Route::LocalOrUnavailable);
        assert_eq!(catalog.meta["compress"].route, Route::LocalOrUnavailable);
        let names: Vec<_> = catalog.choices.iter().map(|c| c.name.as_str()).collect();
        assert!(names.contains(&"reload"));
        assert!(names.contains(&"compress"));
        assert!(!names.contains(&"logs"));
        assert!(!names.contains(&"mouse"));
    }

    #[test]
    fn kanban_is_a_local_command_with_its_own_alias() {
        assert!(is_local_command("kanban"));
        assert_eq!(resolve_alias(None, "/kanban"), "kanban");
        assert_eq!(resolve_alias(None, "kanban"), "kanban");
        assert_eq!(remote_hint("kanban"), None);
    }
}

#[cfg(test)]
mod catalog_menu_tests {
    use super::*;

    fn advanced_catalog() -> Catalog {
        build_catalog(&json!({
            "categories": [{"name": "Configuration", "pairs": [["/fast", "快速"], ["/approvals", "审批"]]}],
            "pairs": [],
            "commands": {
                "/fast": {"argument_mode": "options", "desktop": "advanced", "slash_exec": true},
                "/approvals": {"argument_mode": "options", "desktop": null, "slash_exec": true,
                               "desktop_subcommands": ["manual", "smart", "off"]}
            },
            "sub": {"/approvals": ["manual", "smart", "off"], "/fast": ["fast", "normal"]}
        }))
    }

    #[test]
    fn advanced_is_hidden_until_typed() {
        let catalog = advanced_catalog();
        let visible = |needle: &str| -> Vec<&str> {
            catalog
                .choices
                .iter()
                .filter(|row| row_visible(row, needle))
                .map(|row| row.name.as_str())
                .collect()
        };
        assert_eq!(visible(""), ["approvals"]);
        assert_eq!(visible("fa"), ["fast"]);
        assert_eq!(visible("approvals"), ["approvals"]);
        assert!(catalog.choices[0].browse);
        assert!(!catalog.choices[1].browse);
    }

    #[test]
    fn catalog_lookup_exposes_metadata_for_the_offered_rows() {
        let catalog = advanced_catalog();
        let fast = &catalog.meta["fast"];
        assert_eq!(fast.route, Route::Exec);
        assert_eq!(fast.desktop.as_deref(), Some("advanced"));
        assert_eq!(fast.choices, ["fast", "normal"]);
        let approvals = catalog
            .choices
            .iter()
            .find(|row| row.name == "approvals")
            .expect("approvals row is offered");
        assert_eq!(approvals.options, ["manual", "smart", "off"]);
    }

    #[test]
    fn a_draft_session_offers_the_same_slash_rows_as_an_attached_one() {
        let catalog = build_catalog(&json!({
            "categories": [
                {"name": "Session", "pairs": [["/goal", "设定目标"], ["/status", "状态"]]}
            ],
            "pairs": [],
            "commands": {
                "/goal": {"argument_mode": "mixed", "desktop": null, "slash_exec": true},
                "/status": {"argument_mode": null, "desktop": null, "slash_exec": true}
            }
        }));
        let lookup = |runtime: &str| Lookup {
            scope: Scope {
                draft: "draft".into(),
                runtime: runtime.into(),
                profile: "default".into(),
            },
            text: "/".into(),
            catalog: true,
            arguments: false,
            preserve_draft: false,
        };
        let unavailable = HashSet::new();
        let names = |runtime: &str| -> Vec<String> {
            slash_rows(&lookup(runtime), &catalog.choices, &unavailable, &[])
                .into_iter()
                .map(|row| row.name)
                .collect()
        };
        let draft = names("");
        let attached = names("runtime-1");
        assert_eq!(draft, attached);
        for expected in ["goal", "status", "new", "find", "copy"] {
            assert!(
                draft.iter().any(|name| name == expected),
                "missing /{expected}"
            );
        }
    }
}

#[cfg(test)]
mod alias_and_retired_tests {
    use super::*;

    fn catalog() -> Catalog {
        build_catalog(&json!({
            "canon": {"/compact": "/compress", "/compress": "/compress", "/reset": "/new"},
            "retired": {"/snapshot": "`/snapshot` 现在是 `/backup snapshot`。"},
            "commands": {}, "categories": [], "pairs": []
        }))
    }

    #[test]
    fn aliases_prefer_the_catalog_then_fall_back_to_the_static_table() {
        let catalog = catalog();
        assert_eq!(resolve_alias(Some(&catalog), "compact"), "compress");
        assert_eq!(resolve_alias(Some(&catalog), "/COMPACT"), "compress");
        assert_eq!(resolve_alias(Some(&catalog), "reset"), "new");
        assert_eq!(resolve_alias(None, "reset"), "new");
        assert_eq!(resolve_alias(None, "goal"), "goal");
        assert_eq!(resolve_alias(Some(&catalog), "sessions"), "resume");
    }

    #[test]
    fn palette_stays_its_own_desktop_command_once_the_catalog_lists_it() {
        let catalog = build_catalog(&json!({
            "canon": {},
            "commands": {
                "/palette": {"argument_mode": null, "desktop": null, "slash_exec": false}
            },
            "categories": [], "pairs": []
        }));
        assert_eq!(resolve_alias(Some(&catalog), "palette"), "palette");
        assert_eq!(resolve_alias(None, "palette"), "help");
    }

    #[test]
    fn retired_names_report_their_replacement() {
        let catalog = catalog();
        assert_eq!(
            retired_notice(Some(&catalog), "/snapshot").as_deref(),
            Some("`/snapshot` 现在是 `/backup snapshot`。")
        );
        assert_eq!(retired_notice(Some(&catalog), "goal"), None);
        assert_eq!(retired_notice(None, "/snapshot"), None);
    }

    #[test]
    fn command_shape_ignores_paths_and_plain_messages() {
        assert!(is_command_shape("/goal x"));
        assert!(is_command_shape("/goal"));
        assert!(!is_command_shape("/home/luis/x"));
        assert!(!is_command_shape("hello"));
        assert!(!is_command_shape("mention /goal"));
    }

    #[test]
    fn unknown_commands_are_only_rejected_once_the_catalog_is_loaded() {
        assert!(should_reject_unknown(true, false, "/nope"));
        // A pasted command before `/` ever loaded the catalog keeps the old send path.
        assert!(!should_reject_unknown(false, false, "/goal ship it"));
        // Attached files make `run_local_command` bail out; that is not "unknown".
        assert!(!should_reject_unknown(true, true, "/nope"));
        assert!(!should_reject_unknown(true, false, "/home/luis/notes"));
        assert!(!should_reject_unknown(true, false, "hello"));
    }

    fn retired_catalog() -> Catalog {
        build_catalog(&json!({
            "categories": [{"name": "Tools & Skills", "pairs": [["/autoprune", "自动清理旧会话 sessions"]]}],
            "pairs": [],
            "commands": {"/autoprune": {"argument_mode": "options", "desktop": null, "slash_exec": true}},
            "retired": {"/sessions": "`/sessions` 现在是 `/resume`。"}
        }))
    }

    #[test]
    fn retired_names_reach_their_notice_instead_of_a_fuzzy_completion() {
        let catalog = retired_catalog();
        let rows = catalog.choices.clone();
        // The only row a `/sessions` query can offer is `/autoprune`, whose hint mentions sessions.
        assert_eq!(rows.len(), 1);
        assert!(rows[0].hint.contains("sessions"));
        assert!(is_retired_command(Some(&catalog), "/sessions"));
        assert!(is_retired_command(Some(&catalog), "/SESSIONS"));
        assert!(is_retired_command(Some(&catalog), "/sessions extra"));
        assert!(!is_retired_command(Some(&catalog), "/autoprune"));
        assert!(!is_retired_command(Some(&catalog), "/resume"));
        assert!(!is_retired_command(None, "/sessions"));
        assert!(!enter_accepts_completion(
            "/sessions",
            false,
            false,
            &rows,
            0,
            Some(&catalog)
        ));
    }

    #[test]
    fn enter_still_accepts_completions_for_names_that_are_not_retired() {
        let catalog = retired_catalog();
        let rows = catalog.choices.clone();
        // Fuzzy hit on the hint still completes.
        assert!(enter_accepts_completion(
            "/sessions",
            false,
            false,
            &rows,
            0,
            None
        ));
        assert!(enter_accepts_completion(
            "/auto",
            false,
            false,
            &rows,
            0,
            Some(&catalog)
        ));
        // A deliberately selected row is accepted even when its spelling is retired.
        assert!(enter_accepts_completion(
            "/sessions",
            true,
            false,
            &rows,
            0,
            Some(&catalog)
        ));
        // An exact name needs no completion; the command runs as typed.
        assert!(!enter_accepts_completion(
            "/autoprune",
            false,
            false,
            &rows,
            0,
            Some(&catalog)
        ));
        assert!(!enter_accepts_completion(
            "/zzz",
            false,
            false,
            &rows,
            0,
            Some(&catalog)
        ));
        assert!(enter_accepts_completion(
            "/anything",
            false,
            true,
            &rows,
            0,
            Some(&catalog)
        ));
    }
}

#[cfg(test)]
mod argument_mode_tests {
    use super::*;

    fn catalog() -> Catalog {
        build_catalog(&json!({
            "categories": [],
            "pairs": [],
            "commands": {
                "/skills": {"argument_mode": "options", "desktop": null, "slash_exec": true,
                            "desktop_subcommands": ["pending", "approve", "reject", "diff", "approval"]},
                "/memory": {"argument_mode": "options", "desktop": null, "slash_exec": true},
                "/goal": {"argument_mode": "mixed", "desktop": null, "slash_exec": true},
                "/status": {"argument_mode": null, "desktop": null, "slash_exec": true},
                "/approvals": {"argument_mode": "options", "desktop": null, "slash_exec": true,
                               "desktop_subcommands": ["manual", "smart", "off"]}
            },
            "sub": {
                "/memory": ["pending", "reject", "approve"],
                "/skills": ["pending", "approve", "bogus"],
                "/approvals": ["manual", "smart", "off", "bogus"]
            }
        }))
    }

    #[test]
    fn options_mode_requires_a_listed_subcommand() {
        let catalog = catalog();
        let skills = &catalog.meta["skills"];
        assert_eq!(
            validated_argument(skills, "skills", "approve 12").as_deref(),
            Some("approve 12")
        );
        assert_eq!(validated_argument(skills, "skills", "search x"), None);
        assert_eq!(validated_argument(skills, "skills", "bogus"), None);
        assert_eq!(validated_argument(skills, "skills", "").as_deref(), Some("pending"));
        assert_eq!(validated_argument(skills, "skills", "   ").as_deref(), Some("pending"));
        let memory = &catalog.meta["memory"];
        assert_eq!(
            validated_argument(memory, "memory", "reject 3").as_deref(),
            Some("reject 3")
        );
        assert_eq!(validated_argument(memory, "memory", "").as_deref(), Some("pending"));
        let approvals = &catalog.meta["approvals"];
        assert_eq!(
            validated_argument(approvals, "approvals", "smart").as_deref(),
            Some("smart")
        );
        assert_eq!(validated_argument(approvals, "approvals", "bogus"), None);
        assert_eq!(validated_argument(approvals, "approvals", "").as_deref(), Some(""));
        assert_eq!(
            validated_argument(approvals, "approvals", "SMART").as_deref(),
            Some("SMART")
        );
    }

    #[test]
    fn pending_default_survives_a_missing_argument_mode() {
        let catalog = build_catalog(&json!({
            "categories": [],
            "pairs": [],
            "commands": {
                "/skills": {"argument_mode": null, "desktop": null, "slash_exec": true},
                "/memory": {"desktop": null, "slash_exec": true},
                "/status": {"argument_mode": null, "desktop": null, "slash_exec": true}
            }
        }));
        assert_eq!(
            validated_argument(&catalog.meta["skills"], "skills", "").as_deref(),
            Some("pending")
        );
        assert_eq!(
            validated_argument(&catalog.meta["memory"], "memory", "").as_deref(),
            Some("pending")
        );
        assert_eq!(
            validated_argument(&catalog.meta["status"], "status", "").as_deref(),
            Some("")
        );
    }

    #[test]
    fn text_and_mixed_accept_free_text_while_bare_rejects_it() {
        let catalog = catalog();
        assert_eq!(
            validated_argument(&catalog.meta["goal"], "goal", "ship the release").as_deref(),
            Some("ship the release")
        );
        assert_eq!(validated_argument(&catalog.meta["goal"], "goal", "").as_deref(), Some(""));
        assert_eq!(validated_argument(&catalog.meta["status"], "status", "now"), None);
        assert_eq!(validated_argument(&catalog.meta["status"], "status", "").as_deref(), Some(""));
    }

    #[test]
    fn arguments_resolve_aliases_before_validation() {
        let catalog = catalog();
        assert_eq!(
            argument_for(Some(&catalog), "skills", "approve 12").as_deref(),
            Some("approve 12")
        );
        assert_eq!(argument_for(Some(&catalog), "skills", "search x"), None);
        assert_eq!(argument_for(Some(&catalog), "/GOAL", "now").as_deref(), Some("now"));
    }

    #[test]
    fn legacy_gateway_keeps_the_old_argument_rules() {
        let legacy = build_catalog(&json!({
            "categories": [{"name": "Tools & Skills", "pairs": [["/skills", "技能"]]}],
            "pairs": [],
            "sub": {"/skills": ["pending", "diff"]}
        }));
        assert!(legacy.meta.is_empty());
        assert_eq!(argument_for(Some(&legacy), "skills", "").as_deref(), Some("pending"));
        assert_eq!(
            argument_for(Some(&legacy), "skills", "pending").as_deref(),
            Some("pending")
        );
        assert_eq!(
            argument_for(Some(&legacy), "skills", "diff 3").as_deref(),
            Some("diff 3")
        );
        assert_eq!(argument_for(Some(&legacy), "skills", "approve 1"), None);
        assert_eq!(argument_for(Some(&legacy), "context", "all").as_deref(), Some("all"));
        assert_eq!(argument_for(None, "diff", "staged").as_deref(), Some("staged"));
        assert_eq!(argument_for(None, "status", "").as_deref(), Some(""));
        assert_eq!(argument_for(None, "status", "x"), None);
    }
}

#[cfg(test)]
mod slash_directive_tests {
    use super::*;

    #[test]
    fn send_directive_carries_the_prompt_and_its_notice() {
        let directive =
            slash_directive(&json!({"type": "send", "message": "plan prompt", "notice": "ok"}));
        assert_eq!(
            directive,
            SlashDirective::Send("plan prompt".into(), Some("ok".into()))
        );
        assert_eq!(
            slash_directive(&json!({"type": "send", "message": "plan prompt"})),
            SlashDirective::Send("plan prompt".into(), None)
        );
        assert_eq!(
            slash_directive(&json!({"type": "skill", "message": "skill prompt"})),
            SlashDirective::Send("skill prompt".into(), None)
        );
    }

    #[test]
    fn exec_responses_keep_their_receipt_text() {
        assert_eq!(
            slash_directive(&json!({"output": "hello"})),
            SlashDirective::Text("hello".into())
        );
        assert_eq!(
            slash_directive(&json!({"warning": "careful", "output": "done", "notice": "noted"})),
            SlashDirective::Text("careful\n\ndone\n\nnoted".into())
        );
        assert_eq!(
            slash_directive(&json!({"type": "exec", "output": "ran"})),
            SlashDirective::Text("ran".into())
        );
        assert_eq!(
            slash_directive(&json!({"type": "plugin", "output": "plugin ran"})),
            SlashDirective::Text("plugin ran".into())
        );
        assert_eq!(slash_directive(&json!({})), SlashDirective::Text(String::new()));
    }

    #[test]
    fn alias_and_prefill_ask_for_the_composer() {
        assert_eq!(
            slash_directive(&json!({"type": "alias", "target": "/compress"})),
            SlashDirective::Prefill("/compress".into())
        );
        assert_eq!(
            slash_directive(&json!({"type": "prefill", "message": "half typed"})),
            SlashDirective::Prefill("half typed".into())
        );
    }

    #[test]
    fn a_prompt_is_only_submitted_into_a_session_that_can_take_it() {
        assert!(session_submittable(true, false, false));
        assert!(!session_submittable(false, false, false));
        assert!(!session_submittable(true, true, false));
        assert!(!session_submittable(true, false, true));
    }
}

#[cfg(test)]
mod delivery_tests {
    use super::*;

    fn catalog_with(commands: &[(&str, &str)]) -> Catalog {
        let pairs: Vec<_> = commands
            .iter()
            .map(|(name, hint)| json!([format!("/{name}"), hint]))
            .collect();
        let map: serde_json::Map<String, Value> = commands
            .iter()
            .map(|(name, _)| {
                (
                    format!("/{name}"),
                    json!({"argument_mode": "mixed", "desktop": null, "slash_exec": true}),
                )
            })
            .collect();
        build_catalog(&json!({
            "categories": [{"name": "Session", "pairs": pairs}],
            "pairs": [],
            "commands": map
        }))
    }

    #[test]
    fn catalog_falls_back_to_the_profile_when_the_scope_changed() {
        let mut catalogs = VecDeque::new();
        let draft = Scope {
            draft: "tab".into(),
            runtime: String::new(),
            profile: "work".into(),
        };
        let attached = Scope {
            draft: "tab".into(),
            runtime: "live".into(),
            profile: "work".into(),
        };
        let other = Scope {
            draft: "tab2".into(),
            runtime: String::new(),
            profile: "personal".into(),
        };
        catalogs.push_back((draft.clone(), catalog_with(&[("goal", "目标")])));
        catalogs.push_back((
            Scope {
                draft: "tab3".into(),
                runtime: String::new(),
                profile: "work".into(),
            },
            catalog_with(&[("status", "状态")]),
        ));
        // A scope flip (draft → attached) falls back to the profile's newest catalog.
        assert!(catalog_for(&catalogs, &attached).unwrap().meta.contains_key("status"));
        // The exact scope wins over a newer catalog for the same profile.
        assert!(catalog_for(&catalogs, &draft).unwrap().meta.contains_key("goal"));
        catalogs.push_back((
            Scope {
                draft: "tab4".into(),
                runtime: String::new(),
                profile: "work".into(),
            },
            build_catalog(&json!({"commands": {}, "categories": [], "pairs": []})),
        ));
        // A metadata-less catalog never shadows one that can route commands.
        assert!(catalog_for(&catalogs, &attached).unwrap().meta.contains_key("status"));
        assert!(catalog_for(&catalogs, &other).is_none());
    }

    #[test]
    fn command_shaped_text_waits_for_the_catalog_instead_of_becoming_a_prompt() {
        assert!(needs_catalog(false, false, "/goal ship it"));
        assert!(needs_catalog(false, false, "/goal"));
        assert!(!needs_catalog(true, false, "/goal ship it"));
        assert!(!needs_catalog(false, true, "/goal ship it"));
        assert!(!needs_catalog(false, false, "/home/luis/notes"));
        assert!(!needs_catalog(false, false, "hello /goal"));
    }

    #[test]
    fn send_directives_never_drop_a_generated_prompt() {
        use SendDelivery::*;
        assert_eq!(send_delivery("  ", true, true, true), Empty);
        assert_eq!(send_delivery("开始执行目标", true, true, true), SubmitNow);
        assert_eq!(send_delivery("开始执行目标", true, false, true), Queue);
        assert_eq!(send_delivery("开始执行目标", false, true, true), Queue);
        assert_eq!(send_delivery("开始执行目标", false, false, false), Draft);
    }
}
