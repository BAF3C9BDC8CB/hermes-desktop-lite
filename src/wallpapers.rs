use gpui::RenderImage;
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use crate::{
    i18n::text as tr,
    media::{read_local_image, render_encoded_image},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Builtin {
    BlueHour,
    Spring,
    Summer,
    Autumn,
    Kawaii,
    Xiaoke,
    Abyss,
    CloudPostDusk,
    CloudPostDay,
    WinterMoon,
    WinterGlow,
    WinterWatercolor,
    WinterTwilight,
    WinterPoster,
    WinterMoonFull,
    WinterGlowFull,
    WinterWatercolorFull,
    WinterTwilightFull,
    WinterPosterFull,
    WinterWink,
}

// An unavailable wallpaper must not prevent loading the rest of the settings.
pub(crate) fn read_optional_builtin<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Builtin>, D::Error> {
    let name = Option::<String>::deserialize(deserializer)?;
    Ok(name.and_then(|name| Builtin::deserialize(serde_json::Value::String(name)).ok()))
}

impl Builtin {
    pub const ALL: [Self; 20] = [
        Self::BlueHour,
        Self::WinterMoon,
        Self::WinterGlow,
        Self::WinterWatercolor,
        Self::WinterTwilight,
        Self::WinterPoster,
        Self::WinterMoonFull,
        Self::WinterGlowFull,
        Self::WinterWatercolorFull,
        Self::WinterTwilightFull,
        Self::WinterPosterFull,
        Self::WinterWink,
        Self::Spring,
        Self::Summer,
        Self::Autumn,
        Self::Kawaii,
        Self::Xiaoke,
        Self::Abyss,
        Self::CloudPostDusk,
        Self::CloudPostDay,
    ];

    pub(crate) const fn postal_scene(self) -> bool {
        matches!(self, Self::CloudPostDusk | Self::CloudPostDay)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::BlueHour => tr("蓝调时刻"),
            Self::Spring => tr("春樱"),
            Self::Summer => tr("夏日"),
            Self::Autumn => tr("金秋"),
            Self::Kawaii => tr("甜梦"),
            Self::Xiaoke => tr("小克"),
            Self::Abyss => tr("深海"),
            Self::CloudPostDusk => tr("云端邮局 · 暮光来信"),
            Self::CloudPostDay => tr("云端邮局 · 晴空鲸歌"),
            Self::WinterMoon => tr("冬夜 · 月光"),
            Self::WinterGlow => tr("冬夜 · 暖光"),
            Self::WinterWatercolor => tr("冬夜 · 雪白"),
            Self::WinterTwilight => tr("冬夜 · 黄昏"),
            Self::WinterPoster => tr("冬夜 · 海报"),
            Self::WinterMoonFull => tr("冬夜 · 月光全身"),
            Self::WinterGlowFull => tr("冬夜 · 路灯全身"),
            Self::WinterWatercolorFull => tr("冬夜 · 雪白全身"),
            Self::WinterTwilightFull => tr("冬夜 · 黄昏全身"),
            Self::WinterPosterFull => tr("冬夜 · 海报全身"),
            Self::WinterWink => tr("晴雪 · 眨眼"),
        }
    }

    pub fn bytes(self) -> &'static [u8] {
        match self {
            Self::BlueHour => include_bytes!("../assets/backgrounds/blue-hour.jpg"),
            Self::Spring => include_bytes!("../assets/backgrounds/spring.jpg"),
            Self::Summer => include_bytes!("../assets/backgrounds/summer.jpg"),
            Self::Autumn => include_bytes!("../assets/backgrounds/autumn.jpg"),
            Self::Kawaii => include_bytes!("../assets/backgrounds/kawaii.jpg"),
            Self::Xiaoke => include_bytes!("../assets/backgrounds/xiaoke.jpg"),
            Self::Abyss => include_bytes!("../assets/backgrounds/abyss.jpg"),
            Self::CloudPostDusk => include_bytes!("../assets/backgrounds/cloud-post-dusk.jpg"),
            Self::CloudPostDay => include_bytes!("../assets/backgrounds/cloud-post-day.jpg"),
            Self::WinterMoon => include_bytes!("../assets/backgrounds/winter-moon.jpg"),
            Self::WinterGlow => include_bytes!("../assets/backgrounds/winter-glow.jpg"),
            Self::WinterWatercolor => include_bytes!("../assets/backgrounds/winter-watercolor.jpg"),
            Self::WinterTwilight => include_bytes!("../assets/backgrounds/winter-twilight.jpg"),
            Self::WinterPoster => include_bytes!("../assets/backgrounds/winter-poster.jpg"),
            Self::WinterMoonFull => include_bytes!("../assets/backgrounds/winter-moon-full.jpg"),
            Self::WinterGlowFull => include_bytes!("../assets/backgrounds/winter-glow-full.jpg"),
            Self::WinterWatercolorFull => include_bytes!("../assets/backgrounds/winter-watercolor-full.jpg"),
            Self::WinterTwilightFull => include_bytes!("../assets/backgrounds/winter-twilight-full.jpg"),
            Self::WinterPosterFull => include_bytes!("../assets/backgrounds/winter-poster-full.jpg"),
            Self::WinterWink => include_bytes!("../assets/backgrounds/winter-wink.jpg"),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum Source {
    Builtin(Builtin),
    File(PathBuf),
}

impl Source {
    pub fn label(&self) -> String {
        match self {
            Self::Builtin(image) => image.name().into(),
            Self::File(path) => path
                .file_name()
                .and_then(|name| name.to_str())
                .map_or_else(|| path.display().to_string(), str::to_owned),
        }
    }

    pub fn render(&self, width: u32, height: u32) -> anyhow::Result<Arc<RenderImage>> {
        match self {
            Self::Builtin(image) => render_encoded_image(image.bytes(), width, height),
            Self::File(path) => render_encoded_image(&read_local_image(path)?, width, height),
        }
    }
}

pub struct Tile {
    pub source: Source,
    pub thumbnail: Option<Arc<RenderImage>>,
}

pub fn thumbnails(paths: Vec<PathBuf>) -> Vec<Tile> {
    Builtin::ALL
        .into_iter()
        .map(Source::Builtin)
        .chain(paths.into_iter().map(Source::File))
        .map(|source| Tile {
            thumbnail: source.render(384, 216).ok(),
            source,
        })
        .collect()
}

pub fn remember(history: &mut Vec<PathBuf>, path: &Path) {
    history.retain(|entry| entry != path);
    history.insert(0, path.to_owned());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn retired_wallpaper_preserves_other_background_preferences() {
        use crate::settings::BackgroundPreferences;
        let prefs: BackgroundPreferences = serde_json::from_str(
            r#"{"builtin_image":"retired-wallpaper","image_opacity":37}"#,
        ).unwrap();
        assert_eq!(prefs.builtin_image, None);
        assert_eq!(prefs.image_opacity, 37);
        let current: BackgroundPreferences = serde_json::from_str(
            r#"{"builtin_image":"blue_hour"}"#,
        ).unwrap();
        assert_eq!(current.builtin_image, Some(Builtin::BlueHour));
    }

    #[test]
    fn gallery_remembers_original_paths_without_writing_to_them() {
        let root = tempfile::tempdir().unwrap();
        let image = root.path().join("local.jpg");
        let original = Builtin::BlueHour.bytes();
        fs::write(&image, original).unwrap();
        let mut history = Vec::new();
        remember(&mut history, &image);
        remember(&mut history, &image);
        assert_eq!(history.len(), 1);
        let tiles = thumbnails(history);
        assert_eq!(tiles.len(), Builtin::ALL.len() + 1);
        assert!(tiles.iter().all(|tile| tile.thumbnail.is_some()));
        assert_eq!(fs::read(image).unwrap(), original);
    }
}
