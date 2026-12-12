use std::sync::{LazyLock, RwLock};

use gpui::{App, Hsla, Rgba, SharedString, px};
use gpui_component::{Theme, ThemeMode};
use serde::{Deserialize, Serialize};

use crate::{
    i18n::text as tr,
    style::{ACCENT, CODE_FONT, INK, MUTED, UI_FONT, UI_TEXT_SIZE},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Preset {
    #[default]
    Default,
    Pink,
    Paper,
    Terminal,
    Winter,
    Frost,
    Spring,
    Summer,
    Autumn,
    Kawaii,
    Xiaoke,
    Abyss,
    #[serde(rename = "cloud-post")]
    CloudPost,
}

/// A live effect a theme layers over the window (see `ambience.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    Winter,
    Spring,
    Summer,
    Autumn,
    Kawaii,
    Xiaoke,
    Abyss,
    CloudPost,
    /// A theme package's own scene (see `seasons::register`).
    #[serde(skip)]
    Scene(SceneId),
}

/// A registered scene, by a digest of its theme and contents.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SceneId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Palette {
    #[serde(with = "hex")]
    pub canvas: u32,
    #[serde(with = "hex")]
    pub surface: u32,
    #[serde(with = "hex")]
    pub chrome: u32,
    #[serde(with = "hex")]
    pub line: u32,
    #[serde(with = "hex")]
    pub selection: u32,
    #[serde(with = "hex")]
    pub message: u32,
    #[serde(with = "hex")]
    pub accent: u32,
    #[serde(with = "hex")]
    pub primary: u32,
    #[serde(with = "hex")]
    pub foreground: u32,
    #[serde(with = "hex")]
    pub muted: u32,
    #[serde(with = "hex")]
    pub link: u32,
    #[serde(with = "hex")]
    pub positive: u32,
    #[serde(with = "hex")]
    pub warning: u32,
    #[serde(with = "hex")]
    pub danger: u32,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "optional_hex"
    )]
    pub code: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "optional_hex"
    )]
    pub composer: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "optional_hex"
    )]
    pub sidebar: Option<u32>,
}

impl Preset {
    pub const ALL: [Self; 13] = [
        Self::Default,
        Self::Pink,
        Self::Paper,
        Self::Terminal,
        Self::Winter,
        Self::Frost,
        Self::Spring,
        Self::Summer,
        Self::Autumn,
        Self::Kawaii,
        Self::Xiaoke,
        Self::Abyss,
        Self::CloudPost,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Pink => "pink",
            Self::Paper => "paper",
            Self::Terminal => "terminal",
            Self::Winter => "winter",
            Self::Frost => "frost",
            Self::Spring => "spring",
            Self::Summer => "summer",
            Self::Autumn => "autumn",
            Self::Kawaii => "kawaii",
            Self::Xiaoke => "xiaoke",
            Self::Abyss => "abyss",
            Self::CloudPost => "cloud-post",
        }
    }

    pub fn named(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|preset| preset.id() == id)
    }

    pub fn appearance(self) -> Appearance {
        if matches!(self, Self::Terminal | Self::Winter | Self::Frost | Self::Xiaoke | Self::Abyss) {
            Appearance::Dark
        } else {
            Appearance::Light
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Default => tr("默认"),
            Self::Pink => tr("粉色"),
            Self::Paper => tr("纸黄"),
            Self::Terminal => tr("蓝调时刻"),
            Self::Winter => tr("冬夜"),
            Self::Frost => tr("晴雪"),
            Self::Spring => tr("春樱"),
            Self::Summer => tr("夏日"),
            Self::Autumn => tr("金秋"),
            Self::Kawaii => tr("甜梦"),
            Self::Xiaoke => tr("小克"),
            Self::Abyss => tr("深海"),
            Self::CloudPost => tr("云端邮局"),
        }
    }

    pub fn effect(self) -> Option<Effect> {
        match self {
            Self::Winter | Self::Frost => Some(Effect::Winter),
            Self::Spring => Some(Effect::Spring),
            Self::Summer => Some(Effect::Summer),
            Self::Autumn => Some(Effect::Autumn),
            Self::Kawaii => Some(Effect::Kawaii),
            Self::Xiaoke => Some(Effect::Xiaoke),
            Self::Abyss => Some(Effect::Abyss),
            Self::CloudPost => Some(Effect::CloudPost),
            Self::Default | Self::Pink | Self::Paper | Self::Terminal => None,
        }
    }

    pub fn palette(self) -> Palette {
        match self {
            Self::Default => Palette {
                canvas: 0xfdfdfd,
                surface: 0xffffff,
                chrome: 0xf4f5f7,
                line: 0xe4e7ed,
                selection: 0xe2e9f7,
                message: 0xf0f6fd,
                accent: ACCENT,
                primary: ACCENT,
                foreground: INK,
                muted: MUTED,
                link: ACCENT,
                positive: 0x248365,
                warning: 0x95611f,
                danger: 0x9d3c32,
                sidebar: None,
                composer: None,
                code: None,
            },
            Self::Pink => Palette {
                canvas: 0xfdf4f8,
                surface: 0xfff8fb,
                chrome: 0xf5dee8,
                line: 0xe7bfce,
                selection: 0xf3dce7,
                message: 0xf9e7f0,
                accent: 0xc45c8c,
                primary: 0x9b3864,
                foreground: 0x513441,
                muted: 0x795464,
                link: 0x9b3864,
                positive: 0x248365,
                warning: 0x95611f,
                danger: 0x9d3c32,
                sidebar: None,
                composer: None,
                code: None,
            },
            Self::Paper => Palette {
                canvas: 0xfff8e7,
                surface: 0xfffbef,
                chrome: 0xf0e2bd,
                line: 0xdfcda7,
                selection: 0xf0e2bd,
                message: 0xf7ebca,
                accent: 0x9f732d,
                primary: 0x80561e,
                foreground: 0x463724,
                muted: 0x715b40,
                link: 0x80561e,
                positive: 0x248365,
                warning: 0x95611f,
                danger: 0x9d3c32,
                sidebar: None,
                composer: None,
                code: None,
            },
            Self::Terminal => Palette {
                canvas: 0x282c34,
                surface: 0x303641,
                chrome: 0x262a31,
                line: 0x464d5a,
                selection: 0x3b485a,
                message: 0x394354,
                accent: 0x61afef,
                primary: 0x2f6ba0,
                foreground: 0xdcdfe4,
                muted: 0xa8b3c5,
                link: 0x8ac9fa,
                positive: 0x7ed6b6,
                warning: 0xe4bd75,
                danger: 0xf09d9a,
                sidebar: None,
                composer: None,
                code: None,
            },
            // Snow at dusk: blue-violet fading to rose, white text, ice-blue light.
            Self::Winter => Palette {
                canvas: 0x5a608c,
                surface: 0x5a5888,
                chrome: 0x3f4373,
                line: 0x8a84b6,
                selection: 0x6c74ac,
                message: 0x726ca6,
                accent: 0xb9d2ff,
                primary: 0x7d8ed6,
                foreground: 0xf6f4ff,
                muted: 0xc4bedd,
                link: 0xcbdcff,
                positive: 0x9be3c4,
                warning: 0xf0cf8e,
                danger: 0xffb3bd,
                sidebar: None,
                composer: None,
                code: None,
            },
            // 冬夜 without the rose: cold navy to periwinkle, white text, ice-blue light.
            Self::Frost => Palette {
                canvas: 0x4a5f8f,
                surface: 0x4b5c8c,
                chrome: 0x34466f,
                line: 0x7d92c2,
                selection: 0x5c74ac,
                message: 0x627aae,
                accent: 0xb9dcff,
                primary: 0x6f93d8,
                foreground: 0xf4f8ff,
                muted: 0xbfcce6,
                link: 0xc6e0ff,
                positive: 0x9be3c4,
                warning: 0xf0cf8e,
                danger: 0xffb3bd,
                sidebar: None,
                composer: None,
                code: None,
            },
            // Cherry blossom morning: blush pink glass, plum-brown ink.
            Self::Spring => Palette {
                canvas: 0xfdf3f6,
                surface: 0xfff9fb,
                chrome: 0xf8e3ea,
                line: 0xedc6d3,
                selection: 0xf9d9e4,
                message: 0xfde6ee,
                accent: 0xe07a9b,
                primary: 0xc2557c,
                foreground: 0x4a3440,
                muted: 0x86677a,
                link: 0xbf4f78,
                positive: 0x3c8c66,
                warning: 0xa8732a,
                danger: 0xb8434f,
                sidebar: None,
                composer: None,
                code: None,
            },
            // A seaside afternoon: sky glass, deep sea ink.
            Self::Summer => Palette {
                canvas: 0xf1f9fd,
                surface: 0xfafdff,
                chrome: 0xdcf0f9,
                line: 0xb6dbee,
                selection: 0xcfe9f7,
                message: 0xe1f3fc,
                accent: 0x2a9ed8,
                primary: 0x1a76b3,
                foreground: 0x163345,
                muted: 0x52718a,
                link: 0x1872ad,
                positive: 0x23866a,
                warning: 0xae7710,
                danger: 0xc2473f,
                sidebar: None,
                composer: None,
                code: None,
            },
            // A golden park in autumn: warm parchment glass, chestnut ink.
            Self::Autumn => Palette {
                canvas: 0xfbf1e4,
                surface: 0xfff8ee,
                chrome: 0xf3dfc4,
                line: 0xe1c29b,
                selection: 0xf3d9ba,
                message: 0xf8e4cb,
                accent: 0xd06c28,
                primary: 0xa64e1b,
                foreground: 0x442e1d,
                muted: 0x7c5f46,
                link: 0xa64e1b,
                positive: 0x4d7d3a,
                warning: 0xa8651a,
                danger: 0xb33b2e,
                sidebar: None,
                composer: None,
                code: None,
            },
            // Pastel sky with candy: lavender glass, berry ink.
            Self::Kawaii => Palette {
                canvas: 0xfaf3ff,
                surface: 0xfff9ff,
                chrome: 0xf0e2fb,
                line: 0xe0c6f2,
                selection: 0xf6d7ef,
                message: 0xfde4f3,
                accent: 0xee6aae,
                primary: 0xad58d4,
                foreground: 0x4a3358,
                muted: 0x876c99,
                link: 0xa94fcf,
                positive: 0x3c9a7c,
                warning: 0xb47a1f,
                danger: 0xd0486b,
                sidebar: None,
                composer: None,
                code: None,
            },
            // A night sky that thinks: smoked indigo glass, warm starlight ink.
            Self::Xiaoke => Palette {
                canvas: 0x221f2e,
                surface: 0x2b2739,
                chrome: 0x1c1a27,
                line: 0x4d4659,
                selection: 0x3f3752,
                message: 0x383149,
                accent: 0xe8a36b,
                primary: 0xc27449,
                foreground: 0xf4ede4,
                muted: 0xbdb1bf,
                link: 0xf2bd8c,
                positive: 0x9fd8b5,
                warning: 0xf0cf8e,
                danger: 0xff9e95,
                sidebar: None,
                composer: None,
                code: None,
            },
            Self::CloudPost => Palette {
                canvas: 0xfff9f6,
                surface: 0xfffcf9,
                chrome: 0xfff3f4,
                line: 0xd8c6db,
                selection: 0xf3deef,
                message: 0xffefd8,
                accent: 0xa04779,
                primary: 0x965381,
                foreground: 0x3f315a,
                muted: 0x705c7c,
                link: 0x7750aa,
                positive: 0x27766e,
                warning: 0x905417,
                danger: 0xbc394d,
                sidebar: Some(0xfff7fb),
                composer: Some(0xfffbf7),
                code: Some(0xf3edf9),
            },
            // Under the sea: deep teal glass, pale aqua ink, glowing cyan.
            Self::Abyss => Palette {
                canvas: 0x0d2a3b,
                surface: 0x12344a,
                chrome: 0x0a2232,
                line: 0x2c5a70,
                selection: 0x1d4a62,
                message: 0x174159,
                accent: 0x5fe3d6,
                primary: 0x2a9db0,
                foreground: 0xe8fbff,
                muted: 0xa3c7d3,
                link: 0x8beee6,
                positive: 0x8ee6b8,
                warning: 0xf2d38c,
                danger: 0xff9fa6,
                sidebar: None,
                composer: None,
                code: None,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    Light,
    Dark,
}

#[derive(Clone, Copy)]
struct Active {
    effect: Option<Effect>,
    colors: Palette,
    dark: bool,
    reference: bool,
}

// Rendering helpers without a Desktop reference share the active window palette.
static ACTIVE: LazyLock<RwLock<Active>> = LazyLock::new(|| {
    RwLock::new(Active {
        effect: None,
        colors: Preset::Default.palette(),
        dark: false,
        reference: true,
    })
});

#[cfg(windows)]
pub(crate) fn control_palette() -> Palette { current().colors }

fn current() -> Active {
    *ACTIVE.read().unwrap()
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Fonts {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interface: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

impl Fonts {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }
}

static FONTS: LazyLock<RwLock<(SharedString, SharedString)>> =
    LazyLock::new(|| RwLock::new((UI_FONT.into(), CODE_FONT.into())));

pub fn interface_family() -> SharedString {
    FONTS.read().unwrap().0.clone()
}

pub fn code_family() -> SharedString {
    FONTS.read().unwrap().1.clone()
}

pub fn apply(appearance: Appearance, palette: Palette, fonts: &Fonts, effect: Option<Effect>, cx: &mut App) {
    let available = if fonts.is_default() {
        Vec::new()
    } else {
        cx.text_system().all_font_names()
    };
    let resolve = |name: Option<&str>, fallback: &'static str| {
        name.and_then(|name| {
            available
                .iter()
                .find(|font| font.eq_ignore_ascii_case(name))
        })
        .map_or_else(|| fallback.into(), |font| SharedString::from(font.clone()))
    };
    let ui = resolve(fonts.interface.as_deref(), UI_FONT);
    let code = resolve(fonts.code.as_deref(), CODE_FONT);
    *FONTS.write().unwrap() = (ui.clone(), code.clone());
    let dark = appearance == Appearance::Dark;
    let reference = !dark && palette == Preset::Default.palette();
    *ACTIVE.write().unwrap() = Active {
        effect,
        colors: palette,
        dark,
        reference,
    };
    Theme::change(
        if dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        None,
        cx,
    );
    Theme::update(cx, |theme| {
        theme.foreground = ink(INK).into();
        theme.muted_foreground = ink(MUTED).into();
        let table = table_colors(palette, dark);
        theme.table_head = table.header.into();
        theme.table_head_foreground = ink(INK).into();
        theme.table_hover = table.hover.into();
        theme.accent = if reference {
            gpui::rgba(0x1414140d).into()
        } else {
            gpui::rgb(palette.selection).into()
        };
        theme.primary = gpui::rgb(palette.primary).into();
        theme.font_family = ui;
        theme.font_size = px(UI_TEXT_SIZE);
        theme.mono_font_family = code;
        theme.mono_font_size = px(12.);
        theme.primary_hover = if reference {
            gpui::rgb(0x2867ff).into()
        } else {
            mix(gpui::rgb(palette.primary), gpui::rgb(palette.accent), 0.2).into()
        };
        theme.primary_active = if reference {
            gpui::rgb(0x124add).into()
        } else {
            mix(
                gpui::rgb(palette.primary),
                gpui::rgb(palette.foreground),
                0.14,
            )
            .into()
        };
        theme.ring = gpui::rgb(palette.accent).into();
        // A tinted border marks focus; the 3px outer halo looked heavy around
        // inputs and was clipped inside scrolling panels.
        theme.focus_ring = false;
        if !reference {
            theme.background = gpui::rgb(palette.canvas).into();
            theme.border = gpui::rgb(palette.line).into();
            theme.popover = gpui::rgb(palette.surface).into();
            theme.selection = gpui::rgb(palette.selection).into();
            theme.input = gpui::rgb(palette.line).into();
            theme.primary_foreground = gpui::rgb(0xffffff).into();
        }
    });
}

pub(crate) struct TableColors {
    pub surface: Rgba,
    pub header: Rgba,
    pub hover: Rgba,
    pub line: Rgba,
}

// The header and row highlight are painted over the shared table surface.
// Keep those overlays light so they don't obscure the wallpaper twice.
fn table_colors(palette: Palette, dark: bool) -> TableColors {
    let chrome = gpui::rgb(palette.chrome);
    let selection = gpui::rgb(palette.selection);
    TableColors {
        surface: gpui::rgb(palette.surface).alpha(if dark { 0.82 } else { 0.64 }),
        header: mix(chrome, selection, 0.65).alpha(0.54),
        hover: gpui::rgb(palette.accent).alpha(0.09),
        line: gpui::rgb(palette.line).alpha(0.82),
    }
}

pub(crate) fn table() -> TableColors {
    let active = current();
    table_colors(active.colors, active.dark)
}

pub(crate) fn cloud_post() -> bool {
    current().effect == Some(Effect::CloudPost)
}

pub fn primary() -> Rgba {
    gpui::rgb(current().colors.primary)
}

pub fn sidebar(value: u32) -> Rgba {
    current()
        .colors
        .sidebar
        .map_or_else(|| rgb(value), gpui::rgb)
}

pub fn composer(value: u32) -> Rgba {
    current()
        .colors
        .composer
        .map_or_else(|| rgb(value), gpui::rgb)
}

pub fn code(value: u32) -> Rgba {
    current().colors.code.map_or_else(|| rgb(value), gpui::rgb)
}

pub fn rgb(value: u32) -> Rgba {
    let Active {
        colors,
        dark,
        reference,
        ..
    } = current();
    let source = gpui::rgb(value);
    if reference {
        return source;
    }
    if let Some(color) = match value {
        0xfdfdfd => Some(colors.canvas),
        0xffffff | 0xfefefe | 0xfdfefe => Some(colors.surface),
        0xf4f5f7 | 0xf5f7fb | 0xfafafa => Some(colors.chrome),
        0xe4e7ed | 0xd5e3f3 => Some(colors.line),
        0xe2e9f7 | 0xe6eaf2 => Some(colors.selection),
        0xf0f6fd | 0xf0f6ff => Some(colors.message),
        ACCENT => Some(colors.accent),
        _ => None,
    } {
        return gpui::rgb(color);
    }
    if is_blue(source) {
        return gpui::rgb(colors.primary);
    }

    let tone = Hsla::from(source);
    if dark && tone.l >= 0.72 {
        let base = mix(
            gpui::rgb(colors.line),
            gpui::rgb(colors.surface),
            (tone.l - 0.72) / 0.28,
        );
        return if tone.s > 0.24 {
            mix(base, source, 0.09)
        } else {
            base
        };
    }
    if !dark && tone.l >= 0.77 && !is_warm(source) {
        let target = mix(
            gpui::rgb(colors.line),
            gpui::rgb(colors.surface),
            (tone.l - 0.77) / 0.23,
        );
        return mix(source, target, 0.83);
    }
    source
}

pub fn rgba(value: u32) -> Rgba {
    rgb(value >> 8).alpha((value & 0xff) as f32 / 255.)
}

pub fn ink(value: u32) -> Rgba {
    let Active {
        colors,
        dark,
        reference,
        ..
    } = current();
    let source = gpui::rgb(value);
    let tone = Hsla::from(source);
    if reference || tone.l >= 0.90 {
        return source;
    }
    if let Some(color) = match value {
        0x9d3c32 | 0xa74941 | 0xae413b | 0xc53f42 => Some(colors.danger),
        0x248365 | 0x318873 | 0x27775f => Some(colors.positive),
        0x95611f | 0xb17635 | 0xab782f => Some(colors.warning),
        _ => None,
    } {
        return gpui::rgb(color);
    }
    if is_blue(source) {
        return gpui::rgb(colors.link);
    }
    if tone.s < 0.32 || is_blue_gray(source) {
        let lightness = ((tone.l - 0.15) / 0.54).clamp(0., 1.);
        return mix(
            gpui::rgb(colors.foreground),
            gpui::rgb(colors.muted),
            lightness,
        );
    }
    if dark {
        return mix(source, gpui::rgb(0xf3ecf0), 0.55);
    }
    source
}

pub fn ink_alpha(value: u32) -> Rgba {
    ink(value >> 8).alpha((value & 0xff) as f32 / 255.)
}

fn is_blue(color: Rgba) -> bool {
    color.b - color.r > 0.24 && color.b - color.g > 0.08
}

fn is_blue_gray(color: Rgba) -> bool {
    color.b >= color.g && color.g >= color.r && color.b - color.r < 0.24
}

fn is_warm(color: Rgba) -> bool {
    color.r - color.b > 0.05 && color.r - color.g > 0.02
}

fn mix(start: Rgba, end: Rgba, amount: f32) -> Rgba {
    Rgba {
        r: start.r + (end.r - start.r) * amount,
        g: start.g + (end.g - start.g) * amount,
        b: start.b + (end.b - start.b) * amount,
        a: start.a + (end.a - start.a) * amount,
    }
}

#[cfg(test)]
mod table_tests {
    use super::*;

    #[test]
    fn wallpaper_remains_visible_through_header_and_hover_in_every_preset() {
        for preset in Preset::ALL {
            let palette = preset.palette();
            let colors = table_colors(palette, preset.appearance() == Appearance::Dark);
            let white = gpui::rgb(0xffffff);
            let black = gpui::rgb(0);
            for overlay in [colors.header, colors.hover] {
                let paint = |wallpaper| {
                    let body = mix(wallpaper, colors.surface, colors.surface.a);
                    mix(body, overlay, overlay.a)
                };
                let light = paint(white);
                let dark = paint(black);
                assert!(light.r - dark.r > 0.05, "{preset:?} hides the background");
                assert!(light.r - dark.r < 0.5, "{preset:?} lacks a legible surface");
            }
            assert_eq!(colors.surface.alpha(1.), gpui::rgb(palette.surface));
            assert_eq!(colors.line.alpha(1.), gpui::rgb(palette.line));
        }
    }
}

mod hex {
    use serde::{Deserialize, Deserializer, Serializer, de::Error as _};

    pub fn serialize<S: Serializer>(value: &u32, output: S) -> Result<S::Ok, S::Error> {
        output.serialize_str(&format!("#{value:06X}"))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(input: D) -> Result<u32, D::Error> {
        let value = String::deserialize(input)?;
        parse(&value).map_err(D::Error::custom)
    }

    pub fn parse(value: &str) -> Result<u32, &'static str> {
        let digits = value
            .strip_prefix('#')
            .filter(|digits| digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or("expected #RRGGBB")?;
        u32::from_str_radix(digits, 16).map_err(|_| "expected #RRGGBB")
    }
}

mod optional_hex {
    use serde::{Deserialize, Deserializer, Serializer, de::Error as _};

    pub fn serialize<S: Serializer>(value: &Option<u32>, output: S) -> Result<S::Ok, S::Error> {
        match value {
            Some(value) => super::hex::serialize(value, output),
            None => output.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(input: D) -> Result<Option<u32>, D::Error> {
        Option::<String>::deserialize(input)?
            .as_deref()
            .map(super::hex::parse)
            .transpose()
            .map_err(D::Error::custom)
    }
}
