//! Where the pet is drawn: floating over the conversation pane, or popped out
//! into its own transparent, always-on-top desktop window. Both surfaces
//! share the sprite, bubble, menu and quick-ask builders; only dragging and
//! window geometry differ.

use crate::i18n::text as tr;

use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::AnimationExt as _;
use gpui::{
    AnyElement, App, AppContext, Bounds, ObjectFit, ClickEvent, Context, Div, DispatchPhase, Entity,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    Render, ScrollEvent, SharedString, Stateful, Subscription, Task, WeakEntity, Window,
    WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions, canvas,
    div, img, point, prelude::*, px, size,
};
use gpui_component::{
    Root, Sizable,
    input::{Input, InputEvent, InputState},
};

use crate::{
    pet::{self, PetState},
    pet_roam::{self, Rng},
    settings::{PetPlacement, PetPreferences},
};

use super::{
    Desktop,
    pet_controller::{Bubble, BubbleKind, PetRuntime},
    pet_care::{Flair, FlairKind, VitalsView},
};

/// Room the bubble / quick-ask card needs above the sprite.
const CARD_ROOM: f32 = 104.;
/// Room the quick-ask card needs (title, input, hint and tail).
const QUICK_ROOM: f32 = 160.;
/// Room the menu needs.
const MENU_ROOM: f32 = 452.;
/// Room the question card needs above the sprite.
const QUESTION_ROOM: f32 = 300.;
/// The desktop window always reserves the tallest card's room.
const FULL_ROOM: f32 = if MENU_ROOM > QUESTION_ROOM + ACTION_ROOM { MENU_ROOM } else { QUESTION_ROOM + ACTION_ROOM };
/// Room the hover buttons need above the head.
const ACTION_ROOM: f32 = 50.;
const ACTION_EXIT: Duration = Duration::from_millis(240);
/// Transparent headroom at the top of a Petdex frame; hover buttons tuck into it.
const HEAD_INSET: f32 = 0.12;
const HOVER_DELAY: Duration = Duration::from_millis(250);
const HOVER_LINGER: Duration = Duration::from_millis(700);
const OVERLAY_MIN_W: f32 = 300.;
const DRAG_TICK: Duration = Duration::from_millis(16);
const HOVER_TICK: Duration = Duration::from_millis(60);

#[derive(Clone, PartialEq, Eq)]
pub(super) enum PetAction {
    Activate,
    Menu,
    Dismiss,
    CloseBubble,
    Placement(PetPlacement),
    Bubbles,
    QuickAsk,
    Gallery,
    Generate,
    Hide,
    Grow,
    Shrink,
    Answer(usize),
    Snooze,
    OpenQuestion,
    /// A plain click on the pet: go where it points, or just poke it.
    Poke,
    Feed,
    Persona,
    Brain,
    Pomodoro,
    Clipboard,
    /// What to do with dropped files (index into the file card's choices).
    FileAsk(usize),
    FileCancel,
    /// Say yes to her game invitation (index into its choices).
    GameAccept(usize),
    GameDecline,
    /// Menu: ask her to play.
    Games,
    /// A choice on a step-by-step question card.
    AskPick(usize),
    AskNext,
    AskBack,
    BuddyPat(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Surface {
    Window,
    Desktop,
}

struct Drag {
    /// Pointer offset inside the sprite (in-window dragging).
    grab: Point<f32>,
    /// Desktop dragging: cursor and sprite position when the drag began.
    cursor: Option<(i32, i32)>,
    origin: [f32; 2],
    moved: bool,
}

struct Roam {
    rng: Rng,
    rest_until: Option<Instant>,
    target: Option<f32>,
    last: Option<Instant>,
}

impl Default for Roam {
    fn default() -> Self {
        Self {
            rng: Rng::seeded(),
            rest_until: None,
            target: None,
            last: None,
        }
    }
}

struct Quick {
    input: Entity<InputState>,
    surface: Surface,
    _subscription: Subscription,
}

pub(super) struct Overlay {
    pub handle: WindowHandle<Root>,
    view: Entity<PetOverlay>,
    pub hwnd: Option<isize>,
    /// Desktop geometry in physical pixels on Windows (logical elsewhere).
    window_origin: [f32; 2],
    pub(super) window_size: [f32; 2],
    pub scale: f32,
}

#[derive(Default)]
pub(super) struct PetStage {
    pub overlay: Option<Overlay>,
    pub(super) pane: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub(super) pos: Option<Point<f32>>,
    pub(super) pair_shift: [f32; 2],
    drag: Option<Drag>,
    pub menu: bool,
    quick: Option<Quick>,
    roam: Roam,
    passthrough: Option<bool>,
    scale_job: Option<Task<()>>,
    opening: bool,
    hover_since: Option<Instant>,
    hover_until: Option<Instant>,
    pub actions: bool,
    /// Buttons still shrinking away after the pointer left.
    pub actions_closing: Option<Instant>,
    /// Bumped whenever a card or the buttons appear, restarting their pop-in.
    pub pops: usize,
    /// Walking on the desktop is stepped from the pet window's frame
    /// callbacks (vsync) instead of the coarser timer.
    pump_beat: Option<Instant>,
    pump_gen: u64,
}

pub(super) struct PanePet(pub(super) WeakEntity<Desktop>);

impl Render for PanePet {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let children = self
            .0
            .update(cx, |owner, cx| owner.pet_in_window(cx))
            .unwrap_or_default();
        div().absolute().inset_0().children(children)
    }
}

impl PetStage {
    // Both the timer and the overlay callback advance the same motion model.
    // Only the transition into motion needs to register a new callback chain.
    fn sync_pump(&mut self, moving: bool, now: Instant) -> Option<u64> {
        if !moving {
            self.pump_beat = None;
            return None;
        }
        if self.pump_beat.replace(now).is_some() {
            return None;
        }
        self.pump_gen += 1;
        Some(self.pump_gen)
    }

    fn pumping(&self, generation: u64) -> bool {
        self.pump_gen == generation && self.pump_beat.is_some()
    }

    pub(super) fn pump_alive(&mut self, now: Instant) -> bool {
        if self.pump_beat.is_some_and(|beat| now.duration_since(beat) >= Duration::from_millis(150)) {
            self.pump_beat = None;
        }
        self.pump_beat.is_some()
    }

    pub fn drag_active(&self) -> bool {
        self.drag.is_some()
    }
}

type Listener = Rc<dyn Fn(&mut Window, &mut App)>;

fn on_click(listener: &Listener) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let listener = listener.clone();
    move |_, window, cx| {
        cx.stop_propagation();
        listener(window, cx)
    }
}

impl Desktop {
    fn pet_placement(&self) -> PetPlacement {
        self.settings.display.pet.placement
    }

    /// The owner is busy with the pet itself (menu, cards, hovering,
    /// dragging): desktop games wait.
    pub(super) fn pet_ui_busy(&self) -> bool {
        let view = &self.pet.view;
        view.menu
            || view.quick.is_some()
            || view.drag.is_some()
            || view.actions
            || view.hover_since.is_some()
            || self.pet.persona.open
            || self.pet.generate.open
            || !self.pet.fun.files.is_empty()
            || self.pet.games.invite.is_some()
            || self.pet.games.session.as_ref().is_some_and(|session| !session.collapsed)
    }

    pub(super) fn pet_overlay_active(&self) -> bool {
        self.pet_placement() == PetPlacement::Desktop && self.pet.view.overlay.is_some()
    }

    pub(super) fn pet_dispatch(&mut self, action: PetAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            PetAction::Activate => {
                self.pet.view.menu = false;
                self.pet_activate(window, cx);
            }
            PetAction::Menu => {
                self.pet.view.menu = !self.pet.view.menu;
                self.pet.view.pops += 1;
                self.pet_close_quick(cx);
            }
            PetAction::Dismiss => {
                self.pet.view.menu = false;
                self.pet_close_quick(cx);
            }
            PetAction::BuddyPat(id) => {self.with_member(&id, |this|this.pet_buddy_pat(cx));},
            PetAction::CloseBubble => self.pet.bubble = None,
            PetAction::Placement(placement) => {
                self.pet.view.menu = false;
                self.settings.display.pet.placement = placement;
                self.persist(cx);
                self.pet_sync_overlay(cx);
            }
            PetAction::Bubbles => {
                let bubbles = &mut self.settings.display.pet.bubbles;
                *bubbles = !*bubbles;
                if !*bubbles {
                    self.pet.bubble = None;
                }
                self.persist(cx);
            }
            PetAction::QuickAsk => {
                self.pet.view.menu = false;
                self.pet_open_quick(window, cx);
            }
            PetAction::Gallery => {
                self.pet.view.menu = false;
                window.activate_window();
                self.open_settings(super::settings_view::SettingsPage::Pet, window, cx);
            }
            PetAction::Generate => {
                self.pet.view.menu = false;
                window.activate_window();
                self.pet_open_generator(window, cx);
            }
            PetAction::Answer(index) => self.pet_answer(index, cx),
            PetAction::Snooze => self.pet_snooze(),
            PetAction::OpenQuestion => self.pet_open_question(window, cx),
            PetAction::Grow => self.pet_nudge_scale(1.15, cx),
            PetAction::Shrink => self.pet_nudge_scale(1. / 1.15, cx),
            PetAction::Hide => {
                self.pet.view.menu = false;
                self.pet_set_shown(false, cx);
            }
            PetAction::Poke => {
                self.pet.view.menu = false;
                let pointing = self.pet.unread
                    || self.pet_question().is_some()
                    || self.pet.bubble.as_ref().is_some_and(|bubble| bubble.session.is_some());
                if pointing {
                    self.pet_activate(window, cx);
                } else {
                    self.pet_poke(cx);
                }
            }
            PetAction::Feed => {
                self.pet.view.menu = false;
                self.pet_feed(cx);
            }
            PetAction::Persona => {
                self.pet.view.menu = false;
                window.activate_window();
                self.pet_open_persona(false, window, cx);
            }
            PetAction::Brain => {
                self.pet.view.menu = false;
                self.pet_open_brain(window, cx);
            }
            PetAction::Pomodoro => {
                self.pet.view.menu = false;
                self.pet_toggle_pomodoro();
            }
            PetAction::Clipboard => {
                self.pet.view.menu = false;
                self.pet_ask_clipboard(cx);
            }
            PetAction::FileAsk(what) => self.pet_files_ask(what, cx),
            PetAction::FileCancel => self.pet_files_cancel(),
            PetAction::GameAccept(index) => self.pet_game_accept(index, cx),
            PetAction::GameDecline => self.pet_game_decline(),
            PetAction::AskPick(index) => self.pet_ask_pick(index, cx),
            PetAction::AskNext => self.pet_ask_next(cx),
            PetAction::AskBack => self.pet_ask_back(cx),
            PetAction::Games => {
                self.pet.view.menu = false;
                self.pet_game_offer();
            }
        }
        // The click that triggered this action is still recorded as "pressed
        // since last poll". If this action shrinks the window (menu → quick
        // ask), the cursor ends up outside it and the outside-click check
        // would close the popup that just opened. Consume that click here.
        native::left_clicked();
        self.pet_layout_overlay(cx);
        self.pet_repaint(cx);
    }

    fn pet_open_quick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pet.view.pops += 1;
        if self.pet_overlay_active() {
            let Some(overlay) = self.pet.view.overlay.as_ref() else { return };
            let view = overlay.view.downgrade();
            let weak = cx.entity().downgrade();
            let opened = overlay.handle.update(cx, |_, overlay_window, cx| {
                overlay_window.activate_window();
                let input = cx.new(|cx| InputState::new(overlay_window, cx).placeholder(tr("想问点什么…")));
                input.update(cx, |input, cx| input.focus(overlay_window, cx));
                let subscription = Self::pet_quick_subscribe(&input, weak, cx);
                let _ = view;
                (input, subscription)
            });
            if let Ok((input, subscription)) = opened {
                self.pet.view.quick = Some(Quick {
                    input,
                    surface: Surface::Desktop,
                    _subscription: subscription,
                });
            }
        } else {
            window.activate_window();
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("想问点什么…")));
            input.update(cx, |input, cx| input.focus(window, cx));
            let subscription = Self::pet_quick_subscribe(&input, cx.entity().downgrade(), cx);
            self.pet.view.quick = Some(Quick {
                input,
                surface: Surface::Window,
                _subscription: subscription,
            });
        }
    }

    fn pet_quick_subscribe(
        input: &Entity<InputState>,
        desktop: WeakEntity<Desktop>,
        cx: &mut App,
    ) -> Subscription {
        cx.subscribe(input, move |input, event: &InputEvent, cx| {
            if let InputEvent::PressEnter { shift: false, .. } = event {
                let text = input.read(cx).value().trim().to_owned();
                let _ = desktop.update(cx, |this, cx| this.pet_quick_submit(text, cx));
            }
        })
    }

    fn pet_close_quick(&mut self, cx: &mut Context<Self>) {
        if self.pet.view.quick.take().is_some() {
            self.pet_layout_overlay(cx);
        }
    }

    fn pet_quick_submit(&mut self, text: String, cx: &mut Context<Self>) {
        if self.pet.view.quick.is_none() || text.is_empty() {
            return;
        }
        if self.pet_submit_question(&text) {
            self.pet_close_quick(cx);
            self.pet_say(tr("让我想想～").to_owned(), None, BubbleKind::Info);
            self.pet_play_emote("think");
        }
        self.pet_repaint(cx);
    }

    fn pet_wheel(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) -> bool {
        if !(event.modifiers.control || event.modifiers.alt) {
            return false;
        }
        let delta = f32::from(event.delta.pixel_delta(px(20.)).y);
        if delta == 0. {
            return true;
        }
        self.pet_nudge_scale(if delta > 0. { 1.08 } else { 1. / 1.08 }, cx);
        true
    }

    /// Resize right away on screen; persist (and re-sample the art) once the
    /// user stops adjusting.
    fn pet_nudge_scale(&mut self, factor: f32, cx: &mut Context<Self>) {
        self.pet_resize_to(self.pet.meta.scale * factor, cx);
    }

    pub(super) fn pet_resize_to(&mut self, scale: f32, cx: &mut Context<Self>) {
        let scale = ((scale * 100.).round() / 100.).clamp(pet::MIN_SCALE, pet::MAX_SCALE);
        if scale == self.pet.meta.scale {
            return;
        }
        let (old_w, old_h) = self.pet.size();
        self.pet.meta.scale = scale;
        // Grow and shrink around the feet so the pet stays standing where it was.
        let (new_w, new_h) = self.pet.size();
        let (dx, dy) = ((old_w - new_w) / 2., old_h - new_h);
        if self.pet_overlay_active() {
            let unit = self.pet.view.overlay.as_ref().map_or(1., |overlay| overlay.scale);
            let unit = if native::PHYSICAL { unit } else { 1. };
            if let Some([x, y]) = self.settings.display.pet.desktop_spot {
                self.settings.display.pet.desktop_spot = Some([x + dx * unit, y + dy * unit]);
            }
        } else if let Some(pos) = self.pet.view.pos.as_mut() {
            pos.x += dx;
            pos.y += dy;
        }
        self.pet.view.scale_job = Some(cx.spawn(async move |view, cx| {
            cx.background_executor().timer(Duration::from_millis(450)).await;
            let _ = view.update(cx, |this, cx| this.pet_set_scale(scale, cx));
        }));
        self.pet_layout_overlay(cx);
        self.pet_repaint(cx);
    }

    // ---------------------------------------------------------------------
    // In-window surface
    // ---------------------------------------------------------------------

    fn pet_spot(&mut self, pane: Bounds<Pixels>) -> Point<f32> {
        let (w, h) = self.pet.size();
        let (pane_w, pane_h) = (f32::from(pane.size.width), f32::from(pane.size.height));
        let spot = self.pet.view.pos.unwrap_or_else(|| {
            self.settings
                .display
                .pet
                .window_spot
                .map(|[x, y]| point(x * pane_w, y * pane_h))
                .unwrap_or_else(|| point(pane_w - w - 34., pane_h - h - 168.))
        });
        let clamped = point(
            spot.x.clamp(0., (pane_w - w).max(0.)),
            spot.y.clamp(0., (pane_h - h).max(0.)),
        );
        self.pet.view.pos = Some(clamped);
        clamped
    }

    fn pet_remember_spot(&mut self, cx: &mut Context<Self>) {
        let (Some(pos), Some(pane)) = (self.pet.view.pos, self.pet.view.pane.get()) else {
            return;
        };
        let (pane_w, pane_h) = (f32::from(pane.size.width), f32::from(pane.size.height));
        if pane_w > 0. && pane_h > 0. {
            self.settings.display.pet.window_spot = Some([pos.x / pane_w, pos.y / pane_h]);
            self.schedule_save(cx);
        }
    }

    /// Children for the conversation pane: a bounds probe, plus the pet when
    /// it lives in the window.
    pub(super) fn pet_in_window(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let cell = self.pet.view.pane.clone();
        let weak = cx.entity().downgrade();
        let dragging = self.pet.view.drag.is_some() && !self.pet_overlay_active();
        let probe = canvas(
            move |bounds, _, _| cell.set(Some(bounds)),
            move |bounds, _, window, _| {
                if !dragging {
                    return;
                }
                let origin = bounds.origin;
                let moves = weak.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble {
                        let local = event.position - origin;
                        let _ = moves.update(cx, |this, cx| this.pet_drag_to(local, window, cx));
                    }
                });
                let ups = weak.clone();
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                        let _ = ups.update(cx, |this, cx| this.pet_drag_end(window, cx));
                    }
                });
            },
        )
        .absolute()
        .inset_0();
        let mut children = vec![probe.into_any_element()];
        if self.pet_placement() != PetPlacement::Window || !self.pet_visible() {
            return children;
        }
        let Some(pane) = self.pet.view.pane.get() else {
            return children;
        };
        let base = self.pet_spot(pane);
        let [dx, dy] = self.pet.view.pair_shift;
        let spot = point(base.x + dx, base.y + dy);
        let (w, h) = self.pet.size();
        let pane_w = f32::from(pane.size.width);
        let weak = cx.entity().downgrade();
        let on = move |action: PetAction| -> Listener {
            let weak = weak.clone();
            Rc::new(move |window: &mut Window, cx: &mut App| {
                let _ = weak.update(cx, |this, cx| this.pet_dispatch(action.clone(), window, cx));
            })
        };
        let Some(sprite) = sprite(&self.pet) else {
            return children;
        };
        let sprite = sprite
            .id("pet-sprite")
            .absolute()
            .left(px(spot.x))
            .top(px(spot.y))
            .occlude()
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    if event.click_count >= 2 {
                        this.pet.view.drag = None;
                        this.pet_dispatch(PetAction::QuickAsk, window, cx);
                        return;
                    }
                    let Some(pane) = this.pet.view.pane.get() else { return };
                    let local = event.position - pane.origin;
                    let pos = this.pet.view.pos.unwrap_or_default();
                    let [dx, dy] = this.pet.view.pair_shift;let pos=point(pos.x+dx,pos.y+dy);
                    this.pet.view.drag = Some(Drag {
                        grab: point(f32::from(local.x) - pos.x, f32::from(local.y) - pos.y),
                        cursor: None,
                        origin: [pos.x, pos.y],
                        moved: false,
                    });
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.pet_dispatch(PetAction::Menu, window, cx);
                }),
            )
            .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, _, cx| {
                cx.stop_propagation();
                this.pet_files_dropped(paths.paths().to_vec(), cx);
            }))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                if this.pet_wheel(event, cx) {
                    cx.stop_propagation();
                }
            }));
        children.push(sprite.into_any_element());
        for buddy in self.pet_buddy_frames() {
            let (x,y)=self.with_member(&buddy.member, |this|this.pet_pane_buddy_position(&buddy, base.x, base.y, pane_w)).unwrap();
            children.push(buddy_sprite(&buddy,x,y,spot.x+w*0.5,on(PetAction::BuddyPat(buddy.member.clone()))).into_any_element());
        }
        children.extend(badges(self.pet.care.flair, self.pet.care.asleep, self.pet_timer_label().as_deref(), spot.x, spot.y, w, h));
        if self.pet.unread {
            children.push(
                mail_badge()
                    .absolute()
                    .left(px(spot.x + w - 10.))
                    .top(px(spot.y - 2.))
                    .into_any_element(),
            );
        }
        let card_w = 260.;
        let card_left = (spot.x + w / 2. - card_w / 2.).clamp(4., (pane_w - card_w - 4.).max(4.));
        let shift = spot.x + w / 2. - (card_left + card_w / 2.);
        let card = with_tail_shift(shift, || if let Some(quick) = self
            .pet
            .view
            .quick
            .as_ref()
            .filter(|quick| quick.surface == Surface::Window)
        {
            Some(pop(quick_card(self.pet.meta.name(), &quick.input, self.pet_quick_hint(), &on), self.pet.view.pops).into_any_element())
        } else if self.pet.view.menu {
            None
        } else if !self.pet.fun.files.is_empty() {
            Some(pop(files_card(&self.pet_file_names(), &on), self.pet.view.pops).into_any_element())
        } else {
            match self.pet_question() {
                Some(question) => Some(pop(question_card(&question, &on), self.pet.view.pops).into_any_element()),
                None if self.pet.games.invite.is_some() => self.pet.games.invite.as_ref().map(|invite| pop(invite_card(invite, self.pet.meta.name(), &on), self.pet.view.pops).into_any_element()),
                None => self
                    .pet
                    .bubble
                    .as_ref()
                    .map(|bubble| pop(bubble_card(bubble, &on), self.pet.view.pops).into_any_element()),
            }
        });
        if let Some(card) = card {
            children.push(
                div()
                    .absolute()
                    .left(px(card_left))
                    .top(px(0.))
                    .w(px(card_w))
                    .min_h(px((spot.y - 6. - if self.pet.view.actions { ACTION_ROOM } else { 0. }).max(0.)))
                    .flex()
                    .flex_col()
                    .justify_end()
                    .items_center()
                    .child(card)
                    .into_any_element(),
            );
        }
        if self.pet.view.actions || self.pet.view.actions_closing.is_some() {
            children.push(
                action_buttons(action_row(spot, w, h, pane_w), self.pet.view.pops, !self.pet.view.actions, &on)
                    .into_any_element(),
            );
        }
        if self.pet.view.menu {
            let menu_w = 188.;
            let left = if spot.x + w / 2. > pane_w / 2. {
                (spot.x - menu_w - 8.).max(4.)
            } else {
                (spot.x + w + 8.).min(pane_w - menu_w - 4.)
            };
            let top = (spot.y + h - MENU_ROOM + 20.).max(4.);
            children.push(
                div()
                    .absolute()
                    .left(px(left))
                    .top(px(top))
                    .child(pop(
                        menu_card(self.pet.meta.name(), self.pet.meta.scale, &self.settings.display.pet, self.pet_vitals_view(), self.pet.fun.pomodoro.is_some(), PetPlacement::Window, &on),
                        self.pet.view.pops,
                    ))
                    .into_any_element(),
            );
        }
        children
    }

    fn pet_drag_to(&mut self, local: Point<Pixels>, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.pet.view.drag.as_mut() else { return };
        let x = f32::from(local.x) - drag.grab.x;
        let y = f32::from(local.y) - drag.grab.y;
        if !drag.moved && ((x - drag.origin[0]).abs() + (y - drag.origin[1]).abs()) < 4. {
            return;
        }
        drag.moved = true;
        if self.pet_physics_sample(None).is_some() {
            self.pet_stop_routine();
            self.pet.view.pair_shift = [0.; 2];
        }
        self.pet.view.pos = Some(point(x, y));
        self.pet.view.roam.target = None;
        self.pet_repaint(cx);
    }

    fn pet_drag_end(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.pet.view.drag.take() else { return };
        if drag.moved {
            self.pet_remember_spot(cx);
            self.pet.view.roam.rest_until = Some(Instant::now() + Duration::from_secs(6));
        } else {
            self.pet_dispatch(PetAction::Poke, window, cx);
        }
        cx.notify();
    }

    // ---------------------------------------------------------------------
    // Roaming
    // ---------------------------------------------------------------------

    /// Walk a little; returns the row to draw while walking.
    pub(super) fn pet_roam_step(
        &mut self,
        state: PetState,
        now: Instant,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        let still = !self.settings.display.pet.roam
            || self.pet.view.hover_since.is_some()
            || self.pet.view.actions
            || state != PetState::Idle
            || self.pet.view.drag.is_some()
            || self.pet.view.menu
            || self.pet.view.quick.is_some()
            || self.pet.generate.open
            || self.pet.persona.open
            || self.pet.care.asleep
            || self.pet.care.emote.is_some();
        if still {
            self.pet.view.roam.target = None;
            self.pet.view.roam.last = None;
            return None;
        }
        let (left, right, x, speed) = self.pet_floor(window)?;
        let roam = &mut self.pet.view.roam;
        let Some(target) = roam.target else {
            roam.last = None;
            let rest_until = *roam
                .rest_until
                .get_or_insert_with(|| now + Duration::from_millis(pet_roam::rest_ms(&mut Rng::seeded())));
            if now >= rest_until {
                roam.target = pet_roam::next_stroll(&mut roam.rng, left, right, x);
                roam.rest_until = roam
                    .target
                    .is_none()
                    .then(|| now + Duration::from_millis(pet_roam::rest_ms(&mut roam.rng)));
            }
            return None;
        };
        let elapsed = roam
            .last
            .map_or(0., |last| now.duration_since(last).as_secs_f32().min(0.1));
        roam.last = Some(now);
        let step = speed * elapsed;
        let next = if (target - x).abs() <= step {
            roam.target = None;
            roam.rest_until = Some(now + Duration::from_millis(pet_roam::rest_ms(&mut roam.rng)));
            target
        } else {
            x + step * (target - x).signum()
        };
        let right_ward = target > x;
        self.pet_move_x(next, cx);
        let layout = &self.pet.layout;
        Some(
            layout
                .row_index(if right_ward { "running-right" } else { "running-left" })
                .unwrap_or_else(|| layout.state_row(PetState::Run)),
        )
    }

    /// Walkable span, current x and walking speed in the surface's units.
    fn pet_floor(&self, window: &Window) -> Option<(f32, f32, f32, f32)> {
        let (w, _) = self.pet.size();
        if self.pet_overlay_active() {
            let overlay = self.pet.view.overlay.as_ref()?;
            let [x, y] = self.settings.display.pet.desktop_spot?;
            let (left, _, right, _) = native::work_area(x, y)?;
            Some((left, right - w * overlay.scale, x, pet_roam::WALK_SPEED * overlay.scale))
        } else {
            let pane = self.pet.view.pane.get()?;
            let x = self.pet.view.pos?.x;
            let _ = window;
            Some((0., f32::from(pane.size.width) - w, x, pet_roam::WALK_SPEED))
        }
    }

    fn pet_move_x(&mut self, x: f32, cx: &mut Context<Self>) {
        if self.pet_overlay_active() {
            if let Some([_, y]) = self.settings.display.pet.desktop_spot {
                self.settings.display.pet.desktop_spot = Some([x, y]);
                self.pet_layout_overlay(cx);
            }
        } else if let Some(pos) = self.pet.view.pos.as_mut() {
            pos.x = x;
        }
    }

    // ---------------------------------------------------------------------
    // Desktop surface
    // ---------------------------------------------------------------------

    /// Open or close the desktop window to match the placement preference.
    pub(super) fn pet_sync_overlay(&mut self, cx: &mut Context<Self>) {
        let wanted = self.pet_placement() == PetPlacement::Desktop && self.pet_visible();
        match (wanted, self.pet.view.overlay.is_some()) {
            (true, false) if !self.pet.view.opening => self.pet_open_overlay(cx),
            (true, false) => {}
            (false, true) => self.pet_close_overlay(cx),
            _ => self.pet_layout_overlay(cx),
        }
    }

    pub(super) fn pet_close_overlay(&mut self, cx: &mut Context<Self>) {
        self.pet.view.pump_beat = None;
        self.pet_close_companions(cx);
        self.pet_world_reset();
        if let Some(quick) = &self.pet.view.quick
            && quick.surface == Surface::Desktop
        {
            self.pet.view.quick = None;
        }
        if let Some(overlay) = self.pet.view.overlay.take() {
            let _ = overlay
                .handle
                .update(cx, |_, window, _| window.remove_window());
        }
        self.pet.view.passthrough = None;
    }

    fn pet_open_overlay(&mut self, cx: &mut Context<Self>) {
        let (w, h) = self.pet.size();
        let scale = self
            .window_handle
            .update(cx, |_, window, _| window.scale_factor())
            .unwrap_or(1.);
        let spot = self
            .settings
            .display
            .pet
            .desktop_spot
            .and_then(|[x, y]| native::clamp_to_screen(x, y, w * scale, h * scale))
            .or_else(|| native::default_spot(w * scale, h * scale))
            .unwrap_or([200., 200.]);
        self.settings.display.pet.desktop_spot = Some(spot);
        let (win_w, win_h) = (w.max(OVERLAY_MIN_W), h + FULL_ROOM);
        let logical = |value: f32| value / if native::PHYSICAL { scale } else { 1. };
        let origin = point(
            px(logical(spot[0]) - (win_w - w) / 2.),
            px(logical(spot[1]) - (win_h - h)),
        );
        let weak = cx.entity().downgrade();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(origin, size(px(win_w), px(win_h))))),
            titlebar: None,
            focus: false,
            show: true,
            kind: WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            // The pet window is never the active one; without this GPUI caps it
            // at ~30 fps and walking and pop-ins stutter.
            inactive_frame_interval: None,
            window_background: WindowBackgroundAppearance::Transparent,
            #[cfg(target_os = "linux")]
            window_decorations: Some(gpui::WindowDecorations::Client),
            #[cfg(target_os = "linux")]
            app_id: Some("io.github.hejuntt1014.hermes-desktop-lite".into()),
            ..Default::default()
        };
        self.pet.view.opening = true;
        // `open_window` draws the new window synchronously and that draw reads
        // the desktop, so it must run when the desktop isn't being updated.
        App::defer(cx, move |cx| {
            let mut view = None;
            let overlay_desktop = weak.clone();
            let frame = weak.upgrade().and_then(|desktop| desktop.read(cx).pet_overlay_frame());
            let result = cx.open_window(options, |window, cx| {
                let overlay = cx.new(|_| PetOverlay { desktop: overlay_desktop, frame });
                view = Some(overlay.clone());
                native::prepare_overlay(window);
                cx.new(|cx| Root::new(overlay, window, cx).bg(gpui::transparent_black()))
            });
            let _ = weak.update(cx, |this, cx| this.pet_overlay_opened(result, view, scale, cx));
        });
    }

    fn pet_overlay_opened(
        &mut self,
        result: anyhow::Result<WindowHandle<Root>>,
        view: Option<Entity<PetOverlay>>,
        scale: f32,
        cx: &mut Context<Self>,
    ) {
        self.pet.view.opening = false;
        let wanted = self.pet_placement() == PetPlacement::Desktop && self.pet_visible();
        match (result, view) {
            (Ok(handle), Some(_)) if !wanted => {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            }
            (Ok(handle), Some(view)) => {
                let hwnd = handle.update(cx, |_, window, _| native::raw(window)).ok().flatten();
                self.pet.view.overlay = Some(Overlay {
                    handle,
                    view,
                    hwnd,
                    window_origin: [0., 0.],
                    window_size: [0., 0.],
                    scale,
                });
                self.pet.view.passthrough = None;
                self.pet_layout_overlay(cx);
                self.persist(cx);
            }
            (result, _) => {
                let reason = result.err().map(|error| format!("{error:#}")).unwrap_or_default();
                eprintln!("pet overlay failed to open: {reason}");
                self.pet.error = Some(format!("{} {reason}", tr("无法打开桌面宠物窗口，已放回窗口内")).into());
                self.settings.display.pet.placement = PetPlacement::Window;
                self.persist(cx);
            }
        }
    }

    /// Size and place the desktop window: the sprite stays put while the
    /// window grows upward for the bubble or menu.
    /// Height above the sprite that the open card or buttons occupy; only
    /// this band takes clicks, the rest of the window lets them through.
    fn pet_card_room(&self) -> f32 {
        let buttons = if self.pet.view.actions { ACTION_ROOM } else { 0. };
        if self.pet.view.menu {
            MENU_ROOM
        } else if self.pet_question().is_some() || !self.pet.fun.files.is_empty() || self.pet.games.invite.is_some() {
            QUESTION_ROOM + buttons
        } else if self.pet.view.quick.is_some() {
            QUICK_ROOM
        } else if self.pet.bubble.is_some() {
            CARD_ROOM + buttons
        } else {
            buttons
        }
    }

    pub(super) fn pet_layout_overlay(&mut self, cx: &mut Context<Self>) {
        if !self.pet_overlay_active() {
            return;
        }
        let (w, h) = self.pet.size();
        let paired = self.pet_physics_sample(None).is_some();
        // A constant size: resizing on every hover in/out moved the window in
        // two steps (resize, then move) and the pet visibly jumped. Unused
        // space is click-through anyway (see pet_card_room).
        let room = FULL_ROOM;
        let Some([sx, sy]) = self.settings.display.pet.desktop_spot else { return };
        let Some(overlay) = self.pet.view.overlay.as_mut() else { return };
        let scale = overlay
            .handle
            .update(cx, |_, window, _| window.scale_factor())
            .unwrap_or(overlay.scale);
        overlay.scale = scale;
        let (win_w, win_h) = (w.max(OVERLAY_MIN_W) * scale, (h + room) * scale);
        let window_size = [win_w.round(), win_h.round()];
        if overlay.window_size != window_size {
            // Resize through GPUI so the drawing surface follows the window.
            let logical = size(px(window_size[0] / scale), px(window_size[1] / scale));
            let _ = overlay.handle.update(cx, |_, window, _| window.resize(logical));
            overlay.window_size = window_size;
            overlay.window_origin = [f32::NAN, f32::NAN];
        }
        if !native::PHYSICAL {
            return;
        }
        let [dx, dy] = self.pet.view.pair_shift;
        let (sx, sy) = (sx + dx * scale, sy + dy * scale);
        let mut x = sx - (win_w - w * scale) / 2.;
        let mut y = sy - (win_h - h * scale);
        if let Some((left, top, right, _)) = native::work_area(sx, sy) {
            // Near a screen edge the wide card slides inward instead of being
            // cut off; the sprite keeps its spot inside the shifted window.
            x = x.clamp(left, (right - win_w).max(left));
            // High up (on a window near the top): the window slides down and
            // keeps its height, so cards fit under her instead of off screen.
            if y < top {
                y = top;
            }
        }
        let origin = [x.round(), y.round()];
        if overlay.window_origin != origin {
            overlay.window_origin = origin;
            if let Some(hwnd) = overlay.hwnd {
                native::position_window(hwnd, origin, paired);
            }
        }
    }

    pub(super) fn pet_notify_overlay(&mut self, cx: &mut Context<Self>) {
        let Some(overlay) = &self.pet.view.overlay else { return };
        let view = overlay.view.clone();
        let frame = self.pet_overlay_frame();
        let alive = cx.windows().iter().any(|window| window.window_id() == overlay.handle.window_id());
        if !alive {
            // The window went away on its own (Alt+F4): fall back in-window.
            self.pet.view.overlay = None;
            self.settings.display.pet.placement = PetPlacement::Window;
            self.persist(cx);
            cx.notify();
            return;
        }
        view.update(cx, |overlay, cx| {
            overlay.frame = frame;
            cx.notify();
        });
    }

    /// Where the sprite sits inside the overlay window (logical pixels).
    fn pet_overlay_sprite_origin(&self) -> Option<Point<f32>> {
        let overlay = self.pet.view.overlay.as_ref()?;
        let [sx, sy] = self.settings.display.pet.desktop_spot?;
        let [dx, dy] = self.pet.view.pair_shift;
        if native::PHYSICAL {
            Some(point(
                (sx - overlay.window_origin[0]) / overlay.scale + dx,
                (sy - overlay.window_origin[1]) / overlay.scale + dy,
            ))
        } else {
            // Elsewhere the window keeps its open-time size: sprite at the bottom.
            let (w, _) = self.pet.size();
            Some(point((w.max(OVERLAY_MIN_W) - w) / 2. + dx, FULL_ROOM + dy))
        }
    }

    /// The world's clip (screen px) in the sprite's own logical px.
    fn pet_overlay_clip(&self) -> Option<(f32, f32, f32, f32)> {
        let clip = self.pet.world.clip?;
        let [sx, sy] = self.settings.display.pet.desktop_spot?;
        let scale = self.pet.view.overlay.as_ref()?.scale;
        let (w, h) = self.pet.size();
        Some((
            ((clip.left - sx) / scale).clamp(0., w),
            ((clip.right - sx) / scale).clamp(0., w),
            ((clip.top - sy) / scale).clamp(0., h),
            ((clip.bottom - sy) / scale).clamp(0., h),
        ))
    }

    /// What the desktop window draws, copied out so the window never reads
    /// the desktop entity while rendering (Windows may repaint it
    /// synchronously in the middle of a desktop update).
    fn pet_overlay_frame(&self) -> Option<OverlayFrame> {
        if !self.pet_visible() {
            return None;
        }
        let (w, h) = self.pet.size();
        Some(OverlayFrame {
            origin: self.pet_overlay_sprite_origin()?,
            pair_shift: self.pet.view.pair_shift,
            w,
            h,
            art: self.pet.art.clone()?,
            row: self.pet.row,
            frame: self.pet.frame,
            unread: self.pet.unread,
            menu: self.pet.view.menu,
            actions: self.pet.view.actions,
            actions_closing: self.pet.view.actions_closing.is_some(),
            quick: self
                .pet
                .view
                .quick
                .as_ref()
                .filter(|quick| quick.surface == Surface::Desktop)
                .map(|quick| quick.input.clone()),
            bubble: self.pet.bubble.clone(),
            question: self.pet_question(),
            invite: self.pet.games.invite.clone(),
            prefs: self.settings.display.pet.clone(),
            name: self.pet.meta.name().to_owned(),
            scale: self.pet.meta.scale,
            win_w: self.pet.view.overlay.as_ref().map_or(OVERLAY_MIN_W, |overlay| overlay.window_size[0] / overlay.scale),
            win_h: self.pet.view.overlay.as_ref().map_or(0., |overlay| overlay.window_size[1] / overlay.scale),
            pops: self.pet.view.pops,
            main: self.window_handle,
            vitals: self.pet_vitals_view(),
            quick_hint: self.pet_quick_hint(),
            files: self.pet_file_names(),
            timer: self.pet_timer_label(),
            buddies: if native::PHYSICAL {vec![]} else {self.pet_buddy_frames()},
            clip: self.pet_overlay_clip(),
            flair: self.pet.care.flair,
            asleep: self.pet.care.asleep,
        })
    }
}

#[derive(Clone)]
pub(super) struct OverlayFrame {
    buddies: Vec<super::pet_companion::BuddyFrame>,
    origin: Point<f32>,
    pair_shift: [f32; 2],
    w: f32,
    h: f32,
    art: std::sync::Arc<pet::PetArt>,
    row: usize,
    frame: u32,
    unread: bool,
    menu: bool,
    actions: bool,
    actions_closing: bool,
    quick: Option<Entity<InputState>>,
    bubble: Option<Bubble>,
    question: Option<super::pet_question::PetQuestion>,
    invite: Option<super::pet_game_view::Invite>,
    prefs: PetPreferences,
    name: String,
    scale: f32,
    win_w: f32,
    win_h: f32,
    pops: usize,
    main: gpui::AnyWindowHandle,
    vitals: Option<VitalsView>,
    flair: Option<Flair>,
    quick_hint: &'static str,
    asleep: bool,
    files: Vec<SharedString>,
    timer: Option<String>,
    /// The visible part of the sprite (left, right, top, bottom in its own
    /// logical px) while she peeks from behind something.
    clip: Option<(f32, f32, f32, f32)>,
}

impl OverlayFrame {
    fn body(&self, weak: WeakEntity<Desktop>) -> Div {
        let root = div().size_full().relative().font(crate::style::interface_font());
        let origin = self.origin;
        let w = self.w;
        let main = self.main;
        let down_desktop = weak.clone();
        let wheel_desktop = weak.clone();
        let drop_desktop = weak.clone();
        let on = move |action: PetAction| -> Listener {
            let weak = weak.clone();
            Rc::new(move |_: &mut Window, cx: &mut App| {
                let weak = weak.clone();
                let action=action.clone();
                // Deferred: the dispatch may resize this very window, which
                // GPUI can't do while it is still handling the event.
                cx.defer(move |cx| {
                    let _ = main.update(cx, move |_, window, cx| {
                        let _ = weak.update(cx, |this, cx| this.pet_dispatch(action, window, cx));
                    });
                });
            })
        };
        // Peeking from behind a window or the taskbar: only the part out past
        // its edge is drawn (and clickable).
        let (shown_left, shown_right, shown_top, shown_bottom) = self.clip.unwrap_or((0., self.w, 0., self.h));
        let sprite = div()
            .id("pet-overlay-sprite")
            .absolute()
            .left(px(origin.x + shown_left))
            .top(px(origin.y + shown_top))
            .w(px((shown_right - shown_left).max(0.)))
            .h(px((shown_bottom - shown_top).max(0.)))
            .overflow_hidden()
            .child(sprite_cell(&self.art, self.row, self.frame, self.w, self.h).absolute().left(px(-shown_left)).top(px(-shown_top)))
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, move |event: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                let double = event.click_count >= 2;
                let desktop = down_desktop.clone();
                cx.defer(move |cx| {
                    let _ = main.update(cx, move |_, main_window, cx| {
                        let _ = desktop.update(cx, |this, cx| {
                            if double {
                                this.pet.view.drag = None;
                                this.pet_dispatch(PetAction::QuickAsk, main_window, cx);
                            } else {
                                this.pet_begin_desktop_drag(cx);
                            }
                        });
                    });
                });
                if !double && !native::PHYSICAL {
                    window.start_window_move();
                }
            })
            .on_mouse_down(MouseButton::Right, {
                let on = on.clone();
                move |_: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    on(PetAction::Menu)(window, cx);
                }
            })
            .on_scroll(move |event: &ScrollEvent, _, cx| {
                let event = event.clone();
                let desktop = wheel_desktop.clone();
                cx.defer(move |cx| {
                    let _ = desktop.update(cx, |this, cx| this.pet_wheel(&event, cx));
                });
            })
            .on_drop(move |paths: &gpui::ExternalPaths, _, cx| {
                let paths = paths.paths().to_vec();
                let desktop = drop_desktop.clone();
                cx.defer(move |cx| {
                    let _ = main.update(cx, move |_, _, cx| {
                        let _ = desktop.update(cx, |this, cx| this.pet_files_dropped(paths, cx));
                    });
                });
            });
        // Hidden behind something: her little floating marks hide with her.
        let marks = if self.clip.is_some() { Vec::new() } else { badges(self.flair, self.asleep, self.timer.as_deref(), origin.x, origin.y, w, self.h) };
        let mut root = root.child(sprite).children(marks);
        for buddy in &self.buddies {
            let (x,y)=buddy.position(origin.x-self.pair_shift[0],origin.y-self.pair_shift[1],w,self.win_w);
            root=root.child(buddy_sprite(buddy,x,y,origin.x+w*0.5,on(PetAction::BuddyPat(buddy.member.clone()))));
        }
        if self.unread {
            root = root.child(mail_badge().absolute().left(px(origin.x + w - 10.)).top(px(origin.y - 2.)));
        }
        // Cards centre on the pet (so the tail points at her) and slide in only
        // as far as they must to stay on screen near an edge. A speech bubble
        // is usually narrow, so it stays right above her head.
        let card_w = match &self.bubble {
            Some(bubble) if !self.menu && self.quick.is_none() && self.files.is_empty() && self.question.is_none() && self.invite.is_none() => bubble_width(&bubble.text),
            _ => OVERLAY_MIN_W,
        }
        .min(self.win_w);
        let center = origin.x + w / 2.;
        let region_left = (center - card_w / 2.).clamp(0., (self.win_w - card_w).max(0.));
        let region_w = card_w;
        let shift = center - (region_left + card_w / 2.);
        let above = origin.y - 6. - if self.actions { ACTION_ROOM } else { 0. };
        let below = cards_below(origin.y, self.h, self.win_h, self.actions);
        let region = if below {
            div().absolute().top(px(origin.y + self.h + 4.)).h(px((self.win_h - origin.y - self.h - 4.).max(0.))).flex().flex_col().justify_start()
        } else {
            div().absolute().top_0().h(px(above.max(0.))).flex().flex_col().justify_end()
        }
        .left(px(region_left))
        .w(px(region_w))
        .items_center();
        if self.actions || self.actions_closing {
            root = root.child(
                action_buttons(action_row(origin, w, self.h, self.win_w), self.pops, !self.actions, &on),
            );
        }
        if self.menu {
            root = root.child(region.child(with_tail_shift(shift, || pop(menu_card(&self.name, self.scale, &self.prefs, self.vitals, self.timer.is_some(), PetPlacement::Desktop, &on), self.pops))));
        } else if let Some(quick) = &self.quick {
            root = root.child(region.child(with_tail_shift(shift, || pop(quick_card(&self.name, quick, self.quick_hint, &on), self.pops))));
        } else if !self.files.is_empty() {
            root = root.child(region.child(with_tail_shift(shift, || pop(files_card(&self.files, &on), self.pops))));
        } else if let Some(question) = &self.question {
            root = root.child(region.child(with_tail_shift(shift, || pop(question_card(question, &on), self.pops))));
        } else if let Some(invite) = &self.invite {
            root = root.child(region.child(with_tail_shift(shift, || pop(invite_card(invite, &self.name, &on), self.pops))));
        } else if let Some(bubble) = &self.bubble {
            root = root.child(region.child(with_tail_shift(shift, || pop(bubble_card(bubble, &on), self.pops))));
        }
        root
    }
}

impl Desktop {

    fn pet_begin_desktop_drag(&mut self, cx: &mut Context<Self>) {
        let Some(origin) = self.settings.display.pet.desktop_spot else { return };
        let scale=self.pet.view.overlay.as_ref().map_or(1.,|o|o.scale);
        let origin=[origin[0]+self.pet.view.pair_shift[0]*scale,origin[1]+self.pet.view.pair_shift[1]*scale];
        self.pet.view.drag = Some(Drag {
            grab: point(0., 0.),
            cursor: native::cursor(),
            origin,
            moved: false,
        });
        self.pet.view.roam.target = None;
        // Poll the drag quickly from the next tick on.
        self.pet_sync_clock(cx);
    }

    /// Desktop drags are driven by polling the cursor so a fast fling that
    /// outruns the window still follows. Returns a fast tick while dragging.
    fn pet_desktop_drag_step(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Duration> {
        if !self.pet_overlay_active() {
            return None;
        }
        let drag = self.pet.view.drag.as_mut()?;
        let (Some(start), Some(now)) = (drag.cursor, native::cursor()) else {
            if !native::left_down() {
                self.pet.view.drag = None;
            }
            return None;
        };
        let (dx, dy) = ((now.0 - start.0) as f32, (now.1 - start.1) as f32);
        let lifted = !drag.moved && dx.abs() + dy.abs() >= 4.;
        if lifted {
            drag.moved = true;
        }
        let moved = drag.moved;
        let origin = drag.origin;
        if lifted && self.pet_world_active() {
            self.pet.view.pair_shift = [0.; 2];
            self.pet_world_lift();
        }
        if moved {
            self.settings.display.pet.desktop_spot = Some([origin[0] + dx, origin[1] + dy]);
            self.pet_world_drag_sample(now.0 as f32, now.1 as f32);
            self.pet_layout_overlay(cx);
        }
        if !native::left_down() {
            self.pet.view.drag = None;
            if moved {
                let (w, h) = self.pet.size();
                let scale = self.pet.view.overlay.as_ref().map_or(1., |overlay| overlay.scale);
                if let Some([x, y]) = self.settings.display.pet.desktop_spot
                    && let Some(spot) = native::clamp_to_screen(x, y, w * scale, h * scale)
                {
                    self.settings.display.pet.desktop_spot = Some(spot);
                    self.pet_layout_overlay(cx);
                }
                self.pet.view.roam.rest_until = Some(Instant::now() + Duration::from_secs(6));
                if self.pet_world_active() {
                    // Let go: she flies off with the throw and lands somewhere.
                    self.pet_world_drop();
                }
                self.schedule_save(cx);
            } else {
                self.pet_dispatch(PetAction::Poke, window, cx);
            }
            return None;
        }
        Some(DRAG_TICK)
    }

    /// Windows: let clicks fall through the overlay everywhere except the
    /// painted sprite and its open cards.
    pub(super) fn pet_hover_passthrough(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Duration> {
        if let Some(fast) = self.pet_desktop_drag_step(window, cx) {
            self.pet_set_passthrough(false);
            return Some(fast);
        }
        if !self.pet_overlay_active() || !native::PHYSICAL {
            return None;
        }
        let overlay = self.pet.view.overlay.as_ref()?;
        let cursor = native::cursor()?;
        let overlay_h = overlay.window_size[1] / overlay.scale;
        let overlay_w = overlay.window_size[0] / overlay.scale;
        let local = point(
            (cursor.0 as f32 - overlay.window_origin[0]) / overlay.scale,
            (cursor.1 as f32 - overlay.window_origin[1]) / overlay.scale,
        );
        let inside = local.x >= 0.
            && local.y >= 0.
            && local.x < overlay.window_size[0] / overlay.scale
            && local.y < overlay.window_size[1] / overlay.scale;
        let origin = self.pet_overlay_sprite_origin()?;
        // A click anywhere else on screen dismisses the menu or quick-ask,
        // like any popup; the overlay never hears those clicks itself.
        if !inside && (self.pet.view.menu || self.pet.view.quick.is_some()) && native::left_clicked() {
            self.pet_dispatch(PetAction::Dismiss, window, cx);
        }
        let card_open = self.pet.view.menu
            || !self.pet.fun.files.is_empty()
            || self.pet_question().is_some()
            || self.pet.view.quick.is_some()
            || self.pet.bubble.is_some()
            || self.pet.games.invite.is_some();
        let band = self.pet_card_room();
        let (w, h) = self.pet.size();
        let cards_under = cards_below(origin.y, h, overlay_h, self.pet.view.actions);
        // The card's real span: centred on her, slid back on screen near an
        // edge (the same rule the window draws it with).
        let lone_bubble = !self.pet.view.menu
            && self.pet.view.quick.is_none()
            && self.pet.fun.files.is_empty()
            && self.pet_question().is_none()
            && self.pet.games.invite.is_none();
        let card_w = match &self.pet.bubble {
            Some(bubble) if lone_bubble => bubble_width(&bubble.text),
            _ => OVERLAY_MIN_W,
        }
        .min(overlay_w);
        let card_left = (origin.x + w / 2. - card_w / 2.).clamp(0., (overlay_w - card_w).max(0.));
        let buddy_hit=!native::PHYSICAL && self.pet_buddy_frames().iter().any(|b|{
            let (x,y)=b.position(origin.x-self.pet.view.pair_shift[0],origin.y-self.pet.view.pair_shift[1],w,overlay_w);
            let (u,v)=((local.x-x)/b.size,(local.y-y)/b.size);
            (0.0..1.).contains(&u) && (0.0..1.).contains(&v) && b.art.opaque_at(b.row(b.facing_left),b.frame,u*b.art.cell_w as f32,v*b.art.cell_h as f32)
        });
        let on_actions = self.pet.view.actions && action_row(origin, w, h, overlay_w).contains(&local);
        let interactive = inside
            && (on_actions || buddy_hit || (card_open
                && if cards_under { local.y >= origin.y + h && local.y < origin.y + h + band } else { local.y < origin.y && local.y >= origin.y - band }
                && local.x >= card_left
                && local.x < card_left + card_w)
                || self.pet.art.as_ref().is_some_and(|art| {
                    // Not the part hidden behind a window while she peeks.
                    let (x, y) = (local.x - origin.x, local.y - origin.y);
                    if self.pet_overlay_clip().is_some_and(|(left, right, top, bottom)| x < left || x >= right || y < top || y >= bottom) {
                        return false;
                    }
                    let device = art.cell_w as f32 / self.pet.size().0.max(1.);
                    art.opaque_at(
                        self.pet.row,
                        self.pet.frame,
                        (local.x - origin.x) * device,
                        (local.y - origin.y) * device,
                    )
                }));
        self.pet_set_passthrough(!interactive);
        Some(HOVER_TICK)
    }

    fn pet_set_passthrough(&mut self, through: bool) {
        if self.pet.view.passthrough == Some(through) {
            return;
        }
        let Some(overlay) = &self.pet.view.overlay else { return };
        if let Some(hwnd) = overlay.hwnd {
            native::passthrough(hwnd, through);
            self.pet.view.passthrough = Some(through);
        }
    }
}

/// Root view of the desktop pet window; all state lives in `Desktop`.
pub(super) struct PetOverlay {
    desktop: WeakEntity<Desktop>,
    frame: Option<OverlayFrame>,
}

impl Render for PetOverlay {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        match &self.frame {
            Some(frame) => frame.body(self.desktop.clone()),
            None => div(),
        }
    }
}

// -------------------------------------------------------------------------
// Shared builders
// -------------------------------------------------------------------------

/// One frame of a sheet: a clipped window onto the single sheet texture.
/// The texture is stretched exactly over the whole grid: the default
/// "contain" would keep its own aspect ratio, and the tiny difference from
/// the rounded on-screen cell adds up over dozens of rows (learned moves sit
/// below the sheet) until a neighbouring row's feet show above her head.
pub(super) fn sprite_cell(art: &pet::PetArt, row: usize, frame: u32, w: f32, h: f32) -> Div {
    let (page, row) = art.page(row);
    let col = frame.min(page.cols - 1);
    div()
        .w(px(w))
        .h(px(h))
        .flex_none()
        .relative()
        .overflow_hidden()
        .child(
            img(page.image.clone())
                .absolute()
                .left(px(-(col as f32) * w))
                .top(px(-(row as f32) * h))
                .w(px(w * page.cols as f32))
                .h(px(h * page.rows as f32))
                .object_fit(ObjectFit::Fill),
        )
}

fn buddy_sprite(b:&super::pet_companion::BuddyFrame,x:f32,y:f32,owner_center:f32,pat:Listener)->impl IntoElement {
    div().id(SharedString::from(format!("buddy-{}",b.member))).absolute().left(px(x)).top(px(y)).size(px(b.size)).cursor_pointer()
        .child(sprite_cell(&b.art,b.row(b.facing_left),b.frame,b.size,b.size))
        .children(b.pane_ball_at(x,owner_center,6.).map(|(bx,by)| div().absolute().size(px(12.)).rounded_full().bg(gpui::rgb(0xed9aaf)).border_2().border_color(gpui::rgb(0xd47994))
            .left(px(bx)).top(px(by))))
        .children(b.treat_at(b.facing_left).map(|(x,y)|super::pet_companion::treat(x,y,b.size)))
        .on_click(on_click(&pat))
}

fn sprite(pet: &PetRuntime) -> Option<Div> {
    let (w, h) = pet.size();
    Some(sprite_cell(pet.art.as_ref()?, pet.row, pet.frame, w, h))
}

/// The live pet fitted into a square box (settings preview).
pub(super) fn sprite_preview(pet: &PetRuntime, side: f32) -> Option<Div> {
    let art = pet.art.as_ref()?;
    let aspect = pet.layout.frame_w as f32 / pet.layout.frame_h.max(1) as f32;
    let (w, h) = if aspect >= 1. { (side, side / aspect) } else { (side * aspect, side) };
    Some(
        div()
            .size(px(side))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .child(sprite_cell(art, pet.row, pet.frame, w, h)),
    )
}

// -------------------------------------------------------------------------
// Cartoon UI kit: everything around the pet speaks the sprite's language:
// chunky ink outlines, hard offset shadows (no blur), warm parchment fills
// and a pixel-stepped speech tail, so menus read as part of a game rather
// than as app popups.
// -------------------------------------------------------------------------

const INK: u32 = 0x6b4630;
const PAPER_HOVER: u32 = 0xffe1a8;
const ACCENT: u32 = 0xf6b65a;
/// Soft caramel outline and warm drop shadow: cartoon shapes without heavy black ink.
const OUTLINE: u32 = 0xd9a46a;
const SHADOW: u32 = 0xe9c999;

fn hard_shadow(depth: f32) -> Vec<gpui::BoxShadow> {
    vec![gpui::BoxShadow {
        color: fixed(SHADOW).into(),
        offset: point(px(0.), px(depth)),
        blur_radius: px(0.),
        spread_radius: px(0.),
        inset: false,
    }]
}

/// Parchment panel with an ink outline and a hard drop shadow.
fn panel() -> Div {
    div()
        .rounded(px(16.))
        .bg(gpui::linear_gradient(
            180.,
            gpui::linear_color_stop(fixed(0xfffcf6), 0.),
            gpui::linear_color_stop(fixed(0xfff0dc), 1.),
        ))
        .border_1()
        .border_color(fixed(0xf3d9b5))
        .shadow(soft_shadow())
        .text_size(px(12.5))
        .text_color(fixed(INK))
}


fn mail_badge() -> Div {
    div()
        .size(px(16.))
        .rounded_full()
        .bg(fixed(0xff6b4a))
        .border_2()
        .border_color(fixed(OUTLINE))
        .shadow(hard_shadow(2.))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(9.))
        .text_color(fixed(0xffffff))
        .font_weight(gpui::FontWeight::BLACK)
        .child("!")
}

/// Too little room over her head (she is high up on the screen) and more
/// under her feet: cards open below her instead.
fn cards_below(origin_y: f32, h: f32, win_h: f32, actions: bool) -> bool {
    let above = origin_y - 6. - if actions { ACTION_ROOM } else { 0. };
    let under = win_h - origin_y - h - 4.;
    above < 90. && under > above
}

/// Roughly how wide a speech bubble draws: badge, close button and padding
/// around the text, wrapping at the card's 250 px.
fn bubble_width(text: &str) -> f32 {
    let text_w: f32 = text.chars().map(|c| if c.is_ascii() { 7.6 } else { 14.5 }).sum();
    (text_w + 76.).min(250.)
}

fn bubble_card(bubble: &Bubble, on: &impl Fn(PetAction) -> Listener) -> Stateful<Div> {
    let (badge, color) = match bubble.kind {
        BubbleKind::Waiting => ("?", 0xf59e0b),
        BubbleKind::Failed => ("!", 0xef4444),
        BubbleKind::Done => ("✓", 0x22c55e),
        BubbleKind::Answer => ("A", 0xe2725b),
        BubbleKind::Info | BubbleKind::Performance => ("♪", 0x3b82f6),
    };
    div()
        .id("pet-bubble")
        .occlude()
        .flex()
        .flex_col()
        .items_center()
        .cursor_pointer()
        .on_click(on_click(&on(PetAction::Activate)))
        .child(
            panel()
                .max_w(px(250.))
                .pl_2()
                .pr_1()
                .py(px(7.))
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .size(px(20.))
                        .flex_none()
                        .rounded_full()
                        .bg(fixed(color))
                        .border_2()
                        .border_color(fixed(0xffffff))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(11.))
                        .font_weight(gpui::FontWeight::BLACK)
                        .text_color(fixed(0xffffff))
                        .child(badge),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .line_height(px(17.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(bubble.text.clone()),
                )
                .child(
                    div()
                        .id("pet-bubble-close")
                        .flex_none()
                        .size(px(18.))
                        .rounded(px(4.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(fixed(0x9a7b62))
                        .hover(|style| style.bg(fixed(PAPER_HOVER)).text_color(fixed(INK)))
                        .child("✕")
                        .on_click(on_click(&on(PetAction::CloseBubble))),
                ),
        )
        .child(soft_tail())
}

fn quick_card(name: &str, input: &Entity<InputState>, hint: &'static str, on: &impl Fn(PetAction) -> Listener) -> Stateful<Div> {
    let close = on(PetAction::Dismiss);
    div()
        .id("pet-quick")
        .occlude()
        .on_mouse_down_out(dismiss_on_click(on))
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape" {
                cx.stop_propagation();
                close(window, cx);
            }
        })
        .flex()
        .flex_col()
        .items_center()
        .child(
            panel()
                .w(px(264.))
                .p_2()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .font_weight(gpui::FontWeight::BOLD)
                        .child(crate::i18n::format_text!("问问 {name}", "Ask {name}")),
                )
                .child(
                    div()
                        .rounded(px(6.))
                        .border_2()
                        .border_color(fixed(0xf0cfa0))
                        .bg(fixed(0xffffff))
                        .child(Input::new(input).small().appearance(false)),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(fixed(0x8a6a50))
                        .child(hint),
                ),
        )
        .child(soft_tail())
}

/// Warm cocoa text: readable, never black.
const COCOA: u32 = 0x7a4e2d;
const COCOA_SOFT: u32 = 0xb08562;
const CORAL: u32 = 0xe2725b;
const PEACH: u32 = 0xffead2;

fn soft_shadow() -> Vec<gpui::BoxShadow> {
    vec![
        gpui::BoxShadow {
            color: gpui::rgba(0xc98a4f40).into(),
            offset: point(px(0.), px(8.)),
            blur_radius: px(20.),
            spread_radius: px(0.),
            inset: false,
        },
        gpui::BoxShadow {
            color: gpui::rgba(0xe9c99980).into(),
            offset: point(px(0.), px(2.)),
            blur_radius: px(0.),
            spread_radius: px(0.),
            inset: false,
        },
    ]
}

/// The pet's own card: name tag, an action bar of big round buttons for the
/// things you do most, cute switches, a size stepper and quiet footer links.
fn menu_card(
    name: &str,
    scale: f32,
    prefs: &PetPreferences,
    vitals: Option<VitalsView>,
    focusing: bool,
    here: PetPlacement,
    on: &impl Fn(PetAction) -> Listener,
) -> Stateful<Div> {
    let action = |id: &'static str, icon: &'static str, label: &'static str, color: u32, action: PetAction| {
        div()
            .id(id)
            .w(px(64.))
            .py(px(6.))
            .rounded(px(14.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(5.))
            .cursor_pointer()
            .hover(|style| style.bg(fixed(PEACH)))
            .child(
                div()
                    .size(px(38.))
                    .rounded_full()
                    .bg(fixed(color))
                    .border_2()
                    .border_color(fixed(0xffffff))
                    .shadow(vec![gpui::BoxShadow {
                        color: gpui::rgba(0xc98a4f55).into(),
                        offset: point(px(0.), px(3.)),
                        blur_radius: px(6.),
                        spread_radius: px(0.),
                        inset: false,
                    }])
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(super::view::svg_symbol(icon, 17., 0xffffff)),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(fixed(COCOA))
                    .whitespace_nowrap()
                    .max_w(px(60.))
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(label),
            )
            .on_click(on_click(&on(action)))
    };
    let switch = |enabled: bool| {
        div()
            .w(px(32.))
            .h(px(18.))
            .p(px(2.))
            .rounded_full()
            .bg(fixed(if enabled { 0x8fd19e } else { 0xeadccb }))
            .flex()
            .when(enabled, |track| track.justify_end())
            .child(
                div().size(px(14.)).rounded_full().bg(fixed(0xffffff)).shadow(vec![gpui::BoxShadow {
                    color: gpui::rgba(0x7a4e2d33).into(),
                    offset: point(px(0.), px(1.)),
                    blur_radius: px(2.),
                    spread_radius: px(0.),
                    inset: false,
                }]),
            )
    };
    let row = |id: &'static str, label: &'static str| {
        div()
            .id(id)
            .h(px(32.))
            .px(px(10.))
            .rounded(px(10.))
            .flex()
            .items_center()
            .gap_2()
            .text_color(fixed(COCOA))
            .child(div().flex_1().font_weight(gpui::FontWeight::MEDIUM).child(label))
    };
    let toggle = |id: &'static str, label: &'static str, enabled: bool, act: PetAction| {
        row(id, label)
            .cursor_pointer()
            .hover(|style| style.bg(fixed(PEACH)))
            .child(switch(enabled))
            .on_click(on_click(&on(act)))
    };
    let step = |id: &'static str, glyph: &'static str, act: PetAction| {
        div()
            .id(id)
            .size(px(22.))
            .rounded_full()
            .bg(fixed(PEACH))
            .flex()
            .items_center()
            .justify_center()
            .text_color(fixed(COCOA))
            .font_weight(gpui::FontWeight::BOLD)
            .cursor_pointer()
            .hover(|style| style.bg(fixed(0xffd7a8)))
            .child(glyph)
            .on_click(on_click(&on(act)))
    };
    let link = |id: &'static str, label: &'static str, act: PetAction| {
        div()
            .id(id)
            .px(px(8.))
            .py(px(3.))
            .rounded_full()
            .text_size(px(11.))
            .text_color(fixed(COCOA_SOFT))
            .cursor_pointer()
            .hover(|style| style.bg(fixed(PEACH)).text_color(fixed(COCOA)))
            .child(label)
            .on_click(on_click(&on(act)))
    };
    let (place_icon, place_label, other) = match here {
        PetPlacement::Window => (crate::icons::DESKTOP, short("去桌面", "Desktop"), PetPlacement::Desktop),
        PetPlacement::Desktop => (crate::icons::SIDEBAR_LEFT, short("回窗口", "Window"), PetPlacement::Window),
    };
    div()
        .id("pet-menu")
        .occlude()
        .on_mouse_down_out(dismiss_on_click(on))
        .flex()
        .flex_col()
        .items_center()
        .child(
            div()
                .w(px(224.))
                .p(px(8.))
                .rounded(px(18.))
                .bg(gpui::linear_gradient(
                    180.,
                    gpui::linear_color_stop(fixed(0xfffcf6), 0.),
                    gpui::linear_color_stop(fixed(0xfff0dc), 1.),
                ))
                .border_1()
                .border_color(fixed(0xf3d9b5))
                .shadow(soft_shadow())
                .text_size(px(12.5))
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .px(px(6.))
                        .pt(px(2.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(super::view::svg_symbol(crate::icons::PET, 14., CORAL))
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(13.5))
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(fixed(CORAL))
                                .text_ellipsis()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(name.to_owned()),
                        )
                        .children(vitals.map(level_chip)),
                )
                .children(vitals.map(vitals_panel))
                .child(
                    div()
                        .py(px(2.))
                        .flex()
                        .justify_between()
                        .child(action("pet-menu-open", crate::icons::DISCUSSION, short("打开会话", "Chat"), 0x7cc6e8, PetAction::Activate))
                        .child(action("pet-menu-ask", crate::icons::QUESTION, short("快速提问", "Ask"), 0xf6b65a, PetAction::QuickAsk))
                        .child(action("pet-menu-place", place_icon, place_label, 0x9ad07f, PetAction::Placement(other))),
                )
                .child(
                    div()
                        .py(px(2.))
                        .flex()
                        .justify_between()
                        .child(action("pet-menu-feed", crate::icons::PET_FISH, short("喂食", "Feed"), 0xb5e48c, PetAction::Feed))
                        .child(action("pet-menu-focus", crate::icons::CLOCK, if focusing { short("停止专注", "Stop") } else { short("番茄钟", "Focus") }, 0xf28b82, PetAction::Pomodoro))
                        .child(action("pet-menu-clip", crate::icons::CLIPBOARD, short("问剪贴板", "Clipboard"), 0xb39ddb, PetAction::Clipboard)),
                )
                .child(div().h(px(1.)).mx(px(8.)).bg(fixed(0xf1dcc0)))
                .child(toggle("pet-menu-bubbles", tr("显示气泡"), prefs.bubbles, PetAction::Bubbles))
                .child(
                    row("pet-menu-size", tr("大小"))
                        .child(step("pet-menu-shrink", "−", PetAction::Shrink))
                        .child(
                            div()
                                .w(px(38.))
                                .flex()
                                .justify_center()
                                .text_size(px(11.5))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(format!("{:.0}%", scale * 100.)),
                        )
                        .child(step("pet-menu-grow", "+", PetAction::Grow)),
                )
                .child(div().h(px(1.)).mx(px(8.)).bg(fixed(0xf1dcc0)))
                .child(
                    div()
                        .flex()
                        .justify_center()
                        .gap_1()
                        .flex_wrap()
                        .child(link("pet-menu-games", tr("一起玩"), PetAction::Games))
                        .child(link("pet-menu-persona", tr("设定"), PetAction::Persona))
                        .when(prefs.brain.enabled, |links| links.child(link("pet-menu-brain", tr("聊聊天"), PetAction::Brain)))
                        .child(link("pet-menu-gallery", tr("换宠物"), PetAction::Gallery))
                        .child(link("pet-menu-generate", tr("生成宠物"), PetAction::Generate))
                        .child(link("pet-menu-hide", tr("隐藏"), PetAction::Hide)),
                ),
        )
        .child(soft_tail())
}

/// Floating badges over the sprite at `(x, y)` sized `w`×`h`.
fn badges(flair: Option<Flair>, asleep: bool, timer: Option<&str>, x: f32, y: f32, w: f32, h: f32) -> Vec<AnyElement> {
    let mut out = Vec::new();
    if let Some(timer) = timer {
        out.push(
            div()
                .absolute()
                .left(px(x + w / 2. - 40.))
                .top(px(y + h * HEAD_INSET - 24.))
                .w(px(80.))
                .flex()
                .justify_center()
                .child(
                    div()
                        .px(px(8.))
                        .py(px(2.))
                        .rounded_full()
                        .bg(fixed(0xfff4e6))
                        .border_1()
                        .border_color(fixed(0xf3d9b5))
                        .shadow(soft_shadow())
                        .text_size(px(11.5))
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(fixed(COCOA))
                        .child(timer.to_owned()),
                )
                .into_any_element(),
        );
    }
    if let Some(flair) = flair {
        out.push(
            div()
                .absolute()
                .left(px(x + w / 2. - 14.))
                .top(px(y + h * 0.1))
                .w(px(28.))
                .flex()
                .justify_center()
                .child(flair_badge(flair))
                .into_any_element(),
        );
    }
    if asleep {
        out.push(
            div()
                .absolute()
                .left(px(x + w * 0.68))
                .top(px(y + h * 0.06))
                .child(sleep_badge())
                .into_any_element(),
        );
    }
    out
}

/// "Lv2 熟悉" with a heart, beside the pet's name.
fn level_chip(vitals: VitalsView) -> Div {
    div()
        .flex_none()
        .px(px(7.))
        .py(px(1.))
        .rounded_full()
        .bg(fixed(0xffe3e8))
        .text_size(px(10.5))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(fixed(0xd04a6b))
        .whitespace_nowrap()
        .child(if vitals.asleep {
            format!("Zz · Lv{}", vitals.level)
        } else {
            format!("♥ Lv{} {}", vitals.level, vitals.level_name)
        })
}

/// Four small needs bars and the snack stash.
fn vitals_panel(vitals: VitalsView) -> Div {
    let bar = |label: &'static str, value: f32, shown: String, color: u32| {
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(3.))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_size(px(10.5))
                    .text_color(fixed(COCOA_SOFT))
                    .child(label)
                    .child(shown),
            )
            .child(
                div().h(px(6.)).rounded_full().bg(fixed(0xf3e4cf)).child(
                    div()
                        .h_full()
                        .w(gpui::relative(value.clamp(0.04, 1.)))
                        .rounded_full()
                        .bg(fixed(color)),
                ),
            )
    };
    div()
        .mx(px(4.))
        .p(px(8.))
        .rounded(px(12.))
        .bg(fixed(0xfff7ec))
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .flex()
                .gap(px(10.))
                .child(bar(short("饱腹", "Full"), vitals.fullness, format!("{:.0}", vitals.fullness * 100.), 0xf6a54a))
                .child(bar(short("心情", "Mood"), vitals.mood, format!("{:.0}", vitals.mood * 100.), 0xf07aa0)),
        )
        .child(
            div()
                .flex()
                .gap(px(10.))
                .child(bar(short("精力", "Energy"), vitals.energy, format!("{:.0}", vitals.energy * 100.), 0x6cc3a8))
                .child(bar(
                    short("好感", "Bond"),
                    vitals.progress,
                    match vitals.next_level {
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
                .gap(px(8.))
                .text_size(px(11.))
                .text_color(fixed(COCOA))
                .children(crate::pet_life::TREATS.into_iter().zip(vitals.treats).filter(|(treat, count)| *count > 0 || *treat == crate::pet_life::Treat::Fish).map(|(treat, count)| {
                    div().flex().items_center().gap(px(2.)).child(treat_icon(treat, 13.)).child(format!("{count}"))
                })),
        )
}

/// A treat's picture: the fish has its own drawing, the rest are emoji.
fn treat_icon(treat: crate::pet_life::Treat, size: f32) -> gpui::AnyElement {
    match treat {
        crate::pet_life::Treat::Fish => super::view::svg_symbol(crate::icons::PET_FISH, size, 0x5aa6c8).into_any_element(),
        other => div().text_size(px(size)).line_height(px(size + 2.)).child(other.emoji()).into_any_element(),
    }
}

/// A little symbol that floats up from the pet's head and fades: a heart
/// when petted or fed, a fish when it earns a snack, a puff when annoyed.
fn flair_badge(flair: Flair) -> gpui::AnimationElement<Div> {
    let (glyph, color) = match flair.kind {
        FlairKind::Heart => ("♥", 0xf0567a),
        FlairKind::Snack(_) => ("+", 0x3d8fb8),
        FlairKind::Angry => ("!!", 0xe2563b),
    };
    div()
        .flex()
        .items_center()
        .text_size(px(18.))
        .font_weight(gpui::FontWeight::BLACK)
        .text_color(fixed(color))
        .child(glyph)
        .when_some(match flair.kind {
            FlairKind::Snack(treat) => Some(treat),
            _ => None,
        }, |badge, treat| badge.child(treat_icon(treat, 16.)))
        .with_animation(
            ("pet-flair", flair.seq),
            gpui::Animation::new(Duration::from_millis(1250)),
            |badge, t| {
                let rise = spring(t.min(1.)) * 22.;
                badge.mt(px(-rise)).opacity((1.4 - t * 1.4).clamp(0., 1.))
            },
        )
}

/// "z Z z" drifting above a sleeping pet.
fn sleep_badge() -> gpui::AnimationElement<Div> {
    div()
        .text_size(px(14.))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(fixed(0x8aa0c8))
        .child("z Z")
        .with_animation(
            "pet-sleep",
            gpui::Animation::new(Duration::from_millis(2400)).repeat(),
            |badge, t| {
                let wave = (t * std::f32::consts::TAU).sin();
                badge.mt(px(-6. * t)).ml(px(wave * 3.)).opacity(0.35 + 0.65 * (1. - (t - 0.5).abs() * 2.))
            },
        )
}

thread_local! {
    /// How far the pet sits from the middle of the card being built, so the
    /// tail keeps pointing at her when the card is pushed in from a screen
    /// or pane edge.
    static TAIL_SHIFT: Cell<f32> = const { Cell::new(0.) };
}

/// Build cards with their tail shifted `shift` px toward the pet.
fn with_tail_shift<T>(shift: f32, build: impl FnOnce() -> T) -> T {
    TAIL_SHIFT.with(|tail| tail.set(shift.clamp(-104., 104.)));
    let built = build();
    TAIL_SHIFT.with(|tail| tail.set(0.));
    built
}

/// Speech tail for the soft card, pointing down at the pet.
fn soft_tail() -> Div {
    let shift = TAIL_SHIFT.with(Cell::get);
    div()
        .flex()
        .flex_col()
        .items_center()
        .relative()
        .left(px(shift))
        .mt(px(-1.))
        .children([14., 10., 6., 2.].into_iter().map(|width: f32| {
            div().w(px(width)).h(px(3.)).bg(fixed(0xfff0dc))
        }))
}

/// Native window control for the desktop pet. Windows gets real
/// click-through and pixel-exact placement; elsewhere the window manager
/// owns placement and the pet simply sits in a small transparent window.
#[cfg(windows)]
pub(super) mod native {
    use gpui::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::{
        Foundation::{HWND, POINT, RECT},
        Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint},
        UI::{
            Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON},
            WindowsAndMessaging::{
                GWL_EXSTYLE, GetCursorPos, GetWindowLongPtrW, HWND_TOPMOST, LWA_ALPHA,
                SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SetLayeredWindowAttributes, SetWindowLongPtrW,
                SetWindowPos, WS_EX_LAYERED, WS_EX_TRANSPARENT,
            },
        },
    };

    pub const PHYSICAL: bool = true;

    fn hwnd(window: &Window) -> Option<HWND> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::Win32(raw) = handle.as_raw() else {
            return None;
        };
        Some(raw.hwnd.get() as HWND)
    }

    pub fn prepare_overlay(window: &Window) {
        use windows_sys::Win32::Graphics::Dwm::{
            DWMNCRP_DISABLED, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_NCRENDERING_POLICY,
            DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DwmSetWindowAttribute,
        };
        let Some(hwnd) = hwnd(window) else { return };
        unsafe {
            let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | WS_EX_LAYERED as isize);
            SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
            // No Windows 11 frame, shadow or rounded corners around a sprite.
            let set = |attribute: i32, value: u32| {
                DwmSetWindowAttribute(hwnd, attribute as u32, (&value as *const u32).cast(), 4);
            };
            set(DWMWA_NCRENDERING_POLICY, DWMNCRP_DISABLED as u32);
            set(DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE);
            set(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND as u32);
        }
    }

    pub fn raw(window: &Window) -> Option<isize> {
        hwnd(window).map(|hwnd| hwnd as isize)
    }

    /// Fade the whole pet window (0 hides it, 255 shows it).
    pub fn set_alpha(hwnd: isize, alpha: u8) {
        unsafe {
            SetLayeredWindowAttributes(hwnd as HWND, 0, alpha, LWA_ALPHA);
        }
    }

    pub fn passthrough(hwnd: isize, through: bool) {
        let hwnd = hwnd as HWND;
        unsafe {
            let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let next = if through {
                style | (WS_EX_TRANSPARENT | WS_EX_LAYERED) as isize
            } else {
                style & !(WS_EX_TRANSPARENT as isize)
            };
            if next != style {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
            }
        }
    }

    pub fn move_to(hwnd: isize, origin: [f32; 2]) {
        position_window(hwnd, origin, false);
    }

    pub fn position_window(hwnd: isize, origin: [f32; 2], keep_order: bool) {
        let hwnd = hwnd as HWND;
        unsafe {
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                origin[0] as i32,
                origin[1] as i32,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOSIZE | if keep_order { SWP_NOZORDER } else { 0 },
            );
        }
    }

    pub fn cursor() -> Option<(i32, i32)> {
        let mut point = POINT { x: 0, y: 0 };
        (unsafe { GetCursorPos(&mut point) } != 0).then_some((point.x, point.y))
    }

    pub fn left_down() -> bool {
        (unsafe { GetAsyncKeyState(VK_LBUTTON as i32) }) < 0
    }


    /// Held now, or pressed at any point since the previous poll, so a quick
    /// click between animation ticks is not missed.
    pub fn left_clicked() -> bool {
        let state = unsafe { GetAsyncKeyState(VK_LBUTTON as i32) };
        state < 0 || state & 1 != 0
    }

    fn monitor_work(x: f32, y: f32, nearest: bool) -> Option<RECT> {
        unsafe {
            let monitor = MonitorFromPoint(
                POINT {
                    x: x as i32,
                    y: y as i32,
                },
                if nearest {
                    MONITOR_DEFAULTTONEAREST
                } else {
                    MONITOR_DEFAULTTOPRIMARY
                },
            );
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            (GetMonitorInfoW(monitor, &mut info) != 0).then_some(info.rcWork)
        }
    }

    /// (left, top, right, bottom) of the work area under a point.
    pub fn work_area(x: f32, y: f32) -> Option<(f32, f32, f32, f32)> {
        let rect = monitor_work(x, y, true)?;
        Some((
            rect.left as f32,
            rect.top as f32,
            rect.right as f32,
            rect.bottom as f32,
        ))
    }

    /// Keep the whole sprite on a connected display; a spot saved on an
    /// unplugged monitor lands on the nearest one instead of off-screen.
    pub fn clamp_to_screen(x: f32, y: f32, w: f32, h: f32) -> Option<[f32; 2]> {
        let (left, top, right, bottom) = work_area(x + w / 2., y + h / 2.)?;
        Some([
            x.clamp(left, (right - w).max(left)),
            y.clamp(top, (bottom - h).max(top)),
        ])
    }

    /// Bottom-right of the primary work area, standing on the taskbar.
    pub fn default_spot(w: f32, h: f32) -> Option<[f32; 2]> {
        let rect = monitor_work(0., 0., false)?;
        Some([rect.right as f32 - w - 48., rect.bottom as f32 - h])
    }
}

#[cfg(not(windows))]
pub(super) mod native {
    use gpui::Window;

    pub const PHYSICAL: bool = false;

    pub fn prepare_overlay(_: &Window) {}
    pub fn raw(_: &Window) -> Option<isize> {
        None
    }
    pub fn passthrough(_: isize, _: bool) {}
    pub fn set_alpha(_: isize, _: u8) {}
    pub fn move_to(_: isize, _: [f32; 2]) {}
    pub fn position_window(_: isize, _: [f32; 2], _: bool) {}
    pub fn cursor() -> Option<(i32, i32)> {
        None
    }
    pub fn left_down() -> bool {
        false
    }
    pub fn left_clicked() -> bool {
        false
    }
    pub fn work_area(_: f32, _: f32) -> Option<(f32, f32, f32, f32)> {
        None
    }
    pub fn clamp_to_screen(x: f32, y: f32, _: f32, _: f32) -> Option<[f32; 2]> {
        Some([x, y])
    }
    pub fn default_spot(_: f32, _: f32) -> Option<[f32; 2]> {
        Some([160., 160.])
    }
}


fn dismiss_on_click(on: &impl Fn(PetAction) -> Listener) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    let dismiss = on(PetAction::Dismiss);
    move |event, window, cx| {
        if event.button == MouseButton::Left {
            dismiss(window, cx);
        }
    }
}

impl Desktop {
    /// Whether the pointer rests on the pet (or its hover buttons), in the
    /// pet surface's own logical coordinates.
    /// The pointer inside the sprite when it rests on the pet's head (upper
    /// part of the body) with no button held: where a head rub happens.
    pub(super) fn pet_pointer_head(&self, window: &Window) -> Option<Point<f32>> {
        if self.pet.view.drag.is_some() || self.pet.view.menu || native::left_down() {
            return None;
        }
        let (w, h) = self.pet.size();
        let (pointer, origin, _) = self.pet_pointer_and_origin(window)?;
        let local = point(pointer.x - origin.x, pointer.y - origin.y);
        (local.x >= w * 0.2 && local.x <= w * 0.8 && local.y >= h * 0.12 && local.y <= h * 0.5).then_some(local)
    }

    fn pet_pointer_and_origin(&self, window: &Window) -> Option<(Point<f32>, Point<f32>, f32)> {
        if self.pet_overlay_active() {
            let overlay = self.pet.view.overlay.as_ref()?;
            let cursor = native::cursor()?;
            let origin = self.pet_overlay_sprite_origin()?;
            Some((
                point(
                    (cursor.0 as f32 - overlay.window_origin[0]) / overlay.scale,
                    (cursor.1 as f32 - overlay.window_origin[1]) / overlay.scale,
                ),
                origin,
                overlay.window_size[0] / overlay.scale,
            ))
        } else {
            let (pane, pos) = (self.pet.view.pane.get()?, self.pet.view.pos?);
            let mouse = window.mouse_position() - pane.origin;
            Some((
                point(f32::from(mouse.x), f32::from(mouse.y)),
                point(pos.x + self.pet.view.pair_shift[0], pos.y + self.pet.view.pair_shift[1]),
                f32::from(pane.size.width),
            ))
        }
    }

    fn pet_pointer_over(&self, window: &Window) -> bool {
        let (w, h) = self.pet.size();
        let Some((pointer, origin, width)) = self.pet_pointer_and_origin(window) else {
            return false;
        };
        let on_sprite = pointer.x >= origin.x + w * 0.12
            && pointer.x <= origin.x + w * 0.88
            && pointer.y >= origin.y + h * 0.08
            && pointer.y <= origin.y + h;
        let on_buttons = self.pet.view.actions && action_row(origin, w, h, width).contains(&pointer);
        on_sprite || on_buttons
    }

    /// Show the hover buttons after the pointer rests on the pet, and keep
    /// them a moment after it leaves so they can be reached. Returns whether
    /// their visibility changed.
    pub(super) fn pet_update_hover(&mut self, window: &Window, now: Instant) -> bool {
        let over = self.pet_pointer_over(window);
        let stage = &mut self.pet.view;
        let blocked = stage.drag.is_some() || stage.menu || stage.quick.is_some();
        if over && !blocked {
            let since = *stage.hover_since.get_or_insert(now);
            if now.duration_since(since) >= HOVER_DELAY {
                stage.hover_until = Some(now + HOVER_LINGER);
            }
        } else {
            stage.hover_since = None;
        }
        let visible = !blocked && stage.hover_until.is_some_and(|until| until > now);
        let mut changed = visible != stage.actions;
        if visible && !stage.actions {
            stage.pops += 1;
            stage.actions_closing = None;
        } else if !visible && stage.actions {
            // Play the pop-in backwards before removing the buttons.
            stage.pops += 1;
            stage.actions_closing = Some(now + ACTION_EXIT);
        }
        if stage.actions_closing.is_some_and(|until| until <= now) {
            stage.actions_closing = None;
            changed = true;
        }
        stage.actions = visible;
        changed
    }
}

fn action_row(origin: Point<f32>, w: f32, h: f32, surface_width: f32) -> Bounds<f32> {
    let width = 156_f32.min(surface_width);
    let left = (origin.x + (w - width) / 2.).clamp(0., surface_width - width);
    let height = ACTION_ROOM - 4.;
    let top = (origin.y + h * HEAD_INSET - height).max(0.);
    Bounds::new(point(left, top), size(width, height))
}

/// Coin-like buttons in an arc over the pet's head; each shows its name in a
/// little tag while hovered.
fn action_buttons(bounds: Bounds<f32>, seq: usize, closing: bool, on: &impl Fn(PetAction) -> Listener) -> Div {
    let buttons = [
        ("pet-action-ask", crate::icons::QUESTION, short("提问", "Ask"), PetAction::QuickAsk, 12., ACCENT),
        ("pet-action-feed", crate::icons::PET_FISH, short("喂食", "Feed"), PetAction::Feed, 0., 0xb5e48c),
        ("pet-action-open", crate::icons::DISCUSSION, short("会话", "Chat"), PetAction::Activate, 0., 0x8ecae6),
        ("pet-action-more", crate::icons::ELLIPSIS, short("更多", "More"), PetAction::Menu, 12., 0xf4acb7),
    ];
    div()
        .absolute()
        .left(px(bounds.origin.x))
        .top(px(bounds.origin.y))
        .w(px(bounds.size.width))
        .h(px(bounds.size.height))
        .flex()
        .justify_between()
        .children(buttons.into_iter().enumerate().map(|(index, (id, icon, label, action, drop, color))| {
            let button = div()
                .id(id)
                .group(id)
                .relative()
                .mt(px(drop))
                .size(px(30.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(fixed(color))
                .border_2()
                .border_color(fixed(0xffffff))
                .shadow(hard_shadow(3.))
                .occlude()
                .cursor_pointer()
                .hover(|style| style.mt(px(drop - 2.)).shadow(hard_shadow(5.)))
                .active(|style| style.mt(px(drop + 2.)).shadow(hard_shadow(1.)))
                .child(super::view::svg_symbol(icon, 15., INK))
                .child(
                    div()
                        .absolute()
                        .top(px(32.))
                        .left(px(-21.))
                        .w(px(72.))
                        .flex()
                        .justify_center()
                        .invisible()
                        .group_hover(id, |style| style.visible())
                        .child(
                            div()
                                .px(px(6.))
                                .py(px(1.))
                                .rounded(px(5.))
                                .bg(fixed(0x7a5236))
                                .text_size(px(10.5))
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(fixed(0xfff6e3))
                                .whitespace_nowrap()
                                .child(label),
                        ),
                )
                .on_click(on_click(&on(action)));
            // Buttons pop out one after another, each on its own spring, and
            // tuck back in the reverse order (accelerating, no bounce).
            let (duration, easing): (Duration, Box<dyn Fn(f32) -> f32>) = if closing {
                let start = (3 - index) as f32 * 0.1;
                (
                    ACTION_EXIT,
                    Box::new(move |t| {
                        let t = ((t - start) / (1. - 0.3)).clamp(0., 1.);
                        1. - t * t
                    }),
                )
            } else {
                let start = index as f32 * 0.13;
                (
                    Duration::from_millis(620),
                    Box::new(move |t| spring(((t - start) / (1. - 3. * 0.13)).clamp(0., 1.))),
                )
            };
            button.with_animation(
                (if closing { "pet-action-out" } else { "pet-action-pop" }, seq * 8 + index),
                gpui::Animation::new(duration).with_easing(easing),
                move |button, value| {
                    let size = 30. * value.max(0.);
                    button
                        .size(px(size))
                        .mt(px(drop + (30. - size) / 2. + (1. - value) * 6.))
                        .opacity(value.clamp(0., 1.))
                },
            )
        }))
}

/// Chinese or English label, short enough for the pet's small buttons.
fn short(zh: &'static str, en: &'static str) -> &'static str {
    if crate::i18n::is_english() { en } else { zh }
}

/// Pet UI uses a fixed cartoon palette rather than the app theme, so it looks
/// the same over any wallpaper or theme (and on the desktop).
fn fixed(hex: u32) -> gpui::Rgba {
    gpui::rgb(hex)
}


/// A waiting question as the pet's speech card: one tap on a choice answers
/// it; richer questions open the full dialog.
fn question_card(
    question: &super::pet_question::PetQuestion,
    on: &impl Fn(PetAction) -> Listener,
) -> Stateful<Div> {
    if let Some(step) = &question.rich {
        return step_card(question, step, on);
    }
    let mut choices = div().flex().flex_wrap().gap(px(6.));
    for (index, (label, _)) in question.choices.iter().enumerate() {
        choices = choices.child(
            div()
                .id(("pet-question-choice", index))
                .px(px(10.))
                .py(px(5.))
                .rounded_full()
                .bg(fixed(if index == 0 { 0xffd49a } else { PEACH }))
                .text_color(fixed(COCOA))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .cursor_pointer()
                .hover(|style| style.bg(fixed(0xffc078)))
                .child(label.clone())
                .on_click(on_click(&on(PetAction::Answer(index)))),
        );
    }
    let link = |id: &'static str, label: &'static str, action: PetAction| {
        div()
            .id(id)
            .px(px(8.))
            .py(px(3.))
            .rounded_full()
            .text_size(px(11.))
            .text_color(fixed(COCOA_SOFT))
            .cursor_pointer()
            .hover(|style| style.bg(fixed(PEACH)).text_color(fixed(COCOA)))
            .child(label)
            .on_click(on_click(&on(action)))
    };
    let open_label = if question.choices.is_empty() { tr("去回答") } else { tr("打开会话") };
    div()
        .id("pet-question")
        .occlude()
        .flex()
        .flex_col()
        .items_center()
        .child(
            panel()
                .w(px(288.))
                .p(px(10.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .size(px(18.))
                                .flex_none()
                                .rounded_full()
                                .bg(fixed(0xf59e0b))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(11.))
                                .font_weight(gpui::FontWeight::BLACK)
                                .text_color(fixed(0xffffff))
                                .child("?"),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(12.))
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(fixed(CORAL))
                                .text_ellipsis()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(crate::i18n::format_text!(
                                    "「{}」想问你",
                                    "\u{201c}{}\u{201d} asks",
                                    question.title
                                )),
                        ),
                )
                .child(
                    div()
                        .max_h(px(88.))
                        .overflow_hidden()
                        .text_size(px(12.5))
                        .line_height(px(18.))
                        .text_color(fixed(COCOA))
                        .child(question.text.clone()),
                )
                .children((!question.choices.is_empty()).then_some(choices))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap_1()
                        .child(link("pet-question-later", tr("稍后"), PetAction::Snooze))
                        .child(
                            div()
                                .id("pet-question-open")
                                .px(px(10.))
                                .py(px(3.))
                                .rounded_full()
                                .text_size(px(11.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .bg(fixed(if question.choices.is_empty() { 0xffd49a } else { PEACH }))
                                .text_color(fixed(COCOA))
                                .cursor_pointer()
                                .hover(|style| style.bg(fixed(0xffc078)))
                                .child(open_label)
                                .on_click(on_click(&on(PetAction::OpenQuestion))),
                        ),
                ),
        )
        .child(soft_tail())
}

/// A clarify answered one question at a time: choices as chips (ticked for
/// multi-select), a slim "other" field, and next / send.
fn step_card(
    question: &super::pet_question::PetQuestion,
    step: &super::pet_question::RichStep,
    on: &impl Fn(PetAction) -> Listener,
) -> Stateful<Div> {
    let mut choices = div().flex().flex_wrap().gap(px(6.));
    for (index, (label, picked, recommended)) in step.choices.iter().enumerate() {
        choices = choices.child(
            div()
                .id(("pet-ask-choice", index))
                .px(px(10.))
                .py(px(4.))
                .rounded_full()
                .border_1()
                .border_color(fixed(if *picked { 0xf0a050 } else { 0xf3d9b5 }))
                .bg(fixed(if *picked { 0xffd49a } else { 0xfffaf2 }))
                .text_color(fixed(COCOA))
                .font_weight(if *picked { gpui::FontWeight::SEMIBOLD } else { gpui::FontWeight::MEDIUM })
                .cursor_pointer()
                .hover(|style| style.bg(fixed(0xffe2b8)))
                .flex()
                .items_center()
                .gap(px(4.))
                .children((step.multi && *picked).then_some("✓"))
                .child(label.clone())
                .children(recommended.then(|| div().text_size(px(10.)).text_color(fixed(COCOA_SOFT)).child(tr("推荐"))))
                .on_click(on_click(&on(PetAction::AskPick(index)))),
        );
    }
    let link = |id: &'static str, label: &'static str, action: PetAction| {
        div()
            .id(id)
            .px(px(8.))
            .py(px(3.))
            .rounded_full()
            .text_size(px(11.))
            .text_color(fixed(COCOA_SOFT))
            .cursor_pointer()
            .hover(|style| style.bg(fixed(PEACH)).text_color(fixed(COCOA)))
            .child(label)
            .on_click(on_click(&on(action)))
    };
    let kind = if step.choices.is_empty() {
        tr("填一下")
    } else if step.multi {
        tr("可多选")
    } else {
        tr("选一个")
    };
    div()
        .id("pet-question")
        .occlude()
        .flex()
        .flex_col()
        .items_center()
        .child(
            panel()
                .w(px(288.))
                .p(px(10.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .size(px(18.))
                                .flex_none()
                                .rounded_full()
                                .bg(fixed(0xf59e0b))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(11.))
                                .font_weight(gpui::FontWeight::BLACK)
                                .text_color(fixed(0xffffff))
                                .child("?"),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(12.))
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(fixed(CORAL))
                                .text_ellipsis()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(crate::i18n::format_text!("「{}」想问你", "\u{201c}{}\u{201d} asks", question.title)),
                        )
                        .children((step.total > 1).then(|| {
                            div().text_size(px(11.)).text_color(fixed(COCOA_SOFT)).child(format!("{}/{}", step.index + 1, step.total))
                        })),
                )
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .max_h(px(54.))
                                .overflow_hidden()
                                .text_size(px(13.))
                                .line_height(px(18.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(fixed(COCOA))
                                .child(question.text.clone()),
                        )
                        .child(
                            div()
                                .flex_none()
                                .px(px(5.))
                                .rounded(px(4.))
                                .bg(fixed(PEACH))
                                .text_size(px(10.))
                                .text_color(fixed(COCOA_SOFT))
                                .child(kind),
                        ),
                )
                .children((!step.choices.is_empty()).then_some(choices))
                .child(
                    // Clicking into the field makes the pet window take the keyboard.
                    div()
                        .on_mouse_down(MouseButton::Left, |_, window, _| window.activate_window())
                        .child(
                            Input::new(&step.input)
                                .small()
                                .appearance(false)
                                .px(px(8.))
                                .h(px(26.))
                                .rounded(px(7.))
                                .border_1()
                                .border_color(fixed(0xf3d9b5))
                                .bg(fixed(0xffffff))
                                .text_size(px(12.)),
                        ),
                )
                .children(step.empty.then(|| div().text_size(px(11.)).text_color(fixed(0xdc2626)).child(tr("请至少回答一个问题。"))))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .children((step.index > 0).then(|| link("pet-ask-back", tr("上一个"), PetAction::AskBack)))
                        .child(link("pet-question-later", tr("稍后"), PetAction::Snooze))
                        .child(link("pet-question-open", tr("打开会话"), PetAction::OpenQuestion))
                        .child(div().flex_1())
                        .child(
                            div()
                                .id("pet-ask-next")
                                .px(px(12.))
                                .py(px(4.))
                                .rounded_full()
                                .text_size(px(12.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .bg(fixed(0xffd49a))
                                .text_color(fixed(COCOA))
                                .cursor_pointer()
                                .hover(|style| style.bg(fixed(0xffc078)))
                                .child(if step.last { tr("提交") } else { tr("下一个") })
                                .on_click(on_click(&on(PetAction::AskNext))),
                        ),
                ),
        )
        .child(soft_tail())
}

/// She asks the owner to play: a game (or a few to pick from) and "not now".
fn invite_card(invite: &super::pet_game_view::Invite, name: &str, on: &impl Fn(PetAction) -> Listener) -> Stateful<Div> {
    let mut choices = div().flex().flex_wrap().gap(px(6.));
    for (index, (label, _)) in invite.choices.iter().enumerate() {
        choices = choices.child(
            div()
                .id(("pet-game-choice", index))
                .px(px(12.))
                .py(px(5.))
                .rounded_full()
                .bg(fixed(if index == 0 { 0xffd49a } else { PEACH }))
                .text_color(fixed(COCOA))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .cursor_pointer()
                .hover(|style| style.bg(fixed(0xffc078)))
                .child(label.clone())
                .on_click(on_click(&on(PetAction::GameAccept(index)))),
        );
    }
    choices = choices.child(
        div()
            .id("pet-game-decline")
            .px(px(12.))
            .py(px(5.))
            .rounded_full()
            .text_color(fixed(COCOA_SOFT))
            .cursor_pointer()
            .hover(|style| style.bg(fixed(PEACH)).text_color(fixed(COCOA)))
            .child(tr("不了"))
            .on_click(on_click(&on(PetAction::GameDecline))),
    );
    div()
        .id("pet-game-invite")
        .occlude()
        .flex()
        .flex_col()
        .items_center()
        .child(
            panel()
                .w(px(268.))
                .p(px(10.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(div().text_size(px(15.)).child("🎮"))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(12.))
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(fixed(CORAL))
                                .text_ellipsis()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(crate::i18n::format_text!("「{}」想和你玩", "{} wants to play", name)),
                        ),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .line_height(px(19.))
                        .text_color(fixed(COCOA))
                        .child(invite.text.clone()),
                )
                .child(choices),
        )
        .child(soft_tail())
}

const POP: Duration = Duration::from_millis(460);

/// Spring curve with a soft overshoot, like an iOS popover: it shoots a bit
/// past the target and settles, which reads as squishy rather than linear.
fn spring(t: f32) -> f32 {
    let raw = |t: f32| 1. - (-6.5 * t).exp() * (9.5 * t).cos();
    let t = t.clamp(0., 1.);
    raw(t) + (1. - raw(1.)) * t
}

/// A card rises a little and fades in on the spring each time it opens.
fn pop<E: IntoElement + Styled + gpui::AnimationExt + 'static>(element: E, seq: usize) -> gpui::AnimationElement<E> {
    element.with_animation(
        ("pet-pop", seq),
        gpui::Animation::new(POP).with_easing(spring),
        |element, value| {
            element
                .relative()
                .top(px((1. - value) * 16.))
                .opacity(value.clamp(0., 1.))
        },
    )
}


impl Desktop {
    /// While she walks on the desktop, step her from the pet window's own
    /// frame callbacks (display refresh) rather than the timer: GPUI only
    /// wakes timers on ~31 ms boundaries, which made the stride uneven.
    pub(super) fn pet_sync_frame_pump(&mut self, walking: bool, cx: &mut Context<Self>) {
        let moving = walking && self.pet_overlay_active();
        let Some(generation) = self.pet.view.sync_pump(moving, Instant::now()) else { return };
        let Some(overlay) = &self.pet.view.overlay else { return };
        let handle = overlay.handle;
        let main = self.window_handle;
        let desktop = cx.entity().downgrade();
        // Registering needs the overlay window, which is free once this
        // update returns.
        App::defer(cx, move |cx| {
            let started = handle
                .update(cx, |_, window, _| pet_pump(main, desktop.clone(), generation, window))
                .is_ok();
            if !started {
                let _ = desktop.update(cx, |this, _| {
                    if this.pet.view.pumping(generation) {
                        this.pet.view.pump_beat = None;
                    }
                });
            }
        });
    }
}

fn pet_pump(main: gpui::AnyWindowHandle, desktop: WeakEntity<Desktop>, generation: u64, overlay: &mut Window) {
    overlay.on_next_frame(move |overlay, cx| {
        let walking = main
            .update(cx, |_, window, cx| {
                desktop.update(cx, |this, cx| {
                    // A pump that stalled and was replaced quietly stops.
                    if !this.pet.view.pumping(generation) {
                        return false;
                    }
                    let (_, changed) = this.pet_tick(window, cx);
                    if changed {
                        this.pet_repaint(cx);
                    }
                    this.pet.view.pumping(generation)
                })
            })
            .ok()
            .and_then(Result::ok)
            .unwrap_or(false);
        if walking {
            pet_pump(main, desktop, generation, overlay);
        }
    });
}

#[cfg(test)]
mod frame_pump_tests {
    use super::{Duration, Instant, PetStage};

    #[test]
    fn desktop_motion_continues_without_a_pane_roam_target_until_rest() {
        let mut stage = PetStage::default();
        let now = Instant::now();
        let generation = stage.sync_pump(true, now).unwrap();
        for tick in 1..=30 {
            let at = now + Duration::from_millis(16 * tick);
            assert!(stage.sync_pump(true, at).is_none());
            assert!(stage.pumping(generation));
            assert!(stage.pump_alive(at));
        }
        let rest = now + Duration::from_millis(500);
        assert!(stage.sync_pump(false, rest).is_none());
        assert!(!stage.pumping(generation));
        assert!(!stage.pump_alive(rest));
    }

    #[test]
    fn timer_recovers_stalled_motion_and_rejects_the_old_callback() {
        let mut stage = PetStage::default();
        let now = Instant::now();
        let old = stage.sync_pump(true, now).unwrap();
        let wake = now + Duration::from_secs(1);
        assert!(!stage.pump_alive(wake));
        let current = stage.sync_pump(true, wake).unwrap();
        assert!(!stage.pumping(old));
        assert!(stage.pumping(current));
    }
}

/// Files just dropped on the pet: what should it do with them?
fn files_card(names: &[SharedString], on: &impl Fn(PetAction) -> Listener) -> Stateful<Div> {
    let choices = [
        (short("总结", "Summary"), 0xf6b65a),
        (short("翻译", "Translate"), 0x8ecae6),
        (short("找问题", "Review"), 0xf4acb7),
        (short("随便看看", "Look"), 0xb5e48c),
    ];
    let shown: Vec<String> = names.iter().take(3).map(|name| name.to_string()).collect();
    let more = names.len().saturating_sub(3);
    let mut list = shown.join("、");
    if more > 0 {
        list.push_str(&crate::i18n::format_text!(" 等 {} 个", " +{} more", more));
    }
    div()
        .id("pet-files")
        .occlude()
        .flex()
        .flex_col()
        .items_center()
        .child(
            panel()
                .w(px(264.))
                .p(px(10.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(super::view::svg_symbol(crate::icons::FILE_TEXT, 14., CORAL))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_ellipsis()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(list),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .children(choices.into_iter().enumerate().map(|(index, (label, color))| {
                            div()
                                .id(("pet-file-choice", index))
                                .flex_1()
                                .h(px(28.))
                                .rounded(px(8.))
                                .bg(fixed(color))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(11.5))
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(fixed(INK))
                                .cursor_pointer()
                                .hover(|style| style.opacity(0.85))
                                .child(label)
                                .on_click(on_click(&on(PetAction::FileAsk(index))))
                        })),
                )
                .child(
                    div()
                        .id("pet-files-cancel")
                        .flex()
                        .justify_center()
                        .text_size(px(10.5))
                        .text_color(fixed(COCOA_SOFT))
                        .cursor_pointer()
                        .child(short("不用了", "Never mind"))
                        .on_click(on_click(&on(PetAction::FileCancel))),
                ),
        )
        .child(soft_tail())
}

impl Desktop {
    fn pet_file_names(&self) -> Vec<SharedString> {
        self.pet
            .fun
            .files
            .iter()
            .filter_map(|path| path.file_name().map(|name| name.to_string_lossy().to_string().into()))
            .collect()
    }
}
