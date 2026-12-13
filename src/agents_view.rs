//! Agents in the sidebar, and the agents panel: the roster, an agent's page,
//! the agent editor, group chats and the new-group form.

#[path = "agent_roster_view.rs"]
mod roster_view;
#[path = "screen_view.rs"]
mod screen_view;

use crate::app::agents::roster::{self, ActivityFilter, Band, Kind, SectionEdit};
use crate::theme::{ink, rgb, rgba};

use crate::i18n::text as tr;

use gpui::{
    Context, Div, Focusable, IntoElement, ObjectFit, SharedString, Stateful, Window, div, img,
    prelude::*, px,
};
use gpui_component::{
    Disableable,
    button::{Button, ButtonVariants},
    menu::{DropdownMenu, PopupMenuItem},
};

use crate::app::agent_config::{AgentConfig, Checklist, ModelFields, ModelConfirmation, Section};
use crate::app::agents::deliveries::{Delivery, State};
use crate::app::agents::{
    Activity, Agent, COLORS, Line, MAX_MEMBERS, MIN_MEMBERS, MemberPhase, NOTES_LIMIT,
    PURPOSE_LIMIT, Pause, Room, RoomProgress, RoomSettings, RoomState, RoomTools, Selection,
    handle, hermes_taken, paused_discussions,
};
use crate::session::string;
use std::collections::HashMap;

use super::{
    ACCENT, DANGER, Desktop, INK, LINE, MUTED, SECONDARY, SELECTED, SURFACE,
    USER_MESSAGE_BACKGROUND, USER_MESSAGE_BORDER, control, icon_button, icons, panel, primary,
    svg_symbol,
};

/// An agent's picture or initial, kept apart from `Desktop` for menus.
#[derive(Clone)]
pub(super) struct Face {
    image: Option<std::sync::Arc<gpui::RenderImage>>,
    swatch: u32,
    initial: String,
}

pub(super) fn avatar(face: &Face, size: f32) -> Div {
    let base = div()
        .size(px(size))
        .flex_none()
        .rounded_full()
        .overflow_hidden();
    match &face.image {
        Some(image) => base.child(img(image.clone()).size_full().object_fit(ObjectFit::Cover)),
        None => base
            .bg(gpui::rgb(face.swatch))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px((size * 0.46).round()))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(gpui::rgb(0xffffff))
            .child(face.initial.clone()),
    }
}

impl Desktop {
    /// A round picture of the agent, or its initial on its colour.
    fn agent_avatar(&self, agent: &Agent, size: f32) -> Div {
        avatar(&self.agent_face(agent), size)
    }

    /// What an agent's avatar is drawn from, owned so a menu can draw it later.
    pub(super) fn agent_face(&self, agent: &Agent) -> Face {
        Face {
            image: self.agents.avatars.get(&agent.name).cloned(),
            swatch: agent.swatch(),
            initial: agent.initial(),
        }
    }

    /// The tools a group chat member's reply used, from the gateway's
    /// `turn.tools` record. A few show as rows; more fold under one line.
    fn room_tools(&self, seq: u64, tools: &RoomTools, cx: &mut Context<Self>) -> Div {
        const SHOWN: usize = 3;
        let total = tools.records.len() + tools.omitted as usize;
        let folds = tools.records.len() > SHOWN;
        let open = !folds || self.agents.tools_open.contains(&tools.message);
        let failed = tools.records.iter().filter(|record| record.failed).count();
        let message = tools.message.clone();
        div()
            .flex()
            .flex_col()
            .font(crate::style::interface_font())
            .when(folds, |list| {
                list.child(
                    crate::app::tool_view::recorded_tools_summary(seq as usize, open, total, failed)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.agents.tools_open.remove(&message) {
                                this.agents.tools_open.insert(message.clone());
                            }
                            cx.notify();
                        })),
                )
            })
            .when(open, |list| {
                list.children(tools.records.iter().map(|record| {
                    crate::app::tool_view::recorded_tool_row(
                        &record.name,
                        record.failed,
                        record.duration,
                    )
                    .when(folds, |row| row.pl(px(19.)))
                }))
                .when(tools.omitted > 0, |list| {
                    list.child(
                        div()
                            .h(px(20.))
                            .flex()
                            .items_center()
                            .when(folds, |row| row.pl(px(19.)))
                            .text_size(px(12.))
                            .text_color(ink(MUTED))
                            .child(crate::i18n::format_text!(
                                "另有 {} 次调用没有记录",
                                "{} more call(s) not recorded",
                                tools.omitted
                            )),
                    )
                })
            })
    }

    fn member_avatar(&self, profile: &str, size: f32) -> Div {
        match self.agents.agent(profile) {
            Some(agent) => self.agent_avatar(agent, size),
            None => div()
                .size(px(size))
                .flex_none()
                .rounded_full()
                .bg(rgb(0xd5dbe5)),
        }
    }

    /// The most pressing thing waiting on the Agents tab, for a dot beside its label.
    pub(super) fn agents_attention(&self) -> Option<Activity> {
        let agents = self
            .agents
            .listed()
            .into_iter()
            .filter_map(|agent| self.agent_activity(agent));
        let rooms = self
            .agents
            .rooms
            .iter()
            .filter_map(|room| self.room_activity(room));
        agents
            .chain(rooms)
            .filter(|activity| *activity != Activity::Working)
            .min_by_key(|activity| *activity as u8)
    }

    /// The sidebar's Agents tab: every agent as a chat, then the group chats.
    pub(super) fn agents_page(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let state = &self.agents.organization;
        let query = roster::needle(&self.roster_search.read(cx).value());
        let filtered =
            !query.is_empty() || state.kind != Kind::All || state.activity != ActivityFilter::All;
        let taken = hermes_taken(&self.agents.roster);
        let now = chrono::Utc::now().timestamp_millis() as f64 / 1000.;
        let matches = |agent: &&Agent| {
            state.kind != Kind::Rooms
                && agent.matches_search(&query, taken)
                && agent.matches_activity(state.activity, now, || self.agent_activity(agent))
        };
        let listed: Vec<_> = self.agents.listed().into_iter().filter(matches).collect();
        let hidden: Vec<_> = self.agents.hidden().into_iter().filter(matches).collect();
        let rooms: Vec<_> = self
            .agents
            .rooms
            .iter()
            .filter(|room| {
                self.agents.groups_capable == Some(true)
                    && state.kind != Kind::Agents
                    && room.matches_search(&query)
                    && state
                        .activity
                        .matches(room.updated_at, now, || self.room_activity(room))
            })
            .collect();
        let no_matches = filtered && listed.is_empty() && hidden.is_empty() && rooms.is_empty();
        let current = self.current_bot_chat();
        let mut list = div()
            .id("agents-page")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_2()
            .pb_2()
            .flex()
            .flex_col()
            .children(state.error.clone().map(|message| {
                error_note(message).flex().items_center().child(
                    icon_button("dismiss-roster-error", icons::TAB_CLOSE, tr("关闭")).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.agents.organization.error = None;
                            cx.notify();
                        }),
                    ),
                )
            }))
            .children((state.kind != Kind::Rooms).then(|| {
                page_section(icons::ROBOT, tr("智能体"))
                    .children(self.can_organize().then(|| {
                        icon_button("new-section", icons::FOLDER, tr("新建分组"))
                            .size(px(21.))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.section_dialog(SectionEdit::Create(None), window, cx)
                            }))
                    }))
                    .child(
                        icon_button("agents-manage", icons::ELLIPSIS, tr("管理智能体和群聊"))
                            .size(px(21.))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_agents(Selection::None, window, cx)
                            })),
                    )
            }));
        if no_matches {
            list = list.child(div().px_2().py_1().child(quiet(tr("没有匹配的结果"))));
        }
        if listed.is_empty() && !filtered {
            let status = if hidden.is_empty() || !self.agents.ready {
                self.agents_status()
            } else {
                tr("所有智能体都已隐藏")
            };
            list = list.child(div().px_2().py_1().child(quiet(status)));
        }
        if state.kind != Kind::Rooms {
            for (band, rows) in roster::bands(&self.settings.bot_sections, listed, filtered) {
                match band {
                    Band::Section(section) => {
                        let open = filtered || !state.collapsed.contains(&section.id);
                        list = list.child(self.section_heading(
                            section,
                            rows.len(),
                            open,
                            filtered,
                            cx,
                        ));
                        if !open {
                            continue;
                        }
                    }
                    Band::Pinned => list = list.child(list_heading(tr("已置顶"))),
                    Band::Unassigned if !self.settings.bot_sections.is_empty() => {
                        list = list.child(list_heading(tr("未分组")));
                    }
                    _ => {}
                }
                list = list.children(
                    rows.into_iter()
                        .map(|agent| self.sidebar_agent_row(agent, current.as_deref(), cx)),
                );
            }
        }
        if !hidden.is_empty() {
            let open = filtered || self.agents.show_hidden;
            list = list.child(
                div()
                    .id("agents-hidden-toggle")
                    .mt_1()
                    .h(px(26.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .rounded(px(5.))
                    .text_size(px(11.))
                    .text_color(ink(MUTED))
                    .when(!filtered, |row| {
                        row.cursor_pointer()
                            .hover(|style| style.bg(rgb(super::sidebar_view::SIDEBAR_HOVER)))
                            .child(svg_symbol(
                                if open {
                                    icons::CHEVRON_DOWN
                                } else {
                                    icons::CHEVRON_RIGHT
                                },
                                11.,
                                MUTED,
                            ))
                    })
                    .child(tr("已隐藏"))
                    .child(
                        div()
                            .text_color(ink(0xa3abb8))
                            .child(hidden.len().to_string()),
                    )
                    .when(!filtered, |row| {
                        row.on_click(cx.listener(|this, _, _, cx| {
                            this.agents.show_hidden = !this.agents.show_hidden;
                            cx.notify();
                        }))
                    }),
            );
            if open {
                list = list.children(
                    hidden
                        .iter()
                        .map(|agent| self.sidebar_agent_row(agent, current.as_deref(), cx)),
                );
            }
        }
        if self.agents.groups_capable == Some(true) && state.kind != Kind::Agents {
            let active_room = self.active_room();
            list = list.child(
                page_section(icons::DISCUSSION, tr("群聊")).mt_2().child(
                    icon_button("rooms-new", icons::PLUS, tr("新建群聊"))
                        .size(px(21.))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_agents(Selection::NewRoom, window, cx)
                        })),
                ),
            );
            list = list.children(rooms.iter().map(|room| {
                let id = room.id.clone();
                let selected = active_room.as_deref() == Some(room.id.as_str());
                let handles = room
                    .members
                    .iter()
                    .map(|member| format!("@{}", member.handle))
                    .collect::<Vec<_>>()
                    .join(" ");
                page_row(
                    SharedString::from(format!("room-row-{}", room.id)),
                    selected,
                )
                .h(px(40.))
                .child(
                    div().w(px(28.)).flex_none().flex().items_center().child(
                        div()
                            .flex()
                            .children(room.members.iter().take(2).enumerate().map(
                                |(index, member)| {
                                    self.member_avatar(&member.profile, 18.)
                                        .when(index > 0, |face| face.ml(px(-8.)))
                                        .border_1()
                                        .border_color(rgb(SURFACE))
                                },
                            )),
                    ),
                )
                .child(row_text(room.name.clone(), handles, selected))
                .children(self.room_activity(room).map(|activity| {
                    activity_dot(
                        SharedString::from(format!("room-dot-{}", room.id)),
                        activity,
                    )
                }))
                .on_click(cx.listener(move |this, _, window, cx| this.open_room(&id, window, cx)))
            }));
            if rooms.is_empty() && !filtered {
                list = list.child(
                    div()
                        .px_2()
                        .py_1()
                        .child(quiet(tr("还没有群聊，点 + 拉几个智能体进来"))),
                );
            }
        }
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .id("new-agent")
                            .px_2()
                            .h(px(32.))
                            .flex()
                            .gap_2()
                            .items_center()
                            .cursor_pointer()
                            .rounded(px(5.))
                            .hover(|style| style.bg(rgb(SELECTED)))
                            .child(svg_symbol(icons::PLUS, 16., MUTED))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(13.))
                                    .text_color(ink(SECONDARY))
                                    .child(tr("新建智能体")),
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_agents(Selection::NewAgent, window, cx)
                            })),
                    )
                    .child(
                        self.sidebar_search(&self.roster_search, window, cx)
                            .child(self.roster_filters(cx)),
                    ),
            )
            .child(list)
    }

    fn sidebar_agent_row(
        &self,
        agent: &Agent,
        current: Option<&str>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let name = agent.name.clone();
        let selected = current == Some(agent.name.as_str());
        let detail = [&agent.preview, &agent.description]
            .into_iter()
            .map(|text| text.trim())
            .find(|text| !text.is_empty())
            .map(|text| text.replace('\n', " "))
            .unwrap_or_else(|| format!("@{}", agent.name));
        let detail = if agent.pinned()
            && let Some(section) = self
                .settings
                .bot_sections
                .iter()
                .find(|s| Some(s.id.as_str()) == agent.section_id())
        {
            format!("{} · {detail}", section.name)
        } else {
            detail
        };
        let row = page_row(
            SharedString::from(format!("agent-row-{}", agent.name)),
            selected,
        )
        .h(px(44.))
        .group("sidebar-agent")
        .when(agent.hidden, |row| row.opacity(0.62))
        .child(self.agent_avatar(agent, 28.))
        .child(row_text(agent.title.clone(), detail, selected))
        .children(agent.pinned().then(|| svg_symbol(icons::PIN, 12., MUTED)))
        .children(self.agent_activity(agent).map(|activity| {
            activity_dot(
                SharedString::from(format!("agent-dot-{}", agent.name)),
                activity,
            )
        }))
        .on_click(cx.listener(move |this, _, window, cx| this.open_bot_chat(&name, window, cx)));
        self.agent_row_menu(row, agent, cx)
    }

    fn agents_status(&self) -> &'static str {
        if self.out.is_none() {
            tr("网关未连接")
        } else if self.agents.failed {
            tr("智能体读取失败")
        } else if self.agents.ready {
            tr("还没有智能体，点 + 新建一个")
        } else {
            tr("正在读取智能体…")
        }
    }

    pub(super) fn agents_overlay(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        if !self.agents.panel.open {
            return None;
        }
        let panel_state = &self.agents.panel;
        let viewer = match &panel_state.selection {
            Selection::Agent(name) if panel_state.agent_form.is_none() => self
                .agents.screens.get(name).and_then(|s| s.viewer.as_ref()),
            _ => None,
        };
        let mut width = window.viewport_size().width - px(32.);
        let mut height = window.viewport_size().height - px(104.);
        if viewer.is_none() {
            width = width.min(px(820.));
            height = height.min(px(600.));
        }
        let content = match &panel_state.selection {
            _ if panel_state.agent_form.is_some() => self.agent_form_view(cx),
            Selection::NewRoom if panel_state.room_form.is_some() => self.room_form_view(cx),
            Selection::Agent(name) => match self.agents.agent(name) {
                Some(agent) => match viewer {
                    Some(viewer) => self.screen_pane(agent, viewer, cx),
                    None => self.agent_page(agent, cx),
                },
                None => empty_state(icons::ROBOT, self.agents_status()),
            },
            _ => empty_state(
                icons::ROBOT,
                if self.agents.roster.is_empty() {
                    self.agents_status()
                } else {
                    tr("选择一个智能体或群聊")
                },
            ),
        };
        Some(
            div()
                .id("agents-backdrop")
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
                .on_click(cx.listener(|this, _, window, cx| this.close_agents(window, cx)))
                .child(
                    panel()
                        .id("agents-overlay")
                        .w(width)
                        .h(height)
                        .shadow_lg()
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .children(viewer.is_none().then(|| {
                            div()
                                .h(px(43.))
                                .px_3()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap_2()
                                .border_b_1()
                                .border_color(rgb(LINE))
                                .bg(rgb(0xfafbfd))
                                .child(svg_symbol(icons::ROBOT, 15., MUTED))
                                .child(
                                    div()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .child(tr("智能体和群聊")),
                                )
                                .child(div().flex_1())
                                .child(
                                    icon_button("reload-agents", icons::REFRESH, tr("刷新"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.load_agents(cx);
                                        })),
                                )
                                .child(
                                    icon_button("close-agents", icons::TAB_CLOSE, tr("关闭"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.close_agents(window, cx)
                                        })),
                                )
                        }))
                        .child(
                            div()
                                .flex()
                                .flex_1()
                                .min_h_0()
                                .children(viewer.is_none().then(|| self.agents_list(width, cx)))
                                .child(div().flex_1().min_w_0().min_h_0().child(content)),
                        ),
                ),
        )
    }

    fn agents_list(&self, width: gpui::Pixels, cx: &mut Context<Self>) -> Div {
        let selection = &self.agents.panel.selection;
        let agents: Vec<&Agent> = self.agents.listed();
        let hidden: Vec<&Agent> = self.agents.hidden();
        let available = self.out.is_some();
        let groups = self.agents.groups_capable;
        div()
            .w((width * 0.33).min(px(240.)))
            .flex_none()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(rgb(LINE))
            .bg(rgb(0xfafbfd))
            .child(
                div()
                    .id("agents-roster")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_2()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(list_heading(tr("智能体")))
                    .children(agents.is_empty().then(|| {
                        quiet(if hidden.is_empty() || !self.agents.ready {
                            self.agents_status()
                        } else {
                            tr("所有智能体都已隐藏")
                        })
                        .px_2()
                    }))
                    .children(
                        roster::bands(&self.settings.bot_sections, agents, false)
                            .into_iter()
                            .map(|(band, rows)| {
                                let heading = match band {
                                    Band::Pinned => Some(tr("已置顶")),
                                    Band::Section(section) => Some(section.name.as_str()),
                                    Band::Unassigned => (!self.settings.bot_sections.is_empty())
                                        .then(|| tr("未分组")),
                                };
                                div()
                                    .flex_none()
                                    .flex()
                                    .flex_col()
                                    .gap(px(1.))
                                    .children(heading.map(|label| list_heading(label.to_owned())))
                                    .children(rows.into_iter().map(|agent| {
                                        let selected =
                                            selection == &Selection::Agent(agent.name.clone());
                                        self.roster_row(agent, selected, cx)
                                    }))
                            }),
                    )
                    .children((!hidden.is_empty()).then(|| list_heading(tr("已隐藏"))))
                    .children(hidden.into_iter().map(|agent| {
                        let selected = selection == &Selection::Agent(agent.name.clone());
                        self.roster_row(agent, selected, cx)
                    }))
                    .child(list_heading(tr("群聊")))
                    .children(match groups {
                        Some(false) => Some(quiet(tr("这个网关不支持群聊")).px_2()),
                        None => Some(quiet(tr("正在检查群聊…")).px_2()),
                        Some(true) if self.agents.rooms.is_empty() => {
                            Some(quiet(tr("还没有群聊")).px_2())
                        }
                        _ => None,
                    })
                    .children(self.agents.rooms.iter().map(|room| {
                        let id = room.id.clone();
                        let selected = false;
                        div()
                            .id(SharedString::from(format!("room-list-{}", room.id)))
                            .flex()
                            .flex_none()
                            .h(px(34.))
                            .items_center()
                            .gap_2()
                            .px_2()
                            .rounded(px(4.))
                            .text_size(px(12.))
                            .cursor_pointer()
                            .when(selected, |row| row.bg(rgb(SELECTED)))
                            .hover(|style| {
                                style.bg(rgb(if selected { SELECTED } else { 0xf1f4f9 }))
                            })
                            .child(
                                div()
                                    .size(px(22.))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(svg_symbol(icons::DISCUSSION, 14., MUTED)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(ink(SECONDARY))
                                    .child(room.name.clone()),
                            )
                            .child(div().flex().flex_none().children(
                                room.members.iter().take(4).map(|member| {
                                    self.member_avatar(&member.profile, 14.).ml(px(-3.))
                                }),
                            ))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_room(&id, window, cx)
                            }))
                    })),
            )
            .child(
                div()
                    .p_2()
                    .flex_none()
                    .flex()
                    .gap_1()
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .child(
                        action_button("agent-create", tr("新建智能体"), available)
                            .flex_1()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if available {
                                    this.start_agent_form(None, window, cx)
                                }
                            })),
                    )
                    .child({
                        let enabled = available && groups == Some(true);
                        action_button("room-create", tr("新建群聊"), enabled)
                            .flex_1()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if enabled {
                                    this.start_room_form(window, cx)
                                }
                            }))
                    }),
            )
    }

    fn roster_row(&self, agent: &Agent, selected: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let name = agent.name.clone();
        div()
            .id(SharedString::from(format!("agent-list-{}", agent.name)))
            .flex()
            .flex_none()
            .h(px(34.))
            .items_center()
            .gap_2()
            .px_2()
            .rounded(px(4.))
            .text_size(px(12.))
            .cursor_pointer()
            .when(selected, |row| row.bg(rgb(SELECTED)))
            .hover(|style| style.bg(rgb(if selected { SELECTED } else { 0xf1f4f9 })))
            .when(agent.hidden, |row| row.opacity(0.62))
            .child(self.agent_avatar(agent, 22.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .text_color(ink(INK))
                            .child(agent.title.clone()),
                    )
                    .children((agent.title != agent.name).then(|| {
                        div()
                            .truncate()
                            .text_size(px(10.5))
                            .text_color(ink(MUTED))
                            .child(agent.name.clone())
                    })),
            )
            .children(agent.pinned().then(|| svg_symbol(icons::PIN, 12., MUTED)))
            .children(agent.working.then(|| {
                div()
                    .size(px(6.))
                    .flex_none()
                    .rounded_full()
                    .bg(rgb(ACCENT))
            }))
            .on_click(cx.listener(move |this, _, _, cx| this.select_agent(&name, cx)))
    }

    fn agent_page(&self, agent: &Agent, cx: &mut Context<Self>) -> Div {
        let available = self.out.is_some() && !self.agents.panel.busy;
        let name = agent.name.clone();
        let taken = hermes_taken(&self.agents.roster);
        let opening = self.agent_opening(&agent.name);
        let routines = self.agents.routines.get(&agent.name);
        let mut subtitle = format!("@{}", handle(&agent.name, taken));
        if agent.title != agent.name {
            subtitle.push_str(&format!(" · {}", agent.name));
        }
        let model = self.agents.detail_model(agent);
        if !model.is_empty() {
            subtitle.push_str(&format!(" · {model}"));
        }
        let open_name = name.clone();
        let edit_name = name.clone();
        let avatar_name = name.clone();
        let clear_name = name.clone();
        let hide_name = name.clone();
        let profile_name = name.clone();
        let copy_name = name.clone();
        let routine_name = name.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("agent-page")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(self.agent_avatar(agent, 56.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_size(px(17.))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(ink(INK))
                                            .child(agent.title.clone()),
                                    )
                                    .child(quiet(subtitle))
                                    .children(agent.working.then(|| {
                                        quiet(tr("正在工作")).text_color(ink(ACCENT))
                                    })),
                            ),
                    )
                    .children((!agent.description.is_empty()).then(|| {
                        div()
                            .text_size(px(12.5))
                            .line_height(px(19.))
                            .text_color(ink(SECONDARY))
                            .child(agent.description.clone())
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                primary(
                                    "agent-open-chat",
                                    if opening {
                                        tr("正在打开…")
                                    } else {
                                        tr("打开 Bot Chat")
                                    },
                                    available && !opening,
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if this.out.is_some() {
                                        this.open_bot_chat(&open_name, window, cx)
                                    }
                                })),
                            )
                            .children((!self.agents.configure_unsupported).then(|| {
                                action_button("agent-edit", tr("编辑"), available).on_click(
                                    cx.listener(move |this, _, window, cx| {
                                        if available {
                                            this.start_agent_form(
                                                Some(edit_name.clone()),
                                                window,
                                                cx,
                                            )
                                        }
                                    }),
                                )
                            }))
                            .children(self.can_duplicate_agent(agent).then(|| {
                                action_button("agent-duplicate", tr("复制智能体"), available)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.duplicate_agent(&copy_name, window, cx);
                                    }))
                            }))
                            .child(action_button("agent-profile", tr("管理配置档案…"), available)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if available {
                                        this.close_agents(window, cx);
                                        this.open_profile_editor(window, cx);
                                        this.select_profile_editor(profile_name.clone(), window, cx);
                                    }
                                })))
                            .child(
                                action_button(
                                    "agent-avatar",
                                    if agent.has_avatar {
                                        tr("换头像")
                                    } else {
                                        tr("设置头像")
                                    },
                                    available,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        if available {
                                            this.choose_agent_avatar(&avatar_name, cx)
                                        }
                                    },
                                )),
                            )
                            .children(agent.has_avatar.then(|| {
                                action_button("agent-avatar-clear", tr("移除头像"), available)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if available {
                                            this.clear_agent_avatar(&clear_name, cx)
                                        }
                                    }))
                            }))
                            .child({
                                let hidden = agent.hidden;
                                action_button(
                                    "agent-hide",
                                    if hidden { tr("取消隐藏") } else { tr("隐藏") },
                                    available,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if available {
                                        this.set_agent_hidden(&hide_name, !hidden, cx)
                                    }
                                }))
                            }),
                    )
                    .children(agent.hidden.then(|| {
                        quiet(tr(
                            "已隐藏：不在列表里显示，但照常工作，也能被 @ 到，群聊不受影响。",
                        ))
                    }))
                    .children(self.agent_screen(&agent.name, cx))
                    .children((!agent.preview.is_empty()).then(|| {
                        section(
                            tr("Bot Chat 最近一条"),
                            div()
                                .text_size(px(12.))
                                .line_height(px(18.))
                                .text_color(ink(SECONDARY))
                                .line_clamp(3)
                                .child(agent.preview.clone()),
                        )
                    }))
                    .child(section(
                        tr("例行任务"),
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .children(routines.into_iter().flatten().map(|routine| {
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .text_size(px(12.))
                                    .child(div().size(px(5.)).flex_none().rounded_full().bg(rgb(
                                        if routine.enabled { ACCENT } else { 0xb7bfcc },
                                    )))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(ink(SECONDARY))
                                            .child(routine.title.clone()),
                                    )
                                    .child(quiet(if routine.enabled {
                                        crate::cron_schedule::schedule_words(
                                            &crate::cron_schedule::ScheduleParts::from_job(
                                                &routine.schedule,
                                            ),
                                        )
                                    } else {
                                        tr("已暂停").to_owned()
                                    }))
                            }))
                            .children(routines.is_none_or(Vec::is_empty).then(|| {
                                quiet(if routines.is_none() {
                                    tr("正在读取例行任务…")
                                } else {
                                    tr("还没有例行任务。可以让它定时做事，比如每天早上汇总一次。")
                                })
                            }))
                            .child(
                                div().pt_1().flex().child(
                                    action_button("agent-routines", tr("管理例行任务"), available)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            if available {
                                                this.open_agent_routines(&routine_name, window, cx)
                                            }
                                        })),
                                ),
                            ),
                    )),
            )
            .children(self.agents.panel.error.clone().map(|error| error_note(error).mx_3().mb_2()))
    }

    fn agent_form_view(&self, cx: &mut Context<Self>) -> Div {
        let Some(form) = self.agents.panel.agent_form.as_ref() else {
            return div();
        };
        if let Some(confirm) = &form.confirmation {
            return self.agent_model_confirmation(confirm, cx);
        }
        let busy = self.agents.panel.busy;
        let available = self.out.is_some() && !busy;
        let creating = form.editing.is_none();
        let chosen = form.color;
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("agent-form")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(if creating {
                                tr("新建智能体")
                            } else {
                                tr("编辑智能体")
                            }),
                    )
                    .children(creating.then(|| {
                        field(
                            tr("档案名"),
                            super::text_field(&form.name).disabled(!available),
                        )
                    }))
                    .child(field(
                        tr("显示名"),
                        super::text_field(&form.title).disabled(!available),
                    ))
                    .child(field(
                        tr("介绍"),
                        super::text_area(&form.description)
                            .h(px(84.))
                            .disabled(!available),
                    ))
                    .child(field(
                        tr("颜色"),
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(swatch("agent-color-auto", None, chosen.is_none(), cx))
                            .children(COLORS.iter().enumerate().map(|(index, color)| {
                                swatch(
                                    SharedString::from(format!("agent-color-{index}")),
                                    Some(*color),
                                    chosen == Some(*color),
                                    cx,
                                )
                            })),
                    ))
                    .children(form.loading_config.then(|| quiet(tr("正在读取智能体设置…"))))
                    .children(form.config.as_ref().map(|config| {
                        self.agent_config_view(config, available, cx)
                    }))
                    .children(creating.then(|| {
                        let on = form.clone_default;
                        div()
                            .id("agent-clone")
                            .flex()
                            .items_center()
                            .gap_2()
                            .cursor_pointer()
                            .text_size(px(12.))
                            .text_color(ink(SECONDARY))
                            .child(check_box(on))
                            .child(tr("复制默认档案的模型、技能和设置"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(form) = this.agents.panel.agent_form.as_mut() {
                                    form.clone_default = !form.clone_default;
                                    cx.notify();
                                }
                            }))
                    }))
                    .children(creating.then(|| {
                        quiet(tr(
                            "每个智能体是网关上的一个独立档案，有自己的记忆和 Bot Chat。",
                        ))
                    })),
            )
            .children(
                self.agents
                    .panel
                    .error
                    .clone()
                    .map(|error| error_note(error).mx_3().mb_2()),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .p_2()
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .child(
                        action_button("agent-form-cancel", tr("取消"), !busy).on_click(
                            cx.listener(move |this, _, _, cx| {
                                if !busy {
                                    this.agents.panel.agent_form = None;
                                    this.agents.panel.error = None;
                                    if this.agents.panel.selection == Selection::NewAgent {
                                        this.agents.panel.selection = Selection::None;
                                    }
                                    cx.notify();
                                }
                            }),
                        ),
                    )
                    .child(
                        primary(
                            "agent-form-save",
                            if creating { tr("创建") } else { tr("保存") },
                            available,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if available {
                                this.submit_agent_form(cx)
                            }
                        })),
                    ),
            )
    }

    fn agent_model_confirmation(&self, confirm: &ModelConfirmation, cx: &mut Context<Self>) -> Div {
        let available = self.out.is_some() && !self.agents.panel.busy;
        div()
            .size_full()
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(tr("确认模型切换")),
            )
            .child(quiet(format!(
                "{} · {}",
                string(&confirm.request, "provider"),
                string(&confirm.request, "model")
            )))
            .child(
                div()
                    .id("agent-model-warning")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .text_size(px(12.))
                    .text_color(ink(SECONDARY))
                    .child(confirm.message.clone()),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        action_button("agent-model-cancel", tr("取消"), true).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.agents.panel.agent_form = None;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        primary("agent-model-confirm", tr("继续"), available).on_click(
                            cx.listener(move |this, _, _, cx| {
                                if available
                                    && let Some(confirm) = this
                                        .agents
                                        .panel
                                        .agent_form
                                        .as_mut()
                                        .and_then(|form| form.confirmation.take())
                                {
                                    this.save_agent_edit(confirm.request);
                                    cx.notify();
                                }
                            }),
                        ),
                    ),
            )
    }

    fn agent_config_view(
        &self,
        config: &AgentConfig,
        available: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap_3()
            .children(config.model.as_ref().map(|model| {
                div()
                    .flex()
                    .gap_2()
                    .child(self.agent_model_field(model, true, available, cx))
                    .child(self.agent_model_field(model, false, available, cx))
            }))
            .children(
                config
                    .lists
                    .iter()
                    .map(|list| self.agent_checklist(config, list, available, cx)),
            )
    }

    fn agent_model_field(
        &self,
        fields: &ModelFields,
        provider: bool,
        available: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let (label, input, id) = if provider {
            (tr("提供商"), &fields.provider, "agent-provider")
        } else {
            (tr("默认模型"), &fields.model, "agent-model")
        };
        let providers = fields.providers.clone();
        let value = fields.provider.read(cx).value();
        let active = providers.iter().position(|p| p.matches(value.trim()));
        let has_options = if provider {
            !providers.is_empty()
        } else {
            active.is_some_and(|i| !providers[i].models.is_empty())
        };
        let provider_input = fields.provider.clone();
        let model_input = fields.model.clone();
        let input = super::text_field(input).disabled(!available);
        if !has_options {
            return field(label, input).flex_1().min_w_0();
        }
        let menu = Button::new(id)
            .ghost()
            .compact()
            .disabled(!available)
            .child(svg_symbol(icons::CHEVRON_DOWN, 12., MUTED))
            .dropdown_menu_with_anchor(gpui::Anchor::TopLeft, move |mut menu, _, cx| {
                menu = menu.scrollable(true).max_h(px(300.));
                if provider {
                    for (index, option) in providers.iter().enumerate() {
                        let provider_input = provider_input.clone();
                        let model_input = model_input.clone();
                        let providers = providers.clone();
                        let selected = active == Some(index);
                        menu = menu.item(
                            PopupMenuItem::new(option.label.clone())
                                .checked(selected)
                                .on_click(move |_, window, cx| {
                                    let option = &providers[index];
                                    provider_input.update(cx, |state, cx| {
                                        state.replace_all(option.slug.clone(), window, cx)
                                    });
                                    let current = model_input.read(cx).value();
                                    if !selected
                                        && !option.models.iter().any(|id| id == current.trim())
                                    {
                                        let first =
                                            option.models.first().cloned().unwrap_or_default();
                                        model_input.update(cx, |state, cx| {
                                            state.replace_all(first, window, cx)
                                        });
                                    }
                                }),
                        );
                    }
                } else if let Some(index) = active {
                    let current = model_input.read(cx).value();
                    for model in &providers[index].models {
                        let target = model_input.clone();
                        let model = model.clone();
                        menu = menu.item(
                            PopupMenuItem::new(model.clone())
                                .checked(model == current.trim())
                                .on_click(move |_, window, cx| {
                                    target.update(cx, |state, cx| {
                                        state.replace_all(model.clone(), window, cx)
                                    });
                                }),
                        );
                    }
                }
                menu
            });
        field(label, input.suffix(menu)).flex_1().min_w_0()
    }

    fn agent_checklist(
        &self,
        config: &AgentConfig,
        list: &Checklist,
        available: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let section = list.section;
        let enabled = list.items.iter().filter(|item| item.enabled).count();
        let total = list.items.len();
        let skills = section == Section::Skills;
        let query = config.filter.read(cx).value().trim().to_lowercase();
        let rows: Vec<_> = list
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                !skills || query.is_empty() || item.name.to_lowercase().contains(&query)
            })
            .map(|(index, item)| {
                div()
                    .id(("agent-capability", index))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(28.))
                    .px_2()
                    .rounded(px(5.))
                    .text_size(px(12.))
                    .text_color(ink(INK))
                    .when(available, |row| {
                        row.cursor_pointer().hover(|style| style.bg(rgb(SELECTED)))
                    })
                    .child(check_box(item.enabled))
                    .child(div().flex_1().min_w_0().truncate().child(item.name.clone()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if available
                            && !this.agents.panel.busy
                            && let Some(item) = this
                                .agents
                                .panel
                                .agent_form
                                .as_mut()
                                .and_then(|form| form.config.as_mut())
                                .and_then(|config| {
                                    config.lists.iter_mut().find(|list| list.section == section)
                                })
                                .and_then(|list| list.items.get_mut(index))
                        {
                            item.enabled = !item.enabled;
                            cx.notify();
                        }
                    }))
            })
            .collect();
        let empty = rows.is_empty();
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap_1()
            .child(quiet(format!("{} · {enabled}/{total}", section.label())))
            .children(
                (skills && total > 6)
                    .then(|| super::text_field(&config.filter).disabled(!available)),
            )
            .child(
                div()
                    .id(section.label())
                    .max_h(px(174.))
                    .overflow_y_scroll()
                    .border_1()
                    .border_color(rgb(LINE))
                    .rounded(px(5.))
                    .p_1()
                    .children(rows)
                    .children(empty.then(|| quiet(tr("没有匹配的技能")).px_2())),
            )
            .children(
                (section == Section::Toolsets
                    && list.changed()
                    && (enabled == total || enabled == 0))
                    .then(|| quiet(tr("全选或全不选会恢复网关的默认工具集。"))),
            )
    }

    fn room_form_view(&self, cx: &mut Context<Self>) -> Div {
        let Some(form) = self.agents.panel.room_form.as_ref() else {
            return div();
        };
        let busy = self.agents.panel.busy;
        let count = form.picked.len();
        let ready = self.out.is_some() && !busy && (MIN_MEMBERS..=MAX_MEMBERS).contains(&count);
        let candidates: Vec<&Agent> = self
            .agents
            .roster
            .iter()
            .filter(|agent| self.seatable(&agent.name))
            .collect();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("room-form")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(tr("新建群聊")),
                    )
                    .child(field(tr("名字"), super::text_field(&form.name).disabled(busy)))
                    .child(field(
                        tr("成员"),
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .children(candidates.iter().map(|agent| {
                                let picked = form.picked.contains(&agent.name);
                                let full = !picked && count >= MAX_MEMBERS;
                                let name = agent.name.clone();
                                div()
                                    .id(SharedString::from(format!("room-pick-{}", agent.name)))
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .h(px(34.))
                                    .px_2()
                                    .rounded(px(5.))
                                    .text_size(px(12.))
                                    .cursor_pointer()
                                    .when(picked, |row| row.bg(rgb(SELECTED)))
                                    .when(full, |row| row.opacity(0.5).cursor_default())
                                    .hover(|style| style.bg(rgb(SELECTED)))
                                    .child(check_box(picked))
                                    .child(self.agent_avatar(agent, 22.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(ink(INK))
                                            .child(agent.title.clone()),
                                    )
                                    .child(quiet(agent.model.clone()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_room_member(&name, cx)
                                    }))
                            }))
                            .children(candidates.is_empty().then(|| {
                                quiet(if self.agents.groups_driver {
                                    tr("这个网关没有可以入群的档案")
                                } else {
                                    tr("网关的群聊服务没有运行，暂时不能建群")
                                })
                            })),
                    ))
                    .child(quiet(crate::i18n::format_text!(
                        "已选 {count} 个，群聊需要 {MIN_MEMBERS} 到 {MAX_MEMBERS} 个成员。发消息时用 @ 点名，没点名就由网关安排谁来回答。",
                        "{count} picked. A group needs {MIN_MEMBERS} to {MAX_MEMBERS} members. Tag one with @ when you write; otherwise the gateway picks who answers."
                    ))),
            )
            .children(self.agents.panel.error.clone().map(|error| error_note(error).mx_3().mb_2()))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .p_2()
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .child(action_button("room-form-cancel", tr("取消"), !busy).on_click(
                        cx.listener(move |this, _, _, cx| {
                            if !busy {
                                this.agents.panel.room_form = None;
                                this.agents.panel.selection = Selection::None;
                                this.agents.panel.error = None;
                                cx.notify();
                            }
                        }),
                    ))
                    .child(primary("room-form-save", tr("创建群聊"), ready).on_click(
                        cx.listener(move |this, _, _, cx| {
                            if ready {
                                this.submit_room_form(cx)
                            }
                        }),
                    )),
            )
    }

    pub(super) fn teammate_waits(&self, cx: &mut Context<Self>) -> Option<Div> {
        let sender = self
            .agents
            .canonical_chat_owner(self.selected.as_deref()?)?;
        let feed = self.agents.deliveries.get(sender)?;
        let rows = feed.visible(&self.workspace()?.dismissed_deliveries);
        if rows.is_empty() {
            return None;
        }
        let stale = feed.stale || self.out.is_none();
        let now = chrono::Utc::now().timestamp();
        Some(
            panel()
                .px_2()
                .py_1()
                .text_size(px(12.))
                .text_color(ink(SECONDARY))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .h(px(20.))
                        .child(svg_symbol(icons::ROBOT, 14., MUTED))
                        .child(tr("等待队友回复")),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("teammate-waits-{sender}")))
                        .max_h(px(120.))
                        .overflow_y_scroll()
                        .when(stale, |list| list.opacity(0.6))
                        .children(rows.iter().map(|row| self.delivery_row(row, now, cx))),
                )
                .children(stale.then(|| quiet(tr("无法刷新，显示的是上次的状态。"))))
                .children(rows.iter().any(|row| row.unknown_outcome()).then(|| {
                    quiet(tr(
                        "队友可能已经执行了请求。请先打开聊天查看，避免重复发送。",
                    ))
                })),
        )
    }

    fn delivery_row(&self, row: &Delivery, now: i64, cx: &mut Context<Self>) -> Stateful<Div> {
        let teammate = self.agents.agent(&row.target);
        let name = teammate.map(|agent| &agent.title).unwrap_or_else(|| {
            if row.target_handle.is_empty() {
                &row.target
            } else {
                &row.target_handle
            }
        });
        let target = row.target.clone();
        let available = teammate.is_some() && self.out.is_some() && !self.agent_opening(&target);
        let color = match row.state {
            State::WaitingOnYou => ACCENT,
            State::Failed => DANGER,
            _ => MUTED,
        };
        let label = row.label();
        let detail = row
            .error
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&row.preview);
        let tip = if detail.is_empty() {
            label.clone()
        } else {
            format!("{label}\n{detail}")
        };
        let since = row.since as i64;
        let seconds = now.saturating_sub(since).max(0);
        let age = if seconds < 60 {
            crate::i18n::format_text!("{seconds}秒", "{seconds} s")
        } else {
            super::sidebar_view::session_age(since, now)
        };
        div()
            .id(SharedString::from(format!("delivery-{}", row.delivery_id)))
            .flex()
            .items_center()
            .gap_2()
            .h(px(24.))
            .children(teammate.map(|agent| self.agent_avatar(agent, 18.)))
            .child(
                div()
                    .min_w_0()
                    .max_w(px(120.))
                    .truncate()
                    .child(name.clone()),
            )
            .child(
                div()
                    .id("delivery-state")
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(ink(color))
                    .child(label)
                    .tooltip(move |window, cx| {
                        gpui_component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                    }),
            )
            .child(quiet(age).flex_none())
            .child(
                control("open-teammate", tr("打开"))
                    .h(px(23.))
                    .when(!available, |button| button.opacity(0.55).cursor_default())
                    .when(available, |button| {
                        button.on_click(cx.listener(move |this, _, window, cx| {
                            this.open_bot_chat(&target, window, cx)
                        }))
                    }),
            )
            .children((row.state == State::Failed).then(|| {
                let id = row.delivery_id.clone();
                icon_button("dismiss-delivery", icons::TAB_CLOSE, tr("忽略通知"))
                    .on_click(cx.listener(move |this, _, _, cx| this.dismiss_delivery(&id, cx)))
            }))
    }

    /// A slim strip naming the agent whose Bot Chat this tab shows.
    pub(super) fn bot_chat_header(&self, cx: &mut Context<Self>) -> Option<Div> {
        let name = self.current_bot_chat()?;
        let agent = self.agents.agent(&name)?;
        let tag = handle(&agent.name, hermes_taken(&self.agents.roster));
        let routines = agent.name.clone();
        Some(
            strip()
                .child(self.agent_avatar(agent, 22.))
                .child(
                    div()
                        .flex_none()
                        .text_size(px(13.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(ink(INK))
                        .child(agent.title.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(ink(MUTED))
                        .child(format!("@{tag}")),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(ink(MUTED))
                        .when(!agent.description.is_empty(), |line| {
                            line.child(format!("· {}", agent.description))
                        }),
                )
                .child(
                    icon_button("bot-chat-routines", icons::CLOCK, tr("例行任务"))
                        .size(px(26.))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_agent_routines(&routines, window, cx)
                        })),
                )
                .child(
                    icon_button("bot-chat-profile", icons::ROBOT, tr("智能体详情"))
                        .size(px(26.))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_agents(Selection::Agent(name.clone()), window, cx)
                        })),
                ),
        )
    }

    fn room_file_view(
        &self,
        room: &Room,
        event: &crate::app::agents::RoomEvent,
        file: &crate::app::group_files::RoomFile,
        scope: &str,
        cx: &mut Context<Self>,
    ) -> Div {
        let download = self.agents.methods.contains("groups.attachment.download")
            && !event.event_id.is_empty();
        let previews = self.agents.feeds.get(&room.id).map(|f| &f.previews);
        let image = previews.and_then(|p| p.images.get(&file.attachment_id));
        let preview = file.kind == "image" && download && image.is_none();
        let source = (room.id.clone(), event.event_id.clone(), file.clone());
        let save = source.clone();
        let key = format!("{scope}-{}-{}", event.seq, file.attachment_id);
        div()
            .flex()
            .flex_col()
            .gap_1()
            .items_start()
            .children(image.map(|(image, _)| {
                div()
                    .w(px(220.))
                    .h(px(144.))
                    .rounded(px(5.))
                    .overflow_hidden()
                    .child(crate::app::media_view::image_on_checkerboard(image.clone()))
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .min_w_0()
                    .child(super::file_chip(file.name.clone().into()))
                    .children(preview.then(|| {
                        let ready = previews.is_none_or(|p| p.loading.is_none());
                        action_button(
                            SharedString::from(format!("preview-{key}")),
                            tr("预览"),
                            ready,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.load_room_preview(&source.0, Some((&source.1, &source.2)));
                            cx.notify();
                        }))
                    }))
                    .children(download.then(|| {
                        control(SharedString::from(format!("save-{key}")), tr("下载")).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.save_room_file(
                                    save.0.clone(),
                                    save.1.clone(),
                                    save.2.clone(),
                                    cx,
                                )
                            }),
                        )
                    })),
            )
    }

    /// The main area for a group chat tab: header, settings, log.
    pub(super) fn room_main(&self, id: &str, window: &Window, cx: &mut Context<Self>) -> Div {
        let Some(room) = self.agents.room(id) else {
            return div()
                .flex_1()
                .min_h_0()
                .child(empty_state(icons::DISCUSSION, tr("正在读取群聊…")));
        };
        let feed = self.agents.feeds.get(&room.id);
        let events = feed.map_or(&[][..], |feed| feed.events.as_slice());
        let state = self.agents.states.get(&room.id);
        let progress = RoomProgress::read(
            events,
            state,
            self.room_draft(id).and_then(|d| d.reply.as_ref()),
            chrono::Utc::now().timestamp() as f64,
        );
        let ui = &self.agents.room_ui;
        let available = self.out.is_some() && !ui.busy;
        let (stop_id, rename_id, disband_id, save_id, settings_id) = (
            room.id.clone(),
            room.id.clone(),
            room.id.clone(),
            room.id.clone(),
            room.id.clone(),
        );
        let handles = room
            .members
            .iter()
            .map(|member| format!("@{}", member.handle))
            .collect::<Vec<_>>()
            .join("  ");
        let title = match &ui.rename {
            Some(field) => div()
                .flex_1()
                .flex()
                .items_center()
                .gap_2()
                .child(div().w(px(260.)).child(super::text_field(field)))
                .child(
                    action_button("room-rename-save", tr("保存"), available).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if available {
                                this.submit_room_rename(&save_id, cx)
                            }
                        },
                    )),
                )
                .child(
                    action_button("room-rename-cancel", tr("取消"), true).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.agents.room_ui.rename = None;
                            cx.notify();
                        },
                    )),
                ),
            None => div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_none()
                        .text_size(px(13.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(ink(INK))
                        .child(room.name.clone()),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(ink(MUTED))
                        .child(handles),
                ),
        };
        let settings_open = ui.settings.is_some();
        let header =
            strip()
                .child(div().flex().flex_none().pl(px(3.)).children(
                    room.members.iter().take(4).map(|member| {
                        self.member_avatar(&member.profile, 20.)
                            .ml(px(-3.))
                            .border_1()
                            .border_color(rgb(SURFACE))
                    }),
                ))
                .child(title)
                .children(
                    (progress.busy() || state.is_some_and(|s| s.working)).then(|| {
                        icon_button("room-stop", icons::STOP, tr("停止回复"))
                            .size(px(26.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.out.is_some() {
                                    this.stop_room(&stop_id, cx)
                                }
                            }))
                    }),
                )
                .child(
                    icon_button("room-overview", icons::LIST_DETAILS, tr("群聊概览"))
                        .size(px(26.))
                        .when(ui.overview, |b| b.bg(rgb(SELECTED)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let ui = &mut this.agents.room_ui;
                            ui.overview = !ui.overview;
                            cx.notify();
                        })),
                )
                .child(
                    icon_button("room-settings", icons::SETTINGS, tr("群聊设置"))
                        .size(px(26.))
                        .when(settings_open, |button| button.bg(rgb(SELECTED)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.toggle_room_settings(&settings_id, window, cx)
                        })),
                )
                .child(
                    icon_button("room-rename", icons::RENAME, tr("改名"))
                        .size(px(26.))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.start_room_rename(&rename_id, window, cx)
                        })),
                )
                .child(
                    icon_button("room-disband", icons::ARCHIVE, tr("解散群聊"))
                        .size(px(26.))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.out.is_some() {
                                this.disband_room(&disband_id, cx)
                            }
                        })),
                );
        let message_size = px(f32::from(self.settings.display.message_size.clamp(12, 20)));
        let quotes = crate::app::agents::room_quotes(events);
        let pauses = paused_discussions(events, state.map_or(5, |state| state.max_continues));
        let mut log = div()
            .id("room-log")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .py_3()
            .flex()
            .flex_col()
            .gap_1()
            .font(crate::style::conversation_font())
            .text_size(message_size)
            .line_height(message_size * 1.5);
        if let Some(feed) = feed {
            log = log.track_scroll(&feed.scroll);
        }
        let tools = events
            .iter()
            .filter_map(|event| event.tools.as_ref())
            .map(|tools| (tools.message.as_str(), tools))
            .collect::<HashMap<_, _>>();
        let empty = events.iter().all(|event| event.line.is_none())
            && feed.is_none_or(|feed| !feed.loading);
        log = log
            .children(empty.then(|| {
                div().pt(px(80.)).child(empty_state(
                    icons::DISCUSSION,
                    tr("还没有消息。发一句话，用 @ 点名某个成员，或者 @all 叫所有人。"),
                ))
            }))
            .children(events.iter().filter_map(|event| {
                let line = event.line.as_ref()?;
                let row = div().w_full().px(px(super::TRANSCRIPT_INSET));
                let id = SharedString::from(format!("room-{}-{}", room.id, event.seq));
                let seq = event.seq;
                let reply = event
                    .reply()
                    .filter(|_| !self.room_post_locked(&room.id))
                    .map(|_| {
                        div()
                            .flex()
                            .justify_end()
                            .invisible()
                            .group_hover("room-message", |s| s.visible())
                            .child(
                                control(SharedString::from(format!("reply-{seq}")), tr("回复"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.reply_in_room(seq, window, cx)
                                    })),
                            )
                    });
                let context = quotes
                    .get(&seq)
                    .and_then(|message| message.reply())
                    .map(|parent| {
                        quiet(crate::i18n::format_text!(
                            "讨论起点：{}",
                            "Discussion: {}",
                            parent.quote
                        ))
                        .border_l_2()
                        .border_color(rgb(LINE))
                        .pl_2()
                        .truncate()
                    });
                let files = event
                    .files
                    .iter()
                    .map(|f| self.room_file_view(room, event, f, "history", cx));
                let row = row.group("room-message");
                Some(match line {
                    Line::User(text) => row.py_1().child(
                        div()
                            .relative()
                            .px(px(super::MESSAGE_INSET))
                            .when(reply.is_some(), |bubble| bubble.pr(px(60.)))
                            .py_2()
                            .rounded(px(4.))
                            .bg(rgb(USER_MESSAGE_BACKGROUND))
                            .border_1()
                            .border_color(rgb(USER_MESSAGE_BORDER))
                            .line_height((message_size * 1.3).max(px(19.)))
                            .children(event.scheduled.as_ref().map(|name| {
                                quiet(crate::i18n::format_text!(
                                    "定时消息 · {name}",
                                    "Scheduled · {name}"
                                ))
                                .mb_1()
                            }))
                            .children(context)
                            .children(files)
                            .children((!text.is_empty()).then(|| {
                                super::markdown(id, text.clone().into(), true, message_size, window)
                            }))
                            .children(reply.map(|button| button.absolute().top_1().right_1())),
                    ),
                    Line::Member { member, text } => row.py_1().child(
                        div()
                            .px(px(super::MESSAGE_INSET))
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .font(crate::style::interface_font())
                                    .child(self.member_avatar(&event.member, 20.))
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(ink(SECONDARY))
                                            .child(member.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .pl(px(28.))
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .children(context)
                                    .children(files)
                                    .children(
                                        tools
                                            .get(event.event_id.as_str())
                                            .map(|tools| self.room_tools(event.seq, tools, cx)),
                                    )
                                    .child(super::markdown(
                                        id,
                                        text.clone().into(),
                                        false,
                                        message_size,
                                        window,
                                    ))
                                    .children(reply),
                            ),
                    ),
                    Line::Status(text) => row.child(
                        div()
                            .flex()
                            .justify_center()
                            .font(crate::style::interface_font())
                            .child(quiet(text.clone())),
                    ),
                    Line::Paused => {
                        let pause = pauses.get(&event.seq).copied().unwrap_or(Pause {
                            count: 0,
                            actionable: false,
                        });
                        let discussion = event.discussion.clone();
                        let (go, stop) = (room.id.clone(), room.id.clone());
                        let continuing = self.agents.continuing.contains(&discussion);
                        row.py_1().child(
                            notice_card(0xc68723)
                                .child(div().flex_1().min_w_0().text_color(ink(MUTED)).child(
                                    if pause.count == 1 {
                                        crate::i18n::format_text!(
                                            "已达到轮次上限，在 {} 条消息后暂停",
                                            "Reached the round limit. Paused after {} message",
                                            pause.count
                                        )
                                    } else {
                                        crate::i18n::format_text!(
                                            "已达到轮次上限，在 {} 条消息后暂停",
                                            "Reached the round limit. Paused after {} messages",
                                            pause.count
                                        )
                                    },
                                ))
                                .when(pause.actionable, |card| {
                                    card.child(
                                        action_button(
                                            "room-continue",
                                            if continuing {
                                                tr("继续中…")
                                            } else {
                                                tr("继续")
                                            },
                                            !continuing && self.out.is_some(),
                                        )
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                if this.out.is_some() {
                                                    this.continue_room(&go, &discussion, cx)
                                                }
                                            }),
                                        ),
                                    )
                                    .child(
                                        control("room-paused-stop", tr("停止")).on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                if this.out.is_some() {
                                                    this.stop_room(&stop, cx)
                                                }
                                            }),
                                        ),
                                    )
                                }),
                        )
                    }
                })
            }));
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(header)
            .children(
                ui.confirm_disband
                    .then(|| self.disband_note(&room.id, available, cx)),
            )
            .children(ui.settings.as_ref().map(|settings| {
                div()
                    .id("room-settings-scroll")
                    .max_h((window.viewport_size().height - px(230.)).max(px(140.)))
                    .overflow_y_scroll()
                    .child(self.room_settings_view(room, state, settings, cx))
            }))
            .child(if ui.overview {
                let narrow = self.room_area_width(window) < 590.;
                let overview = self.room_overview(room, events, state, &progress, cx);
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .when(!narrow, |body| {
                        body.child(log.min_w_0())
                            .child(self.pane_divider(super::Pane::Overview, cx))
                    })
                    .child(
                        overview
                            .when(!narrow, |p| {
                                p.w(px(self.overview_width(window))).flex_none()
                            })
                            .when(narrow, |p| p.flex_1()),
                    )
            } else {
                div().flex().flex_col().flex_1().min_h_0().child(log)
            })
    }

    fn room_overview(
        &self,
        room: &Room,
        events: &[crate::app::agents::RoomEvent],
        state: Option<&RoomState>,
        progress: &RoomProgress,
        cx: &mut Context<Self>,
    ) -> Div {
        let pending = state.map_or(&[][..], |s| s.pending.as_slice());
        let purpose = state
            .map(|s| s.purpose.as_str())
            .filter(|p| !p.is_empty())
            .unwrap_or(tr("尚未设置用途"));
        let mut sections = div()
            .id("room-overview-list")
            .overflow_y_scroll()
            .flex_1()
            .min_h_0()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .text_size(px(12.))
            .text_color(ink(SECONDARY))
            .child(caption(tr("用途")))
            .child(div().flex_none().child(purpose.to_owned()))
            .child(caption(tr("成员")).mt_2());
        for member in &room.members {
            let id = &member.member_id;
            let waiting = pending.iter().any(|a| string(a, "member_id") == id);
            let status = if waiting {
                tr("需要你处理")
            } else {
                progress
                    .members
                    .get(id)
                    .copied()
                    .unwrap_or(MemberPhase::Idle)
                    .label()
            };
            sections = sections.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .child(self.member_avatar(&member.profile, 22.))
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .child(room.member_label(id).unwrap_or_else(|| id.clone())),
                    )
                    .children(self.member_screen(member, cx))
                    .children(
                        state
                            .filter(|s| s.routing == "lead" && &s.lead == id)
                            .map(|_| quiet(tr("负责人"))),
                    )
                    .child(quiet(status)),
            );
        }
        if let Some(state) = state {
            let totals = [
                ("queued", tr("排队中")),
                ("running", tr("运行中")),
                ("stopping", tr("正在停止")),
                ("failed", tr("失败")),
                ("settled", tr("已完成")),
                ("cancelled", tr("已取消")),
                ("indeterminate", tr("待确认")),
            ]
            .into_iter()
            .filter_map(|(key, label)| {
                state
                    .counts
                    .get(key)
                    .filter(|n| **n > 0)
                    .map(|count| format!("{label} {count}"))
            })
            .collect::<Vec<_>>();
            if !totals.is_empty() {
                sections = sections
                    .child(caption(tr("任务统计")).mt_2())
                    .child(quiet(totals.join(" · ")));
            }
        }
        sections = sections.child(counted_items(tr("待处理事项"), pending.len()));
        for action in pending {
            let name = room
                .member_label(string(action, "member_id"))
                .unwrap_or_else(|| room.name.clone());
            let detail = match string(action, "kind") {
                "approval" => tr("等待批准"),
                "discard" => tr("丢弃任务"),
                "retry" => tr("重试"),
                _ => tr("需要你处理"),
            };
            sections = sections.child(
                div()
                    .flex_none()
                    .child(format!("{name} · {detail}"))
                    .children(
                        crate::app::agents::approval_operation(action)
                            .map(|op| quiet(op.to_owned()).truncate()),
                    ),
            );
        }
        let mut seen = std::collections::HashSet::new();
        for (images, title) in [(true, tr("共享图片")), (false, tr("共享文件"))] {
            let mut rows = Vec::new();
            for event in events.iter().rev() {
                for file in &event.files {
                    if (file.kind == "image") == images && seen.insert(&file.attachment_id) {
                        rows.push(
                            self.room_file_view(room, event, file, "overview", cx)
                                .flex_none(),
                        );
                    }
                }
            }
            sections = sections
                .child(counted_items(title, rows.len()))
                .children(rows);
        }
        let links = crate::app::agents::shared_links(events);
        sections = sections.child(counted_items(tr("共享链接"), links.len()));
        for (index, link) in links.into_iter().enumerate() {
            let url = link.to_owned();
            sections = sections.child(
                div()
                    .id(("room-link", index))
                    .flex_none()
                    .truncate()
                    .cursor_pointer()
                    .text_color(ink(ACCENT))
                    .hover(|s| s.underline())
                    .child(url.clone())
                    .on_click(move |_, _, cx| cx.open_url(&url)),
            );
        }
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .overflow_hidden()
            .bg(rgb(super::CANVAS))
            .child(
                strip()
                    .px_3()
                    .child(div().flex_1().child(caption(tr("群聊概览"))))
                    .child(
                        icon_button("close-room-overview", icons::TAB_CLOSE, tr("关闭")).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.agents.room_ui.overview = false;
                                cx.notify();
                            }),
                        ),
                    ),
            )
            .child(sections)
    }

    fn disband_note(&self, id: &str, available: bool, cx: &mut Context<Self>) -> Div {
        let yes = id.to_owned();
        div().px(px(super::TRANSCRIPT_INSET)).pt_2().child(
            notice_card(DANGER)
                .child(
                    div()
                        .flex_1()
                        .text_color(ink(MUTED))
                        .child(tr("解散后这个群聊就不能再发消息了，确定吗？")),
                )
                .child(control("room-disband-no", tr("取消")).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.agents.room_ui.confirm_disband = false;
                        cx.notify();
                    },
                )))
                .child(
                    action_button("room-disband-yes", tr("解散"), available)
                        .text_color(ink(DANGER))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.out.is_some() {
                                this.disband_room(&yes, cx)
                            }
                        })),
                ),
        )
    }

    fn room_settings_view(
        &self,
        room: &Room,
        state: Option<&RoomState>,
        settings: &RoomSettings,
        cx: &mut Context<Self>,
    ) -> Div {
        let ui = &self.agents.room_ui;
        let can_edit =
            self.agents.methods.contains("groups.members.update") && room.revision.is_some();
        if can_edit && let Some(editor) = &settings.editor {
            let busy = self.membership_busy(&room.id);
            let ready =
                !busy && !ui.busy && self.out.is_some() && editor.request(&self.agents).is_some();
            let count = editor.picked.len();
            let rows = editor.candidates.iter().map(|row| {
                let id = string(row, "member_id").to_owned();
                let picked = editor.picked.contains(&id);
                let locked = busy
                    || ui.busy
                    || row["target"]["kind"] == "peer"
                    || (!picked && count >= MAX_MEMBERS);
                let profile = string(row, "profile");
                let label = row["display_name"].as_str().unwrap_or(profile);
                div()
                    .id(SharedString::from(format!("member-edit-{id}")))
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(34.))
                    .flex_none()
                    .px_2()
                    .rounded(px(5.))
                    .when(picked, |row| row.bg(rgb(SELECTED)))
                    .when(locked, |row| row.opacity(0.55))
                    .child(check_box(picked))
                    .child(self.member_avatar(profile, 22.))
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_color(ink(INK))
                            .child(label.to_owned()),
                    )
                    .child(quiet(format!("@{}", string(row, "handle"))))
                    .when(!locked, |row| {
                        row.cursor_pointer()
                            .hover(|s| s.bg(rgb(SELECTED)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(editor) = this
                                    .agents
                                    .room_ui
                                    .settings
                                    .as_mut()
                                    .and_then(|s| s.editor.as_mut())
                                {
                                    editor.toggle(&id);
                                    cx.notify();
                                }
                            }))
                    })
            });
            return div().px(px(super::TRANSCRIPT_INSET)).pt_2().child(
                panel()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .text_size(px(12.))
                    .child(counted(tr("成员"), count, MAX_MEMBERS))
                    .child(
                        div()
                            .id("room-members")
                            .max_h(px(210.))
                            .overflow_y_scroll()
                            .children(rows),
                    )
                    .children(busy.then(|| quiet(tr("请等群聊空闲后再修改成员"))))
                    .children((count < MIN_MEMBERS).then(|| quiet(tr("群聊需要 2 到 6 个成员"))))
                    .children(ui.error.clone().map(error_note))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                action_button("members-cancel", tr("取消"), !ui.busy).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        let ui = &mut this.agents.room_ui;
                                        if !ui.busy
                                            && let Some(settings) = &mut ui.settings
                                        {
                                            settings.editor = None;
                                            ui.error = None;
                                            cx.notify();
                                        }
                                    }),
                                ),
                            )
                            .child(primary("members-save", tr("保存成员"), ready).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    if ready {
                                        this.save_members(cx);
                                    }
                                }),
                            )),
                    ),
            );
        }
        let modes = state.map_or_else(
            || vec!["everyone".to_owned(), "lead".to_owned()],
            |state| state.routing_modes.clone(),
        );
        let lead_name = room
            .member_label(&settings.lead)
            .unwrap_or_else(|| tr("负责人").to_owned());
        let options: Vec<(&str, String, &str)> = [
            (
                "everyone",
                tr("所有人回答").to_owned(),
                tr("和现在一样，每位成员都轮流回答。"),
            ),
            (
                "auto",
                tr("自动选择回答者").to_owned(),
                tr("一次快速的模型调用会判断消息是发给谁的。@提及仍直接发给你点名的人。"),
            ),
            (
                "lead",
                crate::i18n::format_text!("负责人：{}", "Lead: {}", lead_name),
                tr("由负责人决定谁来处理；@提及和 @everyone 仍直接发给对应成员。"),
            ),
        ]
        .into_iter()
        .filter(|(mode, _, _)| modes.iter().any(|known| known == mode))
        .collect();
        let purpose_len = settings.purpose.read(cx).value().chars().count();
        let notes_len = settings.notes.read(cx).value().len();
        let available = self.out.is_some() && !self.agents.room_ui.busy;
        let save_id = room.id.clone();
        let profile = self.active_profile();
        let delivery = format!(
            "room:{}@{}",
            room.id,
            if profile.is_empty() {
                "default"
            } else {
                profile
            }
        );
        let mut routing = div().flex().flex_col().gap(px(2.));
        for (mode, label, hint) in options {
            let picked = settings.routing == mode;
            let choose = mode.to_owned();
            routing = routing.child(
                div()
                    .id(SharedString::from(format!("room-routing-{mode}")))
                    .flex()
                    .items_start()
                    .gap_2()
                    .px_2()
                    .py(px(5.))
                    .rounded(px(5.))
                    .cursor_pointer()
                    .when(picked, |row| row.bg(rgb(SELECTED)))
                    .hover(|style| style.bg(rgb(if picked { SELECTED } else { 0xf1f4f9 })))
                    .child(radio(picked).mt(px(2.)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().text_size(px(12.5)).text_color(ink(INK)).child(label))
                            .child(quiet(hint)),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(settings) = this.agents.room_ui.settings.as_mut() {
                            settings.routing = choose.clone();
                            cx.notify();
                        }
                    })),
            );
        }
        let leads = (settings.routing == "lead").then(|| {
            div()
                .flex()
                .flex_wrap()
                .gap_1()
                .pl(px(30.))
                .children(room.members.iter().map(|member| {
                    let picked = settings.lead == member.member_id;
                    let id = member.member_id.clone();
                    let label = room
                        .member_label(&member.member_id)
                        .unwrap_or_else(|| member.handle.clone());
                    div()
                        .id(SharedString::from(format!(
                            "room-lead-{}",
                            member.member_id
                        )))
                        .flex()
                        .items_center()
                        .gap_1()
                        .pl(px(2.))
                        .pr_2()
                        .py(px(2.))
                        .rounded_full()
                        .cursor_pointer()
                        .border_1()
                        .border_color(rgb(if picked { ACCENT } else { LINE }))
                        .bg(rgb(if picked { SELECTED } else { SURFACE }))
                        .text_size(px(11.5))
                        .text_color(ink(SECONDARY))
                        .child(self.member_avatar(&member.profile, 16.))
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(settings) = this.agents.room_ui.settings.as_mut() {
                                settings.lead = id.clone();
                                cx.notify();
                            }
                        }))
                }))
        });
        div().px(px(super::TRANSCRIPT_INSET)).pt_2().child(
            panel()
                .p_3()
                .flex()
                .flex_col()
                .gap_3()
                .text_size(px(12.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(caption(tr("定时消息投递地址")))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(ink(SECONDARY))
                                .child(delivery.clone()),
                        )
                        .child(
                            icon_button("copy-delivery", icons::COPY, tr("复制投递地址")).on_click(
                                move |_, _, cx| {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        delivery.clone(),
                                    ))
                                },
                            ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(caption(tr("没有点名的消息由谁回答")))
                        .child(routing)
                        .children(leads),
                )
                .child(
                    div().flex().gap_3().child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(counted(tr("用途"), purpose_len, PURPOSE_LIMIT))
                            .child(super::text_field(&settings.purpose)),
                    ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(counted(tr("共享笔记"), notes_len, NOTES_LIMIT))
                        .child(super::text_area(&settings.notes).h(px(76.))),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div().flex_1().children(
                                self.agents
                                    .room_ui
                                    .error
                                    .clone()
                                    .map(|error| quiet(error).text_color(ink(DANGER))),
                            ),
                        )
                        .child(div().children(can_edit.then(|| {
                            action_button("edit-members", tr("管理成员"), available).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    if available {
                                        this.edit_members(cx);
                                    }
                                }),
                            )
                        })))
                        .child(
                            action_button("room-settings-cancel", tr("取消"), true).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.agents.room_ui.settings = None;
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(
                            primary("room-settings-save", tr("保存"), available).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    if available {
                                        this.save_room_settings(&save_id, cx)
                                    }
                                }),
                            ),
                        ),
                ),
        )
    }

    /// Room messages share the ordinary composer’s attachment controls.
    pub(super) fn room_composer(
        &mut self,
        id: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let files = self.draft_files();
        self.prepare_draft_thumbnails(&files, cx);
        let feed = self.agents.feeds.get(id);
        let state = self.agents.states.get(id);
        let room = self.agents.room(id);
        let progress = RoomProgress::read(
            feed.map_or(&[], |f| f.events.as_slice()),
            state,
            self.room_draft(id).and_then(|d| d.reply.as_ref()),
            chrono::Utc::now().timestamp() as f64,
        );
        let sending = feed.is_some_and(|feed| feed.sending.is_some());
        let pending = self.pending_room_post(id).is_some();
        let mut stack = div().w_full().flex().flex_col().gap_2();
        if let (Some(state), Some(room)) = (state, room) {
            let available = self.out.is_some() && !self.agents.room_ui.busy;
            let mut cards = Vec::new();
            for (index, action) in state.pending.iter().enumerate() {
                let member = room
                    .member_label(string(action, "member_id"))
                    .unwrap_or_else(|| string(action, "member_id").to_owned());
                let approval = action["kind"] == "approval";
                let discard = action["kind"] == "discard";
                let confirming = discard && self.agents.room_ui.discard.as_ref() == Some(action);
                let mut card = notice_card(if approval { 0xc68723 } else { DANGER }).flex_none();
                let mut detail = div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .text_color(ink(SECONDARY));
                if approval {
                    let operation = crate::app::agents::approval_operation(action);
                    let description = string(&action["approval"], "description").trim();
                    detail = detail
                        .child(quiet(crate::i18n::format_text!(
                            "{member} 等待批准",
                            "{member} is waiting for approval"
                        )))
                        .child(div().child(operation.unwrap_or(tr("无法核实具体操作")).to_owned()))
                        .children(
                            (!description.is_empty() && Some(description) != operation)
                                .then(|| quiet(description.to_owned())),
                        );
                } else if discard {
                    detail = detail.child(if confirming {
                        crate::i18n::format_text!(
                            "丢弃 {member} 的任务？已经执行的操作无法撤销。",
                            "Discard {member}'s task? Actions already taken cannot be undone."
                        )
                    } else {
                        crate::i18n::format_text!(
                            "{member} 的任务受阻",
                            "{member}'s task is blocked"
                        )
                    });
                } else if action["kind"] == "retry" {
                    detail = detail.child(crate::i18n::format_text!(
                        "{} 的回复失败了",
                        "{}'s reply failed",
                        member
                    ));
                } else {
                    continue;
                }
                card = card.child(detail);
                if confirming {
                    card = card.child(
                        control(
                            SharedString::from(format!("cancel-discard-{index}")),
                            tr("取消"),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.agents.room_ui.discard = None;
                            cx.notify();
                        })),
                    );
                }
                let mut offered = false;
                for choice in [None, Some("once"), Some("deny")] {
                    let Some(method) = crate::app::agents::action_method(action, choice) else {
                        continue;
                    };
                    if !self.agents.methods.contains(method) {
                        continue;
                    }
                    offered = true;
                    let label = match choice {
                        Some("once") => tr("允许一次"),
                        Some(_) => tr("拒绝"),
                        None if confirming => tr("确认丢弃"),
                        None if discard => tr("丢弃任务"),
                        None => tr("重试"),
                    };
                    let target = (id.to_owned(), action.clone());
                    card = card.child(
                        action_button(
                            SharedString::from(format!("room-action-{index}-{choice:?}")),
                            label,
                            available,
                        )
                        .when(discard, |b| b.text_color(ink(DANGER)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if available {
                                this.answer_room_action(&target.0, &target.1, choice, cx);
                            }
                        })),
                    );
                }
                if offered || approval {
                    cards.push(card);
                }
            }
            if !cards.is_empty() {
                stack = stack.child(
                    div()
                        .id("room-decisions")
                        .max_h(px(185.))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .children(cards),
                );
            }
        }
        if !self.agents.groups_driver {
            stack = stack.child(
                notice_card(DANGER).child(
                    div()
                        .flex_1()
                        .text_color(ink(MUTED))
                        .child(tr("网关的群聊服务没有运行，成员暂时不会回复")),
                ),
            );
        }
        let error = feed
            .and_then(|feed| feed.post_error.clone().or_else(|| feed.error.clone()))
            .or_else(|| {
                self.agents
                    .room_ui
                    .error
                    .clone()
                    .filter(|_| self.agents.room_ui.settings.is_none())
            });
        if let Some(error) = error {
            stack = stack.child(
                notice_card(DANGER)
                    .child(div().flex_1().min_w_0().text_color(ink(MUTED)).child(error))
                    .child(
                        control("dismiss-room-error", "")
                            .w(px(24.))
                            .h(px(24.))
                            .child(svg_symbol(icons::TAB_CLOSE, 12., MUTED))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.agents.room_ui.error = None;
                                if let Some(feed) =
                                    this.agents.feeds.get_mut(&this.agents.room_ui.room)
                                {
                                    feed.error = None;
                                    feed.post_error = None;
                                }
                                cx.notify();
                            })),
                    ),
            );
        }
        if let Some(room) = room.filter(|_| progress.busy() || state.is_some_and(|s| s.working)) {
            let mut parts = Vec::new();
            if let Some(round) = progress.round {
                parts.push(match state.and_then(|s| s.max_rounds) {
                    Some(max) => {
                        crate::i18n::format_text!("第 {round}/{max} 轮", "Round {round}/{max}")
                    }
                    None => crate::i18n::format_text!("第 {round} 轮", "Round {round}"),
                });
            }
            for member in &room.members {
                let id = &member.member_id;
                if let Some(phase) = progress.members.get(id).filter(|p| p.live()) {
                    let name = room.member_label(id).unwrap_or_else(|| id.clone());
                    parts.push(format!("{} · {}", name, phase.label()));
                }
            }
            if parts.is_empty() {
                parts.push(tr("工作中").to_owned())
            }
            stack = stack.child(
                div()
                    .px_1()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(div().size(px(6.)).rounded_full().bg(rgb(ACCENT)))
                    .children(parts.into_iter().map(quiet)),
            );
        }
        let Some(composer) = self
            .agents
            .room_ui
            .composer
            .clone()
            .filter(|_| self.agents.room_ui.room == id)
        else {
            return div();
        };
        if let Some(reply) = self.room_draft(id).and_then(|d| d.reply.as_ref()) {
            stack =
                stack.child(
                    notice_card(ACCENT)
                        .child(div().flex_1().min_w_0().truncate().child(
                            crate::i18n::format_text!(
                                "回复 {}：{}",
                                "Replying to {}: {}",
                                reply.author,
                                reply.quote
                            ),
                        ))
                        .children((!pending && !sending).then(|| {
                            icon_button("cancel-room-reply", icons::TAB_CLOSE, tr("取消回复"))
                                .on_click(cx.listener(|this, _, _, cx| this.cancel_room_reply(cx)))
                        })),
                );
        }
        if pending && !sending && self.agents.groups_capable == Some(true) {
            stack = stack.child(
                notice_card(ACCENT)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(tr("消息尚未确认，重试会使用同一条消息")),
                    )
                    .child(
                        action_button("retry-room-send", tr("重试"), self.out.is_some()).on_click(
                            cx.listener(|this, _, window, cx| this.send_room_message(window, cx)),
                        ),
                    ),
            );
        }
        let focused = composer.read(cx).focus_handle(cx).is_focused(window);
        let has_text = !composer.read(cx).value().trim().is_empty();
        let uploads = self.agents.methods.contains("groups.attachment.upload");
        let editable =
            !sending && !pending && self.out.is_some() && self.agents.groups_capable == Some(true);
        let can_send = editable
            && !self.clipboard_loading()
            && (has_text || !files.is_empty())
            && (files.is_empty() || uploads);
        let send = div()
            .id("room-send")
            .size(px(26.))
            .flex_none()
            .rounded_full()
            .bg(rgb(if can_send { 0x272d36 } else { 0xdde2e9 }))
            .flex()
            .items_center()
            .justify_center()
            .when(can_send, |button| {
                button.cursor_pointer().hover(|style| style.bg(rgb(ACCENT)))
            })
            .tooltip(|window, cx| {
                gpui_component::tooltip::Tooltip::new(tr("发送（Enter）")).build(window, cx)
            })
            .child(svg_symbol(icons::ARROW_UP, 15., SURFACE))
            .on_click(cx.listener(move |this, _, window, cx| {
                if can_send {
                    this.send_room_message(window, cx)
                }
            }));
        let mention = self.room_mention_open(window, cx);
        let input =
            div()
                .when(uploads && editable, |input| {
                    input.capture_action(cx.listener(
                        |this, _: &gpui_component::input::Paste, window, cx| {
                            this.paste_composer(true, window, cx)
                        },
                    ))
                })
                .key_context(if mention {
                    "HermesRoomComposer HermesCompletionOpen"
                } else {
                    "HermesRoomComposer"
                })
                .on_action(cx.listener(|this, _: &crate::PreviousCompletion, _, cx| {
                    this.move_room_mention(true, cx)
                }))
                .on_action(cx.listener(|this, _: &crate::NextCompletion, _, cx| {
                    this.move_room_mention(false, cx)
                }))
                .on_action(
                    cx.listener(|this, _: &crate::AcceptCompletion, window, cx| {
                        this.choose_room_mention(None, window, cx)
                    }),
                )
                .on_action(cx.listener(|this, _: &crate::CloseCompletion, _, cx| {
                    this.dismiss_room_mention(cx)
                }))
                .child(
                    super::text_field(&composer)
                        .appearance(false)
                        .bordered(false)
                        .bg(gpui::transparent_black())
                        .px_1()
                        .disabled(!editable),
                );
        let popup = mention.then(|| {
            let state = &self.agents.room_ui.mention;
            let rows = state.rows.iter().enumerate().map(|(index, (tag, title))| {
                crate::app::slash_menu::completion_row(
                    index,
                    state.selected,
                    tag.clone().into(),
                    title.clone().into(),
                    true,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.choose_room_mention(Some(index), window, cx)
                }))
            });
            crate::app::slash_menu::completion_popup(
                "room-mention-menu",
                tr("点名成员"),
                f32::from(window.viewport_size().width).min(640.),
                &state.scroll,
                rows,
            )
        });
        stack = stack.child(
            div().w_full().relative().children(popup).child(
                panel()
                    .id("room-composer-panel")
                    .when(uploads && editable, |panel| {
                        panel
                            .drag_over::<gpui::ExternalPaths>(|style, _, _, _| {
                                style.border_color(rgb(ACCENT))
                            })
                            .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, _, cx| {
                                this.drop_files(paths.paths(), cx)
                            }))
                    })
                    .children(
                        (!files.is_empty())
                            .then(|| self.draft_attachments(&files, None, editable, cx)),
                    )
                    .w_full()
                    .rounded(px(6.))
                    .bg(crate::theme::composer(0xf9f9fb).alpha(0.93))
                    .border_color(rgb(if focused { ACCENT } else { LINE }))
                    .when(crate::ambience::enabled(), |panel| {
                        crate::ambience::panel(panel, crate::ambience::PANEL_CORNERS, true)
                            .border_color(crate::ambience::edge(focused))
                    })
                    .overflow_hidden()
                    .child(
                        div()
                            .min_h(px(35.))
                            .px_2()
                            .py(px(4.))
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .children(uploads.then(|| self.composer_tools(editable, cx)))
                            .child(div().flex_1().min_w_0().child(input))
                            .children(sending.then(|| quiet(tr("发送中…"))))
                            .child(send),
                    ),
            ),
        );
        div()
            .w_full()
            .flex_none()
            .flex()
            .justify_center()
            .px_3()
            .pb(px(crate::ambience::composer_gap()))
            .pt_2()
            .child(stack)
    }
}

/// A header strip above a chat, in the transcript's own inset.
fn strip() -> Div {
    div()
        .flex_none()
        .h(px(40.))
        .px(px(super::TRANSCRIPT_INSET))
        .flex()
        .items_center()
        .gap_2()
        .border_b_1()
        .border_color(rgb(LINE))
}

/// The card the composer uses for a notice: a coloured dot, words, actions.
fn notice_card(dot: u32) -> Div {
    panel()
        .flex()
        .items_center()
        .gap_2()
        .pl_3()
        .pr_1()
        .py_1()
        .min_h(px(32.))
        .text_size(px(12.))
        .font(crate::style::interface_font())
        .child(div().size(px(6.)).flex_none().rounded_full().bg(rgb(dot)))
}

fn caption(text: &'static str) -> Div {
    div()
        .text_size(px(11.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(ink(MUTED))
        .child(text)
}

fn counted_items(label: &'static str, count: usize) -> Div {
    div()
        .mt_2()
        .flex()
        .flex_none()
        .items_center()
        .gap_2()
        .child(caption(label))
        .child(quiet(count.to_string()))
}

fn counted(label: &'static str, used: usize, limit: usize) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .child(caption(label))
        .child(
            div()
                .text_size(px(10.5))
                .text_color(ink(if used > limit { DANGER } else { MUTED }))
                .child(format!("{used}/{limit}")),
        )
}

fn radio(on: bool) -> Div {
    div()
        .size(px(14.))
        .flex_none()
        .rounded_full()
        .border_1()
        .border_color(rgb(if on { ACCENT } else { 0xb7bfcc }))
        .flex()
        .items_center()
        .justify_center()
        .children(on.then(|| div().size(px(6.)).rounded_full().bg(rgb(ACCENT))))
}

/// A sidebar row's activity dot, with what it means on hover.
pub(super) fn activity_dot(id: SharedString, activity: Activity) -> Stateful<Div> {
    let label = activity.label();
    div()
        .id(id)
        .size(px(14.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(label).build(window, cx))
        .child(
            div()
                .size(px(7.))
                .rounded_full()
                .bg(rgb(activity.color()))
                .when(activity == Activity::Working, |dot| dot.opacity(0.75)),
        )
}

/// A labelled band on the Agents tab, styled like the conversation list's sections.
fn page_section(icon: &'static str, label: &'static str) -> Div {
    div()
        .h(px(26.))
        .flex_none()
        .flex()
        .items_center()
        .gap_2()
        .px_2()
        .text_size(px(11.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(ink(ACCENT))
        .child(svg_symbol(icon, 11., ACCENT))
        .child(div().flex_1().child(label))
}

fn page_row(id: SharedString, selected: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.))
        .px_2()
        .rounded(px(5.))
        .cursor_pointer()
        .when(selected, |row| row.bg(rgb(SELECTED)))
        .hover(|style| {
            style.bg(rgb(if selected {
                SELECTED
            } else {
                super::sidebar_view::SIDEBAR_HOVER
            }))
        })
}

fn row_text(
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    selected: bool,
) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(1.))
        .child(
            div()
                .truncate()
                .text_size(px(13.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(ink(if selected { INK } else { SECONDARY }))
                .child(title.into()),
        )
        .child(
            div()
                .truncate()
                .text_size(px(11.))
                .text_color(ink(MUTED))
                .child(detail.into()),
        )
}

fn quiet(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(11.))
        .line_height(px(16.))
        .text_color(ink(MUTED))
        .child(text.into())
}

fn error_note(text: impl Into<SharedString>) -> Div {
    quiet(text)
        .text_color(ink(DANGER))
        .bg(rgb(0xfff3f2))
        .rounded(px(4.))
        .px_2()
        .py_1()
}

fn list_heading(text: impl Into<SharedString>) -> Div {
    div()
        .px_2()
        .pt_2()
        .pb_1()
        .text_size(px(10.5))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(ink(MUTED))
        .truncate()
        .child(text.into())
}

fn section(label: &'static str, body: impl IntoElement) -> Div {
    div()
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
                .child(label),
        )
        .child(body)
}

fn field(label: &'static str, input: impl IntoElement) -> Div {
    div()
        .flex_none()
        .flex()
        .flex_col()
        .gap_1()
        .child(quiet(label))
        .child(input)
}

fn empty_state(icon: &'static str, text: &'static str) -> Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .px_3()
        .child(svg_symbol(icon, 24., MUTED))
        .child(quiet(text))
}

fn action_button(
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    enabled: bool,
) -> Stateful<Div> {
    control(id, label)
        .bg(rgb(SURFACE))
        .border_1()
        .border_color(rgb(LINE))
        .when(!enabled, |button| button.opacity(0.55).cursor_default())
}

fn check_box(on: bool) -> Div {
    div()
        .size(px(14.))
        .flex_none()
        .rounded(px(3.))
        .border_1()
        .border_color(rgb(if on { ACCENT } else { 0xb7bfcc }))
        .when(on, |box_| box_.bg(rgb(ACCENT)))
        .flex()
        .items_center()
        .justify_center()
        .children(on.then(|| div().size(px(6.)).rounded(px(1.)).bg(gpui::rgb(0xffffff))))
}

fn swatch(
    id: impl Into<gpui::ElementId>,
    color: Option<u32>,
    selected: bool,
    cx: &mut Context<Desktop>,
) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(22.))
        .flex_none()
        .rounded_full()
        .cursor_pointer()
        .border_2()
        .border_color(if selected {
            rgb(INK)
        } else {
            gpui::rgb(0xffffff).alpha(0.)
        })
        .p(px(2.))
        .child(match color {
            Some(color) => div().size_full().rounded_full().bg(gpui::rgb(color)),
            None => div()
                .size_full()
                .rounded_full()
                .border_1()
                .border_color(rgb(0xb7bfcc))
                .flex()
                .items_center()
                .justify_center()
                .child(svg_symbol(icons::NO_COLOR, 10., MUTED)),
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            if !this.agents.panel.busy
                && let Some(form) = this.agents.panel.agent_form.as_mut()
            {
                form.color = color;
                cx.notify();
            }
        }))
}
