//! First meeting: when a pet appears without a persona (first launch, or a
//! freshly hatched pet), ask who it should be: its name, its personality,
//! what to call the owner, and what its brain may notice. Reopened later
//! from the menu or settings to edit.

use crate::i18n::text as tr;

use gpui::{AnyElement, Context, Div, Entity, Stateful, Window, div, prelude::*, px};
use gpui_component::{
    Sizable,
    input::{InputState, TextareaState},
    switch::Switch,
};

use crate::{
    i18n::{format_text, is_english},
    pet_life::{BrainPrefs, PERSONALITIES, Persona},
    theme::{ink, rgb, rgba},
};

use super::{
    Desktop,
    pet_generate::{chip, field},
    view::{control, icon_button, primary},
};

#[derive(Default)]
pub(super) struct PersonaDialog {
    pub open: bool,
    /// The pet this persona belongs to.
    slug: String,
    /// First meeting (offers "just go") rather than an edit.
    first: bool,
    name: Option<Entity<InputState>>,
    call_user: Option<Entity<InputState>>,
    catchphrase: Option<Entity<InputState>>,
    custom: Option<Entity<InputState>>,
    notes: Option<Entity<TextareaState>>,
    personality: String,
    brain: BrainPrefs,
}

/// The mascot's own persona, used when the owner skips the setup.
fn default_persona(name: &str) -> Persona {
    let english = is_english();
    Persona {
        name: name.to_owned(),
        personality: "cheerful".into(),
        call_user: if english { "Master" } else { "主人" }.into(),
        catchphrase: if english { "Hehe~" } else { "嘿嘿～" }.into(),
        notes: if english {
            "Hermes's little mascot. Loves keeping the owner company while they work, and loves dried fish snacks."
        } else {
            "Hermes 的小吉祥物，最喜欢陪主人一起工作，最爱吃小鱼干。"
        }
        .into(),
    }
}

impl Desktop {
    /// Ask for a persona the first time a pet without one shows up.
    pub(super) fn pet_maybe_meet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.pet_share_ready() || self.pet.persona.open || !self.pet_visible() || self.settings_open || self.pet.generate.open {
            return;
        }
        let slug = self.pet_slug();
        if self.settings.display.pet.souls.get(&slug).is_some_and(|soul| soul.persona.is_some()) {
            return;
        }
        self.pet_open_persona(true, window, cx);
    }

    pub(super) fn pet_open_persona(&mut self, first: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.pet_share_ready() {
            return;
        }
        let slug = self.pet_slug();
        let display = self.pet_persona_name().to_owned();
        let persona = self
            .settings
            .display
            .pet
            .souls
            .get(&slug)
            .and_then(|soul| soul.persona.clone())
            .unwrap_or_else(|| Persona {
                name: display.clone(),
                ..default_persona(&display)
            });
        let input = |value: String, placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).default_value(value))
        };
        let custom = if personality_preset(&persona.personality) { String::new() } else { persona.personality.clone() };
        let dialog = &mut self.pet.persona;
        dialog.open = true;
        dialog.first = first;
        dialog.slug = slug;
        dialog.personality = if personality_preset(&persona.personality) { persona.personality.clone() } else { "custom".into() };
        dialog.brain = self.settings.display.pet.brain.clone();
        dialog.name = Some(input(persona.name, tr("宠物的名字"), window, cx));
        dialog.call_user = Some(input(persona.call_user, tr("比如：主人、老板、你的名字"), window, cx));
        dialog.catchphrase = Some(input(persona.catchphrase, tr("可选，比如：嘿嘿～"), window, cx));
        dialog.custom = Some(input(custom, tr("用几句话描述它的性格"), window, cx));
        let notes = persona.notes;
        dialog.notes = Some(cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(3)
                .placeholder(tr("喜好、口癖、背景故事……它会一直记得"))
                .default_value(notes)
        }));
        cx.notify();
    }

    fn pet_close_persona(&mut self, cx: &mut Context<Self>) {
        self.pet.persona = PersonaDialog::default();
        cx.notify();
    }

    fn pet_save_persona(&mut self, skip: bool, cx: &mut Context<Self>) {
        let dialog = &self.pet.persona;
        if !self.pet_share_ready() || dialog.slug != self.pet_slug() {
            self.pet_close_persona(cx);
            return;
        }
        let read = |input: &Option<Entity<InputState>>| {
            input
                .as_ref()
                .map(|input| input.read(cx).value().trim().to_owned())
                .unwrap_or_default()
        };
        let display = self.pet_persona_name().to_owned();
        let persona = if skip {
            default_persona(&display)
        } else {
            let personality = if dialog.personality == "custom" {
                read(&dialog.custom)
            } else {
                dialog.personality.clone()
            };
            let name = read(&dialog.name);
            Persona {
                name: if name.is_empty() { display } else { name },
                personality: if personality.is_empty() { "cheerful".into() } else { personality },
                call_user: read(&dialog.call_user),
                catchphrase: read(&dialog.catchphrase),
                notes: dialog
                    .notes
                    .as_ref()
                    .map(|notes| notes.read(cx).value().trim().to_owned())
                    .unwrap_or_default(),
            }
        };
        let slug = dialog.slug.clone();
        let brain = dialog.brain.clone();
        let first = dialog.first;
        let soul = self.settings.display.pet.souls.entry(slug).or_default();
        let changed = soul.persona.as_ref() != Some(&persona);
        soul.persona = Some(persona);
        if soul.vitals.updated_at == 0 {
            soul.vitals.updated_at = chrono::Utc::now().timestamp();
        }
        if first {
            self.settings.display.pet.brain = brain;
        }
        self.persist(cx);
        self.pet_close_persona(cx);
        if first {
            self.pet_say(tr("请多指教～").to_owned(), None, super::pet_controller::BubbleKind::Info);
            self.pet_beat(super::pet_controller::Beat::Celebrate);
        } else if changed {
            self.pet_brain_persona_changed();
        }
        self.pet_brain_pump(cx);
    }

    pub(super) fn pet_persona_overlay(&self, window: &Window, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let dialog = &self.pet.persona;
        if !dialog.open {
            return None;
        }
        let viewport = window.viewport_size();
        let width = (f32::from(viewport.width) - 48.).clamp(420., 620.);
        let height = (f32::from(viewport.height) - 72.).clamp(420., 680.);
        let title: AnyElement = if dialog.first {
            format_text!("初次见面，我是{}", "Nice to meet you, I'm {}", self.pet_persona_name()).into_any_element()
        } else {
            tr("宠物设定").into_any_element()
        };
        let mut personalities = div().flex().flex_wrap().gap_2();
        for (index, (key, zh, en, _)) in PERSONALITIES.iter().enumerate() {
            let key = *key;
            personalities = personalities.child(
                chip(("pet-personality", index), if is_english() { *en } else { *zh }, dialog.personality == key)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.pet.persona.personality = key.into();
                        cx.notify();
                    })),
            );
        }
        personalities = personalities.child(
            chip(("pet-personality", 99usize), tr("自定义"), dialog.personality == "custom").on_click(cx.listener(
                |this, _, window, cx| {
                    this.pet.persona.personality = "custom".into();
                    if let Some(custom) = &this.pet.persona.custom {
                        custom.update(cx, |input, cx| input.focus(window, cx));
                    }
                    cx.notify();
                },
            )),
        );
        let mut personality = div().flex().flex_col().gap_2().child(personalities);
        if dialog.personality == "custom" {
            personality = personality.children(dialog.custom.as_ref().map(|custom| super::view::text_field(custom)));
        }
        let brain = &dialog.brain;
        let permission = |id: &'static str, title: &'static str, note: &'static str, checked: bool, set: fn(&mut BrainPrefs, bool)| {
            div()
                .py_1p5()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(div().text_size(px(12.5)).text_color(ink(0x29374a)).child(title))
                        .child(div().text_size(px(11.)).text_color(ink(0x68768b)).child(note)),
                )
                .child(Switch::new(id).small().checked(checked).on_click(cx.listener(move |this, checked: &bool, _, cx| {
                    set(&mut this.pet.persona.brain, *checked);
                    cx.notify();
                })))
        };
        let permissions = div()
            .flex()
            .flex_col()
            .child(permission(
                "pet-brain-enabled",
                tr("给它一个大脑"),
                tr("宠物会在专用的 lite-pet 配置档案里拥有自己的 Hermes 会话，能思考、聊天、记住你。"),
                brain.enabled,
                |prefs, on| prefs.enabled = on,
            ))
            .when(brain.enabled, |list| {
                list.child(permission(
                    "pet-brain-notices",
                    tr("感知会话动态"),
                    tr("各标签页的完成、出错、等待确认会告诉它。"),
                    brain.notices,
                    |prefs, on| prefs.notices = on,
                ))
                .child(permission(
                    "pet-brain-window",
                    tr("看看你在用什么"),
                    tr("当前窗口的标题和应用名。密码管理器、无痕窗口不会被看到。"),
                    brain.window,
                    |prefs, on| prefs.window = on,
                ))
                .child(permission(
                    "pet-brain-screenshot",
                    tr("偶尔截屏"),
                    tr("切换到新窗口一会儿后截一张缩小的屏幕图发给它，帮它理解你在做什么。"),
                    brain.screenshot,
                    |prefs, on| prefs.screenshot = on,
                ))
                .child(permission(
                    "pet-brain-evolve",
                    tr("自己学习新动作"),
                    tr("它会用宠物生成的图像服务，悄悄给自己画新动作。"),
                    brain.evolve,
                    |prefs, on| prefs.evolve = on,
                ))
            });
        let preview = super::pet_view::sprite_preview(&self.pet, 84.);
        let body = div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .children(preview)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.5))
                            .line_height(px(19.))
                            .text_color(ink(0x475569))
                            .child(if dialog.first {
                                tr("给我一个设定吧！我会照着它说话、做事，还会慢慢记住你的习惯。之后随时可以在菜单里改。")
                            } else {
                                tr("改动会在下一次和它说话时生效，它的记忆和好感度都会保留。")
                            }),
                    ),
            )
            .child(field(tr("名字"), dialog.name.as_ref().map(|input| super::view::text_field(input).into_any_element())))
            .child(field(tr("性格"), Some(personality.into_any_element())))
            .child(field(tr("它怎么称呼你"), dialog.call_user.as_ref().map(|input| super::view::text_field(input).into_any_element())))
            .child(field(tr("口头禅"), dialog.catchphrase.as_ref().map(|input| super::view::text_field(input).into_any_element())))
            .child(field(tr("更多设定"), dialog.notes.as_ref().map(|notes| super::view::text_area(notes).into_any_element())))
            // Asked once, on first meeting, as consent; afterwards these live
            // in Settings → Desktop pet → Brain.
            .when(dialog.first, |body| {
                body.child(field(tr("它可以……"), Some(permissions.into_any_element()))).child(
                    div()
                        .text_size(px(11.))
                        .text_color(ink(0x8391a5))
                        .child(tr("之后可以在 设置 → 桌面宠物 → 大脑 里随时修改，也能选择大脑用的模型和思考强度。")),
                )
            });
        let first = dialog.first;
        Some(
            div()
                .id("pet-persona-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba(0x22334a4d))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .id("pet-persona")
                        .w(px(width))
                        .max_h(px(height))
                        .rounded(px(10.))
                        .shadow_lg()
                        .bg(rgb(0xfdfefe))
                        .border_1()
                        .border_color(rgb(0xe2e9f5))
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .h(px(46.))
                                .flex_none()
                                .px_4()
                                .flex()
                                .items_center()
                                .gap_2()
                                .border_b_1()
                                .border_color(rgb(0xedf1f6))
                                .child(super::view::svg_symbol(crate::icons::PET, 16., 0x5b6b82))
                                .child(div().flex_1().text_size(px(13.)).text_color(ink(0x243247)).child(title))
                                .child(icon_button("pet-persona-close", crate::icons::TAB_CLOSE, tr("关闭")).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        if first {
                                            // Closing the first meeting still gives the pet its own self.
                                            this.pet_save_persona(true, cx);
                                        } else {
                                            this.pet_close_persona(cx);
                                        }
                                    }),
                                )),
                        )
                        .child(div().id("pet-persona-body").flex_1().min_h_0().overflow_y_scroll().p_4().child(body))
                        .child(
                            div()
                                .flex_none()
                                .px_4()
                                .py_3()
                                .border_t_1()
                                .border_color(rgb(0xedf1f6))
                                .flex()
                                .justify_end()
                                .gap_2()
                                .when(first, |bar| {
                                    bar.child(control("pet-persona-skip", tr("就用默认设定")).on_click(cx.listener(
                                        |this, _, _, cx| this.pet_save_persona(true, cx),
                                    )))
                                })
                                .child(primary("pet-persona-save", if first { tr("就这样，开始吧") } else { tr("保存") }, true).on_click(
                                    cx.listener(|this, _, _, cx| this.pet_save_persona(false, cx)),
                                )),
                        ),
                ),
        )
    }
}

fn personality_preset(key: &str) -> bool {
    PERSONALITIES.iter().any(|(id, ..)| *id == key)
}

