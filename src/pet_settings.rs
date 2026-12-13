//! Desktop pet settings and collections.

#[path = "pet_settings/household.rs"]
mod household;

use crate::i18n::text as tr;

use gpui::{AnimationExt as _, AnyElement, Context, Div, IntoElement, SharedString, Stateful, div, prelude::*, px};
use gpui_component::{Disableable, Sizable, WindowExt, button::ButtonVariants, slider::Slider, switch::Switch};
use serde_json::json;

use crate::{
    i18n::{format_text, is_english},
    pet_life::{BrainPrefs, GlancePace, PERSONALITIES},
    settings::PetPlacement,
    theme::{ink, rgb},
};

use super::{
    Desktop,
    pet_controller::PetCall,
    pet_generate::chip,
    pet_view::PetAction,
    settings_view::segments,
    view::{control, primary},
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum PetTab {
    #[default]
    Companion,
    Moves,
    Habits,
    Games,
    Life,
    Brain,
    Pets,
}

const CARD_LINE: u32 = 0xe8edf4;
const MUTED: u32 = 0x68768b;
const TITLE: u32 = 0x29374a;

/// A titled group of settings rows.
/// A small filled button for list rows (indexed ids).
fn primary_small(id: impl Into<gpui::ElementId>, label: &'static str) -> Stateful<Div> {
    control(id, label).h(px(26.)).px_3().bg(crate::theme::primary()).text_color(ink(0xffffff))
}

fn card(title: &'static str, note: Option<SharedString>) -> Div {
    div()
        .mt_3()
        .rounded(px(12.))
        .border_1()
        .border_color(rgb(CARD_LINE))
        .bg(rgb(0xffffff))
        .px_4()
        .py_1()
        .flex()
        .flex_col()
        .child(
            div()
                .pt_3()
                .pb_1()
                .flex()
                .items_baseline()
                .gap_2()
                .child(div().text_size(px(12.5)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(ink(TITLE)).child(title))
                .children(note.map(|note| div().text_size(px(11.)).text_color(ink(MUTED)).child(note))),
        )
}

/// One row inside a card: title, optional description, control on the right.
fn row(title: &'static str, description: Option<&'static str>, control: impl IntoElement, divider: bool) -> Div {
    row_with(title, description.map(SharedString::from), control, divider)
}

/// A row whose description is worked out at run time.
fn row_with(title: &'static str, description: Option<SharedString>, control: impl IntoElement, divider: bool) -> Div {
    div()
        .min_h(px(52.))
        .py_2()
        .flex()
        .items_center()
        .gap_3()
        .when(divider, |row| row.border_t_1().border_color(rgb(0xf0f3f8)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(div().text_size(px(13.)).text_color(ink(TITLE)).child(title))
                .children(description.map(|text| div().text_size(px(11.)).text_color(ink(MUTED)).child(text))),
        )
        .child(div().flex_none().child(control))
}

/// A small labelled bar for the hero card.
fn stat(label: &'static str, value: f32, shown: String, color: u32) -> Div {
    div()
        .flex_1()
        .min_w(px(110.))
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .flex()
                .justify_between()
                .text_size(px(11.))
                .text_color(ink(MUTED))
                .child(label)
                .child(div().text_color(ink(TITLE)).child(shown)),
        )
        .child(
            div().h(px(6.)).rounded_full().bg(gpui::rgb(0xedf0f5)).child(
                div().h_full().w(gpui::relative(value.clamp(0.03, 1.))).rounded_full().bg(gpui::rgb(color)),
            ),
        )
}

fn pill(text: impl Into<SharedString>, fg: u32, bg: u32) -> Div {
    div()
        .flex_none()
        .px_2()
        .py(px(1.))
        .rounded_full()
        .text_size(px(11.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(gpui::rgb(fg))
        .bg(gpui::rgb(bg))
        .child(text.into())
}

fn minutes_ago(at: std::time::Instant) -> SharedString {
    let minutes = at.elapsed().as_secs() / 60;
    if minutes == 0 {
        tr("刚刚").into()
    } else {
        format_text!("{minutes} 分钟前", "{minutes} min ago").into()
    }
}

impl Desktop {
    fn confirm_pet_redraw(&self, name: &str, label: &str, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let title = format_text!("要为当前造型重画「{label}」吗？", "Redraw “{label}” for the current look?");
        let view = cx.weak_entity();
        let name = name.to_owned();
        let look = self.pet_look();
        let slug = self.pet_slug();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let (view, name, look, slug) = (view.clone(), name.clone(), look.clone(), slug.clone());
            dialog
                .confirm()
                .title(title.clone())
                .cancel_text(tr("取消"))
                .ok_text(tr("重画"))
                .on_ok(move |_, _, cx| {
                    let _ = view.update(cx, |this, cx| {
                        if this.pet_slug() == slug && this.pet_look() == look && !this.pet_move_pending(&name) {
                            this.pet_redraw_now(&name, cx);
                            this.pet_repaint(cx);
                            cx.notify();
                        }
                    });
                    true
                })
        });
    }

    pub(super) fn pet_preferences(&self, window: &mut gpui::Window, cx: &mut Context<Self>) -> Div {
        let mut page = div().flex().flex_col().pb_4().child(self.pet_hero(cx));
        page = page.children(self.pet_adopt_offer(cx));
        if let Some(error) = &self.pet.error {
            page = page.child(
                div()
                    .mt_3()
                    .px_3()
                    .py_2()
                    .rounded(px(8.))
                    .bg(rgb(0xfff1ee))
                    .text_size(px(12.))
                    .text_color(ink(0xb42318))
                    .child(error.clone()),
            );
        }
        let tab = self.pet.gallery.tab;
        let installed = self.pet.gallery.pets.iter().filter(|entry| entry.installed).count();
        let tabs = div()
            .flex_wrap()
            .mt_4()
            .flex()
            .gap_1()
            .p(px(3.))
            .rounded(px(10.))
            .bg(rgb(0xf1f4f9))
            .children(
                [
                    (PetTab::Companion, tr("陪伴"), None),
                    (PetTab::Moves, tr("动作库"), None),
                    (PetTab::Games, tr("小游戏"), None),
                    (PetTab::Life, tr("生活"), None),
                    (PetTab::Brain, tr("大脑"), None),
                    (PetTab::Pets, tr("换宠物"), (installed > 0).then_some(installed)),
                ]
                .into_iter()
                .map(|(which, label, count)| {
                    let selected = which == tab || (which == PetTab::Moves && tab == PetTab::Habits);
                    div()
                        .id(("pet-settings-tab", which as usize))
                        .min_w(px(82.))
                        .flex_1()
                        .h(px(30.))
                        .rounded(px(8.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap_1()
                        .text_size(px(12.5))
                        .cursor_pointer()
                        .when(selected, |tab| tab.bg(rgb(0xffffff)).shadow_sm().text_color(ink(TITLE)).font_weight(gpui::FontWeight::SEMIBOLD))
                        .when(!selected, |tab| tab.text_color(ink(MUTED)).hover(|style| style.text_color(ink(TITLE))))
                        .child(label)
                        .children(count.map(|count| div().text_size(px(10.5)).text_color(ink(0x94a3b8)).child(count.to_string())))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.pet.gallery.tab = which;
                            this.pet.gallery.collection_page = 0;
                            if which == PetTab::Brain {
                                this.pet_load_brain_models(false, cx);
                            }
                            cx.notify();
                        }))
                }),
            );
        page = page.child(tabs);
        match tab {
            PetTab::Companion => page.children(self.pet_companion_tab(window, cx)),
            PetTab::Moves | PetTab::Habits => page
                .child(div().mt_3().flex().child(segments(
                    "pet-move-view",
                    [(PetTab::Moves, tr("主宠动作")), (PetTab::Habits, tr("动作习惯"))],
                    tab,
                    |this, view, _, cx| {
                        this.pet.gallery.tab = view;
                        this.pet.gallery.collection_page = 0;
                        cx.notify();
                    },
                    cx,
                )))
                .children(self.pet_moves_tab(cx)),
            PetTab::Games => page.child(self.pet_games_card(cx)),
            PetTab::Life => page.children(self.pet_life_tab(cx)),
            PetTab::Brain => page.children(self.pet_brain_tab(cx)),
            PetTab::Pets => page.child(self.pet_gallery_grid(cx)),
        }
    }

    /// Who the pet is and how it's doing, with the main things to do.
    fn pet_hero(&self, cx: &mut Context<Self>) -> Div {
        let generating = self.pet.generate.busy();
        let enabled = self.pet.meta.enabled;
        let soul = self.settings.display.pet.souls.get(&self.pet_slug());
        let persona = soul.and_then(|soul| soul.persona.as_ref());
        let name: SharedString = match (enabled, persona) {
            (false, _) => tr("还没有启用宠物").into(),
            (true, Some(persona)) => persona.name.clone().into(),
            (true, None) => self.pet.meta.name().to_owned().into(),
        };
        let preview = super::pet_view::sprite_preview(&self.pet, 76.).unwrap_or_else(|| {
            div()
                .size(px(76.))
                .flex()
                .items_center()
                .justify_center()
                .child(super::view::svg_symbol(crate::icons::PET, 40., 0xc0cad8))
        });
        let mut identity = div().flex().items_center().gap_2().child(
            div()
                .text_size(px(18.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(ink(0x1f2a3a))
                .child(name),
        );
        let mut details = div().flex_1().min_w_0().flex().flex_col().gap_2();
        match (soul, persona) {
            (Some(soul), Some(persona)) if enabled => {
                let vitals = &soul.vitals;
                let (zh, en) = crate::pet_life::level_name(vitals.level());
                identity = identity.child(pill(
                    format!("♥ Lv{} {}", vitals.level(), if is_english() { en } else { zh }),
                    0xc2410c,
                    0xffedd5,
                ));
                if self.pet.care.asleep {
                    identity = identity.child(pill(tr("睡着了 Zz"), 0x4f6aa3, 0xe7edf8));
                }
                let personality = PERSONALITIES
                    .iter()
                    .find(|(id, ..)| *id == persona.personality)
                    .map(|(_, zh, en, _)| if is_english() { *en } else { *zh })
                    .map_or_else(|| persona.personality.clone(), str::to_owned);
                let mut traits = vec![personality];
                if !persona.call_user.is_empty() {
                    traits.push(format_text!("叫你「{}」", "calls you “{}”", persona.call_user));
                }
                if !persona.catchphrase.is_empty() {
                    traits.push(format_text!("口头禅「{}」", "says “{}”", persona.catchphrase));
                }
                details = details
                    .child(identity)
                    .child(div().text_size(px(12.)).text_color(ink(MUTED)).child(traits.join(" · ")))
                    .child(
                        div()
                            .mt_1()
                            .flex()
                            .flex_wrap()
                            .gap_x_4()
                            .gap_y_2()
                            .child(stat(tr("饱腹"), vitals.fullness / 100., format!("{:.0}", vitals.fullness), 0xf6a54a))
                            .child(stat(tr("心情"), vitals.mood / 100., format!("{:.0}", vitals.mood), 0xf07aa0))
                            .child(stat(tr("精力"), vitals.energy / 100., format!("{:.0}", vitals.energy), 0x6cc3a8))
                            .child(stat(
                                tr("好感"),
                                vitals.level_progress(),
                                match vitals.next_level_at() {
                                    Some(next) => format!("{:.0}/{next:.0}", vitals.affection.floor()),
                                    None => format!("{:.0}", vitals.affection),
                                },
                                0xe2725b,
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .text_size(px(11.5))
                            .text_color(ink(MUTED))
                            .child(
                                div().flex().items_center().gap_2().children(
                                    crate::pet_life::TREATS
                                        .into_iter()
                                        .filter(|treat| vitals.stash(*treat) > 0 || *treat == crate::pet_life::Treat::Fish)
                                        .map(|treat| format!("{} {}", treat.emoji(), vitals.stash(treat))),
                                ),
                            )
                            .child(format_text!("学会 {} 个新动作", "{} learned moves", soul.learned.iter().map(|action| &action.name).collect::<std::collections::HashSet<_>>().len()))
                            .child(div().text_color(ink(0x94a3b8)).child(tr("完成任务、陪它玩会掉落零食"))),
                    );
            }
            _ => {
                details = details.child(identity).child(div().text_size(px(12.)).text_color(ink(MUTED)).child(if enabled {
                    tr("可以为它取名、选择性格。")
                } else {
                    tr("在「换宠物」里选一只，或者生成一只新的。")
                }));
            }
        }
        let has_brain = self.settings.display.pet.brain.enabled && self.pet_brain_key().is_some();
        let actions = div()
            .mt_1()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .when(enabled && has_brain, |bar| {
                bar.child(primary("pet-hero-chat", tr("和它聊天"), true).on_click(cx.listener(|this, _, window, cx| {
                    this.pet_open_brain(window, cx);
                })))
            })
            .when(enabled, |bar| {
                bar.child(
                    control("pet-hero-persona", if persona.is_some() { tr("编辑设定") } else { tr("给它设定") })
                        .border_1()
                        .border_color(rgb(0xdde3ec))
                        .on_click(cx.listener(|this, _, window, cx| this.pet_open_persona(false, window, cx))),
                )
            })
            .child(
                control("pet-generate-open", tr("生成新宠物"))
                    .border_1()
                    .border_color(rgb(0xdde3ec))
                    .when(generating && !self.pet.generate.open, |button| button.opacity(0.5))
                    .on_click(cx.listener(|this, _, window, cx| this.pet_open_generator(window, cx))),
            )
            .child(div().flex_1())
            .children((enabled && self.pet.gallery.tab == PetTab::Pets).then(|| {
                control("pet-disable", tr("停用网关宠物"))
                    .tooltip(|window, cx| {
                        gpui_component::tooltip::Tooltip::new(tr("清除本机选择并停用网关宠物，保留宠物和养成记录。")).build(window, cx)
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.pet.gallery.busy = Some(String::new());
                        this.pet_call("pet.disable", json!({}), PetCall::Disable);
                        cx.notify();
                    }))
            }))
            .child(control("pet-gallery-refresh", tr("刷新")).on_click(cx.listener(|this, _, _, cx| this.pet_gallery_reload(cx))));
        div()
            .mt_3()
            .p_4()
            .rounded(px(14.))
            .border_1()
            .border_color(rgb(CARD_LINE))
            .bg(gpui::linear_gradient(
                160.,
                gpui::linear_color_stop(rgb(0xffffff), 0.),
                gpui::linear_color_stop(rgb(0xf6f8fc), 1.),
            ))
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_4()
                    .child(
                        div()
                            .flex_none()
                            .size(px(88.))
                            .rounded(px(44.))
                            .bg(rgb(0xf1f4fa))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(preview),
                    )
                    .child(details),
            )
            .child(actions)
    }

    /// How the pet lives on screen.
    fn pet_companion_tab(&self, window: &mut gpui::Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let prefs = &self.settings.display.pet;
        let mut cards = Vec::new();
        let mut look = card(tr("显示"), None)
            .child(row(
                tr("在本机显示宠物"),
                Some(tr("关闭后暂停本机活动，保留当前宠物。")),
                Switch::new("pet-show")
                    .small()
                    .checked(prefs.show)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| this.pet_set_shown(*checked, cx))),
                false,
            ))
            .child(row(
                tr("宠物位置"),
                Some(tr("放到桌面上时，它在所有窗口之上，点它可以跳回对应会话。")),
                segments(
                    "pet-placement",
                    [(PetPlacement::Window, tr("窗口内")), (PetPlacement::Desktop, tr("桌面上"))],
                    prefs.placement,
                    |this, placement, window, cx| this.pet_dispatch(PetAction::Placement(placement), window, cx),
                    cx,
                ),
                true,
            ));
        if let Some(slider) = self.pet_scale_slider() {
            let scale = self.pet.meta.scale.clamp(crate::pet::MIN_SCALE, crate::pet::MAX_SCALE);
            if (slider.read(cx).value().end() - scale).abs() > f32::EPSILON {
                slider.update(cx, |state, cx| state.set_value(scale, window, cx));
            }
            let step = |id, symbol: &'static str, delta, limit| {
                gpui_component::button::Button::new(id)
                    .ghost()
                    .small()
                    .w(px(26.))
                    .h(px(26.))
                    .p_0()
                    .disabled(scale == limit)
                    .child(symbol)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.pet_resize_to(this.pet.meta.scale + delta, cx);
                    }))
            };
            look = look.child(row(
                tr("宠物大小"),
                Some(tr("也可以按住 Ctrl 在宠物上滚动滚轮调整。")),
                div()
                    .w(px(240.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().child(Slider::new(&slider)))
                    .child(
                        div().flex().items_center().rounded(px(6.)).border_1().border_color(rgb(CARD_LINE))
                            .child(step("pet-scale-minus", "−", -0.01, crate::pet::MIN_SCALE))
                            .child(div().w(px(38.)).text_center().text_size(px(12.)).child(format!("{:.0}%", scale * 100.)))
                            .child(step("pet-scale-plus", "+", 0.01, crate::pet::MAX_SCALE)),
                    ),
                true,
            ));
        }
        let hd_note: SharedString = match self.pet_sharp_status() {
            super::pet_sharpen::Status::Off => tr("用本机的小模型把宠物重画得更清楚。喜欢原来像素风的可以关掉。").into(),
            super::pet_sharpen::Status::Working(Some(done)) => {
                format_text!("正在高清化 {}%，期间先显示原图……", "Sharpening {}% — the original shows meanwhile…", (done * 100.).round() as u32).into()
            }
            super::pet_sharpen::Status::Working(None) => tr("正在高清化，期间先显示原图……").into(),
            super::pet_sharpen::Status::Showing => tr("✓ 现在显示的是高清版。每只宠物只处理一次，之后直接用本机缓存。").into(),
            super::pet_sharpen::Status::Failed(error) => format!("{}{error}", tr("这只宠物没能高清化：")).into(),
            super::pet_sharpen::Status::Waiting => tr("用本机的小模型把宠物重画得更清楚，每只宠物只处理一次。喜欢原来像素风的可以关掉。").into(),
        };
        look = look.child(row_with(
            tr("高清显示"),
            Some(hd_note),
            Switch::new("pet-hd").small().checked(prefs.hd).on_click(cx.listener(|this, checked: &bool, window, cx| {
                this.settings.display.pet.hd = *checked;
                if !*checked { this.pet.hd.cancel(); }
                this.persist(cx);
                this.pet_decode(window, cx);
                cx.notify();
            })),
            true,
        ));
        cards.push(look.into_any_element());
        cards.push(
            card(tr("行为"), None)
                .child(row(
                    tr("自由活动"),
                    Some(tr("空闲时自己找事做：散步、跳上窗口、爬墙、偷看……关掉就乖乖待在原地。")),
                    Switch::new("pet-roam").small().checked(prefs.roam).on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.settings.display.pet.roam = *checked;
                        this.persist(cx);
                        cx.notify();
                    })),
                    false,
                ))
                .child(row(
                    tr("气泡提醒"),
                    Some(tr("会话等你确认、出错或完成时冒泡；它想说话时也会冒泡。")),
                    Switch::new("pet-bubbles").small().checked(prefs.bubbles).on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.settings.display.pet.bubbles = *checked;
                        if !checked {
                            this.pet.bubble = None;
                        }
                        this.persist(cx);
                        cx.notify();
                    })),
                    true,
                ))
                .child(
                    div()
                        .py_2()
                        .border_t_1()
                        .border_color(rgb(0xf0f3f8))
                        .text_size(px(11.))
                        .line_height(px(17.))
                        .text_color(ink(MUTED))
                        .child(tr("互动：在它头上来回蹭是摸头，单击戳一下，拖起来能甩出去，把文件拖给它就会“吃掉”，悬停后点小鱼喂食，双击快速提问，右键打开菜单。")),
                )
                .into_any_element(),
        );
        let play = &prefs.play;
        // Compact switches: the name says enough; the detail is a hover tip,
        // ▶ shows the game right away.
        let item = |id: &'static str,
                    title: &'static str,
                    tip: &'static str,
                    checked: bool,
                    set: fn(&mut crate::pet_life::PlayPrefs, bool),
                    kind: super::pet_desktop::Play,
                    mischief: bool|
         -> Stateful<Div> {
            div()
                .id(id)
                .flex_1()
                .min_w(px(190.))
                .h(px(42.))
                .pl_3()
                .pr_2()
                .rounded(px(10.))
                .border_1()
                .border_color(rgb(if checked { 0xd7e3f7 } else { CARD_LINE }))
                .bg(rgb(if checked { 0xf7faff } else { 0xffffff }))
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .id((id, 2usize))
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(div().min_w_0().truncate().text_size(px(12.5)).text_color(ink(TITLE)).child(title))
                        .when(mischief, |label| label.child(pill(tr("调皮"), 0xc2410c, 0xffedd5)))
                        .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip).build(window, cx)),
                )
                .child(
                    div()
                        .id((id, 1usize))
                        .size(px(24.))
                        .flex_none()
                        .rounded_full()
                        .bg(rgb(0xeef3ff))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(10.))
                        .text_color(ink(0x2563eb))
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(0xdbe6ff)))
                        .child("▶")
                        .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new(tr("试试")).build(window, cx))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.pet_preview_play(kind, cx);
                            cx.notify();
                        })),
                )
                .child(Switch::new(id).small().checked(checked).on_click(cx.listener(move |this, checked: &bool, _, cx| {
                    set(&mut this.settings.display.pet.play, *checked);
                    this.persist(cx);
                    cx.notify();
                })))
        };
        use super::pet_desktop::Play;
        cards.push(
            card(tr("桌面互动开关"), Some(tr("放到桌面上时生效").into()))
                .child(
                    div()
                        .py_3()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(item("pet-play-windows", tr("站上窗口"), tr("跳到窗口顶上，跟着窗口走；窗口关了会掉下来。"), play.windows, |p, on| p.windows = on, Play::Windows, false))
                        .child(item("pet-play-climb", tr("爬墙"), tr("爬窗口侧面、挂在屏幕顶上晃。"), play.climb, |p, on| p.climb = on, Play::Climb, false))
                        .child(item("pet-play-peek", tr("偷看"), tr("躲到前面的窗口后面，探出半个身子。"), play.peek, |p, on| p.peek = on, Play::Peek, false))
                        .child(item("pet-play-taskbar", tr("任务栏探头"), tr("站在任务栏上时缩到任务栏后面，探出头看你。"), play.taskbar, |p, on| p.taskbar = on, Play::Taskbar, false))
                        .child(item("pet-play-chase", tr("找鼠标"), tr("光标停住时走过去打招呼，你回来时挥手。"), play.chase, |p, on| p.chase = on, Play::Chase, false))
                        .child(item("pet-play-typing", tr("陪你打字"), tr("你打字时它也敲小键盘。"), play.typing, |p, on| p.typing = on, Play::Typing, false))
                        .child(item("pet-play-music", tr("听歌跳舞"), tr("放音乐时跟着摇摆，冒泡显示歌名。"), play.music, |p, on| p.music = on, Play::Music, false))
                        .child(item("pet-play-quiet", tr("全屏时隐身"), tr("看视频、玩游戏、演示时自动躲起来。"), play.quiet, |p, on| p.quiet = on, Play::Quiet, false))
                        .child(item("pet-play-system", tr("电脑状态"), tr("电量低、CPU 满载时它会有反应。"), play.system, |p, on| p.system = on, Play::System, false))
                        .child(item("pet-play-push", tr("推窗口"), tr("偶尔把小窗口推开一点点。"), play.push, |p, on| p.push = on, Play::Push, true))
                        .child(item("pet-play-prank", tr("偷鼠标"), tr("光标闲着时偶尔抓走一小段。"), play.prank, |p, on| p.prank = on, Play::Prank, true)),
                )
                .into_any_element(),
        );
        let focusing = self.pet.fun.pomodoro.is_some();
        cards.push(
            card(tr("番茄钟"), Some(tr("专注结束时提醒你休息").into()))
                .child(row(
                    tr("专注时长"),
                    None,
                    segments(
                        "pet-focus-minutes",
                        [(15u32, tr("15 分钟")), (25, tr("25 分钟")), (45, tr("45 分钟")), (60, tr("1 小时"))],
                        play.focus_minutes,
                        |this, minutes, _, cx| {
                            this.settings.display.pet.play.focus_minutes = minutes;
                            this.persist(cx);
                            cx.notify();
                        },
                        cx,
                    ),
                    false,
                ))
                .child(row(
                    tr("休息时长"),
                    None,
                    segments(
                        "pet-break-minutes",
                        [(5u32, tr("5 分钟")), (10, tr("10 分钟")), (15, tr("15 分钟"))],
                        play.break_minutes,
                        |this, minutes, _, cx| {
                            this.settings.display.pet.play.break_minutes = minutes;
                            this.persist(cx);
                            cx.notify();
                        },
                        cx,
                    ),
                    true,
                ))
                .child(
                    div().pb_3().flex().child(
                        primary("pet-focus-toggle", if focusing { tr("停止") } else { tr("开始专注") }, true)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.pet_toggle_pomodoro();
                                this.pet_repaint(cx);
                                cx.notify();
                            })),
                    ),
                )
                .into_any_element(),
        );
        cards
    }

    fn pet_moves_tab(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut cards = Vec::new();
        let soul = self.settings.display.pet.souls.get(&self.pet_slug());
        if self.pet.gallery.tab == PetTab::Habits {
            let learned = soul.map(|s| s.learned.as_slice()).unwrap_or_default();
            return vec![self.pet_habits_card(learned, cx).into_any_element()];
        }
        // One chip per move, whichever looks it has been drawn for.
        let mut learned = soul.map(|soul| soul.learned.clone()).unwrap_or_default();
        let mut seen = std::collections::HashSet::new();
        learned.retain(|action| seen.insert(action.name.clone()));
        let mut moves = card(
            tr("主宠动作"),
            Some(if learned.is_empty() { tr("它会在好感升级时自己学新动作").into() } else { tr("点击表演，Shift + 点击预览动作帧，右键重画").into() }),
        );
        let mut solo_moves = Vec::new();
        let mut partner_poses = Vec::new();
        for (index, (key, zh, en)) in [
            ("wave", "招手", "Wave"),
            ("jump", "开心", "Happy"),
            ("think", "思考", "Think"),
            ("sad", "沮丧", "Sad"),
        ]
        .into_iter()
        .enumerate()
        {
            let chips = if self.pet_action_needs_companion(key) { &mut partner_poses } else { &mut solo_moves };
            let Some(target)=self.manual_target(key) else {
                chips.push(companion_required_chip(("pet-builtin-move",index),if is_english(){en}else{zh}).into_any_element());
                continue;
            };
            chips.push(
                chip(("pet-builtin-move", index), if is_english() { en } else { zh }, false)
                    .on_click(target.listener(cx, move |this, _, _, cx| {
                        this.pet_perform(key, if is_english() { en } else { zh }, cx);
                        cx.notify();
                    })).into_any_element(),
            );
        }
        let mut waiting = false;
        for (index, action) in learned.iter().enumerate() {
            let (name, label) = (action.name.clone(), action.label.clone());
            let chips = if self.pet_action_needs_companion(&name) { &mut partner_poses } else { &mut solo_moves };
            let ready = self.pet.move_rows.contains_key(&name);
            let Some(target)=self.manual_target(&name) else {
                chips.push(companion_required_chip(("pet-move",index),label).into_any_element());
                continue;
            };
            let chip = if self.pet_move_pending(&name) {
                pending_chip(("pet-move", index), label).into_any_element()
            } else if ready {
                let redo = name.clone();
                let redo_label = label.clone();
                chip(("pet-move", index), format!("✨ {label}"), true)
                    .on_click(target.listener(cx, move |this, event: &gpui::ClickEvent, window, cx| {
                        if event.modifiers().shift {
                            this.pet_preview_frames(&name, cx);
                        } else {
                            this.pet_show_performance(&name, &label, window, cx);
                        }
                        cx.notify();
                    }))
                    .on_mouse_down(gpui::MouseButton::Right, cx.listener(move |this, _, window, cx| {
                        this.confirm_pet_redraw(&redo, &redo_label, window, cx);
                    }))
                    .into_any_element()
            } else if self.pet_teach_gave_up(&name) {
                failed_chip(("pet-move", index), label.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.pet_teach_retry(&name, cx);
                        this.pet_repaint(cx);
                        cx.notify();
                    }))
                    .into_any_element()
            } else {
                // Not drawn for this look and not queued.
                waiting |= !self.pet_action_needs_companion(&name);
                waiting_chip(("pet-move", index), label).cursor_pointer()
                    .on_click(target.listener(cx, move |this, _, _, cx| this.pet_request_missing_pose(&name, cx))).into_any_element()
            };
            chips.push(chip);
        }
        moves = moves.child(div().py_3().flex().flex_wrap().gap_2().children(solo_moves));
        // Said once under the chips, not as a hover tip that pops over the page.
        if waiting {
            moves = moves.child(div().pb_2().text_size(px(11.)).text_color(ink(MUTED)).child(tr("灰色的动作这套造型还没画；打开「自我进化」后会自动补画")));
        }
        let mut solo_routines = Vec::new();
        let mut partner_routines = Vec::new();
        for (index, (id, label)) in self.pet_routine_labels().into_iter().enumerate() {
            if seen.contains(&id) {
                continue;
            }
            let key = ("pet-routine", index);
            let buttons = if self.pet_action_needs_companion(&id) { &mut partner_routines } else { &mut solo_routines };
            let button = match self.manual_target(&id) {
                None => companion_required_chip(key, label),
                Some(target) if self.pet_learning_routine(&id, target.member()) => pending_chip(key, label),
                Some(target) => chip(key, label.clone(), true).on_click(target.listener(cx, move |this, _, window, cx| {
                    this.pet_show_performance(&id, &label, window, cx);
                })),
            };
            buttons.push(button.into_any_element());
        }
        if !solo_routines.is_empty() {
            moves = moves.child(div().text_size(px(12.)).text_color(ink(MUTED)).child(tr("连续表演")))
                .child(div().py_2().flex().flex_wrap().gap_2().children(solo_routines));
        }
        let teachable: Vec<_> = crate::pet_life::POSES
            .iter()
            .filter(|(name, ..)| !learned.iter().any(|action| action.name == *name))
            .collect();
        let has_brain = self.settings.display.pet.brain.enabled && self.pet_brain_key().is_some();
        if !teachable.is_empty() && has_brain {
            let mut teach = Vec::new();
            for (index, (name, zh, en, _, _)) in teachable.into_iter().enumerate() {
                let name = *name;
                let label = if is_english() { *en } else { *zh };
                let chip = if self.pet_teach_gave_up(name) {
                    failed_chip(("pet-teach", index), label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.pet_teach_retry(name, cx);
                            this.pet_repaint(cx);
                            cx.notify();
                        }))
                        .into_any_element()
                } else if self.pet_move_pending(name) {
                    pending_chip(("pet-teach", index), label).into_any_element()
                } else {
                    chip(("pet-teach", index), format!("+ {label}"), false)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.pet_teach_now_or_later(name, cx);
                            this.pet_repaint(cx);
                            cx.notify();
                        }))
                        .into_any_element()
                };
                if self.pet_action_needs_companion(name) { partner_poses.push(chip); } else { teach.push(chip); }
            }
            if !teach.is_empty() {
                moves = moves
                .child(
                    div()
                        .pt_2()
                        .pb_2()
                        .border_t_1()
                        .border_color(rgb(0xf0f3f8))
                        .text_size(px(11.5))
                        .text_color(ink(MUTED))
                        .child(tr("教它新姿势")),
                )
                .child(div().pb_3().flex().flex_wrap().gap_2().children(teach));
            }
        }
        cards.push(moves.into_any_element());
        if let Some(family) = self.pet_household_card(partner_routines, partner_poses, cx) {
            cards.push(family);
        }
        cards
    }

    fn pet_life_tab(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut cards = Vec::new();
        let soul = self.settings.display.pet.souls.get(&self.pet_slug());
        if let Some(wardrobe) = self.pet_wardrobe_card(cx) {
            cards.push(wardrobe.into_any_element());
        }
        let diary: Vec<_> = soul.map(|soul| soul.diary.iter().rev().take(5).cloned().collect()).unwrap_or_default();
        let mut diary_card = card(tr("日记"), Some(tr("每晚它会写一篇，保存在这台电脑上").into()));
        if diary.is_empty() {
            diary_card = diary_card.child(div().pb_3().text_size(px(11.5)).text_color(ink(MUTED)).child(tr("还没有日记，今晚 9 点后它会写第一篇。")));
        } else {
            for entry in diary {
                diary_card = diary_card.child(
                    div()
                        .py_2()
                        .border_t_1()
                        .border_color(rgb(0xf0f3f8))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().text_size(px(11.)).text_color(ink(0x94a3b8)).child(entry.date))
                        .child(div().text_size(px(12.5)).line_height(px(19.)).text_color(ink(TITLE)).child(entry.text)),
                );
            }
        }
        cards.push(diary_card.into_any_element());
        cards
    }


    fn collection_page(&self, total: usize, cx: &mut Context<Self>) -> (std::ops::Range<usize>, Option<Div>) {
        const SIZE: usize = 8;
        let pages = total.div_ceil(SIZE);
        let current = self.pet.gallery.collection_page.min(pages.saturating_sub(1));
        let nav = (pages > 1).then(|| {
            div().flex().items_center().justify_end().gap_2().py_1()
                .text_size(px(12.)).text_color(ink(MUTED))
                .when(current > 0, |bar| bar.child(control("collection-prev", tr("上一页"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.pet.gallery.collection_page = current - 1;
                        cx.notify();
                    }))))
                .child(format!("{} / {}", current + 1, pages))
                .when(current + 1 < pages, |bar| bar.child(control("collection-next", tr("下一页"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.pet.gallery.collection_page = current + 1;
                        cx.notify();
                    }))))
        });
        (current * SIZE..total.min((current + 1) * SIZE), nav)
    }

    /// When she does moves by herself: the rules her brain set, each with a
    /// try, an on/off switch and a delete.
    fn pet_habits_card(&self, learned: &[crate::pet_life::LearnedAction], cx: &mut Context<Self>) -> Div {
        let enabled = self.settings.display.pet.play.habits;
        let rules: Vec<_> = self
            .settings
            .display
            .pet
            .souls
            .get(&self.pet_slug())
            .map(|soul| soul.rules.iter().filter(|rule| !rule.gone).collect())
            .unwrap_or_default();
        let mut habits = card(tr("动作习惯"), Some(tr("大脑按你的作息定下什么时候自己做动作，聊天时让它改也行").into())).child(row(
            tr("按习惯自己做动作"),
            None,
            Switch::new("pet-habits").small().checked(enabled).on_click(cx.listener(|this, checked: &bool, _, cx| {
                this.settings.display.pet.play.habits = *checked;
                this.persist(cx);
                cx.notify();
            })),
            false,
        ));
        if rules.is_empty() {
            return habits.child(
                div()
                    .pb_3()
                    .text_size(px(11.5))
                    .text_color(ink(MUTED))
                    .child(tr("还没有习惯。大脑学会动作后会自己配上；也可以跟它说「每天早上 9 点跟我打招呼」。")),
            );
        }
        let routines = self.pet_routine_labels();
        let (range, nav) = self.collection_page(rules.len(), cx);
        habits = habits.children(nav);
        for index in range {
            let rule = rules[index];
            let label = learned
                .iter()
                .find(|action| action.name == rule.play)
                .map(|action| action.label.clone())
                .or_else(|| routines.iter().find(|(id, _)| id == &rule.play).map(|(_, label)| label.clone()))
                .or_else(|| household::care_label(&rule.play).map(str::to_owned))
                .unwrap_or_else(|| rule.play.clone());
            let text = rule.describe(&label, is_english());
            let (play, toggle_id, remove_id) = (rule.play.clone(), rule.id.clone(), rule.id.clone());
            habits = habits.child(
                div()
                    .py_2()
                    .border_t_1()
                    .border_color(rgb(0xf0f3f8))
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.))
                            .line_height(px(18.))
                            .text_color(ink(if rule.off { MUTED } else { TITLE }))
                            .child(text)
                            .when(!rule.say.is_empty(), |line| {
                                line.child(div().text_size(px(11.)).text_color(ink(MUTED)).child(format!("“{}”", rule.say)))
                            }),
                    )
                    .child(
                        if let Some(target)=self.manual_target(&play) { div()
                            .id(("pet-habit-try", index))
                            .px_2()
                            .rounded(px(6.))
                            .text_size(px(11.))
                            .text_color(ink(0x2563eb))
                            .cursor_pointer()
                            .hover(|style| style.bg(rgb(0xeef3ff)))
                            .child(tr("试试"))
                            .on_click(target.listener(cx, move |this, _, _, cx| {
                                this.pet_habit_try(&play, &label, cx);
                                cx.notify();
                            })).into_any_element() } else { companion_required_chip(("pet-habit-try",index),tr("试试")).into_any_element() },
                    )
                    .child(
                        div()
                            .id(("pet-habit-remove", index))
                            .px_2()
                            .rounded(px(6.))
                            .text_size(px(11.))
                            .text_color(ink(MUTED))
                            .cursor_pointer()
                            .hover(|style| style.bg(rgb(0xfdecec)).text_color(ink(0xdc2626)))
                            .child(tr("删除"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.pet_edit_habit(&remove_id, |rule| rule.gone = true, cx);
                            })),
                    )
                    .child(Switch::new(("pet-habit", index)).small().checked(!rule.off).on_click(cx.listener(
                        move |this, checked: &bool, _, cx| {
                            let on = *checked;
                            this.pet_edit_habit(&toggle_id, |rule| rule.off = !on, cx);
                        },
                    ))),
            );
        }
        habits
    }

    /// Games to play with her, and asking her to make a new one.
    fn pet_games_card(&self, cx: &mut Context<Self>) -> Div {
        let english = is_english();
        let soul = self.settings.display.pet.souls.get(&self.pet_slug());
        let mut games = card(tr("小游戏"), Some(tr("和她一起玩；告诉她想玩什么，她会自己做出来").into())).child(row(
            tr("让她邀请我玩"),
            Some(tr("她觉得合适的时候会在头顶问你，点「好呀」才开始")),
            Switch::new("pet-games-invite").small().checked(self.settings.display.pet.play.invite_games).on_click(cx.listener(
                |this, checked: &bool, _, cx| {
                    this.settings.display.pet.play.invite_games = *checked;
                    this.persist(cx);
                    cx.notify();
                },
            )),
            false,
        ));
        let creator = div().py_2().border_t_1().border_color(rgb(0xf0f3f8)).flex().items_center().gap_2();
        let creator = if self.pet.games.making.is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(15 * 60)) {
            creator.child(div().text_size(px(11.5)).text_color(ink(MUTED)).child(tr("她正在做新游戏，做好了会来邀请你～")))
        } else if let Some(idea) = self.pet.games.idea.clone() {
            creator
                .child(div().flex_1().child(super::view::text_field(&idea)))
                .child(primary_small("pet-game-make", tr("让她做")).on_click(cx.listener(|this, _, _, cx| {
                    this.pet_game_make(cx);
                    cx.notify();
                })))
                .child(control("pet-game-make-cancel", tr("取消")).on_click(cx.listener(|this, _, _, cx| {
                    this.pet.games.idea = None;
                    cx.notify();
                })))
        } else {
            creator.child(
                control("pet-game-new", tr("+ 让她做一个新游戏")).text_color(ink(0x2563eb)).on_click(cx.listener(|this, _, window, cx| {
                    let idea = cx.new(|cx| {
                        gpui_component::input::InputState::new(window, cx).placeholder(tr("想玩什么？比如：井字棋、猜谜、记忆翻牌（留空让她自己想）"))
                    });
                    idea.update(cx, |input, cx| input.focus(window, cx));
                    this.pet.games.idea = Some(idea);
                    cx.notify();
                })),
            )
        };
        let (range, nav) = self.collection_page(self.pet.games.catalog.len(), cx);
        games = games.child(creator).children(nav);
        let mut grid = div().flex().flex_wrap().gap_2().pb_3();
        for index in range {
            let game = &self.pet.games.catalog[index];
            let record = soul.and_then(|soul| soul.games.get(&game.id)).cloned().unwrap_or_default();
            let (open_id, remove_id) = (game.id.clone(), game.id.clone());
            let playing = self.pet.games.session.as_ref().is_some_and(|session| session.game.id == game.id);
            let mut line = div()
                .w(px(310.))
                .flex_grow(1.)
                .min_w_0()
                .p_3()
                .rounded(px(10.))
                .border_1()
                .border_color(rgb(CARD_LINE))
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_size(px(12.5))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(ink(TITLE))
                                .child(div().text_size(px(20.)).child(game.icon.clone()))
                                .child(game.name(english).to_owned())
                                .when(!game.builtin, |name| {
                                    name.child(
                                        div()
                                            .px(px(5.))
                                            .rounded(px(4.))
                                            .bg(rgb(0xf3edff))
                                            .text_size(px(10.))
                                            .text_color(ink(0x7c5cc4))
                                            .child(tr("她做的")),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(ink(MUTED))
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(format!("{} · {}", game.about(english), record.line(english))),
                        ),
                );
            let mut buttons = div().flex_none().flex().items_center().justify_end().gap_2();
            if !game.builtin {
                buttons = buttons.child(
                    div()
                        .h(px(26.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .id(("pet-game-remove", index))
                        .px_2()
                        .rounded(px(6.))
                        .text_size(px(11.))
                        .text_color(ink(MUTED))
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(0xfdecec)).text_color(ink(0xdc2626)))
                        .child(tr("删除"))
                        .on_click(cx.listener(move |this, _, _, cx| this.pet_game_delete(&remove_id, cx))),
                );
            }
            let start = primary_small(("pet-game-open", index), if playing { tr("在玩") } else { tr("开始") })
                .min_w(px(56.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.pet_game_open(&open_id, cx);
                    cx.notify();
                }));
            line = line.child(buttons.child(start));
            grid = grid.child(line);
        }
        games.child(grid)
    }

    /// Send the typed idea to her brain.
    fn pet_game_make(&mut self, cx: &mut Context<Self>) {
        let idea = self.pet.games.idea.as_ref().map(|input| input.read(cx).value().to_string()).unwrap_or_default();
        let known: Vec<String> = self.pet.games.catalog.iter().map(|game| game.id.clone()).collect();
        let text = crate::pet_games::make_request(&idea, &self.pet_slug(), &known, is_english());
        if self.pet_brain_tell(text, Vec::new(), cx) {
            self.pet.games.idea = None;
            self.pet.games.making = Some(std::time::Instant::now());
            self.pet.games.sync.soon();
            self.pet_say(tr("好！我去做个新游戏～").to_owned(), None, super::pet_controller::BubbleKind::Info);
        } else {
            self.pet_say(tr("我现在有点忙，等会儿再让我做吧").to_owned(), None, super::pet_controller::BubbleKind::Info);
        }
        self.pet_repaint(cx);
    }

    /// The owner changed a habit here: it spreads to the other devices, and
    /// the brain hears about it in its next report.
    fn pet_edit_habit(&mut self, id: &str, change: impl FnOnce(&mut crate::pet_rules::MoveRule), cx: &mut Context<Self>) {
        let now = chrono::Utc::now().timestamp();
        if let Some(rule) = self.pet_soul().rules.iter_mut().find(|rule| rule.id == id) {
            change(rule);
            rule.set_at = now;
        }
        self.pet.share.soon();
        self.persist(cx);
        cx.notify();
    }

    /// What the brain may notice and do.
    fn pet_brain_tab(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let brain = &self.settings.display.pet.brain;
        let soul = self.settings.display.pet.souls.get(&self.pet_slug());
        let key = self.pet_brain_key();
        let session = key.and_then(|key| self.sessions.get(key));
        let mut cards = Vec::new();
        let status: SharedString = if !brain.enabled {
            tr("已关闭：它只做本地的小动作，不会思考和说话。").into()
        } else if key.is_none() {
            tr("正在启动它的小脑袋……").into()
        } else {
            let model = session.map(|session| session.model.to_string()).filter(|model| !model.is_empty());
            let last = self.pet.brain.last_report().map(minutes_ago);
            let mut parts = Vec::new();
            if let Some(model) = model {
                parts.push(format_text!("模型 {model}", "Model {model}"));
            }
            parts.push(match last {
                Some(last) => format_text!("上次汇报 {last}", "Last report {last}"),
                None => tr("本次启动还没汇报").to_owned(),
            });
            if self.pet.brain.thinking() {
                parts.push(tr("正在思考…").to_owned());
            }
            parts.join(" · ").into()
        };
        cards.push(
            card(tr("大脑"), None)
                .child(row(
                    tr("宠物大脑"),
                    Some(tr("在专用的 lite-pet 配置档案里有一个属于它的 Hermes 会话：思考、聊天、记住你，快速提问也问它。")),
                    Switch::new("pet-set-brain").small().checked(brain.enabled).on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.settings.display.pet.brain.enabled = *checked;
                        this.persist(cx);
                        cx.notify();
                    })),
                    false,
                ))
                .child(
                    div()
                        .py_2()
                        .border_t_1()
                        .border_color(rgb(0xf0f3f8))
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().flex_1().min_w_0().text_size(px(11.5)).text_color(ink(MUTED)).child(status))
                        .when(key.is_some(), |bar| {
                            bar.child(control("pet-open-brain", tr("打开会话")).on_click(cx.listener(|this, _, window, cx| {
                                this.pet_open_brain(window, cx);
                            })))
                            .child(control("pet-reset-brain", tr("重置")).on_click(cx.listener(|this, _, _, cx| this.pet_reset_brain(cx))))
                        }),
                )
                .child(
                    div()
                        .pb_3()
                        .text_size(px(11.))
                        .text_color(ink(0x94a3b8))
                        .child(tr("打开会话可以换模型、直接和它聊天，或查看它收到和回复了什么。重置会开一个新会话，设定、好感、记忆和动作都保留。")),
                )
                .into_any_element(),
        );
        if !brain.enabled {
            return cards;
        }
        if let Some(key) = key {
            cards.push(self.pet_brain_model_card(key, cx).into_any_element());
        }
        let tile = |id: &'static str, title: &'static str, note: &'static str, checked: bool, set: fn(&mut BrainPrefs, bool)| -> Stateful<Div> {
            div()
                .id(id)
                .flex_1()
                .min_w(px(220.))
                .p_3()
                .rounded(px(10.))
                .border_1()
                .border_color(rgb(if checked { 0xd7e3f7 } else { CARD_LINE }))
                .bg(rgb(if checked { 0xf7faff } else { 0xffffff }))
                .flex()
                .items_start()
                .gap_3()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .child(div().text_size(px(12.5)).text_color(ink(TITLE)).child(title))
                        .child(div().text_size(px(11.)).line_height(px(16.)).text_color(ink(MUTED)).child(note)),
                )
                .child(Switch::new(id).small().checked(checked).on_click(cx.listener(move |this, checked: &bool, _, cx| {
                    set(&mut this.settings.display.pet.brain, *checked);
                    this.persist(cx);
                    cx.notify();
                })))
        };
        cards.push(
            card(tr("它能感知"), Some(tr("全部只在这台电脑上收集，按间隔汇总后发给它").into()))
                .child(
                    div()
                        .py_3()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(tile("pet-set-notices", tr("会话动态"), tr("各标签页任务完成、出错、等你确认。"), brain.notices, |prefs, on| prefs.notices = on))
                        .child(tile("pet-set-window", tr("当前窗口"), tr("窗口标题和应用名；密码管理器、无痕窗口永远看不到。"), brain.window, |prefs, on| prefs.window = on))
                        .child(tile("pet-set-screenshot", tr("偶尔截屏"), tr("在新窗口停留一会儿后看一眼缩小的截图，不保存。"), brain.screenshot, |prefs, on| prefs.screenshot = on))
                        .child(tile("pet-set-evolve", tr("自我进化"), tr("好感升级时，用宠物生成的图像服务悄悄学新动作。"), brain.evolve, |prefs, on| prefs.evolve = on)),
                )
                .into_any_element(),
        );
        let now = chrono::Utc::now().timestamp();
        let evolved = soul.map_or(0, |soul| soul.evolutions_this_month(now));
        let mut rhythm = card(tr("节奏"), Some(tr("间隔越长越省模型调用").into())).child(row(
            tr("汇报间隔"),
            Some(tr("两次给它发消息之间至少隔多久；主人回来、出错等紧急的事会提前。")),
            segments(
                "pet-set-cooldown",
                [(60u32, tr("1 分钟")), (120, tr("2 分钟")), (300, tr("5 分钟")), (900, tr("15 分钟"))],
                brain.report_secs,
                |this, secs, _, cx| {
                    this.settings.display.pet.brain.report_secs = secs;
                    this.persist(cx);
                    cx.notify();
                },
                cx,
            ),
            false,
        ));
        if brain.screenshot {
            rhythm = rhythm.child(row(
                tr("看屏幕的频率"),
                Some(tr("切到新窗口一会儿后看一眼，同一窗口待久了偶尔随机瞄一下；画面没变化就不发。每次汇报最多带 3 张。")),
                segments(
                    "pet-set-glance",
                    [(GlancePace::Rare, tr("少")), (GlancePace::Normal, tr("适中")), (GlancePace::Often, tr("多"))],
                    brain.glance_pace,
                    |this, pace, _, cx| {
                        this.settings.display.pet.brain.glance_pace = pace;
                        this.persist(cx);
                        cx.notify();
                    },
                    cx,
                ),
                true,
            ));
        }
        if brain.evolve {
            rhythm = rhythm
                .child(row(
                    tr("每月最多进化"),
                    Some(tr("她和小伙伴共用额度。领养和长大各计一次，每次可生成多张图。")),
                    segments(
                        "pet-set-evolve-cap",
                        [(0u32, tr("不限")), (1, "1"), (2, "2"), (4, "4"), (8, "8")],
                        brain.evolve_cap,
                        |this, cap, _, cx| {
                            this.settings.display.pet.brain.evolve_cap = cap;
                            this.persist(cx);
                            cx.notify();
                        },
                        cx,
                    ),
                    true,
                ))
                .child(div().pb_3().text_size(px(11.)).text_color(ink(0x94a3b8)).child(if brain.evolve_cap == 0 {
                    format_text!("最近 30 天已进化 {evolved} 次", "Evolved {evolved} times in the last 30 days")
                } else {
                    format_text!(
                        "最近 30 天已进化 {evolved} / {} 次",
                        "Evolved {evolved} / {} times in the last 30 days",
                        brain.evolve_cap
                    )
                }));
        }
        cards.push(rhythm.into_any_element());
        cards
    }
}

/// The brain's model picker: the default profile's catalog, a search box and
/// whether the dropdown is open.
#[derive(Default)]
pub(super) struct BrainModels {
    loading: bool,
    catalog: Option<super::model_controls::Catalog>,
    error: Option<SharedString>,
    open: bool,
    search: Option<gpui::Entity<gpui_component::input::InputState>>,
}

/// Reasoning efforts offered for the brain: (wire value, zh, en).
const EFFORTS: [(&str, &str, &str); 5] = [
    ("none", "关闭", "Off"),
    ("low", "低", "Low"),
    ("medium", "中", "Medium"),
    ("high", "高", "High"),
    ("xhigh", "极高", "XHigh"),
];

const MENU_LINE: u32 = 0xe6eaf1;

impl Desktop {
    pub(super) fn pet_load_brain_models(&mut self, refresh: bool, cx: &mut Context<Self>) {
        let models = &mut self.pet.gallery.brain_models;
        if models.loading || (models.catalog.is_some() && !refresh) {
            return;
        }
        let Some(gateway) = self.gateway.clone() else { return };
        models.loading = true;
        models.error = None;
        let job = self.runtime.spawn(async move {
            super::model_controls::Catalog::fetch(&gateway, crate::pet::BRAIN_PROFILE, refresh).await
        });
        cx.spawn(async move |view, cx| {
            let result = job.await;
            let _ = view.update(cx, |this, cx| {
                let models = &mut this.pet.gallery.brain_models;
                models.loading = false;
                match result {
                    Ok(Ok(catalog)) => models.catalog = Some(catalog),
                    Ok(Err(error)) => models.error = Some(format!("{error:#}").into()),
                    Err(error) => models.error = Some(error.to_string().into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn pet_brain_picker_open(&mut self, open: bool, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.pet.gallery.brain_models.open = open;
        if open {
            let search = self
                .pet
                .gallery
                .brain_models
                .search
                .get_or_insert_with(|| {
                    cx.new(|cx| gpui_component::input::InputState::new(window, cx).placeholder(tr("搜索模型或提供商")))
                })
                .clone();
            search.update(cx, |input, cx| {
                input.set_value("", window, cx);
                input.focus(window, cx);
            });
            self.pet_load_brain_models(false, cx);
        }
        cx.notify();
    }

    fn pet_choose_brain_model(&mut self, key: &str, choice: crate::settings::ModelChoice, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.pet_brain_picker_open(false, window, cx);
        let ready = self
            .sessions
            .get(key)
            .is_some_and(|session| session.attached && !session.submitting && !session.running);
        if ready {
            self.change_model_setting(key.to_owned(), super::model_controls::Choice::Model(choice), None, cx);
        }
        cx.notify();
    }

    /// The dropdown list: search, models grouped by provider, a check on the
    /// current one, and a refresh in the footer.
    fn pet_brain_model_menu(&self, key: &str, desktop: &gpui::WeakEntity<Self>, cx: &gpui::App) -> Div {
        let models = &self.pet.gallery.brain_models;
        let current = self.sessions.get(key).map(|session| session.model.to_string()).unwrap_or_default();
        let mut panel = div()
            .w(px(360.))
            .flex()
            .flex_col()
            .rounded(px(10.))
            .overflow_hidden()
            .border_1()
            .border_color(rgb(MENU_LINE))
            .bg(rgb(0xffffff))
            .shadow_lg();
        if let Some(search) = &models.search {
            panel = panel.child(
                div().p_2().border_b_1().border_color(rgb(MENU_LINE)).child(
                    gpui_component::input::Input::new(search)
                        .appearance(false)
                        .prefix(super::view::svg_symbol(crate::icons::SEARCH, 13., 0x8391a5).flex_none()),
                ),
            );
        }
        let body: AnyElement = match (&models.catalog, &models.error) {
            (Some(catalog), _) => {
                let query = models
                    .search
                    .as_ref()
                    .map(|search| search.read(cx).value().trim().to_lowercase())
                    .unwrap_or_default();
                let mut list = div().flex().flex_col().p_1();
                let mut provider = SharedString::default();
                let mut shown = 0;
                for (index, model) in catalog.models.iter().enumerate() {
                    if !model.available {
                        continue;
                    }
                    let haystack = format!("{} {}", model.choice.id, model.provider_name).to_lowercase();
                    if !query.split_whitespace().all(|token| haystack.contains(token)) {
                        continue;
                    }
                    shown += 1;
                    if model.provider_name != provider {
                        provider = model.provider_name.clone();
                        list = list.child(
                            div()
                                .px_2()
                                .pt_2()
                                .pb_1()
                                .text_size(px(10.5))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(ink(0x94a3b8))
                                .child(provider.clone()),
                        );
                    }
                    let choice = model.choice.clone();
                    let selected = current == choice.id;
                    let desktop = desktop.clone();
                    let key = key.to_owned();
                    list = list.child(
                        div()
                            .id(("pet-brain-model-option", index))
                            .h(px(32.))
                            .px_2()
                            .rounded(px(7.))
                            .flex()
                            .items_center()
                            .gap_2()
                            .cursor_pointer()
                            .text_size(px(12.5))
                            .text_color(ink(TITLE))
                            .when(selected, |row| row.bg(rgb(0xf1f5fd)))
                            .hover(|style| style.bg(rgb(0xf4f6fa)))
                            .child(div().flex_1().min_w_0().truncate().child(choice.id.clone()))
                            .when(model.reasoning == Some(true), |row| row.child(pill(tr("推理"), 0x6d4fc2, 0xf0ebff)))
                            .when(model.fast, |row| row.child(pill(tr("快速"), 0x0f766e, 0xe2f6f3)))
                            .child(
                                div()
                                    .w(px(14.))
                                    .flex_none()
                                    .text_color(ink(0x2563eb))
                                    .child(if selected { "✓" } else { "" }),
                            )
                            .on_click(move |_, window, cx| {
                                let choice = choice.clone();
                                let key = key.clone();
                                let _ = desktop.update(cx, |this, cx| this.pet_choose_brain_model(&key, choice, window, cx));
                            }),
                    );
                }
                if shown == 0 {
                    div().px_3().py_4().text_size(px(12.)).text_color(ink(MUTED)).child(tr("没有匹配的模型")).into_any_element()
                } else {
                    div().id("pet-brain-model-list").max_h(px(320.)).overflow_y_scroll().child(list).into_any_element()
                }
            }
            (None, Some(error)) => div().px_3().py_4().text_size(px(12.)).text_color(ink(0xb42318)).child(error.clone()).into_any_element(),
            (None, None) => div().px_3().py_4().text_size(px(12.)).text_color(ink(MUTED)).child(tr("正在读取模型列表…")).into_any_element(),
        };
        let refresher = desktop.clone();
        panel.child(body).child(
            div()
                .px_3()
                .py_2()
                .border_t_1()
                .border_color(rgb(MENU_LINE))
                .flex()
                .items_center()
                .gap_2()
                .text_size(px(11.))
                .text_color(ink(MUTED))
                .child(div().flex_1().child(tr("只换它自己的会话，不影响默认配置档案")))
                .child(
                    div()
                        .id("pet-brain-model-refresh")
                        .px_2()
                        .py(px(2.))
                        .rounded(px(5.))
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(0xf1f4f9)).text_color(ink(TITLE)))
                        .child(if models.loading { tr("刷新中…") } else { tr("刷新") })
                        .on_click(move |_, _, cx| {
                            let _ = refresher.update(cx, |this, cx| this.pet_load_brain_models(true, cx));
                        }),
                ),
        )
    }

    /// Model and reasoning effort of the brain conversation, changed in place.
    fn pet_brain_model_card(&self, key: &str, cx: &mut Context<Self>) -> Div {
        let session = self.sessions.get(key);
        let models = &self.pet.gallery.brain_models;
        let current = session.map(|session| session.model.to_string()).filter(|model| !model.is_empty());
        let provider = current.as_ref().and_then(|current| {
            models
                .catalog
                .as_ref()?
                .models
                .iter()
                .find(|model| &model.choice.id == current)
                .map(|model| model.provider_name.clone())
        });
        let busy = self.model_controls.busy.contains(key);
        let thinking = session.is_some_and(|session| session.submitting || session.running);
        let ready = session.is_some_and(|session| session.attached) && !thinking && !busy;
        let note: Option<SharedString> = if busy {
            Some(tr("正在切换…").into())
        } else if thinking {
            Some(tr("它正在思考，等它说完再换").into())
        } else {
            None
        };
        let open = models.open && ready;
        let face = div()
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(ink(TITLE))
                            .truncate()
                            .child(current.clone().unwrap_or_else(|| tr("跟随默认").to_owned())),
                    )
                    .children(provider.map(|provider| div().text_size(px(10.5)).text_color(ink(0x94a3b8)).truncate().child(provider))),
            )
            .child(super::view::svg_symbol(crate::icons::CHEVRON_DOWN, 11., 0x8391a5));
        let trigger = gpui_component::button::Button::new("pet-brain-model")
            .ghost()
            .disabled(!ready)
            .w(px(260.))
            .h(px(40.))
            .px_3()
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(if open { 0x93b4f5 } else { 0xdde3ec }))
            .bg(rgb(0xffffff))
            .child(face);
        let desktop = cx.entity().downgrade();
        let opener = desktop.clone();
        let menu_key = key.to_owned();
        let picker = gpui_component::popover::Popover::new("pet-brain-model-popover")
            .anchor(gpui::Anchor::TopRight)
            .appearance(false)
            .open(open)
            .on_open_change(move |open, window, cx| {
                let _ = opener.update(cx, |this, cx| this.pet_brain_picker_open(*open, window, cx));
            })
            .trigger(trigger)
            .content(move |_, _, cx| {
                let Some(view) = desktop.upgrade() else {
                    return div().into_any_element();
                };
                let closer = desktop.clone();
                div()
                    .id("pet-brain-model-menu")
                    .mt_1()
                    .child(view.read(cx).pet_brain_model_menu(&menu_key, &desktop, cx))
                    .on_mouse_down_out(move |event, window, cx| {
                        if event.button == gpui::MouseButton::Left {
                            let _ = closer.update(cx, |this, cx| this.pet_brain_picker_open(false, window, cx));
                        }
                    })
                    .into_any_element()
            });
        let model_card = card(tr("模型"), note).child(row(
            tr("大脑模型"),
            Some(tr("只影响它自己的会话，不改默认配置档案的模型。")),
            picker,
            false,
        ));
        let effort = session.map(|session| session.effort.to_string()).unwrap_or_default();
        let selected = EFFORTS.iter().find(|(value, ..)| *value == effort).map_or("", |(value, ..)| *value);
        let key = key.to_owned();
        model_card.child(row(
            tr("思考强度"),
            Some(tr("越高想得越深，也越慢、越费钱；陪伴聊天一般「低」或「中」就够了。")),
            segments(
                "pet-brain-effort",
                EFFORTS.map(|(value, zh, en)| (value, if is_english() { en } else { zh })),
                selected,
                move |this, value, _, cx| {
                    let ready = this
                        .sessions
                        .get(&key)
                        .is_some_and(|session| session.attached && !session.submitting && !session.running);
                    if ready {
                        this.change_model_setting(key.clone(), super::model_controls::Choice::Effort(value.to_owned()), None, cx);
                    }
                    cx.notify();
                },
                cx,
            ),
            true,
        ))
    }
}

/// A move being drawn: a spinner, not clickable.
fn pending_chip(id: impl Into<gpui::ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(26.))
        .px_3()
        .rounded_full()
        .flex()
        .items_center()
        .gap_1()
        .border_1()
        .border_color(rgb(0xe3e8f0))
        .bg(rgb(0xf6f8fb))
        .text_size(px(12.))
        .text_color(ink(0x94a3b8))
        .child(
            gpui::svg()
                .path(crate::icons::VOICE_SPINNER)
                .size(px(12.))
                .text_color(ink(0x94a3b8))
                .with_animation(
                    "pet-move-spinner",
                    gpui::Animation::new(std::time::Duration::from_millis(900)).repeat().with_max_fps(30.),
                    |icon, t| icon.with_transformation(gpui::Transformation::rotate(gpui::radians(t * std::f32::consts::TAU))),
                ),
        )
        .child(label.into())
        .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new(tr("正在画，画好就能用")).build(window, cx))
}

/// A move this look doesn't have (and nobody is drawing): greyed out.
fn companion_required_chip(id:impl Into<gpui::ElementId>,label:impl Into<SharedString>) -> Stateful<Div> {
    div().id(id).rounded_full().px_2().py_1().text_size(px(12.)).text_color(ink(MUTED)).opacity(0.65).child(label.into())
        .tooltip(|window,cx| gpui_component::tooltip::Tooltip::new(if is_english() {"The selected companion must be present"} else {"需要所选小伙伴在场"}).build(window,cx))
}

fn waiting_chip(id: impl Into<gpui::ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(26.))
        .px_3()
        .rounded_full()
        .flex()
        .items_center()
        .border_1()
        .border_color(rgb(0xe3e8f0))
        .bg(rgb(0xf6f8fb))
        .text_size(px(12.))
        .text_color(ink(0xb0bac8))
        .child(label.into())
}

/// A move that failed to be drawn a few times: tap to try again.
fn failed_chip(id: impl Into<gpui::ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    let label: SharedString = label.into();
    div()
        .id(id)
        .h(px(26.))
        .px_3()
        .rounded_full()
        .flex()
        .items_center()
        .gap_1()
        .border_1()
        .border_color(rgb(0xf3c9b8))
        .bg(rgb(0xfff4ef))
        .text_size(px(12.))
        .text_color(ink(0xc2410c))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(0xffe8de)))
        .child(format!("⚠ {label}"))
        .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new(tr("学了几次都没成功，点一下重试")).build(window, cx))
}
