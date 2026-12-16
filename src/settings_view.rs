use crate::theme::{ink, rgb, rgba};
use crate::settings::DeviceMode;

use crate::i18n::text as tr;

use gpui::{
    AnyElement, Context, Div, Entity, FocusHandle, FontWeight, ListOffset, Stateful, Subscription,
    Window, div, prelude::*, px,
};
#[cfg(not(windows))]
use gpui_component::Disableable;
use gpui_component::{
    Sizable,
    button::{Button, ButtonCustomVariant, ButtonVariants},
    slider::{Slider, SliderEvent, SliderState},
    switch::Switch,
};

use crate::{
    i18n::Language,
    settings::{AttachmentTransport, DisplayPreferences, MotionFrameRate, ReasoningVisibility},
};

use super::{
    Desktop,
    view::{icon_button, svg_symbol},
};
use crate::icons;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SettingsPage {
    General,
    Appearance,
    Chat,
    Layout,
    Connection,
    ComputerUse,
    Providers,
    Skills,
    Mcp,
    Toolsets,
    Messaging,
    Shortcuts,
    Pet,
}

impl SettingsPage {
    fn in_gateway(self) -> bool {
        matches!(self, Self::Connection | Self::ComputerUse)
    }

    fn title(self) -> &'static str {
        match self {
            Self::General => tr("常规"),
            Self::Appearance => tr("外观"),
            Self::Chat => tr("聊天显示"),
            Self::Layout => tr("窗口与布局"),
            Self::Connection => tr("连接配置"),
            Self::ComputerUse => tr("电脑使用"),
            Self::Providers => tr("模型提供商"),
            Self::Skills => tr("技能"),
            Self::Mcp => "MCP",
            Self::Toolsets => tr("工具集"),
            Self::Messaging => tr("消息平台"),
            Self::Shortcuts => tr("键盘快捷键"),
            Self::Pet => tr("桌面宠物"),
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::General => icons::SETTINGS,
            Self::Appearance => icons::SESSION_PALETTE,
            Self::Chat => icons::DISCUSSION,
            Self::Layout => icons::SIDEBAR_LEFT,
            Self::Connection => icons::WORLD,
            Self::ComputerUse => icons::DESKTOP,
            Self::Providers => icons::MODEL_STAR,
            Self::Skills => icons::ZAP,
            Self::Mcp => icons::SETTINGS,
            Self::Toolsets => icons::LIST_DETAILS,
            Self::Messaging => icons::MAIL,
            Self::Shortcuts => icons::TERMINAL,
            Self::Pet => icons::PET,
        }
    }
}

pub(super) struct SettingsView {
    pub(super) mcp: super::mcp_panel::Panel,
    pub(super) providers: super::provider_panel::Panel,
    pub(super) skills: Option<super::skills_panel::Panel>,
    pub(super) toolsets: Option<super::toolsets_panel::Panel>,
    pub(super) messaging: Option<super::messaging_panel::Panel>,
    pub page: SettingsPage,
    gateway_expanded: bool,
    profile: Option<String>,
    profile_scroll: gpui::ScrollHandle,
    pub connection_error: Option<gpui::SharedString>,
    focus: FocusHandle,
    previous_focus: Option<FocusHandle>,
    sidebar_transparency: Entity<SliderState>,
    _transparency_subscription: Subscription,
    #[cfg(windows)]
    control_transparency: Entity<SliderState>,
    #[cfg(windows)]
    _control_subscription: Subscription,
    #[cfg(windows)]
    pub driver_busy: bool,
    #[cfg(windows)]
    pub display_report: Option<serde_json::Value>,
    #[cfg(windows)]
    pub display_checking: bool,
}

impl SettingsView {
    pub fn new(settings: &crate::settings::Settings, cx: &mut Context<Desktop>) -> Self {
        let sidebar_transparency = cx.new(|_| {
            SliderState::new()
                .max(f32::from(DisplayPreferences::MAX_SIDEBAR_TRANSPARENCY))
                .default_value(f32::from(settings.display.sidebar_transparency()))
        });
        let subscription = cx.subscribe(&sidebar_transparency, |desktop, _, event, cx| {
            if let SliderEvent::Change(value) = event {
                desktop
                    .settings
                    .display
                    .set_sidebar_transparency(value.end() as u8);
                desktop.schedule_save(cx);
                cx.notify();
            }
        });
        #[cfg(windows)]
        let control_transparency = cx.new(|_| {
            SliderState::new()
                .max(f32::from(crate::settings::ControlPanelPreferences::MAX_TRANSPARENCY))
                .default_value(f32::from(settings.control_panel.transparency()))
        });
        #[cfg(windows)]
        let control_subscription = cx.subscribe(&control_transparency, |desktop, _, event, cx| {
            if let SliderEvent::Change(value) = event {
                desktop.set_control_transparency(value.end().round() as u8);
                desktop.schedule_save(cx);
                cx.notify();
            }
        });
        Self {
            page: SettingsPage::General,
            gateway_expanded: false,
            profile: None,
            profile_scroll: Default::default(),
            mcp: Default::default(),
            providers: Default::default(),
            skills: None,
            toolsets: None,
            messaging: None,
            connection_error: None,
            focus: cx.focus_handle(),
            previous_focus: None,
            sidebar_transparency,
            _transparency_subscription: subscription,
            #[cfg(windows)]
            control_transparency,
            #[cfg(windows)]
            _control_subscription: control_subscription,
            #[cfg(windows)]
            driver_busy: false,
            #[cfg(windows)]
            display_report: None,
            #[cfg(windows)]
            display_checking: false,
        }
    }
}

impl Desktop {
    pub(super) fn settings_profile(&self) -> &str {
        self.settings_view.profile.as_deref()
            .filter(|name| self.profiles.entries.iter().any(|p| p.name == *name))
            .unwrap_or_else(|| self.active_profile())
    }

    fn select_settings_profile(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.profiles.entries.iter().position(|p| p.name == name) else { return };
        if self.settings_profile() == name {
            return;
        }
        self.settings_view.profile = Some(name.to_owned());
        self.settings_view.profile_scroll.scroll_to_item(index);
        self.settings_view.focus.focus(window, cx);
        self.refresh_auto_archive(cx);
        cx.notify();
    }

    pub(super) fn settings_profile_tabs(&self, profile_name: &str, locked: bool, cx: &mut Context<Self>) -> Div {
        let row = div().flex_1().min_w_0().flex().items_center().gap_2().text_size(px(12.));
        if self.profiles.entries.len() < 2 {
            let profile = self.profile_label(profile_name);
            return row.font_weight(FontWeight::SEMIBOLD)
                .child(crate::i18n::format_text!("配置档案 · {profile}", "Profile · {profile}"));
        }
        let scroll = self.settings_view.profile_scroll.clone();
        row.child(div().flex_none().text_color(ink(crate::style::MUTED)).child(tr("配置档案")))
            .child(div().id("settings-profiles").flex_1().min_w_0().flex().items_center().gap_1()
                .overflow_x_scroll().track_scroll(&scroll)
                .on_scroll(cx.listener(move |_, event: &gpui::ScrollEvent, _, cx| {
                    let delta = event.delta.pixel_delta(px(32.));
                    if delta.x == px(0.) && delta.y != px(0.) && scroll.max_offset().x > px(0.) {
                        let mut offset = scroll.offset();
                        offset.x = (offset.x + delta.y).clamp(-scroll.max_offset().x, px(0.));
                        scroll.set_offset(offset);
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .children(self.profiles.entries.iter().enumerate().map(|(index, entry)| {
                    let name = entry.name.clone();
                    let selected = name == profile_name;
                    div().id(("settings-profile", index)).flex_none().flex().items_center()
                        .h(px(28.)).px_2().rounded(px(7.)).max_w(px(160.))
                        .text_color(ink(crate::style::MUTED))
                        .when(selected, |item| item.bg(rgb(0xe2e9f7))
                            .text_color(ink(0x24457a)))
                        .when(!selected && !locked, |item| {
                            item.cursor_pointer().hover(|s| s.bg(rgb(0xe9edf5)))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.select_settings_profile(&name, window, cx)
                                }))
                        })
                        .child(div().truncate().child(entry.label.clone()))
                })))
    }

    pub(super) fn toggle_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            self.close_settings(window, cx);
        } else {
            self.open_settings(self.settings_view.page, window, cx);
        }
    }

    pub(super) fn open_settings(
        &mut self,
        page: SettingsPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.media.is_open() || self.theme_saving() {
            return;
        }
        if !self.settings_open {
            if !self.close_files(window, cx) {
                return;
            }
            self.close_review(window, cx);
            self.close_transcript_find(window, cx);
            self.release_turn_rail(window, cx);
            self.settings_view.previous_focus = window.focused(cx);
            self.settings_view.connection_error = None;
            self.settings_view.profile = None;
            self.settings_view.profile_scroll = Default::default();
            self.settings_open = true;
        }
        if page == SettingsPage::Appearance {
            self.refresh_wallpaper_gallery(cx);
        } else {
            self.cancel_theme_edit(cx);
        }
        if page == SettingsPage::Pet {
            self.pet_gallery_opened(cx);
        }
        #[cfg(windows)]
        if page == SettingsPage::ComputerUse && !self.settings_view.driver_busy {
            self.settings_view.display_report = None;
        }
        self.settings_view.page = page;
        if let Some(index) = self.profiles.entries.iter().position(|p| p.name == self.settings_profile()) {
            self.settings_view.profile_scroll.scroll_to_item(index);
        }
        self.refresh_auto_archive(cx);
        if page.in_gateway() {
            self.settings_view.gateway_expanded = true;
        }
        self.settings_view.focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.settings_open || self.theme_saving() {
            return;
        }
        self.cancel_theme_edit(cx);
        self.settings_open = false;
        self.settings_view.profile = None;
        self.settings_view
            .previous_focus
            .take()
            .unwrap_or_else(|| self.workspace_focus.clone())
            .focus(window, cx);
        cx.notify();
    }

    pub(super) fn set_sidebar_open(
        &mut self,
        open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar_open = open;
        self.settings.display.sidebar_open = open;
        self.remeasure_transcript();
        self.reveal_selected_tab();
        self.sync_cron(window, cx);
        self.persist(cx);
        cx.notify();
    }

    pub(super) fn remeasure_transcript(&mut self) {
        let cursor = self.list.logical_scroll_top();
        self.list.reset(self.visible_count);
        if !self.following {
            self.list.scroll_to(cursor);
        }
        self.sync_list();
    }

    pub(super) fn apply_reasoning_visibility(&mut self) {
        let hidden = match self.settings.display.reasoning {
            ReasoningVisibility::Gateway => {
                !self
                    .gateway_reasoning
                    .get(self.active_profile())
                    .copied()
                    .unwrap_or_default()
                    .visible
            }
            ReasoningVisibility::Visible => false,
            ReasoningVisibility::Hidden => true,
        };
        if self.hide_reasoning == hidden {
            return;
        }
        self.hide_reasoning = hidden;
        let cursor = self.list.logical_scroll_top();
        let row = self
            .timeline
            .get(cursor.item_ix)
            .map(|item| item.rows.start);
        self.timeline_raw_count = None;
        self.sync_list();
        if !self.following
            && let Some(row) = row
        {
            if let Some(item_ix) = self.visible_item_for(row) {
                self.list.scroll_to(ListOffset {
                    item_ix,
                    offset_in_item: cursor.offset_in_item,
                });
            } else if !self.timeline.is_empty() {
                let item_ix = self
                    .timeline
                    .partition_point(|item| item.rows.end <= row)
                    .min(self.timeline.len() - 1);
                self.list.scroll_to(ListOffset {
                    item_ix,
                    offset_in_item: px(0.),
                });
            }
            self.sync_turn_rail();
        }
    }

    pub(super) fn settings_overlay(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        if !self.settings_open {
            return None;
        }
        let view = window.viewport_size();
        let page = self.settings_view.page;
        let width = (f32::from(view.width) - 54.).clamp(458., 1090.);
        let height = (f32::from(view.height) - 66.).clamp(318., 880.);
        let nav_width = (width * 0.20).clamp(142., 202.);
        let nav = div()
            .id("settings-navigation")
            .w(px(nav_width))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .bg(rgb(0xf5f7fb))
            .border_r_1()
            .border_color(rgb(0xe8edf4))
            .p_2()
            .children(
                [
                    Some(SettingsPage::General),
                    Some(SettingsPage::Appearance),
                    Some(SettingsPage::Chat),
                    Some(SettingsPage::Layout),
                    Some(SettingsPage::Pet),
                    None,
                    Some(SettingsPage::Connection),
                    Some(SettingsPage::ComputerUse),
                    Some(SettingsPage::Providers),
                    Some(SettingsPage::Skills),
                    Some(SettingsPage::Mcp),
                    Some(SettingsPage::Toolsets),
                    Some(SettingsPage::Messaging),
                    Some(SettingsPage::Shortcuts),
                ]
                .into_iter()
                .enumerate()
                .filter_map(|(index, candidate)| {
                    let child = candidate.is_some_and(SettingsPage::in_gateway);
                    let expanded = self.settings_view.gateway_expanded;
                    if child && !expanded {
                        return None;
                    }
                    let selected = candidate == Some(page) || (candidate.is_none() && page.in_gateway() && !expanded);
                    Some(div()
                        .id(("settings-page", index))
                        .h(px(32.))
                        .flex_none()
                        .w_full()
                        .px_2()
                        .when(child, |row| row.pl(px(26.)))
                        .rounded(px(4.))
                        .flex()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .text_size(px(12.))
                        .text_color(ink(if selected { 0x264371 } else { 0x4d596d }))
                        .when(selected, |row| row.bg(rgb(0xe2e9f8)))
                        .hover(|row| row.bg(rgb(0xe7edf8)))
                        .child(svg_symbol(
                            candidate.map_or(icons::WORLD, SettingsPage::icon),
                            14.,
                            if selected { 0x285684 } else { 0x6c7a8d },
                        ))
                        .child(div().flex_1().child(candidate.map_or(tr("网关连接"), SettingsPage::title)))
                        .when(candidate.is_none(), |row| row.child(svg_symbol(
                            if expanded { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT }, 12., 0x6c7a8d)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if let Some(candidate) = candidate {
                                this.open_settings(candidate, window, cx);
                            } else if !expanded && !page.in_gateway() {
                                this.open_settings(SettingsPage::Connection, window, cx);
                            } else {
                                this.settings_view.gateway_expanded = !expanded;
                                cx.notify();
                            }
                        })))
                }),
            );
        let body = match page {
            SettingsPage::General => self.general_preferences(cx),
            SettingsPage::Appearance => self.appearance_preferences(cx),
            SettingsPage::Chat => self.chat_preferences(cx),
            SettingsPage::Layout => self.layout_preferences(cx),
            SettingsPage::Connection => self.connection_preferences(cx),
            SettingsPage::ComputerUse => self.computer_use_preferences(cx),
            SettingsPage::Providers => self.provider_preferences(cx),
            SettingsPage::Skills => self.skills_preferences(window, cx),
            SettingsPage::Mcp => self.mcp_preferences(cx),
            SettingsPage::Toolsets => self.toolsets_preferences(cx),
            SettingsPage::Messaging => self.messaging_preferences(cx),
            SettingsPage::Shortcuts => shortcuts(),
            SettingsPage::Pet => self.pet_preferences(window, cx),
        };
        let heading = div()
            .h(px(43.))
            .flex_none()
            .w_full()
            .flex()
            .items_center()
            .px_4()
            .gap_2()
            .text_size(px(12.))
            .text_color(ink(0x64748b))
            .child(tr("设置"))
            .child("›")
            .when(page.in_gateway(), |heading| heading.child(tr("网关连接")).child("›"))
            .child(div().flex_1().text_color(ink(0x243247)).child(page.title()))
            .child(
                icon_button("settings-close", icons::TAB_CLOSE, tr("关闭设置")).on_click(
                    cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.close_settings(window, cx);
                    }),
                ),
            );
        Some(
            div()
                .id("settings-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba(if page == SettingsPage::Appearance {
                    0x22334a26
                } else {
                    0x22334a4d
                }))
                .flex()
                .items_center()
                .justify_center()
                .on_click(cx.listener(|this, _, window, cx| this.close_settings(window, cx)))
                .child(
                    div()
                        .id("desktop-settings")
                        .key_context("HermesSettings")
                        .track_focus(&self.settings_view.focus)
                        .w(px(width))
                        .h(px(height))
                        .rounded(px(6.))
                        .shadow_lg()
                        .bg(rgb(0xfdfefe))
                        .border_1()
                        .border_color(rgb(0xe2e9f5))
                        .overflow_hidden()
                        .flex()
                        .on_click(|_, _, app| app.stop_propagation())
                        .child(nav)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(heading)
                                .child(
                                    div()
                                        .id((
                                            "settings-scroll",
                                            (page as usize) * 2
                                                + usize::from(self.theme_editor.is_some()),
                                        ))
                                        .flex_1()
                                        .min_h_0()
                                        .overflow_y_scroll()
                                        .when(page == SettingsPage::Mcp, |area| {
                                            area.track_scroll(self.settings_view.mcp.scroll())
                                        })
                                        .when(page == SettingsPage::Skills, |area| {
                                            area.when_some(self.settings_view.skills.as_ref(), |area, panel| {
                                                area.track_scroll(panel.scroll())
                                            })
                                        })
                                        .when(page == SettingsPage::Toolsets, |area| {
                                            area.when_some(self.settings_view.toolsets.as_ref(), |area, panel| {
                                                area.track_scroll(panel.scroll())
                                            })
                                        })
                                        .when(page == SettingsPage::Messaging, |area| {
                                            area.when_some(self.settings_view.messaging.as_ref(), |area, panel| {
                                                area.track_scroll(panel.scroll())
                                            })
                                        })
                                        .px_4()
                                        .pb_4()
                                        .child(body),
                                ),
                        ),
                ),
        )
    }

    fn general_preferences(&self, cx: &mut Context<Self>) -> Div {
        setting_row(
            tr("界面语言"),
            None,
            segments(
                "interface-language",
                [
                    (Language::System, tr("跟随系统")),
                    (Language::SimplifiedChinese, "简体中文"),
                    (Language::English, "English"),
                ],
                self.settings.display.language,
                |this, language, window, cx| {
                    if this.settings.display.language != language {
                        this.settings.display.language = language;
                        this.apply_language(window, cx);
                    }
                },
                cx,
            ),
        )
    }

    /// Theme motion and its frame rate, shown under the themes in 外观.
    pub(super) fn motion_preferences(&self, cx: &mut Context<Self>) -> Div {
        let display = &self.settings.display;
        div()
            .flex()
            .flex_col()
            .child(setting_row(
                tr("主题动效"),
                Some(tr("动态主题的天气与互动：落雪、花瓣、星空、深海等。")),
                Switch::new("motion-effects")
                    .small()
                    .checked(display.motion_effects)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.settings.display.motion_effects = *checked;
                        this.persist(cx);
                        cx.notify();
                    })),
            ))
            .when(display.motion_effects, |rows| {
                rows.child(setting_row(
                    tr("动效帧率"),
                    Some(tr("越高越流畅，也越耗电；窗口在后台时为 10 帧。")),
                    segments(
                        "motion-frame-rate",
                        [
                            (MotionFrameRate::Fps30, "30"),
                            (MotionFrameRate::Fps60, "60"),
                            (MotionFrameRate::Display, tr("跟随屏幕")),
                        ],
                        display.motion_frame_rate,
                        |this, rate, _, _| this.settings.display.motion_frame_rate = rate,
                        cx,
                    ),
                ))
            })
    }

    fn chat_preferences(&self, cx: &mut Context<Self>) -> Div {
        let display = &self.settings.display;
        div()
            .flex()
            .flex_col()
            .child(setting_row(
                tr("附件上传方式"),
                Some(tr("自动模式优先通过 HTTP 传送大附件。")),
                segments(
                    "attachment-transport",
                    [AttachmentTransport::Auto, AttachmentTransport::Base64].map(|mode| (mode, mode.label())),
                    self.settings.attachment_transport,
                    |this, mode, _, _| this.settings.attachment_transport = mode,
                    cx,
                ),
            ))
            .child(setting_row(
                tr("消息字号"),
                None,
                segments(
                    "message-size",
                    [
                        (13, tr("小")),
                        (14, tr("标准")),
                        (16, tr("大")),
                        (18, tr("特大")),
                    ],
                    display.message_size,
                    |this, value, _, _| {
                        this.settings.display.message_size = value;
                        this.remeasure_transcript();
                    },
                    cx,
                ),
            ))
            .child(setting_row(
                tr("对话时间线"),
                Some(tr("显示会话右侧的轮次定位刻度。")),
                Switch::new("turn-rail-preference")
                    .small()
                    .checked(display.turn_rail)
                    .on_click(cx.listener(|this, checked: &bool, window, cx| {
                        this.settings.display.turn_rail = *checked;
                        if !checked {
                            this.release_turn_rail(window, cx);
                        }
                        this.persist(cx);
                        cx.notify();
                    })),
            ))
            .child(setting_row(
                tr("推理过程"),
                Some(tr("设置本机如何显示会话中的推理记录。")),
                segments(
                    "reasoning-visibility",
                    [
                        (ReasoningVisibility::Gateway, tr("跟随网关")),
                        (ReasoningVisibility::Visible, tr("显示")),
                        (ReasoningVisibility::Hidden, tr("隐藏")),
                    ],
                    display.reasoning,
                    |this, value, _, _| {
                        this.settings.display.reasoning = value;
                        this.apply_reasoning_visibility();
                    },
                    cx,
                ),
            ))
            .children(
                [
                    (true, tr("待处理提醒"), display.alert_prompts),
                    (false, tr("回复完成提醒"), display.alert_replies),
                ]
                .into_iter()
                .map(|(prompt, label, enabled)| {
                    setting_row(
                        label,
                        Some(tr("窗口在后台时发送桌面通知。")),
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .children((prompt && self.selected.is_some()).then(|| {
                                super::view::control("preview-toast", tr("预览通知")).on_click(
                                    cx.listener(|this, _, window, cx| {
                                        if let Some(key) = this.selected.clone() {
                                            this.desktop_alert(
                                                &key,
                                                super::desktop_alerts::Alert::Preview,
                                                window,
                                                cx,
                                            );
                                        }
                                    }),
                                )
                            }))
                            .child(Switch::new(label).small().checked(enabled).on_click(
                                cx.listener(move |this, checked: &bool, _, cx| {
                                    if prompt {
                                        this.settings.display.alert_prompts = *checked
                                    } else {
                                        this.settings.display.alert_replies = *checked
                                    }
                                    this.persist(cx);
                                    cx.notify();
                                }),
                            )),
                    )
                }),
            )
            .child(setting_row(
                tr("启动时恢复上次会话"),
                Some(tr("关闭后，启动时进入一个空白草稿。")),
                Switch::new("restore-session-preference")
                    .small()
                    .checked(display.restore_session)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.settings.display.restore_session = *checked;
                        this.persist(cx);
                        cx.notify();
                    })),
            ))
            .children(self.auto_archive_row(cx))
    }

    fn layout_preferences(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .child(setting_row(
                tr("会话侧栏"),
                None,
                Switch::new("sidebar-preference")
                    .small()
                    .checked(self.sidebar_open)
                    .on_click(cx.listener(|this, checked: &bool, window, cx| {
                        this.set_sidebar_open(*checked, window, cx)
                    })),
            ))
            .children(cfg!(windows).then(|| {
                setting_row(
                    tr("侧栏磨砂"),
                    Some(tr("让窗口后方的画面轻微透出。")),
                    Switch::new("sidebar-glass")
                        .small()
                        .checked(self.settings.display.sidebar_glass)
                        .on_click(cx.listener(|this, checked: &bool, window, cx| {
                            this.settings.display.sidebar_glass = *checked;
                            window.set_background_appearance(
                                this.settings.display.window_background(),
                            );
                            this.persist(cx);
                            cx.notify();
                        })),
                )
            }))
            .children(cfg!(windows).then(|| {
                let enabled = self.settings.display.sidebar_glass;
                setting_row(
                    tr("磨砂透明度"),
                    Some(tr("数值越高，越能看见窗口后方的颜色。")),
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div().w(px(126.)).child(
                                Slider::new(&self.settings_view.sidebar_transparency)
                                    .accessibility_label(tr("磨砂透明度"))
                                    .disabled(!enabled)
                                    .w_full(),
                            ),
                        )
                        .child(
                            div()
                                .w(px(32.))
                                .text_right()
                                .text_size(px(12.))
                                .text_color(ink(if enabled { 0x41608a } else { 0x77859a }))
                                .child(format!(
                                    "{}%",
                                    self.settings.display.sidebar_transparency()
                                )),
                        ),
                )
            }))
            .child(setting_row(
                tr("侧栏宽度"),
                None,
                segments(
                    "sidebar-width",
                    [(210, tr("紧凑")), (237, tr("标准")), (280, tr("宽"))],
                    self.settings.display.sidebar_width,
                    |this, value, _, _| {
                        this.settings.display.sidebar_width = value;
                        this.remeasure_transcript();
                        this.reveal_selected_tab();
                    },
                    cx,
                ),
            ))
    }

    fn connection_preferences(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(setting_row(
                tr("连接状态"),
                None,
                div()
                    .text_size(px(12.))
                    .text_color(ink(0x596980))
                    .child(tr(self.status)),
            ))
            .child(
                div()
                    .w_full()
                    .max_w(px(650.))
                    .child(self.gateway_form(true, cx)),
            )
            .children(self.settings_view.connection_error.as_ref().map(|error| {
                div()
                    .text_size(px(12.))
                    .text_color(ink(0xae413b))
                    .child(error.clone())
            }))
    }

    fn computer_use_preferences(&self, cx: &mut Context<Self>) -> Div {
        let local = self.gateway.as_ref().is_some_and(|gateway| gateway.is_local());
        let access_available = self.device.supported && self.gateway.is_some();
        div().flex().flex_col().gap_3()
            .when(!access_available, |panel| {
                let note = if local {
                    tr("本地模式下，电脑操作由本机的 Hermes 执行。")
                } else {
                    tr("连接支持电脑控制的远程网关后，即可设置访问权限。")
                };
                panel.child(div().py_2().text_sm().child(note))
            })
            .when(access_available, |panel| {
                panel.child(setting_row(
                    tr("允许访问这台电脑"),
                    self.device_dependency_note().or(Some(tr("授权范围包括本机文件、终端、屏幕操作和已启用的本机 MCP 服务。"))),
                    segments("device-access", [(DeviceMode::Off, tr("关闭")), (DeviceMode::Ask, tr("每次询问")), (DeviceMode::Always, tr("总是允许"))],
                        self.device_mode(), |this, mode, _, cx| this.set_device_mode(mode, cx), cx),
                ))
            })
            .children({
                #[cfg(windows)]
                { (access_available && self.device_mode() != DeviceMode::Off).then(||self.work_preferences(cx)) }
                #[cfg(not(windows))]
                { (access_available && self.device_mode() != DeviceMode::Off).then(|| self.unix_work_preferences(cx)).flatten() }
            })
            .when(cfg!(windows) && access_available && self.device_mode() != DeviceMode::Off && self.work_prefs().mode == crate::settings::ScreenMode::Main, |panel| {
                panel.child(setting_row(tr("控制指针"), Some(tr("共享时鼠标停在操作位置。独立模式下，前台操作后会尝试归位，手动移动鼠标可接管。")),
                    segments("device-pointer", [(false,tr("共享系统鼠标")), (true,tr("独立指针"))],
                        self.settings.independent_device_pointer, |this, separate, _, cx| {
                            if this.settings.independent_device_pointer != separate {
                                this.settings.independent_device_pointer = separate;
                                this.persist(cx);
                                this.device_connected(true);
                                cx.notify();
                            }
                        }, cx)))
            })
            .children({
                #[cfg(windows)]
                {
                    let prefs = self.settings.control_panel;
                    vec![
                        self.driver_preferences(cx),
                        setting_row(tr("主屏控制时将聊天窗口缩到右侧"), None,
                            Switch::new("auto-control-panel").small().checked(prefs.enabled)
                                .on_click(cx.listener(|this, enabled: &bool, window, cx| {
                                    this.enable_control_panel(*enabled, window);
                                    this.schedule_save(cx);
                                    cx.notify();
                                }))),
                        setting_row(tr("精简窗口透明度"), None,
                            div().flex().items_center().gap_3()
                                .child(div().w(px(126.)).child(
                                    Slider::new(&self.settings_view.control_transparency)
                                        .accessibility_label(tr("精简窗口透明度"))
                                        .disabled(!prefs.enabled).w_full()))
                                .child(div().w(px(32.)).text_right().text_size(px(12.))
                                    .child(format!("{}%", prefs.transparency())))),
                    ]
                }
                #[cfg(not(windows))]
                {
                    if access_available && self.device_mode()!=DeviceMode::Off && self.device.host.as_ref().is_some_and(|h| h.engine.is_none()) {
                        let busy=self.device.install_status==Some("正在安装…");
                        vec![setting_row("Cua Driver", Some(tr(self.device.install_status.unwrap_or("需要本机 Hermes CLI，或将 cua-driver 加入 PATH。"))),
                            panel_action("install-cua-driver",cx).label(tr("安装驱动")).disabled(busy).on_click(cx.listener(|this,_,_,cx|this.install_cua(cx))))]
                    }else{vec![]}
                }
            })
    }

    #[cfg(not(windows))]
    fn install_cua(&mut self,cx:&mut Context<Self>){
        let Some(bin)=crate::local_gateway::hermes_command() else {
            self.device.install_status=Some("未找到本机 Hermes CLI。");cx.notify();return;
        };
        self.device.install_status=Some("正在安装…");
        let epoch=self.device.epoch;
        let task=self.runtime.spawn(async move{
            tokio::process::Command::new(bin).args(["pm","install","cua-driver"])
                .stdin(std::process::Stdio::null()).output().await.is_ok_and(|r|r.status.success())
        });
        cx.spawn(async move |view,cx|{
            let ok=task.await.unwrap_or(false);
            let _=view.update(cx,|this,cx|{
                if this.device.epoch!=epoch{return}
                if ok { this.device_connected(true); }
                this.device.install_status=Some("未找到可执行的 cua-driver，请检查本机 Hermes 安装。");
                cx.notify();
            });
        }).detach();
        cx.notify()
    }
}

pub(super) fn setting_row(
    title: &'static str,
    description: Option<&'static str>,
    control: impl IntoElement,
) -> Div {
    div()
        .min_h(px(57.))
        .py_2()
        .flex()
        .w_full()
        .items_center()
        .gap_3()
        .border_b_1()
        .border_color(rgb(0xecf0f5))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(ink(0x29374a))
                        .child(title),
                )
                .children(description.map(|text| {
                    div()
                        .text_size(px(11.))
                        .text_color(ink(0x68768b))
                        .child(text)
                })),
        )
        .child(div().flex_none().child(control))
}

pub(super) fn panel_action(id: impl Into<gpui::ElementId>, cx: &gpui::App) -> Button {
    let tint = crate::theme::primary();
    let colors = ButtonCustomVariant::new(cx)
        .color(tint.alpha(0.16).into())
        .foreground(ink(0x24457a).into())
        .hover(tint.alpha(0.22).into())
        .active(tint.alpha(0.30).into());
    Button::new(id).custom(colors).small().flex_none()
        .h(px(30.)).px(px(12.)).rounded(px(8.))
}

pub(super) fn panel_link(id: impl Into<gpui::ElementId>, cx: &gpui::App) -> Button {
    let tint = crate::theme::primary();
    let colors = ButtonCustomVariant::new(cx)
        .foreground(ink(0x485971).into())
        .hover(tint.alpha(0.10).into())
        .active(tint.alpha(0.18).into());
    Button::new(id).custom(colors).small().flex_none()
        .h(px(30.)).px(px(8.)).rounded(px(7.))
}

pub(super) fn panel_progress(label: &'static str) -> Div {
    div().text_size(px(11.)).text_color(ink(0x64748b)).truncate().child(label)
}

pub(super) fn segments<T>(
    id: &'static str,
    options: impl IntoIterator<Item = (T, &'static str)>,
    selected: T,
    change: impl Fn(&mut Desktop, T, &mut Window, &mut Context<Desktop>) + Clone + 'static,
    cx: &mut Context<Desktop>,
) -> AnyElement
where
    T: Copy + Eq + 'static,
{
    div()
        .flex()
        .items_center()
        .gap(px(2.))
        .rounded(px(8.))
        .p(px(3.))
        .bg(rgb(0xe9edf5))
        .children(
            options
                .into_iter()
                .enumerate()
                .map(|(index, (value, label))| {
                    let change = change.clone();
                    div()
                        .id((id, index))
                        .h(px(24.))
                        .min_w(px(34.))
                        .px_2()
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .text_size(px(11.))
                        .text_color(ink(0x485971))
                        .when(value == selected, |part| {
                            part.bg(rgb(0xffffff)).text_color(ink(0x24457a))
                        })
                        .when(value != selected, |part| part.hover(|part| part.bg(rgb(0xf7f9fc))))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            change(this, value, window, cx);
                            this.persist(cx);
                            cx.notify();
                        }))
                        .child(label)
                }),
        )
        .into_any_element()
}

fn shortcuts() -> Div {
    let mac = cfg!(target_os = "macos");
    div().flex().flex_col().children(
        [
            (
                tr("快速打开"),
                if mac {
                    tr("⌘K 或 ⌘P")
                } else {
                    tr("Ctrl+K 或 Ctrl+P")
                },
            ),
            (tr("新建会话"), if mac { "⌘N" } else { "Ctrl+N" }),
            (tr("前后切换标签"), "Ctrl+Tab / Ctrl+Shift+Tab"),
            (tr("关闭标签"), if mac { "⌘W" } else { "Ctrl+W" }),
            (
                tr("重新打开已关闭的标签"),
                if mac { "⌘⇧T" } else { "Ctrl+Shift+T" },
            ),
            (tr("会话内查找"), if mac { "⌘F" } else { "Ctrl+F" }),
            (tr("定位会话轮次"), "Alt+T"),
            (tr("工作区文件"), "Ctrl+Shift+E"),
            (tr("审查 Git 变更"), if mac { "⌘G" } else { "Ctrl+G" }),
            (tr("打开设置"), if mac { "⌘," } else { "Ctrl+," }),
        ]
        .into_iter()
        .map(|(label, key)| {
            setting_row(
                label,
                None,
                div()
                    .font_family(crate::theme::code_family())
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(11.))
                    .text_color(ink(0x54657e))
                    .child(key),
            )
        }),
    )
}
