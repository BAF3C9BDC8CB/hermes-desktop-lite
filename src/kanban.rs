//! 任务看板：状态机、网关请求与轮询。
//!
//! 数据来自网关的 kanban 插件 REST（`api/plugins/kanban/*`），经
//! `Gateway::api` 走本地票据鉴权；渲染在 `kanban_view.rs`。

use std::sync::Arc;
use std::time::Duration;

use gpui::{Context, SharedString, Task, Window};
use reqwest::Method;

use super::{
    Desktop,
    kanban_data::{self, Board, BoardSummary, Detail},
};

const POLL: Duration = Duration::from_secs(8);

#[derive(Default)]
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
    /// 最近一次看板数据到达的时间（本地秒）。
    pub refreshed_at: Option<f64>,
    identity: Arc<()>,
    board_request: u64,
    detail_request: u64,
    poll: Option<Task<()>>,
}

impl Desktop {
    pub(super) fn toggle_kanban(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.kanban.open {
            self.close_kanban(window, cx);
        } else {
            self.open_kanban(window, cx);
        }
    }

    /// Esc：先收起任务详情抽屉，再收起看板。
    pub(super) fn dismiss_kanban(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.kanban.selected.is_some() {
            self.close_kanban_task(cx);
        } else {
            self.close_kanban(window, cx);
        }
    }

    pub(super) fn open_kanban(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.kanban.open = true;
        self.workspace_focus.focus(window, cx);
        self.refresh_kanban_boards(cx);
        self.refresh_kanban_board(cx);
        self.start_kanban_poll(window, cx);
        cx.notify();
    }

    pub(super) fn close_kanban(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.kanban.open {
            return;
        }
        self.kanban.open = false;
        self.kanban.selected = None;
        self.kanban.detail = None;
        self.kanban.detail_ready = false;
        self.kanban.detail_loading = false;
        self.kanban.detail_error = None;
        self.kanban.poll = None;
        self.workspace_focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn select_kanban_board(&mut self, slug: &str, cx: &mut Context<Self>) {
        if self.kanban.slug == slug {
            return;
        }
        self.kanban.slug = slug.to_owned();
        self.kanban.board = None;
        self.kanban.board_ready = false;
        self.kanban.board_error = None;
        self.kanban.board_loading = false;
        self.kanban.selected = None;
        self.kanban.detail = None;
        self.kanban.detail_ready = false;
        self.kanban.detail_error = None;
        self.refresh_kanban_board(cx);
        cx.notify();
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
            let mut params: Vec<(&str, String)> = Vec::new();
            if !slug.is_empty() {
                params.push(("board", slug));
            }
            let value = gateway.api(Method::GET, &path, &params, None).await?;
            kanban_data::parse_board(&value)
        });
        cx.spawn(async move |view, cx| {
            let result = task.await.map_err(anyhow::Error::from).and_then(|result| result);
            let _ = view.update(cx, |this, cx| {
                if !Arc::ptr_eq(&this.kanban.identity, &identity) || this.kanban.board_request != request {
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

    pub(super) fn open_kanban_task(&mut self, id: &str, cx: &mut Context<Self>) {
        self.kanban.selected = Some(id.to_owned());
        self.kanban.detail = None;
        self.kanban.detail_ready = false;
        self.kanban.detail_error = None;
        self.refresh_kanban_detail(cx);
        cx.notify();
    }

    pub(super) fn close_kanban_task(&mut self, cx: &mut Context<Self>) {
        self.kanban.selected = None;
        self.kanban.detail = None;
        self.kanban.detail_ready = false;
        self.kanban.detail_loading = false;
        self.kanban.detail_error = None;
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
            let mut params: Vec<(&str, String)> = Vec::new();
            if !slug.is_empty() {
                params.push(("board", slug));
            }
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
                        this.refresh_kanban_boards(cx);
                        this.refresh_kanban_board(cx);
                        if this.kanban.selected.is_some() {
                            this.refresh_kanban_detail(cx);
                        }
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
}
