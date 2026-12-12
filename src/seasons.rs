//! Weather built from a [`Scene`]: motes that fall, rise or wander, rest on
//! the panels and answer the pointer, soft lights, beams and a sun behind
//! them, and tinted glass on the panels. The four seasonal presets run
//! built-in scenes (春樱's petals, 夏日's bubbles, 金秋's leaves, 甜梦's
//! hearts and stars); a theme package can bring its own, with its own
//! outlines and pictures. A running turn freshens the wind, a tool call
//! puffs a few motes out of the composer, a finished turn throws a shower,
//! a failed one brings a short rain. Motes far away are drawn behind the
//! interface, near ones in front of it.
//!
//! - `spec`: the scene format and the built-in scenes.
//! - `shapes`: the SVG outlines motes are drawn from.
//! - `sprite`: pictures as motes.
//! - `paint`: drawing a frame.

mod paint;
mod shapes;
pub(crate) mod spec;
mod sprite;

use std::{
    collections::HashMap,
    hash::{Hash, Hasher},
    sync::{Arc, LazyLock, RwLock},
    time::Instant,
};

use anyhow::{Context as _, Result};
use gpui::{App, Hsla, SharedString, Styled, Window};

use crate::{
    ambience::{Ground, Rng, Surface, View},
    theme::{Effect, SceneId},
};
pub(crate) use shapes::Shape;
pub(crate) use spec::Scene;
use spec::{Motion, Pointer};
use sprite::Sprite;

const fn tint(h: f32, s: f32, l: f32, a: f32) -> Hsla {
    Hsla { h, s, l, a }
}

const WHITE: Hsla = tint(0., 0., 1., 1.);

/// What a layer is drawn from.
enum Ink {
    Shape(Shape),
    /// A theme's own outline: its atlas key and SVG source.
    Path(SharedString, Arc<[u8]>),
    Image(Arc<Sprite>),
}

/// One coloured pass of a mote's drawing, `grow` times the mote's size.
struct Layer {
    ink: Ink,
    color: Hsla,
    grow: f32,
}

/// A kind of mote: how it looks and moves.
struct Mote {
    layers: Vec<Layer>,
    /// Smallest and largest size in pixels.
    size: (f32, f32),
    weight: f32,
    motion: Motion,
    /// Flips over as it goes (a leaf, a petal) rather than only turning.
    tumble: bool,
    upright: bool,
    /// Largest turn per frame, in radians.
    spin: f32,
    halo: Option<Hsla>,
}

/// Small lights in the far layer.
struct Glow {
    count: f32,
    colors: Vec<Hsla>,
    size: (f32, f32),
    /// Drawn as a four-pointed sparkle rather than a soft dot.
    sparkle: bool,
    /// Upward drift per frame.
    rise: f32,
}

/// A scene ready to run: its outlines keyed and its pictures decoded.
pub(crate) struct Recipe {
    motes: Vec<Mote>,
    /// What a finished turn throws.
    shower: Vec<Mote>,
    /// Motes per million square pixels of window.
    density: f32,
    speed: f32,
    settle: bool,
    pointer: Pointer,
    glow: Glow,
    /// Sunbeams from the upper left, and their colour.
    beams: Option<Hsla>,
    /// A sun in the upper left corner.
    sun: bool,
    rain: Hsla,
    /// Decoration in a framed panel's upper right corner.
    corner: Vec<Layer>,
    look: Look,
}

/// The theme's glass and backdrop.
struct Look {
    /// Backdrop veil, top and bottom.
    veil: (u32, u32),
    /// Glass, upper left and lower right.
    glass: (Hsla, Hsla),
    shade: Hsla,
    rim: Hsla,
    focus: Hsla,
    highlight: Hsla,
}

fn hex(color: Hsla) -> u32 {
    let rgba = gpui::Rgba::from(color);
    let byte = |value: f32| (value.clamp(0., 1.) * 255.).round() as u32;
    (byte(rgba.r) << 16) | (byte(rgba.g) << 8) | byte(rgba.b)
}

impl Recipe {
    /// `sprites` holds the package's pictures by their `sprites/…` path.
    fn compile(scene: &Scene, sprites: &HashMap<String, Arc<Sprite>>) -> Result<Self> {
        let layer = |layer: &spec::Layer| -> Result<Layer> {
            let ink = match (&layer.shape, &layer.path, &layer.image) {
                (Some(shape), _, _) => Ink::Shape(*shape),
                (None, Some(path), _) => {
                    let (key, svg) = shapes::custom(path);
                    Ink::Path(key, svg.into())
                }
                (None, None, Some(image)) => {
                    Ink::Image(sprites.get(image).cloned().with_context(|| format!("{image} is not in the package"))?)
                }
                (None, None, None) => anyhow::bail!("a layer needs a shape, path or image"),
            };
            Ok(Layer { ink, color: layer.color.map_or(WHITE, |color| color.0), grow: layer.grow })
        };
        let layers = |layers: &[spec::Layer]| layers.iter().map(layer).collect::<Result<Vec<_>>>();
        let mote = |particle: &spec::Particle| -> Result<Mote> {
            Ok(Mote {
                layers: layers(&particle.layers)?,
                size: (particle.size[0], particle.size[1]),
                weight: particle.weight,
                motion: particle.motion,
                tumble: particle.tumble,
                upright: particle.upright,
                spin: particle.spin,
                halo: particle.halo.map(|color| color.0),
            })
        };
        let motes = scene.particles.iter().map(mote).collect::<Result<Vec<_>>>()?;
        let shower = if scene.shower.is_empty() { &scene.particles } else { &scene.shower };
        let glass = &scene.glass;
        Ok(Self {
            motes,
            shower: shower.iter().map(mote).collect::<Result<Vec<_>>>()?,
            density: scene.density,
            speed: scene.speed,
            settle: scene.settle,
            pointer: scene.pointer,
            glow: scene.lights.as_ref().map_or(
                Glow { count: 0., colors: vec![WHITE], size: (1., 2.), sparkle: false, rise: 0. },
                |lights| Glow {
                    count: lights.count,
                    colors: lights.colors.iter().map(|color| color.0).collect(),
                    size: (lights.size[0], lights.size[1]),
                    sparkle: lights.sparkle,
                    rise: lights.rise,
                },
            ),
            beams: scene.beams.map(|color| color.0),
            sun: scene.sun,
            rain: scene.rain.0,
            corner: layers(&scene.corner)?,
            look: Look {
                veil: (hex(glass.veil[0].0), hex(glass.veil[1].0)),
                glass: (glass.top.0, glass.bottom.0),
                shade: glass.shade.0,
                rim: glass.rim.0,
                focus: glass.focus.0,
                highlight: glass.highlight.map_or(tint(0., 0., 1., 0.95), |color| color.0),
            },
        })
    }

    fn mote(&self, kind: Kind) -> &Mote {
        match kind {
            Kind::Steady(index) => &self.motes[index],
            Kind::Shower(index) => &self.shower[index],
        }
    }
}

static BUILTIN: LazyLock<[Arc<Recipe>; 4]> = LazyLock::new(|| {
    [Effect::Spring, Effect::Summer, Effect::Autumn, Effect::Kawaii].map(|effect| {
        let scene = Scene::builtin(effect).expect("a seasonal effect has a scene");
        Arc::new(Recipe::compile(&scene, &HashMap::new()).expect("the built-in scenes compile"))
    })
});

/// Scenes that theme packages brought, by id, and the id each package file
/// holds.
#[derive(Default)]
struct Registry {
    scenes: HashMap<u64, Arc<Recipe>>,
    owners: HashMap<String, u64>,
}

static REGISTRY: LazyLock<RwLock<Registry>> = LazyLock::new(RwLock::default);

/// Makes a package's scene runnable and returns the effect that runs it.
/// `owner` is the package file: a new version of it gets a new id (so the
/// weather starts over) and replaces the old one, while other packages of
/// the same theme (a draft beside the installed copy) keep theirs.
pub(crate) fn register(owner: &str, scene: &Scene, sprites: &[(String, Vec<u8>)]) -> Result<SceneId> {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    owner.hash(&mut hasher);
    serde_json::to_string(scene)?.hash(&mut hasher);
    for (name, bytes) in sprites {
        name.hash(&mut hasher);
        bytes.hash(&mut hasher);
    }
    let id = hasher.finish();
    if REGISTRY.read().is_ok_and(|registry| registry.scenes.contains_key(&id)) {
        return Ok(SceneId(id));
    }
    let decoded = sprites
        .iter()
        .map(|(name, bytes)| Ok((name.clone(), Arc::new(Sprite::decode(bytes).with_context(|| name.clone())?))))
        .collect::<Result<HashMap<_, _>>>()?;
    let recipe = Arc::new(Recipe::compile(scene, &decoded)?);
    let mut registry = REGISTRY.write().map_err(|_| anyhow::anyhow!("scene registry poisoned"))?;
    if let Some(previous) = registry.owners.insert(owner.to_owned(), id) {
        registry.scenes.remove(&previous);
    }
    registry.scenes.insert(id, recipe);
    Ok(SceneId(id))
}

fn recipe(effect: Effect) -> Arc<Recipe> {
    match effect {
        // The other effects have weather of their own and never ask.
        Effect::Spring | Effect::Winter | Effect::Xiaoke | Effect::Abyss | Effect::CloudPost => BUILTIN[0].clone(),
        Effect::Summer => BUILTIN[1].clone(),
        Effect::Autumn => BUILTIN[2].clone(),
        Effect::Kawaii => BUILTIN[3].clone(),
        Effect::Scene(SceneId(id)) => REGISTRY
            .read()
            .ok()
            .and_then(|registry| registry.scenes.get(&id).cloned())
            .unwrap_or_else(|| BUILTIN[0].clone()),
    }
}

/// The backdrop veil's top and bottom colours.
pub(crate) fn veil(effect: Effect) -> (u32, u32) {
    recipe(effect).look.veil
}

/// A pane of tinted glass: bright at the top left, the scene's colour
/// lower down, a rim of light along the top and a soft shadow.
pub(crate) fn glass<E: Styled>(effect: Effect, element: E, corners: [f32; 4], strong: bool) -> E {
    let recipe = recipe(effect);
    let look = &recipe.look;
    let fade = if strong { 1. } else { 0.74 };
    let shadow = |color: Hsla, y: f32, blur: f32, inset: bool| gpui::BoxShadow {
        color,
        offset: gpui::point(gpui::px(0.), gpui::px(y)),
        blur_radius: gpui::px(blur),
        spread_radius: gpui::px(0.),
        inset,
    };
    let (top, bottom) = look.glass;
    element
        .rounded_tl(gpui::px(corners[0]))
        .rounded_tr(gpui::px(corners[1]))
        .rounded_br(gpui::px(corners[2]))
        .rounded_bl(gpui::px(corners[3]))
        .bg(gpui::linear_gradient(
            160.,
            gpui::linear_color_stop(top.opacity(fade), 0.),
            gpui::linear_color_stop(bottom.opacity(fade), 1.),
        ))
        .shadow(vec![
            shadow(look.shade, 14., 30., false),
            shadow(look.shade.opacity(0.6), 2., 6., false),
            shadow(look.highlight, 1.5, 0., true),
            shadow(look.shade.opacity(0.7), -10., 20., true),
        ])
}

pub(crate) fn edge(effect: Effect, focused: bool) -> Hsla {
    let recipe = recipe(effect);
    if focused { recipe.look.focus } else { recipe.look.rim }
}

/// Which list a mote's kind comes from.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Steady(usize),
    Shower(usize),
}

#[derive(Clone, Copy, PartialEq)]
enum Rest {
    Air,
    /// Lying on a surface, `x` from its left edge, for `left` more seconds.
    On { surface: Surface, x: f32, left: f32 },
}

struct Body {
    kind: Kind,
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    /// Nearness, 0.35 (far, behind the interface) to 1.
    z: f32,
    size: f32,
    angle: f32,
    spin: f32,
    flip: f32,
    flip_rate: f32,
    phase: f32,
    sway_rate: f32,
    /// Fades in when it appears and out when it goes.
    fade: f32,
    /// Seconds left for a bubble before it pops, for a shower's mote before
    /// it fades.
    life: f32,
    /// Thrown by an event rather than part of the steady weather: not
    /// replaced when it goes.
    extra: bool,
    rest: Rest,
}

/// Far motes, behind the interface.
const FAR: f32 = 0.62;

struct Light {
    x: f32,
    y: f32,
    size: f32,
    color: Hsla,
    phase: f32,
    rate: f32,
}

/// A bubble's burst, or a sparkle the pointer left.
struct Pop {
    x: f32,
    y: f32,
    size: f32,
    age: f32,
    vx: f32,
    vy: f32,
    sparkle: Option<Hsla>,
}

struct Drop {
    x: f32,
    y: f32,
    speed: f32,
    length: f32,
}

pub(crate) struct Sim {
    recipe: Arc<Recipe>,
    rng: Rng,
    last: Instant,
    dt: f32,
    t: f32,
    size: (f32, f32),
    bodies: Vec<Body>,
    lights: Vec<Light>,
    pops: Vec<Pop>,
    drops: Vec<Drop>,
    /// Seconds of rain left.
    rain: f32,
    think: f32,
    think_target: f32,
    /// A burst of wind that dies away.
    gust: f32,
    /// Brightness of a finished turn's flash.
    flash: f32,
    pointer: Option<(f32, f32)>,
    last_pointer: Option<(f32, f32)>,
    grounds: Vec<Ground>,
    composer: Option<Ground>,
}

impl Sim {
    pub(crate) fn new(effect: Effect, size: (f32, f32)) -> Self {
        let mut sim = Self {
            recipe: recipe(effect),
            rng: Rng::seeded(),
            last: Instant::now(),
            dt: 0.,
            t: 0.,
            size,
            bodies: Vec::new(),
            lights: Vec::new(),
            pops: Vec::new(),
            drops: Vec::new(),
            rain: 0.,
            think: 0.,
            think_target: 0.,
            gust: 0.,
            flash: 0.,
            pointer: None,
            last_pointer: None,
            grounds: Vec::new(),
            composer: None,
        };
        sim.populate();
        sim
    }

    fn area(&self) -> f32 {
        (self.size.0 * self.size.1 / 1_000_000.).max(0.3)
    }

    fn populate(&mut self) {
        let steady = (self.recipe.density * self.area()).round().max(4.) as usize;
        let count = self.bodies.iter().filter(|body| !body.extra).count();
        for _ in count..steady {
            let body = self.body(false);
            self.bodies.push(body);
        }
        let lights = (self.recipe.glow.count * self.area()).round() as usize;
        self.lights.truncate(lights);
        while self.lights.len() < lights {
            let light = self.light();
            self.lights.push(light);
        }
    }

    /// A kind from the steady weather (`shower` false) or a shower, by weight.
    fn pick(&mut self, shower: bool) -> Kind {
        let motes = if shower { &self.recipe.shower } else { &self.recipe.motes };
        let total: f32 = motes.iter().map(|mote| mote.weight).sum();
        let mut roll = self.rng.next() * total;
        let mut chosen = 0;
        for (index, mote) in motes.iter().enumerate() {
            chosen = index;
            if roll < mote.weight {
                break;
            }
            roll -= mote.weight;
        }
        if shower { Kind::Shower(chosen) } else { Kind::Steady(chosen) }
    }

    /// A mote of the steady weather; `entering` ones start just off screen
    /// (wandering ones fade in where they are), the first ones anywhere.
    fn body(&mut self, entering: bool) -> Body {
        let kind = self.pick(false);
        let motion = self.recipe.mote(kind).motion;
        let (width, height) = self.size;
        let rng = &mut self.rng;
        let y = if !entering || motion == Motion::Wander {
            rng.next() * height
        } else if motion == Motion::Fall {
            -30. - rng.next() * 60.
        } else {
            height + 30. + rng.next() * 60.
        };
        let x = rng.next() * (width + 120.) - 60.;
        let mut body = self.spawn(kind, x, y, false);
        body.fade = if entering && motion != Motion::Wander { 1. } else { 0. };
        body
    }

    fn spawn(&mut self, kind: Kind, x: f32, y: f32, extra: bool) -> Body {
        let recipe = self.recipe.clone();
        let mote = recipe.mote(kind);
        let rng = &mut self.rng;
        let z = 0.35 + rng.next() * 0.65;
        let size = mote.size.0 + (mote.size.1 - mote.size.0) * rng.next();
        Body {
            kind,
            x,
            y,
            vx: 0.,
            vy: 0.,
            z,
            size: size * (0.65 + z * 0.35),
            angle: if mote.upright { 0. } else { rng.next() * std::f32::consts::TAU },
            spin: if mote.upright { 0. } else { rng.spread(2.) * mote.spin },
            flip: rng.next() * std::f32::consts::TAU,
            flip_rate: 0.02 + rng.next() * 0.05,
            phase: rng.next() * std::f32::consts::TAU,
            sway_rate: 0.4 + rng.next() * 1.1,
            fade: 0.,
            life: if mote.motion == Motion::Wander { 6. + rng.next() * 12. } else { 4. + rng.next() * 12. },
            extra,
            rest: Rest::Air,
        }
    }

    fn light(&mut self) -> Light {
        let glow = &self.recipe.glow;
        let rng = &mut self.rng;
        Light {
            x: rng.next() * self.size.0,
            y: rng.next() * self.size.1,
            size: glow.size.0 + (glow.size.1 - glow.size.0) * rng.next(),
            color: glow.colors[(rng.next() * glow.colors.len() as f32) as usize % glow.colors.len()],
            phase: rng.next() * std::f32::consts::TAU,
            rate: 0.6 + rng.next() * 1.4,
        }
    }

    fn wind(&self) -> f32 {
        let t = self.t;
        let breeze = (t * 0.21).sin() + 0.55 * (t * 0.53 + 1.1).sin() + 0.25 * (t * 1.37 + 0.4).sin();
        0.25 + breeze * 0.35 + self.think * 1.2 + self.gust
    }

    pub(crate) fn tick(&mut self, size: (f32, f32), window: &Window) {
        let now = Instant::now();
        self.dt = (now - self.last).as_secs_f32().min(0.05);
        self.last = now;
        self.t += self.dt;
        if size != self.size {
            self.size = size;
            self.populate();
        }
        self.last_pointer = self.pointer;
        self.pointer = window.is_window_hovered().then(|| {
            let position = window.mouse_position();
            (f32::from(position.x), f32::from(position.y))
        });
        let k = self.dt * 60.;
        self.think += (self.think_target - self.think) * (0.03 * k).min(1.);
        self.gust *= (1. - 0.012 * k).max(0.);
        self.flash = (self.flash - 0.01 * k).max(0.);
        let rise = self.recipe.glow.rise * (1. + self.think);
        let height = self.size.1;
        for light in &mut self.lights {
            light.y -= rise * k;
            light.x += (self.t * 0.3 + light.phase).sin() * 0.08 * k;
            if light.y < -10. {
                light.y = height + 10.;
            }
        }
    }

    pub(crate) fn paint_back(&self, _: gpui::Bounds<gpui::Pixels>, window: &mut Window, cx: &mut App) {
        paint::back(self, window, cx);
    }

    pub(crate) fn frame(&mut self, view: &View, covered: bool, window: &mut Window, cx: &mut App) {
        self.grounds.clone_from(&view.grounds);
        self.composer = view.grounds.iter().copied().find(|ground| ground.surface == Surface::Composer);
        self.step();
        if !covered {
            paint::front(self, view, window, cx);
        }
    }

    pub(crate) fn set_thinking(&mut self, on: bool) {
        self.think_target = if on { 1. } else { 0. };
    }

    /// A puff of motes out of the composer.
    pub(crate) fn tool_call(&mut self) {
        let (x, y, width) = self.source();
        for _ in 0..5 {
            let kind = self.pick(false);
            let at = x + self.rng.spread(width * 0.6);
            let mut body = self.spawn(kind, at, y, true);
            body.z = 0.75 + self.rng.next() * 0.25;
            body.vx = self.rng.spread(3.);
            body.vy = -2.2 - self.rng.next() * 2.;
            body.fade = 1.;
            body.life = 2.5 + self.rng.next() * 2.;
            self.bodies.push(body);
        }
        self.gust += 0.4;
    }

    /// A shower over the whole window and a flash of light.
    pub(crate) fn complete(&mut self) {
        let (width, height) = self.size;
        for _ in 0..36 {
            let kind = self.pick(true);
            let motion = self.recipe.mote(kind).motion;
            let x = self.rng.next() * width;
            let y = match motion {
                Motion::Fall => -20. - self.rng.next() * height * 0.5,
                Motion::Rise => height + 20. + self.rng.next() * height * 0.4,
                Motion::Wander => self.rng.next() * height,
            };
            let mut body = self.spawn(kind, x, y, true);
            body.z = FAR + self.rng.next() * (1. - FAR);
            body.fade = if motion == Motion::Wander { 0. } else { 1. };
            body.life = 8. + self.rng.next() * 4.;
            self.bodies.push(body);
        }
        self.flash = 1.;
        self.gust += 1.2;
    }

    pub(crate) fn error(&mut self) {
        self.rain = 3.5;
    }

    /// Where a puff comes from: the composer's top, or the window's bottom.
    fn source(&self) -> (f32, f32, f32) {
        match self.composer {
            Some(ground) => (ground.left + ground.width / 2., ground.top - 4., ground.width),
            None => (self.size.0 / 2., self.size.1 - 80., self.size.0 / 2.),
        }
    }

    fn step(&mut self) {
        let k = self.dt * 60.;
        self.step_pointer(k);
        self.step_bodies(k);
        self.step_pops(k);
        self.step_rain(k);
        let steady = (self.recipe.density * self.area()).round().max(4.) as usize;
        let count = self.bodies.iter().filter(|body| !body.extra).count();
        for _ in count..steady {
            let body = self.body(true);
            self.bodies.push(body);
        }
    }

    fn step_pointer(&mut self, k: f32) {
        let Some((px, py)) = self.pointer else {
            return;
        };
        let moved = self.last_pointer.map_or(0., |(x, y)| (px - x).hypot(py - y));
        match self.recipe.pointer {
            Pointer::Blow => {
                let reach = 90.;
                let push = 0.35 + (moved * 0.06).min(2.5);
                for body in &mut self.bodies {
                    let (dx, dy) = (body.x - px, body.y - py);
                    let distance = dx.hypot(dy);
                    if distance > reach || distance < 0.1 || body.z < FAR {
                        continue;
                    }
                    let strength = (1. - distance / reach) * push;
                    if let Rest::On { .. } = body.rest {
                        if moved < 1.5 {
                            continue;
                        }
                        body.rest = Rest::Air;
                        body.vy = -1.5;
                    }
                    body.vx += dx / distance * strength * k;
                    body.vy += dy / distance * strength * k * 0.7;
                }
            }
            Pointer::Pop => {
                let mut burst = Vec::new();
                self.bodies.retain(|body| {
                    let hit = body.z >= FAR && (body.x - px).hypot(body.y - py) < body.size * 0.5 + 4.;
                    if hit {
                        burst.push((body.x, body.y, body.size));
                    }
                    !hit
                });
                for (x, y, size) in burst {
                    self.pop(x, y, size);
                }
            }
            Pointer::Trail => {
                if moved > 2. {
                    let colors = self.recipe.glow.colors.clone();
                    let count = ((moved / 9.) as usize).clamp(1, 4);
                    for _ in 0..count {
                        let color = colors[(self.rng.next() * colors.len() as f32) as usize % colors.len()];
                        self.pops.push(Pop {
                            x: px + self.rng.spread(10.),
                            y: py + self.rng.spread(10.),
                            size: 5. + self.rng.next() * 6.,
                            age: 0.,
                            vx: self.rng.spread(0.8),
                            vy: 0.3 + self.rng.next() * 0.6,
                            sparkle: Some(color),
                        });
                    }
                }
            }
            Pointer::None => {}
        }
    }

    fn pop(&mut self, x: f32, y: f32, size: f32) {
        self.pops.push(Pop { x, y, size, age: 0., vx: 0., vy: 0., sparkle: None });
        for _ in 0..5 {
            let a = self.rng.next() * std::f32::consts::TAU;
            self.pops.push(Pop {
                x,
                y,
                size: 3. + self.rng.next() * 3.,
                age: 0.,
                vx: a.cos() * (1. + self.rng.next() * 1.5),
                vy: a.sin() * (1. + self.rng.next() * 1.5),
                sparkle: Some(WHITE.opacity(0.9)),
            });
        }
    }

    fn step_bodies(&mut self, k: f32) {
        let wind = self.wind();
        let recipe = self.recipe.clone();
        let (width, height) = self.size;
        let speed = self.recipe.speed * (1. + self.think * 0.35);
        let t = self.t;
        let dt = self.dt;
        let mut popped = Vec::new();
        let mut resting: Vec<(Surface, usize)> = Vec::new();
        for body in &mut self.bodies {
            if let Rest::On { surface, .. } = body.rest {
                match resting.iter_mut().find(|(seen, _)| *seen == surface) {
                    Some((_, count)) => *count += 1,
                    None => resting.push((surface, 1)),
                }
            }
        }
        for index in 0..self.bodies.len() {
            let body = &mut self.bodies[index];
            let mote = recipe.mote(body.kind);
            body.fade = (body.fade + 0.03 * k).min(1.);
            body.angle += body.spin * k;
            if mote.tumble {
                body.flip += body.flip_rate * k;
            }
            if let Rest::On { surface, x, left } = body.rest {
                let ground = self.grounds.iter().find(|ground| ground.surface == surface);
                match ground {
                    Some(ground) if left > 0. => {
                        body.x = ground.left + x;
                        body.y = ground.top - body.size * 0.18;
                        body.rest = Rest::On { surface, x, left: left - dt };
                        body.spin = 0.;
                        body.flip = 0.;
                    }
                    // Time's up or the surface went: slide off and fall on.
                    _ => {
                        body.rest = Rest::Air;
                        body.vy = 0.4;
                        body.vx = wind;
                        body.spin = (self.rng.next() - 0.5) * 2. * mote.spin;
                    }
                }
                continue;
            }
            let sway = (t * body.sway_rate + body.phase).sin();
            if mote.upright {
                body.angle = sway * 0.18;
            }
            let (target_vx, target_vy) = match mote.motion {
                Motion::Fall => (
                    wind * (0.4 + body.z) + sway * 0.7,
                    speed * (0.55 + body.z * 0.75) * (0.75 + 0.25 * body.flip.cos().abs()),
                ),
                Motion::Rise => (
                    wind * 0.35 * body.z + sway * 0.45,
                    -speed * (0.45 + body.z * 0.6),
                ),
                Motion::Wander => (
                    wind * 0.2 * body.z + sway * 0.6,
                    speed * 0.55 * (t * body.sway_rate * 0.7 + body.phase * 1.3).cos(),
                ),
            };
            body.vx += (target_vx - body.vx) * (0.04 * k).min(1.);
            body.vy += (target_vy - body.vy) * (0.04 * k).min(1.);
            let previous = body.y;
            body.x += body.vx * k;
            body.y += body.vy * k;
            if self.recipe.settle && body.z >= FAR && body.vy > 0. && !body.extra {
                for ground in &self.grounds {
                    let crossed = previous <= ground.top && body.y > ground.top;
                    let within = body.x > ground.left && body.x < ground.left + ground.width;
                    let room = resting
                        .iter()
                        .find(|(surface, _)| *surface == ground.surface)
                        .map_or(0, |(_, count)| *count)
                        < (ground.width / 28.) as usize;
                    if crossed && within && room && self.rng.next() < 0.7 {
                        body.rest = Rest::On {
                            surface: ground.surface,
                            x: body.x - ground.left,
                            left: 4. + self.rng.next() * 9.,
                        };
                        match resting.iter_mut().find(|(seen, _)| *seen == ground.surface) {
                            Some((_, count)) => *count += 1,
                            None => resting.push((ground.surface, 1)),
                        }
                        break;
                    }
                }
            }
            let wanders = mote.motion == Motion::Wander;
            if body.extra || wanders || self.recipe.pointer == Pointer::Pop {
                body.life -= dt;
            }
            let gone = body.y > height + 60. || body.y < -90. || body.x < -80. || body.x > width + 80.;
            if self.recipe.pointer == Pointer::Pop && body.life <= 0. && !gone {
                popped.push((index, body.x, body.y, body.size));
                continue;
            }
            if gone || ((body.extra || wanders) && body.life <= 0.) {
                popped.push((index, f32::NAN, 0., 0.));
            }
        }
        for (index, x, y, size) in popped.into_iter().rev() {
            let body = self.bodies.swap_remove(index);
            if !x.is_nan() && body.z >= FAR {
                self.pop(x, y, size);
            }
        }
    }

    fn step_pops(&mut self, k: f32) {
        for pop in &mut self.pops {
            pop.age += 0.03 * k;
            pop.x += pop.vx * k;
            pop.y += pop.vy * k;
            pop.vy += 0.03 * k;
        }
        self.pops.retain(|pop| pop.age < 1.);
    }

    fn step_rain(&mut self, k: f32) {
        self.rain = (self.rain - self.dt).max(0.);
        let (width, height) = self.size;
        if self.rain > 0. {
            let wanted = (180. * self.area() * (self.rain / 3.5).min(1.).sqrt()) as usize;
            for _ in self.drops.len()..wanted {
                let drop = Drop {
                    x: self.rng.next() * width,
                    y: -self.rng.next() * height * 0.3,
                    speed: 12. + self.rng.next() * 8.,
                    length: 10. + self.rng.next() * 14.,
                };
                self.drops.push(drop);
            }
        }
        for drop in &mut self.drops {
            drop.y += drop.speed * k;
        }
        let raining = self.rain > 0.;
        let rng = &mut self.rng;
        for drop in &mut self.drops {
            if drop.y > height && raining {
                drop.y = -rng.next() * 40.;
                drop.x = rng.next() * width;
            }
        }
        self.drops.retain(|drop| drop.y <= height + drop.length);
    }
}
