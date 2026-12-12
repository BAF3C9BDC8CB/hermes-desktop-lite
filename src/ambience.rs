//! Live themes: weather painted behind and in front of the window.
//!
//! - `crate::winter`: snow, icicles and frost for 冬夜.
//! - `crate::seasons`: drifting petals, bubbles, leaves and sweets for the
//!   spring, summer, autumn and kawaii themes.
//! - `crate::xiaoke`: 小克's thinking night sky.
//! - `crate::abyss`: 深海's undersea world.
//! - `crate::cloud_post`: 云端邮局's airborne letters and butterflies.
//! - `brush`: drawing helpers the hand-built themes share.
//!
//! Elements mark the surfaces the weather plays on with [`anchor`]. The
//! window's stage paints the back layer under the desktop and the front
//! [`Layer`] over it, with the desktop cached in between: animating repaints
//! only the two layers, and the anchors keep the bounds they recorded the
//! last time the desktop laid out. Every frame the back layer advances the
//! clock and the front layer steps the weather and paints it. GPUI runs on
//! one thread, so the scene is a thread-local. The agent drives the weather
//! through [`set_thinking`], [`tool_call`], [`complete`] and [`error`].

pub(crate) mod brush;

use std::{
    cell::RefCell,
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    App, Bounds, Context, Hsla, IntoElement, Pixels, Render, RenderImage, Styled, WeakEntity,
    Window, canvas,
};

use crate::{settings::MotionFrameRate, theme::Effect};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Surface {
    /// The conversation pane; user messages outside it are not drawn.
    TranscriptArea,
    /// Icicles hang from its lower edge.
    TabBar,
    /// The session list, framed as a floating panel.
    Sidebar,
    Composer,
    StatusBar,
    /// A user message, by transcript row.
    Message(usize),
}

/// Small deterministic generator; the weather needs no more.
pub(crate) struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    pub fn seeded() -> Self {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos() as u64)
            ^ 0x9e37_79b9_7f4a_7c15;
        Self::new(seed)
    }

    /// Uniform in `[0, 1)`.
    pub fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }

    pub fn spread(&mut self, width: f32) -> f32 {
        (self.next() - 0.5) * width
    }
}

/// Corner radii of the floating panels, in the order top-left, top-right,
/// bottom-right, bottom-left.
pub const PANEL_CORNERS: [f32; 4] = [22.; 4];
pub const BUBBLE_CORNERS: [f32; 4] = [18., 18., 6., 18.];

/// The top edge of a surface something can settle on this frame, without
/// the rounded corners.
#[derive(Clone, Copy)]
pub(crate) struct Ground {
    pub surface: Surface,
    pub left: f32,
    pub top: f32,
    pub width: f32,
}

/// Where the interface is this frame, as the weather sees it.
pub(crate) struct View {
    pub area: Option<Bounds<Pixels>>,
    pub tab_bottom: Option<f32>,
    pub grounds: Vec<Ground>,
    /// Panels the theme frames: the session list, composer and user messages.
    pub framed: Vec<(Surface, Bounds<Pixels>)>,
}

#[derive(Clone, Copy)]
struct Anchor {
    bounds: Bounds<Pixels>,
    frame: u64,
    layout: u64,
    generation: u64,
}

enum Weather {
    Winter(Box<crate::winter::Sim>),
    Seasons(Box<crate::seasons::Sim>),
    Xiaoke(Box<crate::xiaoke::Sim>),
    Abyss(Box<crate::abyss::Sim>),
    CloudPost(Box<crate::cloud_post::Sim>),
}

impl Weather {
    fn new(effect: Effect, size: (f32, f32)) -> Self {
        match effect {
            Effect::Winter => Self::Winter(Box::new(crate::winter::Sim::new(size))),
            Effect::Xiaoke => Self::Xiaoke(Box::new(crate::xiaoke::Sim::new(size))),
            Effect::Abyss => Self::Abyss(Box::new(crate::abyss::Sim::new(size))),
            Effect::CloudPost => Self::CloudPost(Box::new(crate::cloud_post::Sim::new(size))),
            effect => Self::Seasons(Box::new(crate::seasons::Sim::new(effect, size))),
        }
    }

    fn tick(&mut self, size: (f32, f32), window: &Window) {
        match self {
            Self::Winter(sim) => sim.tick(size, window),
            Self::Seasons(sim) => sim.tick(size, window),
            Self::Xiaoke(sim) => sim.tick(size, window),
            Self::Abyss(sim) => sim.tick(size, window),
            Self::CloudPost(sim) => sim.tick(size, window),
        }
    }

    fn paint_back(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        match self {
            Self::Winter(sim) => sim.paint_back(bounds, window),
            Self::Seasons(sim) => sim.paint_back(bounds, window, cx),
            Self::Xiaoke(sim) => sim.paint_back(bounds, window),
            Self::Abyss(sim) => sim.paint_back(bounds, window),
            Self::CloudPost(sim) => sim.paint_back(bounds, window),
        }
    }

    fn frame(&mut self, view: &View, covered: bool, frame: u64, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        match self {
            Self::Winter(sim) => sim.frame(view, covered, frame, bounds, window),
            Self::Seasons(sim) => sim.frame(view, covered, window, cx),
            Self::Xiaoke(sim) => sim.frame(view, covered, window),
            Self::Abyss(sim) => sim.frame(view, covered, window),
            Self::CloudPost(sim) => sim.frame(view, covered, window),
        }
    }

    fn set_thinking(&mut self, on: bool) {
        match self {
            Self::Winter(sim) => sim.set_thinking(on),
            Self::Seasons(sim) => sim.set_thinking(on),
            Self::Xiaoke(sim) => sim.set_thinking(on),
            Self::Abyss(sim) => sim.set_thinking(on),
            Self::CloudPost(sim) => sim.set_thinking(on),
        }
    }

    fn tool_call(&mut self) {
        match self {
            Self::Winter(sim) => sim.tool_call(),
            Self::Seasons(sim) => sim.tool_call(),
            Self::Xiaoke(sim) => sim.tool_call(),
            Self::Abyss(sim) => sim.tool_call(),
            Self::CloudPost(sim) => sim.tool_call(),
        }
    }

    fn complete(&mut self) {
        match self {
            Self::Winter(sim) => sim.complete(),
            Self::Seasons(sim) => sim.complete(),
            Self::Xiaoke(sim) => sim.complete(),
            Self::Abyss(sim) => sim.complete(),
            Self::CloudPost(sim) => sim.complete(),
        }
    }

    fn error(&mut self) {
        match self {
            Self::Winter(sim) => sim.crack(),
            Self::Seasons(sim) => sim.error(),
            Self::Xiaoke(sim) => sim.error(),
            Self::Abyss(sim) => sim.error(),
            Self::CloudPost(sim) => sim.error(),
        }
    }

    fn into_images(self) -> Vec<Arc<RenderImage>> {
        match self {
            Self::Winter(sim) => sim.into_images(),
            Self::Abyss(sim) => sim.into_images(),
            Self::Seasons(_) | Self::Xiaoke(_) | Self::CloudPost(_) => Vec::new(),
        }
    }
}

#[derive(Default)]
struct Scene {
    effect: Option<Effect>,
    /// A dialog covers the interface: the front layer keeps time but draws
    /// nothing, since it would land on top of the dialog.
    covered: bool,
    frame: u64,
    /// Bumped whenever the desktop view renders again. While the window only
    /// animates, the desktop is reused from its cache and skips its anchors;
    /// their last bounds stay valid until it renders again.
    layout: u64,
    /// The same for the transcript, which is cached on its own.
    generation: u64,
    anchors: HashMap<Surface, Anchor>,
    weather: Option<Weather>,
    ticked: Option<u64>,
    timer_pending: bool,
    frame_rate: MotionFrameRate,
    /// When the frame now waiting on the timer is due; keeps the pace steady
    /// however long each frame takes to draw.
    next_frame: Option<Instant>,
}

thread_local! {
    static SCENE: RefCell<Scene> = RefCell::default();
}

fn with<R>(f: impl FnOnce(&mut Scene) -> R) -> R {
    SCENE.with(|scene| f(&mut scene.borrow_mut()))
}

/// Switches the live effect; the previous weather and its textures go.
pub fn set_effect(effect: Option<Effect>, window: &mut Window) {
    with(|scene| {
        if scene.effect == effect {
            return;
        }
        scene.effect = effect;
        if let Some(weather) = scene.weather.take() {
            for image in weather.into_images() {
                let _ = window.drop_image(image);
            }
        }
        scene.ticked = None;
        scene.anchors.clear();
    });
}

/// The frame rate chosen in settings, applied from the next frame on.
pub fn set_frame_rate(rate: MotionFrameRate) {
    with(|scene| scene.frame_rate = rate);
}

pub fn effect() -> Option<Effect> {
    with(|scene| scene.effect)
}

pub fn enabled() -> bool {
    effect().is_some()
}

/// Called as the desktop renders: anchors placed from now on supersede the
/// previous ones.
pub fn desktop_rendered(covered: bool) {
    with(|scene| {
        scene.layout += 1;
        scene.covered = covered;
    });
}

fn with_weather(f: impl FnOnce(&mut Weather)) {
    with(|scene| {
        if let Some(weather) = &mut scene.weather {
            f(weather);
        }
    });
}

pub fn set_thinking(on: bool) {
    with_weather(|weather| weather.set_thinking(on));
}

pub(crate) fn writing_line() -> impl IntoElement {
    canvas(
        |_, _, _| {},
        |bounds, (), _, _| with_weather(|weather| {
            if let Weather::CloudPost(sim) = weather {
                sim.pen = Some((bounds, sim.t));
            }
        }),
    )
    .absolute()
    .inset_0()
    .size_full()
}

pub(crate) fn postmark(seal: (f32, f32)) {
    with_weather(|weather| {
        if let Weather::CloudPost(sim) = weather {
            sim.seal = Some(seal);
        }
    });
}

pub(crate) fn typed() {
    with_weather(|weather| {
        if let Weather::CloudPost(sim) = weather {
            sim.typed = true;
        }
    });
}

pub(crate) fn caret(x: f32, y: f32) {
    with_weather(|weather| {
        if let Weather::CloudPost(sim) = weather {
            sim.caret(x, y);
        }
    });
}

pub fn tool_call() {
    with_weather(Weather::tool_call);
}

pub fn complete() {
    with_weather(Weather::complete);
}

pub fn error() {
    with_weather(Weather::error);
}

/// Records the bounds of the element it is placed in (which must be
/// positioned) as `surface`.
pub fn anchor(surface: Surface) -> impl IntoElement {
    canvas(
        move |bounds, _, _| {
            with(|scene| {
                let anchor = Anchor {
                    bounds,
                    frame: scene.frame,
                    layout: scene.layout,
                    generation: scene.generation,
                };
                scene.anchors.insert(surface, anchor);
            })
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Shapes a panel for the live theme: floating ice for 冬夜, tinted glass
/// for the others.
pub fn panel<E: Styled>(element: E, corners: [f32; 4], strong: bool) -> E {
    match effect() {
        None if crate::theme::cloud_post() => crate::cloud_post::glass(element, corners, strong),
        Some(Effect::Winter) | None => crate::winter::ice(element, corners, strong),
        Some(Effect::Xiaoke) => crate::xiaoke::glass(element, corners, strong),
        Some(Effect::Abyss) => crate::abyss::glass(element, corners, strong),
        Some(Effect::CloudPost) => crate::cloud_post::glass(element, corners, strong),
        Some(effect) => crate::seasons::glass(effect, element, corners, strong),
    }
}

/// The border of a framed panel.
pub fn edge(focused: bool) -> Hsla {
    match effect() {
        None if crate::theme::cloud_post() => crate::cloud_post::edge(focused),
        Some(Effect::Winter) | None => {
            if focused {
                crate::theme::rgb(crate::style::ACCENT).into()
            } else {
                gpui::hsla(0., 0., 1., 0.14)
            }
        }
        Some(Effect::Xiaoke) => crate::xiaoke::edge(focused),
        Some(Effect::Abyss) => crate::abyss::edge(focused),
        Some(Effect::CloudPost) => crate::cloud_post::edge(focused),
        Some(effect) => crate::seasons::edge(effect, focused),
    }
}

/// How far the composer stands off the status bar: clear of what piles there.
pub fn composer_gap() -> f32 {
    match effect() {
        Some(Effect::Winter) => 20.,
        Some(_) => 16.,
        None => 12.,
    }
}

/// Placed first in the transcript view: marks that it laid out again.
pub fn transcript_root() -> impl IntoElement {
    canvas(|_, _, _| with(|scene| scene.generation += 1), |_, _, _, _| {})
        .absolute()
        .top_0()
        .left_0()
        .size_0()
}

/// The far part of the weather, painted behind the interface.
pub fn back_layer() -> impl IntoElement {
    canvas(
        |_, window, _| with(|scene| scene.tick(window)),
        |bounds, (), window, cx| {
            with(|scene| {
                if let Some(weather) = &scene.weather {
                    weather.paint_back(bounds, window, cx);
                }
            })
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// The front of the scene, as its own view so that animating it repaints the
/// window without invalidating the desktop's cached views.
pub struct Layer;

impl Render for Layer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let layer = cx.entity().downgrade();
        canvas(
            |_, _, _| {},
            move |bounds, (), window, cx| {
                let animate = with(|scene| {
                    scene.effect.is_some() && {
                        scene.paint_front(bounds, window, cx);
                        true
                    }
                });
                if animate {
                    keep_animating(layer, window, cx);
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}

fn keep_animating(layer: WeakEntity<Layer>, window: &mut Window, cx: &mut App) {
    // Nothing drawn now would be seen (minimized, fully covered, display
    // asleep): stop, and let the stage wake the layer when the window shows.
    if !window.is_visible() {
        return;
    }
    // Every weather frame repaints the whole window, so the active window
    // follows the rate chosen in settings and a window behind others drops
    // to 10 fps.
    let active = window.is_window_active();
    let rate = with(|scene| scene.frame_rate);
    if active && rate == MotionFrameRate::Display {
        with(|scene| scene.next_frame = None);
        window.request_animation_frame();
        return;
    }
    if with(|scene| std::mem::replace(&mut scene.timer_pending, true)) {
        return;
    }
    let interval = match (active, rate) {
        (false, _) => BACKGROUND_FRAME,
        (true, MotionFrameRate::Fps30) => Duration::from_micros(33_333),
        (true, _) => Duration::from_micros(16_667),
    };
    let now = Instant::now();
    let due = with(|scene| {
        let due = scene
            .next_frame
            .map(|last| last + interval)
            .filter(|due| *due > now)
            .unwrap_or(now + interval);
        scene.next_frame = Some(due);
        due
    });
    let timer = cx.background_executor().timer(due - now);
    cx.spawn(async move |cx| {
        timer.await;
        with(|scene| scene.timer_pending = false);
        let _ = layer.update(cx, |_, cx| cx.notify());
    })
    .detach();
}

/// Weather frame pacing for a window in the background.
const BACKGROUND_FRAME: Duration = Duration::from_millis(100);

impl Scene {
    fn tick(&mut self, window: &Window) {
        let Some(effect) = self.effect else {
            return;
        };
        let size = window.viewport_size();
        let size = (f32::from(size.width), f32::from(size.height));
        let weather = self.weather.get_or_insert_with(|| Weather::new(effect, size));
        if self.ticked == Some(self.frame) {
            return;
        }
        self.ticked = Some(self.frame);
        weather.tick(size, window);
    }

    fn view(&mut self) -> View {
        let frame = self.frame;
        let layout = self.layout;
        let generation = self.generation;
        let current = |surface: &Surface, anchor: &Anchor| match surface {
            Surface::Message(_) => anchor.generation == generation,
            _ => anchor.layout == layout,
        };
        let mut view = View { area: None, tab_bottom: None, grounds: Vec::new(), framed: Vec::new() };
        for (surface, anchor) in &self.anchors {
            if !current(surface, anchor) {
                continue;
            }
            let b = anchor.bounds;
            if matches!(surface, Surface::Sidebar | Surface::Composer | Surface::Message(_)) {
                view.framed.push((*surface, b));
            }
            match surface {
                Surface::TranscriptArea => view.area = Some(b),
                Surface::TabBar => view.tab_bottom = Some(f32::from(b.bottom())),
                Surface::Sidebar => {}
                _ => {
                    // Things settle on the flat of a rounded top, not over its corners.
                    let corner = match surface {
                        Surface::Composer => PANEL_CORNERS[0],
                        Surface::Message(_) => BUBBLE_CORNERS[0],
                        _ => 0.,
                    } * 0.55;
                    view.grounds.push(Ground {
                        surface: *surface,
                        left: f32::from(b.left()) + corner,
                        top: f32::from(b.top()),
                        width: (f32::from(b.size.width) - corner * 2.).max(4.),
                    });
                }
            }
        }
        let composer_top = view
            .grounds
            .iter()
            .find(|ground| ground.surface == Surface::Composer)
            .map(|ground| ground.top);
        let area = view.area;
        view.grounds.retain(|ground| match ground.surface {
            Surface::Message(_) => area.is_some_and(|area| {
                let floor = composer_top.unwrap_or(f32::from(area.bottom()));
                ground.top >= f32::from(area.top()) + 2. && ground.top <= floor - 24.
            }),
            _ => true,
        });
        self.anchors.retain(|surface, anchor| {
            current(surface, anchor) || frame.saturating_sub(anchor.frame) < 600
        });
        view
    }

    fn paint_front(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        self.tick(window);
        let view = self.view();
        let (covered, frame) = (self.covered, self.frame);
        if let Some(weather) = &mut self.weather {
            weather.frame(&view, covered, frame, bounds, window, cx);
        }
        self.frame += 1;
    }
}
