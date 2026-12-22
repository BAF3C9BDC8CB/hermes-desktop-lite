//! 任务看板：状态机、网关请求（读 + 写）与轮询。
//!
//! 数据来自网关的 kanban 插件 REST（`api/plugins/kanban/*`），经
//! `Gateway::api` / `Gateway::api_request_builder` 走本地票据鉴权；渲染在
//! `kanban_view.rs`。

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gpui::{AppContext, Context, Entity, Focusable, SharedString, Task, Window};
use gpui_component::input::{InputState, TextareaState};
use reqwest::Method;
use serde_json::{Value, json};

use crate::gateway::Gateway;
use crate::i18n::text as tr;
use crate::settings::ChatTab;

use super::{
    Desktop,
    kanban_data::{self, Board, BoardSummary, Detail, WorkerLog},
};

const POLL: Duration = Duration::from_secs(8);

/// 新建任务表单（抽屉形式，与详情抽屉互斥）。
pub(crate) struct KanbanCreate {
    pub title: Entity<InputState>,
    pub body: Entity<TextareaState>,
    pub assignee: Entity<InputState>,
    pub priority: Entity<InputState>,
    /// `triage` | `todo` | `ready`
    pub target: &'static str,
    pub error: Option<SharedString>,
    pub busy: bool,
}

/// 编辑任务表单（在详情抽屉里就地切换）。
pub(crate) struct KanbanEdit {
    pub id: String,
    pub title: Entity<InputState>,
    pub body: Entity<TextareaState>,
    pub assignee: Entity<InputState>,
    pub priority: Entity<InputState>,
    pub error: Option<SharedString>,
    pub busy: bool,
}

/// 看板管理表单（新建看板 / 看板设置），显示在右侧抽屉。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum BoardFormMode {
    Create,
    Edit,
}

pub(crate) struct BoardForm {
    pub mode: BoardFormMode,
    /// 编辑模式下的看板 slug（不可改）；新建模式下为 `None`。
    pub slug: Option<String>,
    pub slug_input: Entity<InputState>,
    pub name: Entity<InputState>,
    pub description: Entity<InputState>,
    pub workdir: Entity<InputState>,
    pub error: Option<SharedString>,
    pub busy: bool,
    pub confirm_archive: bool,
}

/// 任务 worker 日志的加载状态。
#[allow(private_interfaces)]
pub(crate) struct TaskLog {
    pub task_id: String,
    pub loading: bool,
    pub data: Option<WorkerLog>,
    pub error: Option<SharedString>,
}

#[derive(Default)]
#[allow(private_interfaces)]
pub(crate) struct Kanban {
    pub open: bool,
    pub boards: Vec<BoardSummary>,
    pub boards_ready: bool,
    pub boards_loading: bool,
    pub boards_error: Option<SharedString>,
    /// 选中的看板 slug；空串表示网关当前看板。
    pub slug: String,
    pub board: Option<Board>,
    pub board_ready: bool,
    pub board_loading: bool,
    pub board_error: Option<SharedString>,
    pub selected: Option<String>,
    pub detail: Option<Detail>,
    pub detail_ready: bool,
    pub detail_loading: bool,
    pub detail_error: Option<SharedString>,
    /// 详情弹框里是否展开任务描述；默认折叠，描述多为 AI 自动生成。
    pub detail_body_open: bool,
    /// 最近一次看板数据到达的时间（本地秒）。
    pub refreshed_at: Option<f64>,
    pub create: Option<KanbanCreate>,
    pub edit: Option<KanbanEdit>,
    pub board_form: Option<BoardForm>,
    pub log: Option<TaskLog>,
    pub comment: Option<Entity<TextareaState>>,
    pub comment_busy: bool,
    pub action_busy: bool,
    pub action_error: Option<SharedString>,
    pub notice: Option<SharedString>,
    pub confirm_delete: bool,
    /// 用户手动设置的列折叠状态，键为 `(board_slug, column_name)`；缺省按空白列折叠。
    pub collapsed: HashMap<(String, String), bool>,
    identity: Arc<()>,
    board_request: u64,
    detail_request: u64,
    poll: Option<Task<()>>,
}

fn board_params(slug: &str) -> Vec<(&'static str, String)> {
    if slug.is_empty() {
        Vec::new()
    } else {
        vec![("board", slug.to_owned())]
    }
}

/// 直接发请求并保留后端 `detail` 原文（`Gateway::api` 的 `HttpFailure` 会把
/// 409/400 的可读说明丢掉，只留 HTTP 码）。
async fn kanban_request(
    gateway: &Gateway,
    method: Method,
    path: &str,
    params: &[(&str, String)],
    body: Option<Value>,
) -> anyhow::Result<Value> {
    use anyhow::bail;

    let response = gateway
        .api_request_builder(method, path, params, body)
        .await?
        .send()
        .await
        .map_err(|error| error.without_url())?;
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    if !status.is_success() {
        let detail = value["detail"]
            .as_str()
            .or_else(|| value["error"].as_str())
            .map(str::trim)
            .unwrap_or_default();
        if detail.is_empty() {
            bail!(crate::i18n::format_text!(
                "网关请求失败（HTTP {}）",
                "Gateway request failed (HTTP {})",
                status.as_u16()
            ));
        }
        bail!("{}", kanban_data::truncate_chars(detail, 300));
    }
    Ok(value)
}

/// 写操作成功后踢一次调度器（失败不影响写结果）。
async fn nudge_dispatch(gateway: &Gateway, slug: &str) {
    let mut params = board_params(slug);
    params.push(("max", "8".to_owned()));
    let _ = kanban_request(
        gateway,
        Method::POST,
        &kanban_data::dispatch_path(),
        &params,
        Some(json!({})),
    )
    .await;
}

impl Desktop {
    pub(super) fn kanban_expanded(&self) -> bool {
        self.workspace()
            .is_some_and(|workspace| workspace.kanban_expanded)
    }

    /// 折叠/展开侧栏的「任务看板」菜单；展开时拉一次看板列表。
    pub(super) fn toggle_kanban_sidebar(&mut self, cx: &mut Context<Self>) {
        let expanded = !self.kanban_expanded();
        self.workspace_mut().kanban_expanded = expanded;
        self.persist(cx);
        if expanded {
            self.refresh_kanban_boards(cx);
        }
        cx.notify();
    }

    /// Esc：退出看板设置/新建看板 → 新建任务 → 编辑 → 任务详情；不动标签页本身。
    pub(super) fn dismiss_kanban(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.kanban.board_form.is_some() {
            self.close_kanban_board_form(window, cx);
        } else if self.kanban.create.is_some() {
            self.close_kanban_create(window, cx);
        } else if self.kanban.edit.is_some() {
            self.close_kanban_edit(window, cx);
        } else if self.kanban.selected.is_some() {
            self.close_kanban_task(window, cx);
        } else {
            self.focus_kanban_root(window, cx);
        }
    }

    /// 关闭抽屉后把键盘焦点还给看板根节点，否则 Esc 键绑定会失效。
    fn focus_kanban_root(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.workspace_focus.focus(window, cx);
    }

    /// 打开（或聚焦）某个看板自己的标签页。
    pub(super) fn open_kanban_board(
        &mut self,
        slug: &str,
        label: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.protect_file_edits(cx) {
            return;
        }
        let profile = self.active_profile().to_owned();
        let workspace = self.workspace_mut();
        let existing = workspace
            .tabs
            .iter()
            .find(|tab| tab.is_kanban() && tab.kanban_slug() == Some(slug))
            .map(|tab| tab.id.clone());
        let id = match existing {
            Some(id) => id,
            None => {
                let tab = ChatTab::kanban(slug, label, &profile);
                let id = tab.id.clone();
                workspace.tabs.push(tab);
                id
            }
        };
        self.select_tab(&id, window, cx);
    }

    /// 侧栏的看板操作（新建看板/看板设置）如果在聊天页触发，先切回当前看板标签页，
    /// 让看板抽屉有地方渲染。
    pub(super) fn ensure_kanban_tab_open(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.kanban.open {
            return;
        }
        let (slug, label) = self.kanban_default_board();
        self.open_kanban_board(&slug, &label, window, cx);
    }

    /// `/kanban`：打开当前看板的标签页。
    pub(super) fn open_kanban(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (slug, label) = self.kanban_default_board();
        self.open_kanban_board(&slug, &label, window, cx);
    }

    fn kanban_default_board(&self) -> (String, String) {
        if let Some(board) = self
            .kanban
            .boards
            .iter()
            .find(|board| board.is_current)
            .or_else(|| self.kanban.boards.first())
        {
            return (board.slug.clone(), board.label());
        }
        if !self.kanban.slug.is_empty() {
            return (self.kanban.slug.clone(), self.kanban.slug.clone());
        }
        ("default".to_owned(), "Default".to_owned())
    }

    /// 进入看板标签页（由 select_tab / 启动恢复调用）。
    pub(super) fn enter_kanban_tab(
        &mut self,
        slug: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let changed = !self.kanban.open || self.kanban.slug != slug;
        if changed {
            self.kanban.slug = slug;
            self.kanban.board = None;
            self.kanban.board_ready = false;
            self.kanban.board_error = None;
            self.kanban.board_loading = false;
            self.clear_kanban_transient();
        }
        self.kanban.open = true;
        self.workspace_focus.focus(window, cx);
        if changed {
            self.refresh_kanban_all(cx);
        }
        self.start_kanban_poll(window, cx);
        cx.notify();
    }

    /// 离开看板标签页：停轮询、收起抽屉，保留看板列表与列折叠状态。
    pub(super) fn leave_kanban_tab(&mut self) {
        self.kanban.open = false;
        self.kanban.poll = None;
        self.clear_kanban_transient();
    }

    /// 网关上线后：看板标签在前台就刷新数据，侧栏展开就刷新看板列表。
    pub(super) fn kanban_online(&mut self, cx: &mut Context<Self>) {
        if self.kanban.open {
            self.refresh_kanban_all(cx);
        } else if self.kanban_expanded() {
            self.refresh_kanban_boards(cx);
        }
    }

    fn update_kanban_tab_meta(
        &mut self,
        slug: &str,
        title: &str,
        cx: &mut Context<Self>,
    ) {
        let key = self.settings.workspace_key().to_owned();
        let Some(active) = self.workspace().and_then(|ws| ws.active_tab.clone()) else {
            return;
        };
        let mut changed = false;
        if let Some(workspace) = self.settings.workspaces.get_mut(&key) {
            if let Some(tab) = workspace
                .tabs
                .iter_mut()
                .find(|tab| tab.id == active && tab.is_kanban())
            {
                if tab.board.as_deref() != Some(slug) || tab.title != title {
                    tab.board = Some(slug.to_owned());
                    tab.title = title.to_owned();
                    changed = true;
                }
            }
        }
        if changed {
            self.persist(cx);
        }
    }

    fn sync_kanban_tab_titles(&mut self, boards: &[BoardSummary], cx: &mut Context<Self>) {
        let key = self.settings.workspace_key().to_owned();
        let Some(workspace) = self.settings.workspaces.get_mut(&key) else {
            return;
        };
        let mut changed = false;
        for tab in workspace.tabs.iter_mut().chain(workspace.closed_tabs.iter_mut()) {
            let Some(slug) = tab.kanban_slug().map(str::to_owned) else {
                continue;
            };
            let Some(board) = boards.iter().find(|board| board.slug == slug) else {
                continue;
            };
            let label = board.label();
            if tab.title != label {
                tab.title = label;
                changed = true;
            }
        }
        if changed {
            self.persist(cx);
        }
    }

    fn clear_kanban_transient(&mut self) {
        self.kanban.selected = None;
        self.kanban.detail = None;
        self.kanban.detail_ready = false;
        self.kanban.detail_loading = false;
        self.kanban.detail_error = None;
        self.kanban.create = None;
        self.kanban.edit = None;
        self.kanban.board_form = None;
        self.kanban.log = None;
        self.kanban.comment = None;
        self.kanban.comment_busy = false;
        self.kanban.action_busy = false;
        self.kanban.action_error = None;
        self.kanban.notice = None;
        self.kanban.confirm_delete = false;
    }

    pub(super) fn kanban_column_collapsed(&self, name: &str, empty: bool) -> bool {
        let key = (self.kanban.slug.clone(), name.to_owned());
        kanban_data::column_collapsed(self.kanban.collapsed.get(&key).copied(), empty)
    }

    pub(super) fn toggle_kanban_column(
        &mut self,
        name: &str,
        empty: bool,
        cx: &mut Context<Self>,
    ) {
        let key = (self.kanban.slug.clone(), name.to_owned());
        let current =
            kanban_data::column_collapsed(self.kanban.collapsed.get(&key).copied(), empty);
        self.kanban.collapsed.insert(key, !current);
        cx.notify();
    }

    fn switch_kanban_board(&mut self, slug: &str, cx: &mut Context<Self>) {
        self.kanban.slug = slug.to_owned();
        self.kanban.board = None;
        self.kanban.board_ready = false;
        self.kanban.board_error = None;
        self.kanban.board_loading = false;
        self.clear_kanban_transient();
        self.refresh_kanban_board(cx);
        cx.notify();
    }

    /// 刷新看板列表、当前看板与（若有）选中任务的详情。
    pub(super) fn refresh_kanban_all(&mut self, cx: &mut Context<Self>) {
        self.refresh_kanban_boards(cx);
        self.refresh_kanban_board(cx);
        if self.kanban.selected.is_some() {
            self.refresh_kanban_detail(cx);
        }
    }

    pub(super) fn refresh_kanban_boards(&mut self, cx: &mut Context<Self>) {
        let Some(gateway) = self.gateway.clone().filter(|_| self.out.is_some()) else {
            self.kanban.boards_loading = false;
            return;
        };
        if self.kanban.boards_loading {
            return;
        }
        self.kanban.boards_loading = true;
        let identity = self.kanban.identity.clone();
        let path = kanban_data::boards_path();
        let task = self.runtime.spawn(async move {
            let value = gateway.api(Method::GET, &path, &[], None).await?;
            kanban_data::parse_boards(&value)
        });
        cx.spawn(async move |view, cx| {
            let result = task.await.map_err(anyhow::Error::from).and_then(|result| result);
            let _ = view.update(cx, |this, cx| {
                if !Arc::ptr_eq(&this.kanban.identity, &identity) {
                    return;
                }
                this.kanban.boards_loading = false;
                match result {
                    Ok(boards) => {
                        if this.kanban.slug.is_empty() {
                            // 空 slug 让网关选它的 current 看板；把选中的 slug 同步过来，
                            // 之后的轮询与详情请求才带对 board 参数。
                            if let Some(current) = boards
                                .iter()
                                .find(|board| board.is_current && !board.slug.is_empty())
                            {
                                this.kanban.slug = current.slug.clone();
                            } else if let Some(first) =
                                boards.iter().find(|board| !board.slug.is_empty())
                            {
                                this.kanban.slug = first.slug.clone();
                            }
                        }
                        this.sync_kanban_tab_titles(&boards, cx);
                        this.kanban.boards = boards;
                        this.kanban.boards_ready = true;
                        this.kanban.boards_error = None;
                    }
                    Err(error) => {
                        this.kanban.boards_ready = true;
                        this.kanban.boards_error = Some(error.to_string().into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn refresh_kanban_board(&mut self, cx: &mut Context<Self>) {
        let Some(gateway) = self.gateway.clone().filter(|_| self.out.is_some()) else {
            self.kanban.board_loading = false;
            return;
        };
        if self.kanban.board_loading {
            return;
        }
        self.kanban.board_loading = true;
        self.kanban.board_request += 1;
        let request = self.kanban.board_request;
        let identity = self.kanban.identity.clone();
        let slug = self.kanban.slug.clone();
        let path = kanban_data::board_path();
        let task = self.runtime.spawn(async move {
            let params = board_params(&slug);
            let value = gateway.api(Method::GET, &path, &params, None).await?;
            kanban_data::parse_board(&value)
        });
        cx.spawn(async move |view, cx| {
            let result = task.await.map_err(anyhow::Error::from).and_then(|result| result);
            let _ = view.update(cx, |this, cx| {
                if !Arc::ptr_eq(&this.kanban.identity, &identity)
                    || this.kanban.board_request != request
                {
                    return;
                }
                this.kanban.board_loading = false;
                match result {
                    Ok(board) => {
                        this.kanban.board = Some(board);
                        this.kanban.board_ready = true;
                        this.kanban.board_error = None;
                        this.kanban.refreshed_at = Some(chrono::Utc::now().timestamp() as f64);
                    }
                    Err(error) => {
                        this.kanban.board_ready = true;
                        this.kanban.board_error = Some(error.to_string().into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn open_kanban_task(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.kanban.selected = Some(id.to_owned());
        self.kanban.detail = None;
        self.kanban.detail_ready = false;
        self.kanban.detail_error = None;
        self.kanban.edit = None;
        self.kanban.board_form = None;
        self.kanban.log = None;
        self.kanban.action_error = None;
        self.kanban.confirm_delete = false;
        self.kanban.detail_body_open = false;
        self.kanban.comment = Some(cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 4)
                .placeholder(tr("写评论…"))
        }));
        self.refresh_kanban_detail(cx);
        self.focus_kanban_root(window, cx);
        cx.notify();
    }

    pub(super) fn close_kanban_task(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.kanban.selected = None;
        self.kanban.detail = None;
        self.kanban.detail_ready = false;
        self.kanban.detail_loading = false;
        self.kanban.detail_error = None;
        self.kanban.edit = None;
        self.kanban.log = None;
        self.kanban.comment = None;
        self.kanban.comment_busy = false;
        self.kanban.action_error = None;
        self.kanban.confirm_delete = false;
        self.kanban.detail_body_open = false;
        self.focus_kanban_root(window, cx);
        cx.notify();
    }

    /// 展开/收起详情弹框里的任务描述。
    pub(super) fn toggle_kanban_description(&mut self, cx: &mut Context<Self>) {
        self.kanban.detail_body_open = !self.kanban.detail_body_open;
        cx.notify();
    }

    fn refresh_kanban_detail(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.kanban.selected.clone() else {
            return;
        };
        let Some(gateway) = self.gateway.clone().filter(|_| self.out.is_some()) else {
            self.kanban.detail_loading = false;
            return;
        };
        if self.kanban.detail_loading {
            return;
        }
        self.kanban.detail_loading = true;
        self.kanban.detail_request += 1;
        let request = self.kanban.detail_request;
        let identity = self.kanban.identity.clone();
        let slug = self.kanban.slug.clone();
        let path = kanban_data::task_path(&id);
        let task = self.runtime.spawn(async move {
            let params = board_params(&slug);
            let value = gateway.api(Method::GET, &path, &params, None).await?;
            kanban_data::parse_detail(&value)
        });
        cx.spawn(async move |view, cx| {
            let result = task.await.map_err(anyhow::Error::from).and_then(|result| result);
            let _ = view.update(cx, |this, cx| {
                if !Arc::ptr_eq(&this.kanban.identity, &identity)
                    || this.kanban.detail_request != request
                    || this.kanban.selected.as_deref() != Some(id.as_str())
                {
                    return;
                }
                this.kanban.detail_loading = false;
                match result {
                    Ok(detail) => {
                        this.kanban.detail = Some(detail);
                        this.kanban.detail_ready = true;
                        this.kanban.detail_error = None;
                    }
                    Err(error) => {
                        this.kanban.detail_ready = true;
                        this.kanban.detail_error = Some(error.to_string().into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn start_kanban_poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.kanban.poll.is_some() {
            return;
        }
        self.kanban.poll = Some(cx.spawn_in(window, async move |view, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                if view
                    .update_in(cx, |this, _, cx| {
                        if !this.kanban.open {
                            this.kanban.poll = None;
                            return false;
                        }
                        this.refresh_kanban_all(cx);
                        cx.notify();
                        true
                    })
                    .unwrap_or(false)
                {
                    continue;
                }
                break;
            }
        }));
    }

    /// 断开连接后清空看板状态（网关可能换了实例，slug 不再有效）。
    pub(super) fn reset_kanban(&mut self) {
        self.kanban = Kanban::default();
    }

    // ── 写操作 ──────────────────────────────────────────────────────────────

    fn kanban_write<F>(
        &mut self,
        method: Method,
        path: String,
        body: Option<Value>,
        nudge: bool,
        cx: &mut Context<Self>,
        on_done: F,
    ) where
        F: FnOnce(&mut Self, &mut Window, Result<Value, anyhow::Error>, &mut Context<Self>) + 'static,
    {
        let Some(gateway) = self.gateway.clone().filter(|_| self.out.is_some()) else {
            cx.spawn(async move |view, cx| {
                let _ = view.update_in(cx, |this, window, cx| {
                    on_done(
                        this,
                        window,
                        Err(anyhow::anyhow!("{}", tr("网关未连接"))),
                        cx,
                    );
                    cx.notify();
                });
            })
            .detach();
            return;
        };
        let identity = self.kanban.identity.clone();
        let slug = self.kanban.slug.clone();
        let task = self.runtime.spawn(async move {
            let params = board_params(&slug);
            let result = kanban_request(&gateway, method, &path, &params, body).await;
            if result.is_ok() && nudge {
                nudge_dispatch(&gateway, &slug).await;
            }
            result
        });
        cx.spawn(async move |view, cx| {
            let result = task.await.map_err(anyhow::Error::from).and_then(|result| result);
            let _ = view.update_in(cx, |this, window, cx| {
                if !Arc::ptr_eq(&this.kanban.identity, &identity) {
                    return;
                }
                on_done(this, window, result, cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn open_kanban_create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.kanban.edit = None;
        self.kanban.board_form = None;
        self.kanban.action_error = None;
        self.kanban.action_busy = false;
        self.kanban.confirm_delete = false;
        let create = KanbanCreate {
            title: cx.new(|cx| InputState::new(window, cx).placeholder(tr("任务标题"))),
            body: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(3, 8)
                    .placeholder(tr("描述（可选）"))
            }),
            assignee: cx.new(|cx| InputState::new(window, cx).placeholder(tr("负责人（可留空）"))),
            priority: cx.new(|cx| InputState::new(window, cx).placeholder(tr("优先级（数字，0 为默认）"))),
            target: "todo",
            error: None,
            busy: false,
        };
        create.title.focus_handle(cx).focus(window, cx);
        self.kanban.create = Some(create);
        cx.notify();
    }

    pub(super) fn close_kanban_create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.kanban.create = None;
        self.focus_kanban_root(window, cx);
        cx.notify();
    }

    pub(super) fn set_kanban_create_target(&mut self, target: &'static str, cx: &mut Context<Self>) {
        if let Some(create) = &mut self.kanban.create {
            create.target = target;
            cx.notify();
        }
    }

    pub(super) fn save_kanban_create(&mut self, cx: &mut Context<Self>) {
        let Some(create) = &self.kanban.create else {
            return;
        };
        if create.busy {
            return;
        }
        let title = create.title.read(cx).value().trim().to_owned();
        let body_text = create.body.read(cx).value().trim().to_owned();
        let assignee = create.assignee.read(cx).value().trim().to_owned();
        let priority_text = create.priority.read(cx).value();
        let target = create.target;
        if title.is_empty() {
            if let Some(create) = &mut self.kanban.create {
                create.error = Some(tr("请填写任务标题").into());
            }
            cx.notify();
            return;
        }
        let priority = match kanban_data::parse_priority(&priority_text) {
            Ok(priority) => priority,
            Err(error) => {
                if let Some(create) = &mut self.kanban.create {
                    create.error = Some(error.into());
                }
                cx.notify();
                return;
            }
        };
        if let Some(create) = &mut self.kanban.create {
            create.busy = true;
            create.error = None;
        }
        self.kanban.notice = None;
        let mut payload = json!({
            "title": title,
            "priority": priority,
            "triage": target == "triage",
        });
        if !body_text.is_empty() {
            payload["body"] = json!(body_text);
        }
        if !assignee.is_empty() {
            payload["assignee"] = json!(assignee);
        }
        self.kanban_write(
            Method::POST,
            kanban_data::tasks_path(),
            Some(payload),
            true,
            cx,
            move |this, window, result, cx| {
                match result {
                    Ok(value) => {
                        let warning = value["warning"].as_str().map(str::to_owned);
                        let task = &value["task"];
                        let id = task["id"].as_str().map(str::to_owned);
                        let status = task["status"].as_str().unwrap_or_default().to_owned();
                        let Some(id) = id else {
                            this.kanban.create = None;
                            this.refresh_kanban_boards(cx);
                            this.refresh_kanban_board(cx);
                            this.focus_kanban_root(window, cx);
                            return;
                        };
                        if target != status {
                            // 后端新建默认落到 ready / triage；需要别的列（如待办）时再补一次 PATCH。
                            let path = kanban_data::task_path(&id);
                            let warning = warning.clone();
                            this.kanban_write(
                                Method::PATCH,
                                path,
                                Some(json!({ "status": target })),
                                true,
                                cx,
                                move |this, window, result, cx| {
                                    this.refresh_kanban_boards(cx);
                                    this.refresh_kanban_board(cx);
                                    match result {
                                        Ok(_) => {
                                            this.kanban.create = None;
                                            this.kanban.notice = warning.clone().map(Into::into);
                                            this.open_kanban_task(&id, window, cx);
                                        }
                                        Err(error) => {
                                            // 任务已经建好，只是补移动失败：收起表单并打开详情，
                                            // 把原因放在详情顶部的错误条里，避免用户重试时重复建卡。
                                            this.kanban.create = None;
                                            this.open_kanban_task(&id, window, cx);
                                            this.kanban.action_error = Some(
                                                crate::i18n::format_text!(
                                                    "任务已创建，但移动到「{}」失败：{}",
                                                    "Task created, but moving to \"{}\" failed: {}",
                                                    kanban_data::status_label(target),
                                                    error
                                                )
                                                .into(),
                                            );
                                        }
                                    }
                                },
                            );
                            return;
                        }
                        this.kanban.create = None;
                        this.kanban.notice = warning.map(Into::into);
                        this.refresh_kanban_boards(cx);
                        this.refresh_kanban_board(cx);
                        this.open_kanban_task(&id, window, cx);
                    }
                    Err(error) => {
                        if let Some(create) = &mut this.kanban.create {
                            create.busy = false;
                            create.error = Some(error.to_string().into());
                        }
                    }
                }
            },
        );
    }

    pub(super) fn open_kanban_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(detail) = &self.kanban.detail else {
            return;
        };
        let task = &detail.task;
        let id = task.id.clone();
        self.kanban.action_error = None;
        self.kanban.board_form = None;
        self.kanban.confirm_delete = false;
        let edit = KanbanEdit {
            id: id.clone(),
            title: cx.new(|cx| {
                InputState::new(window, cx).default_value(task.title.clone())
            }),
            body: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(4, 10)
                    .default_value(task.body.clone().unwrap_or_default())
            }),
            assignee: cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(task.assignee.clone().unwrap_or_default())
                    .placeholder(tr("负责人（留空为不分配）"))
            }),
            priority: cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(task.priority.unwrap_or(0).max(0).to_string())
                    .placeholder(tr("优先级（数字，0 为默认）"))
            }),
            error: None,
            busy: false,
        };
        edit.title.focus_handle(cx).focus(window, cx);
        self.kanban.edit = Some(edit);
        cx.notify();
    }

    pub(super) fn close_kanban_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.kanban.edit = None;
        self.focus_kanban_root(window, cx);
        cx.notify();
    }

    pub(super) fn save_kanban_edit(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = &self.kanban.edit else {
            return;
        };
        if edit.busy {
            return;
        }
        let id = edit.id.clone();
        let title = edit.title.read(cx).value().trim().to_owned();
        let body_text = edit.body.read(cx).value();
        let assignee = edit.assignee.read(cx).value().trim().to_owned();
        let priority_text = edit.priority.read(cx).value();
        if title.is_empty() {
            self.set_kanban_edit_error(tr("请填写任务标题"), cx);
            return;
        }
        let priority = match kanban_data::parse_priority(&priority_text) {
            Ok(priority) => priority,
            Err(error) => {
                self.set_kanban_edit_error(&error, cx);
                return;
            }
        };
        let current_assignee = self
            .kanban
            .detail
            .as_ref()
            .map(|detail| detail.task.assignee.clone().unwrap_or_default())
            .unwrap_or_default();
        let mut payload = json!({
            "title": title,
            "body": body_text,
            "priority": priority,
        });
        if assignee != current_assignee.trim() {
            payload["assignee"] = json!(assignee);
        }
        if let Some(edit) = &mut self.kanban.edit {
            edit.busy = true;
            edit.error = None;
        }
        self.kanban.action_error = None;
        let path = kanban_data::task_path(&id);
        self.kanban_write(
            Method::PATCH,
            path,
            Some(payload),
            true,
            cx,
            move |this, window, result, cx| {
                match result {
                    Ok(_) => {
                        this.kanban.edit = None;
                        this.kanban.notice = Some(tr("已保存").into());
                        this.refresh_kanban_detail(cx);
                        this.refresh_kanban_boards(cx);
                        this.refresh_kanban_board(cx);
                        this.focus_kanban_root(window, cx);
                    }
                    Err(error) => {
                        if let Some(edit) = &mut this.kanban.edit {
                            edit.busy = false;
                            edit.error = Some(error.to_string().into());
                        }
                    }
                }
            },
        );
    }

    fn set_kanban_edit_error(&mut self, message: &str, cx: &mut Context<Self>) {
        if let Some(edit) = &mut self.kanban.edit {
            edit.error = Some(message.to_owned().into());
        }
        cx.notify();
    }

    pub(super) fn move_kanban_task(&mut self, status: &'static str, cx: &mut Context<Self>) {
        let Some(id) = self.kanban.selected.clone() else {
            return;
        };
        if self.kanban.action_busy {
            return;
        }
        self.kanban.action_busy = true;
        self.kanban.action_error = None;
        self.kanban.confirm_delete = false;
        self.kanban.notice = None;
        let path = kanban_data::task_path(&id);
        self.kanban_write(
            Method::PATCH,
            path,
            Some(json!({ "status": status })),
            true,
            cx,
            move |this, _, result, cx| {
                this.kanban.action_busy = false;
                if this.kanban.selected.as_deref() != Some(id.as_str()) {
                    return;
                }
                match result {
                    Ok(_) => {
                        this.kanban.notice = Some(
                            crate::i18n::format_text!(
                                "已移动到「{}」",
                                "Moved to \"{}\"",
                                kanban_data::status_label(status)
                            )
                            .into(),
                        );
                        this.refresh_kanban_boards(cx);
                        this.refresh_kanban_board(cx);
                        this.refresh_kanban_detail(cx);
                    }
                    Err(error) => {
                        this.kanban.action_error = Some(error.to_string().into());
                    }
                }
            },
        );
    }

    pub(super) fn ask_delete_kanban_task(&mut self, cx: &mut Context<Self>) {
        self.kanban.confirm_delete = true;
        self.kanban.action_error = None;
        cx.notify();
    }

    pub(super) fn cancel_delete_kanban_task(&mut self, cx: &mut Context<Self>) {
        self.kanban.confirm_delete = false;
        cx.notify();
    }

    pub(super) fn delete_kanban_task(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.kanban.selected.clone() else {
            return;
        };
        if self.kanban.action_busy {
            return;
        }
        self.kanban.action_busy = true;
        self.kanban.action_error = None;
        self.kanban.confirm_delete = false;
        let path = kanban_data::task_path(&id);
        self.kanban_write(
            Method::DELETE,
            path,
            None,
            true,
            cx,
            move |this, window, result, cx| {
                this.kanban.action_busy = false;
                if this.kanban.selected.as_deref() != Some(id.as_str()) {
                    return;
                }
                match result {
                    Ok(_) => {
                        this.close_kanban_task(window, cx);
                        this.kanban.notice = Some(tr("已删除任务").into());
                        this.refresh_kanban_boards(cx);
                        this.refresh_kanban_board(cx);
                    }
                    Err(error) => {
                        this.kanban.action_error = Some(error.to_string().into());
                    }
                }
            },
        );
    }

    pub(super) fn add_kanban_comment(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.kanban.selected.clone() else {
            return;
        };
        let Some(comment) = &self.kanban.comment else {
            return;
        };
        if self.kanban.comment_busy {
            return;
        }
        let text = comment.read(cx).value().trim().to_owned();
        if text.is_empty() {
            self.kanban.action_error = Some(tr("评论内容不能为空").into());
            cx.notify();
            return;
        }
        self.kanban.comment_busy = true;
        self.kanban.action_error = None;
        let path = kanban_data::comments_path(&id);
        self.kanban_write(
            Method::POST,
            path,
            Some(json!({ "author": "desktop", "body": text })),
            false,
            cx,
            move |this, window, result, cx| {
                this.kanban.comment_busy = false;
                if this.kanban.selected.as_deref() != Some(id.as_str()) {
                    return;
                }
                match result {
                    Ok(_) => {
                        if let Some(comment) = &this.kanban.comment {
                            comment.update(cx, |state, cx| state.set_value("", window, cx));
                        }
                        this.refresh_kanban_detail(cx);
                    }
                    Err(error) => {
                        this.kanban.action_error = Some(error.to_string().into());
                    }
                }
            },
        );
    }

    // ── 看板管理 ──────────────────────────────────────────────────────────────

    pub(super) fn open_kanban_board_create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.kanban.create = None;
        self.kanban.edit = None;
        self.kanban.action_error = None;
        self.kanban.confirm_delete = false;
        self.kanban.notice = None;
        let form = BoardForm {
            mode: BoardFormMode::Create,
            slug: None,
            slug_input: cx.new(|cx| {
                InputState::new(window, cx).placeholder(tr("看板标识"))
            }),
            name: cx.new(|cx| InputState::new(window, cx).placeholder(tr("看板名称"))),
            description: cx
                .new(|cx| InputState::new(window, cx).placeholder(tr("描述（可选）"))),
            workdir: cx
                .new(|cx| InputState::new(window, cx).placeholder(tr("默认项目目录（可选）"))),
            error: None,
            busy: false,
            confirm_archive: false,
        };
        form.name.focus_handle(cx).focus(window, cx);
        self.kanban.board_form = Some(form);
        cx.notify();
    }

    pub(super) fn open_kanban_board_edit(
        &mut self,
        board_slug: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if board_slug.is_empty() {
            return;
        }
        let summary = self
            .kanban
            .boards
            .iter()
            .find(|board| board.slug == board_slug)
            .cloned();
        let slug = board_slug.to_owned();
        let name = summary
            .as_ref()
            .and_then(|board| board.name.clone())
            .unwrap_or_default();
        let description = summary
            .as_ref()
            .and_then(|board| board.description.clone())
            .unwrap_or_default();
        let workdir = summary
            .as_ref()
            .and_then(|board| board.default_workdir.clone())
            .unwrap_or_default();
        self.kanban.create = None;
        self.kanban.edit = None;
        self.kanban.action_error = None;
        self.kanban.confirm_delete = false;
        self.kanban.notice = None;
        let form = BoardForm {
            mode: BoardFormMode::Edit,
            slug: Some(slug.clone()),
            slug_input: cx.new(|cx| {
                InputState::new(window, cx).default_value(slug.clone())
            }),
            name: cx.new(|cx| InputState::new(window, cx).default_value(name)),
            description: cx.new(|cx| InputState::new(window, cx).default_value(description)),
            workdir: cx.new(|cx| InputState::new(window, cx).default_value(workdir)),
            error: None,
            busy: false,
            confirm_archive: false,
        };
        form.name.focus_handle(cx).focus(window, cx);
        self.kanban.board_form = Some(form);
        cx.notify();
    }

    pub(super) fn close_kanban_board_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.kanban.board_form = None;
        self.focus_kanban_root(window, cx);
        cx.notify();
    }

    fn set_board_form_error(&mut self, message: &str, cx: &mut Context<Self>) {
        if let Some(form) = &mut self.kanban.board_form {
            form.error = Some(message.to_owned().into());
        }
        cx.notify();
    }

    pub(super) fn save_kanban_board_form(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &self.kanban.board_form else {
            return;
        };
        if form.busy {
            return;
        }
        let mode = form.mode;
        let name = form.name.read(cx).value().trim().to_owned();
        let slug_input = form.slug_input.read(cx).value().trim().to_owned();
        let description = form.description.read(cx).value().trim().to_owned();
        let workdir = form.workdir.read(cx).value().trim().to_owned();
        let slug = match mode {
            BoardFormMode::Create => match kanban_data::parse_board_slug(&slug_input) {
                Ok(slug) => slug,
                Err(error) => {
                    self.set_board_form_error(&error, cx);
                    return;
                }
            },
            BoardFormMode::Edit => form.slug.clone().unwrap_or_default(),
        };
        if slug.is_empty() {
            return;
        }
        if name.is_empty() {
            self.set_board_form_error(tr("请填写看板名称"), cx);
            return;
        }
        if !workdir.is_empty() && !workdir.starts_with('/') {
            self.set_board_form_error(tr("默认目录需要是绝对路径"), cx);
            return;
        }
        if let Some(form) = &mut self.kanban.board_form {
            form.busy = true;
            form.error = None;
        }
        match mode {
            BoardFormMode::Create => {
                let mut payload = json!({ "slug": slug, "name": name });
                if !description.is_empty() {
                    payload["description"] = json!(description);
                }
                if !workdir.is_empty() {
                    payload["default_workdir"] = json!(workdir);
                }
                self.kanban_write(
                    Method::POST,
                    kanban_data::boards_path(),
                    Some(payload),
                    false,
                    cx,
                    move |this, window, result, cx| match result {
                        Ok(value) => {
                            let created = value["board"]["slug"]
                                .as_str()
                                .filter(|slug| !slug.is_empty())
                                .unwrap_or(&slug)
                                .to_owned();
                            let created_label = value["board"]["name"]
                                .as_str()
                                .map(str::trim)
                                .filter(|name| !name.is_empty())
                                .map(str::to_owned)
                                .unwrap_or_else(|| created.clone());
                            this.kanban.board_form = None;
                            this.switch_kanban_board(&created, cx);
                            this.update_kanban_tab_meta(&created, &created_label, cx);
                            this.refresh_kanban_boards(cx);
                            this.focus_kanban_root(window, cx);
                        }
                        Err(error) => {
                            if let Some(form) = &mut this.kanban.board_form {
                                form.busy = false;
                                form.error = Some(error.to_string().into());
                            }
                        }
                    },
                );
            }
            BoardFormMode::Edit => {
                let payload = json!({
                    "name": name,
                    "description": description,
                    "default_workdir": workdir,
                });
                let path = kanban_data::board_meta_path(&slug);
                self.kanban_write(
                    Method::PATCH,
                    path,
                    Some(payload),
                    false,
                    cx,
                    move |this, window, result, cx| match result {
                        Ok(_) => {
                            this.kanban.board_form = None;
                            this.kanban.notice = Some(tr("已保存").into());
                            this.refresh_kanban_boards(cx);
                            this.refresh_kanban_board(cx);
                            this.focus_kanban_root(window, cx);
                        }
                        Err(error) => {
                            if let Some(form) = &mut this.kanban.board_form {
                                form.busy = false;
                                form.error = Some(error.to_string().into());
                            }
                        }
                    },
                );
            }
        }
    }

    pub(super) fn ask_archive_kanban_board(&mut self, cx: &mut Context<Self>) {
        if let Some(form) = &mut self.kanban.board_form {
            form.confirm_archive = true;
            form.error = None;
        }
        cx.notify();
    }

    pub(super) fn cancel_archive_kanban_board(&mut self, cx: &mut Context<Self>) {
        if let Some(form) = &mut self.kanban.board_form {
            form.confirm_archive = false;
        }
        cx.notify();
    }

    pub(super) fn archive_kanban_board(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &self.kanban.board_form else {
            return;
        };
        if form.busy {
            return;
        }
        let Some(slug) = form
            .slug
            .clone()
            .filter(|slug| !slug.is_empty() && slug != "default")
        else {
            return;
        };
        if let Some(form) = &mut self.kanban.board_form {
            form.busy = true;
            form.error = None;
            form.confirm_archive = false;
        }
        let path = kanban_data::board_meta_path(&slug);
        self.kanban_write(
            Method::DELETE,
            path,
            None,
            false,
            cx,
            move |this, window, result, cx| match result {
                Ok(_) => {
                    this.kanban.board_form = None;
                    this.kanban.slug = String::new();
                    this.kanban.board = None;
                    this.kanban.board_ready = false;
                    this.kanban.board_error = None;
                    this.kanban.board_loading = false;
                    this.clear_kanban_transient();
                    this.refresh_kanban_boards(cx);
                    this.refresh_kanban_board(cx);
                    this.focus_kanban_root(window, cx);
                    cx.notify();
                }
                Err(error) => {
                    if let Some(form) = &mut this.kanban.board_form {
                        form.busy = false;
                        form.error = Some(error.to_string().into());
                    }
                }
            },
        );
    }

    // ── 运行日志 ──────────────────────────────────────────────────────────────

    pub(super) fn load_kanban_log(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.kanban.selected.clone() else {
            return;
        };
        if self
            .kanban
            .log
            .as_ref()
            .is_some_and(|log| log.loading && log.task_id == id)
        {
            return;
        }
        let Some(gateway) = self.gateway.clone().filter(|_| self.out.is_some()) else {
            return;
        };
        self.kanban.log = Some(TaskLog {
            task_id: id.clone(),
            loading: true,
            data: None,
            error: None,
        });
        let identity = self.kanban.identity.clone();
        let slug = self.kanban.slug.clone();
        let path = kanban_data::log_path(&id);
        let task = self.runtime.spawn(async move {
            let mut params = board_params(&slug);
            params.push(("tail", "16384".to_owned()));
            let value = kanban_request(&gateway, Method::GET, &path, &params, None).await?;
            kanban_data::parse_log(&value)
        });
        cx.spawn(async move |view, cx| {
            let result = task.await.map_err(anyhow::Error::from).and_then(|result| result);
            let _ = view.update(cx, |this, cx| {
                if !Arc::ptr_eq(&this.kanban.identity, &identity)
                    || this.kanban.selected.as_deref() != Some(id.as_str())
                {
                    return;
                }
                this.kanban.log = Some(match result {
                    Ok(log) => TaskLog {
                        task_id: id,
                        loading: false,
                        data: Some(log),
                        error: None,
                    },
                    Err(error) => TaskLog {
                        task_id: id,
                        loading: false,
                        data: None,
                        error: Some(error.to_string().into()),
                    },
                });
                cx.notify();
            });
        })
        .detach();
    }
}
