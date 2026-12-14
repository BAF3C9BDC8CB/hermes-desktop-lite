//! Playing a game with the pet. Lite draws the speech-bubble window around a
//! game page (title bar, her speech strip, a tail pointing at her) and runs
//! the page in the system web view as a child of that window; without one,
//! the page opens in the default browser. Messages from the page move the
//! pet, reach her brain and keep score.

use crate::i18n::text as tr;

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use gpui::{
    App, AppContext, Bounds, Context, Entity, IntoElement, MouseButton, ParentElement, PathBuilder, Render, RenderImage,
    SharedString, Styled, Task, WeakEntity, Window, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind,
    WindowOptions, canvas, div, img, point, prelude::*, px, size, AnimationExt as _,
};
use gpui_component::Root;
use serde_json::{Value, json};

use crate::{
    i18n::is_english,
    pet::PetState,
    pet_game_server::{Inbox, Server},
    pet_games::{self, Game, Outcome},
};

use super::{Desktop, pet_controller::BubbleKind, pet_view::native};

/// Room around the frame for its shadow.
const MARGIN: f32 = 16.;
const TITLE_H: f32 = 44.;
const STRIP_H: f32 = 54.;
/// Between the frame edge and the page panel.
const PAD: f32 = 12.;
/// Between the panel edge and the page itself.
const INSET: f32 = 8.;
const FOOT_H: f32 = 26.;
const TAIL_H: f32 = 24.;
const TAIL_W: f32 = 36.;
const RADIUS: f32 = 26.;
const TICK: Duration = Duration::from_millis(40);
const ASK_TIMEOUT: Duration = Duration::from_secs(120);
const SAY_GAP: Duration = Duration::from_millis(1200);
const MOVE_GAP: Duration = Duration::from_millis(800);
const INVITE_FOR: Duration = Duration::from_secs(150);
/// A game asked for that hasn't reached this device yet is waited for this long.
const AWAIT_FOR: Duration = Duration::from_secs(150);
/// The loading screen appears only if opening takes longer than this (so a
/// small game doesn't flash it).
const LOADING_SHOW_AFTER: Duration = Duration::from_millis(250);
/// Loading for this long reads as slow: say so.
const LOADING_SLOW: Duration = Duration::from_secs(30);
/// And this long offers to retry or open what's there.
const LOADING_STUCK: Duration = Duration::from_secs(90);
/// The page is shown under its own cover once parsed; the cover lifts when
/// the page has loaded and asked for nothing more for this long…
const LOADING_QUIET: Duration = Duration::from_millis(700);
/// …or after this long at most.
const COVER_MAX: Duration = Duration::from_secs(90);
const NOTES_MAX: usize = 12;
const ERRORS_MAX: usize = 5;
pub(super) const DEFAULT_ACCENT: u32 = 0x9b7fd6;

#[derive(Default)]
pub(super) struct Games {
    /// Built-in games, replaced or joined by the ones on the gateway.
    pub catalog: Vec<Game>,
    /// Games the brain made, as cached on this device.
    pub remote: Vec<Game>,
    pub session: Option<Session>,
    pub invite: Option<Invite>,
    /// The brain invited to a game this device hasn't fetched yet.
    awaiting: Option<(Pending, Instant)>,
    /// Something she said for the game's strip, shown on the next tick.
    pending_say: Option<SharedString>,
    pub sync: super::pet_game_sync::GameSync,
    stickers: Option<(u32, Arc<Stickers>)>,
    /// Settings: the idea typed for a new game.
    pub idea: Option<Entity<gpui_component::input::InputState>>,
}

#[derive(Clone)]
struct Pending {
    invite: pet_games::Invite,
    from_brain: bool,
}

/// The pet asks the owner to play: (label, game id) choices.
#[derive(Clone)]
pub(super) struct Invite {
    pub text: SharedString,
    pub choices: Vec<(SharedString, String)>,
    until: Instant,
    from_brain: bool,
}

pub(super) struct Session {
    pub game: Game,
    handle: Option<WindowHandle<Root>>,
    frame: Option<Entity<GameFrame>>,
    surface: Surface,
    inbox: Inbox,
    notes: Vec<String>,
    errors: Vec<String>,
    /// Files the page asked for that its folder doesn't have.
    missing: crate::pet_game_files::Missing,
    /// What the page is loading (shared with the files it is served).
    progress: crate::pet_game_files::Progress,
    /// Still getting ready: the web view stays hidden behind the loading
    /// screen until the page is parsed, then the page's own cover shows
    /// until it is done loading.
    loading: Option<Loading>,
    /// A round finished during this session.
    ended: bool,
    ask: Option<(u64, Instant)>,
    last_say: Option<Instant>,
    last_move: Option<Instant>,
    opened: Instant,
    pub collapsed: bool,
    help: bool,
    tail: Option<f32>,
    _pump: Task<()>,
    /// The bubble window's native handle (Windows).
    hwnd: Option<isize>,
    /// Dragging the bubble (and her with it) by its title bar.
    drag: Option<Drag>,
    _drag_pump: Option<Task<()>>,
    /// She was dropped after a drag: once she lands, the bubble settles
    /// back above her head.
    follow: bool,
}

struct Loading {
    since: Instant,
    /// The page was parsed (its scripts and libraries are in).
    parsed: Option<Instant>,
    /// Its `load` event fired.
    loaded: bool,
    /// Libraries that couldn't be fetched: the loading screen says so.
    failed: Vec<String>,
    /// Last line sent to the page's cover, and when.
    told: (String, Option<Instant>),
    /// What the loading screen shows now.
    view: Option<LoadView>,
}

impl Loading {
    fn new() -> Self {
        Self { since: Instant::now(), parsed: None, loaded: false, failed: Vec::new(), told: (String::new(), None), view: None }
    }

    /// The web view stays hidden (the frame draws the loading screen).
    fn hides_page(&self) -> bool {
        self.parsed.is_none() || !self.failed.is_empty()
    }
}

/// The loading screen in the frame's panel.
#[derive(Clone, PartialEq)]
struct LoadView {
    title: SharedString,
    detail: Option<SharedString>,
    hint: Option<SharedString>,
    /// Determinate progress (0–1); None slides.
    fraction: Option<f32>,
    /// Offer retry and "open anyway".
    actions: bool,
    failed: bool,
}

impl Session {
    /// The game page itself is on screen.
    fn page_shown(&self) -> bool {
        !self.collapsed && !self.help && !self.loading.as_ref().is_some_and(Loading::hides_page)
    }
}

#[derive(Clone, Copy)]
struct Drag {
    cursor: (i32, i32),
    /// Window top-left when the drag began (physical px).
    window: (f32, f32),
    spot: Option<[f32; 2]>,
    moved: bool,
}

enum Surface {
    /// Not built yet (the window is opening).
    Pending,
    /// Windows: WebView2 runs on a thread of its own (creating it pumps
    /// window messages, which must not re-enter GPUI mid-update), as a child
    /// of the bubble window.
    #[cfg(windows)]
    Thread(web_thread::Host),
    #[cfg(target_os = "macos")]
    View {
        view: wry::WebView,
        _context: wry::WebContext,
    },
    Browser(Server),
}

/// Everything needed to build the page's web view (sendable to its thread).
#[cfg(any(windows, target_os = "macos"))]
struct Recipe {
    assets: Arc<crate::pet_game_files::Assets>,
    bridge: String,
    inbox: Inbox,
    background: u32,
    at: (f32, f32),
    size: (f32, f32),
}

pub(super) struct Stickers {
    head: super::media_view::MediaTexture,
    heart: super::media_view::MediaTexture,
    gold: super::media_view::MediaTexture,
    violet: super::media_view::MediaTexture,
    paws: super::media_view::MediaTexture,
    paw: super::media_view::MediaTexture,
    silhouette: super::media_view::MediaTexture,
    /// Her outline in white, in front of the title.
    mark: super::media_view::MediaTexture,
}

fn sticker(bytes: &[u8], tint: Option<u32>, cx: &mut App) -> super::media_view::MediaTexture {
    let mut pixels = image::load_from_memory(bytes).map(|image| image.into_rgba8()).unwrap_or_else(|_| image::RgbaImage::new(1, 1));
    if let Some(tint) = tint {
        let [r, g, b] = rgb(tint);
        for pixel in pixels.pixels_mut() {
            let [pr, pg, pb, _] = pixel.0;
            pixel.0[0] = ((u16::from(pr) * u16::from(r)) / 255) as u8;
            pixel.0[1] = ((u16::from(pg) * u16::from(g)) / 255) as u8;
            pixel.0[2] = ((u16::from(pb) * u16::from(b)) / 255) as u8;
        }
    }
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    super::media_view::MediaTexture::new(Arc::new(RenderImage::new([image::Frame::new(pixels)])), cx)
}

impl Stickers {
    fn new(accent: u32, cx: &mut App) -> Self {
        let soft = mix(accent, 0xffffff, 0.45);
        Self {
            head: sticker(include_bytes!("../assets/pet/ui/head.png"), None, cx),
            heart: sticker(include_bytes!("../assets/pet/ui/heart.png"), None, cx),
            gold: sticker(include_bytes!("../assets/pet/ui/sparkles-gold.png"), None, cx),
            violet: sticker(include_bytes!("../assets/pet/ui/sparkles-violet.png"), None, cx),
            paws: sticker(include_bytes!("../assets/pet/ui/paws.png"), None, cx),
            paw: sticker(include_bytes!("../assets/pet/ui/paw.png"), Some(soft), cx),
            silhouette: sticker(include_bytes!("../assets/pet/ui/silhouette.png"), Some(soft), cx),
            mark: sticker(include_bytes!("../assets/pet/ui/silhouette.png"), None, cx),
        }
    }
}

// ---------------------------------------------------------------------------
// Colours: the whole frame follows the pet's own main colour.
// ---------------------------------------------------------------------------

fn rgb(color: u32) -> [u8; 3] {
    [(color >> 16) as u8, (color >> 8) as u8, color as u8]
}

fn mix(a: u32, b: u32, t: f32) -> u32 {
    let (a, b) = (rgb(a), rgb(b));
    let channel = |i: usize| (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * t).round().clamp(0., 255.) as u32;
    (channel(0) << 16) | (channel(1) << 8) | channel(2)
}

fn hex(color: u32) -> String {
    format!("#{color:06x}")
}

fn color(color: u32) -> gpui::Hsla {
    gpui::rgb(color).into()
}

#[derive(Clone, Copy)]
struct Palette {
    accent: u32,
    title_top: u32,
    title_bottom: u32,
    border: u32,
    body: u32,
    panel: u32,
    soft: u32,
    ink: u32,
}

/// Her colour as a frame colour: same hue, but always a light, friendly
/// tone (a navy coat would otherwise make a gloomy frame).
fn frame_accent(color: u32) -> u32 {
    let [r, g, b] = rgb(color).map(|c| f32::from(c) / 255.);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let delta = max - min;
    let hue = if delta < 1e-4 {
        270.
    } else if max == r {
        60. * ((g - b) / delta).rem_euclid(6.)
    } else if max == g {
        60. * ((b - r) / delta + 2.)
    } else {
        60. * ((r - g) / delta + 4.)
    };
    let light = (max + min) / 2.;
    let saturation = if delta < 1e-4 { 0. } else { delta / (1. - (2. * light - 1.).abs()) };
    let (s, l): (f32, f32) = (if delta < 1e-4 { 0.35 } else { saturation.clamp(0.42, 0.62) }, 0.68);
    let c = (1. - (2. * l - 1.).abs()) * s;
    let x = c * (1. - ((hue / 60.).rem_euclid(2.) - 1.).abs());
    let m = l - c / 2.;
    let (r, g, b) = match hue as u32 / 60 {
        0 => (c, x, 0.),
        1 => (x, c, 0.),
        2 => (0., c, x),
        3 => (0., x, c),
        4 => (x, 0., c),
        _ => (c, 0., x),
    };
    let byte = |v: f32| ((v + m) * 255.).round().clamp(0., 255.) as u32;
    (byte(r) << 16) | (byte(g) << 8) | byte(b)
}

impl Palette {
    fn new(accent: u32) -> Self {
        let accent = frame_accent(accent);
        Self {
            accent,
            title_top: mix(accent, 0xffffff, 0.22),
            title_bottom: mix(accent, 0x000000, 0.04),
            border: mix(accent, 0xffffff, 0.50),
            body: mix(accent, 0xffffff, 0.88),
            panel: mix(accent, 0xffffff, 0.95),
            soft: mix(accent, 0xffffff, 0.78),
            ink: mix(accent, 0x000000, 0.62),
        }
    }
}

/// Window and page geometry for a game (logical px).
#[derive(Clone, Copy)]
struct Geometry {
    content: (f32, f32),
}

impl Geometry {
    fn frame(self) -> (f32, f32) {
        (self.content.0 + 2. * (INSET + PAD), TITLE_H + STRIP_H + self.content.1 + 2. * INSET + FOOT_H)
    }

    fn window(self, collapsed: bool) -> (f32, f32) {
        let (w, h) = self.frame();
        if collapsed { (w + 2. * MARGIN, TITLE_H + 2. * MARGIN) } else { (w + 2. * MARGIN, MARGIN + h + TAIL_H + 4.) }
    }

    fn page(self) -> (f32, f32) {
        (MARGIN + PAD + INSET, MARGIN + TITLE_H + STRIP_H + INSET)
    }
}

// ---------------------------------------------------------------------------
// The frame window
// ---------------------------------------------------------------------------

#[derive(Clone)]
enum Avatar {
    Head,
    Sprite { art: Arc<crate::pet::PetArt>, row: usize, aspect: f32 },
}

#[derive(Clone)]
struct FrameData {
    title: SharedString,
    say: SharedString,
    help: Option<SharedString>,
    loading: Option<LoadView>,
    collapsed: bool,
    tail: Option<f32>,
    avatar: Avatar,
    geometry: Geometry,
    palette: Palette,
    stickers: Arc<Stickers>,
}

pub(super) struct GameFrame {
    desktop: WeakEntity<Desktop>,
    data: FrameData,
}

#[derive(Clone, Copy)]
enum FrameAction {
    Help,
    Collapse,
    Close,
    Retry,
    OpenAnyway,
}

impl GameFrame {
    fn act(&self, action: FrameAction) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static {
        let desktop = self.desktop.clone();
        move |_, _, cx| {
            cx.stop_propagation();
            let desktop = desktop.clone();
            cx.defer(move |cx| {
                let _ = desktop.update(cx, |this, cx| match action {
                    FrameAction::Help => this.pet_game_help(cx),
                    FrameAction::Collapse => this.pet_game_collapse(cx),
                    FrameAction::Close => this.pet_game_close(cx),
                    FrameAction::Retry => this.pet_game_retry(cx),
                    FrameAction::OpenAnyway => this.pet_game_open_anyway(cx),
                });
            });
        }
    }
}

fn round_button(id: &'static str, glyph: &'static str, ink: u32, hover: u32) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .size(px(28.))
        .flex_none()
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(15.))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(color(ink))
        .cursor_pointer()
        .hover(move |style| style.bg(color(hover)))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(glyph)
}

impl Render for GameFrame {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let data = &self.data;
        let palette = data.palette;
        let (frame_w, frame_h) = data.geometry.frame();
        let stickers = data.stickers.clone();
        let title_ink = 0xffffff;
        let hover = mix(palette.accent, 0xffffff, 0.45);
        let mut title = div()
            .id("game-title")
            .relative()
            .h(px(TITLE_H))
            .flex_none()
            .w_full()
            .when(data.collapsed, |title| title.rounded(px(RADIUS - 2.)))
            .when(!data.collapsed, |title| title.rounded_t(px(RADIUS - 2.)))
            .bg(gpui::linear_gradient(
                180.,
                gpui::linear_color_stop(color(palette.title_top), 0.),
                gpui::linear_color_stop(color(palette.title_bottom), 1.),
            ))
            .flex()
            .items_center()
            .px(px(12.))
            .on_mouse_down(MouseButton::Left, {
                let desktop = self.desktop.clone();
                move |_, window, cx| {
                    if !native::PHYSICAL {
                        window.start_window_move();
                        return;
                    }
                    let desktop = desktop.clone();
                    cx.defer(move |cx| {
                        let _ = desktop.update(cx, |this, cx| this.pet_game_drag_start(cx));
                    });
                }
            })
            .child(img(stickers.paws.pixels.clone()).absolute().left(px(10.)).top(px(5.)).w(px(36.)).h(px(32.)).opacity(0.55))
            .child(div().w(px(84.)).flex_none())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .child(img(stickers.mark.pixels.clone()).w(px(26.)).h(px(22.)))
                    .child(
                        div()
                            .text_size(px(19.))
                            .font_weight(gpui::FontWeight::BLACK)
                            .text_color(color(title_ink))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(data.title.clone()),
                    )
                    .child(img(stickers.gold.pixels.clone()).w(px(18.)).h(px(20.))),
            )
            .child(
                div()
                    .w(px(84.))
                    .flex_none()
                    .flex()
                    .justify_end()
                    .gap(px(2.))
                    .child(round_button("game-help", "?", title_ink, hover).on_click(self.act(FrameAction::Help)))
                    .child(round_button("game-collapse", if data.collapsed { "▢" } else { "—" }, title_ink, hover).on_click(self.act(FrameAction::Collapse)))
                    .child(round_button("game-close", "✕", title_ink, hover).on_click(self.act(FrameAction::Close))),
            );
        if data.collapsed {
            title = title.border_2().border_color(color(palette.border));
            return div()
                .size_full()
                .font(crate::style::interface_font())
                .child(div().absolute().left(px(MARGIN)).top(px(MARGIN)).w(px(frame_w)).shadow(shadow()).rounded(px(RADIUS)).child(title));
        }
        let avatar = match &data.avatar {
            Avatar::Head => img(stickers.head.pixels.clone()).w(px(48.)).h(px(42.)).into_any_element(),
            Avatar::Sprite { art, row, aspect } => {
                let (w, h) = if *aspect >= 1. { (46., 46. / aspect) } else { (46. * aspect, 46.) };
                div()
                    .size(px(46.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(super::pet_view::sprite_cell(art, *row, 0, w, h))
                    .into_any_element()
            }
        };
        let strip = div()
            .h(px(STRIP_H))
            .flex_none()
            .flex()
            .items_center()
            .px(px(14.))
            .gap(px(6.))
            .child(div().flex_none().child(avatar))
            .child(
                div()
                    .min_w_0()
                    .max_w(px(frame_w - 150.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(14.))
                    .py(px(6.))
                    .rounded_full()
                    .bg(color(0xffffff))
                    .border_2()
                    .border_color(color(palette.soft))
                    .text_size(px(15.))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(color(palette.ink))
                    .child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(data.say.clone()))
                    .child(img(stickers.heart.pixels.clone()).w(px(16.)).h(px(14.)).flex_none()),
            )
            .child(div().flex_1())
            .child(img(stickers.gold.pixels.clone()).w(px(20.)).h(px(22.)).opacity(0.9))
            .child(img(stickers.violet.pixels.clone()).w(px(22.)).h(px(19.)).opacity(0.75));
        let (content_w, content_h) = data.geometry.content;
        let panel = div()
            .mx(px(PAD))
            .w(px(content_w + 2. * INSET))
            .h(px(content_h + 2. * INSET))
            .flex_none()
            .rounded(px(18.))
            .bg(color(palette.panel))
            .border_1()
            .border_color(color(mix(palette.border, 0xffffff, 0.5)))
            .when_some(data.help.clone(), |panel, help| {
                panel.p(px(22.)).flex().flex_col().gap(px(14.)).child(
                    div().text_size(px(17.)).font_weight(gpui::FontWeight::BLACK).text_color(color(palette.ink)).child(tr("怎么玩")),
                )
                .child(div().text_size(px(14.)).line_height(px(23.)).text_color(color(palette.ink)).child(help))
                .child(
                    div().flex().child(
                        div()
                            .id("game-help-done")
                            .px(px(18.))
                            .py(px(7.))
                            .rounded(px(12.))
                            .bg(color(palette.accent))
                            .text_color(color(0xffffff))
                            .font_weight(gpui::FontWeight::BOLD)
                            .cursor_pointer()
                            .child(tr("知道了"))
                            .on_click(self.act(FrameAction::Help)),
                    ),
                )
            });
        let panel = match (&data.help, &data.loading) {
            (None, Some(view)) => panel.child(loading_screen(view, palette, self.act(FrameAction::Retry), self.act(FrameAction::OpenAnyway))),
            _ => panel,
        };
        let foot = div()
            .h(px(FOOT_H))
            .flex_none()
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .child(div().w(px(90.)).h(px(2.)).rounded_full().bg(color(palette.soft)))
            .child(img(stickers.silhouette.pixels.clone()).w(px(20.)).h(px(17.)))
            .child(div().w(px(90.)).h(px(2.)).rounded_full().bg(color(palette.soft)))
            .child(img(stickers.paw.pixels.clone()).absolute().right(px(16.)).bottom(px(4.)).w(px(22.)).h(px(19.)));
        let frame = div()
            .absolute()
            .left(px(MARGIN))
            .top(px(MARGIN))
            .w(px(frame_w))
            .h(px(frame_h))
            .rounded(px(RADIUS))
            .border_2()
            .border_color(color(palette.border))
            .bg(color(palette.body))
            .shadow(shadow())
            .flex()
            .flex_col()
            .child(title)
            .child(strip)
            .child(panel)
            .child(foot);
        let tail = data.tail.map(|tail_x| {
            let (body, border) = (color(palette.body), color(palette.border));
            canvas(|_, _, _| {}, move |bounds, _, window, _| {
                let origin = bounds.origin;
                let base_y = MARGIN + frame_h - 2.;
                let tip_y = MARGIN + frame_h + TAIL_H;
                let base = tail_x.clamp(MARGIN + RADIUS + TAIL_W / 2., MARGIN + frame_w - RADIUS - TAIL_W / 2.);
                // The tip leans toward her when she isn't right under the base.
                let tip = (tail_x).clamp(base - 26., base + 26.);
                let at = |x: f32, y: f32| point(origin.x + px(x), origin.y + px(y));
                let mut fill = PathBuilder::fill();
                fill.move_to(at(base - TAIL_W / 2., base_y - 1.));
                fill.curve_to(at(tip, tip_y), at(base - TAIL_W / 6., base_y + TAIL_H * 0.45));
                fill.curve_to(at(base + TAIL_W / 2., base_y - 1.), at(base + TAIL_W / 8., base_y + TAIL_H * 0.35));
                fill.close();
                if let Ok(path) = fill.build() {
                    window.paint_path(path, body);
                }
                let mut edge = PathBuilder::stroke(px(2.));
                edge.move_to(at(base - TAIL_W / 2., base_y + 1.));
                edge.curve_to(at(tip, tip_y), at(base - TAIL_W / 6., base_y + TAIL_H * 0.45));
                edge.curve_to(at(base + TAIL_W / 2., base_y + 1.), at(base + TAIL_W / 8., base_y + TAIL_H * 0.35));
                if let Ok(path) = edge.build() {
                    window.paint_path(path, border);
                }
            })
            .absolute()
            .size_full()
        });
        div()
            .size_full()
            .relative()
            .font(crate::style::interface_font())
            .child(frame)
            .children(tail)
    }
}

/// The loading screen inside the panel: bouncing dots in her colour, what
/// is going on, a bar, and (when stuck or failed) retry / open anyway.
fn loading_screen(
    view: &LoadView,
    palette: Palette,
    retry: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    open: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let accent = color(palette.accent);
    let dots = div().h(px(26.)).flex().items_end().gap(px(9.)).children((0..3u32).map(|index| {
        div().size(px(12.)).rounded_full().bg(accent).with_animation(
            ("game-loading-dot", index),
            gpui::Animation::new(Duration::from_millis(1100)).repeat(),
            move |dot, t| {
                // Each dot hops in turn (0.15 s apart), then rests.
                let phase = (t - index as f32 * 0.136).rem_euclid(1.);
                let hop = if phase < 0.8 { (phase / 0.8 * std::f32::consts::PI).sin() } else { 0. };
                dot.mb(px(hop * 9.)).opacity(0.45 + 0.55 * hop)
            },
        )
    }));
    let track = div().w(px(180.)).h(px(6.)).rounded_full().bg(color(palette.soft)).overflow_hidden().relative();
    let bar = match view.fraction {
        Some(fraction) => track.child(div().h_full().w(px(180. * fraction.max(0.04))).rounded_full().bg(accent)).into_any_element(),
        None => track
            .child(div().absolute().top_0().h_full().w(px(72.)).rounded_full().bg(accent).with_animation(
                "game-loading-bar",
                gpui::Animation::new(Duration::from_millis(1300)).repeat().with_easing(gpui::ease_in_out),
                |bar, t| bar.left(px(-72. + t * 252.)),
            ))
            .into_any_element(),
    };
    let button = |id: &'static str, label: &'static str, primary: bool| {
        div()
            .id(id)
            .px(px(18.))
            .py(px(7.))
            .rounded(px(12.))
            .when(primary, |button| button.bg(accent).text_color(color(0xffffff)))
            .when(!primary, |button| button.bg(color(0xffffff)).border_1().border_color(color(palette.soft)).text_color(color(palette.ink)))
            .font_weight(gpui::FontWeight::BOLD)
            .text_size(px(14.))
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(tr(label))
    };
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(14.))
        .px(px(28.))
        .text_color(color(palette.ink))
        .when(!view.failed, |screen| screen.child(dots))
        .when(view.failed, |screen| {
            screen.child(div().size(px(40.)).rounded_full().bg(color(palette.soft)).flex().items_center().justify_center().text_size(px(20.)).font_weight(gpui::FontWeight::BLACK).text_color(accent).child("!"))
        })
        .child(div().text_size(px(17.)).font_weight(gpui::FontWeight::BLACK).text_center().child(view.title.clone()))
        .when_some(view.detail.clone(), |screen, detail| {
            screen.child(div().text_size(px(13.)).text_center().text_color(color(mix(palette.ink, palette.panel, 0.3))).child(detail))
        })
        .when(!view.failed, |screen| screen.child(bar))
        .when_some(view.hint.clone(), |screen, hint| {
            screen.child(div().text_size(px(13.)).text_center().text_color(color(mix(palette.ink, palette.panel, 0.35))).child(hint))
        })
        .when(view.actions, |screen| {
            screen.child(
                div()
                    .mt(px(4.))
                    .flex()
                    .gap(px(10.))
                    .child(button("game-loading-retry", "重试", true).on_click(retry))
                    .child(button("game-loading-open", "仍然打开", false).on_click(open)),
            )
        })
}

/// What the loading screen says: what failed, what is downloading, or how
/// far it got.
fn load_view(failed: &[String], downloads: &[(String, u64, Option<u64>)], done: u32, waited: Duration) -> LoadView {
    if !failed.is_empty() {
        return LoadView {
            title: tr("有游戏组件没下载下来").into(),
            detail: Some(failed.join("、").into()),
            hint: Some(tr("检查一下网络，再试一次吧").into()),
            fraction: None,
            actions: true,
            failed: true,
        };
    }
    let slow = waited >= LOADING_SLOW;
    let mb = |bytes: u64| format!("{:.1}", bytes as f64 / (1024. * 1024.));
    let (title, detail, fraction, hint) = match downloads.first() {
        Some((name, received, total)) => (
            crate::i18n::format_text!("正在下载 {}…", "Downloading {}…", name),
            Some(match total {
                Some(total) => format!("{} / {} MB", mb(*received), mb(*total)),
                None if *received > 0 => format!("{} MB", mb(*received)),
                None => String::new(),
            })
            .filter(|detail| !detail.is_empty()),
            total.filter(|total| *total > 0).map(|total| (*received as f32 / total as f32).clamp(0., 1.)),
            tr(if slow { "比平时久一点，再等等～" } else { "第一次玩要联网下载，之后就快了" }),
        ),
        None => (
            tr("正在准备游戏…").to_owned(),
            (done > 0).then(|| crate::i18n::format_text!("已载入 {} 个文件", "{} files loaded", done)),
            None,
            tr(if slow { "比平时久一点，再等等～" } else { "" }),
        ),
    };
    LoadView {
        title: title.into(),
        detail: detail.map(Into::into),
        hint: (!hint.is_empty()).then(|| hint.to_owned().into()),
        fraction,
        actions: waited >= LOADING_STUCK,
        failed: false,
    }
}

fn shadow() -> Vec<gpui::BoxShadow> {
    vec![gpui::BoxShadow {
        color: gpui::hsla(0.72, 0.3, 0.25, 0.22),
        offset: point(px(0.), px(6.)),
        blur_radius: px(14.),
        spread_radius: px(0.),
        inset: false,
    }]
}

// ---------------------------------------------------------------------------
// The page: system web view, or the default browser
// ---------------------------------------------------------------------------

#[cfg(any(windows, target_os = "macos"))]
fn build_view<W: wry::raw_window_handle::HasWindowHandle>(parent: &W, recipe: Recipe) -> anyhow::Result<(wry::WebView, wry::WebContext)> {
    let Recipe { assets, bridge, inbox, background, at, size: (width, height) } = recipe;
    use wry::{
        Rect, WebViewBuilder,
        dpi::{LogicalPosition, LogicalSize},
        http::{Response, header::CONTENT_TYPE},
    };
    let dir = dirs::config_dir().ok_or_else(|| anyhow::anyhow!("no config dir"))?.join("HermesDesktopLite").join("webview");
    let mut context = wry::WebContext::new(Some(dir));
    let [r, g, b] = rgb(background);
    let builder = WebViewBuilder::new_with_web_context(&mut context)
        .with_asynchronous_custom_protocol("petgame".into(), move |_, request, responder| {
            // Folder files and libraries may need the gateway or the network:
            // answer off the web view's thread.
            let assets = assets.clone();
            let path = request.uri().path().to_owned();
            let _ = std::thread::Builder::new().name("pet-game-file".into()).spawn(move || {
                let response = match assets.get(&path) {
                    Some((body, kind)) => Response::builder().status(200).header(CONTENT_TYPE, kind).body(body.into_owned()),
                    None => Response::builder().status(404).header(CONTENT_TYPE, "text/plain").body(b"not found".to_vec()),
                };
                responder.respond(response.unwrap_or_else(|_| Response::new(Vec::new())));
            });
        })
        .with_initialization_script(bridge)
        .with_ipc_handler(move |request| {
            if request.body().len() <= 64 * 1024 {
                inbox.lock().map(|mut inbox| inbox.push_back(request.into_body())).ok();
            }
        })
        .with_navigation_handler(|url| {
            url.starts_with("petgame://") || url.starts_with("http://petgame.") || url.starts_with("https://petgame.") || url == "about:blank"
        })
        .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
        .with_background_color((r, g, b, 255))
        .with_devtools(cfg!(debug_assertions))
        .with_hotkeys_zoom(false)
        .with_clipboard(false)
        // Hidden until the page is parsed: the frame shows the loading screen.
        .with_visible(false)
        .with_focused(true)
        .with_bounds(Rect {
            position: LogicalPosition::new(at.0, at.1).into(),
            size: LogicalSize::new(width, height).into(),
        })
        .with_url("petgame://game/index.html");
    let view = builder.build_as_child(parent)?;
    Ok((view, context))
}

#[cfg(windows)]
mod web_thread {
    use std::{
        num::NonZeroIsize,
        sync::{Arc, Mutex, mpsc},
        time::Duration,
    };

    use wry::raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle};

    pub enum Command {
        Eval(String),
        Reload,
        Show(bool),
        Quit,
    }

    /// The bubble window, seen from the web view's thread.
    struct Parent(isize);

    impl HasWindowHandle for Parent {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            let hwnd = NonZeroIsize::new(self.0).ok_or(HandleError::Unavailable)?;
            // SAFETY: the bubble window outlives this thread's web view: it is
            // only removed after Quit is sent, and destroying a parent tears
            // its children down through this thread's message loop.
            Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(Win32WindowHandle::new(hwnd))) })
        }
    }

    pub struct Host {
        commands: mpsc::Sender<Command>,
        failed: Arc<Mutex<Option<String>>>,
    }

    impl Host {
        pub fn send(&self, command: Command) {
            let _ = self.commands.send(command);
        }

        /// Why the web view couldn't be built, once.
        pub fn failure(&self) -> Option<String> {
            self.failed.lock().ok()?.take()
        }
    }

    impl Drop for Host {
        fn drop(&mut self) {
            let _ = self.commands.send(Command::Quit);
        }
    }

    pub(super) fn start(parent: isize, recipe: super::Recipe) -> Host {
        let (commands, inbox) = mpsc::channel();
        let failed = Arc::new(Mutex::new(None));
        let report = failed.clone();
        let spawned = std::thread::Builder::new().name("pet-game-view".into()).spawn(move || {
            use windows_sys::Win32::UI::WindowsAndMessaging::{DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage};
            let (view, _context) = match super::build_view(&Parent(parent), recipe) {
                Ok(built) => built,
                Err(error) => {
                    report.lock().map(|mut slot| *slot = Some(format!("{error:#}"))).ok();
                    return;
                }
            };
            loop {
                // SAFETY: plain Win32 message pumping for this thread's windows.
                unsafe {
                    let mut message: MSG = std::mem::zeroed();
                    while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                        TranslateMessage(&message);
                        DispatchMessageW(&message);
                    }
                }
                match inbox.recv_timeout(Duration::from_millis(8)) {
                    Ok(Command::Eval(script)) => {
                        let _ = view.evaluate_script(&script);
                    }
                    Ok(Command::Reload) => {
                        let _ = view.reload();
                    }
                    Ok(Command::Show(visible)) => {
                        let _ = view.set_visible(visible);
                        if visible {
                            let _ = view.focus();
                        }
                    }
                    Ok(Command::Quit) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
            }
        });
        if let Err(error) = spawned {
            failed.lock().map(|mut slot| *slot = Some(error.to_string())).ok();
        }
        Host { commands, failed }
    }
}

impl Surface {
    fn deliver(&self, message: &Value) {
        let script = format!("window.__petDeliver && window.__petDeliver({message});");
        match self {
            #[cfg(windows)]
            Surface::Thread(host) => host.send(web_thread::Command::Eval(script)),
            #[cfg(target_os = "macos")]
            Surface::View { view, .. } => {
                let _ = view.evaluate_script(&script);
            }
            Surface::Browser(server) => {
                let _ = script;
                server.send(message.to_string());
            }
            Surface::Pending => {}
        }
    }

    /// Load the page again (retry after a failed library).
    fn reload(&self) {
        match self {
            #[cfg(windows)]
            Surface::Thread(host) => host.send(web_thread::Command::Reload),
            #[cfg(target_os = "macos")]
            Surface::View { view, .. } => {
                let _ = view.reload();
            }
            Surface::Browser(_) | Surface::Pending => {}
        }
    }

    fn show(&self, _visible: bool) {
        #[cfg(windows)]
        if let Surface::Thread(host) = self {
            host.send(web_thread::Command::Show(_visible));
        }
        #[cfg(target_os = "macos")]
        if let Surface::View { view, .. } = self {
            let _ = view.set_visible(_visible);
            if _visible {
                let _ = view.focus();
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Desktop side
// ---------------------------------------------------------------------------

impl Desktop {
    pub(super) fn pet_game(&self, id: &str) -> Option<&Game> {
        self.pet.games.catalog.iter().find(|game| game.id == id)
    }

    fn pet_game_palette(&self) -> Palette {
        Palette::new(self.pet.art.as_ref().map_or(DEFAULT_ACCENT, |art| art.accent))
    }

    fn pet_game_stickers(&mut self, accent: u32, cx: &mut App) -> Arc<Stickers> {
        if let Some((cached, stickers)) = &self.pet.games.stickers
            && *cached == accent
        {
            return stickers.clone();
        }
        let stickers = Arc::new(Stickers::new(accent, cx));
        self.pet.games.stickers = Some((accent, stickers.clone()));
        stickers
    }

    /// The pet's head on screen, in logical screen px: (centre x, top y),
    /// plus the work area it is in.
    fn pet_game_anchor(&self) -> Option<((f32, f32), Option<(f32, f32, f32, f32)>)> {
        if !self.pet_overlay_active() {
            return None;
        }
        let overlay = self.pet.view.overlay.as_ref()?;
        let [sx, sy] = self.settings.display.pet.desktop_spot?;
        let scale = if native::PHYSICAL { overlay.scale.max(0.5) } else { 1. };
        let (w, h) = self.pet.size();
        let head = (sx / scale + w / 2., sy / scale + h * 0.14);
        let work = native::work_area(sx + w * scale / 2., sy + h * scale / 2.)
            .map(|(left, top, right, bottom)| (left / scale, top / scale, right / scale, bottom / scale));
        Some((head, work))
    }

    #[allow(clippy::too_many_arguments)]
    fn pet_game_frame_data(
        &mut self,
        game: &Game,
        collapsed: bool,
        help: bool,
        tail: Option<f32>,
        say: SharedString,
        loading: Option<LoadView>,
        cx: &mut App,
    ) -> FrameData {
        let palette = self.pet_game_palette();
        let english = is_english();
        let avatar = match &self.pet.art {
            // Her drawn head only fits Xiaoke in her own clothes.
            Some(art)
                if self.pet.meta.name() != crate::pet_bundle::NAME
                    || self.settings.display.pet.outfit_of.contains_key(&self.pet.meta.slug) =>
            {
                Avatar::Sprite {
                art: art.clone(),
                row: self.pet.layout.state_row(PetState::Idle),
                    aspect: self.pet.layout.frame_w as f32 / self.pet.layout.frame_h.max(1) as f32,
                }
            }
            _ => Avatar::Head,
        };
        FrameData {
            title: game.name(english).to_owned().into(),
            say,
            help: help.then(|| game.help(english).to_owned().into()),
            loading,
            collapsed,
            tail,
            avatar,
            geometry: Geometry { content: (game.width, game.height) },
            palette,
            stickers: self.pet_game_stickers(palette.accent, cx),
        }
    }

    fn pet_game_info_saved(&self, id: &str) -> String {
        self.settings
            .display
            .pet
            .souls
            .get(&self.pet_slug())
            .and_then(|soul| soul.games.get(id))
            .map(|stats| stats.saved.clone())
            .unwrap_or_default()
    }

    /// What the page may load: its folder and the libraries (this device's
    /// cache, then the gateway's shared copy, then CDNs).
    fn pet_game_assets(
        &self,
        game: &Game,
        page: Arc<str>,
        missing: crate::pet_game_files::Missing,
        progress: crate::pet_game_files::Progress,
    ) -> crate::pet_game_files::Assets {
        use crate::pet_game_files::{Assets, Libs};
        let local = crate::settings::Settings::config_dir().ok().map(|dir| dir.join("pet-libs"));
        let gateway = self.gateway.clone().map(|gateway| (gateway, self.runtime.clone(), format!("{}/.lib", self.pet_pets_root())));
        Assets { page, folder: game.folder.clone(), libs: Arc::new(Libs::new(local, gateway)), missing, progress }
    }

    fn pet_game_bridge(&self, game: &Game, base: Option<&str>) -> String {
        let palette = self.pet_game_palette();
        let soul = self.settings.display.pet.souls.get(&self.pet_slug());
        let vitals = soul.map(|soul| soul.vitals.clone()).unwrap_or_default();
        let owner = soul.and_then(|soul| soul.persona.as_ref()).map(|persona| persona.call_user.clone()).unwrap_or_default();
        let saved = self.pet_game_info_saved(&game.id);
        pet_games::bridge_script(
            &pet_games::Info {
                name: self.pet.meta.name(),
                english: is_english(),
                owner: &owner,
                mood: vitals.mood,
                energy: vitals.energy,
                level: vitals.level(),
                theme: [hex(palette.accent), hex(palette.soft), hex(palette.ink)],
                saved: &saved,
                game,
                cover: (hex(palette.panel), tr("马上就好…")),
            },
            base,
        )
    }

    /// Open a game: in the bubble window next to her, or in the browser.
    pub(super) fn pet_game_open(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        if let Some(session) = &self.pet.games.session {
            if session.game.id == id {
                if session.collapsed {
                    self.pet_game_collapse(cx);
                }
                return true;
            }
            self.pet_game_close(cx);
        }
        let Some(game) = self.pet_game(id).cloned() else { return false };
        self.pet.games.invite = None;
        self.pet.bubble = None;
        let inbox: Inbox = Arc::new(Mutex::new(VecDeque::new()));
        let greeting: SharedString = match self.pet.meta.name() {
            name if is_english() => format!("{name} wants to play {}!", game.name(true)),
            _ => format!("来玩{}吧！", game.name(false)),
        }
        .into();
        let pump = cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                if view.update(cx, |this, cx| this.pet_game_tick(cx)).map_or(true, |alive| !alive) {
                    break;
                }
            }
        });
        let embedded = cfg!(any(windows, target_os = "macos"));
        let mut session = Session {
            game: game.clone(),
            handle: None,
            frame: None,
            surface: Surface::Pending,
            inbox: inbox.clone(),
            notes: Vec::new(),
            errors: Vec::new(),
            missing: Default::default(),
            progress: Default::default(),
            loading: Some(Loading::new()),
            ended: false,
            ask: None,
            last_say: None,
            last_move: None,
            opened: Instant::now(),
            collapsed: false,
            help: false,
            tail: None,
            _pump: pump,
            hwnd: None,
            drag: None,
            _drag_pump: None,
            follow: false,
        };
        if !embedded {
            return self.pet_game_in_browser(session, cx);
        }
        let geometry = Geometry { content: (game.width, game.height) };
        let (win_w, win_h) = geometry.window(false);
        let (origin, tail) = self.pet_game_place(geometry, cx);
        session.tail = tail;
        let data = self.pet_game_frame_data(&game, false, false, tail, greeting, None, cx);
        let weak = cx.entity().downgrade();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(origin.0), px(origin.1)), size(px(win_w), px(win_h))))),
            titlebar: None,
            focus: true,
            show: true,
            kind: WindowKind::PopUp,
            is_movable: true,
            is_resizable: false,
            is_minimizable: false,
            window_background: WindowBackgroundAppearance::Transparent,
            #[cfg(target_os = "linux")]
            window_decorations: Some(gpui::WindowDecorations::Client),
            ..Default::default()
        };
        self.pet.games.session = Some(session);
        App::defer(cx, move |cx| {
            let mut frame = None;
            let desktop = weak.clone();
            let result = cx.open_window(options, |window, cx| {
                let entity = cx.new(|_| GameFrame { desktop, data });
                frame = Some(entity.clone());
                prepare_frame_window(window);
                cx.new(|cx| Root::new(entity, window, cx).bg(gpui::transparent_black()))
            });
            let _ = weak.update(cx, |this, cx| this.pet_game_window_opened(result.ok(), frame, cx));
        });
        true
    }

    /// Where the bubble goes: its tail tip just above her head, kept on
    /// screen. Returns the window origin and the tail's x inside it.
    fn pet_game_place(&self, geometry: Geometry, cx: &mut Context<Self>) -> ((f32, f32), Option<f32>) {
        let (win_w, win_h) = geometry.window(false);
        if let Some(((head_x, head_y), work)) = self.pet_game_anchor() {
            let (left, top, right, bottom) = work.unwrap_or((0., 0., 1e5, 1e5));
            let x = (head_x - win_w / 2.).clamp(left, (right - win_w).max(left));
            let mut y = head_y - win_h + 6.;
            let mut tail = Some(head_x - x);
            if y < top {
                // No room above her: stay on screen beside her, no tail.
                y = top.max((bottom - win_h).min(top + 8.));
                tail = None;
            }
            return ((x, y), tail);
        }
        // Inside the main window: centred over it.
        let main = self.window_handle.update(cx, |_, window, _| window.bounds()).ok();
        let (x, y) = main.map_or((200., 120.), |bounds| {
            (
                f32::from(bounds.origin.x) + (f32::from(bounds.size.width) - win_w) / 2.,
                f32::from(bounds.origin.y) + (f32::from(bounds.size.height) - win_h) / 2.,
            )
        });
        ((x.max(0.), y.max(0.)), None)
    }

    fn pet_game_window_opened(&mut self, handle: Option<WindowHandle<Root>>, frame: Option<Entity<GameFrame>>, cx: &mut Context<Self>) {
        let Some(session) = self.pet.games.session.as_mut() else {
            if let Some(handle) = handle {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            }
            return;
        };
        let (Some(handle), Some(frame)) = (handle, frame) else {
            let session = self.pet.games.session.take().expect("session");
            self.pet_game_in_browser(session, cx);
            return;
        };
        session.handle = Some(handle);
        session.frame = Some(frame);
        session.hwnd = handle.update(cx, |_, window, _| native::raw(window)).ok().flatten();
        let game = session.game.clone();
        let inbox = session.inbox.clone();
        #[cfg(any(windows, target_os = "macos"))]
        let (missing, progress) = (session.missing.clone(), session.progress.clone());
        #[cfg(any(windows, target_os = "macos"))]
        let recipe = Recipe {
            assets: Arc::new(self.pet_game_assets(&game, game.page.clone(), missing, progress)),
            bridge: self.pet_game_bridge(&game, None),
            inbox,
            background: self.pet_game_palette().panel,
            at: Geometry { content: (game.width, game.height) }.page(),
            size: (game.width, game.height),
        };
        #[cfg(windows)]
        let built: anyhow::Result<anyhow::Result<Surface>> = handle
            .update(cx, |_, window, _| native::raw(window))
            .map(|hwnd| hwnd.map(|hwnd| Surface::Thread(web_thread::start(hwnd, recipe))).ok_or_else(|| anyhow::anyhow!("no window handle")));
        #[cfg(target_os = "macos")]
        let built = handle.update(cx, |_, window, _| build_view(&*window, recipe).map(|(view, context)| Surface::View { view, _context: context }));
        #[cfg(not(any(windows, target_os = "macos")))]
        let built: anyhow::Result<anyhow::Result<Surface>> = Ok(Err(anyhow::anyhow!("no web view")));
        match built {
            Ok(Ok(surface)) => {
                if let Some(session) = self.pet.games.session.as_mut() {
                    session.surface = surface;
                }
            }
            result => {
                let reason = match result {
                    Ok(Err(error)) => format!("{error:#}"),
                    Err(error) => format!("{error:#}"),
                    Ok(Ok(_)) => String::new(),
                };
                eprintln!("pet game web view failed: {reason}");
                let mut session = self.pet.games.session.take().expect("session");
                if let Some(handle) = session.handle.take() {
                    let _ = handle.update(cx, |_, window, _| window.remove_window());
                }
                session.frame = None;
                self.pet_game_in_browser(session, cx);
            }
        }
        self.pet_repaint(cx);
    }

    /// No web view to embed: serve the page locally and open the browser.
    fn pet_game_in_browser(&mut self, mut session: Session, cx: &mut Context<Self>) -> bool {
        let game = session.game.clone();
        let (missing, progress) = (session.missing.clone(), session.progress.clone());
        let assets_for = |base: &str| {
            let page = pet_games::with_bridge(&game.page, &self.pet_game_bridge(&game, Some(base)));
            self.pet_game_assets(&game, Arc::from(page), missing, progress)
        };
        match Server::start(assets_for, session.inbox.clone()) {
            Ok(server) => {
                cx.open_url(&server.url);
                session.surface = Surface::Browser(server);
                self.pet.games.session = Some(session);
                self.pet_say(tr("游戏在浏览器里打开啦～").to_owned(), None, BubbleKind::Info);
                true
            }
            Err(error) => {
                eprintln!("pet game server failed: {error:#}");
                self.pet_say(tr("游戏打不开，等会儿再试试吧").to_owned(), None, BubbleKind::Failed);
                false
            }
        }
    }

    /// Update the frame window's contents.
    fn pet_game_refresh(&mut self, say: Option<SharedString>, cx: &mut Context<Self>) {
        let Some(session) = &self.pet.games.session else { return };
        let Some(frame) = session.frame.clone() else { return };
        let (game, collapsed, help, tail) = (session.game.clone(), session.collapsed, session.help, session.tail);
        let loading = session.loading.as_ref().and_then(|loading| loading.view.clone());
        let current = frame.read(cx).data.say.clone();
        let data = self.pet_game_frame_data(&game, collapsed, help, tail, say.unwrap_or(current), loading, cx);
        frame.update(cx, |frame, cx| {
            frame.data = data;
            cx.notify();
        });
    }

    pub(super) fn pet_game_help(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.pet.games.session.as_mut() else { return };
        if session.collapsed {
            return;
        }
        session.help = !session.help;
        session.surface.show(session.page_shown());
        self.pet_game_refresh(None, cx);
    }

    pub(super) fn pet_game_collapse(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.pet.games.session.as_mut() else { return };
        session.collapsed = !session.collapsed;
        let collapsed = session.collapsed;
        session.surface.show(session.page_shown());
        let geometry = Geometry { content: (session.game.width, session.game.height) };
        if let Some(handle) = session.handle {
            let (w, h) = geometry.window(collapsed);
            let _ = handle.update(cx, |_, window, _| window.resize(size(px(w), px(h))));
        }
        self.pet_game_refresh(None, cx);
    }

    /// Close the game: score what's left, tell her brain.
    pub(super) fn pet_game_close(&mut self, cx: &mut Context<Self>) {
        let Some(mut session) = self.pet.games.session.take() else { return };
        if let Some(handle) = session.handle {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
        let english = is_english();
        let name = session.game.name(english).to_owned();
        if let Some((id, _)) = session.ask {
            session.surface.deliver(&pet_games::reply_message(id, false, json!("closed")));
        }
        if !session.ended && session.opened.elapsed() >= Duration::from_secs(40) {
            let minutes = (session.opened.elapsed().as_secs() / 60).max(1);
            self.pet_brain_note(
                if english {
                    format!("Your owner played “{name}” with you for about {minutes} min and closed it before a round finished.")
                } else {
                    format!("主人和你玩了大约 {minutes} 分钟「{name}」，没玩完一局就关掉了。")
                },
                false,
            );
        }
        let missing = session.missing.lock().map(|paths| paths.clone()).unwrap_or_default();
        for path in missing {
            let error = format!("file not found: {path}");
            if session.errors.len() < ERRORS_MAX && !session.errors.contains(&error) {
                session.errors.push(error);
            }
        }
        if !session.errors.is_empty() && !session.game.builtin {
            let slug = self.pet_slug();
            self.pet_brain_note(pet_games::errors_note(&session.game, &slug, &session.errors, english), false);
        }
        drop(session);
        self.pet_repaint(cx);
        self.schedule_save(cx);
    }

    /// The brain (or a habit) asks the owner to play.
    pub(super) fn pet_game_invite(&mut self, invite: pet_games::Invite, from_brain: bool) {
        if self.pet.games.session.is_some() {
            return;
        }
        if from_brain && !self.settings.display.pet.play.invite_games {
            return;
        }
        let Some(game) = self.pet_game(&invite.game).cloned() else {
            // Maybe she just made it: wait for it to arrive.
            self.pet.games.awaiting = Some((Pending { invite, from_brain }, Instant::now()));
            self.pet.games.sync.soon();
            return;
        };
        let english = is_english();
        let text = invite.say.unwrap_or_else(|| {
            if english { format!("Want to play {} with me?", game.name(true)) } else { format!("要不要和我玩「{}」？", game.name(false)) }
        });
        self.pet.games.invite = Some(Invite {
            text: text.into(),
            choices: vec![(tr("好呀").into(), game.id.clone())],
            until: Instant::now() + INVITE_FOR,
            from_brain,
        });
        self.pet.bubble = None;
        self.pet.view.pops += 1;
        self.pet_play_emote("wave");
    }

    /// The menu's "play": she offers what she knows.
    pub(super) fn pet_game_offer(&mut self) {
        if self.pet.games.session.is_some() {
            return;
        }
        let english = is_english();
        let choices: Vec<(SharedString, String)> = self
            .pet
            .games
            .catalog
            .iter()
            .take(4)
            .map(|game| (format!("{} {}", game.icon, game.name(english)).into(), game.id.clone()))
            .collect();
        if choices.is_empty() {
            return;
        }
        self.pet.games.invite = Some(Invite {
            text: tr("想玩什么？").into(),
            choices,
            until: Instant::now() + INVITE_FOR,
            from_brain: false,
        });
        self.pet.view.pops += 1;
    }

    pub(super) fn pet_game_accept(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(invite) = self.pet.games.invite.take() else { return };
        let Some((_, id)) = invite.choices.get(index).cloned() else { return };
        if invite.from_brain
            && let Some(game) = self.pet_game(&id)
        {
            let name = game.name(is_english()).to_owned();
            self.pet_brain_note(
                if is_english() { format!("Your owner said yes to “{name}”!") } else { format!("主人答应和你玩「{name}」啦！") },
                false,
            );
        }
        self.pet_play_emote("jump");
        self.pet_game_open(&id, cx);
    }

    pub(super) fn pet_game_decline(&mut self) {
        let Some(invite) = self.pet.games.invite.take() else { return };
        if invite.from_brain {
            let name = invite.choices.first().and_then(|(_, id)| self.pet_game(id)).map(|game| game.name(is_english()).to_owned()).unwrap_or_default();
            self.pet_brain_note(
                if is_english() { format!("Your owner doesn't want to play “{name}” right now.") } else { format!("主人说现在不想玩「{name}」。") },
                false,
            );
        }
        self.pet_play_emote("wait");
    }

    /// Whatever she says while a game is open goes in the game's strip.
    pub(super) fn pet_game_says(&mut self, text: &str, kind: BubbleKind) -> bool {
        let Some(session) = self.pet.games.session.as_mut() else { return false };
        if session.collapsed || session.frame.is_none() || matches!(kind, BubbleKind::Waiting) {
            return false;
        }
        session.last_say = Some(Instant::now());
        self.pet.games.pending_say = Some(text.to_owned().into());
        true
    }

    /// Invitations expire; an awaited game may have arrived.
    pub(super) fn pet_games_tick(&mut self, cx: &mut Context<Self>) {
        if self.pet.games.catalog.is_empty() {
            self.pet_games_rebuild();
        }
        let now = Instant::now();
        if self.pet.games.invite.as_ref().is_some_and(|invite| now >= invite.until) {
            let invite = self.pet.games.invite.take();
            if invite.is_some_and(|invite| invite.from_brain) {
                self.pet_brain_note(tr("主人没理你的游戏邀请（可能在忙）").to_owned(), false);
            }
        }
        if let Some((pending, since)) = self.pet.games.awaiting.clone() {
            if self.pet_game(&pending.invite.game).is_some() {
                self.pet.games.awaiting = None;
                self.pet_game_invite(pending.invite, pending.from_brain);
            } else if since.elapsed() > AWAIT_FOR {
                self.pet.games.awaiting = None;
                self.pet_brain_note(
                    format!("{}{}", tr("客户端找不到你说的游戏："), pending.invite.game),
                    false,
                );
            }
        }
        self.pet_games_sync_tick(cx);
        self.pet_game_build_tick(cx);
    }

    /// Messages from the page, the tail, timeouts. False once the game is gone.
    fn pet_game_tick(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session) = self.pet.games.session.as_mut() else { return false };
        // The window was closed some other way.
        if let Some(handle) = session.handle
            && handle.update(cx, |_, _, _| ()).is_err()
        {
            self.pet.games.session = None;
            return false;
        }
        if let Surface::Browser(server) = &session.surface
            && server.abandoned()
        {
            self.pet_game_close(cx);
            return false;
        }
        #[cfg(windows)]
        if let Surface::Thread(host) = &session.surface
            && let Some(reason) = host.failure()
        {
            eprintln!("pet game web view failed: {reason}");
            let mut session = self.pet.games.session.take().expect("session");
            if let Some(handle) = session.handle.take() {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            }
            session.frame = None;
            session.surface = Surface::Pending;
            return self.pet_game_in_browser(session, cx);
        }
        let messages: Vec<String> = session.inbox.lock().map(|mut inbox| inbox.drain(..).collect()).unwrap_or_default();
        if let Some((id, at)) = session.ask
            && at.elapsed() > ASK_TIMEOUT
        {
            session.ask = None;
            session.surface.deliver(&pet_games::reply_message(id, false, json!("timeout")));
            self.pet.brain.game_asking = false;
        }
        for message in messages {
            if let Ok(value) = serde_json::from_str::<Value>(&message) {
                self.pet_game_message(&value, cx);
            }
            if self.pet.games.session.is_none() {
                return false;
            }
        }
        self.pet_game_loading_tick(cx);
        if self.pet.games.session.as_ref().is_some_and(|session| session.follow && session.drag.is_none() && !session.collapsed) && !self.pet_world_airborne() {
            self.pet_game_settle(cx);
        }
        // Keep the tail on her when the window or she moves.
        let tail = self.pet_game_tail(cx);
        let say = self.pet.games.pending_say.take();
        if let Some(session) = self.pet.games.session.as_mut()
            && (tail != session.tail || say.is_some())
        {
            session.tail = tail;
            self.pet_game_refresh(say, cx);
        }
        true
    }

/// Title bar pressed: from now until the button is let go, the bubble and
    /// she move with the cursor (she dangles as if picked up).
    pub(super) fn pet_game_drag_start(&mut self, cx: &mut Context<Self>) {
        let spot = self.settings.display.pet.desktop_spot.filter(|_| self.pet_overlay_active());
        let Some(session) = self.pet.games.session.as_mut() else { return };
        let (Some(hwnd), Some(cursor)) = (session.hwnd, native::cursor()) else { return };
        let Some(rect) = crate::pet_windows::window(hwnd) else { return };
        session.drag = Some(Drag { cursor, window: (rect.left, rect.top), spot, moved: false });
        session.follow = false;
        session._drag_pump = Some(cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(12)).await;
                if view.update(cx, |this, cx| this.pet_game_drag_step(cx)).map_or(true, |more| !more) {
                    break;
                }
            }
        }));
    }

    fn pet_game_drag_step(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session) = self.pet.games.session.as_mut() else { return false };
        let (Some(mut drag), Some(hwnd)) = (session.drag, session.hwnd) else { return false };
        let Some(now) = native::cursor() else { return false };
        let (dx, dy) = ((now.0 - drag.cursor.0) as f32, (now.1 - drag.cursor.1) as f32);
        let lifted = !drag.moved && dx.abs() + dy.abs() >= 3.;
        drag.moved |= lifted;
        session.drag = Some(drag);
        if drag.moved {
            native::move_to(hwnd, [drag.window.0 + dx, drag.window.1 + dy]);
        }
        if lifted && drag.spot.is_some() && self.pet_world_active() {
            self.pet_world_lift();
        }
        if drag.moved
            && let Some(spot) = drag.spot
        {
            self.settings.display.pet.desktop_spot = Some([spot[0] + dx, spot[1] + dy]);
            self.pet_world_drag_sample(now.0 as f32, now.1 as f32);
            self.pet_layout_overlay(cx);
        }
        if native::left_down() {
            return true;
        }
        let Some(session) = self.pet.games.session.as_mut() else { return false };
        session.drag = None;
        if drag.moved && drag.spot.is_some() {
            session.follow = true;
            if self.pet_world_active() {
                self.pet_world_drop();
            }
            self.schedule_save(cx);
        }
        false
    }

    /// She landed after being carried along: the bubble goes back above her.
    fn pet_game_settle(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.pet.games.session.as_ref() else { return };
        let (geometry, hwnd) = (Geometry { content: (session.game.width, session.game.height) }, session.hwnd);
        let scale = self.pet.view.overlay.as_ref().map_or(1., |overlay| overlay.scale);
        let ((x, y), tail) = self.pet_game_place(geometry, cx);
        if let Some(hwnd) = hwnd {
            native::move_to(hwnd, [x * scale, y * scale]);
        }
        if let Some(session) = self.pet.games.session.as_mut() {
            session.follow = false;
            session.tail = tail;
        }
        self.pet_game_refresh(None, cx);
    }

    fn pet_game_tail(&self, cx: &mut Context<Self>) -> Option<f32> {
        let session = self.pet.games.session.as_ref()?;
        if session.collapsed {
            return None;
        }
        let handle = session.handle?;
        let bounds = handle.update(cx, |_, window, _| window.bounds()).ok()?;
        let ((head_x, head_y), _) = self.pet_game_anchor()?;
        let (left, top) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
        let (frame_w, frame_h) = Geometry { content: (session.game.width, session.game.height) }.frame();
        let bottom = top + MARGIN + frame_h;
        // Only when she is below the bubble and roughly under it.
        let x = head_x - left;
        (head_y >= bottom - 4. && head_y - bottom < 260. && x > MARGIN - 40. && x < MARGIN + frame_w + 40.).then_some(x.round())
    }

    fn pet_game_deliver(&self, message: Value) {
        if let Some(session) = &self.pet.games.session {
            session.surface.deliver(&message);
        }
    }

    fn pet_game_message(&mut self, value: &Value, cx: &mut Context<Self>) {
        let text = |key: &str, max: usize| -> String { value[key].as_str().unwrap_or_default().trim().chars().take(max).collect() };
        let now = Instant::now();
        match value["type"].as_str().unwrap_or_default() {
            "say" => {
                let said = text("text", 120);
                let Some(session) = self.pet.games.session.as_mut() else { return };
                if said.is_empty() || session.last_say.is_some_and(|at| now.duration_since(at) < SAY_GAP) {
                    return;
                }
                session.last_say = Some(now);
                self.pet.games.pending_say = Some(said.into());
            }
            "move" => {
                let name = text("name", 40).to_lowercase();
                let Some(session) = self.pet.games.session.as_mut() else { return };
                if name.is_empty() || session.last_move.is_some_and(|at| now.duration_since(at) < MOVE_GAP) {
                    return;
                }
                session.last_move = Some(now);
                self.pet_play_emote(&name);
                self.pet_repaint(cx);
            }
            "note" => {
                let note = text("text", 200);
                let Some(session) = self.pet.games.session.as_mut() else { return };
                if !note.is_empty() && !session.notes.contains(&note) && session.notes.len() < NOTES_MAX {
                    session.notes.push(note);
                }
            }
            "error" => {
                let error = text("text", 300);
                let Some(session) = self.pet.games.session.as_mut() else { return };
                if !error.is_empty() && !session.errors.contains(&error) && session.errors.len() < ERRORS_MAX {
                    session.errors.push(error);
                }
            }
            "save" => {
                let data = value["data"].to_string();
                if data.len() > pet_games::SAVE_MAX {
                    return;
                }
                let Some(id) = self.pet.games.session.as_ref().map(|session| session.game.id.clone()) else { return };
                self.pet_soul().games.entry(id).or_default().saved = data;
                self.schedule_save(cx);
            }
            "ask" => {
                let id = value["id"].as_u64().unwrap_or(0);
                let question = text("text", 1000);
                let Some(session) = self.pet.games.session.as_ref() else { return };
                let name = session.game.name(is_english()).to_owned();
                if session.ask.is_some() || question.is_empty() {
                    self.pet_game_deliver(pet_games::reply_message(id, false, json!("busy")));
                    return;
                }
                let message = pet_games::ask_message(&name, &question, &value["context"], is_english());
                if self.pet_brain_game_ask(message, cx) {
                    if let Some(session) = self.pet.games.session.as_mut() {
                        session.ask = Some((id, now));
                    }
                } else {
                    self.pet_game_deliver(pet_games::reply_message(id, false, json!("busy")));
                }
            }
            "dom" => self.pet_game_parsed(cx),
            "loaded" => {
                if let Some(loading) = self.pet.games.session.as_mut().and_then(|session| session.loading.as_mut()) {
                    loading.loaded = true;
                }
            }
            "drawn" => self.pet_game_loading_done(cx),
            "end" => self.pet_game_ended(&value["result"], cx),
            "close" => self.pet_game_close(cx),
            _ => {}
        }
    }

    /// The page is parsed: its libraries are in, so it shows (under its own
    /// cover while it loads the rest), unless a library couldn't be fetched.
    fn pet_game_parsed(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.pet.games.session.as_mut() else { return };
        let browser = matches!(session.surface, Surface::Browser(_));
        let failed = session.progress.lock().map(|state| state.failed.clone()).unwrap_or_default();
        let Some(loading) = session.loading.as_mut() else { return };
        if loading.parsed.is_some() {
            return;
        }
        loading.parsed = Some(Instant::now());
        // In the browser there is no loading screen of ours to say it on.
        if !browser {
            loading.failed = failed;
        }
        if loading.failed.is_empty() {
            loading.view = None;
            session.surface.show(session.page_shown());
        }
        self.pet_game_loading_tick(cx);
        self.pet_game_refresh(None, cx);
    }

    /// Done getting ready: the page shows and its cover lifts.
    fn pet_game_loading_done(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.pet.games.session.as_mut() else { return };
        if session.loading.take().is_none() {
            return;
        }
        session.surface.deliver(&json!({"kind": "loading", "done": true}));
        session.surface.show(session.page_shown());
        self.pet_game_refresh(None, cx);
    }

    /// Loading screen buttons: load the page again.
    pub(super) fn pet_game_retry(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.pet.games.session.as_mut() else { return };
        if let Ok(mut state) = session.progress.lock() {
            *state = Default::default();
        }
        session.loading = Some(Loading::new());
        session.surface.show(false);
        session.surface.reload();
        self.pet_game_loading_tick(cx);
        self.pet_game_refresh(None, cx);
    }

    /// Loading screen buttons: show whatever the page has.
    pub(super) fn pet_game_open_anyway(&mut self, cx: &mut Context<Self>) {
        self.pet_game_loading_done(cx);
    }

    /// Keep the loading screen (or the page's cover) up to date, and lift
    /// it once the page has finished loading.
    fn pet_game_loading_tick(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.pet.games.session.as_mut() else { return };
        let Some(loading) = session.loading.as_mut() else { return };
        let Ok(state) = session.progress.lock() else { return };
        let (inflight, done, changed, downloads) = (state.inflight, state.done, state.changed, state.downloads.clone());
        drop(state);
        let now = Instant::now();
        if let Some(parsed) = loading.parsed
            && loading.failed.is_empty()
        {
            let since_activity = changed.map_or(parsed, |at| at.max(parsed));
            let quiet = inflight == 0 && now.duration_since(since_activity) >= LOADING_QUIET;
            if (loading.loaded && quiet) || now.duration_since(parsed) >= COVER_MAX {
                self.pet_game_loading_done(cx);
                return;
            }
            let line = if done > 0 { crate::i18n::format_text!("正在载入素材（{}）…", "Loading assets ({})…", done) } else { tr("马上就好…").to_owned() };
            if line != loading.told.0 && loading.told.1.is_none_or(|at| now.duration_since(at) >= Duration::from_millis(250)) {
                session.surface.deliver(&json!({"kind": "loading", "text": line}));
                loading.told = (line, Some(now));
            }
            return;
        }
        let waited = now.duration_since(loading.since);
        let view = (waited >= LOADING_SHOW_AFTER || !loading.failed.is_empty()).then(|| load_view(&loading.failed, &downloads, done, waited));
        if view != loading.view {
            loading.view = view;
            self.pet_game_refresh(None, cx);
        }
    }

    /// A round finished: keep score, cheer or sulk, tell the brain.
    fn pet_game_ended(&mut self, result: &Value, cx: &mut Context<Self>) {
        let Some(ending) = pet_games::ending(result) else { return };
        let Some(session) = self.pet.games.session.as_mut() else { return };
        session.ended = true;
        let notes = std::mem::take(&mut session.notes);
        let game = session.game.clone();
        let now = chrono::Utc::now().timestamp();
        let soul = self.pet_soul();
        soul.games.entry(game.id.clone()).or_default().record(ending.outcome, now);
        if ending.outcome != Outcome::Quit {
            soul.vitals.love(1.2);
            soul.vitals.nudge_mood(if ending.outcome == Outcome::PetWon { 3. } else { 2. });
            self.pet_maybe_find(0.5);
        }
        let english = is_english();
        self.pet_brain_note(pet_games::result_note(game.name(english), &ending, &notes, english), true);
        self.schedule_save(cx);
        self.pet_repaint(cx);
    }

    /// The brain answered a game's `pet.ask`.
    pub(super) fn pet_game_answer(&mut self, answer: Option<Value>) {
        let Some(session) = self.pet.games.session.as_mut() else { return };
        let Some((id, _)) = session.ask.take() else { return };
        let message = match answer {
            Some(answer) => pet_games::reply_message(id, true, answer),
            None => pet_games::reply_message(id, false, json!("no answer")),
        };
        session.surface.deliver(&message);
    }

    pub(super) fn pet_game_open_now(&self) -> bool {
        self.pet.games.session.is_some()
    }

    /// Built-ins plus the gateway's games (which win on the same id).
    pub(super) fn pet_games_rebuild(&mut self) {
        let mut catalog = pet_games::builtins();
        for game in &self.pet.games.remote {
            match catalog.iter_mut().find(|known| known.id == game.id) {
                Some(known) => {
                    *known = game.clone();
                    known.builtin = true;
                }
                None => catalog.push(game.clone()),
            }
        }
        self.pet.games.catalog = catalog;
    }
}

/// No frame, shadow or rounded corners from the system around the bubble.
fn prepare_frame_window(_window: &Window) {
    #[cfg(windows)]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows_sys::Win32::Graphics::Dwm::{
            DWMNCRP_DISABLED, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_NCRENDERING_POLICY, DWMWA_WINDOW_CORNER_PREFERENCE,
            DWMWCP_DONOTROUND, DwmSetWindowAttribute,
        };
        let Ok(handle) = HasWindowHandle::window_handle(_window) else { return };
        let RawWindowHandle::Win32(raw) = handle.as_raw() else { return };
        let hwnd = raw.hwnd.get() as windows_sys::Win32::Foundation::HWND;
        unsafe {
            let set = |attribute: i32, value: u32| {
                DwmSetWindowAttribute(hwnd, attribute as u32, (&value as *const u32).cast(), 4);
            };
            set(DWMWA_NCRENDERING_POLICY, DWMNCRP_DISABLED as u32);
            set(DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE);
            set(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND as u32);
        }
    }
}
