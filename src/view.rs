use crate::theme::{ink, ink_alpha, rgb, rgba};

use crate::i18n::text as tr;

use std::sync::Arc;

use crate::{
    AcceptCompletion, CloseCompletion, CloseFiles, CloseQueueEdit, CloseReview, CloseRewrite,
    DeferClarify, NextCompletion, PreviousCompletion, SaveQueueEdit, SubmitClarify, SubmitRewrite,
    ToggleFiles, ToggleReview, ToggleSettings,
};
use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, Utc};
use gpui::{
    AnyElement, ClipboardItem, Context, Div, ExternalPaths, Focusable, IntoElement,
    ListSizingBehavior, ObjectFit, Render, SharedString, Window, div, list, prelude::*, px,
};
use gpui_component::{
    Sizable,
    button::{Button, ButtonVariants},
    input::{Paste, Textarea},
    scroll::Scrollbar,
    text::{TextView, TextViewStyle},
    tooltip::Tooltip,
};

use super::{
    Desktop,
    attachment_ops::{file_name, leading_file_refs},
    media_view::TranscriptImages,
    pane_layout::{DIVIDER, Pane, start_window_drag, toggle_maximized, workspace_dialog_size},
    remote_refs::{
        ReplyLink, ReplyPart, gateway_path, preserve_chat_breaks, reply_files, reply_links,
        scoped_path,
    },
    rewrite::RewriteKind,
    tool_view::{tool_row, tool_run},
    transcript_text::{RowText, TranscriptText},
};

#[path = "agents_view.rs"]
mod agents_view;
#[path = "cron_view.rs"]
mod cron_view;
#[path = "kanban_view.rs"]
mod kanban_view;
#[path = "model_picker_view.rs"]
mod model_picker_view;
#[path = "profile_editor_view.rs"]
mod profile_editor_view;
#[path = "projects_view.rs"]
mod projects_view;
#[path = "sidebar_list.rs"]
mod sidebar_list;
#[path = "sidebar_tree.rs"]
mod sidebar_tree;
#[path = "sidebar_view.rs"]
mod sidebar_view;
pub(super) use sidebar_list::SidebarList;
#[path = "chat_markdown.rs"]
mod chat_markdown;
#[path = "composer_status.rs"]
mod composer_status;
#[path = "composer_controls.rs"]
mod composer_controls;
#[path = "composer_tools.rs"]
mod composer_tools;
#[path = "tab_view.rs"]
mod tab_view;
use crate::{
    CloseChatTab, CloseImagePreview, ClosePalette, CloseSettings, CloseTranscriptFind,
    CommitPalette, FocusTurnRail, NewChat, NextChatTab, NextPalette, NextPreviewImage,
    NextTranscriptHit, OpenTranscriptFind, PreviousChatTab, PreviousPalette, PreviousPreviewImage,
    PreviousTranscriptHit, ReopenChatTab, SendMessage, TogglePalette, icons,
    media::{Message, is_image_file},
    session::{Prompt, Row, SessionTarget, Summary},
    style::{
        ACCENT, CONVERSATION_INK, INK, MESSAGE_INSET, MUTED, PARAGRAPH_GAP, SECONDARY,
        TRANSCRIPT_INSET, UI_TEXT_SIZE, conversation_font, interface_font,
    },
};

const LINE: u32 = 0xe4e7ed;
pub(super) const CANVAS: u32 = 0xfdfdfd;
const RAIL: u32 = 0xfefefe;
pub(super) const SURFACE: u32 = 0xffffff;
pub(super) const SELECTED: u32 = 0xe2e9f7;
pub(super) const DANGER: u32 = 0x9d3c32;
const UNREAD: u32 = 0x179f8b;
const USER_MESSAGE_BACKGROUND: u32 = 0xf0f6fd;
const USER_MESSAGE_BORDER: u32 = 0xd5e3f3;
const COMPOSER_LINE_HEIGHT: f32 = 20.;

pub(super) fn control(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
) -> gpui::Stateful<Div> {
    control_base(id, label).hover(|style| style.bg(rgb(SELECTED)).text_color(ink(INK)))
}

fn control_base(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .h(px(28.))
        .px_2()
        .rounded(px(5.))
        .text_size(px(12.))
        .text_color(ink(MUTED))
        .cursor_pointer()
        .child(label.into())
}

/// Form text field: a comfortable height, soft corners and the surface
/// colour, so forms read as forms instead of thin outlined strips. Focus is
/// shown by the theme's accent border (the outer ring is off app-wide).
pub(super) fn text_field(
    state: &gpui::Entity<gpui_component::input::InputState>,
) -> gpui_component::input::Input {
    gpui_component::input::Input::new(state)
        .h(px(FIELD_HEIGHT))
        .px(px(10.))
        .rounded(px(FIELD_RADIUS))
        .text_size(px(13.))
        .bg(rgb(SURFACE))
}

/// Multi-line counterpart of [`text_field`].
pub(super) fn text_area(
    state: &gpui::Entity<gpui_component::input::TextareaState>,
) -> gpui_component::input::Textarea {
    Textarea::new(state)
        .px(px(10.))
        .py(px(8.))
        .rounded(px(FIELD_RADIUS))
        .text_size(px(13.))
        .bg(rgb(SURFACE))
}

const FIELD_HEIGHT: f32 = 34.;
const FIELD_RADIUS: f32 = 8.;

pub(super) fn primary(id: &'static str, label: &'static str, enabled: bool) -> gpui::Stateful<Div> {
    control_base(id, label)
        .px_3()
        .bg(if enabled {
            crate::theme::primary()
        } else {
            rgb(LINE)
        })
        .text_color(ink(if enabled { SURFACE } else { MUTED }))
        .hover(move |style| {
            style
                .bg(rgb(if enabled { 0x214ab0 } else { LINE }))
                .text_color(ink(if enabled { SURFACE } else { MUTED }))
        })
}

fn caption(label: &'static str) -> Div {
    div().text_size(px(11.)).text_color(ink(MUTED)).child(label)
}

pub(super) fn panel() -> Div {
    div()
        .bg(rgb(SURFACE))
        .border_1()
        .border_color(rgb(LINE))
        .rounded(px(8.))
}

pub(super) fn symbol(asset: &'static str, size: f32) -> Div {
    svg_symbol(asset, size, MUTED)
}

pub(super) fn svg_symbol(asset: &'static str, size: f32, color: u32) -> Div {
    div()
        .size(px(size))
        .flex_none()
        .child(gpui::svg().path(asset).size_full().text_color(ink(color)))
}

fn upload_card(upload: &crate::upload_progress::Display, cx: &mut Context<Desktop>) -> gpui::Stateful<Div> {
    use crate::upload_progress::{Stage, size_label};
    use gpui_component::progress::Progress;

    let stage = *upload.state.borrow();
    let (status, detail, percent) = match stage {
        Stage::Preparing => (tr("正在准备附件"), String::new(), None),
        Stage::Sending { sent, total, .. } => {
            let percent = (total > 0).then(|| (sent as f64 / total as f64 * 100.).min(99.9) as f32);
            let size = format!("{} / {}", size_label(sent), size_label(total));
            let pace = stage.speed_label();
            let detail = pace.map_or_else(|| size.clone(), |speed| format!("{size} · {speed}"));
            let status = if stage.waiting_for_network() {
                tr("等待网络")
            } else {
                tr("正在上传")
            };
            (status, detail, percent)
        }
        Stage::Awaiting { bytes } => (tr("确认中"), size_label(bytes), None),
    };

    let label = if let Some(value) = percent.filter(|_| !stage.waiting_for_network()) {
        format!("{}%", value.floor() as u32)
    } else {
        status.to_owned()
    };
    let name = file_name(&upload.path);
    let cancel_path = upload.path.clone();
    let icon = if is_image_file(&upload.path) {
        icons::PHOTO
    } else {
        icons::FILE
    };
    let muted = percent.is_none() || stage.waiting_for_network();

    div()
        .id("upload-file-card")
        .relative()
        .w(px(272.))
        .max_w_full()
        .min_w_0()
        .rounded(px(6.))
        .border_1()
        .border_color(ink(ACCENT).alpha(0.22))
        .bg(ink(ACCENT).alpha(0.055))
        .px_2()
        .py(px(6.))
        .flex()
        .flex_col()
        .gap(px(5.))
        .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
        .child(
            div()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(7.))
                .pr(px(17.))
                .child(div().flex_none().child(svg_symbol(icon, 15., ACCENT)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .text_size(px(11.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_color(ink(INK))
                                        .child(file_name(&upload.path)),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .text_color(ink(if muted { MUTED } else { ACCENT }))
                                        .child(label),
                                ),
                        )
                        .child(
                            div()
                                .h(px(14.))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.))
                                .text_size(px(10.))
                                .text_color(ink(MUTED))
                                .child(div().min_w_0().truncate().child(detail))
                                .when(upload.count > 1, |row| {
                                    row.child(
                                        div()
                                            .flex_none()
                                            .child(format!("{}/{}", upload.number, upload.count)),
                                    )
                                }),
                        ),
                ),
        )
        .child(
            Progress::new("attachment-upload-progress")
                .with_size(px(2.))
                .color(ink(ACCENT).alpha(if muted { 0.55 } else { 0.9 }))
                .accessibility_label(status)
                .value(percent.unwrap_or_default())
                .loading(percent.is_none()),
        )
        .child(
            icon_button("cancel-upload", icons::TAB_CLOSE, tr("取消上传"))
                .absolute()
                .right(px(4.))
                .top(px(2.))
                .size(px(17.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.remove_file(&cancel_path, cx);
                })),
        )
}

fn status_item(icon: &'static str, label: impl Into<SharedString>, icon_color: u32) -> Div {
    div()
        .h(px(20.))
        .min_w_0()
        .px_1()
        .flex()
        .items_center()
        .gap(px(4.))
        .child(svg_symbol(icon, 12., icon_color))
        .child(div().min_w_0().truncate().child(label.into()))
}

pub(super) fn icon_button(
    id: &'static str,
    glyph: &'static str,
    label: &'static str,
) -> gpui::Stateful<Div> {
    icon_button_base(id, glyph, label)
        .cursor_pointer()
        .hover(|style| style.bg(rgb(SELECTED)).text_color(ink(INK)))
}

fn icon_button_base(
    id: &'static str,
    glyph: &'static str,
    label: &'static str,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .size(px(23.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .text_color(ink(MUTED))
        .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
        .child(symbol(glyph, 13.))
}

fn message_icon_button(
    id: &'static str,
    asset: &'static str,
    label: &'static str,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .size(px(22.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .text_color(ink(MUTED))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(0xf0f3f7)).text_color(ink(INK)))
        .tooltip(move |window, cx| {
            Tooltip::new(label)
                .bg(rgb(0x292e35))
                .text_color(ink(0xffffff))
                .border_0()
                .shadow_none()
                .rounded(px(5.))
                .text_size(px(12.))
                .px_2()
                .py(px(4.))
                .build(window, cx)
        })
        .child(symbol(asset, 14.))
}

fn message_rewrite_action(
    kind: RewriteKind,
    index: usize,
    session: &str,
    entity: &gpui::Entity<Desktop>,
    app: &gpui::App,
) -> Option<gpui::Stateful<Div>> {
    if !entity.read(app).can_rewrite(session, index, kind) {
        return None;
    }
    let key = session.to_owned();
    let weak = entity.downgrade();
    let (id, icon, label) = match kind {
        RewriteKind::Edit => ("edit-message", icons::PENCIL, tr("编辑消息")),
        RewriteKind::Retry => ("retry-answer", icons::REFRESH, tr("重新生成答复")),
    };
    Some(
        message_icon_button(id, icon, label).on_click(move |_, window, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.open_rewrite(&key, index, kind, window, cx)
            });
        }),
    )
}

fn local_day(timestamp: i64) -> Option<NaiveDate> {
    let time = DateTime::<Utc>::from_timestamp(timestamp, 0)?;
    Some((time.with_timezone(&Local) - Duration::hours(4)).date_naive())
}

fn session_date_group(timestamp: i64, today: NaiveDate) -> String {
    let Some(day) = (timestamp > 0).then(|| local_day(timestamp)).flatten() else {
        return String::new();
    };
    let elapsed = (today - day).num_days();
    let weekday = i64::from(today.weekday().num_days_from_monday());
    let month = [
        tr("一月"),
        tr("二月"),
        tr("三月"),
        tr("四月"),
        tr("五月"),
        tr("六月"),
        tr("七月"),
        tr("八月"),
        tr("九月"),
        tr("十月"),
        tr("十一月"),
        tr("十二月"),
    ][day.month0() as usize];
    let label = match elapsed {
        i64::MIN..=0 => tr("今天早些时候"),
        1 => tr("昨天"),
        n if n <= weekday => tr("本周早些时候"),
        n if n <= weekday + 7 => tr("上周"),
        _ if day.year() == today.year() && day.month() == today.month() => tr("本月早些时候"),
        _ if day.year() == today.year() => month,
        _ => return crate::i18n::format_text!("{}年{month}", "{} {month}", day.year()),
    };
    label.into()
}

fn recent_session_cutoff(rows: &[&Summary], today: NaiveDate) -> i64 {
    let mut best = None;
    for (index, pair) in rows.windows(2).enumerate() {
        let gap = pair[0].updated_at - pair[1].updated_at;
        if gap >= 1_800 {
            let score = (((index + 1) as f64) / 5.).ln().abs();
            if best.is_none_or(|(_, old_score, _)| score < old_score) {
                best = Some((index, score, gap > 28_800));
            }
        }
        if gap > 28_800 {
            break;
        }
    }
    match best {
        Some((index, _, true))
            if session_date_group(rows[0].updated_at, today)
                == session_date_group(rows[index + 1].updated_at, today) =>
        {
            i64::MAX
        }
        Some((index, _, _)) => rows[index].updated_at,
        None => i64::MIN,
    }
}

fn gateway_illustration(framing: ObjectFit) -> impl IntoElement {
    static ART: std::sync::LazyLock<std::sync::Arc<gpui::Image>> = std::sync::LazyLock::new(|| {
        std::sync::Arc::new(gpui::Image::from_bytes(
            gpui::ImageFormat::Png,
            include_bytes!("../assets/gateway-illustration.png").to_vec(),
        ))
    });
    gpui::img(ART.clone()).size_full().object_fit(framing)
}

// Reuse transcript layout and paint during pet-only frames. Desktop changes
// and interactions inside the list invalidate the transcript normally.
pub(super) struct ChatTranscript {
    owner: gpui::WeakEntity<Desktop>,
    stopwatch_tick: Option<gpui::Task<()>>,
}

impl ChatTranscript {
    pub(super) fn new(owner: &gpui::Entity<Desktop>, cx: &mut Context<Self>) -> Self {
        cx.observe(owner, |_, _, cx| cx.notify()).detach();
        Self { owner: owner.downgrade(), stopwatch_tick: None }
    }
}

impl Render for ChatTranscript {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (content, ticking) = self
            .owner
            .update(cx, |owner, cx| {
                owner.trim_hidden_thumbnails(cx);
                let ticking = owner.selected.as_ref().and_then(|key| owner.sessions.get(key))
                    .is_some_and(|session| session.running && (
                        session.clock.has_running_tools() ||
                        (!owner.hide_reasoning && session.clock.reasoning_start().is_some())
                    ));
                (Some(owner.transcript(window, cx)), ticking)
            })
            .unwrap_or_default();
        if !ticking {
            self.stopwatch_tick = None;
        } else if self.stopwatch_tick.is_none() {
            self.stopwatch_tick = Some(cx.spawn(async |view, cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(33)).await;
                let _ = view.update(cx, |this, cx| {
                    this.stopwatch_tick = None;
                    cx.notify();
                });
            }));
        }
        div()
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .children(crate::ambience::enabled().then(crate::ambience::transcript_root))
            .children(content)
    }
}

impl Render for Desktop {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.schedule_cache_tick(cx);
        self.sync_mcp_scope(window, cx);
        self.announce_desktop(cx);
        self.sync_provider_scope(window, cx);
        self.sync_skills_scope(window, cx);
        self.sync_work_skill(cx);
        self.sync_toolsets_scope(window, cx);
        self.sync_messaging_scope(window, cx);
        let winter = self.ambient_effect().is_some();
        crate::ambience::set_thinking(
            self.selected
                .as_ref()
                .and_then(|key| self.sessions.get(key))
                .is_some_and(|session| session.running),
        );
        let question_overlay = self.question_overlay(window, cx);
        let asking = question_overlay.is_some();
        let rewriting = self.rewrite_editor.is_some();
        let connecting = self.gateway.is_none() || self.login_url.is_some();
        let show_sidebar = self.sidebar_open && !self.control_panel_open() && !connecting;
        if show_sidebar {
            self.refresh_sidebar_layout();
        }
        let sidebar = show_sidebar.then(|| self.sidebar(window, cx));
        let divider = sidebar.is_some().then(|| {
            self.pane_divider(Pane::Sessions, cx)
                .bg(self.workspace_tint(CANVAS, 0.18))
        });
        let settings = connecting.then(|| self.gateway_settings(window, cx));
        let showing_chat = !connecting;
        let kanban_tab = showing_chat && self.active_tab_is_kanban();
        let room = (showing_chat && !kanban_tab)
            .then(|| self.active_room())
            .flatten();
        if let Some(room) = &room {
            self.ensure_room_composer(room, window, cx);
        }
        self.sync_screens(room.as_deref(), cx);
        let chat_header = (showing_chat && !kanban_tab)
            .then(|| room.is_none().then(|| self.bot_chat_header(cx)).flatten())
            .flatten();
        let content = showing_chat.then(|| {
            if kanban_tab {
                self.kanban_page(window, cx).into_any_element()
            } else {
                match &room {
                    Some(room) => self.room_main(room, window, cx).into_any_element(),
                    None => self
                        .chat_transcript
                        .clone()
                        .cached(gpui::StyleRefinement::default().flex_1().min_h_0().min_w_0())
                        .into_any_element(),
                }
            }
        });
        let composer = (showing_chat && !kanban_tab).then(|| match &room {
            Some(room) => self.room_composer(room, window, cx),
            None => self.composer_panel(window, cx),
        });
        let pet_layer =
            (showing_chat && !self.control_panel_open() && !kanban_tab).then(|| self.pane_pet.clone());
        #[cfg(windows)]
        let work_panel = match (self.control_status(cx), self.work_panel(window, cx)) {
            (Some(status), Some(panel)) => Some(div().flex_none().flex().flex_col().child(status).child(panel)),
            (status, panel) => status.or(panel),
        };
        #[cfg(not(windows))]
        let work_panel: Option<Div> = None;
        let snow_on = |surface| winter.then(|| crate::ambience::anchor(surface));
        let page = div()
            .id("desktop")
            .relative()
            .track_focus(&self.workspace_focus)
            .on_mouse_move(
                cx.listener(|this, event: &gpui::MouseMoveEvent, window, cx| {
                    this.voice_fan_pointer(event.position, window, cx);
                    if let Some(start) = this.maximized_drag {
                        let delta = event.position - start;
                        if event.pressed_button != Some(gpui::MouseButton::Left) {
                            this.maximized_drag = None;
                        } else if delta.x.abs() >= px(4.) || delta.y.abs() >= px(4.) {
                            this.maximized_drag = None;
                            start_window_drag(window);
                        }
                    }
                    this.move_pane(event, window, cx);
                }),
            )
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.maximized_drag = None;
                    this.finish_pane_resize(cx);
                }),
            )
            .on_mouse_up_out(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.maximized_drag = None;
                    this.finish_pane_resize(cx);
                }),
            )
            .key_context(if self.agents.screens.sudo.is_some() {
                "HermesLite HermesSessionDialog"
            } else if self.queue_editor.is_some() {
                "HermesLite HermesQueueEditOpen"
            } else if rewriting {
                "HermesLite HermesRewriteOpen"
            } else if asking {
                "HermesLite HermesClarifyOpen"
            } else if self.palette.open {
                "HermesLite HermesPaletteOpen"
            } else if self.media.is_open() {
                "HermesLite HermesImagePreview"
            } else if self.settings_open {
                "HermesLite HermesSettingsOpen"
            } else if self.session_dialog.is_some()
                || self.session_import.is_some()
                || self.projects.dialog.is_some()
                || self.cwd_picker.is_some()
            {
                "HermesLite HermesSessionDialog"
            } else if self.profile_editor.open {
                "HermesLite HermesProfilesOpen"
            } else if self.agents.panel.open {
                "HermesLite HermesAgentsOpen"
            } else if self.cron.open {
                "HermesLite HermesCronOpen"
            } else if self.kanban.open {
                "HermesLite HermesKanbanOpen"
            } else if self.review.open {
                "HermesLite HermesReviewOpen"
            } else if self.files.open {
                "HermesLite HermesFilesOpen"
            } else if self.transcript_find.open {
                "HermesLite HermesFindOpen"
            } else {
                "HermesLite"
            })
            .on_action(cx.listener(|this, _: &DeferClarify, _, cx| this.defer_questions(cx)))
            .on_action(
                cx.listener(|this, _: &crate::CloseSessionDialog, window, cx| {
                    this.close_session_dialog(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &SubmitClarify, window, cx| {
                this.submit_questions(false, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &CloseRewrite, window, cx| this.close_rewrite(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SubmitRewrite, window, cx| this.confirm_rewrite(window, cx)),
            )
            .on_action(cx.listener(|this, _: &CloseQueueEdit, window, cx| {
                this.close_queue_editor(window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &SaveQueueEdit, window, cx| {
                    this.save_queue_editor(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &ToggleReview, window, cx| this.toggle_review(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &CloseReview, window, cx| this.close_review(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &crate::CloseCron, window, cx| this.close_cron(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &crate::CloseKanban, window, cx| {
                    this.dismiss_kanban(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::CloseAgents, window, cx| this.close_agents(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &crate::CloseProfileEditor, window, cx| {
                    this.escape_profile_editor(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &crate::SaveProfileSoul, window, cx| {
                this.save_profile_soul(window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &ToggleFiles, window, cx| this.toggle_files(window, cx)),
            )
            .on_action(cx.listener(|this, _: &CloseFiles, window, cx| this.escape_files(window, cx)))
            .on_action(cx.listener(|this, _: &crate::SaveWorkspaceFile, window, cx| {
                this.save_file_edit(window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &ToggleSettings, window, cx| {
                    this.toggle_settings(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &CloseSettings, window, cx| this.close_settings(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &TogglePalette, window, cx| this.toggle_palette(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ClosePalette, window, cx| this.close_palette(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &CommitPalette, window, cx| this.commit_palette(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &NextPalette, window, cx| {
                    this.step_palette(false, window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &PreviousPalette, window, cx| {
                this.step_palette(true, window, cx)
            }))
            .on_action(cx.listener(|this, _: &NextChatTab, window, cx| {
                this.cycle_chat_tab(false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &PreviousChatTab, window, cx| {
                this.cycle_chat_tab(true, window, cx)
            }))
            .on_action(cx.listener(|this, _: &FocusTurnRail, window, cx| {
                this.focus_turn_rail(window, cx);
            }))
            .on_action(cx.listener(|this, _: &CloseImagePreview, window, cx| {
                this.close_image(window, cx);
            }))
            .on_action(cx.listener(|this, _: &PreviousPreviewImage, window, cx| {
                this.move_preview_image(-1, window, cx);
            }))
            .on_action(cx.listener(|this, _: &NextPreviewImage, window, cx| {
                this.move_preview_image(1, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenTranscriptFind, window, cx| {
                this.open_transcript_find(window, cx);
            }))
            .on_action(cx.listener(|this, _: &CloseTranscriptFind, window, cx| {
                this.close_transcript_find(window, cx);
            }))
            .on_action(cx.listener(|this, _: &NextTranscriptHit, window, cx| {
                this.navigate_transcript_find(false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &PreviousTranscriptHit, window, cx| {
                this.navigate_transcript_find(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &NewChat, window, cx| this.new_chat_tab(window, cx)))
            .on_action(
                cx.listener(|this, _: &CloseChatTab, window, cx| this.close_active_tab(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ReopenChatTab, window, cx| this.reopen_chat_tab(window, cx)),
            )
            .size_full()
            .font(interface_font())
            .flex()
            .flex_col()
            .text_size(px(UI_TEXT_SIZE))
            .text_color(ink(INK))
            // With winter motion on, the stage paints the background under
            // its back layer.
            .children(
                (self.has_workspace_background() && !winter)
                    .then(|| self.chat_background(window)),
            )
            .child(
                self.title_strip(connecting, window, cx)
                    .relative()
                    .children(snow_on(crate::ambience::Surface::TabBar)),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .children(sidebar)
                    .children(divider)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .relative()
                            .children(snow_on(crate::ambience::Surface::TranscriptArea))
                            .when(!self.has_workspace_background(), |pane| {
                                pane.bg(rgb(CANVAS))
                            })
                            .flex()
                            .flex_col()
                            .children(self.banner.as_ref().map(|banner| {
                                div()
                                    .flex_none()
                                    .px_4()
                                    .py_1()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .bg(rgb(0xffeee8))
                                    .text_color(ink(DANGER))
                                    .text_sm()
                                    .child(div().flex_1().child(banner.clone()))
                                    .child(control("dismiss-banner", tr("关闭")).on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.banner = None;
                                            cx.notify();
                                        }),
                                    ))
                            }))
                            .children(self.notice.as_ref().map(|notice| {
                                div()
                                    .flex_none()
                                    .px_4()
                                    .py_1()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .bg(rgb(0xf2f4f7))
                                    .border_b_1()
                                    .border_color(rgb(LINE))
                                    .text_color(ink(SECONDARY))
                                    .text_sm()
                                    .child(div().size(px(6.)).flex_none().rounded_full().bg(rgb(MUTED)))
                                    .child(div().flex_1().child(notice.clone()))
                                    .child(control("dismiss-notice", tr("知道了")).on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.notice = None;
                                            cx.notify();
                                        }),
                                    ))
                            }))
                            .children(settings)
                            .children(work_panel)
                            .when(showing_chat, |this| {
                                this.children(chat_header)
                                    .children(content)
                                    .children(composer)
                                    .children(
                                        self.transcript_find
                                            .open
                                            .then(|| self.transcript_find_bar(window, cx)),
                                    )
                            })
                            .children(pet_layer),
                    ),
            )
            .when(!self.control_panel_open(), |page| {
                page.when(showing_chat && !kanban_tab, |page| page.children(self.terminal_pane(window, cx)))
                    .child(
                        self.status_bar(cx)
                            .relative()
                            .children(snow_on(crate::ambience::Surface::StatusBar)),
                    )
            });
        let lower = [
            (!connecting)
                .then(|| self.workspace_popup(window, cx))
                .flatten(),
            self.cron_overlay(window, cx),
            self.agents_overlay(window, cx),
            self.profile_editor_overlay(window, cx),
        ];
        let voice_notice = self.voice_stop_notice(cx);
        // A gateway password request can arrive after another overlay opened.
        // Keep the focused, masked field above it.
        let dialog = self.session_dialog_overlay(window, cx);
        let (dialog, sudo) = if self.agents.screens.sudo.is_some() {
            (None, dialog)
        } else {
            (dialog, None)
        };
        let upper = [
            dialog,
            self.settings_overlay(window, cx),
            self.palette_element(window, cx),
            self.image_overlay(window, cx),
            question_overlay,
            self.rewrite_overlay(window, cx),
            self.queue_editor_panel(window, cx),
            self.pet_generator_overlay(window, cx),
            self.pet_persona_overlay(window, cx),
            sudo,
        ];
        // The front snow is painted over the whole desktop, dialogs included.
        crate::ambience::desktop_rendered(lower.iter().chain(&upper).any(Option::is_some));
        page.children(lower.into_iter().flatten())
            .children(voice_notice)
            .children(upper.into_iter().flatten())
            .children(
                (self.has_linux_client_chrome(window)
                    && !window.is_maximized()
                    && !window.is_fullscreen())
                .then(linux_resize_edges)
                .into_iter()
                .flatten(),
            )
    }
}

impl Desktop {
    fn workspace_popup(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<Div>> {
        let (title, glyph, body) = if self.files.open {
            (
                tr("文件"),
                icons::FOLDER_OPEN,
                self.files_element(window, cx),
            )
        } else if self.review.open {
            (
                tr("审查变更"),
                icons::BRANCH,
                self.review_element(window, cx),
            )
        } else {
            return None;
        };
        let size = workspace_dialog_size(window);
        let close = cx.listener(|this, _, window, cx| {
            cx.stop_propagation();
            this.close_files(window, cx);
            this.close_review(window, cx);
        });
        Some(
            div()
                .id("workspace-popup-backdrop")
                .absolute()
                .left_0()
                .right_0()
                .top(px(34.))
                .bottom(px(23.))
                .occlude()
                .bg(rgba(0x28374d3d))
                .flex()
                .items_center()
                .justify_center()
                .on_click(cx.listener(|this, _, window, cx| {
                    this.close_files(window, cx);
                    this.close_review(window, cx);
                }))
                .child(
                    div()
                        .id("workspace-popup")
                        .w(size.width)
                        .h(size.height)
                        .rounded(px(9.))
                        .border_1()
                        .border_color(rgb(0xdce3ef))
                        .bg(rgb(SURFACE))
                        .shadow_lg()
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .h(px(37.))
                                .px_3()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap_2()
                                .border_b_1()
                                .border_color(rgb(LINE))
                                .bg(rgb(0xfafbfd))
                                .when(!self.files.open, |bar| {
                                    bar.child(svg_symbol(glyph, 15., MUTED))
                                })
                                .when(self.files.open, |bar| {
                                    bar.child(
                                        icon_button(
                                            "toggle-file-list",
                                            icons::SIDEBAR_LEFT,
                                            if self.files.visible.sidebar_collapsed {
                                                tr("展开文件列表")
                                            } else {
                                                tr("收起文件列表")
                                            },
                                        )
                                        .on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.files.visible.sidebar_collapsed =
                                                    !this.files.visible.sidebar_collapsed;
                                                cx.notify();
                                            }),
                                        ),
                                    )
                                })
                                .when(self.files.open, |bar| {
                                    bar.children(
                                        [(true, tr("本次会话")), (false, tr("工作区"))]
                                            .into_iter()
                                            .map(|(collection, label)| {
                                                control(label, label)
                                                    .when(
                                                        collection == self.files.collection.open,
                                                        |b| {
                                                            b.bg(rgb(SELECTED))
                                                                .text_color(ink(ACCENT))
                                                        },
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if collection != this.files.collection.open
                                                        {
                                                            this.set_file_tab(collection, cx);
                                                        } else if this.files.visible.sidebar_collapsed {
                                                            this.files.visible.sidebar_collapsed = false;
                                                            cx.notify();
                                                        }
                                                    }))
                                            }),
                                    )
                                })
                                .child(
                                    div()
                                        .flex_1()
                                        .text_size(px(13.))
                                        .text_color(ink(INK))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .child(if self.files.open { "" } else { title }),
                                )
                                .child(
                                    icon_button(
                                        "close-workspace-popup",
                                        icons::TAB_CLOSE,
                                        tr("关闭弹窗"),
                                    )
                                    .on_click(close),
                                ),
                        )
                        .child(body),
                ),
        )
    }

    fn title_strip(&self, connecting: bool, window: &Window, cx: &mut Context<Self>) -> Div {
        use gpui::WindowControlArea;
        const CAPTION_BUTTON_WIDTH: f32 = 46.;
        let leading = 41.;
        let client_chrome = cfg!(windows) || self.has_linux_client_chrome(window);
        let chrome = |id: &'static str, icon: Div| {
            div()
                .id(id)
                .w(px(37.))
                .flex_none()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|s| s.bg(rgb(SELECTED)))
                .child(icon)
        };
        let unread = self.unread_recent_count();
        let sidebar_label = if self.sidebar_open {
            tr("隐藏会话侧栏")
        } else {
            tr("显示会话侧栏")
        };
        let sidebar_tip: SharedString = if unread == 0 {
            sidebar_label.into()
        } else {
            crate::i18n::format_text!(
                "{sidebar_label} · {unread} 个最近会话未读",
                "{sidebar_label} · {unread} unread recent conversation(s)"
            )
            .into()
        };
        let sidebar_icon = svg_symbol(icons::SIDEBAR_LEFT, 15., MUTED)
            .relative()
            .children((unread > 0).then(|| {
                div()
                    .absolute()
                    .top(px(-4.))
                    .right(px(-6.))
                    .min_w(px(11.))
                    .h(px(11.))
                    .px(px(2.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(3.))
                    .border_1()
                    .border_color(rgb(SURFACE))
                    .bg(rgb(ACCENT))
                    .text_size(px(8.))
                    .line_height(px(8.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(ink(SURFACE))
                    .child(if unread > 99 {
                        "99+".to_owned()
                    } else {
                        unread.to_string()
                    })
            }));
        let drag_area = |id: &'static str, cx: &mut Context<Self>| {
            div().id(id).flex_1().h_full().on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    if event.click_count == 2 {
                        this.maximized_drag = None;
                        toggle_maximized(window);
                    } else if cfg!(windows) && window.is_maximized() {
                        this.maximized_drag = Some(event.position);
                    } else {
                        start_window_drag(window);
                    }
                }),
            )
        };
        if self.control_panel_open() {
            return div()
                .h(px(34.)).w_full().flex_none().flex().items_center()
                .px_2().gap_2().bg(self.workspace_tint(SURFACE, 0.72))
                .border_b_1().border_color(rgb(LINE))
                .child(svg_symbol(icons::DESKTOP, 16., MUTED))
                .child(self.chat_tabs((window.viewport_size().width - px(66.)).max(px(0.)), window, cx))
                .child(drag_area("control-panel-drag", cx).min_w(px(24.)));
        }
        let mut strip = div()
            .h(px(34.))
            .flex_none()
            .w_full()
            .flex()
            .items_center()
            .bg(self.workspace_tint(0xf4f5f7, 0.48))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(
                div()
                    .w(px(leading))
                    .flex_none()
                    .h_full()
                    .flex()
                    .items_center()
                    .child(
                        chrome("rail-toggle", sidebar_icon)
                            .w(px(leading))
                            .tooltip(move |window, cx| {
                                Tooltip::new(sidebar_tip.clone()).build(window, cx)
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.set_sidebar_open(!this.sidebar_open, window, cx);
                            })),
                    ),
            )
            .when(connecting, |bar| {
                bar.child(
                    div()
                        .h_full()
                        .px_3()
                        .flex()
                        .items_center()
                        .border_b_2()
                        .border_color(rgb(ACCENT))
                        .text_size(px(13.))
                        .child(tr("远程网关")),
                )
            })
            .when(!connecting, |bar| {
                let chrome_width = 37. * 5.
                    + 28.
                    + if client_chrome {
                        CAPTION_BUTTON_WIDTH * 3.
                    } else {
                        0.
                    };
                let available =
                    (window.viewport_size().width - px(leading + chrome_width)).max(px(0.));
                bar.child(self.chat_tabs(available, window, cx)).child(
                    chrome("title-new", svg_symbol(icons::ADD, 15., MUTED))
                        .aria_label(tr("新建标签"))
                        .tooltip(|window, cx| Tooltip::new(tr("新建标签")).build(window, cx))
                        .on_click(cx.listener(|this, _, window, cx| this.new_chat_tab(window, cx))),
                )
            })
            .child(drag_area("drag-between-tabs-and-window-controls", cx).min_w(px(28.)))
            .when(!connecting, |bar| {
                bar.child(
                    chrome("title-files", svg_symbol(icons::FOLDER_OPEN, 16., MUTED))
                        .aria_label(tr("工作区文件"))
                        .when(self.files.open, |button| button.bg(rgb(SELECTED)))
                        .tooltip(|window, cx| Tooltip::new(tr("工作区文件")).build(window, cx))
                        .on_click(cx.listener(|this, _, window, cx| this.toggle_files(window, cx))),
                )
                .child(
                    chrome("title-review", svg_symbol(icons::BRANCH, 15., MUTED))
                        .aria_label(tr("审查工作区变更"))
                        .when(self.review.open, |button| button.bg(rgb(SELECTED)))
                        .tooltip(|window, cx| Tooltip::new(tr("审查工作区变更")).build(window, cx))
                        .on_click(
                            cx.listener(|this, _, window, cx| this.toggle_review(window, cx)),
                        ),
                )
            })
            .child(
                chrome("quick-open", svg_symbol(icons::SEARCH, 15., MUTED))
                    .tooltip(|window, cx| Tooltip::new(tr("快速打开")).build(window, cx))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_palette(window, cx))),
            )
            .child(
                chrome("settings", svg_symbol(icons::SETTINGS, 15., MUTED))
                    .tooltip(|window, cx| Tooltip::new(tr("设置")).build(window, cx))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_settings(window, cx);
                    })),
            );
        if client_chrome {
            for (id, asset, area, label) in [
                (
                    "min",
                    icons::CHROME_MINIMIZE,
                    WindowControlArea::Min,
                    tr("最小化窗口"),
                ),
                (
                    "max",
                    if window.is_maximized() {
                        icons::CHROME_RESTORE
                    } else {
                        icons::CHROME_MAXIMIZE
                    },
                    WindowControlArea::Max,
                    if window.is_maximized() {
                        tr("还原窗口")
                    } else {
                        tr("最大化窗口")
                    },
                ),
                (
                    "close",
                    icons::CHROME_CLOSE,
                    WindowControlArea::Close,
                    tr("关闭窗口"),
                ),
            ] {
                let close = matches!(area, WindowControlArea::Close);
                let button = div()
                    .id(id)
                    .aria_label(label)
                    .group(id)
                    .h_full()
                    .w(px(CAPTION_BUTTON_WIDTH))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(move |style| style.bg(rgb(if close { 0xc42b1c } else { 0xeef1f5 })))
                    .child(
                        gpui::svg()
                            .path(asset)
                            .size(px(14.))
                            .text_color(ink(0x20252c))
                            .when(close, |icon| {
                                icon.group_hover(id, |style| style.text_color(ink(0xffffff)))
                            }),
                    );
                strip = strip.child(button.window_control_area(area).on_click(cx.listener(
                    move |this, _, window, cx| {
                        cx.stop_propagation();
                        match area {
                            WindowControlArea::Min => window.minimize_window(),
                            WindowControlArea::Max => toggle_maximized(window),
                            WindowControlArea::Close => {
                                if this.protect_file_edits(cx) {
                                    return;
                                }
                                this.finish_pane_resize(cx);
                                this.record_window(window);
                                this.remember_reading();
                                this.persist(cx);
                                window.remove_window();
                            }
                            WindowControlArea::Drag => {}
                        }
                    },
                )));
            }
        }
        strip
    }

    fn has_linux_client_chrome(&self, window: &Window) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.x11_client_chrome
                || matches!(
                    window.window_decorations(),
                    gpui::Decorations::Client { .. }
                )
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = window;
            false
        }
    }

    fn attachment_transport_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::settings::AttachmentTransport;
        use gpui_component::menu::DropdownMenu;

        let weak = cx.entity().downgrade();
        let mode = self.settings.attachment_transport;
        let label = match mode {
            AttachmentTransport::Auto => tr("上传 · 自动"),
            AttachmentTransport::Base64 => tr("上传 · Base64"),
        };
        Button::new("status-attachment-transport")
            .ghost()
            .compact()
            .h(px(20.))
            .tooltip(tr("附件上传方式"))
            .child(status_item(icons::FILE, label, MUTED))
            .dropdown_menu_with_anchor(gpui::Anchor::BottomLeft, move |menu, _, _| {
                [AttachmentTransport::Auto, AttachmentTransport::Base64].into_iter().fold(menu, |menu, item| {
                    menu.item(tab_view::menu_item(
                        &weak,
                        item.label(),
                        if item == mode { icons::TASK_CHECK } else { icons::FILE },
                        true,
                        move |this, _, cx| {
                            this.settings.attachment_transport = item;
                            this.persist(cx);
                            cx.notify();
                        },
                    ))
                })
            })
    }

    fn attachment_download_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::settings::AttachmentDownload;
        use gpui_component::menu::DropdownMenu;

        let weak = cx.entity().downgrade();
        let mode = self.settings.attachment_download;
        let label = match mode {
            AttachmentDownload::Auto => tr("下载 · 自动"),
            AttachmentDownload::Manual => tr("下载 · 手动"),
        };
        Button::new("status-attachment-download")
            .ghost()
            .compact()
            .h(px(20.))
            .tooltip(tr("附件下载方式"))
            .child(status_item(icons::DOWNLOAD, label, MUTED))
            .dropdown_menu_with_anchor(gpui::Anchor::BottomLeft, move |menu, _, _| {
                [(AttachmentDownload::Auto, tr("收到后自动下载")), (AttachmentDownload::Manual, tr("按需下载"))]
                    .into_iter().fold(menu, |menu, (item, label)| {
                        menu.item(tab_view::menu_item(&weak, label,
                            if item == mode { icons::TASK_CHECK } else { icons::DOWNLOAD }, true,
                            move |this, _, cx| {
                                this.settings.attachment_download = item;
                                this.persist(cx);
                                cx.notify();
                            }))
                    })
            })
    }

    fn status_bar(&self, cx: &mut Context<Self>) -> Div {
        let host = self.gateway.as_ref().map_or_else(
            || tr("网关连接").to_owned(),
            |gateway| {
                let host = gateway.url.host_str().unwrap_or_default();
                if let Some(port) = gateway.url.port() {
                    format!("{host}:{port}")
                } else {
                    host.to_owned()
                }
            },
        );
        let cwd = self
            .selected
            .as_ref()
            .and_then(|key| self.sessions.get(key))
            .map(|session| session.cwd.clone())
            .filter(|cwd| !cwd.is_empty());
        let version = self.gateway_version.as_deref().map(|version| {
            crate::i18n::format_text!("后端 v{}", "Backend v{}", version.trim_start_matches('v'))
        });
        div()
            .h(px(23.))
            .flex_none()
            .px_2()
            .bg(self.workspace_tint(RAIL, 0.46))
            .border_t_1()
            .border_color(rgb(LINE))
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(11.))
            .text_color(ink(MUTED))
            .child(self.gateway_switcher(host, cx))
            .child(self.gateway_health(cx))
            .children(cwd.map(|cwd| {
                let name = cwd
                    .rsplit(['/', '\\'])
                    .find(|part| !part.is_empty())
                    .unwrap_or(cwd.as_ref())
                    .to_owned();
                status_item(icons::FOLDER_OPEN, name, MUTED)
                    .id("status-workspace")
                    .max_w(px(230.))
                    .rounded(px(3.))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(SELECTED)))
                    .tooltip(move |window, cx| Tooltip::new(cwd.clone()).build(window, cx))
                    .on_click(cx.listener(|this, _, window, cx| this.open_files(window, cx)))
            }))
            .when(self.terminal_available(), |bar| {
                let label = if self.gateway.as_ref().is_some_and(|gateway| gateway.ssh_target().is_some()) {
                    tr("SSH 终端")
                } else if self.gateway.as_ref().is_some_and(|gateway| gateway.is_local()) {
                    tr("本地终端")
                } else {
                    tr("网关终端")
                };
                let opened = self.terminal_open();
                bar.child(
                    status_item(icons::TERMINAL, tr("终端"), if opened { ACCENT } else { MUTED })
                        .id("status-terminal")
                        .aria_label(label)
                        .flex_none()
                        .rounded(px(5.))
                        .cursor_pointer()
                        .when(opened, |button| button.bg(rgb(SELECTED)).text_color(ink(ACCENT)))
                        .hover(|button| button.bg(rgb(SELECTED)))
                        .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
                        .on_click(cx.listener(|this, _, window, cx| this.toggle_terminal(window, cx))),
                )
            })
            .child(self.attachment_transport_menu(cx))
            .child(self.attachment_download_menu(cx))
            .child(div().min_w_0().flex_1())
            .children(self.context_indicator(cx))
            .children(self.prompt_cache_badge())
            .children(self.codex_quota(cx))
            .children(self.busy_input_selector(cx))
            .children(self.approval_selector(cx))
            .children(version.map(|label| status_item(icons::HASH, label, MUTED).max_w(px(180.))))
            .when(self.out.is_none() && self.gateway.is_some(), |this| {
                this.child(
                    status_item(icons::REFRESH, tr("重新连接"), SECONDARY)
                        .id("reconnect")
                        .flex_none()
                        .rounded(px(3.))
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(SELECTED)))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.reconnect_gateway(window, cx);
                        })),
                )
            })
    }

    fn gateway_settings(&self, window: &Window, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let login = self.login_url.is_some();
        let narrow = window.viewport_size().width < px(664.);
        let pad = if narrow { 24. } else { 37. };
        let illustration = div()
            .relative()
            .flex_none()
            .overflow_hidden()
            .bg(rgb(0xe3e2fa))
            .when(narrow, |art| art.w_full().h(px(176.)))
            .when(!narrow, |art| {
                art.w(px(if login { 304. } else { 296. }))
                    .min_h(px(if login { 380. } else { 372. }))
            })
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .child(gateway_illustration(if narrow {
                        ObjectFit::Contain
                    } else {
                        ObjectFit::Cover
                    })),
            );
        let target = self.gateway.as_ref().filter(|_| login).map(|gateway| {
            let host = gateway.url.host_str().unwrap_or_default();
            gateway
                .url
                .port()
                .map_or_else(|| host.to_owned(), |port| format!("{host}:{port}"))
        });
        let form = div()
            .flex_1()
            .min_w_0()
            .px(px(pad))
            .py(px(if narrow { 23. } else { 30. }))
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(16.))
            .font(interface_font())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(7.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(ink(0x606e9a))
                            .child("Hermes Lite"),
                    )
                    .child(
                        div()
                            .text_size(px(if narrow { 24. } else { 28. }))
                            .line_height(px(37.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(ink(0x252b43))
                            .child(if login {
                                tr("登录远程网关")
                            } else {
                                tr("连接网关")
                            }),
                    ),
            )
            .children(target.map(|host| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(ink(0x6e7895))
                    .child(svg_symbol(icons::WORLD, 13., 0x6978a1))
                    .child(div().min_w_0().truncate().child(host))
            }))
            .child(self.gateway_form(false, cx));
        let card = div()
            .w_full()
            .max_w(px(if login { 746. } else { 844. }))
            .flex_none()
            .min_w_0()
            .rounded(px(12.))
            .overflow_hidden()
            .border_1()
            .border_color(rgb(0xe1e6f2))
            .bg(rgb(0xffffff))
            .shadow_md()
            .flex()
            .items_stretch()
            .when(narrow, |card| card.flex_col())
            .child(illustration)
            .child(form);
        div()
            .id("gateway-onboarding")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .when(!self.has_workspace_background(), |page| {
                page.bg(rgb(0xf5f6fc))
            })
            .child(
                div()
                    .min_h_full()
                    .w_full()
                    .px_4()
                    .py_5()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .items_center()
                    .child(card),
            )
    }

    fn transcript(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let session = self
            .selected
            .as_ref()
            .and_then(|key| self.sessions.get(key));
        if self.visible_count == 0 {
            let key = self.key();
            let waiting = self.pending.iter().find_map(|(&id, call)| match call {
                super::Call::Create { draft, skip_setup: Some(skip), .. }
                    if draft == &key && !skip.is_closed() => Some(id),
                _ => None,
            });
            let label = if self.out.is_none() {
                tr("连接远程网关后开始会话")
            } else if waiting.is_some() {
                tr("正在准备桌面工具…")
            } else if self.selected.is_none() {
                tr("描述你的任务，或添加文件和图片。")
            } else if self
                .selected
                .as_ref()
                .is_some_and(|id| self.history_reads.contains_key(id))
            {
                tr("正在读取历史…")
            } else if session.is_some_and(|session| session.loading) {
                tr("正在恢复会话…")
            } else {
                tr("暂无消息")
            };
            return div()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .flex()
                .items_center()
                .justify_center()
                .px_3()
                .text_center()
                .text_color(ink(MUTED))
                .text_size(px(14.))
                .child(label)
                .when_some(waiting, |panel, id| panel.flex_col().gap_2().child(
                    Button::new("skip-desktop-setup").small().ghost()
                        .label(tr("不等桌面工具，直接发送"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(super::Call::Create { skip_setup, .. }) = this.pending.get_mut(&id)
                                && let Some(skip) = skip_setup.take()
                            {
                                let _ = skip.send(());
                                cx.notify();
                            }
                        }))
                ))
                .into_any_element();
        }
        let entity = cx.entity();
        let revision = self.view_revision;
        let message_size = px(f32::from(self.settings.display.message_size.clamp(12, 20)));
        let branch_target = self
            .workspace()
            .filter(|_| self.out.is_some())
            .and_then(|workspace| {
                workspace
                    .tabs
                    .iter()
                    .find(|tab| Some(&tab.id) == workspace.active_tab.as_ref())
            })
            .and_then(|tab| {
                tab.session.as_ref().map(|id| SessionTarget {
                    id: id.clone(),
                    title: tab.title.clone(),
                    profile: if tab.profile.is_empty() {
                        session
                            .map(|session| session.profile.clone())
                            .unwrap_or_default()
                    } else {
                        tab.profile.clone()
                    },
                })
            });
        let text_cache = TranscriptText::bind(&self.list, self.selected.as_deref().unwrap_or_default(), window, cx);
        let transcript = list(self.list.clone(), move |index, window, app| {
            let row_text = TranscriptText::row(&text_cache, index);
            let data = {
                let desktop = entity.read(app);
                let Some(session) = desktop
                    .selected
                    .as_ref()
                    .and_then(|key| desktop.sessions.get(key))
                else {
                    return div().into_any_element();
                };
                let Some(item) = desktop.timeline.get(index) else {
                    return div().into_any_element();
                };
                if let Some(receipt) = item.receipt
                    && let Some(receipt) = session.command_receipts.get(receipt)
                {
                    return command_receipt_row(receipt, index).into_any_element();
                }
                let rail_target = desktop.turn_rail.focus.is_focused(window)
                    && desktop
                        .turn_rail
                        .jumped
                        .and_then(|turn| desktop.turns.get(turn))
                        .is_some_and(|turn| turn.item == index);
                let index = item.rows.start;
                let Some(row) = session.row(index) else {
                    return div().into_any_element();
                };
                let tools = if item.rows.len() > 1 {
                    item.rows
                        .clone()
                        .filter_map(|index| match session.row(index)? {
                            Row::Tool(tool) => Some(tool),
                            _ => None,
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                let generated = match &row {
                    Row::Tool(tool) => tool.image.clone().filter(|image| {
                        let identity = image.identity();
                        !session
                            .rows
                            .iter()
                            .chain(&session.live)
                            .skip(index + 1)
                            .take_while(|row| !matches!(row, Row::User(_) | Row::Background(_)))
                            .any(|row| {
                                let Row::Answer(answer) = row else {
                                    return false;
                                };
                                answer
                                    .body
                                    .images()
                                    .iter()
                                    .any(|image| image.identity() == identity)
                                    || reply_files(answer.body.display(), false).iter().any(|part| {
                                        matches!(part, ReplyPart::File { path, .. }
                                            if crate::media::ChatImage::from_reference(path)
                                                .is_some_and(|image| image.identity() == identity))
                                    })
                                    || reply_links(answer.body.display()).1.iter().any(|link| {
                                        crate::media::ChatImage::from_reference(&link.path)
                                            .is_some_and(|image| image.identity() == identity)
                                    })
                            })
                    }),
                    _ => None,
                };
                (
                    index,
                    session.display_row_id(index, &row),
                    row,
                    tools,
                    desktop.expanded.contains(&index),
                    desktop.transcript_find.row_highlight(index),
                    rail_target,
                    desktop.selected.clone().unwrap_or_default(),
                    session.profile.clone(),
                    generated,
                )
            };
            let (index, message_id, row, tools, expanded, highlight, rail_target, session, profile, generated) =
                data;
            let is_activity = matches!(&row, Row::Tool(_) | Row::Background(_));
            let available = transcript_image_width(entity.read(app), window);
            let cwd = entity
                .read(app)
                .sessions
                .get(&session)
                .map(|session| session.cwd.clone())
                .unwrap_or_default();
            let images = TranscriptImages::new(&session, &profile, &cwd, available);
            let weak = entity.downgrade();
            let row_id = SharedString::from(match message_id {
                Some(id) => format!("msg-stored-{session}-{id}"),
                None => format!("msg-{revision}-{index}"),
            });
            div()
                .id(row_id.clone())
                .w_full()
                .px(px(TRANSCRIPT_INSET))
                .font(conversation_font())
                .text_size(message_size)
                .line_height(message_size * 1.5)
                .py(if is_activity { px(1.) } else { px(4.) })
                .flex()
                .justify_center()
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .when(rail_target, |row| {
                            row.border_l_2().border_color(rgb(ACCENT)).rounded(px(4.))
                        })
                        .child(match row {
                            Row::User(text) => message_body(
                                &row_text,
                                row_id,
                                index,
                                text,
                                true,
                                highlight,
                                None,
                                None,
                                None,
                                message_rewrite_action(
                                    RewriteKind::Edit,
                                    index,
                                    &session,
                                    &entity,
                                    app,
                                ),
                                entity.read(app).inline_rewrite(
                                    &session,
                                    index,
                                    message_size,
                                    weak.clone(),
                                    app,
                                ),
                                &images,
                                message_size,
                                &entity,
                                window,
                                app,
                            ),
                            Row::Answer(answer) => {
                                let duration = answer.stored_id.and_then(|id| {
                                    entity.read(app)
                                        .transcript_timings(&session)?
                                        .replies
                                        .get(&id)
                                        .copied()
                                }).or(answer.duration);
                                let branch = branch_target.clone().zip(answer.branch_point()).map(
                                    |(target, through)| {
                                        message_icon_button(
                                            "branch-message",
                                            icons::FORK,
                                            tr("在新对话中分支"),
                                        )
                                        .on_click(
                                            move |_, window, cx| {
                                                let _ = weak.update(cx, |this, cx| {
                                                    this.branch_session(
                                                        target.clone(),
                                                        Some(through.clone()),
                                                        window,
                                                        cx,
                                                    )
                                                });
                                            },
                                        )
                                    },
                                );
                                message_body(
                                    &row_text,
                                    row_id,
                                    index,
                                    answer.body,
                                    false,
                                    highlight,
                                    answer.timestamp.map(|seconds| seconds as i64),
                                    duration,
                                    branch,
                                    message_rewrite_action(
                                        RewriteKind::Retry,
                                        index,
                                        &session,
                                        &entity,
                                        app,
                                    ),
                                    None,
                                    &images,
                                    message_size,
                                    &entity,
                                    window,
                                    app,
                                )
                            }
                            Row::Reasoning(block) => {
                                let desktop = entity.read(app);
                                let display = desktop
                                    .gateway_reasoning
                                    .get(profile.as_str())
                                    .copied()
                                    .unwrap_or_default();
                                let started = desktop.sessions.get(&session).and_then(|chat| {
                                    (chat.running && index == chat.rows.len() + chat.live.len())
                                        .then(|| chat.clock.reasoning_start()).flatten()
                                });
                                let duration = if let Some(start) = started {
                                    Some(crate::session_timing::format_stopwatch(
                                        crate::session_timing::stopwatch_millis(start),
                                    ))
                                } else {
                                    block.duration.or_else(|| desktop.transcript_timings(&session)?
                                        .reasoning.get(block.timing_key.as_ref()?).copied())
                                        .map(crate::session_timing::format_duration)
                                };
                                reasoning_row(
                                    index,
                                    revision,
                                    block.text,
                                    duration,
                                    display.expanded != expanded,
                                    weak,
                                )
                            }
                            Row::Tool(_) if !tools.is_empty() => {
                                tool_run(index, tools, &images, &entity, window, app)
                            }
                            Row::Tool(tool) => {
                                let details =
                                    tool_row(index, tool, Some(&images), &entity, window, app);
                                let media = images.strip(generated.as_slice(), false, &entity, app);
                                div()
                                    .child(details)
                                    .children(
                                        media.map(|image| div().px(px(MESSAGE_INSET)).child(image)),
                                    )
                                    .into_any_element()
                            }
                            Row::Notice(text) => div()
                                .px(px(MESSAGE_INSET))
                                .text_sm()
                                .text_color(ink(DANGER))
                                .when_some(highlight, |notice, color| {
                                    notice.bg(rgb(color)).rounded(px(4.))
                                })
                                .child(text)
                                .into_any_element(),
                            Row::Background(notice) => background_result_row(
                                &row_text,
                                row_id,
                                index,
                                notice,
                                expanded,
                                highlight,
                                message_size,
                                &images,
                                &entity,
                                window,
                                app,
                            )
                            .into_any_element(),
                            Row::Command(receipt) => {
                                command_receipt_row(&receipt, index).into_any_element()
                            }
                        }),
                )
                .into_any_element()
        })
        .with_sizing_behavior(ListSizingBehavior::Auto)
        .pr(px(self.transcript_right_inset(window) - TRANSCRIPT_INSET))
        .flex_1()
        .min_h_0();
        let show_jump = !self.following && !self.at_latest();
        let messages_below = if show_jump { self.messages_below() } else { 0 };
        let scrollbar_moved = self.transcript_scrollbar.has_navigation();
        let desktop = cx.entity().downgrade();
        div()
            .when(show_jump || scrollbar_moved, |view| {
                view.on_children_prepainted(move |_, window, app| {
                    let Some(entity) = desktop.upgrade() else {
                        return;
                    };
                    if scrollbar_moved || entity.read(app).messages_below() != messages_below {
                        window.on_next_frame(move |_, cx| entity.update(cx, |this, cx| {
                            this.apply_transcript_scrollbar(cx);
                            cx.notify();
                        }));
                    }
                })
            })
            .id("transcript")
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .on_scroll(cx.listener(|this, event: &gpui::ScrollEvent, _, cx| {
                let delta = event.delta.pixel_delta(px(20.)).y;
                let Some(nav) = super::timeline::wheel_navigation(&this.list, delta) else {
                    return;
                };
                let changed = this.following != nav.following;
                this.following = nav.following;
                this.turn_rail.jumped = None;
                this.reading_moved(cx);
                if nav.load_older {
                    this.older_history(cx);
                }
                if this.sync_turn_rail() || changed {
                    cx.notify();
                }
            }))
            .child(transcript)
            .children(self.sticky_prompt(message_size, window, cx))
            .children(self.turn_rail_element(window, cx))
            .child(Scrollbar::vertical(&self.transcript_scrollbar))
            .children(show_jump.then(|| {
                let label = if messages_below > 0 {
                    crate::i18n::format_text!(
                        "{messages_below} 条消息",
                        "{messages_below} message(s)"
                    )
                } else {
                    tr("回到最新").to_owned()
                };
                let accessible_label = if messages_below == 0 {
                    label.clone()
                } else {
                    crate::i18n::format_text!("回到最新 · {label}", "Jump to latest · {label}")
                };
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(14.))
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .id("jump-to-latest")
                            .block_mouse_except_scroll()
                            .h(px(30.))
                            .px_3()
                            .flex()
                            .items_center()
                            .gap_1()
                            .rounded_full()
                            .border_1()
                            .border_color(rgb(0xdce3ed))
                            .bg(rgba(0xfafbfcf8))
                            .shadow_sm()
                            .text_size(px(12.))
                            .text_color(ink(MUTED))
                            .cursor_pointer()
                            .aria_label(accessible_label)
                            .hover(|pill| pill.bg(rgb(0xffffff)).text_color(ink(INK)))
                            .child(symbol(icons::ARROW_DOWN, 14.))
                            .child(label)
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.follow_latest(cx);
                            })),
                    )
            }))
            .into_any_element()
    }

    fn messages_below(&self) -> usize {
        let top_item = self.list.logical_scroll_top().item_ix;
        let below_top = self.message_items.partition_point(|&item| item < top_item);
        let bottom = self.list.viewport_bounds().bottom() + px(1.);
        let remaining = &self.message_items[below_top..];
        let fully_visible = remaining
            .iter()
            .take_while(|&&item| {
                self.list
                    .bounds_for_item(item)
                    .is_some_and(|bounds| bounds.bottom() <= bottom)
            })
            .count();
        remaining.len() - fully_visible
    }

    fn sticky_prompt(
        &self,
        message_size: gpui::Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<Div>> {
        if self.following || self.transcript_find.open {
            return None;
        }
        let top_item = self.list.logical_scroll_top().item_ix;
        let next = self.turns.partition_point(|turn| turn.item <= top_item);
        let turn = self.turns.get(next.checked_sub(1)?)?;
        if self.list.item_is_above_viewport(turn.item) != Some(true) {
            return None;
        }
        let viewport = self.list.viewport_bounds();
        let height = (message_size * 1.35 + px(13.)).max(px(29.));
        let inset = px(4.);
        let top = self
            .turns
            .get(next)
            .and_then(|next| self.list.bounds_for_item(next.item))
            .map_or(inset, |bounds| {
                inset.min(bounds.top() - viewport.top() - height)
            });
        if top + height <= px(0.) {
            return None;
        }
        let target = turn.item;
        let revision = self.view_revision;
        Some(
            div()
                .id("sticky-prompt")
                .block_mouse_except_scroll()
                .absolute()
                .top(top)
                .left(px(TRANSCRIPT_INSET))
                .right(px(self.transcript_right_inset(window)))
                .h(height)
                .px(px(MESSAGE_INSET))
                .flex()
                .items_center()
                .gap_2()
                .rounded(px(4.))
                .border_1()
                .border_color(rgb(USER_MESSAGE_BORDER))
                .bg(rgb(USER_MESSAGE_BACKGROUND))
                .shadow_sm()
                .text_color(ink(CONVERSATION_INK))
                .text_size(message_size)
                .cursor_pointer()
                .tooltip(|window, cx| Tooltip::new(tr("回到这条提问")).build(window, cx))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .child(turn.preview.clone()),
                )
                .child(svg_symbol(icons::ARROW_UP, 13., MUTED).flex_none())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.view_revision != revision {
                        return;
                    }
                    this.list.scroll_to(gpui::ListOffset {
                        item_ix: target,
                        offset_in_item: px(0.),
                    });
                    this.turn_rail.jumped = None;
                    this.reading_moved(cx);
                    this.sync_turn_rail();
                    cx.notify();
                })),
        )
    }

    fn draft_attachments(
        &self,
        files: &[std::path::PathBuf],
        upload: Option<&crate::upload_progress::Display>,
        may_edit_files: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        div()
            .id("draft-attachments")
            .flex()
            .flex_wrap()
            .gap_2()
            .items_center()
            .max_h(px(88.))
            .overflow_y_scroll()
            .px_2()
            .pt_2()
            .children(upload.filter(|upload| !files.contains(&upload.path)).map(|upload| upload_card(upload, cx)))
            .children(files.iter().enumerate().map(|(index, path)| {
                if let Some(upload) = upload.filter(|upload| &upload.path == path) {
                    return upload_card(upload, cx).into_any_element();
                }
                let name = file_name(path);
                let draft_session = self.selected.as_ref().and_then(|key| self.sessions.get(key));
                let upload_error = draft_session.and_then(|session| session.draft_upload_errors.get(path));
                let staged = draft_session.is_some_and(|session| session.staged_draft_files.contains_key(path));
                let tooltip = SharedString::from(upload_error.cloned().unwrap_or_else(|| name.clone()));
                let picture = is_image_file(path);
                let thumbnail = self.media.draft_thumbnail(path);
                let path = path.clone();
                let chip = if picture {
                    let image_path = path.clone();
                    div().relative().flex_none().child(
                        Button::new("preview-draft-image")
                            .ghost()
                            .compact()
                            .h(px(38.))
                            .pl(px(4.))
                            .pr(px(if may_edit_files { 21. } else { 8. }))
                            .rounded(px(7.))
                            .border_1()
                            .border_color(rgb(0xdce4ef))
                            .bg(rgba(0xffffffbb))
                            .cursor_pointer()
                            .when(!self.media.is_open(), |button| {
                                button.tooltip(crate::i18n::format_text!(
                                    "预览图片 · {name}",
                                    "Preview image · {name}"
                                ))
                            })
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .w(px(37.))
                                            .h(px(28.))
                                            .flex_none()
                                            .rounded(px(4.))
                                            .bg(rgb(0xf0f3f8))
                                            .overflow_hidden()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(if let Some(thumbnail) = thumbnail {
                                                super::media_view::image_on_checkerboard(thumbnail)
                                                    .into_any_element()
                                            } else {
                                                symbol(icons::PHOTO, 15.).into_any_element()
                                            }),
                                    )
                                    .child(
                                        div()
                                            .max_w(px(139.))
                                            .truncate()
                                            .text_size(px(11.))
                                            .text_color(ink(SECONDARY))
                                            .child(name),
                                    ),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_draft_image(image_path.clone(), window, cx);
                            })),
                    )
                } else {
                    file_chip(name.into())
                        .when(staged, |chip| chip.child(svg_symbol(icons::TASK_CHECK, 10., MUTED)))
                        .children(upload_error.map(|_| div().flex_none().text_color(ink(DANGER)).child(tr("上传失败，发送时重试"))))
                };
                chip.id(("draft-file", index))
                    .when(!picture, |chip| {
                        chip.tooltip(move |window, cx| {
                            Tooltip::new(tooltip.clone()).build(window, cx)
                        })
                    })
                    .when(may_edit_files, |chip| {
                        chip.child(
                            div()
                                .id("remove-file")
                                .size(px(18.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(3.))
                                .cursor_pointer()
                                .when(picture, |button| {
                                    button
                                        .absolute()
                                        .top(px(3.))
                                        .right(px(3.))
                                        .rounded_full()
                                        .bg(rgba(0xffffffea))
                                })
                                .hover(|style| style.bg(rgb(0xdee7f5)))
                                .child(svg_symbol(icons::TAB_CLOSE, 8., MUTED))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.remove_file(&path, cx);
                                })),
                        )
                    })
                    .into_any_element()
            }))
    }

    fn composer_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let focused = self.composer.read(cx).focus_handle(cx).is_focused(window);
        let session = self
            .selected
            .as_ref()
            .and_then(|key| self.sessions.get(key));
        let running = session.is_some_and(|session| session.running);
        let awaiting_input = session.is_some_and(|s| !s.prompts.is_empty());
        let session_id = self.selected.as_deref();
        let collapsed = session_id.is_some_and(|id| {
            self.workspace()
                .is_some_and(|workspace| workspace.collapsed_composer_status.contains(id))
        });
        let has_queue = session_id
            .zip(session)
            .is_some_and(|(key, session)| !session.queued.is_empty() || self.has_followups(key));
        let queue = if collapsed || !has_queue {
            None
        } else {
            session_id
                .zip(session)
                .and_then(|(key, session)| self.queue_panel(key, session, cx))
        };
        let loading = session.is_some_and(|session| session.loading || session.submitting);
        let enabled = self.out.is_some()
            && !self.creating()
            && !loading
            && self.rewrite_editor.is_none()
            && (self.selected.is_none() || session.is_some_and(|session| session.attached));
        let error = session.and_then(|session| {
            session
                .error
                .clone()
                .or_else(|| session.turn_error.clone())
                .or_else(|| session.history_error.clone())
        });
        let prompts = session
            .map(|session| {
                session
                    .prompts
                    .iter()
                    .filter(|(id, _)| {
                        #[cfg(windows)]
                        if self.selected.as_ref().is_some_and(|key| self.handled_work_question(key, id)) {
                            return false;
                        }
                        #[cfg(not(windows))]
                        let _ = id;
                        true
                    })
                    .map(|(key, prompt)| (key.clone(), prompt.clone()))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let uncertain = session.is_some_and(|session| session.uncertain);
        let unknown = session
            .map(|session| {
                session
                    .unknown
                    .iter()
                    .map(|(id, (_, text))| (id.clone(), text.clone()))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let workspace = session
            .filter(|session| !session.branch.is_empty() || !session.cwd.is_empty())
            .map(|session| (session.branch.clone(), session.cwd.clone()))
            .or_else(|| {
                if self.selected.is_some() {
                    return None;
                }
                let cwd = self.active_workspace_scope()?.cwd;
                (!cwd.is_empty()).then(|| (SharedString::default(), cwd))
            });
        let has_controls = !self.work_monitor.controls_unavailable
            && session.is_some_and(|s| s.attached && s.controls.snapshot.present());
        let status_grip = session_id
            .filter(|_| workspace.is_some() || has_queue || has_controls)
            .map(|id| self.composer_status_grip(id.to_owned(), collapsed, has_queue, cx));
        let controls = session_id
            .zip(session)
            .filter(|_| has_controls && !collapsed)
            .map(|(key, session)| self.composer_controls(key, session, cx));
        let tasks = session_id
            .zip(session)
            .and_then(|(key, session)| self.composer_todos(key, session, cx));
        let work = session_id
            .zip(session)
            .filter(|(_, session)| session.activity.has_work())
            .map(|(key, session)| self.composer_work(key, session, cx));
        let mut stack = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .children(self.model_confirmation(cx));
        let rewrite = self
            .selected
            .as_deref()
            .and_then(|key| self.rewrite_recovery(key, cx));
        let rewrite_pending = rewrite.is_some();
        stack = stack.children(rewrite);
        if let Some(error) = error {
            // A card like the other notices above the composer, not loose red text
            // floating over the ambience art.
            stack = stack.child(
                panel()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pl_3()
                    .pr_1()
                    .py_1()
                    .text_size(px(12.))
                    .child(div().size(px(6.)).flex_none().rounded_full().bg(ink(DANGER)))
                    .child(div().flex_1().min_w_0().text_color(ink(MUTED)).child(error))
                    .child(
                        control("reload-session", tr("重新读取")).on_click(cx.listener(
                            |this, _, _, cx| {
                                if let Some(key) = this.selected.clone() {
                                    this.prefetch_history(&key, cx);
                                    this.attach(&key, true);
                                }
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        control("dismiss-session-error", "")
                            .w(px(24.))
                            .h(px(24.))
                            .child(symbol(icons::TAB_CLOSE, 12.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let key = this.key();
                                if let Some(session) = this.sessions.get_mut(&key) {
                                    session.error = None;
                                    session.turn_error = None;
                                    session.history_error = None;
                                }
                                cx.notify();
                            })),
                    ),
            );
        }
        if uncertain {
            stack =
                stack.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_size(px(12.))
                        .text_color(ink(DANGER))
                        .child(div().flex_1().child(tr("上一条消息待确认")))
                        .child(control("discard-uncertain", tr("解除待确认")).on_click(
                            cx.listener(|this, _, _, cx| {
                                let key = this.key();
                                if let Some(pending) =
                                    this.workspace_mut().pending_submissions.remove(&key)
                                    && pending.queued
                                {
                                    this.remove_followup_record(&key, &pending.id);
                                }
                                if let Some(session) = this.sessions.get_mut(&key) {
                                    session.uncertain = false;
                                    session.error = None;
                                }
                                this.persist(cx);
                                this.drain_followups(&key, cx);
                                cx.notify();
                            }),
                        )),
                );
        }
        let mut cards = div()
            .id("pending-cards")
            .max_h(px(190.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2();
        let has_cards = !prompts.is_empty();
        for (key, prompt) in prompts {
            cards = cards.child(self.prompt_card(key, prompt, enabled, window, cx));
        }
        if has_cards {
            stack = stack.child(cards);
        }
        for (id, text) in unknown {
            stack = stack.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(12.))
                    .text_color(ink(DANGER))
                    .child(tr("执行结果待确认"))
                    .child(div().flex_1().min_w_0().truncate().child(text))
                    .child(
                        control(SharedString::from(format!("resolve-{id}")), tr("确认中断"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if enabled {
                                    this.resolve_unknown(id.clone());
                                    cx.notify();
                                }
                            })),
                    ),
            );
        }
        stack = stack
            .children(self.teammate_waits(cx))
            .children(controls)
            .children(tasks)
            .children(work)
            .children(queue)
            .children(self.slash_output(cx));
        let files = self.draft_files();
        self.prepare_draft_thumbnails(&files, cx);
        let pasting = self.clipboard_loading();
        let may_edit_files = !loading && !self.creating();
        let composer_text = self.composer.read(cx).value();
        let has_content = !files.is_empty() || !composer_text.trim().is_empty();
        let changing = self.model_controls.busy.contains(&self.key());
        let can_queue = has_content && !changing && !rewrite_pending && !pasting;
        let can_submit = enabled && (running || can_queue)
            && (!has_content || !self.busy_input_saving());
        let stop_only = running && !can_queue;
        let queueing = running && (!files.is_empty() || awaiting_input)
            || self
                .selected
                .as_deref()
                .is_some_and(|key| self.has_followups(key));
        let upload_in_progress = loading
            && self.workspace().is_some_and(|workspace| {
                workspace
                    .pending_submissions
                    .get(&self.key())
                    .is_some_and(|prepared| prepared.staging)
            });
        let upload = self.selected.as_ref()
            .and_then(|key| self.sessions.get(key)?.upload.as_ref())
            .filter(|upload| upload.started.elapsed() >= std::time::Duration::from_millis(180));
        let attachments = self.draft_attachments(&files, upload, may_edit_files, cx);
        let label = if stop_only {
            tr("停止")
        } else if pasting {
            tr("正在粘贴图片")
        } else if upload_in_progress {
            tr("上传附件中")
        } else if self.creating() || loading {
            tr("请稍候")
        } else if queueing && !super::slash_menu::is_side_prompt(&composer_text) {
            tr("加入队列")
        } else {
            tr("发送")
        };
        let button = div()
            .id("send-stop")
            .size(px(26.))
            .flex_none()
            .rounded_full()
            .bg(rgb(if can_submit { 0x272d36 } else { 0xdde2e9 }))
            .when(crate::theme::cloud_post(), |button| {
                button.bg(gpui::rgb(if can_submit { 0xb55687 } else { 0xc8a7bf }))
            })
            .text_color(ink(SURFACE))
            .flex()
            .items_center()
            .justify_center()
            .when(can_submit, |button| {
                button.cursor_pointer().hover(|style| style.bg(rgb(ACCENT)))
            })
            .tooltip(move |window, cx| {
                Tooltip::new(if label == tr("发送") {
                    tr("发送（Enter）")
                } else {
                    label
                })
                .build(window, cx)
            })
            .child(svg_symbol(
                if stop_only {
                    icons::STOP
                } else {
                    icons::ARROW_UP
                },
                15.,
                SURFACE,
            ))
            .on_click(cx.listener(move |this, _, window, cx| {
                if can_submit {
                    if stop_only {
                        this.stop();
                    } else {
                        this.send(window, cx);
                    }
                    cx.notify();
                }
            }));
        let pane_width = f32::from(window.viewport_size().width)
            - if self.sidebar_open && !self.control_panel_open() {
                self.sidebar_width(window) + DIVIDER
            } else {
                0.
            };
        let stacked = self.composer_expanded || pane_width < 585.;
        let reference = self.reference_is_open(window, cx);
        let slash = !reference && self.slash_is_open(window, cx);
        let leading = self.composer_tools(may_edit_files, cx);
        let input = div()
            .id("composer-input")
            .key_context(if slash || reference {
                "HermesComposer HermesCompletionOpen"
            } else {
                "HermesComposer"
            })
            .flex_1()
            .min_w_0()
            .capture_action(cx.listener(move |this, _: &Paste, window, cx| {
                this.paste_composer(may_edit_files, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SendMessage, window, cx| {
                cx.stop_propagation();
                this.send(window, cx);
            }))
            .on_action(cx.listener(move |this, _: &PreviousCompletion, _, cx| {
                if reference {
                    this.move_reference(true, cx);
                } else {
                    this.move_slash(true, cx);
                }
            }))
            .on_action(cx.listener(move |this, _: &NextCompletion, _, cx| {
                if reference {
                    this.move_reference(false, cx);
                } else {
                    this.move_slash(false, cx);
                }
            }))
            .on_action(cx.listener(move |this, _: &AcceptCompletion, window, cx| {
                if reference {
                    this.choose_reference(None, window, cx);
                } else {
                    this.choose_slash(None, window, cx);
                }
            }))
            .on_action(cx.listener(move |this, _: &CloseCompletion, _, cx| {
                if reference {
                    this.dismiss_reference(cx);
                } else {
                    this.dismiss_slash(cx);
                }
            }))
            .child(
                Textarea::new(&self.composer)
                    .small()
                    .appearance(false)
                    .bordered(false)
                    .px_0()
                    .py_0()
                    .text_size(px(13.))
                    .line_height(px(COMPOSER_LINE_HEIGHT)),
            );
        let input = div().flex_1().min_w_0().child(input);
        let input = if !self.composer_expanded && !composer_text.is_empty() {
            let view = cx.entity().downgrade();
            let key = self.key();
            input.on_children_prepainted(move |bounds, window, _| {
                if bounds
                    .first()
                    .is_some_and(|bounds| bounds.size.height > px(COMPOSER_LINE_HEIGHT * 1.5))
                {
                    let view = view.clone();
                    let key = key.clone();
                    window.on_next_frame(move |_, cx| {
                        let _ = view.update(cx, |this, cx| {
                            if this.key() == key
                                && !this.composer_expanded
                                && this.composer.read(cx).text().len() > 0
                            {
                                this.composer_expanded = true;
                                cx.notify();
                            }
                        });
                    });
                }
            })
        } else {
            input
        };
        let voice_active = self.voice.is_conversation();
        let actions = if voice_active { self.voice_conversation_pill(cx) } else { div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(self.model_pills(enabled, cx))
            .child(self.voice_fan(enabled, cx))
            .children((running && can_queue).then(|| {
                icon_button("stop-current-turn", icons::STOP, tr("停止当前回复"))
                    .size(px(26.))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.stop();
                        cx.notify();
                    }))
            }))
            .child(if !running && !has_content {
                self.voice_primary(enabled, cx).into_any_element()
            } else {
                button.into_any_element()
            }) };
        let row = if stacked {
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .min_w_0()
                        .pl(px(12.))
                        .pr(px(6.))
                        .pt(px(2.))
                        .child(input),
                )
                .child(
                    div()
                        .min_h(px(29.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(leading)
                        .child(actions),
                )
        } else {
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .child(leading)
                .child(input)
                .child(actions)
        };
        let composer = panel()
            .id("composer-panel")
            .w_full()
            .rounded(px(6.))
            .when(voice_active, |panel| panel.capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                let key = &event.keystroke;
                if !event.is_held && key.key == "space" && !key.modifiers.control && !key.modifiers.platform && !key.modifiers.alt
                    && this.finish_voice_input(cx)
                {
                    cx.stop_propagation();
                }
            })))
            .children(self.voice_status(cx).map(|activity| div().px_2().pt_1().child(activity)))
            .bg(crate::theme::composer(0xf9f9fb).alpha(0.93))
            .border_color(rgb(if focused { ACCENT } else { LINE }))
            .when(crate::ambience::enabled() || crate::theme::cloud_post(), |panel| {
                crate::ambience::panel(panel, crate::ambience::PANEL_CORNERS, true)
                    .border_color(crate::ambience::edge(focused))
            })
            .when(may_edit_files, |panel| {
                panel
                    .drag_over::<ExternalPaths>(|style, _, _, _| style.border_color(rgb(ACCENT)))
                    .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                        this.drop_files(paths.paths(), cx);
                    }))
            })
            .overflow_hidden()
            .children(
                workspace
                    .filter(|_| !collapsed)
                    .map(|(branch, cwd)| self.composer_workspace_row(branch, cwd, cx)),
            )
            .when(!files.is_empty() || upload.is_some(), |panel| panel.child(attachments))
            .child(row.min_h(px(35.)).px_2().py(px(4.)));
        stack = stack.child(
            div()
                .relative()
                .child(composer)
                .children(crate::theme::cloud_post().then(|| crate::cloud_post::stationery(crate::ambience::Surface::Composer)))
                .children((focused && crate::ambience::effect() == Some(crate::theme::Effect::CloudPost))
                    .then(|| crate::cloud_post::caret(self.composer.clone())))
                .children(
                    crate::ambience::enabled()
                        .then(|| crate::ambience::anchor(crate::ambience::Surface::Composer)),
                )
                .children(status_grip)
                .children(reference.then(|| self.reference_element(pane_width, cx)))
                .children(slash.then(|| self.slash_element(pane_width, cx))),
        );
        div()
            .w_full()
            .flex_none()
            .flex()
            .justify_center()
            .px_3()
            // 冬夜: clear of the drift piled on the status bar.
            .pb(px(crate::ambience::composer_gap()))
            .pt_2()
            .child(stack)
    }

    fn prompt_card(
        &mut self,
        key: String,
        prompt: Prompt,
        enabled: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut card = panel().p_2().flex().flex_col().gap_2().child(
            div()
                .text_size(px(12.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(prompt.label.clone()),
        );
        if prompt.clarify {
            return card
                .child(div().text_size(px(12.)).text_color(ink(MUTED)).child(
                    crate::i18n::format_text!(
                        "{} 个待回答问题",
                        "{} unanswered question(s)",
                        prompt.questions.len()
                    ),
                ))
                .child(
                    div().flex().justify_end().child(
                        primary("open-clarify", tr("回答问题"), enabled).on_click(
                            cx.listener(move |this, _, _, cx| this.show_questions(&key, cx)),
                        ),
                    ),
                );
        }
        if !prompt.detail.is_empty() {
            card = card.child(div().text_size(px(13.)).child(prompt.detail));
        }
        let mut actions = div().flex().flex_wrap().gap_1();
        for (index, option) in prompt.choices.into_iter().enumerate() {
            let label: SharedString = match option.as_str() {
                "once" => tr("允许一次").into(),
                "session" => tr("本会话允许").into(),
                "always" => tr("始终允许").into(),
                "deny" => tr("拒绝").into(),
                _ => option.clone().into(),
            };
            let key = key.clone();
            actions = actions.child(control(index, label).bg(rgb(RAIL)).on_click(cx.listener(
                move |this, _, _, cx| {
                    if enabled {
                        this.answer(key.clone(), option.clone(), cx);
                    }
                },
            )));
        }
        card.child(actions)
    }
}

fn linux_resize_edges() -> impl Iterator<Item = gpui::Stateful<Div>> {
    use gpui::{CursorStyle, MouseButton, ResizeEdge};
    let edge = px(4.);
    let corner = px(8.);
    [
        (
            ResizeEdge::Top,
            CursorStyle::ResizeUpDown,
            div().top_0().left(corner).right(corner).h(edge),
        ),
        (
            ResizeEdge::Bottom,
            CursorStyle::ResizeUpDown,
            div().bottom_0().left(corner).right(corner).h(edge),
        ),
        (
            ResizeEdge::Left,
            CursorStyle::ResizeLeftRight,
            div().left_0().top(corner).bottom(corner).w(edge),
        ),
        (
            ResizeEdge::Right,
            CursorStyle::ResizeLeftRight,
            div().right_0().top(corner).bottom(corner).w(edge),
        ),
        (
            ResizeEdge::TopLeft,
            CursorStyle::ResizeUpLeftDownRight,
            div().top_0().left_0().size(corner),
        ),
        (
            ResizeEdge::TopRight,
            CursorStyle::ResizeUpRightDownLeft,
            div().top_0().right_0().size(corner),
        ),
        (
            ResizeEdge::BottomLeft,
            CursorStyle::ResizeUpRightDownLeft,
            div().bottom_0().left_0().size(corner),
        ),
        (
            ResizeEdge::BottomRight,
            CursorStyle::ResizeUpLeftDownRight,
            div().bottom_0().right_0().size(corner),
        ),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (edge, cursor, element))| {
        element
            .id(("window-resize", index))
            .absolute()
            .cursor(cursor)
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                window.start_window_resize(edge);
            })
    })
}

fn file_chip(name: SharedString) -> Div {
    div()
        .h(px(23.))
        .max_w(px(230.))
        .flex()
        .items_center()
        .gap_1()
        .px_2()
        .rounded(px(4.))
        .border_1()
        .border_color(rgb(0xd8e3f4))
        .bg(rgb(0xf2f6fc))
        .text_size(px(11.))
        .text_color(ink(0x4e647e))
        .child(svg_symbol(icons::LINK, 10., MUTED))
        .child(div().min_w_0().truncate().child(name))
}

fn reaction_picker(
    target: super::message_reactions::Target,
    selected: Option<SharedString>,
    owner: gpui::WeakEntity<Desktop>,
    open: gpui::Entity<bool>,
) -> impl IntoElement {
    use gpui_component::popover::Popover;

    Popover::new("message-reactions")
        .anchor(gpui::Anchor::BottomRight)
        .p_1()
        .on_open_change(move |show, _, cx| open.update(cx, |value, _| *value = *show))
        .trigger(
            Button::new("react-message")
                .ghost()
                .small()
                .compact()
                .size(px(22.))
                .tooltip(tr("添加表情回应"))
                .child(svg_symbol(icons::PLUS, 14., MUTED)),
        )
        .content(move |_, _, cx| {
            let menu = cx.entity().downgrade();
            div().flex().items_center().gap(px(2.)).children(
                super::message_reactions::QUICK.into_iter().enumerate().map(|(i, emoji)| {
                    let owner = owner.clone();
                    let target = target.clone();
                    let menu = menu.clone();
                    div()
                        .id(("reaction-choice", i))
                        .size(px(28.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .cursor_pointer()
                        .text_size(px(16.))
                        .line_height(px(20.))
                        .when(selected.as_deref() == Some(emoji), |choice| choice.bg(rgb(SELECTED)))
                        .hover(|choice| choice.bg(rgb(USER_MESSAGE_BORDER)))
                        .child(emoji)
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            let _ = menu.update(cx, |menu, cx| menu.dismiss(window, cx));
                            let _ = owner.update(cx, |this, cx| this.react(&target, Some(emoji), cx));
                        })
                }),
            )
        })
}

fn reaction_badges(
    pair: super::message_reactions::Pair,
    target: Option<super::message_reactions::Target>,
    owner: gpui::WeakEntity<Desktop>,
) -> Option<Div> {
    if pair.user.is_none() && pair.agent.is_none() {
        return None;
    }
    Some(
        div()
            .flex()
            .items_center()
            .h(px(23.))
            .px(px(MESSAGE_INSET))
            .text_size(px(14.))
            .line_height(px(20.))
            .children(pair.user.map(|emoji| {
                let label = if target.is_some() { tr("移除我的表情回应") } else { tr("我的表情回应") };
                div()
                    .id("user-reaction")
                    .px_1()
                    .rounded(px(4.))
                    .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
                    .child(emoji)
                    .when_some(target, |badge, target| {
                        badge.cursor_pointer().hover(|style| style.bg(rgb(SELECTED)))
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                let _ = owner.update(cx, |this, cx| this.react(&target, None, cx));
                            })
                    })
            }))
            .children(pair.agent.map(|emoji| {
                div()
                    .id("agent-reaction")
                    .px_1()
                    .tooltip(|window, cx| Tooltip::new(tr("智能体的表情回应")).build(window, cx))
                    .child(emoji)
            })),
    )
}

fn message_body(
    row_text: &RowText<'_>,
    id: SharedString,
    row_index: usize,
    message: Message,
    user: bool,
    highlight: Option<u32>,
    timestamp: Option<i64>,
    duration: Option<u64>,
    branch: Option<gpui::Stateful<Div>>,
    rewrite: Option<gpui::Stateful<Div>>,
    inline_editor: Option<AnyElement>,
    images: &TranscriptImages<'_>,
    font_size: gpui::Pixels,
    desktop: &gpui::Entity<Desktop>,
    window: &mut Window,
    cx: &mut gpui::App,
) -> AnyElement {
    let (files, visible) = if user {
        leading_file_refs(message.display())
    } else {
        (Vec::new(), message.display().as_ref())
    };
    let editing = inline_editor.is_some();
    let has_body = editing || !visible.is_empty();
    let writing = !user && crate::ambience::effect() == Some(crate::theme::Effect::CloudPost) && {
        let owner = desktop.read(cx);
        owner.selected.as_ref().and_then(|key| owner.sessions.get(key)).is_some_and(|session| {
            session.running && row_index >= session.rows.len() + session.live.len()
        })
    };
    let attachments = (!files.is_empty()).then(|| {
        div().flex().flex_col().gap_1().pt_1().children(
            files.into_iter().enumerate().map(|(index, (path, name))| {
                remote_file_card(index, name, path, None, desktop, cx)
            }),
        )
    });
    let body = div()
        .relative()
        .w_full()
        .px(px(MESSAGE_INSET))
        .py_2()
        .text_color(ink_alpha((CONVERSATION_INK << 8) | 0xf0))
        .when(user, |body| {
            body.rounded(px(4.))
                .bg(rgba((USER_MESSAGE_BACKGROUND << 8) | 0xe6))
                .border_1()
                .border_color(rgb(if editing { ACCENT } else { USER_MESSAGE_BORDER }))
                .text_color(ink_alpha((CONVERSATION_INK << 8) | 0xe3))
                .line_height((font_size * 1.3).max(px(19.)))
                .when(crate::ambience::enabled() || crate::theme::cloud_post(), |body| {
                    crate::ambience::panel(body, crate::ambience::BUBBLE_CORNERS, true)
                        .border_color(crate::ambience::edge(editing))
                        .children(crate::ambience::enabled().then(|| crate::ambience::anchor(crate::ambience::Surface::Message(row_index))))
                        .when(crate::theme::cloud_post(), |note| {
                            note.child(crate::cloud_post::stationery(crate::ambience::Surface::Message(row_index)))
                        })
                })
        })
        .when_some(highlight.filter(|_| !editing), |body, color| {
            body.bg(rgb(color))
                .rounded(px(4.))
                .border_l_2()
                .border_color(rgb(0xe3b75b))
        })
        .when(editing, |body| body.pr(px(6.)).py(px(5.)))
        .children(inline_editor)
        .children(writing.then(crate::ambience::writing_line))
        .id("message-body")
        .when(!editing && !visible.is_empty(), |body| {
            if user {
                let owner = desktop.downgrade();
                prompt_preview(
                    body,
                    row_text,
                    id.clone(),
                    visible,
                    highlight,
                    font_size,
                    window,
                    cx,
                    move |cx| {
                        let _ = owner.update(cx, |this, cx| {
                            let Some(item) = this.visible_item_for(row_index) else { return };
                            this.list.remeasure_items(item..item + 1);
                            if this.list.logical_scroll_top().item_ix >= item {
                                this.jump_message(row_index);
                            } else {
                                this.following = false;
                            }
                            this.reading_moved(cx);
                            cx.notify();
                        });
                    },
                )
            } else {
                body.child(reply_body(row_text, id.clone(), visible, font_size, images, desktop, window, cx))
            }
        });
    let media = images.strip(message.images(), user, desktop, cx);
    // Assistant source keeps the media directives and Markdown that the transcript projects away.
    let copy = if user { message.display() } else { message.raw() }.clone();
    let copied = window.use_keyed_state(format!("{id}-copied"), cx, |_, _| None::<std::time::Instant>);
    let confirmation = copied.read(cx).is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(1300));
    let owner = desktop.downgrade();
    let action = (!copy.is_empty()).then(|| message_icon_button(
        "copy-message",
        if confirmation { icons::TASK_CHECK } else { icons::COPY },
        if confirmation { tr("已复制消息") } else { tr("复制消息") },
    ).on_click(
        move |_, _, cx| {
            cx.stop_propagation();
            cx.write_to_clipboard(ClipboardItem::new_string(copy.to_string()));
            #[cfg(windows)]
            if cx.read_from_clipboard().and_then(|item| item.text()).as_deref() != Some(copy.as_ref()) {
                copied.update(cx, |at, _| *at = None);
                let _ = owner.update(cx, |this, cx| {
                    this.banner = Some(tr("无法写入剪贴板，请再复制一次").into());
                    cx.notify();
                });
                return;
            }
            copied.update(cx, |at, _| *at = Some(std::time::Instant::now()));
            let _ = owner.update(cx, |_, cx| {
                cx.notify();
                cx.spawn(async move |owner, cx| {
                    cx.background_executor().timer(std::time::Duration::from_millis(1300)).await;
                    let _ = owner.update(cx, |_, cx| cx.notify());
                }).detach();
            });
        },
    ));
    let time = timestamp
        .and_then(|seconds| DateTime::<Utc>::from_timestamp(seconds, 0))
        .map(|at| at.with_timezone(&Local));
    let show_timestamps = desktop.read(cx).settings.display.timestamps;
    let (edit, retry) = if user {
        (rewrite, None)
    } else {
        (None, rewrite)
    };
    let (pair, target) = desktop.read(cx).message_reactions(row_index);
    let open = window.use_keyed_state(format!("{id}-reacting"), cx, |_, _| false);
    let show_actions = target.is_some() && *open.read(cx);
    let picker = target.clone().map(|target| {
        reaction_picker(target, pair.user.clone(), desktop.downgrade(), open)
    });
    let badges = reaction_badges(pair, target, desktop.downgrade());
    let footer = div()
        .h(px(23.))
        .flex()
        .justify_end()
        .items_center()
        .gap_2()
        .pl_1()
        .pr(px(4.))
        .when(!show_actions, |actions| {
            actions.invisible().group_hover("message", |style| style.visible())
        })
        .children(duration.map(|milliseconds| {
            let duration = crate::session_timing::format_duration(milliseconds);
            div()
                .text_size(px(11.))
                .text_color(ink(MUTED))
                .child(crate::i18n::format_text!("耗时 {duration}", "Took {duration}"))
        }))
        .children(time.map(|at| {
            let full = SharedString::from(at.format(tr("%Y年%-m月%-d日 %H:%M:%S")).to_string());
            let shown = if show_timestamps {
                format!("[{}] {}", at.format("%H:%M"), at.format(tr("%-m月%-d日 %H:%M")))
            } else {
                at.format(tr("%-m月%-d日 %H:%M")).to_string()
            };
            div()
                .id("message-time")
                .text_size(px(11.))
                .text_color(ink(0x79818b))
                .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
                .child(shown)
        }))
        .children(
            (!user)
                .then(|| desktop.read(cx).bookmark_for(row_index, visible))
                .flatten()
                .map(|mark| {
                    use gpui_component::menu::DropdownMenu;
                    let weak = desktop.downgrade();
                    let marked = desktop.read(cx).workspace().is_some_and(|ws| {
                        ws.bookmarks
                            .iter()
                            .any(|b| super::message_bookmarks::same_message(b, &mark))
                    });
                    Button::new("reply-more")
                        .ghost()
                        .small()
                        .child(svg_symbol(
                            if marked {
                                icons::MODEL_STAR_FILLED
                            } else {
                                icons::ELLIPSIS
                            },
                            13.,
                            MUTED,
                        ))
                        .tooltip(tr("更多操作"))
                        .dropdown_menu_with_anchor(gpui::Anchor::BottomRight, move |menu, _, _| {
                            let mark = mark.clone();
                            menu.item(tab_view::menu_item(
                                &weak,
                                if marked {
                                    tr("取消收藏")
                                } else {
                                    tr("收藏消息")
                                },
                                icons::MODEL_STAR,
                                true,
                                move |this, _, cx| this.toggle_bookmark(mark.clone(), cx),
                            ))
                        })
                }),
        )
        .children(picker)
        .children(branch)
        .children(edit)
        .children(action)
        .children(retry);
    if user {
        div()
            .id(id)
            .relative()
            .group("message")
            .when(has_body, |message| message.child(body))
            .children(attachments)
            .children(media)
            .children(badges.filter(|_| !editing))
            .children((!editing).then(|| {
                footer
                    .absolute()
                    .right(px(4.))
                    .top(px(4.))
                    .rounded(px(4.))
                    .bg(rgb(highlight.unwrap_or(USER_MESSAGE_BACKGROUND)))
            }))
            .into_any_element()
    } else {
        div()
            .id(id)
            .group("message")
            .when(has_body, |message| message.child(body))
            .children(media)
            .child(div().flex().items_center().children(badges).child(footer.flex_1()))
            .into_any_element()
    }
}

fn background_result_row(
    row_text: &RowText<'_>,
    id: SharedString,
    index: usize,
    notice: crate::background_notice::BackgroundNotice,
    expanded: bool,
    highlight: Option<u32>,
    size: gpui::Pixels,
    images: &TranscriptImages<'_>,
    desktop: &gpui::Entity<Desktop>,
    window: &mut Window,
    app: &mut gpui::App,
) -> Div {
    let open = expanded || highlight == Some(0xfff2ce);
    let revision = desktop.read(app).view_revision;
    let weak = desktop.downgrade();
    let glyph = if notice.process {
        icons::TERMINAL
    } else {
        icons::FORK
    };
    let title = div()
        .id(("background-result-toggle", index))
        .h(px(23.))
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(MESSAGE_INSET))
        .text_size(px(12.))
        .text_color(ink(crate::style::SCAFFOLD_INK))
        .rounded(px(4.))
        .cursor_pointer()
        .hover(|row| row.text_color(ink(MUTED)))
        .child(svg_symbol(glyph, 13., crate::style::SCAFFOLD_INK).flex_none())
        .child(div().min_w_0().truncate().child(notice.label))
        .child(
            svg_symbol(
                if open {
                    icons::CHEVRON_DOWN
                } else {
                    icons::CHEVRON_RIGHT
                },
                10.,
                MUTED,
            )
            .flex_none(),
        )
        .on_click(move |_, _, app| {
            let _ = weak.update(app, |desktop, cx| {
                if desktop.view_revision == revision {
                    desktop.hold_transcript_row_position(index);
                    if !desktop.expanded.remove(&index) {
                        desktop.expanded.insert(index);
                    }
                    cx.notify();
                }
            });
        });
    div()
        .w_full()
        .min_w_0()
        .when_some(highlight, |row, color| row.bg(rgb(color)).rounded(px(4.)))
        .child(title)
        .when(open, |row| {
            let scroll = window
                .use_keyed_state(format!("{id}-background-scroll"), app, |_, _| {
                    gpui::ScrollHandle::new()
                })
                .read(app)
                .clone();
            let output = if notice.report.is_empty() {
                transcript_markdown(row_text, id.clone(), notice.raw.clone(), true, size, window, app)
            } else {
                reply_body(
                    row_text,
                    id.clone(),
                    &notice.report,
                    size,
                    images,
                    desktop,
                    window,
                    app,
                )
            };
            let raw = notice.raw;
            row.child(
                div()
                    .ml(px(MESSAGE_INSET))
                    .my_1()
                    .min_w_0()
                    .relative()
                    .rounded(px(5.))
                    .border_1()
                    .border_color(rgb(0xe2e7ee))
                    .bg(rgba(0xf6f8fac8))
                    .child(
                        div()
                            .id(("background-report-scroll", index))
                            .max_h(px(335.))
                            .px_3()
                            .py_2()
                            .pr(px(38.))
                            .overflow_y_scroll()
                            .track_scroll(&scroll)
                            .on_scroll(|_, _, cx| cx.stop_propagation())
                            .child(output),
                    )
                    .child(Scrollbar::vertical(&scroll))
                    .child(
                        icon_button("copy-background-notice", icons::COPY, tr("复制通知原文"))
                            .absolute()
                            .top(px(6.))
                            .right(px(12.))
                            .on_click(move |_, _, app| {
                                app.write_to_clipboard(ClipboardItem::new_string(raw.to_string()))
                            }),
                    ),
            )
        })
}

pub(super) fn download_edge(percent: Option<f32>) -> Div {
    div().absolute().bottom_0().left_0().right_0().h(px(2.)).overflow_hidden()
        .child(gpui_component::progress::Progress::new("attachment-download-edge")
            .with_size(px(2.)).color(ink(ACCENT)).accessibility_label(tr("下载中"))
            .value(percent.unwrap_or_default()).loading(percent.is_none()))
}

fn remote_file_card(
    index: usize,
    label: &str,
    path: &str,
    fragment: Option<&str>,
    desktop: &gpui::Entity<Desktop>,
    app: &mut gpui::App,
) -> gpui::Stateful<Div> {
    let state = desktop.read(app);
    let Some(session) = state.selected.clone().filter(|_| gateway_path(path, true)) else {
        return file_chip(label.to_owned().into()).id(("message-file", index));
    };
    let (saving, status) = state.conversation_download_status(&session, path);
    use super::attachment_cache::{Source, Stage};
    use super::workspace_files::DownloadStatus;
    let download_tip = status.map(DownloadStatus::label);
    let saving_progress = match status { Some(DownloadStatus::Saving(_, percent)) => Some(*percent), _ => None };
    let path = path.to_owned();
    let fragment = fragment.map(str::to_owned);
    let tip: SharedString = match &fragment {
        Some(fragment) => format!("{path}#{fragment}"),
        None => path.clone(),
    }
    .into();
    #[cfg(windows)]
    let tip: SharedString = format!("{tip} · {}", tr("拖到其他应用")).into();
    let download_owner = desktop.downgrade();
    let preview_owner = download_owner.clone();
    let download_session = session.clone();
    let download_path = path.clone();
    let file_icon = if path
        .rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("xlsx"))
    {
        icons::LIST_DETAILS
    } else {
        icons::FILE_TEXT
    };
    let drag_file = Source::File(path.clone().into());
    let scope = state.active_workspace_scope();
    let cached = scope.as_ref().and_then(|scope| state.cached_attachment(scope, drag_file.clone()));
    let ready = cached.as_ref().and_then(|status| match &*status.borrow() {
        Stage::Ready(file) => Some(file.clone()),
        _ => None,
    });
    let cached_progress = cached.as_ref().and_then(|status| match &*status.borrow() {
        Stage::Preparing { percent, .. } => Some(*percent),
        _ => None,
    });
    let downloading = saving || cached_progress.is_some();
    let (download_label, download_icon) = match (downloading, ready.is_some()) {
        (true, true) => (tr("保存中…"), icons::SAVE),
        (true, false) => (tr("下载中"), icons::DOWNLOAD),
        (false, true) => (tr("另存为"), icons::SAVE),
        (false, false) => (tr("下载"), icons::DOWNLOAD),
    };
    let progress = saving_progress.or(cached_progress);
    let (size, fetch_size) = scope.as_ref().map_or((None, false), |scope| state.attachment_file_metadata(scope, &path));
    if fetch_size && let Some(scope) = scope {
        let owner = desktop.downgrade();
        let path = path.clone();
        app.defer(move |app| { let _ = owner.update(app, |view, cx| view.read_attachment_size(scope, path, cx)); });
    }
    let card = div()
        .relative().overflow_hidden()
        .id(("message-file", index))
        .w_full()
        .max_w(px(615.))
        .min_w_0()
        .rounded(px(5.))
        .border_1()
        .border_color(rgb(0xdce4ef))
        .bg(rgba(0xf7f9fbd9))
        .child(
            div()
                .min_w_0()
                .w_full()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(8.))
                .py(px(5.))
                .child(
                    div()
                        .size(px(24.))
                        .flex_none()
                        .rounded(px(4.))
                        .bg(rgb(0xf0f3f7))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(svg_symbol(file_icon, 14., MUTED)),
                )
                .child(
                    div()
                        .id("attachment-name")
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(ink(INK))
                        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                        .child(label.to_owned()),
                )
                .children(size.map(|size| div().flex_none().text_size(px(10.)).text_color(ink(MUTED))
                    .child(crate::upload_progress::size_label(size))))
                .child(div().flex_1())
                .child(
                    attachment_action(
                        "download-attachment",
                        download_label,
                        download_icon,
                        !downloading,
                    )
                        .min_w(px(75.))
                        .justify_center()
                        .child(download_label)
                        .when_some(download_tip, |button, tip| {
                            button.tooltip(move |window, cx| {
                                Tooltip::new(tip.clone()).build(window, cx)
                            })
                        })
                        .when(!downloading, |button| {
                            button.on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                let _ = download_owner.update(cx, |this, cx| {
                                    this.download_conversation_file(
                                        &download_session,
                                        &download_path,
                                        cx,
                                    );
                                });
                            })
                        }),
                )
                .child(
                    attachment_action("preview-attachment", tr("预览"), icons::EYE, true)
                        .child(tr("预览"))
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            let _ = preview_owner.update(cx, |this, cx| {
                                this.open_conversation_file(
                                    &session,
                                    path.clone(),
                                    fragment.clone(),
                                    window,
                                    cx,
                                );
                            });
                        }),
                )
                .children(ready.map(|file| {
                    let owner = desktop.downgrade();
                    let label = tr("打开所在文件夹");
                    attachment_action("reveal-cached-attachment", label, icons::FOLDER_OPEN, true)
                        .w(px(28.))
                        .px_0()
                        .justify_center()
                        .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            if file.path.is_file() {
                                cx.reveal_path(&file.path);
                            } else {
                                let _ = owner.update(cx, |this, cx| {
                                    this.banner = Some(tr("缓存文件已不存在").into());
                                    cx.notify();
                                });
                            }
                        })
                })),
        );
    #[cfg(windows)]
    let card = super::chat_drag::attach(card, desktop, drag_file, app);
    card.children(progress.map(download_edge))
}

fn attachment_action(
    id: &'static str,
    label: &'static str,
    icon: &'static str,
    enabled: bool,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .aria_label(label)
        .h(px(24.))
        .px_2()
        .flex_none()
        .flex()
        .items_center()
        .gap_1()
        .rounded(px(4.))
        .border_1()
        .border_color(rgb(0xdce4ef))
        .bg(rgba(0xffffff82))
        .text_size(px(11.))
        .text_color(ink(MUTED))
        .child(svg_symbol(icon, 13., MUTED))
        .when(enabled, |button| {
            button.cursor_pointer().hover(|button| button.bg(rgb(0xe9eff8)).text_color(ink(INK)))
        })
        .when(!enabled, |button| button.opacity(0.55).cursor_default())
}

fn reply_body(
    row_text: &RowText<'_>,
    id: SharedString,
    text: &str,
    font_size: gpui::Pixels,
    images: &TranscriptImages<'_>,
    desktop: &gpui::Entity<Desktop>,
    window: &mut Window,
    app: &mut gpui::App,
) -> AnyElement {
    let (without_themes, themes) = super::theme_designer::theme_fences(text);
    let text = if themes.is_empty() { text } else { without_themes.as_str() };
    let mut parts = reply_files(text, false);
    if parts.is_empty() && themes.is_empty() {
        parts.push(ReplyPart::Text(text));
    }
    let app_state = desktop.read(app);
    let cwd = app_state
        .selected
        .as_ref()
        .and_then(|id| {
            app_state
                .sessions
                .get(id)
                .map(|session| session.cwd.clone())
        })
        .unwrap_or_default();
    let reply_file =
        |index, path: &str, label: &str, fragment: Option<&str>, app: &mut gpui::App| {
            if (!cwd.is_empty() || gateway_path(path, false))
                && let Some(image) =
                    crate::media::ChatImage::from_reference(&scoped_path(&cwd, path))
                && let Some(preview) = images.strip(&[image], false, desktop, app)
            {
                return div()
                    .id(("reply-image", index))
                    .child(preview)
                    .into_any_element();
            }
            remote_file_card(index, label, path, fragment, desktop, app).into_any_element()
        };
    let mut body = div().w_full().flex().flex_col().gap(px(PARAGRAPH_GAP));
    let mut file_index = 0;
    for (index, part) in parts.into_iter().enumerate() {
        match part {
            ReplyPart::Text(text) if !text.trim().is_empty() => {
                let prose_id = SharedString::from(format!("{id}-prose-{index}"));
                let prepared =
                    window.use_keyed_state(format!("reply-text-{prose_id}"), app, |_, _| {
                        ReplyText::new(text)
                    });
                if prepared.read(app).source.as_ref() != text {
                    prepared.update(app, |prepared, _| *prepared = ReplyText::new(text));
                }
                let prepared = prepared.read(app);
                let caption = prepared.caption.clone();
                let links = prepared.links.clone();
                if !caption.trim().is_empty() {
                    body = body.child(transcript_markdown(row_text, prose_id, caption, false, font_size, window, app));
                }
                for link in links.iter() {
                    body = body.child(reply_file(
                        file_index,
                        &link.path,
                        &link.label,
                        link.fragment.as_deref(),
                        app,
                    ));
                    file_index += 1;
                }
            }
            ReplyPart::File { path, label } => {
                body = body.child(reply_file(file_index, path, label, None, app));
                file_index += 1;
            }
            _ => {}
        }
    }
    for (index, folder) in themes.into_iter().enumerate() {
        body = body.child(super::theme_designer::theme_card(&id, index, folder, desktop, app));
    }
    body.into_any_element()
}

struct ReplyText {
    source: SharedString,
    caption: SharedString,
    links: Arc<[ReplyLink]>,
}

impl ReplyText {
    fn new(source: &str) -> Self {
        let rendered = chat_markdown::render_prose_fences(source);
        let (caption, links) = reply_links(&rendered);
        Self {
            source: source.to_owned().into(),
            caption: preserve_chat_breaks(caption).into_owned().into(),
            links: links.into(),
        }
    }
}

fn transcript_image_width(desktop: &Desktop, window: &Window) -> f32 {
    let sidebar = if desktop.sidebar_open && !desktop.control_panel_open() {
        desktop.sidebar_width(window)
    } else {
        0.
    };
    (f32::from(window.viewport_size().width) - sidebar - TRANSCRIPT_INSET - desktop.transcript_right_inset(window) - 2. * MESSAGE_INSET)
        .max(180.)
}

pub(in crate::app) fn markdown(
    id: SharedString,
    text: SharedString,
    user: bool,
    font_size: gpui::Pixels,
    window: &Window,
) -> AnyElement {
    let source = if user { escape_markdown(&text) } else { text };
    styled_markdown(TextView::markdown(id, source), user, font_size, window)
}

pub(super) fn prompt_preview(
    body: gpui::Stateful<Div>,
    row: &RowText<'_>,
    id: SharedString,
    text: &str,
    highlight: Option<u32>,
    font_size: gpui::Pixels,
    window: &Window,
    cx: &mut gpui::App,
    on_resize: impl Fn(&mut gpui::App) + 'static,
) -> gpui::Stateful<Div> {
    // Clamp the selectable document after wrapping, so width, zoom and hard
    // breaks all count. Keep the fade inside that height to avoid a second
    // layout shift when the text view reports overflow after its first paint.
    let state = row.state(id.clone(), &escape_markdown(text), cx);
    let search_target = highlight == Some(0xfff2ce);
    let expanded = row.expanded(&id, cx);
    let folded = !expanded && !search_target;
    let view = TextView::new(&state).when(folded, |view| view.max_lines(5));
    let body = body.child(styled_markdown(view, true, font_size, window));
    if search_target || (folded && !state.read(cx).is_clamped()) {
        return body;
    }

    let toggle = row.toggle(id);
    let activate = move |event: &gpui::ClickEvent, _: &mut Window, cx: &mut gpui::App| {
        if let gpui::ClickEvent::Mouse(click) = event
            && ((click.down.position - click.up.position).magnitude() > 4.
                || click.down.click_count > 1
                || click.down.modifiers.shift)
        {
            return;
        }
        cx.stop_propagation();
        toggle(cx);
        on_resize(cx);
    };
    if expanded {
        return body.child(
            div().flex().justify_center().pt_1().child(
                div()
                    .id("prompt-collapse")
                    .aria_label(tr("收起"))
                    .cursor_pointer()
                    .rounded_full()
                    .px_3()
                    .h(px(24.))
                    .flex()
                    .items_center()
                    .hover(|button| button.bg(rgb(SELECTED)))
                    .child(svg_symbol(icons::ARROW_UP, 15., SECONDARY))
                    .on_click(activate),
            ),
        );
    }
    let surface = rgb(highlight.unwrap_or(USER_MESSAGE_BACKGROUND));
    let corners = if highlight.is_none() && (crate::ambience::enabled() || crate::theme::cloud_post()) {
        crate::ambience::BUBBLE_CORNERS
    } else {
        [4.; 4]
    };
    // The message actions live outside this hit area. Leave the selectable
    // text in front of the bubble's click handler for drag selection.
    body.aria_label(tr("展开全文"))
        .cursor_pointer()
        .on_click(activate)
        .child(
            div()
                .absolute().bottom_0().left_0().right_0()
                .rounded_bl(px(corners[3] - 1.))
                .rounded_br(px(corners[2] - 1.))
                .h((font_size * 2.6).max(px(40.)) + gpui::rems(0.5).to_pixels(window.rem_size()))
                .bg(gpui::linear_gradient(
                    180.,
                    gpui::linear_color_stop(surface.alpha(0.), 0.),
                    gpui::linear_color_stop(surface, 1.),
                )),
        )
}

pub(super) fn transcript_markdown(
    row: &RowText<'_>,
    id: SharedString,
    text: SharedString,
    user: bool,
    font_size: gpui::Pixels,
    window: &Window,
    cx: &mut gpui::App,
) -> AnyElement {
    let source = if user { escape_markdown(&text) } else { text };
    styled_markdown(row.view(id, source, cx), user, font_size, window)
}

fn styled_markdown(view: TextView, user: bool, font_size: gpui::Pixels, window: &Window) -> AnyElement {
    let style = TextViewStyle {
        heading_base_font_size: font_size,
        paragraph_gap: gpui::rems(PARAGRAPH_GAP / f32::from(window.rem_size())),
        ..Default::default()
    };
    if user {
        // Keep the original prompt as literal selectable text.
        return view
            .style(style)
            .selectable(true)
            .into_any_element();
    }
    let table = crate::theme::table();
    view
        .when(crate::ambience::effect() == Some(crate::theme::Effect::CloudPost), |text| text.stream_fade(true))
        .style(
            style
                .code_block(chat_markdown::code_fence_style(px(120.)))
                .table(
                    gpui::StyleRefinement::default()
                        .rounded(px(8.))
                        .bg(table.surface)
                        .border_color(table.line),
                )
                .table_head(gpui::StyleRefinement::default().font_weight(gpui::FontWeight::SEMIBOLD))
                .table_cell(gpui::StyleRefinement::default().border_color(table.line)),
        )
        .markdown_extensions(chat_markdown::code_fences())
        .inline_code_style(
            gpui::StyleRefinement::default()
                .font_family(crate::theme::code_family())
                .text_size(font_size * 0.9)
                .px(px(3.))
                .py(px(1.))
                .rounded(px(4.))
                .bg(rgba(0x1414140d))
                .text_color(ink_alpha(0x141414e0)),
        )
        .selectable(true)
        .code_block_actions(|code, _, _| chat_markdown::copy_fence(code.code()))
        .into_any_element()
}

fn escape_markdown(value: &str) -> SharedString {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.replace("\r\n", "\n").chars() {
        match ch {
            '\n' => {
                escaped.push_str("<br>");
                continue;
            }
            '&' => {
                escaped.push_str("&amp;");
                continue;
            }
            ':' | '.' | '@' => {
                // Character references keep literal URLs and email addresses out of GFM autolinks.
                escaped.push_str(match ch {
                    ':' => "&#58;",
                    '.' => "&#46;",
                    _ => "&#64;",
                });
                continue;
            }
            _ => {}
        }
        if matches!(
            ch,
            '\\' | '`'
                | '*'
                | '_'
                | '{'
                | '}'
                | '['
                | ']'
                | '('
                | ')'
                | '#'
                | '+'
                | '-'
                | '!'
                | '>'
                | '<'
                | '|'
                | '~'
        ) {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped.into()
}

fn command_receipt_row(receipt: &crate::command_receipt::CommandReceipt, index: usize) -> Div {
    let command = match &receipt.task_id {
        Some(id) => format!("/{} · {id}", receipt.command),
        None => format!("/{}", receipt.command),
    };
    let output = SharedString::from(receipt.output.clone());
    let multiline = output.contains('\n') || output.chars().take(150).count() == 150;
    let name = div()
        .flex_none()
        .font_family(crate::theme::code_family())
        .child(command);
    let content = if multiline {
        div()
            .w(gpui::relative(0.72))
            .max_w(px(600.))
            .min_w_0()
            .flex()
            .flex_col()
            .gap_1()
            .child(name)
            .child(
                div()
                    .id(("command-receipt-output", index))
                    .max_h(px(148.))
                    .overflow_y_scroll()
                    .font_family(crate::theme::code_family())
                    .text_color(ink(0x818991))
                    .child(output),
            )
    } else {
        div()
            .max_w_full()
            .min_w_0()
            .flex()
            .items_start()
            .gap(px(6.))
            .child(name)
            .children((!output.is_empty()).then(|| div().min_w_0().child(format!("·  {output}"))))
    };
    div()
        .w_full()
        .flex()
        .justify_center()
        .px_3()
        .py(px(7.))
        .text_size(px(11.5))
        .line_height(px(17.))
        .text_color(ink(0x838b94))
        .child(content)
}

fn reasoning_row(
    index: usize,
    revision: u64,
    text: SharedString,
    duration: Option<String>,
    expanded: bool,
    desktop: gpui::WeakEntity<Desktop>,
) -> AnyElement {
    div()
        .w_full()
        .px(px(MESSAGE_INSET))
        .child(
            div()
                .id("reasoning-disclosure")
                .h(px(23.))
                .flex()
                .items_center()
                .gap(px(5.))
                .cursor_pointer()
                .text_size(px(12.))
                .text_color(ink(MUTED))
                .hover(|row| row.text_color(ink(SECONDARY)))
                .on_click(move |_, _, cx| {
                    let _ = desktop.update(cx, |this, cx| {
                        if this.view_revision != revision {
                            return;
                        }
                        if !this.expanded.remove(&index) {
                            this.expanded.insert(index);
                        }
                        if this.following {
                            this.sync_list();
                        }
                        cx.notify();
                    });
                })
                .child(tr("思考"))
                .child(svg_symbol(
                    if expanded {
                        icons::CHEVRON_DOWN
                    } else {
                        icons::CHEVRON_RIGHT
                    },
                    12.,
                    MUTED,
                ))
                .children(duration.map(|duration| {
                    div().flex_none().min_w(px(48.)).text_size(px(10.)).child(duration)
                })),
        )
        .when(expanded, |this| {
            this.child(
                div()
                    .id("reasoning-text")
                    .max_h(px(180.))
                    .overflow_y_scroll()
                    .pb(px(2.))
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(ink(0x858c94))
                    .child(text),
            )
        })
        .into_any_element()
}
