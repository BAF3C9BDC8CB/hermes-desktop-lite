//! The scene format: the weather a theme describes in its package's
//! `theme.json` (`"scene"`), and the four built-in scenes written in it.
//! Colors are `#rrggbb` or `#rrggbbaa`; a mote is drawn from layers, each a
//! built-in shape, the theme's own SVG path data on a 48px square, or a
//! picture from the package's `sprites/` folder.

use anyhow::{Result, bail, ensure};
use gpui::{Hsla, Rgba};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::shapes::{Shape, valid_path};
use crate::theme::Effect;

/// The most sprites one package may carry.
pub(crate) const MAX_SPRITES: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Color(pub Hsla);

impl Serialize for Color {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let rgba = Rgba::from(self.0);
        let byte = |value: f32| (value.clamp(0., 1.) * 255.).round() as u8;
        let mut text = format!("#{:02x}{:02x}{:02x}", byte(rgba.r), byte(rgba.g), byte(rgba.b));
        if byte(rgba.a) != 255 {
            text += &format!("{:02x}", byte(rgba.a));
        }
        serializer.serialize_str(&text)
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        parse_color(&text).ok_or_else(|| serde::de::Error::custom(format!("invalid color {text:?}, expected #rrggbb or #rrggbbaa")))
    }
}

fn parse_color(text: &str) -> Option<Color> {
    let hex = text.strip_prefix('#')?;
    if !matches!(hex.len(), 6 | 8) || !hex.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(hex, 16).ok()?;
    let rgba = if hex.len() == 6 { (value << 8) | 0xff } else { value };
    Some(Color(Hsla::from(gpui::rgba(rgba))))
}

const fn tint(h: f32, s: f32, l: f32, a: f32) -> Color {
    Color(Hsla { h, s, l, a })
}

fn one() -> f32 {
    1.
}

fn is_one(value: &f32) -> bool {
    *value == 1.
}

fn is_false(value: &bool) -> bool {
    !value
}

/// How a mote travels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Motion {
    /// Falls, swaying, pushed by the wind.
    #[default]
    Fall,
    /// Rises slowly, wobbling.
    Rise,
    /// Hangs in the air and wanders, fading in and out where it is.
    Wander,
}

/// What the pointer does to the motes near it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Pointer {
    /// Blows motes away and lifts resting ones.
    #[default]
    Blow,
    /// Pops the motes it touches, with a ring and a few sparks.
    Pop,
    /// Leaves a trail of sparkles in the lights' colors.
    Trail,
    /// Leaves them be.
    None,
}

/// One pass of a mote's drawing: exactly one of `shape`, `path` or `image`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Layer {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<Shape>,
    /// SVG path data on a 48 by 48 square, centered, filled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// A picture in the package, `sprites/<name>.png`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// The fill of a shape or path; for a picture only its alpha counts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    /// Drawn this many times the mote's size (a sticker's white border).
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub grow: f32,
}

/// A kind of mote: how it looks and moves.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Particle {
    pub layers: Vec<Layer>,
    /// Smallest and largest size in pixels.
    pub size: [f32; 2],
    /// How often it is picked against the other particles.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub weight: f32,
    #[serde(default)]
    pub motion: Motion,
    /// Flips over as it goes (a leaf, a petal) rather than only turning.
    #[serde(default, skip_serializing_if = "is_false")]
    pub tumble: bool,
    /// Stays upright, swaying a little, rather than turning (a lantern,
    /// a jellyfish, a fish).
    #[serde(default, skip_serializing_if = "is_false")]
    pub upright: bool,
    /// Largest turn per frame, in radians.
    #[serde(default)]
    pub spin: f32,
    /// A soft glow behind it that slowly breathes (a firefly, a lantern).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub halo: Option<Color>,
}

/// Small lights in the far layer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Lights {
    /// Per million square pixels of window.
    pub count: f32,
    pub colors: Vec<Color>,
    pub size: [f32; 2],
    /// Four-pointed twinkling sparkles rather than soft dots.
    #[serde(default, skip_serializing_if = "is_false")]
    pub sparkle: bool,
    /// Upward drift per frame.
    #[serde(default)]
    pub rise: f32,
}

/// The panels' tinted glass and the veil over the backdrop.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Glass {
    /// The veil over the background picture, top and bottom.
    pub veil: [Color; 2],
    /// Glass color at the upper left and lower right.
    pub top: Color,
    pub bottom: Color,
    /// The panels' drop shadow.
    pub shade: Color,
    /// Their border, and the border of the focused composer.
    pub rim: Color,
    pub focus: Color,
    /// The thin line of light along their top edge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub highlight: Option<Color>,
}

/// Everything that makes one theme's weather.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Scene {
    pub particles: Vec<Particle>,
    /// Motes per million square pixels of window.
    pub density: f32,
    #[serde(default = "one")]
    pub speed: f32,
    /// Falling motes come to rest on the panels for a while.
    #[serde(default, skip_serializing_if = "is_false")]
    pub settle: bool,
    #[serde(default)]
    pub pointer: Pointer,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lights: Option<Lights>,
    /// Slanted shafts of light from the upper left, in this color.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beams: Option<Color>,
    /// A sun glowing in the upper left corner.
    #[serde(default, skip_serializing_if = "is_false")]
    pub sun: bool,
    /// What a finished reply throws; empty throws the particles.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shower: Vec<Particle>,
    /// The streaks of the short rain a failed reply brings.
    pub rain: Color,
    /// A mark on each panel's upper right corner.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub corner: Vec<Layer>,
    pub glass: Glass,
}

impl Scene {
    /// Checks every limit; `sprite` says whether the package carries a
    /// sprite at that path.
    pub(crate) fn validate(&self, sprite: impl Fn(&str) -> bool) -> Result<()> {
        ensure!(!self.particles.is_empty() && self.particles.len() <= 12, "scene.particles: 1 to 12 kinds");
        ensure!(self.shower.len() <= 12, "scene.shower: at most 12 kinds");
        ensure!((0. ..=200.).contains(&self.density), "scene.density: 0 to 200");
        ensure!((0. ..=4.).contains(&self.speed), "scene.speed: 0 to 4");
        for (index, particle) in self.particles.iter().enumerate() {
            validate_particle(particle, &format!("scene.particles[{index}]"), &sprite)?;
        }
        for (index, particle) in self.shower.iter().enumerate() {
            validate_particle(particle, &format!("scene.shower[{index}]"), &sprite)?;
        }
        ensure!(self.corner.len() <= 8, "scene.corner: at most 8 layers");
        for (index, layer) in self.corner.iter().enumerate() {
            validate_layer(layer, &format!("scene.corner[{index}]"), &sprite)?;
        }
        if let Some(lights) = &self.lights {
            ensure!((0. ..=200.).contains(&lights.count), "scene.lights.count: 0 to 200");
            ensure!(!lights.colors.is_empty() && lights.colors.len() <= 8, "scene.lights.colors: 1 to 8 colors");
            ensure!(valid_size(lights.size, 0.5, 40.), "scene.lights.size: [min, max] within 0.5 to 40");
            ensure!((-2. ..=2.).contains(&lights.rise), "scene.lights.rise: -2 to 2");
        }
        Ok(())
    }

    /// The built-in scene a preset's effect runs, for the seasonal ones.
    pub(crate) fn builtin(effect: Effect) -> Option<Self> {
        match effect {
            Effect::Spring => Some(spring()),
            Effect::Summer => Some(summer()),
            Effect::Autumn => Some(autumn()),
            Effect::Kawaii => Some(kawaii()),
            Effect::Winter | Effect::Xiaoke | Effect::Abyss | Effect::CloudPost | Effect::Scene(_) => None,
        }
    }
}

fn valid_size(size: [f32; 2], least: f32, most: f32) -> bool {
    size[0] >= least && size[1] <= most && size[0] <= size[1]
}

fn validate_particle(particle: &Particle, at: &str, sprite: &impl Fn(&str) -> bool) -> Result<()> {
    ensure!(!particle.layers.is_empty() && particle.layers.len() <= 8, "{at}.layers: 1 to 8 layers");
    ensure!(valid_size(particle.size, 2., 160.), "{at}.size: [min, max] within 2 to 160");
    ensure!(particle.weight > 0. && particle.weight <= 100., "{at}.weight: above 0, at most 100");
    ensure!((0. ..=0.5).contains(&particle.spin), "{at}.spin: 0 to 0.5");
    for (index, layer) in particle.layers.iter().enumerate() {
        validate_layer(layer, &format!("{at}.layers[{index}]"), sprite)?;
    }
    Ok(())
}

fn validate_layer(layer: &Layer, at: &str, sprite: &impl Fn(&str) -> bool) -> Result<()> {
    let sources = usize::from(layer.shape.is_some()) + usize::from(layer.path.is_some()) + usize::from(layer.image.is_some());
    ensure!(sources == 1, "{at}: exactly one of shape, path or image");
    ensure!((0.2..=3.).contains(&layer.grow), "{at}.grow: 0.2 to 3");
    if let Some(path) = &layer.path {
        ensure!(valid_path(path), "{at}.path: SVG path data only (commands, numbers, spaces, commas), at most 8000 characters");
    }
    match &layer.image {
        Some(image) => {
            ensure!(valid_sprite_name(image), "{at}.image: must be sprites/<name>.png, .webp or .jpg (lowercase letters, digits, - and _)");
            if !sprite(image) {
                bail!("{at}.image: {image} is not in the package");
            }
        }
        None => ensure!(layer.color.is_some(), "{at}.color: a shape or path needs a color"),
    }
    Ok(())
}

/// `sprites/<name>.<png|webp|jpg>`, lowercase.
pub(crate) fn valid_sprite_name(name: &str) -> bool {
    let Some(file) = name.strip_prefix("sprites/") else {
        return false;
    };
    let Some((stem, extension)) = file.rsplit_once('.') else {
        return false;
    };
    !stem.is_empty()
        && stem.len() <= 48
        && stem.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-' || byte == b'_')
        && matches!(extension, "png" | "webp" | "jpg" | "jpeg")
}

// ---------------------------------------------------------------------------
// The built-in scenes
// ---------------------------------------------------------------------------

fn shape(shape: Shape, color: Color) -> Layer {
    Layer { shape: Some(shape), path: None, image: None, color: Some(color), grow: 1. }
}

/// A white border behind a shape, as on a sticker.
fn sticker(shape: Shape) -> Layer {
    Layer { grow: 1.28, ..self::shape(shape, tint(0., 0., 1., 0.92)) }
}

fn particle(layers: Vec<Layer>, size: [f32; 2], weight: f32, motion: Motion, tumble: bool, spin: f32) -> Particle {
    Particle { layers, size, weight, motion, tumble, upright: false, spin, halo: None }
}

fn petal(fill: Color, shade: Color, shine: f32) -> Vec<Layer> {
    vec![
        shape(Shape::Petal, fill),
        shape(Shape::PetalShade, shade),
        shape(Shape::PetalShine, tint(0., 0., 1., shine)),
    ]
}

fn blossom(petals: Color, heart: Color) -> Vec<Layer> {
    vec![shape(Shape::Blossom, petals), shape(Shape::BlossomHeart, heart)]
}

fn spring() -> Scene {
    let particles = vec![
        particle(petal(tint(0.96, 0.82, 0.88, 0.95), tint(0.95, 0.75, 0.76, 0.55), 0.6), [12., 19.], 6., Motion::Fall, true, 0.03),
        particle(petal(tint(0.97, 0.7, 0.94, 0.95), tint(0.96, 0.75, 0.82, 0.5), 0.7), [11., 17.], 4., Motion::Fall, true, 0.03),
        particle(blossom(tint(0.96, 0.75, 0.9, 0.96), tint(0.94, 0.7, 0.62, 0.9)), [17., 24.], 0.7, Motion::Fall, false, 0.012),
    ];
    Scene {
        particles,
        density: 48.,
        speed: 0.75,
        settle: true,
        pointer: Pointer::Blow,
        lights: Some(Lights {
            count: 9.,
            colors: vec![tint(0.13, 0.9, 0.86, 0.55), tint(0.95, 0.8, 0.9, 0.5)],
            size: [1.4, 3.],
            sparkle: false,
            rise: 0.12,
        }),
        beams: Some(tint(0.11, 0.9, 0.94, 0.11)),
        sun: false,
        shower: Vec::new(),
        rain: tint(0.58, 0.35, 0.72, 0.5),
        // A deeper pink, to stand out on the pink glass.
        corner: blossom(tint(0.95, 0.72, 0.8, 0.95), tint(0.93, 0.75, 0.55, 0.95)),
        glass: Glass {
            veil: [Color(gpui::rgb(0xfff5f8).into()), Color(gpui::rgb(0xfbe1ea).into())],
            top: tint(0., 0., 1., 0.7),
            bottom: tint(0.95, 0.85, 0.96, 0.56),
            shade: tint(0.95, 0.45, 0.45, 0.16),
            rim: tint(0., 0., 1., 0.8),
            focus: tint(0.95, 0.65, 0.68, 0.9),
            highlight: None,
        },
    }
}

fn summer() -> Scene {
    let bubble = vec![
        shape(Shape::BubbleFilm, tint(0.55, 0.9, 0.92, 0.12)),
        shape(Shape::BubbleIrisWarm, tint(0.9, 0.9, 0.78, 0.55)),
        shape(Shape::BubbleIrisCool, tint(0.47, 0.9, 0.62, 0.5)),
        shape(Shape::Bubble, tint(0.56, 0.5, 0.98, 0.85)),
        shape(Shape::BubbleShine, tint(0., 0., 1., 0.95)),
    ];
    Scene {
        particles: vec![particle(bubble, [12., 34.], 1., Motion::Rise, false, 0.006)],
        density: 9.,
        speed: 0.55,
        settle: false,
        pointer: Pointer::Pop,
        lights: Some(Lights {
            count: 16.,
            colors: vec![tint(0.15, 1., 0.92, 0.9), tint(0., 0., 1., 0.95), tint(0.52, 0.9, 0.9, 0.8)],
            size: [3., 6.],
            sparkle: true,
            rise: 0.,
        }),
        beams: Some(tint(0.14, 1., 0.95, 0.13)),
        sun: true,
        shower: Vec::new(),
        rain: tint(0.57, 0.55, 0.62, 0.55),
        corner: vec![shape(Shape::Sparkle, tint(0.13, 1., 0.62, 0.85))],
        glass: Glass {
            veil: [Color(gpui::rgb(0xf3fbff).into()), Color(gpui::rgb(0xdbeffd).into())],
            top: tint(0., 0., 1., 0.72),
            bottom: tint(0.55, 0.85, 0.95, 0.56),
            shade: tint(0.58, 0.6, 0.35, 0.16),
            rim: tint(0., 0., 1., 0.85),
            focus: tint(0.56, 0.75, 0.52, 0.9),
            highlight: None,
        },
    }
}

fn autumn() -> Scene {
    let maple = |fill: Color, veins: Color| vec![shape(Shape::Maple, fill), shape(Shape::MapleVeins, veins)];
    let orange = maple(tint(0.065, 0.9, 0.55, 0.96), tint(0.04, 0.85, 0.34, 0.45));
    let ginkgo = vec![
        shape(Shape::Ginkgo, tint(0.13, 0.95, 0.57, 0.96)),
        shape(Shape::GinkgoVeins, tint(0.11, 0.9, 0.38, 0.4)),
    ];
    Scene {
        particles: vec![
            particle(maple(tint(0.005, 0.78, 0.5, 0.96), tint(0.99, 0.8, 0.3, 0.5)), [15., 24.], 4., Motion::Fall, true, 0.035),
            particle(orange.clone(), [14., 22.], 3., Motion::Fall, true, 0.035),
            particle(ginkgo, [13., 20.], 3., Motion::Fall, true, 0.03),
        ],
        density: 24.,
        speed: 0.9,
        settle: true,
        pointer: Pointer::Blow,
        lights: Some(Lights {
            count: 14.,
            colors: vec![tint(0.11, 0.95, 0.78, 0.6), tint(0.08, 0.9, 0.85, 0.45)],
            size: [1.3, 2.8],
            sparkle: false,
            rise: 0.05,
        }),
        beams: Some(tint(0.1, 1., 0.78, 0.13)),
        sun: false,
        shower: Vec::new(),
        rain: tint(0.07, 0.25, 0.45, 0.45),
        corner: orange,
        glass: Glass {
            veil: [Color(gpui::rgb(0xfff5e8).into()), Color(gpui::rgb(0xf5dcc0).into())],
            top: tint(0.11, 0.9, 0.98, 0.72),
            bottom: tint(0.08, 0.75, 0.9, 0.58),
            shade: tint(0.05, 0.6, 0.3, 0.18),
            rim: tint(0.1, 0.9, 0.97, 0.85),
            focus: tint(0.06, 0.75, 0.52, 0.9),
            highlight: None,
        },
    }
}

fn kawaii() -> Scene {
    let heart = |fill: Color| vec![sticker(Shape::Heart), shape(Shape::Heart, fill), shape(Shape::HeartShine, tint(0., 0., 1., 0.75))];
    let star = |fill: Color| vec![sticker(Shape::Star), shape(Shape::Star, fill), shape(Shape::StarShine, tint(0., 0., 1., 0.8))];
    let pink = heart(tint(0.94, 0.88, 0.74, 0.95));
    let confetti = |fill: Color| particle(vec![shape(Shape::Confetti, fill)], [8., 11.], 1., Motion::Fall, true, 0.08);
    Scene {
        particles: vec![
            particle(pink.clone(), [15., 25.], 3., Motion::Rise, false, 0.01),
            particle(heart(tint(0.78, 0.72, 0.76, 0.95)), [13., 21.], 2., Motion::Rise, false, 0.01),
            particle(star(tint(0.12, 0.95, 0.68, 0.97)), [14., 22.], 2.5, Motion::Rise, false, 0.02),
            particle(star(tint(0.45, 0.6, 0.66, 0.97)), [12., 18.], 1., Motion::Rise, false, 0.02),
            particle(vec![shape(Shape::Sparkle, tint(0., 0., 1., 0.95))], [11., 17.], 1.5, Motion::Rise, false, 0.004),
        ],
        density: 15.,
        speed: 0.45,
        settle: false,
        pointer: Pointer::Trail,
        lights: Some(Lights {
            count: 14.,
            colors: vec![tint(0.93, 0.9, 0.86, 0.9), tint(0.13, 0.95, 0.82, 0.9), tint(0.78, 0.8, 0.88, 0.9), tint(0., 0., 1., 0.95)],
            size: [3., 6.],
            sparkle: true,
            rise: 0.,
        }),
        beams: None,
        sun: false,
        shower: vec![
            confetti(tint(0.93, 0.85, 0.78, 0.95)),
            confetti(tint(0.78, 0.7, 0.8, 0.95)),
            confetti(tint(0.13, 0.95, 0.74, 0.95)),
            confetti(tint(0.45, 0.6, 0.72, 0.95)),
            particle(pink.clone(), [10., 15.], 1., Motion::Fall, true, 0.04),
        ],
        rain: tint(0.6, 0.7, 0.78, 0.6),
        corner: pink,
        glass: Glass {
            veil: [Color(gpui::rgb(0xfdf6ff).into()), Color(gpui::rgb(0xf6e1fb).into())],
            top: tint(0., 0., 1., 0.72),
            bottom: tint(0.85, 0.8, 0.96, 0.58),
            shade: tint(0.8, 0.5, 0.45, 0.16),
            rim: tint(0., 0., 1., 0.85),
            focus: tint(0.92, 0.8, 0.7, 0.95),
            highlight: None,
        },
    }
}
