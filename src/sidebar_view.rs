use crate::theme::{ink, rgb};

use crate::i18n::text as tr;

use std::time::Duration;

use gpui::{
    Anchor, Animation, AnimationExt as _, AnyElement, AppContext, Bounds, Context, Div, Focusable,
    IntoElement, PathBuilder, Pixels, Render, SharedString, Window, anchored, canvas, deferred,
    div, linear_color_stop, linear_gradient, point, prelude::*, px,
};
use gpui_component::{
    Sizable,
    button::{Button, ButtonVariants},
    input::Input,
    menu::{ContextMenuExt, DropdownMenu, PopupMenuItem},
};
use serde_json::json;

use super::{
    ACCENT, Desktop, INK, LINE, MUTED, SECONDARY, SELECTED, UNREAD, icon_button, icons,
    sidebar_tree, svg_symbol, tab_view,
};

const SIDEBAR_BACKGROUND: u32 = 0xfafafa;
const SIDEBAR_GLASS_TINT: u32 = 0xffffff;
pub(super) const SIDEBAR_HOVER: u32 = 0xe9edf4;
const PROFILE_LIVE: u32 = 0x3e8e83;

#[derive(Clone)]
struct PinnedDrag {
    profile: String,
    key: String,
    title: SharedString,
    index: usize,
}

impl Render for PinnedDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        super::panel()
            .w(px(168.))
            .h(px(28.))
            .px_2()
            .flex()
            .gap_2()
            .items_center()
            .shadow_md()
            .text_size(px(12.))
            .text_color(ink(SECONDARY))
            .child(svg_symbol(icons::PIN, 12., MUTED))
            .child(div().min_w_0().truncate().child(self.title.clone()))
    }
}

impl Desktop {
    pub(super) fn sidebar(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let winter = self.ambient_effect().is_some();
        let agents_tab = self.sidebar_agents();
        let list = div()
            .w(px(self.sidebar_width(window)))
            .flex_none()
            .flex()
            .flex_col()
            .bg(if self.has_workspace_background() {
                let glass = cfg!(windows) && self.settings.display.sidebar_glass;
                let tint = if glass {
                    0.34 - f32::from(self.settings.display.sidebar_transparency()) / 100.
                } else {
                    0.34
                };
                crate::theme::sidebar(SIDEBAR_BACKGROUND).alpha(
                    tint * (1.
                        - f32::from(self.settings.display.background().window_transparency())
                            / 100.),
                )
            } else if cfg!(windows) && self.settings.display.sidebar_glass {
                crate::theme::sidebar(SIDEBAR_GLASS_TINT)
                    .alpha(1. - f32::from(self.settings.display.sidebar_transparency()) / 100.)
            } else {
                crate::theme::sidebar(SIDEBAR_BACKGROUND)
            })
            .when(crate::theme::cloud_post(), |list| {
                list.relative().pl(px(9.)).child(crate::cloud_post::stationery(crate::ambience::Surface::Sidebar))
            })
            .child(
                div()
                    .h(px(32.))
                    .px_4()
                    .flex()
                    .items_center()
                    .gap_4()
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .child(
                        sidebar_tab("sidebar-tab-sessions", tr("会话"), !agents_tab, None)
                            .on_click(
                                cx.listener(|this, _, _, cx| this.show_sidebar_agents(false, cx)),
                            ),
                    )
                    .child(
                        sidebar_tab(
                            "sidebar-tab-agents",
                            tr("智能体"),
                            agents_tab,
                            (!agents_tab).then(|| self.agents_attention()).flatten(),
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.show_sidebar_agents(true, cx))),
                    )
                    .child(div().flex_1())
                    .when(!agents_tab, |header| header.child(self.session_list_actions(cx))),
            )
            .when(agents_tab, |list| list.child(self.agents_page(window, cx)))
            .when(!agents_tab, |list| {
                list.child(
                    div()
                        .p_3()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(self.profile_row(cx))
                        .child(
                            div()
                                .id("new-chat")
                                .px_2()
                                .h(px(32.))
                                .flex()
                                .gap_2()
                                .items_center()
                                .cursor_pointer()
                                .rounded(px(5.))
                                .hover(|s| s.bg(rgb(SELECTED)))
                                .child(svg_symbol(icons::ROBOT, 16., MUTED))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(13.))
                                        .text_color(ink(SECONDARY))
                                        .child(tr("新建会话")),
                                )
                                .child(
                                    div().flex().flex_none().gap(px(3.)).children(
                                        if cfg!(target_os = "macos") {
                                            ["⌘", "N"]
                                        } else {
                                            ["Ctrl", "N"]
                                        }
                                        .into_iter()
                                        .map(|key| {
                                            div()
                                                .h(px(17.))
                                                .min_w(px(16.))
                                                .px(px(3.))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .rounded(px(3.))
                                                .border_1()
                                                .border_color(rgb(0xe3e8ef))
                                                .bg(rgb(0xf7f8fa))
                                                .text_size(px(9.5))
                                                .text_color(ink(MUTED))
                                                .child(key)
                                        }),
                                    ),
                                )
                                .on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.new_chat_tab(window, cx)
                                    }),
                                ),
                        )
                        .child(self.sidebar_search(&self.search, window, cx)),
                )
            })
            .when(!agents_tab, |list| list.child(self.sidebar_sessions(cx)))
            .child(self.cron_sidebar(cx));
        if !winter && !crate::theme::cloud_post() {
            return list;
        }
        // 冬夜: the list floats as a slab of ice inside the window.
        crate::ambience::panel(
            list.relative()
                .overflow_hidden()
                .mt(px(8.))
                .mb(px(18.))
                .ml(px(10.)),
            crate::ambience::PANEL_CORNERS,
            false,
        )
        .child(crate::ambience::anchor(crate::ambience::Surface::Sidebar))
    }

    pub(super) fn sidebar_search(
        &self,
        field: &gpui::Entity<gpui_component::input::InputState>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let search = field.read(cx);
        let searching = search.focus_handle(cx).is_focused(window);
        let has_query = search.text().len() > 0;
        let clear = field.clone();
        div()
            .flex()
            .gap(px(6.))
            .items_center()
            .mx_2()
            .h(px(26.))
            .border_b_1()
            .border_color(gpui::transparent_black())
            .when(searching, |field| field.border_color(rgb(ACCENT)))
            .child(svg_symbol(
                icons::SIDEBAR_SEARCH,
                14.,
                if searching || has_query {
                    MUTED
                } else {
                    0xb0b7bf
                },
            ))
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(field)
                        .appearance(false)
                        .bordered(false)
                        .small()
                        .px_0(),
                ),
            )
            .children(has_query.then(|| {
                icon_button("clear-sidebar-search", icons::TAB_CLOSE, tr("清除搜索"))
                    .size(px(21.))
                    .on_click(cx.listener(move |_, _, window, cx| {
                        clear.update(cx, |input, cx| {
                            input.replace_all("", window, cx);
                            input.focus(window, cx);
                        });
                    }))
            }))
    }

    /// The profile the conversation list shows, as a quiet list row rather than a form control.
    fn profile_row(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let current = self.active_profile().to_owned();
        let label = self.profile_label(&current);
        let current_profile = self.profiles.entries.iter().find(|profile| profile.name == current);
        let profiles: Vec<_> = self
            .profiles
            .entries
            .iter()
            .map(|profile| (profile.clone(), self.profile_face(&profile.name)))
            .collect();
        let connected = self.out.is_some();
        let desktop = cx.entity().downgrade();
        Button::new("profile-row")
            .ghost()
            .compact()
            .w_full()
            .px_2()
            .h(px(30.))
            .rounded(px(5.))
            .hover(|style| style.bg(rgb(SELECTED)))
            .tooltip(crate::i18n::format_text!(
                "切换配置档案 · {label}",
                "Switch profile · {label}"
            ))
            .child(
                div()
                    .w_full()
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(match current_profile {
                        Some(profile) => super::profile_editor_view::profile_avatar(
                            profile, self.profile_face(&current).as_ref(), 17.,
                        ),
                        None => svg_symbol(icons::PROFILE_CARD, 16., MUTED),
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(ink(SECONDARY))
                            .child(label),
                    )
                    .child(svg_symbol(icons::CHEVRON_DOWN, 12., MUTED).flex_none()),
            )
            .dropdown_menu_with_anchor(Anchor::TopLeft, move |mut menu, _, _| {
                menu = menu.min_w(px(200.)).label(tr("切换配置档案"));
                for (profile, face) in &profiles {
                    let target = desktop.clone();
                    let name = profile.name.clone();
                    let selected = current == name;
                    let title = if profile.label.as_ref() == name {
                        profile.label.clone()
                    } else {
                        format!("{} · {name}", profile.label).into()
                    };
                    let profile = profile.clone();
                    let face = face.clone();
                    menu = menu.item(
                        PopupMenuItem::element(move |_, _| {
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .min_w_0()
                                .child(super::profile_editor_view::profile_avatar(
                                    &profile, face.as_ref(), 17.,
                                ))
                                .child(div().flex_1().min_w_0().truncate().child(title.clone()))
                                .children(selected.then(|| {
                                    div()
                                        .size(px(6.))
                                        .flex_none()
                                        .rounded_full()
                                        .bg(rgb(PROFILE_LIVE))
                                }))
                        })
                        .on_click(move |_, window, cx| {
                            let _ =
                                target.update(cx, |this, cx| this.open_profile(&name, window, cx));
                        }),
                    );
                }
                menu.separator()
                    .item(tab_view::menu_item(
                        &desktop,
                        tr("管理配置档案…"),
                        icons::PROFILE_CARD,
                        connected,
                        |this, window, cx| this.open_profile_editor(window, cx),
                    ))
                    .item(tab_view::menu_item(
                        &desktop,
                        tr("刷新配置档案列表"),
                        icons::REFRESH,
                        connected,
                        |this, window, cx| this.load_profiles(window, cx),
                    ))
            })
    }

    pub(super) fn session_row(
        &self,
        entry: sidebar_tree::Entry,
        now: i64,
        desktop: gpui::WeakEntity<Self>,
        reduce_motion: bool,
    ) -> AnyElement {
        let sidebar_tree::Entry { row, depth, last } = entry;
        let unread = self
            .unread_sessions
            .get(&row.profile, &row.id)
            .unwrap_or(row.unread);
        let selected = self.selected.as_deref() == Some(&row.id);
        let session = self.sessions.get(&row.id);
        let running = session.is_some_and(|session| session.running);
        let waiting = session.is_some_and(|session| !session.prompts.is_empty());
        let background = self.session_has_activity(row);
        let show_running =
            (running || background) && !waiting && !row.archived && self.out.is_some();
        let key = row.id.clone();
        let title_color = self
            .title_color(&row.profile, &row.id, row.pin_order_key())
            .map_or(if selected { INK } else { SECONDARY }, |color| {
                color.style().1
            });

        let open = row.clone();
        let middle = row.clone();
        let mut menu_summary = row.clone();
        menu_summary.unread = unread;
        let trigger_summary = menu_summary.clone();
        let click_desktop = desktop.clone();
        let middle_desktop = desktop.clone();
        let trigger_desktop = desktop.clone();
        let click_desktop_for_pin = desktop.clone();
        let drag_summary = trigger_summary.clone();
        let row = div()
            .id("row")
            .group("sidebar-session")
            .relative()
            .h(px(26.))
            .flex_none()
            .rounded(px(3.))
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .when(depth > 0, |this| {
                this.pl(px(8. + 9. * depth.min(6) as f32)).child(
                    div()
                        .flex_none()
                        .w(px(11.))
                        .text_size(px(11.))
                        .text_color(ink(0x8c95a3))
                        .child(if last { "└" } else { "├" }),
                )
            })
            .cursor_pointer()
            .when(selected, |row| row.bg(rgb(SELECTED)))
            .when(selected && crate::theme::cloud_post(), crate::cloud_post::highlight)
            .hover(|style| style.bg(rgb(if selected { SELECTED } else { SIDEBAR_HOVER })))
            .on_click(move |event: &gpui::ClickEvent, window, app| {
                let _ = click_desktop.update(app, |this, cx| {
                    let mods = event.modifiers();
                    let new_tab = mods.control || cfg!(target_os = "macos") && mods.platform;
                    if mods.shift && !new_tab && !mods.alt && !open.archived {
                        this.patch_session(
                            &open.id,
                            &open.profile,
                            json!({"pinned":!open.pinned}),
                            window,
                            cx,
                        );
                    } else {
                        this.open_session(&open, new_tab, window, cx);
                    }
                });
            })
            .on_mouse_up(gpui::MouseButton::Middle, move |_, window, app| {
                app.stop_propagation();
                let _ = middle_desktop
                    .update(app, |this, cx| this.open_session(&middle, true, window, cx));
            })
            .child(
                div()
                    .size(px(12.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(if row.archived {
                        svg_symbol(icons::ARCHIVE, 12., MUTED)
                    } else if background && !waiting && !running && !unread {
                        div()
                            .size(px(7.))
                            .rounded_full()
                            .border_1()
                            .border_color(rgb(ACCENT))
                    } else {
                        div()
                            .size(px(if unread && !waiting && !running {
                                6.
                            } else {
                                5.
                            }))
                            .rounded_full()
                            .bg(rgb(if waiting {
                                0xc68723
                            } else if running {
                                ACCENT
                            } else if unread {
                                UNREAD
                            } else {
                                0x9da5b0
                            }))
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.5))
                    .text_color(ink(title_color))
                    .font_weight(if unread {
                        gpui::FontWeight::MEDIUM
                    } else {
                        gpui::FontWeight::NORMAL
                    })
                    .child(row.title.clone()),
            )
            .child(
                div()
                    .relative()
                    .w(px(48.))
                    .h_full()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_end()
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(ink(MUTED))
                            .group_hover("sidebar-session", |style| style.invisible())
                            .child(session_age(row.updated_at, now)),
                    )
                    .child(
                        div()
                            .id("session-row-actions")
                            .absolute()
                            .right_0()
                            .top_0()
                            .h_full()
                            .flex()
                            .items_center()
                            .on_click(|_, _, cx| cx.stop_propagation())
                            .child(
                                Button::new("session-menu")
                                    .ghost()
                                    .compact()
                                    .size(px(21.))
                                    .p_0()
                                    .tooltip(tr("会话操作"))
                                    .child(
                                        svg_symbol(icons::KEBAB, 14., MUTED)
                                            .invisible()
                                            .group_hover("sidebar-session", |style| {
                                                style.visible()
                                            }),
                                    )
                                    .dropdown_menu_with_anchor(
                                        gpui::Anchor::TopRight,
                                        move |menu, window, cx| {
                                            tab_view::sidebar_menu(
                                                menu,
                                                &trigger_desktop,
                                                &trigger_summary,
                                                window,
                                                cx,
                                            )
                                        },
                                    ),
                            ),
                    ),
            )
            .when(show_running, |row| {
                row.child(running_outline(reduce_motion))
            })
            .context_menu(move |menu, window, cx| {
                tab_view::sidebar_menu(menu, &desktop, &menu_summary, window, cx)
            });
        div()
            .id(SharedString::from(format!("session-{key}")))
            .flex_none()
            .when(
                !self.archived_only && self.query.is_empty() && drag_summary.pinned,
                |element| {
                    let profile = self.profiles.scope.profile.clone();
                    let key = drag_summary.pin_order_key().to_owned();
                    let hover_profile = profile.clone();
                    let hover_key = key.clone();
                    let index = self.pin_index(&key).unwrap_or_default();
                    let reorder = click_desktop_for_pin;
                    element
                        .on_drag(
                            PinnedDrag {
                                profile: profile.clone(),
                                key: key.clone(),
                                title: drag_summary.title.clone(),
                                index,
                            },
                            |drag, _, _, cx| cx.new(|_| drag.clone()),
                        )
                        .drag_over::<PinnedDrag>(move |style, drag, _, _| {
                            if drag.profile == hover_profile && drag.key != hover_key {
                                let style = if drag.index < index {
                                    style.border_b_1()
                                } else {
                                    style.border_t_1()
                                };
                                style.border_color(rgb(ACCENT))
                            } else {
                                style
                            }
                        })
                        .on_drop(move |drag: &PinnedDrag, _, cx| {
                            if drag.profile == profile {
                                let _ = reorder.update(cx, |this, cx| {
                                    this.reorder_pins(&profile, &drag.key, &key, cx);
                                });
                            }
                        })
                },
            )
            .child(row)
            .into_any_element()
    }
}

/// One of the two labels at the top of the sidebar; the active one carries the accent underline.
impl Desktop {
    /// Turns the archived filter on or off. While it is on, a reminder bubble
    /// appears once beside the toggle if it stays on for a while.
    pub(crate) fn set_archived_only(
        &mut self,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.archived_only = on;
        self.archived_hint = false;
        self.archived_hint_job = on.then(|| {
            cx.spawn(async |this, cx| {
                cx.background_executor().timer(ARCHIVED_HINT_AFTER).await;
                let shown = this.update(cx, |this, cx| {
                    this.archived_hint = this.archived_only;
                    cx.notify();
                    this.archived_hint
                });
                if !matches!(shown, Ok(true)) {
                    return;
                }
                cx.background_executor().timer(ARCHIVED_HINT_FOR).await;
                let _ = this.update(cx, |this, cx| {
                    this.archived_hint = false;
                    cx.notify();
                });
            })
        });
        self.fetch_list(0, false, window, cx);
    }

    fn session_list_actions(&self, cx: &mut Context<Self>) -> Div {
        let actions = div()
            .flex()
            .items_center()
            .gap_1()
            .child(self.archived_toggle(cx));
        let can_mark = !self.unread_sessions.mark_all_unavailable;
        let can_import = !self.import_unavailable;
        if self.out.is_none() || !(can_mark || can_import) {
            return actions;
        }
        let desktop = cx.weak_entity();
        let profile = self.active_profile().to_owned();
        let ready = self.unread_sessions.marking_all.is_none();
        actions.child(
            Button::new("session-list-menu")
                .ghost()
                .compact()
                .size(px(23.))
                .p_0()
                .tooltip(tr("会话列表操作"))
                .child(svg_symbol(icons::ELLIPSIS, 14., MUTED))
                .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                    let mut menu = menu;
                    if can_mark {
                        let profile = profile.clone();
                        menu = menu.item(tab_view::menu_item(
                            &desktop,
                            if ready { tr("全部标记为已读") } else { tr("正在标记为已读…") },
                            icons::MAIL_READ,
                            ready,
                            move |this, window, cx| {
                                if this.active_profile() == profile {
                                    this.mark_all_read(window, cx);
                                }
                            },
                        ));
                    }
                    if can_import {
                        let profile = profile.clone();
                        menu = menu.item(tab_view::menu_item(
                            &desktop,
                            tr("导入会话…"),
                            icons::DOWNLOAD,
                            true,
                            move |this, window, cx| {
                                if this.active_profile() == profile {
                                    this.open_session_import(window, cx);
                                }
                            },
                        ));
                    }
                    menu
                }),
        )
    }

    fn archived_toggle(&self, cx: &mut Context<Self>) -> Div {
        let on = self.archived_only;
        let label = if on {
            tr("返回会话")
        } else {
            tr("查看已归档会话")
        };
        let button = div()
            .id("archived-list")
            .size(px(23.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .cursor_pointer()
            .when(on, |button| {
                button
                    .bg(rgb(ACCENT).alpha(0.13))
                    .hover(|style| style.bg(rgb(ACCENT).alpha(0.2)))
            })
            .when(!on, |button| button.hover(|style| style.bg(rgb(SELECTED))))
            .tooltip(move |window, cx| {
                gpui_component::tooltip::Tooltip::new(label).build(window, cx)
            })
            .child(svg_symbol(
                icons::ARCHIVE,
                13.,
                if on { ACCENT } else { MUTED },
            ))
            .on_click(cx.listener(|this, _, window, cx| {
                let on = !this.archived_only;
                this.set_archived_only(on, window, cx);
            }));
        div()
            .relative()
            .flex_none()
            .child(button)
            .when(on && self.archived_hint, |toggle| {
                toggle.child(
                    div().absolute().right_0().top(px(23.)).child(deferred(
                        anchored()
                            .anchor(Anchor::TopRight)
                            .child(archived_hint_bubble(cx)),
                    )),
                )
            })
    }
}

/// How long the archived list stays open before the reminder bubble appears.
const ARCHIVED_HINT_AFTER: Duration = Duration::from_secs(120);
/// How long the reminder bubble stays before it fades out by itself.
const ARCHIVED_HINT_FOR: Duration = Duration::from_secs(8);
const HINT_BUBBLE: u32 = 0x292e35;

fn archived_hint_bubble(cx: &mut Context<Desktop>) -> impl IntoElement {
    // The tail sits under the middle of the 23px toggle above the bubble.
    let tail = canvas(
        |_, _, _| {},
        |bounds: Bounds<Pixels>, _, window, _| {
            let mut path = PathBuilder::fill();
            let o = bounds.origin;
            path.move_to(point(o.x, o.y + px(5.)));
            path.line_to(point(o.x + px(5.), o.y));
            path.line_to(point(o.x + px(10.), o.y + px(5.)));
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, rgb(HINT_BUBBLE));
            }
        },
    )
    .w(px(10.))
    .h(px(5.));
    div()
        .id("archived-hint")
        .pt(px(3.))
        .flex()
        .flex_col()
        .items_end()
        .cursor_pointer()
        .child(div().mr(px(6.5)).child(tail))
        .child(
            div()
                .px_2()
                .py(px(5.))
                .rounded(px(5.))
                .bg(rgb(HINT_BUBBLE))
                .shadow_md()
                .text_size(px(12.))
                .text_color(ink(0xffffff))
                .whitespace_nowrap()
                .child(tr("正在看已归档会话，点这里返回")),
        )
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(|this, _, window, cx| this.set_archived_only(false, window, cx)))
        .with_animation(
            "archived-hint-in",
            Animation::new(Duration::from_millis(180)),
            |bubble, delta| bubble.opacity(delta),
        )
}

fn sidebar_tab(
    id: &'static str,
    label: &'static str,
    active: bool,
    attention: Option<crate::app::agents::Activity>,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .h_full()
        .flex()
        .items_center()
        .gap(px(5.))
        .border_b_2()
        .border_color(if active {
            rgb(ACCENT)
        } else {
            gpui::transparent_black().into()
        })
        .text_size(px(13.))
        .cursor_pointer()
        .when(active, |tab| {
            tab.font_weight(gpui::FontWeight::MEDIUM)
                .text_color(ink(INK))
        })
        .when(!active, |tab| {
            tab.text_color(ink(MUTED))
                .hover(|style| style.text_color(ink(SECONDARY)))
        })
        .child(label)
        .children(attention.map(|activity| {
            div()
                .size(px(6.))
                .rounded_full()
                .bg(gpui::rgb(activity.color()))
        }))
}

fn running_outline(reduce_motion: bool) -> AnyElement {
    let accent = rgb(ACCENT);
    let track = div()
        .absolute()
        .inset_0()
        .rounded(px(3.))
        .border_1()
        .border_color(accent.alpha(if reduce_motion { 0.65 } else { 0.17 }));
    if reduce_motion {
        return track.into_any_element();
    }
    track
        .with_animation(
            "session-running-outline",
            Animation::new(Duration::from_millis(2230))
                .repeat()
                .with_max_fps(60.),
            move |outline, phase| {
                outline.child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, (), window, _| paint_running_outline(bounds, phase, window),
                    )
                    .absolute()
                    .inset_0(),
                )
            },
        )
        .into_any_element()
}

fn paint_running_outline(bounds: Bounds<Pixels>, phase: f32, window: &mut Window) {
    let inset = px(1.);
    let radius = px(2.);
    let (left, top) = (bounds.left() + inset, bounds.top() + inset);
    let (right, bottom) = (bounds.right() - inset, bounds.bottom() - inset);
    if right - left <= radius * 2. || bottom - top <= radius * 2. {
        return;
    }

    let outline = [
        point(left + radius, top),
        point(right - radius, top),
        point(right, top + radius),
        point(right, bottom - radius),
        point(right - radius, bottom),
        point(left + radius, bottom),
        point(left, bottom - radius),
        point(left, top + radius),
        point(left + radius, top),
    ];
    let mut lengths = [0.; 9];
    for (edge, vertices) in outline.windows(2).enumerate() {
        let delta = vertices[1] - vertices[0];
        lengths[edge + 1] = lengths[edge] + f32::from(delta.x).hypot(f32::from(delta.y));
    }
    let perimeter = lengths[outline.len() - 1];
    let beam_length = perimeter * 0.32;
    let start = (1. + phase) * perimeter - beam_length;
    let accent = rgb(ACCENT);
    let stops = [(0., 0.), (0.33, 0.17), (0.67, 0.94), (0.85, 0.48), (1., 0.)];
    for loop_offset in [0., perimeter] {
        for (edge, vertices) in outline.windows(2).enumerate() {
            let edge_start = lengths[edge] + loop_offset;
            let edge_end = lengths[edge + 1] + loop_offset;
            if edge_end <= start || edge_start >= start + beam_length {
                continue;
            }
            let delta = vertices[1] - vertices[0];
            let angle = f32::from(delta.y).atan2(f32::from(delta.x)).to_degrees() + 90.;
            let point_at = |distance| {
                vertices[0] + delta * ((distance - edge_start) / (edge_end - edge_start))
            };
            for stops in stops.windows(2) {
                let (a, alpha_a) = stops[0];
                let (b, alpha_b) = stops[1];
                let band_start = start + beam_length * a;
                let band_end = start + beam_length * b;
                let from = edge_start.max(band_start);
                let to = edge_end.min(band_end);
                if from >= to {
                    continue;
                }
                let alpha_at = |distance| {
                    alpha_a
                        + (alpha_b - alpha_a) * ((distance - band_start) / (band_end - band_start))
                };
                let mut path = PathBuilder::stroke(px(1.35));
                path.move_to(point_at(from));
                path.line_to(point_at(to));
                if let Ok(path) = path.build() {
                    window.paint_path(
                        path,
                        linear_gradient(
                            angle,
                            linear_color_stop(accent.alpha(alpha_at(from)), 0.),
                            linear_color_stop(accent.alpha(alpha_at(to)), 1.),
                        ),
                    );
                }
            }
        }
    }
}

pub(super) fn session_age(timestamp: i64, now: i64) -> String {
    if timestamp <= 0 {
        return String::new();
    }
    match now.saturating_sub(timestamp).max(0) {
        0..=59 => tr("刚刚").into(),
        n if n < 3_600 => crate::i18n::format_text!("{}分", "{} min", n / 60),
        n if n < 86_400 => crate::i18n::format_text!("{}小时", "{} hr", n / 3_600),
        n => crate::i18n::format_text!("{}天", "{} days", n / 86_400),
    }
}
