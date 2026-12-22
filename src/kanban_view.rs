//! 看板覆盖层与侧栏入口的渲染（含新建/编辑表单、状态流转、评论、删除）。
//!
//! 面板布局参照 `cron_view.rs`：头部（标题、看板切换、新建、刷新、关闭）、
//! 主体横向滚动的列与卡片、右侧抽屉（新建任务 / 任务详情 / 编辑任务）。

use gpui::{AnyElement, Context, Div, IntoElement, SharedString, Stateful, Window, div, prelude::*, px};

use crate::app::kanban::{BoardForm, BoardFormMode, KanbanCreate, KanbanEdit};
use crate::app::kanban_data::{
    BoardSummary, Column, Detail, Task, clock_label, column_color, elapsed_label, priority_label,
    running_clock, status_label, truncate_chars,
};
use crate::i18n::text as tr;
use crate::theme::{ink, rgb, rgba};
use gpui_component::scroll::{Scrollbar, ScrollbarMode};
use gpui_component::text::TextView;

use super::{
    ACCENT, CANVAS, DANGER, Desktop, INK, LINE, MUTED, SECONDARY, SELECTED, SURFACE, icon_button,
    icons, primary, svg_symbol, text_area, text_field,
};

const CARD_SUMMARY_CHARS: usize = 110;

impl Desktop {
    /// 侧栏底部「任务看板」折叠菜单：展开后列出所有看板，点击看板打开对应标签页。
    pub(super) fn kanban_sidebar(&self, cx: &mut Context<Self>) -> Div {
        let expanded = self.kanban_expanded();
        let active_board = self
            .kanban
            .open
            .then(|| self.kanban.slug.clone())
            .filter(|slug| !slug.is_empty());
        let running: u64 = self
            .kanban
            .boards
            .iter()
            .filter(|board| !board.archived)
            .map(|board| board.counts.get("running").copied().unwrap_or(0))
            .sum();
        let mut section = div().flex_none().px_2().pt_1().pb_2().flex().flex_col().child(
            div()
                .id("kanban-entry")
                .flex()
                .h(px(29.))
                .px_2()
                .items_center()
                .gap_2()
                .rounded(px(4.))
                .text_size(px(11.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(ink(ACCENT))
                .cursor_pointer()
                .hover(|style| style.bg(rgb(super::sidebar_view::SIDEBAR_HOVER)))
                .child(svg_symbol(icons::TASK_CHECK, 13., ACCENT))
                .child(div().flex_1().child(tr("任务看板")))
                .children((running > 0).then(|| {
                    div()
                        .px(px(5.))
                        .rounded(px(3.))
                        .bg(rgb(ACCENT))
                        .text_size(px(10.))
                        .line_height(px(15.))
                        .text_color(ink(SURFACE))
                        .child(running.to_string())
                }))
                .child(
                    div()
                        .id("kanban-entry-new-board")
                        .size(px(20.))
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .text_color(ink(MUTED))
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(SELECTED)).text_color(ink(INK)))
                        .tooltip(|window, cx| {
                            gpui_component::tooltip::Tooltip::new(tr("新建看板")).build(window, cx)
                        })
                        .child(svg_symbol(icons::PLUS, 12., MUTED))
                        .on_click(cx.listener(|this, _, window, cx| {
                            cx.stop_propagation();
                            if this.out.is_some() {
                                this.ensure_kanban_tab_open(window, cx);
                                this.open_kanban_board_create(window, cx);
                            }
                        })),
                )
                .child(svg_symbol(
                    if expanded {
                        icons::CHEVRON_DOWN
                    } else {
                        icons::CHEVRON_RIGHT
                    },
                    12.,
                    MUTED,
                ))
                .on_click(cx.listener(|this, _, _, cx| this.toggle_kanban_sidebar(cx))),
        );
        if !expanded {
            return section;
        }
        let boards = self.kanban.boards.clone();
        if boards.is_empty() {
            let status = if self.out.is_none() {
                tr("网关未连接")
            } else if self.kanban.boards_loading || !self.kanban.boards_ready {
                tr("正在读取任务看板…")
            } else if self.kanban.boards_error.is_some() {
                tr("看板列表读取失败")
            } else {
                tr("暂无看板")
            };
            return section.child(div().px_2().py_1().child(quiet(status)));
        }
        section = section.children(boards.iter().filter(|board| !board.archived).map(|board| {
            self.kanban_board_row(
                board,
                active_board.as_deref() == Some(board.slug.as_str()),
                cx,
            )
        }));
        section
    }

    fn kanban_board_row(
        &self,
        board: &BoardSummary,
        active: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let slug = board.slug.clone();
        let label = board.label();
        let click_label = label.clone();
        let add_slug = board.slug.clone();
        let add_label = label.clone();
        let settings_slug = board.slug.clone();
        let settings_label = label.clone();
        let running = board.counts.get("running").copied().unwrap_or(0);
        let ready = board.counts.get("ready").copied().unwrap_or(0);
        let total = board.total;
        div()
            .id(SharedString::from(format!("kanban-board-{}", board.slug)))
            .flex()
            .flex_none()
            .h(px(27.))
            .pl_4()
            .pr_2()
            .items_center()
            .gap_2()
            .rounded(px(4.))
            .text_size(px(11.5))
            .text_color(ink(if active { ACCENT } else { SECONDARY }))
            .when(active, |row| row.bg(rgb(SELECTED)))
            .hover(|style| style.bg(rgb(super::sidebar_view::SIDEBAR_HOVER)))
            .cursor_pointer()
            .child(div().flex_1().min_w_0().truncate().child(label))
            .when(ready + running > 0, |row| {
                row.child(
                    div()
                        .flex_none()
                        .text_size(px(10.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(ink(ACCENT))
                        .child((ready + running).to_string()),
                )
            })
            .when(ready + running == 0 && total > 0, |row| {
                row.child(
                    div()
                        .flex_none()
                        .text_size(px(10.))
                        .text_color(ink(MUTED))
                        .child(total.to_string()),
                )
            })
            .child(
                div()
                    .id(SharedString::from(format!(
                        "kanban-board-settings-{}",
                        board.slug
                    )))
                    .size(px(19.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .text_color(ink(MUTED))
                    .hover(|style| style.bg(rgb(SELECTED)).text_color(ink(INK)))
                    .tooltip(|window, cx| {
                        gpui_component::tooltip::Tooltip::new(tr("看板设置")).build(window, cx)
                    })
                    .child(svg_symbol(icons::SETTINGS, 11., MUTED))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        if this.out.is_some() {
                            this.open_kanban_board(
                                &settings_slug,
                                &settings_label,
                                window,
                                cx,
                            );
                            if this.kanban.open && this.kanban.slug == settings_slug {
                                this.open_kanban_board_edit(&settings_slug, window, cx);
                            }
                        }
                    })),
            )
            .child(
                div()
                    .id(SharedString::from(format!(
                        "kanban-board-add-task-{}",
                        board.slug
                    )))
                    .size(px(19.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .text_color(ink(MUTED))
                    .hover(|style| style.bg(rgb(SELECTED)).text_color(ink(INK)))
                    .tooltip(|window, cx| {
                        gpui_component::tooltip::Tooltip::new(tr("新建任务")).build(window, cx)
                    })
                    .child(svg_symbol(icons::PLUS, 11., MUTED))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        if this.out.is_some() {
                            this.open_kanban_board(&add_slug, &add_label, window, cx);
                            if this.kanban.open && this.kanban.slug == add_slug {
                                this.open_kanban_create(window, cx);
                            }
                        }
                    })),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_kanban_board(&slug, &click_label, window, cx)
            }))
    }

    /// 看板标签页的整页内容（替代原来的覆盖层弹窗）。
    pub(super) fn kanban_page(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id("kanban-page")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            // 与普通聊天页一致：有壁纸时主区域透明、透出后方图片；无壁纸时铺画布色。
            .when(!self.has_workspace_background(), |page| page.bg(rgb(CANVAS)))
            .relative()
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .child(self.kanban_body(window, cx))
                    .children(self.kanban_drawer(cx)),
            )
            .children(self.kanban_detail_modal(window, cx))
    }

    fn kanban_body(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let state = &self.kanban;
        if self.out.is_none() {
            return kanban_placeholder(tr("网关未连接")).into_any_element();
        }
        if let Some(error) = state.boards_error.clone().or(state.board_error.clone()) {
            return div()
                .size_full()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .child(kanban_error(error))
                .into_any_element();
        }
        if !state.board_ready && state.board.is_none() {
            return kanban_placeholder(tr("正在读取任务看板…")).into_any_element();
        }
        let Some(board) = &state.board else {
            return kanban_placeholder(tr("这个看板还没有数据")).into_any_element();
        };
        let all_empty = board.columns.iter().all(|column| column.tasks.is_empty());
        let now = board.now;
        div()
            .id("kanban-board-scroll")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_x_scroll()
            .flex()
            .items_start()
            .gap_2()
            .p_2()
            .children(
                board
                    .columns
                    .iter()
                    .map(|column| self.kanban_column(window, column, now, cx)),
            )
            .when(all_empty, |row| {
                row.child(
                    div()
                        .pl_2()
                        .pt_1()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(ink(MUTED))
                        .child(tr("这个看板还没有任务")),
                )
            })
            .into_any_element()
    }

    fn kanban_column(
        &self,
        window: &mut Window,
        column: &Column,
        now: f64,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let empty = column.tasks.is_empty();
        if self.kanban_column_collapsed(&column.name, empty) {
            return self.kanban_collapsed_column(column, cx);
        }
        let color = column_color(&column.name);
        let selected = self.kanban.selected.clone();
        let name = column.name.clone();
        let head_hover_bg = self.workspace_tint(0xf1f5f9, 0.72);
        let scroll_key = format!(
            "kanban-column-scroll:{}:{}",
            self.kanban.slug, column.name
        );
        let scroll = window
            .use_keyed_state(scroll_key, cx, |_, _| gpui::ScrollHandle::new())
            .read(cx)
            .clone();
        div()
            .id(SharedString::from(format!("kanban-col-wrap-{}", column.name)))
            .relative()
            .w(px(238.))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .rounded(px(5.))
            .bg(self.workspace_tint(0xf8fafc, 0.58))
            .child(
                div()
                    .id(SharedString::from(format!("kanban-col-head-{}", column.name)))
                    .flex_none()
                    .h(px(32.))
                    .rounded_t(px(5.))
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .hover(move |style| style.bg(head_hover_bg))
                    .tooltip(|window, cx| {
                        gpui_component::tooltip::Tooltip::new(tr("折叠该列")).build(window, cx)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_kanban_column(&name, empty, cx)
                    }))
                    .child(div().size(px(6.)).rounded_full().bg(rgb(color)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.5))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(ink(SECONDARY))
                            .child(status_label(&column.name).to_owned()),
                    )
                    .child(quiet(column.tasks.len().to_string()))
                    .child(svg_symbol(icons::BACK, 11., MUTED)),
            )
            .child(
                div()
                    .id(SharedString::from(format!("kanban-col-{}", column.name)))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_2()
                    .children(column.tasks.iter().map(|task| {
                        self.kanban_card(
                            task,
                            now,
                            selected.as_deref() == Some(task.id.as_str()),
                            cx,
                        )
                    })),
            )
            .child(
                Scrollbar::vertical(&scroll)
                    .id(SharedString::from(format!(
                        "kanban-column-scrollbar-{}",
                        column.name
                    )))
                    .mode(ScrollbarMode::Scrolling),
            )
    }

    /// 折叠的列：保留一条窄竖栏（状态点 + 竖排列名 + 计数），点击展开。
    fn kanban_collapsed_column(&self, column: &Column, cx: &mut Context<Self>) -> Stateful<Div> {
        let color = column_color(&column.name);
        let name = column.name.clone();
        let empty = column.tasks.is_empty();
        let count = column.tasks.len();
        let label = status_label(&column.name).to_owned();
        let chars = label
            .chars()
            .map(|ch| div().child(ch.to_string()))
            .collect::<Vec<_>>();
        let col_hover_bg = self.workspace_tint(0xf1f5f9, 0.72);
        div()
            .id(SharedString::from(format!(
                "kanban-col-collapsed-{}",
                column.name
            )))
            .flex_none()
            .w(px(40.))
            .h_full()
            .rounded(px(5.))
            .bg(self.workspace_tint(0xf8fafc, 0.58))
            .cursor_pointer()
            .hover(move |style| style.bg(col_hover_bg))
            .tooltip(|window, cx| {
                gpui_component::tooltip::Tooltip::new(tr("展开该列")).build(window, cx)
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_kanban_column(&name, empty, cx)
            }))
            .flex()
            .flex_col()
            .items_center()
            .gap_1()
            .py_2()
            .child(div().size(px(6.)).rounded_full().bg(rgb(color)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(1.))
                    .text_size(px(11.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(ink(SECONDARY))
                    .children(chars),
            )
            .child(
                div()
                    .text_size(px(10.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(if count > 0 {
                        rgb(color)
                    } else {
                        ink(MUTED)
                    })
                    .child(count.to_string()),
            )
            .child(div().flex_1())
            .child(svg_symbol(icons::CHEVRON_RIGHT, 11., MUTED))
    }

    fn kanban_card(
        &self,
        task: &Task,
        now: f64,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = task.id.clone();
        let mut meta = div().flex().items_center().flex_wrap().gap_1();
        if let Some(assignee) = task.assignee.as_deref().filter(|name| !name.is_empty()) {
            meta = meta.child(kanban_tag(assignee.to_owned(), 0xedf2fb, 0x3d5a80));
        }
        if let Some(priority) = priority_label(task.priority) {
            meta = meta.child(kanban_tag(priority, 0xfdf1e5, 0xa25a24));
        }
        if let Some(progress) = task.progress {
            meta = meta.child(kanban_tag(
                format!("{}/{}", progress.done, progress.total),
                0xedf7f0,
                0x2c7a52,
            ));
        }
        if let Some(clock) = running_clock(task, now) {
            meta = meta.child(kanban_tag(format!("⏱ {clock}"), 0xeaf6f1, 0x2f8f6a));
        }
        if let Some(warnings) = &task.warnings
            && warnings.count > 0
        {
            meta = meta.child(kanban_tag(
                crate::i18n::format_text!("⚠ {} 条警告", "⚠ {} warnings", warnings.count),
                0xfff3f2,
                0xb8605d,
            ));
        }
        if task.comment_count > 0 {
            meta = meta.child(kanban_tag(
                format!("💬 {}", task.comment_count),
                0xf1f4f9,
                0x5b6778,
            ));
        }
        if task.branches_links() > 0 {
            meta = meta.child(kanban_tag(
                format!("🔗 {}", task.branches_links()),
                0xf1f4f9,
                0x5b6778,
            ));
        }
        let summary = task.summary_preview(CARD_SUMMARY_CHARS);
        let card_bg = self.workspace_tint(SURFACE, 0.82);
        let hover_bg = self.workspace_tint(0xf1f5fc, 0.9);
        let selected_bg = self.workspace_tint(SELECTED, 0.85);
        div()
            .id(SharedString::from(format!("kanban-card-{}", task.id)))
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .rounded(px(5.))
            .bg(if selected { selected_bg } else { card_bg })
            .border_1()
            .border_color(rgb(if selected { ACCENT } else { LINE }))
            .cursor_pointer()
            .hover(move |style| style.bg(if selected { selected_bg } else { hover_bg }))
            .child(
                div()
                    .text_size(px(12.5))
                    .line_height(px(17.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(ink(INK))
                    .child(task.title.clone()),
            )
            .children(summary.map(|text| quiet(text).text_size(px(11.))))
            .child(meta)
            .child(quiet(task.id.clone()).text_size(px(10.)))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_kanban_task(&id, window, cx);
            }))
    }

    /// 右侧抽屉：看板管理 > 新建任务 > 编辑任务。卡片详情改为弹框（`kanban_detail_modal`）。
    fn kanban_drawer(&self, cx: &mut Context<Self>) -> Option<Div> {
        if let Some(form) = &self.kanban.board_form {
            return Some(self.kanban_board_form_drawer(form, cx));
        }
        if let Some(create) = &self.kanban.create {
            return Some(self.kanban_create_drawer(create, cx));
        }
        let edit = self.kanban.edit.as_ref()?;
        Some(self.kanban_edit_drawer(edit, cx))
    }

    fn kanban_drawer_frame(&self, title: &'static str, close: Stateful<Div>, body: Div) -> Div {
        div()
            .w(px(380.))
            .flex_none()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(rgb(LINE))
            .bg(self.workspace_tint(SURFACE, 0.86))
            .child(
                div()
                    .h(px(40.))
                    .px_3()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2()
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_size(px(12.))
                            .child(title),
                    )
                    .child(close),
            )
            .child(body)
    }

    fn kanban_create_drawer(&self, create: &KanbanCreate, cx: &mut Context<Self>) -> Div {
        let busy = create.busy;
        let body = div()
            .id("kanban-create-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_3()
            .flex()
            .flex_col()
            .gap_3()
            .child(kanban_field(
                tr("标题"),
                text_field(&create.title).disabled(busy),
            ))
            .child(kanban_field(
                tr("描述"),
                text_area(&create.body).disabled(busy),
            ))
            .child(kanban_field(
                tr("负责人"),
                text_field(&create.assignee).disabled(busy),
            ))
            .child(kanban_field(
                tr("优先级"),
                text_field(&create.priority).disabled(busy),
            ))
            .child(kanban_field(
                tr("初始列"),
                div().flex().items_center().flex_wrap().gap_1().children(
                    crate::app::kanban_data::CREATE_TARGETS.iter().map(|target| {
                        let key = *target;
                        kanban_choice_chip(status_label(key), create.target == key, !busy)
                            .id(SharedString::from(format!("kanban-create-target-{key}")))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !busy {
                                    this.set_kanban_create_target(key, cx);
                                }
                            }))
                    }),
                ),
            ))
            .children(create.error.clone().map(kanban_error));
        let footer = div()
            .flex_none()
            .flex()
            .justify_end()
            .gap_2()
            .p_2()
            .border_t_1()
            .border_color(rgb(LINE))
            .child(kanban_button(
                "kanban-create-cancel",
                tr("取消"),
                !busy,
                |this, window, cx| this.close_kanban_create(window, cx),
                cx,
            ))
            .child(
                primary(
                    "kanban-create-submit",
                    if busy { tr("正在创建…") } else { tr("创建") },
                    !busy,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if !this.kanban.create.as_ref().is_some_and(|create| create.busy) {
                        this.save_kanban_create(cx);
                    }
                })),
            );
        self.kanban_drawer_frame(
            tr("新建任务"),
            icon_button("close-kanban-create", icons::TAB_CLOSE, tr("关闭新建任务"))
                .on_click(cx.listener(|this, _, window, cx| this.close_kanban_create(window, cx))),
            div().flex().flex_col().flex_1().min_h_0().child(body).child(footer),
        )
    }

    fn kanban_edit_drawer(&self, edit: &KanbanEdit, cx: &mut Context<Self>) -> Div {
        let busy = edit.busy;
        let body = div()
            .id("kanban-edit-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_3()
            .flex()
            .flex_col()
            .gap_3()
            .child(kanban_field(
                tr("标题"),
                text_field(&edit.title).disabled(busy),
            ))
            .child(kanban_field(
                tr("描述"),
                text_area(&edit.body).disabled(busy),
            ))
            .child(kanban_field(
                tr("负责人"),
                text_field(&edit.assignee).disabled(busy),
            ))
            .child(kanban_field(
                tr("优先级"),
                text_field(&edit.priority).disabled(busy),
            ))
            .children(edit.error.clone().map(kanban_error));
        let footer = div()
            .flex_none()
            .flex()
            .justify_end()
            .gap_2()
            .p_2()
            .border_t_1()
            .border_color(rgb(LINE))
            .child(kanban_button(
                "kanban-edit-cancel",
                tr("取消"),
                !busy,
                |this, window, cx| this.close_kanban_edit(window, cx),
                cx,
            ))
            .child(
                primary(
                    "kanban-edit-submit",
                    if busy { tr("正在保存…") } else { tr("保存") },
                    !busy,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if !this.kanban.edit.as_ref().is_some_and(|edit| edit.busy) {
                        this.save_kanban_edit(cx);
                    }
                })),
            );
        self.kanban_drawer_frame(
            tr("编辑任务"),
            icon_button("close-kanban-edit", icons::TAB_CLOSE, tr("关闭编辑"))
                .on_click(cx.listener(|this, _, window, cx| this.close_kanban_edit(window, cx))),
            div().flex().flex_col().flex_1().min_h_0().child(body).child(footer),
        )
    }

    fn kanban_board_form_drawer(&self, form: &BoardForm, cx: &mut Context<Self>) -> Div {
        let busy = form.busy;
        let creating = form.mode == BoardFormMode::Create;
        let mut body = div()
            .id("kanban-board-form-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_3()
            .flex()
            .flex_col()
            .gap_3()
            .child(kanban_field(
                tr("名称"),
                text_field(&form.name).disabled(busy),
            ));
        if creating {
            body = body.child(kanban_field(
                tr("标识"),
                text_field(&form.slug_input).disabled(busy),
            ));
        } else {
            body = body.child(kanban_field(
                tr("标识"),
                quiet(form.slug.clone().unwrap_or_default()).text_size(px(12.)),
            ));
        }
        body = body
            .child(kanban_field(
                tr("描述"),
                text_field(&form.description).disabled(busy),
            ))
            .child(kanban_field(
                tr("默认目录"),
                text_field(&form.workdir).disabled(busy),
            ))
            .children(form.error.clone().map(kanban_error));
        if !creating
            && form
                .slug
                .as_deref()
                .is_some_and(|slug| !slug.is_empty() && slug != "default")
        {
            let mut archive_row = div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap_2()
                .child(kanban_button(
                    "kanban-archive-board",
                    tr("归档看板"),
                    !busy,
                    |this, _, cx| this.ask_archive_kanban_board(cx),
                    cx,
                ));
            if form.confirm_archive {
                archive_row = archive_row
                    .child(kanban_button(
                        "kanban-archive-confirm",
                        tr("确认归档"),
                        !busy,
                        |this, _, cx| this.archive_kanban_board(cx),
                        cx,
                    ))
                    .child(kanban_button(
                        "kanban-archive-cancel",
                        tr("取消"),
                        !busy,
                        |this, _, cx| this.cancel_archive_kanban_board(cx),
                        cx,
                    ));
            }
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .pt_2()
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .child(label_caption(tr("归档看板")))
                    .child(quiet(tr(
                        "看板会被归档而非清除，其任务和附件仍保留在磁盘上，可以恢复。",
                    )))
                    .child(archive_row),
            );
        }
        let footer = div()
            .flex_none()
            .flex()
            .justify_end()
            .gap_2()
            .p_2()
            .border_t_1()
            .border_color(rgb(LINE))
            .child(kanban_button(
                "kanban-board-cancel",
                tr("取消"),
                !busy,
                |this, window, cx| this.close_kanban_board_form(window, cx),
                cx,
            ))
            .child(
                primary(
                    "kanban-board-submit",
                    if creating {
                        if busy {
                            tr("正在创建…")
                        } else {
                            tr("创建看板")
                        }
                    } else if busy {
                        tr("正在保存…")
                    } else {
                        tr("保存")
                    },
                    !busy,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if !this
                        .kanban
                        .board_form
                        .as_ref()
                        .is_some_and(|form| form.busy)
                    {
                        this.save_kanban_board_form(cx);
                    }
                })),
            );
        self.kanban_drawer_frame(
            if creating {
                tr("新建看板")
            } else {
                tr("看板设置")
            },
            icon_button(
                "close-kanban-board-form",
                icons::TAB_CLOSE,
                tr("关闭看板设置"),
            )
            .on_click(cx.listener(|this, _, window, cx| this.close_kanban_board_form(window, cx))),
            div().flex().flex_col().flex_1().min_h_0().child(body).child(footer),
        )
    }

    /// 卡片详情弹框：居中浮层，点遮罩或 Esc 关闭。描述在下方默认折叠，评论与结果优先。
    fn kanban_detail_modal(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        if self.kanban.board_form.is_some()
            || self.kanban.create.is_some()
            || self.kanban.edit.is_some()
        {
            return None;
        }
        self.kanban.selected.as_ref()?;
        let viewport = window.viewport_size();
        let width = (viewport.width - px(48.)).min(px(720.)).max(px(300.));
        let height = (viewport.height - px(96.)).max(px(260.));
        let mut body = div()
            .id("kanban-detail-scroll")
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2()
            .p_4();
        if let Some(notice) = self.kanban.notice.clone() {
            body = body.child(kanban_notice(notice));
        }
        if let Some(error) = self.kanban.action_error.clone() {
            body = body.child(kanban_error(error));
        }
        if let Some(error) = self.kanban.detail_error.clone() {
            body = body.child(kanban_error(error));
        }
        if let Some(detail) = &self.kanban.detail {
            body = self.kanban_detail_sections(body, detail, window, cx);
        } else if self.kanban.detail_loading || !self.kanban.detail_ready {
            body = body.child(quiet(tr("正在读取任务详情…")));
        }
        let mut panel = div()
            .id("kanban-detail-modal")
            .w(width)
            .h(height)
            .flex()
            .flex_col()
            .rounded(px(10.))
            .border_1()
            .border_color(rgb(LINE))
            .bg(self.workspace_tint(SURFACE, 0.97))
            .shadow_lg()
            .overflow_hidden()
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .h(px(38.))
                    .px_3()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2()
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_size(px(12.))
                            .child(tr("任务详情")),
                    )
                    .child(
                        icon_button("close-kanban-task", icons::TAB_CLOSE, tr("关闭任务详情"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_kanban_task(window, cx)
                            })),
                    ),
            )
            .child(body);
        if let Some(comment) = &self.kanban.comment {
            let busy = self.kanban.comment_busy;
            panel = panel.child(
                div()
                    .flex_none()
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .p_2()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(ink(MUTED))
                            .child(tr("添加评论")),
                    )
                    .child(text_area(comment).disabled(busy))
                    .child(
                        div().flex().items_center().justify_end().child(
                            primary(
                                "kanban-comment-submit",
                                if busy { tr("正在发送…") } else { tr("发送评论") },
                                !busy,
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.add_kanban_comment(window, cx);
                            })),
                        ),
                    ),
            );
        }
        Some(
            div()
                .id("kanban-detail-backdrop")
                .absolute()
                .left_0()
                .right_0()
                .top_0()
                .bottom_0()
                .occlude()
                .bg(rgba(0x0f172a59))
                .flex()
                .items_center()
                .justify_center()
                .on_click(cx.listener(|this, _, window, cx| this.close_kanban_task(window, cx)))
                .child(panel),
        )
    }

    /// 详情抽屉顶部操作区：编辑/删除 + 移动到其它列。
    fn kanban_actions(&self, status: &str, cx: &mut Context<Self>) -> Div {
        let busy = self.kanban.action_busy;
        let mut moves = div().flex().items_center().flex_wrap().gap_1();
        for target in crate::app::kanban_data::ACTION_STATUSES {
            if target == status {
                continue;
            }
            moves = moves.child(
                kanban_choice_chip(status_label(target), false, !busy)
                    .id(SharedString::from(format!("kanban-move-{target}")))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.kanban.action_busy {
                            this.move_kanban_task(target, cx);
                        }
                    })),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_2()
            .flex_none()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(kanban_button(
                        "kanban-edit",
                        tr("编辑"),
                        !busy,
                        |this, window, cx| this.open_kanban_edit(window, cx),
                        cx,
                    ))
                    .child(kanban_button(
                        "kanban-delete",
                        tr("删除"),
                        !busy,
                        |this, _, cx| this.ask_delete_kanban_task(cx),
                        cx,
                    ))
                    .children(busy.then(|| quiet(tr("正在处理…")))),
            )
            .children(self.kanban.confirm_delete.then(|| {
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(quiet(tr("确认删除该任务？")))
                    .child(kanban_button(
                        "kanban-delete-confirm",
                        tr("确认删除"),
                        !busy,
                        |this, _, cx| this.delete_kanban_task(cx),
                        cx,
                    ))
                    .child(kanban_button(
                        "kanban-delete-cancel",
                        tr("取消"),
                        !busy,
                        |this, _, cx| this.cancel_delete_kanban_task(cx),
                        cx,
                    ))
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(label_caption(tr("移动到")))
                    .child(moves),
            )
    }

    fn kanban_detail_sections(
        &self,
        mut body: Stateful<Div>,
        detail: &Detail,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let task = &detail.task;
        let color = column_color(&task.status);
        let status = task.status.clone();
        body = body
            .child(
                div()
                    .text_size(px(15.))
                    .line_height(px(21.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(ink(INK))
                    .child(task.title.clone()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_1()
                    .child(kanban_tag(
                        format!("{} {}", tr("状态"), status_label(&status)),
                        0xedf2fb,
                        color,
                    ))
                    .children(
                        task.assignee
                            .as_deref()
                            .filter(|name| !name.is_empty())
                            .map(|assignee| {
                                kanban_tag(format!("@{}", assignee), 0xf1f4f9, 0x3d5a80)
                            }),
                    )
                    .children(
                        priority_label(task.priority)
                            .map(|priority| kanban_tag(priority, 0xfdf1e5, 0xa25a24)),
                    )
                    .children(task.progress.map(|progress| {
                        kanban_tag(
                            format!("{}/{}", progress.done, progress.total),
                            0xedf7f0,
                            0x2c7a52,
                        )
                    })),
            )
            .child(self.kanban_actions(&status, cx))
            .child(kanban_meta(tr("编号"), task.id.clone()))
            .child(kanban_meta(tr("创建"), clock_label(task.created_at)))
            .children(
                task.completed_at
                    .filter(|value| *value > 0.0)
                    .map(|at| kanban_meta(tr("完成"), clock_label(Some(at)))),
            )
            .children(
                task.assignee
                    .as_deref()
                    .filter(|name| !name.is_empty())
                    .map(|name| kanban_meta(tr("负责人"), name.to_owned())),
            )
            .children(
                task.workspace_kind
                    .as_deref()
                    .filter(|value| !value.is_empty())
                    .map(|kind| {
                        let text = match task.workspace_path.as_deref().filter(|p| !p.is_empty()) {
                            Some(path) => format!("{kind} · {path}"),
                            None => kind.to_owned(),
                        };
                        kanban_meta(tr("工作区"), text)
                    }),
            )
            .children(
                task.branch_name
                    .as_deref()
                    .filter(|name| !name.is_empty())
                    .map(|name| kanban_meta(tr("分支"), name.to_owned())),
            );
        // 先放结果与评论：这两块是卡片详情里最常看的内容。
        body = body.children(
            task.result
                .as_deref()
                .filter(|text| !text.trim().is_empty())
                .map(|text| {
                    kanban_section(
                        tr("结果"),
                        div().child(kanban_markdown(
                            SharedString::from(format!("kanban-result-{}", task.id)),
                            text,
                            window,
                        )),
                    )
                }),
        );
        if !detail.comments.is_empty() {
            let mut comments = div().flex().flex_col().gap_2();
            for (index, comment) in detail.comments.iter().enumerate() {
                comments = comments.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(quiet(comment.author.clone()))
                                .child(quiet(clock_label(Some(comment.created_at)))),
                        )
                        .child(kanban_markdown(
                            SharedString::from(format!("kanban-comment-{}-{index}", task.id)),
                            &comment.body,
                            window,
                        )),
                );
            }
            body = body.child(kanban_section(tr("评论"), comments));
        }
        body = body.children(
            task.latest_summary
                .as_deref()
                .filter(|text| !text.trim().is_empty())
                .map(|text| {
                    kanban_section(
                        tr("最近进展"),
                        div().child(kanban_markdown(
                            SharedString::from(format!("kanban-progress-{}", task.id)),
                            text,
                            window,
                        )),
                    )
                }),
        );
        if let Some(error) = task
            .last_failure_error
            .as_deref()
            .filter(|text| !text.trim().is_empty())
        {
            body = body.child(kanban_section(
                tr("最近失败"),
                div().child(kanban_error(error.to_owned())),
            ));
        }
        if !detail.runs.is_empty() {
            let mut runs = div().flex().flex_col().gap_1();
            for (index, run) in detail.runs.iter().take(5).enumerate() {
                let mut row = div().flex().flex_col().gap(px(2.)).child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(quiet(run.state_label()))
                        .children(
                            run.profile
                                .as_deref()
                                .filter(|name| !name.is_empty())
                                .map(|name| quiet(name.to_owned())),
                        )
                        .child(quiet(clock_label(run.started_at))),
                );
                if let Some(summary) = run
                    .summary
                    .as_deref()
                    .filter(|text| !text.trim().is_empty())
                {
                    row = row.child(kanban_markdown(
                        SharedString::from(format!("kanban-run-{}-{index}", task.id)),
                        &truncate_chars(summary, 400),
                        window,
                    ));
                }
                if let Some(error) = run.error.as_deref().filter(|text| !text.trim().is_empty()) {
                    row = row.child(kanban_error(error.to_owned()));
                }
                runs = runs.child(row);
            }
            body = body.child(kanban_section(tr("运行记录"), runs));
        }
        if !detail.links.parents.is_empty() || !detail.links.children.is_empty() {
            let mut links = div().flex().flex_col().gap_1();
            for parent in &detail.links.parents {
                links = links.child(kanban_meta(tr("上级"), detail.link_title(parent)));
            }
            for child in &detail.links.children {
                links = links.child(kanban_meta(tr("下级"), detail.link_title(child)));
            }
            body = body.child(kanban_section(tr("依赖关系"), links));
        }
        body = body.child(self.kanban_log_section(&task.id, cx));
        if !detail.events.is_empty() {
            let mut events = div().flex().flex_col().gap_1();
            for event in detail.events.iter().rev().take(10) {
                events = events.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(quiet(event.kind.clone()))
                        .child(quiet(clock_label(Some(event.created_at)))),
                );
            }
            body = body.child(kanban_section(tr("事件"), events));
        }
        if task.status == "running"
            && let Some(elapsed) = elapsed_label(task.started_at, 0.0)
        {
            body = body.child(kanban_meta(tr("已运行"), elapsed));
        }
        body = body.children(
            task.body
                .as_deref()
                .filter(|text| !text.trim().is_empty())
                .map(|text| self.kanban_description_section(&task.id, text, window, cx)),
        );
        body
    }

    /// 描述区：默认折叠（多为 AI 自动生成的任务说明），点标题行展开后按 Markdown 渲染。
    fn kanban_description_section(
        &self,
        task_id: &str,
        text: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let open = self.kanban.detail_body_open;
        let section = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap_1()
            .pt_2()
            .border_t_1()
            .border_color(rgb(LINE))
            .child(
                div()
                    .id(SharedString::from(format!("kanban-description-{task_id}")))
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(11.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(ink(MUTED))
                            .child(tr("描述")),
                    )
                    .child(quiet(if open { tr("收起") } else { tr("展开") }))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_kanban_description(cx))),
            );
        if open {
            section.child(kanban_markdown(
                SharedString::from(format!("kanban-body-{task_id}")),
                text,
                window,
            ))
        } else {
            section.child(quiet(kanban_prose_preview(text, 72)))
        }
    }

    /// 详情抽屉里的「运行日志」区：按需加载 worker 的 stdout/stderr 尾部。
    fn kanban_log_section(&self, task_id: &str, cx: &mut Context<Self>) -> Div {
        let (loading, error, data) = match self
            .kanban
            .log
            .as_ref()
            .filter(|log| log.task_id == task_id)
        {
            Some(log) => (log.loading, log.error.clone(), log.data.clone()),
            None => (false, None, None),
        };
        let mut section = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap_1()
            .pt_2()
            .border_t_1()
            .border_color(rgb(LINE))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(ink(MUTED))
                            .child(tr("运行日志")),
                    )
                    .child(div().flex_1())
                    .child(kanban_button(
                        "kanban-load-log",
                        if data.is_some() {
                            tr("刷新日志")
                        } else {
                            tr("读取日志")
                        },
                        !loading,
                        |this, _, cx| this.load_kanban_log(cx),
                        cx,
                    )),
            );
        if loading {
            section = section.child(quiet(tr("正在读取日志…")));
        } else if let Some(error) = error {
            section = section.child(kanban_error(error));
        } else if let Some(data) = data {
            if !data.exists || data.content.trim().is_empty() {
                section = section.child(quiet(tr("还没有运行日志（任务尚未执行过）")));
            } else {
                let total_lines = data.content.lines().count();
                let lines: Vec<String> = data
                    .content
                    .lines()
                    .skip(total_lines.saturating_sub(400))
                    .map(|line| {
                        if line.is_empty() {
                            " ".to_owned()
                        } else {
                            line.to_owned()
                        }
                    })
                    .collect();
                let meta = if data.truncated {
                    crate::i18n::format_text!(
                        "仅末尾 {} 字节 · {} 行",
                        "Tail {} bytes · {} lines",
                        data.size_bytes,
                        total_lines
                    )
                } else {
                    crate::i18n::format_text!(
                        "{} 字节 · {} 行",
                        "{} bytes · {} lines",
                        data.size_bytes,
                        total_lines
                    )
                };
                section = section.child(quiet(meta)).child(
                    div()
                        .id("kanban-log-box")
                        .h(px(180.))
                        .min_w_0()
                        .overflow_y_scroll()
                        .overflow_x_scroll()
                        .rounded(px(4.))
                        .border_1()
                        .border_color(rgb(LINE))
                        .bg(rgb(0xf7f9fc))
                        .p_2()
                        .flex()
                        .flex_col()
                        .font_family(crate::theme::code_family())
                        .text_size(px(10.5))
                        .line_height(px(14.))
                        .text_color(ink(SECONDARY))
                        .children(lines.into_iter().map(|line| {
                            div().whitespace_nowrap().child(line)
                        })),
                );
            }
        }
        section
    }
}

fn kanban_button(
    id: &'static str,
    label: &'static str,
    enabled: bool,
    action: impl Fn(&mut Desktop, &mut Window, &mut Context<Desktop>) + 'static,
    cx: &mut Context<Desktop>,
) -> Stateful<Div> {
    super::control(id, label)
        .bg(rgb(SURFACE))
        .border_1()
        .border_color(rgb(LINE))
        .when(!enabled, |button| button.opacity(0.55).cursor_default())
        .on_click(cx.listener(move |this, _, window, cx| {
            if enabled {
                action(this, window, cx);
            }
        }))
}

/// 可选中的小胶囊（用于「初始列」「移动到」等）。
fn kanban_choice_chip(label: impl Into<SharedString>, selected: bool, enabled: bool) -> Div {
    div()
        .flex_none()
        .px_2()
        .h(px(22.))
        .flex()
        .items_center()
        .rounded(px(4.))
        .border_1()
        .border_color(rgb(if selected { ACCENT } else { LINE }))
        .bg(rgb(if selected { SELECTED } else { SURFACE }))
        .text_size(px(11.))
        .text_color(ink(if !enabled {
            MUTED
        } else if selected {
            ACCENT
        } else {
            SECONDARY
        }))
        .when(enabled, |chip| chip.cursor_pointer())
        .when(enabled, |chip| chip.hover(|style| style.bg(rgb(0xeff2f8))))
        .when(!enabled, |chip| chip.opacity(0.55))
        .child(label.into())
}

fn kanban_field(label: &'static str, child: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(label_caption(label))
        .child(child)
}

fn label_caption(label: &'static str) -> Div {
    div()
        .text_size(px(11.))
        .text_color(ink(MUTED))
        .child(label)
}

fn kanban_tag(label: impl Into<SharedString>, background: u32, color: u32) -> Div {
    div()
        .flex_none()
        .px(px(5.))
        .py(px(1.))
        .rounded(px(3.))
        .bg(rgb(background))
        .text_size(px(10.))
        .line_height(px(14.))
        .text_color(ink(color))
        .child(label.into())
}

fn kanban_meta(label: &'static str, value: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .flex()
        .items_start()
        .gap_2()
        .child(quiet(label).w(px(64.)).flex_none())
        .child(
            div()
                .min_w_0()
                .flex_1()
                .text_size(px(11.5))
                .line_height(px(16.))
                .text_color(ink(SECONDARY))
                .child(value.into()),
        )
}

fn kanban_section(title: &'static str, content: Div) -> Div {
    div()
        .flex_none()
        .flex()
        .flex_col()
        .gap_1()
        .pt_2()
        .border_t_1()
        .border_color(rgb(LINE))
        .child(
            div()
                .text_size(px(11.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(ink(MUTED))
                .child(title),
        )
        .child(content)
}

/// 看板里的说明性文本（结果 / 评论 / 描述 / 进展）按 Markdown 渲染，
/// 与聊天消息共用同一套 `TextView` 样式、表格与代码块处理。
fn kanban_markdown(id: SharedString, text: &str, window: &Window) -> AnyElement {
    let source: SharedString = super::chat_markdown::render_prose_fences(text)
        .into_owned()
        .into();
    super::styled_markdown(TextView::markdown(id, source), false, px(12.5), window)
}

/// 折叠态描述只显示首行摘要，避免整段 AI 生成的说明占满弹框。
fn kanban_prose_preview(text: &str, limit: usize) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    let line = line.trim_start_matches(['#', '>', '-', '*', ' ', '\t']);
    truncate_chars(line, limit)
}

fn quiet(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(11.))
        .line_height(px(16.))
        .text_color(ink(MUTED))
        .child(text.into())
}

fn kanban_error(text: impl Into<SharedString>) -> Div {
    quiet(text)
        .text_color(ink(DANGER))
        .bg(rgb(0xfff3f2))
        .rounded(px(4.))
        .px_2()
        .py_1()
}

fn kanban_notice(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(11.))
        .line_height(px(16.))
        .text_color(ink(0x2c7a52))
        .bg(rgb(0xedf7f0))
        .rounded(px(4.))
        .px_2()
        .py_1()
        .child(text.into())
}

fn kanban_placeholder(text: &'static str) -> Div {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .child(quiet(text))
}
