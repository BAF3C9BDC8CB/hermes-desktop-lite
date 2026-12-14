//! Designing themes with the agent. The appearance page's button opens a new
//! chat running the `lite-theme-designer` skill (installed on the gateway,
//! with the seasonal presets written out as its examples); the agent builds
//! a theme folder on the gateway host and names it in a `hermes-theme`
//! fence. Lite turns each such fence into a card: it fetches the folder,
//! packs and checks it, and offers to preview it (a temporary theme the
//! settings file never records) or to install it.

use std::{collections::HashMap, path::PathBuf, sync::Arc};

use anyhow::{Context as _, Result, ensure};
use gpui::{AnyElement, App, Context, Entity, RenderImage, SharedString, Window, div, prelude::*, px};
use super::bundled_skill::{self,Outcome};

use super::{Desktop, background_view::theme_thumbnail, remote_refs::scoped_path, view::control};
use crate::{
    gateway::Gateway,
    i18n::text as tr,
    media::render_encoded_image,
    seasons::Shape,
    settings::{BackgroundPreferences, Settings, SkillSubmission},
    theme::{Appearance, Preset, ink, rgb},
    theme_package::{self, InstalledTheme, Manifest, SPRITE_LIMIT, Sprites},
};

pub(super) const SKILL: &str = "lite-theme-designer";
const TEMPLATE: &str = include_str!("../assets/theme-designer/SKILL.md");

const FENCE: &str = "hermes-theme";
const BACKGROUNDS: [&str; 4] = ["background.jpg", "background.jpeg", "background.png", "background.webp"];

#[derive(Default)]
pub(super) struct ThemeDesigner {
    /// The skill is being installed for a new design chat.
    starting: bool,
    /// Cards by message and folder.
    cards: HashMap<String, Card>,
    pub(super) preview: Option<Preview>,
}

enum Card {
    Loading,
    Ready(Arc<Draft>),
    Failed(SharedString),
    Installing(Arc<Draft>),
}

struct Draft {
    theme: InstalledTheme,
    picture: Option<Arc<RenderImage>>,
}

/// A theme being tried out, and what it stands in for.
pub(super) struct Preview {
    pub(super) id: String,
    /// The theme to go back to.
    pub(super) previous: String,
    /// The installed theme of the same id it hides.
    replaced: Option<InstalledTheme>,
    /// The background preferences of that id before the preview.
    preferences: Option<BackgroundPreferences>,
}

/// The skill with the shape names and the four seasonal presets filled in.
pub(super) fn skill_markdown() -> String {
    let shapes = Shape::names().map(|name| format!("`{name}`")).collect::<Vec<_>>().join(", ");
    let examples = [Preset::Spring, Preset::Summer, Preset::Autumn, Preset::Kawaii]
        .map(|preset| {
            let manifest = Manifest::from_preset(preset);
            format!(
                "### {} (`{}`)\n\n```json\n{}\n```",
                manifest.name,
                preset.id(),
                serde_json::to_string(&manifest).unwrap_or_default()
            )
        })
        .join("\n\n");
    TEMPLATE.replace("{{SHAPES}}", &shapes).replace("{{EXAMPLES}}", &examples)
}

// Examples depend on the bundled shape and preset catalog. Remember exact generated
// revisions locally so edits to even one example don't get overwritten on upgrade.
async fn ensure_skill(gateway:&Gateway,profile:&str,content:&str)->Result<Outcome>{
    let cache=dirs::data_local_dir().map(|dir|dir.join("HermesDesktopLite/skill-revisions").join(SKILL));
    if let Some(dir)=&cache && std::fs::create_dir_all(dir).is_ok(){
        let _=std::fs::write(dir.join(bundled_skill::digest(content)),b"");
    }
    bundled_skill::ensure_skill(gateway,profile,SKILL,content,|old|{
        cache.as_ref().is_some_and(|dir|dir.join(bundled_skill::digest(old)).is_file())
    }).await
}

/// The folders named in `text`'s `hermes-theme` fences, and the text
/// without them.
pub(super) fn theme_fences(text: &str) -> (String, Vec<String>) {
    let mut kept = String::with_capacity(text.len());
    let mut folders = Vec::new();
    let mut lines = text.split_inclusive('\n');
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        let opening = ["```", "~~~"].into_iter().find(|marker| {
            trimmed.strip_prefix(marker).is_some_and(|rest| rest.trim().eq_ignore_ascii_case(FENCE))
        });
        let Some(marker) = opening else {
            kept.push_str(line);
            continue;
        };
        let mut body = Vec::new();
        let mut closed = false;
        for inner in lines.by_ref() {
            if inner.trim() == marker {
                closed = true;
                break;
            }
            body.push(inner);
        }
        let folder = body.iter().map(|line| line.trim()).find(|line| !line.is_empty());
        match folder {
            Some(folder) if closed => folders.push(folder.trim_matches(['`', '"', '\'']).to_owned()),
            // Still streaming, or not a folder: leave it as it was written.
            _ => {
                kept.push_str(line);
                body.iter().for_each(|inner| kept.push_str(inner));
            }
        }
    }
    (kept, folders)
}

/// Reads the theme folder from the gateway host.
async fn fetch(gateway: &Gateway, folder: &str, session: &str, profile: &str) -> Result<(Manifest, Option<Vec<u8>>, Sprites)> {
    let read = |name: String| async move {
        let url = gateway.image_data_url(&format!("{folder}/{name}"), session, profile).await?;
        crate::pet::data_uri_bytes(&url).with_context(|| format!("{name}: unreadable"))
    };
    let manifest = read("theme.json".to_owned()).await.context(tr("读不到 theme.json"))?;
    let text = String::from_utf8(manifest).context("theme.json: not UTF-8 text")?;
    let manifest: Manifest = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|error| anyhow::anyhow!("theme.json: {error}"))?;
    let mut background = None;
    if manifest.background.is_some() {
        for name in BACKGROUNDS {
            if let Ok(bytes) = read(name.to_owned()).await {
                background = Some(bytes);
                break;
            }
        }
        ensure!(background.is_some(), "theme.json has \"background\" but the folder has no background.jpg / .png / .webp");
    }
    let mut sprites = Vec::new();
    for name in manifest.sprite_names() {
        let bytes = read(name.clone()).await.with_context(|| format!("{name} is missing"))?;
        ensure!(bytes.len() <= SPRITE_LIMIT, "{name} is larger than 2 MB");
        sprites.push((name, bytes));
    }
    Ok((manifest, background, sprites))
}

/// Removes the packages staged for cards in an earlier run.
pub(super) fn clear_drafts() {
    if let Ok(folder) = Settings::config_dir() {
        let _ = std::fs::remove_dir_all(folder.join("themes").join(".drafts"));
    }
}

/// Packs the fetched folder into a staged package and opens it.
fn stage(manifest: &Manifest, background: Option<&[u8]>, sprites: &Sprites) -> Result<Draft> {
    let folder = Settings::config_dir()?.join("themes").join(".drafts");
    std::fs::create_dir_all(&folder)?;
    let path: PathBuf = folder.join(format!("{}-{}.hermes-theme", manifest.id, uuid::Uuid::new_v4().simple()));
    theme_package::export(&path, manifest, background, sprites)?;
    let theme = InstalledTheme::open(&path)?;
    let picture = background.map(|bytes| render_encoded_image(bytes, 384, 216)).transpose()?;
    Ok(Draft { theme, picture })
}

impl Desktop {
    /// Opens a new chat in which the agent designs a theme with the user.
    pub(super) fn design_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(gateway) = self.gateway.clone() else {
            self.banner = Some(tr("请先连接网关").into());
            cx.notify();
            return;
        };
        if self.theme_designer.starting {
            return;
        }
        self.close_settings(window, cx);
        self.new_chat_tab(window, cx);
        let tab = self.workspace().and_then(|workspace| workspace.active_tab.clone());
        let profile = self.active_profile().to_owned();
        let content = skill_markdown();
        self.theme_designer.starting = true;
        let job = self.runtime.spawn(async move { ensure_skill(&gateway, &profile, &content).await });
        cx.spawn_in(window, async move |view, cx| {
            let outcome = job.await.unwrap_or_else(|error| Err(error.into()));
            let _ = view.update_in(cx, |desktop, window, cx| {
                desktop.theme_designer.starting = false;
                // The design still starts with the skill sent inline; the
                // banner says why it is not installed.
                let installed = match outcome {
                    Ok(Outcome::Disabled) => {
                        desktop.banner = Some(tr("主题设计技能已禁用").into());
                        cx.notify();
                        return;
                    }
                    Ok(Outcome::Unavailable) => false,
                    Ok(Outcome::Customized | Outcome::Preserved | Outcome::Ready) => true,
                    Err(error) => {
                        desktop.banner = Some(format!("{}: {error:#}", tr("主题设计技能安装失败")).into());
                        false
                    }
                };
                if desktop.workspace().and_then(|workspace| workspace.active_tab.clone()) != tab {
                    return;
                }
                let ask = crate::i18n::format_text!(
                    "我想做一个新的 Lite 主题，请先加载 {SKILL} 技能，按它的说明来。",
                    "I'd like to make a new Lite theme. Please load the {SKILL} skill first and follow it."
                );
                // An installed skill is loaded by the agent, which keeps the
                // opening message short; otherwise it travels inline, and the
                // ask must not send the agent looking for a skill it lacks.
                let skill = (!installed).then(|| {
                    let inline = crate::i18n::format_text!(
                        "我想做一个新的 Lite 主题，按上面的 {SKILL} 说明来（它没有安装成技能，说明已经全部在这里）。",
                        "I'd like to make a new Lite theme. Follow the {SKILL} instructions above (they are not installed as a skill; everything is here)."
                    );
                    SkillSubmission {
                        name: SKILL.to_owned(),
                        argument: ask.clone(),
                        prompt: Some(format!("{}\n\n{inline}", skill_markdown())),
                    }
                });
                desktop.send_text(ask, Vec::new(), skill, None, window, cx);
            });
        })
        .detach();
    }

    fn load_theme_card(&mut self, key: String, folder: String, cx: &mut Context<Self>) {
        if self.theme_designer.cards.contains_key(&key) {
            return;
        }
        let Some(gateway) = self.gateway.clone() else {
            return;
        };
        let session = self.selected.as_ref().and_then(|id| self.sessions.get(id));
        let (runtime, profile, cwd) = session.map_or_else(Default::default, |session| {
            (session.runtime.clone(), session.profile.clone(), session.cwd.clone())
        });
        let folder = scoped_path(&cwd, &folder).trim_end_matches(['/', '\\']).to_owned();
        let folder = folder.strip_suffix("theme.json").map_or(folder.clone(), |parent| parent.trim_end_matches(['/', '\\']).to_owned());
        self.theme_designer.cards.insert(key.clone(), Card::Loading);
        let fetched = self.runtime.spawn(async move { fetch(&gateway, &folder, &runtime, &profile).await });
        let pool = self.runtime.clone();
        cx.spawn(async move |view, cx| {
            let result = async {
                let (manifest, background, sprites) = fetched.await??;
                pool.spawn_blocking(move || stage(&manifest, background.as_deref(), &sprites)).await?
            }
            .await;
            let _ = view.update(cx, |desktop, cx| {
                let card = match result {
                    Ok(draft) => {
                        if let Some(picture) = &draft.picture {
                            desktop.background_view.package_pictures.insert(draft.theme.path.clone(), picture.clone());
                        }
                        Card::Ready(Arc::new(draft))
                    }
                    Err(error) => Card::Failed(format!("{error:#}").into()),
                };
                desktop.theme_designer.cards.insert(key, card);
                cx.notify();
            });
        })
        .detach();
    }

    fn retry_theme_card(&mut self, key: &str, folder: String, cx: &mut Context<Self>) {
        self.theme_designer.cards.remove(key);
        self.load_theme_card(key.to_owned(), folder, cx);
    }

    fn ready_draft(&self, key: &str) -> Option<Arc<Draft>> {
        match self.theme_designer.cards.get(key) {
            Some(Card::Ready(draft)) => Some(draft.clone()),
            _ => None,
        }
    }

    /// Tries the card's theme on without recording it.
    fn preview_theme_card(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = self.ready_draft(key) else {
            return;
        };
        let previous = match self.discard_theme_preview() {
            Some(previous) => previous,
            None => self.settings.display.theme.clone(),
        };
        let theme = draft.theme.clone();
        let id = theme.manifest.id.clone();
        let installed = &mut self.background_view.installed;
        let replaced = installed
            .iter()
            .position(|entry| entry.manifest.id == id)
            .map(|index| installed.remove(index));
        installed.push(theme.clone());
        let preferences = self
            .settings
            .display
            .theme_backgrounds
            .insert(id.clone(), theme.manifest.preferences());
        self.theme_designer.preview = Some(Preview { id: id.clone(), previous, replaced, preferences });
        self.show_theme(&id, window, cx);
    }

    /// Ends the preview and goes back to the theme before it.
    fn end_theme_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(previous) = self.discard_theme_preview() {
            self.show_theme(&previous, window, cx);
        }
    }

    /// Puts back what the preview stood in for; returns the theme to go back
    /// to. The caller selects a theme next.
    pub(super) fn discard_theme_preview(&mut self) -> Option<String> {
        let preview = self.theme_designer.preview.take()?;
        let installed = &mut self.background_view.installed;
        installed.retain(|entry| entry.manifest.id != preview.id);
        let backgrounds = &mut self.settings.display.theme_backgrounds;
        match preview.preferences {
            Some(preferences) => {
                backgrounds.insert(preview.id.clone(), preferences);
            }
            None => {
                backgrounds.remove(&preview.id);
            }
        }
        if let Some(entry) = preview.replaced {
            installed.push(entry);
            installed.sort_by(|a, b| (&a.manifest.name, &a.manifest.id).cmp(&(&b.manifest.name, &b.manifest.id)));
        }
        Some(preview.previous)
    }

    /// Selects `id` even when it is the current theme, so a new version of
    /// it takes effect.
    fn show_theme(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.display.theme.clear();
        self.select_theme(id, window, cx);
    }

    fn install_theme_card(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = self.ready_draft(key) else {
            return;
        };
        self.theme_designer.cards.insert(key.to_owned(), Card::Installing(draft.clone()));
        let staged = draft.theme.path.clone();
        let job = self.runtime.spawn_blocking(move || InstalledTheme::install(&staged, true));
        let key = key.to_owned();
        cx.spawn_in(window, async move |view, cx| {
            let result = job.await.map_err(anyhow::Error::from).and_then(|result| result);
            let _ = view.update_in(cx, |desktop, window, cx| {
                match result {
                    Ok(theme) => {
                        if let Some(picture) = &draft.picture {
                            desktop.background_view.package_pictures.insert(theme.path.clone(), picture.clone());
                        }
                        desktop.theme_designer.cards.insert(key, Card::Ready(draft));
                        let id = theme.manifest.id.clone();
                        // The installed copy replaces both the preview and any older version.
                        desktop.discard_theme_preview();
                        let installed = &mut desktop.background_view.installed;
                        installed.retain(|entry| entry.manifest.id != id);
                        installed.push(theme.clone());
                        installed.sort_by(|a, b| (&a.manifest.name, &a.manifest.id).cmp(&(&b.manifest.name, &b.manifest.id)));
                        desktop.settings.display.theme_backgrounds.insert(id.clone(), theme.manifest.preferences());
                        desktop.show_theme(&id, window, cx);
                    }
                    Err(error) => {
                        desktop.theme_designer.cards.insert(key, Card::Failed(format!("{error:#}").into()));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks the agent to fix what Lite could not read.
    fn report_theme_error(&mut self, error: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        let text = crate::i18n::format_text!(
            "Lite 读取主题时出错：{error}\n请修复主题文件，然后重新给出 hermes-theme 代码块。",
            "Lite could not load the theme: {error}\nPlease fix the theme files and give the hermes-theme block again."
        );
        self.send_text(text, Vec::new(), None, None, window, cx);
    }
}

/// The card standing in for a `hermes-theme` fence in a reply.
pub(super) fn theme_card(message: &str, index: usize, folder: String, desktop: &Entity<Desktop>, app: &mut App) -> AnyElement {
    let key = format!("{message}\u{1f}{folder}");
    if !desktop.read(app).theme_designer.cards.contains_key(&key) {
        let owner = desktop.downgrade();
        let (key, folder) = (key.clone(), folder.clone());
        app.defer(move |cx| {
            let _ = owner.update(cx, |desktop, cx| desktop.load_theme_card(key, folder, cx));
        });
    }
    let state = desktop.read(app);
    let card = state.theme_designer.cards.get(&key);
    let previewing = state.theme_designer.preview.as_ref().map(|preview| preview.id.clone());
    let frame = div()
        .id(("theme-card", index))
        .w_full()
        .max_w(px(520.))
        .h(px(104.))
        .flex()
        .items_center()
        .gap_3()
        .p(px(10.))
        .rounded(px(10.))
        .border_1()
        .border_color(rgb(0xe4e7ed))
        .bg(rgb(0xffffff).alpha(0.78));
    let owner = desktop.downgrade();
    let draft = match card {
        None | Some(Card::Loading) => {
            return frame.child(div().text_size(px(13.)).text_color(ink(crate::style::MUTED)).child(tr("正在读取主题…"))).into_any_element();
        }
        Some(Card::Failed(error)) => {
            let error = error.clone();
            let (retry_owner, retry_key, retry_folder) = (owner.clone(), key.clone(), folder.clone());
            let report = error.clone();
            return frame
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().text_size(px(13.)).text_color(ink(crate::style::INK)).child(tr("主题读取失败")))
                        .child(
                            div()
                                .text_size(px(12.))
                                .line_height(px(17.))
                                .max_h(px(52.))
                                .overflow_hidden()
                                .text_color(rgb(0xc2410c))
                                .child(error),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(control(("theme-card-fix", index), tr("让 AI 修复")).on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            let report = report.clone();
                            let _ = owner.update(cx, |desktop, cx| desktop.report_theme_error(report, window, cx));
                        }))
                        .child(control(("theme-card-retry", index), tr("重新读取")).on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            let (key, folder) = (retry_key.clone(), retry_folder.clone());
                            let _ = retry_owner.update(cx, |desktop, cx| desktop.retry_theme_card(&key, folder, cx));
                        })),
                )
                .into_any_element();
        }
        Some(Card::Ready(draft)) | Some(Card::Installing(draft)) => draft.clone(),
    };
    let installing = matches!(card, Some(Card::Installing(_)));
    let manifest = &draft.theme.manifest;
    let id = manifest.id.clone();
    let shown = previewing.as_deref() == Some(id.as_str());
    let update = state.background_view.installed.iter().any(|entry| entry.manifest.id == id && !shown)
        || shown && state.theme_designer.preview.as_ref().is_some_and(|preview| preview.replaced.is_some());
    let picture = draft.picture.clone().map(|picture| (picture, f32::from(manifest.preferences().image_opacity()) / 100.));
    let mut details = vec![if manifest.appearance == Appearance::Dark { tr("深色") } else { tr("浅色") }.to_owned()];
    if let Some(scene) = &manifest.scene {
        details.push(crate::i18n::format_text!("{} 种飘落物", "{} kinds of motes", scene.particles.len()));
    } else if manifest.effect.is_some() {
        details.push(tr("内置动态效果").to_owned());
    }
    if manifest.background.is_some() {
        details.push(tr("带背景图").to_owned());
    }
    let (preview_owner, preview_key) = (owner.clone(), key.clone());
    let install_owner = owner.clone();
    let install_key = key.clone();
    frame
        .child(div().w(px(150.)).flex_none().child(theme_thumbnail(manifest.colors, picture)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().text_size(px(14.)).text_color(ink(crate::style::INK)).truncate().child(manifest.name.clone()))
                .child(div().text_size(px(12.)).text_color(ink(crate::style::MUTED)).truncate().child(details.join(" · ")))
                .child(
                    div()
                        .mt_1()
                        .flex()
                        .gap_1()
                        .child(
                            control(("theme-card-preview", index), if shown { tr("结束预览") } else { tr("预览") }).on_click(
                                move |_, window, cx| {
                                    cx.stop_propagation();
                                    let key = preview_key.clone();
                                    let _ = preview_owner.update(cx, |desktop, cx| {
                                        if shown {
                                            desktop.end_theme_preview(window, cx);
                                        } else {
                                            desktop.preview_theme_card(&key, window, cx);
                                        }
                                    });
                                },
                            ),
                        )
                        .child(
                            control(
                                ("theme-card-install", index),
                                if installing {
                                    tr("正在安装…")
                                } else if update {
                                    tr("更新并应用")
                                } else {
                                    tr("安装并应用")
                                },
                            )
                            .text_color(ink(crate::style::INK))
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                let key = install_key.clone();
                                let _ = install_owner.update(cx, |desktop, cx| desktop.install_theme_card(&key, window, cx));
                            }),
                        ),
                ),
        )
        .into_any_element()
}
