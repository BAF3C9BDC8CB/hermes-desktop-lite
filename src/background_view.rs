use crate::theme::{self, Effect, Palette, Preset, ink, rgb};

use std::sync::Arc;

use anyhow::{Context as _, Result};

use gpui::{
    Context, Div, ObjectFit, PathPromptOptions, RenderImage, Rgba, SharedString, Subscription,
    Task, Window, div, img, prelude::*, px,
};
use gpui_component::slider::{Slider, SliderEvent, SliderState};

use crate::{
    i18n::text as tr,
    media::{read_local_image, render_encoded_image},
    settings::{BackgroundPreferences, DisplayPreferences},
    theme_package::{self, InstalledTheme, Manifest, Wallpaper},
    wallpapers::{self, Source as WallpaperSource, Tile},
};

use super::{
    Desktop,
    settings_view::setting_row,
    view::{CANVAS, control},
};

pub(super) struct BackgroundView {
    pub image: Option<Arc<RenderImage>>,
    job: Option<Task<()>>,
    package_job: Option<Task<()>>,
    pub(super) installed: Vec<InstalledTheme>,
    /// Thumbnails of installed packages' own backgrounds, by package path.
    pub(super) package_pictures: std::collections::HashMap<std::path::PathBuf, Arc<RenderImage>>,
    gallery: Option<Vec<Tile>>,
    gallery_job: Option<Task<()>>,
    /// The installed theme whose tile asks to confirm its deletion.
    deleting: Option<String>,
    error: Option<SharedString>,
    image_opacity: gpui::Entity<SliderState>,
    window_transparency: gpui::Entity<SliderState>,
    _subscriptions: [Subscription; 2],
}

impl BackgroundView {
    pub fn new(
        display: &mut DisplayPreferences,
        window: &Window,
        cx: &mut Context<Desktop>,
    ) -> Self {
        super::theme_designer::clear_drafts();
        let installed = InstalledTheme::catalog();
        apply_theme(display, &installed, cx);
        window.set_background_appearance(display.window_background());
        let prefs = display.background();
        let image_opacity = cx.new(|_| {
            SliderState::new()
                .max(100.)
                .default_value(f32::from(prefs.image_opacity()))
        });
        let window_transparency = cx.new(|_| {
            SliderState::new()
                .max(f32::from(BackgroundPreferences::MAX_WINDOW_TRANSPARENCY))
                .default_value(f32::from(prefs.window_transparency()))
        });
        let picture = cx.subscribe(&image_opacity, |desktop, _, event, cx| {
            if let SliderEvent::Change(value) = event {
                desktop.settings.display.background_mut().image_opacity = value.end() as u8;
                desktop.schedule_save(cx);
                cx.notify();
            }
        });
        let window_opacity = cx.subscribe_in(
            &window_transparency,
            window,
            |desktop, _, event, window, cx| {
                if let SliderEvent::Change(value) = event {
                    let previous = desktop.settings.display.window_background();
                    desktop
                        .settings
                        .display
                        .background_mut()
                        .window_transparency = value.end() as u8;
                    let appearance = desktop.settings.display.window_background();
                    if appearance != previous {
                        window.set_background_appearance(appearance);
                    }
                    desktop.schedule_save(cx);
                    cx.notify();
                }
            },
        );
        Self {
            image: None,
            job: None,
            package_job: None,
            installed,
            package_pictures: Default::default(),
            gallery: None,
            gallery_job: None,
            deleting: None,
            error: None,
            image_opacity,
            window_transparency,
            _subscriptions: [picture, window_opacity],
        }
    }
}

impl Desktop {
    pub(super) fn restore_background(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_background_sliders(window, cx);
        let prefs = self.settings.display.background();
        if let Some(image) = prefs.builtin_image {
            self.load_wallpaper(WallpaperSource::Builtin(image), false, cx);
        } else if let Some(path) = prefs.image.clone() {
            self.load_wallpaper(WallpaperSource::File(path), true, cx);
        } else if prefs.use_theme_image
            && let Some(package) = self.installed_theme().cloned()
        {
            self.load_theme_image(package, cx);
        }
    }

    pub(super) fn select_theme(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.display.theme == id {
            return;
        }
        if self.theme_designer.preview.as_ref().is_some_and(|preview| preview.id != id) {
            self.discard_theme_preview();
        }
        self.background_view.job = None;
        self.background_view.image = None;
        self.background_view.error = None;
        self.settings.display.theme = id.to_owned();
        apply_theme(
            &mut self.settings.display,
            &self.background_view.installed,
            cx,
        );
        window.set_background_appearance(self.settings.display.window_background());
        self.restore_background(window, cx);
        self.remeasure_transcript();
        self.persist(cx);
        cx.notify();
    }

    fn sync_background_sliders(&self, window: &mut Window, cx: &mut Context<Self>) {
        let prefs = self.settings.display.background();
        self.background_view.image_opacity.update(cx, |state, cx| {
            state.set_value(f32::from(prefs.image_opacity()), window, cx)
        });
        self.background_view
            .window_transparency
            .update(cx, |state, cx| {
                state.set_value(f32::from(prefs.window_transparency()), window, cx)
            });
    }

    fn choose_background(&mut self, cx: &mut Context<Self>) {
        if self.background_view.job.is_some() {
            return;
        }
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("选择背景图").into()),
        });
        self.background_view.error = None;
        self.background_view.job = Some(cx.spawn(async move |view, cx| {
            let selection = paths.await;
            let _ = view.update(cx, |desktop, cx| {
                desktop.background_view.job = None;
                match selection {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            desktop.load_wallpaper(WallpaperSource::File(path), false, cx);
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => {
                        desktop.background_view.error = Some(tr("无法打开文件选择窗口").into());
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn load_wallpaper(&mut self, source: WallpaperSource, restoring: bool, cx: &mut Context<Self>) {
        let terminal =
            cfg!(windows) && restoring && self.settings.display.theme == Preset::Terminal.id();
        let pending = self.runtime.spawn_blocking(move || -> Result<_> {
            #[cfg(windows)]
            let source = if terminal
                && let WallpaperSource::File(path) = &source
                && crate::terminal_appearance::background()
                    .and_then(|prefs| prefs.image)
                    .as_ref()
                    == Some(path)
            {
                WallpaperSource::Builtin(wallpapers::Builtin::BlueHour)
            } else {
                source
            };
            #[cfg(not(windows))]
            let _ = terminal;
            let pixels = source.render(3072, 2304)?;
            Ok((source, pixels))
        });
        self.background_view.job = Some(cx.spawn(async move |view, cx| {
            let loaded = pending
                .await
                .context(tr("无法加载背景图"))
                .and_then(|result| result);
            let _ = view.update(cx, |desktop, cx| {
                desktop.background_view.job = None;
                match loaded {
                    Ok((source, pixels)) => {
                        desktop.background_view.image = Some(pixels);
                        desktop.background_view.error = None;
                        let prefs = desktop.settings.display.background_mut();
                        let (file, builtin) = match &source {
                            WallpaperSource::File(path) => (Some(path.clone()), None),
                            WallpaperSource::Builtin(image) => (None, Some(*image)),
                        };
                        let changed = prefs.image != file
                            || prefs.builtin_image != builtin
                            || prefs.use_theme_image;
                        prefs.image = file.clone();
                        prefs.builtin_image = builtin;
                        prefs.use_theme_image = false;
                        let remembered = file.is_some_and(|path| {
                            let history = &mut desktop.settings.display.wallpaper_history;
                            if changed || !history.contains(&path) {
                                wallpapers::remember(history, &path);
                                true
                            } else {
                                false
                            }
                        });
                        if changed || remembered {
                            desktop.persist(cx);
                            if desktop.background_view.gallery.is_some()
                                || desktop.background_view.gallery_job.is_some()
                            {
                                desktop.refresh_wallpaper_gallery(cx);
                            }
                        }
                    }
                    Err(error) => desktop.background_view.error = Some(error.to_string().into()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn refresh_wallpaper_gallery(&mut self, cx: &mut Context<Self>) {
        let display = &self.settings.display;
        let mut paths = display.wallpaper_history.clone();
        for prefs in std::iter::once(&display.background)
            .chain(display.terminal_background.iter())
            .chain(display.theme_backgrounds.values())
        {
            if let Some(path) = &prefs.image
                && !paths.contains(path)
            {
                paths.push(path.clone());
            }
        }
        let packages: Vec<InstalledTheme> = self
            .background_view
            .installed
            .iter()
            .filter(|entry| entry.manifest.background.is_some() && !self.background_view.package_pictures.contains_key(&entry.path))
            .cloned()
            .collect();
        let pending = self.runtime.spawn_blocking(move || {
            let pictures: Vec<_> = packages
                .into_iter()
                .filter_map(|entry| Some((entry.path.clone(), render_encoded_image(&entry.wallpaper().ok()?, 384, 216).ok()?)))
                .collect();
            (wallpapers::thumbnails(paths), pictures)
        });
        self.background_view.gallery_job = Some(cx.spawn(async move |view, cx| {
            let Ok((tiles, pictures)) = pending.await else { return };
            let _ = view.update(cx, |desktop, cx| {
                desktop.background_view.gallery_job = None;
                desktop.background_view.gallery = Some(tiles);
                desktop.background_view.package_pictures.extend(pictures);
                cx.notify();
            });
        }));
    }

    fn wallpaper_gallery(&self, cx: &mut Context<Self>) -> Div {
        let mut gallery = div().flex().flex_col().gap_2().py_2();
        let Some(tiles) = &self.background_view.gallery else {
            return gallery
                .text_size(px(11.))
                .text_color(ink(0x68768b))
                .child(tr("正在读取…"));
        };
        let prefs = self.settings.display.background();
        let idle = self.background_view.job.is_none();
        let builtin = wallpapers::Builtin::ALL.len().min(tiles.len());
        for (heading, section) in
            [(tr("内置背景"), &tiles[..builtin]), (tr("我的背景"), &tiles[builtin..])]
        {
            if section.is_empty() {
                continue;
            }
            gallery = gallery.child(gallery_heading(heading)).child(
                div().grid().grid_cols(5).gap_2().children(section.iter().enumerate().map(|(index, tile)| {
                    let is_selected = match &tile.source {
                        WallpaperSource::Builtin(image) => prefs.builtin_image == Some(*image),
                        WallpaperSource::File(path) => prefs.image.as_ref() == Some(path),
                    };
                    let source = tile.source.clone();
                    let forget = match &tile.source {
                        WallpaperSource::File(path) => Some(path.clone()),
                        WallpaperSource::Builtin(_) => None,
                    };
                    gallery_tile((heading, index), source.label().into(), tile.thumbnail.clone(), is_selected)
                        .when(tile.thumbnail.is_some() && idle, |tile| {
                            tile.cursor_pointer()
                                .hover(|tile| tile.border_color(rgb(0x185aff)))
                                .on_click(cx.listener(move |desktop, _, _, cx| {
                                    desktop.load_wallpaper(source.clone(), false, cx)
                                }))
                        })
                        .children(forget.map(|path| {
                            tile_badge(("forget-wallpaper", index), crate::icons::TAB_CLOSE, 0, true).on_click(cx.listener(
                                move |desktop, _, window, cx| {
                                    cx.stop_propagation();
                                    desktop.forget_wallpaper(path.clone(), window, cx)
                                },
                            ))
                        }))
                }))
            );
        }
        gallery
    }

    /// Removes an installed theme package; a window showing it falls back
    /// to the default theme.
    fn delete_theme(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.background_view.deleting = None;
        let installed = &mut self.background_view.installed;
        let Some(index) = installed.iter().position(|entry| entry.manifest.id == id) else {
            return;
        };
        if let Err(error) = std::fs::remove_file(&installed[index].path) {
            self.background_view.error = Some(format!("{}: {error}", tr("无法删除主题")).into());
            cx.notify();
            return;
        }
        let entry = installed.remove(index);
        self.background_view.package_pictures.remove(&entry.path);
        self.settings.display.theme_backgrounds.remove(id);
        if self.settings.display.theme == id {
            self.select_theme(Preset::default().id(), window, cx);
        } else {
            self.persist(cx);
        }
        cx.notify();
    }

    /// The background a theme ships with, before the user changed it.
    fn theme_default_background(&self, id: &str) -> BackgroundPreferences {
        match self.background_view.installed.iter().find(|entry| entry.manifest.id == id) {
            Some(entry) => entry.manifest.preferences(),
            None => match id {
                "terminal" => BackgroundPreferences::TERMINAL,
                "default" => BackgroundPreferences::DEFAULT,
                id => BackgroundPreferences::for_theme(id).clone(),
            },
        }
    }

    /// Puts a theme's picture, opacity and transparency back to what it
    /// ships with.
    fn reset_theme_background(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let defaults = self.theme_default_background(id);
        *self.settings.display.background_mut_for(id) = defaults;
        if self.settings.display.theme == id {
            self.background_view.job = None;
            self.background_view.image = None;
            self.background_view.error = None;
            window.set_background_appearance(self.settings.display.window_background());
            self.restore_background(window, cx);
        }
        self.persist(cx);
        cx.notify();
    }

    fn clear_background(&mut self, cx: &mut Context<Self>) {
        self.background_view.job = None;
        self.background_view.image = None;
        self.background_view.error = None;
        let prefs = self.settings.display.background_mut();
        prefs.image = None;
        prefs.builtin_image = None;
        prefs.use_theme_image = false;
        self.persist(cx);
        cx.notify();
    }

    pub(super) fn has_workspace_background(&self) -> bool {
        let prefs = self.settings.display.background();
        prefs.window_transparency() != 0
            || self.background_view.image.is_some()
            || self.ambient_effect().is_some()
    }

    /// The theme's live effect, if it has one and the user allows motion.
    pub(super) fn ambient_effect(&self) -> Option<Effect> {
        let effect = match self.installed_theme() {
            Some(entry) => entry.effect(),
            None => Preset::named(&self.settings.display.theme).and_then(Preset::effect),
        };
        effect.filter(|_| self.settings.display.motion_effects)
    }

    pub(super) fn motion_frame_rate(&self) -> crate::settings::MotionFrameRate {
        self.settings.display.motion_frame_rate
    }

    pub(super) fn workspace_tint(&self, solid: u32, tint: f32) -> Rgba {
        let color = rgb(solid);
        if self.has_workspace_background() {
            color.alpha(
                tint * (1.
                    - f32::from(self.settings.display.background().window_transparency()) / 100.),
            )
        } else {
            color
        }
    }

    pub(super) fn cloud_post_margin(&self, window: &Window) -> Option<f32> {
        let display = &self.settings.display;
        let prefs = display.background();
        (display.theme == Preset::CloudPost.id()
            && prefs.builtin_image.is_some_and(wallpapers::Builtin::postal_scene)
            && prefs.image_opacity() > 0)
            .then(|| crate::cloud_post::margin(self.room_area_width(window), window.viewport_size().height.into()))
    }

    pub(super) fn chat_background(&self, window: &Window) -> Div {
        let prefs = self.settings.display.background();
        if let Some(margin) = self.cloud_post_margin(window)
            && let Some(image) = self.background_view.image.as_ref()
        {
            return crate::cloud_post::sky(
                image.clone(),
                margin,
                f32::from(prefs.image_opacity()) / 100.,
                1. - f32::from(prefs.window_transparency()) / 100.,
                prefs.builtin_image == Some(wallpapers::Builtin::CloudPostDusk),
            );
        }
        self.workspace_background()
    }

    pub(super) fn workspace_background(&self) -> Div {
        let prefs = self.settings.display.background();
        let window_opacity = 1. - f32::from(prefs.window_transparency()) / 100.;
        let image = self.background_view.image.as_ref();
        let image_opacity = image.map_or(0., |_| f32::from(prefs.image_opacity()) / 100.);
        let photo_alpha = window_opacity * image_opacity;
        // For opaque photo pixels, the image and canvas together have the requested window opacity.
        let canvas_alpha = if window_opacity == 1. {
            1.
        } else {
            (window_opacity - photo_alpha) / (1. - photo_alpha)
        };
        div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .bg(rgb(CANVAS).alpha(canvas_alpha))
            .children(image.filter(|_| photo_alpha > 0.).map(|image| {
                img(image.clone())
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .opacity(photo_alpha)
            }))
    }

    /// A live theme's backdrop: the photo under a veil in the theme's colors
    /// (for 冬夜 a dusk running from blue-violet to rose). The image opacity
    /// setting decides how much of the photo shows through.
    pub(super) fn ambient_backdrop(&self, effect: Effect, window: &Window) -> Div {
        if effect == Effect::CloudPost {
            return self.chat_background(window);
        }
        let prefs = self.settings.display.background();
        let window_opacity = 1. - f32::from(prefs.window_transparency()) / 100.;
        let image = self.background_view.image.as_ref();
        let veil = image.map_or(1., |_| 1. - f32::from(prefs.image_opacity()) / 100.);
        let (top, bottom) = match effect {
            Effect::Winter if self.settings.display.theme == Preset::Frost.id() => (0x3e5a92, 0x7090c6),
            Effect::Winter if self.settings.display.theme == Preset::Winter.id() => (0x575e8a, 0x9977a2),
            Effect::Winter => (0x424a7c, 0x8c6696),
            Effect::Xiaoke => crate::xiaoke::VEIL,
            Effect::Abyss => crate::abyss::VEIL,
            effect => crate::seasons::veil(effect),
        };
        div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .bg(rgb(CANVAS).alpha(window_opacity))
            .children(image.map(|image| {
                img(image.clone())
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .opacity(window_opacity)
            }))
            .child(div().absolute().inset_0().bg(gpui::linear_gradient(
                180.,
                gpui::linear_color_stop(gpui::rgb(top).alpha(veil * window_opacity), 0.),
                gpui::linear_color_stop(gpui::rgb(bottom).alpha(veil * 0.86 * window_opacity), 1.),
            )))
    }

    pub(super) fn appearance_preferences(&self, cx: &mut Context<Self>) -> Div {
        if self.theme_editor.is_some() {
            return self.theme_editor_view(cx);
        }
        let prefs = self.settings.display.background();
        let file_name = prefs
            .builtin_image
            .map(|image| image.name().to_owned())
            .or_else(|| {
                prefs
                    .image
                    .as_ref()
                    .and_then(|path| path.file_name())
                    .map(|name| name.to_string_lossy().into_owned())
            })
            .or_else(|| prefs.use_theme_image.then(|| tr("主题自带").to_owned()));
        let is_loading = self.background_view.job.is_some();
        let picker = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .children(
                (prefs.image.is_some() || prefs.builtin_image.is_some() || prefs.use_theme_image)
                    .then(|| {
                        control("clear-background", tr("移除背景图"))
                            .on_click(cx.listener(|desktop, _, _, cx| desktop.clear_background(cx)))
                    }),
            )
            .child(
                control(
                    "choose-background",
                    if is_loading {
                        tr("正在读取…")
                    } else {
                        tr("选择图片…")
                    },
                )
                .when(!is_loading, |button| {
                    button.on_click(cx.listener(|desktop, _, _, cx| desktop.choose_background(cx)))
                }),
            );
        let current = div()
            .w(px(200.))
            .flex_none()
            .aspect_ratio(16. / 9.)
            .rounded(px(6.))
            .overflow_hidden()
            .border_1()
            .border_color(rgb(0xd4dfef))
            .bg(rgb(CANVAS))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(11.))
            .text_color(ink(0x68768b))
            .map(|frame| match self.background_view.image.clone() {
                Some(image) => frame.child(img(image).size_full().object_fit(ObjectFit::Cover)),
                None => frame.child(tr("无背景图")),
            });
        let settings = div()
            .min_w_0()
            .flex_1()
            .flex()
            .flex_col()
            .children(file_name.map(|file_name| {
                div()
                    .truncate()
                    .text_size(px(12.))
                    .text_color(ink(0x4d596d))
                    .child(file_name)
            }))
            .child(setting_row(
                tr("图片不透明度"),
                None,
                opacity_control(
                    &self.background_view.image_opacity,
                    tr("图片不透明度"),
                    prefs.image_opacity(),
                    self.background_view.image.is_some(),
                ),
            ))
            .child(setting_row(
                tr("窗口透明度"),
                Some(tr("数值越高，桌面背景越明显。")),
                opacity_control(
                    &self.background_view.window_transparency,
                    tr("窗口透明度"),
                    prefs.window_transparency(),
                    true,
                ),
            ));
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(self.theme_presets(cx))
            .child(self.motion_preferences(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(13.))
                                    .text_color(ink(0x29374a))
                                    .child(tr("背景图")),
                            )
                            .child(picker),
                    )
                    .child(div().flex().items_center().gap_4().child(current).child(settings))
                    .children(self.background_view.error.as_ref().map(|error| {
                        div()
                            .text_size(px(12.))
                            .text_color(ink(0xa74941))
                            .child(error.clone())
                    }))
                    .child(self.wallpaper_gallery(cx)),
            )
    }

    /// Drops a picture from 我的背景; themes that showed it fall back to
    /// their own default.
    fn forget_wallpaper(&mut self, path: std::path::PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let display = &mut self.settings.display;
        let showing = display.background().image.as_ref() == Some(&path);
        display.wallpaper_history.retain(|entry| entry != &path);
        let release = |prefs: &mut BackgroundPreferences, fallback: &BackgroundPreferences| {
            if prefs.image.as_ref() == Some(&path) {
                prefs.image = None;
                prefs.builtin_image = fallback.builtin_image;
            }
        };
        release(&mut display.background, &BackgroundPreferences::DEFAULT);
        if let Some(prefs) = display.terminal_background.as_mut() {
            release(prefs, &BackgroundPreferences::TERMINAL);
        }
        for (id, prefs) in display.theme_backgrounds.iter_mut() {
            release(prefs, BackgroundPreferences::for_theme(id));
        }
        if showing {
            self.background_view.image = None;
            self.restore_background(window, cx);
        }
        self.persist(cx);
        self.refresh_wallpaper_gallery(cx);
        cx.notify();
    }

    fn theme_presets(&self, cx: &mut Context<Self>) -> Div {
        let installed = &self.background_view.installed;
        let previewing = self.theme_designer.preview.as_ref().map(|preview| preview.id.as_str());
        let choices = Preset::ALL
            .into_iter()
            .map(|preset| (preset.id(), preset.name(), preset.palette(), false))
            .chain(installed.iter().map(|entry| {
                let manifest = &entry.manifest;
                (
                    manifest.id.as_str(),
                    manifest.name.as_str(),
                    manifest.colors,
                    previewing != Some(manifest.id.as_str()),
                )
            }))
            .collect::<Vec<_>>();
        let can_manage = self.background_view.package_job.is_none();
        let deleting = self.background_view.deleting.as_deref();
        div()
            .pt_3()
            .pb_2()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(13.))
                            .text_color(ink(0x29374a))
                            .child(tr("主题")),
                    )
                    .child(
                        control("design-theme", tr("✨ 用 AI 做主题"))
                            .text_color(rgb(0x185aff))
                            .on_click(cx.listener(|desktop, _, window, cx| desktop.design_theme(window, cx))),
                    )
                    .child(
                        control("edit-theme", tr("编辑主题")).when(can_manage, |button| {
                            button.on_click(
                                cx.listener(|desktop, _, window, cx| {
                                    desktop.edit_theme(window, cx)
                                }),
                            )
                        }),
                    )
                    .child(
                        control("import-theme", tr("导入主题…")).when(can_manage, |button| {
                            button.on_click(cx.listener(|desktop, _, window, cx| {
                                desktop.import_theme(window, cx)
                            }))
                        }),
                    )
                    .child(
                        control("export-theme", tr("导出主题…")).when(can_manage, |button| {
                            button
                                .on_click(cx.listener(|desktop, _, _, cx| desktop.export_theme(cx)))
                        }),
                    ),
            )
            .child(
                div()
                    .grid()
                    .grid_cols(4)
                    .gap_2()
                    .children(choices.into_iter().enumerate().map(
                        |(index, (id, name, palette, removable))| {
                            let selected = self.settings.display.theme == id;
                            let picture = self.theme_picture(id);
                            let confirming = deleting == Some(id);
                            let changed = self.settings.display.background_for(id) != &self.theme_default_background(id);
                            let group: SharedString = format!("theme-tile-{id}").into();
                            let id = id.to_owned();
                            let name: SharedString = name.to_owned().into();
                            let remove = (removable && can_manage && !confirming).then(|| {
                                let id = id.clone();
                                tile_badge(("delete-theme", index), crate::icons::TAB_CLOSE, 0, true).on_click(cx.listener(
                                    move |desktop, _, _, cx| {
                                        cx.stop_propagation();
                                        desktop.background_view.deleting = Some(id.clone());
                                        cx.notify();
                                    },
                                ))
                            });
                            // Always on the chosen theme; on the others
                            // only under the pointer, so the grid stays calm.
                            let reset = (changed && !confirming).then(|| {
                                let id = id.clone();
                                tile_badge(("reset-theme", index), crate::icons::UNDO, usize::from(removable), false)
                                    .aria_label(tr("恢复主题默认背景"))
                                    .when(!selected, |badge| {
                                        badge.opacity(0.).group_hover(group.clone(), |style| style.opacity(1.))
                                    })
                                    .on_click(cx.listener(move |desktop, _, window, cx| {
                                        cx.stop_propagation();
                                        desktop.reset_theme_background(&id, window, cx);
                                    }))
                            });
                            let confirm = (removable && confirming).then(|| {
                                let id = id.clone();
                                delete_prompt(index, cx.listener(move |desktop, _, window, cx| {
                                    cx.stop_propagation();
                                    desktop.delete_theme(&id, window, cx);
                                }), cx.listener(|desktop, _, _, cx| {
                                    cx.stop_propagation();
                                    desktop.background_view.deleting = None;
                                    cx.notify();
                                }))
                            });
                            // Keyed by theme, not position: a click in
                            // flight must not land on the theme that slides
                            // into a deleted one's place.
                            div()
                                .id(SharedString::from(format!("theme-preset-{id}")))
                                .group(group)
                                .aria_label(name.clone())
                                .relative()
                                .min_w_0()
                                .p_1()
                                .rounded(px(6.))
                                .border_1()
                                .border_color(rgb(if selected { 0x185aff } else { 0xe4e7ed }))
                                .bg(rgb(if selected { 0xe2e9f7 } else { 0xffffff }))
                                .hover(|card| card.border_color(rgb(0x185aff)))
                                .cursor_pointer()
                                .child(theme_thumbnail(palette, picture))
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(11.))
                                        .text_color(ink(0x4d596d))
                                        .pt_1()
                                        .text_center()
                                        .child(name),
                                )
                                .children(reset)
                                .children(remove)
                                .children(confirm)
                                .on_click(cx.listener(move |desktop, _, window, cx| {
                                    desktop.select_theme(&id, window, cx)
                                }))
                        },
                    )),
            )
    }

    /// The gallery thumbnail of the picture a theme shows behind it.
    fn theme_picture(&self, id: &str) -> Option<(Arc<RenderImage>, f32)> {
        let prefs = self.settings.display.background_for(id);
        let source = match (prefs.builtin_image, &prefs.image) {
            (Some(image), _) => WallpaperSource::Builtin(image),
            (None, Some(path)) => WallpaperSource::File(path.clone()),
            (None, None) if prefs.use_theme_image => {
                let entry = self.background_view.installed.iter().find(|entry| entry.manifest.id == id)?;
                return self
                    .background_view
                    .package_pictures
                    .get(&entry.path)
                    .map(|image| (image.clone(), f32::from(prefs.image_opacity()) / 100.));
            }
            (None, None) => return None,
        };
        self.background_view
            .gallery
            .as_ref()?
            .iter()
            .find(|tile| tile.source == source)?
            .thumbnail
            .clone()
            .map(|image| (image, f32::from(prefs.image_opacity()) / 100.))
    }

    pub(super) fn installed_theme(&self) -> Option<&InstalledTheme> {
        self.background_view
            .installed
            .iter()
            .find(|entry| entry.manifest.id == self.settings.display.theme)
    }

    fn import_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.background_view.package_job.is_some() {
            return;
        }
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("导入主题…").into()),
        });
        let runtime = self.runtime.clone();
        self.background_view.package_job = Some(cx.spawn_in(window, async move |view, cx| {
            let result = async {
                let selected = paths.await.context(tr("无法打开文件选择窗口"))??;
                let Some(path) = selected.and_then(|paths| paths.into_iter().next()) else {
                    return Ok(None);
                };
                Ok::<_, anyhow::Error>(Some(
                    runtime
                        .spawn_blocking(move || InstalledTheme::install(&path, false))
                        .await??,
                ))
            }
            .await;
            let _ = view.update_in(cx, |desktop, window, cx| {
                desktop.background_view.package_job = None;
                match result {
                    Ok(Some(package)) => {
                        let id = package.manifest.id.clone();
                        desktop.background_view.installed.push(package);
                        desktop.background_view.installed.sort_by(|a, b| {
                            (&a.manifest.name, &a.manifest.id)
                                .cmp(&(&b.manifest.name, &b.manifest.id))
                        });
                        desktop.select_theme(&id, window, cx);
                    }
                    Ok(None) => {}
                    Err(error) => desktop.background_view.error = Some(error.to_string().into()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn export_theme(&mut self, cx: &mut Context<Self>) {
        if self.background_view.package_job.is_some() {
            return;
        }
        let Some(directory) = dirs::download_dir().or_else(dirs::document_dir) else {
            self.background_view.error = Some(tr("没有可用的保存目录").into());
            cx.notify();
            return;
        };
        let installed = self.installed_theme().cloned();
        let mut manifest = installed.as_ref().map_or_else(
            || {
                Manifest::from_preset(
                    Preset::named(&self.settings.display.theme).unwrap_or_default(),
                )
            },
            |theme| theme.manifest.clone(),
        );
        let prefs = self.settings.display.background().clone();
        let name = format!("{}.hermes-theme", manifest.id);
        let destination = cx.prompt_for_new_path(&directory, Some(&name));
        let runtime = self.runtime.clone();
        self.background_view.package_job = Some(cx.spawn(async move |view, cx| {
            let result = async {
                let Some(path) = destination.await.context(tr("保存对话框已关闭"))?? else {
                    return Ok(());
                };
                runtime
                    .spawn_blocking(move || {
                        let image = wallpaper_bytes(&prefs, installed.as_ref())?;
                        let sprites = installed.as_ref().map(InstalledTheme::sprites).transpose()?.unwrap_or_default();
                        manifest.background = image.as_ref().map(|_| Wallpaper {
                            opacity: prefs.image_opacity(),
                        });
                        manifest.window_transparency = prefs.window_transparency();
                        theme_package::export(&path, &manifest, image.as_deref(), &sprites)
                    })
                    .await?
            }
            .await;
            let _ = view.update(cx, |desktop, cx| {
                desktop.background_view.package_job = None;
                desktop.background_view.error = result.err().map(|error| error.to_string().into());
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn load_theme_image(&mut self, package: InstalledTheme, cx: &mut Context<Self>) {
        let job = self.runtime.spawn_blocking(move || -> Result<_> {
            render_encoded_image(&package.wallpaper()?, 3072, 2304)
        });
        self.background_view.job = Some(cx.spawn(async move |view, cx| {
            let result = job
                .await
                .context(tr("无法加载背景图"))
                .and_then(|result| result);
            let _ = view.update(cx, |desktop, cx| {
                desktop.background_view.job = None;
                match result {
                    Ok(image) => desktop.background_view.image = Some(image),
                    Err(error) => desktop.background_view.error = Some(error.to_string().into()),
                }
                cx.notify();
            });
        }));
    }

}

pub(super) fn wallpaper_bytes(
    prefs: &BackgroundPreferences,
    installed: Option<&InstalledTheme>,
) -> Result<Option<Vec<u8>>> {
    if let Some(image) = prefs.builtin_image {
        Ok(Some(image.bytes().to_vec()))
    } else if let Some(path) = &prefs.image {
        read_local_image(path).map(Some)
    } else if prefs.use_theme_image {
        installed.map(InstalledTheme::wallpaper).transpose()
    } else {
        Ok(None)
    }
}

pub(super) fn apply_theme(
    display: &mut DisplayPreferences,
    installed: &[InstalledTheme],
    cx: &mut gpui::App,
) {
    if let Some(entry) = installed
        .iter()
        .find(|entry| entry.manifest.id == display.theme)
    {
        let manifest = &entry.manifest;
        display
            .theme_backgrounds
            .entry(manifest.id.clone())
            .or_insert_with(|| manifest.preferences());
        theme::apply(manifest.appearance, manifest.colors, &manifest.fonts, entry.effect(), cx);
        return;
    }
    let preset = Preset::named(&display.theme).unwrap_or_default();
    display.theme = preset.id().to_owned();
    theme::apply(
        preset.appearance(),
        preset.palette(),
        &theme::Fonts::default(),
        preset.effect(),
        cx,
    );
}

/// A miniature of the window in a theme: its picture (if it has one) under
/// the tab strip, sidebar, two messages and the composer in its colors.
pub(super) fn theme_thumbnail(palette: Palette, picture: Option<(Arc<RenderImage>, f32)>) -> Div {
    let glass: f32 = if picture.is_some() { 0.72 } else { 1. };
    let tone = |color: u32, alpha: f32| gpui::rgb(color).alpha(alpha);
    let bubble = |width: f32, color: u32| {
        div()
            .h(px(8.))
            .w(gpui::relative(width))
            .rounded(px(2.))
            .bg(tone(color, (glass + 0.1).min(1.)))
    };
    div()
        .relative()
        .w_full()
        .aspect_ratio(2.)
        .rounded(px(4.))
        .overflow_hidden()
        .bg(gpui::rgb(palette.canvas))
        .children(picture.map(|(image, opacity)| {
            div()
                .absolute()
                .inset_0()
                .child(img(image).size_full().object_fit(ObjectFit::Cover))
                .child(div().absolute().inset_0().bg(tone(palette.canvas, 1. - opacity)))
        }))
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .child(
                    div().h(px(9.)).flex_none().bg(tone(palette.chrome, glass)).child(
                        div()
                            .ml(px(18.))
                            .h_full()
                            .w(px(26.))
                            .bg(tone(palette.surface, glass))
                            .border_b_1()
                            .border_color(gpui::rgb(palette.accent)),
                    ),
                )
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .child(div().w(px(16.)).h_full().bg(tone(palette.surface, glass * 0.85)))
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .p(px(5.))
                                .child(bubble(0.7, palette.message))
                                .child(div().flex().justify_end().child(bubble(0.45, palette.selection)))
                                .child(div().flex_1())
                                .child(
                                    div()
                                        .h(px(10.))
                                        .rounded(px(3.))
                                        .bg(tone(palette.surface, (glass + 0.1).min(1.)))
                                        .border_1()
                                        .border_color(tone(palette.line, 0.8))
                                        .flex()
                                        .justify_end()
                                        .items_center()
                                        .pr(px(2.))
                                        .child(div().size(px(5.)).rounded_full().bg(gpui::rgb(palette.accent))),
                                ),
                        ),
                ),
        )
}

fn opacity_control(
    state: &gpui::Entity<SliderState>,
    label: &'static str,
    value: u8,
    enabled: bool,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap_3()
        .child(
            div().w(px(126.)).child(
                Slider::new(state)
                    .accessibility_label(label)
                    .disabled(!enabled)
                    .w_full(),
            ),
        )
        .child(
            div()
                .w(px(34.))
                .text_right()
                .text_size(px(12.))
                .text_color(ink(if enabled { 0x41608a } else { 0x77859a }))
                .child(format!("{value}%")),
        )
}

fn gallery_heading(text: &'static str) -> Div {
    div().text_size(px(11.)).text_color(ink(0x68768b)).child(text)
}

/// A picture in the background gallery; the caller makes it clickable.
fn gallery_tile(
    id: impl Into<gpui::ElementId>,
    label: SharedString,
    thumbnail: Option<Arc<RenderImage>>,
    selected: bool,
) -> gpui::Stateful<Div> {
    let missing = thumbnail.is_none();
    div()
        .id(id)
        .aria_label(label.clone())
        .relative()
        .min_w_0()
        .p_1()
        .rounded(px(6.))
        .border_1()
        .border_color(rgb(if selected { 0x185aff } else { 0xe4e7ed }))
        .bg(rgb(if selected { 0xe2e9f7 } else { 0xffffff }))
        .child(
            div()
                .w_full()
                .aspect_ratio(16. / 9.)
                .rounded(px(4.))
                .overflow_hidden()
                .bg(rgb(0xf4f5f7))
                .children(thumbnail.map(|image| img(image).size_full().object_fit(ObjectFit::Cover))),
        )
        .child(
            div()
                .truncate()
                .text_size(px(11.))
                .text_color(ink(0x4d596d))
                .pt_1()
                .child(label),
        )
        .children(missing.then(|| {
            div()
                .text_size(px(10.))
                .text_color(ink(0x68768b))
                .child(tr("原图不可用"))
        }))
}

/// A round button in a tile's upper right corner, `slot` buttons in from
/// the edge: a dark disc with a light ring, readable on light and dark
/// pictures alike. It keeps the press to itself so the tile under it never
/// sees a click.
fn tile_badge(
    id: impl Into<gpui::ElementId>,
    icon: &'static str,
    slot: usize,
    destructive: bool,
) -> gpui::Stateful<Div> {
    let hover = if destructive {
        gpui::hsla(0., 0.7, 0.48, 1.)
    } else {
        gpui::hsla(218. / 360., 0.85, 0.55, 1.)
    };
    div()
        .id(id)
        .aria_label(tr("移除"))
        .absolute()
        .top(px(6.))
        .right(px(6. + 24. * slot as f32))
        .size(px(20.))
        .rounded_full()
        .bg(gpui::hsla(0., 0., 0.08, 0.78))
        .border_1()
        .border_color(gpui::hsla(0., 0., 1., 0.85))
        .shadow_sm()
        .hover(move |button| button.bg(hover))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(gpui::svg().path(icon).size(px(11.)).text_color(gpui::white()))
}

/// The cover a theme tile shows while it asks whether to delete the theme.
fn delete_prompt(
    index: usize,
    delete: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    cancel: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<Div> {
    let button = |id: &'static str, label: &'static str, color: gpui::Hsla| {
        div()
            .id((id, index))
            .px_2()
            .py(px(3.))
            .rounded(px(4.))
            .bg(color)
            .text_size(px(11.))
            .text_color(gpui::white())
            .cursor_pointer()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(label)
    };
    div()
        .id(("delete-theme-prompt", index))
        .absolute()
        .inset_0()
        .rounded(px(6.))
        .bg(gpui::hsla(0., 0., 0., 0.72))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(div().text_size(px(12.)).text_color(gpui::white()).child(tr("删除这个主题？")))
        .child(
            div()
                .flex()
                .gap_2()
                .child(button("confirm-delete-theme", tr("删除"), gpui::hsla(0., 0.7, 0.5, 1.)).on_click(delete))
                .child(button("cancel-delete-theme", tr("取消"), gpui::hsla(0., 0., 1., 0.2)).on_click(cancel)),
        )
}
