//! Settings → Desktop pet: show/placement switches, size, and the gallery of
//! installed and Petdex pets (adopt, rename, export, remove). The pet always
//! belongs to the default profile, so one choice applies to every tab.

use crate::i18n::text as tr;

use std::collections::HashMap;

use gpui::{
    AnyElement, Context, Div, Entity, SharedString, Subscription, Task, Window, div,
    img, prelude::*, px,
};
use gpui_component::{
    Sizable,
    input::{Input, InputEvent, InputState},
    slider::{SliderEvent, SliderScale, SliderState},
};
use serde_json::{Value, json};

use crate::{
    i18n::format_text,
    pet::{self, render_data_uri},
    session::string,
    theme::{ink, rgb},
};

use super::{
    Desktop, rpc_error,
    pet_controller::PetCall,
    settings_view::segments,
    view::control,
};

/// Thumbnails requested per page of the Petdex gallery.
const PAGE: usize = 24;
const THUMBS_IN_FLIGHT: usize = 4;

#[derive(Clone)]
pub(super) struct Entry {
    pub slug: String,
    pub name: SharedString,
    pub installed: bool,
    pub generated: bool,
    pub curated: bool,
    url: String,
    /// 小可酱, shipped with Lite and not on this gateway yet.
    pub bundled: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Filter {
    #[default]
    Installed,
    Petdex,
}

#[derive(Default)]
pub(super) struct Gallery {
    pub loading: bool,
    pub loaded: bool,
    /// The gateway has no pet API at all (a backend from before pets).
    pub unsupported: bool,
    pub enabled: bool,
    pub active: String,
    pub pets: Vec<Entry>,
    pub busy: Option<String>,
    filter: Filter,
    limit: usize,
    thumbs: HashMap<String, Option<super::media_view::MediaTexture>>,
    queue: Vec<String>,
    in_flight: usize,
    renaming: Option<(String, Entity<InputState>, Subscription)>,
    confirm_remove: Option<String>,
    scale: Option<(Entity<SliderState>, Subscription)>,
    save_job: Option<Task<()>>,
    pub collection_page: usize,
    pub tab: super::pet_settings::PetTab,
    pub brain_models: super::pet_settings::BrainModels,
}

impl Gallery {
    fn visible(&self) -> Vec<&Entry> {
        let mut pets: Vec<_> = self
            .pets
            .iter()
            .filter(|entry| match self.filter {
                Filter::Installed => entry.installed || entry.bundled,
                Filter::Petdex => !entry.url.is_empty() || !entry.installed,
            })
            .collect();
        if self.filter == Filter::Petdex {
            pets.sort_by_key(|entry| !entry.curated);
            pets.truncate(self.limit.max(PAGE));
        }
        pets
    }
}

impl Desktop {
    /// Settings page opened: load the gallery and size control.
    pub(super) fn pet_gallery_opened(&mut self, cx: &mut Context<Self>) {
        if self.pet.gallery.scale.is_none() {
            let slider = cx.new(|_| {
                SliderState::new()
                    .min(pet::MIN_SCALE)
                    .max(pet::MAX_SCALE)
                    .scale(SliderScale::Logarithmic)
                    .step(0.01)
                    .default_value(self.pet.meta.scale.clamp(pet::MIN_SCALE, pet::MAX_SCALE))
            });
            let subscription = cx.subscribe(&slider, |this, _, event, cx| {
                if let SliderEvent::Change(value) = event {
                    this.pet_resize_to(value.end(), cx);
                }
            });
            self.pet.gallery.scale = Some((slider, subscription));
        }
        self.pet_refresh_gallery(cx);
    }

    pub(super) fn pet_refresh_gallery(&mut self, cx: &mut Context<Self>) {
        if self.pet.gallery.loading {
            return;
        }
        self.pet.gallery.loading = self.pet_call("pet.gallery", json!({}), PetCall::Gallery);
        cx.notify();
    }

    pub(super) fn pet_gallery_loaded(&mut self, response: &Value, error: Option<&Value>, cx: &mut Context<Self>) {
        let gallery = &mut self.pet.gallery;
        gallery.loading = false;
        if let Some(error) = error {
            let message = rpc_error(error).to_lowercase();
            gallery.unsupported = error["code"].as_i64() == Some(-32601)
                || ["method not found", "unknown method", "no such method", "not implemented"].iter().any(|hint| message.contains(hint));
            if !gallery.unsupported {
                self.pet.error = Some(rpc_error(error).into());
            }
            cx.notify();
            return;
        }
        gallery.unsupported = false;
        gallery.loaded = true;
        // The gateway names the pet the last client picked; this device may
        // show its own.
        let mine = &self.settings.display.pet.mine;
        gallery.enabled = response["enabled"] == true || !mine.is_empty();
        gallery.active = if mine.is_empty() { string(response, "active").to_owned() } else { mine.clone() };
        gallery.pets = response["pets"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|pet| {
                let slug = pet["slug"].as_str().filter(|slug| !slug.is_empty())?.to_owned();
                let name = string(pet, "displayName");
                Some(Entry {
                    name: if name.is_empty() { slug.clone() } else { name.to_owned() }.into(),
                    slug,
                    installed: pet["installed"] == true,
                    generated: pet["generated"] == true,
                    curated: pet["curated"] == true,
                    url: string(pet, "spritesheetUrl").to_owned(),
                    bundled: false,
                })
            })
            .collect();
        // She ships with Lite: offer her wherever she isn't installed yet.
        let has_her = gallery
            .pets
            .iter()
            .any(|entry| entry.slug == crate::pet_bundle::SLUG || (entry.installed && entry.name.as_ref() == crate::pet_bundle::NAME));
        if !has_her {
            gallery.pets.insert(0, Entry {
                slug: crate::pet_bundle::SLUG.to_owned(),
                name: crate::pet_bundle::NAME.into(),
                installed: false,
                generated: false,
                curated: false,
                url: String::new(),
                bundled: true,
            });
        }
        // Thumbnails may be stale after a rename or regeneration.
        let slugs: std::collections::HashSet<_> = gallery.pets.iter().map(|pet| pet.slug.clone()).collect();
        gallery.thumbs.retain(|slug, _| slugs.contains(slug));
        self.pet_queue_thumbs(cx);
    }

    fn pet_queue_thumbs(&mut self, cx: &mut Context<Self>) {
        let wanted: Vec<String> = self
            .pet
            .gallery
            .visible()
            .into_iter()
            .map(|entry| entry.slug.clone())
            .filter(|slug| !self.pet.gallery.thumbs.contains_key(slug))
            .collect();
        for slug in wanted {
            if !self.pet.gallery.queue.contains(&slug) {
                self.pet.gallery.queue.push(slug);
            }
        }
        self.pet_pump_thumbs(cx);
    }

    fn pet_pump_thumbs(&mut self, cx: &mut Context<Self>) {
        while self.pet.gallery.in_flight < THUMBS_IN_FLIGHT && !self.pet.gallery.queue.is_empty() {
            let slug = self.pet.gallery.queue.remove(0);
            if self.pet.gallery.pets.iter().any(|entry| entry.slug == slug && entry.bundled) {
                let thumb = crate::pet_bundle::thumbnail_png()
                    .and_then(|png| crate::media::render_encoded_image(&png, 160, 172).ok());
                self.pet.gallery.thumbs.insert(slug, thumb.map(|pixels| super::media_view::MediaTexture::new(pixels, cx)));
                continue;
            }
            let url = self
                .pet
                .gallery
                .pets
                .iter()
                .find(|entry| entry.slug == slug)
                .filter(|entry| !entry.installed)
                .map(|entry| entry.url.clone())
                .unwrap_or_default();
            if self.pet_call("pet.thumb", json!({"slug": slug, "url": url}), PetCall::Thumb(slug.clone())) {
                self.pet.gallery.thumbs.insert(slug, None);
                self.pet.gallery.in_flight += 1;
            } else {
                break;
            }
        }
        cx.notify();
    }

    pub(super) fn pet_thumb_loaded(&mut self, slug: &str, response: &Value, cx: &mut Context<Self>) {
        self.pet.gallery.in_flight = self.pet.gallery.in_flight.saturating_sub(1);
        let image = response["dataUri"]
            .as_str()
            .and_then(|uri| render_data_uri(uri, 160, 172));
        self.pet.gallery.thumbs.insert(slug.to_owned(), image.map(|pixels| super::media_view::MediaTexture::new(pixels, cx)));
        self.pet_pump_thumbs(cx);
    }

    pub(super) fn pet_select(&mut self, slug: String, cx: &mut Context<Self>) {
        self.pet.gallery.busy = Some(slug.clone());
        self.pet.error = None;
        if !self.settings.display.pet.show {
            self.pet_set_shown(true, cx);
        }
        self.pet_call("pet.select", json!({"slug": slug}), PetCall::Select(slug));
        cx.notify();
    }

    fn pet_begin_rename(&mut self, slug: String, name: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name));
        input.update(cx, |input, cx| input.focus(window, cx));
        let target = slug.clone();
        let subscription = cx.subscribe(&input, move |this, input, event: &InputEvent, cx| match event {
            InputEvent::PressEnter { .. } => {
                let name = input.read(cx).value().trim().to_owned();
                this.pet.gallery.renaming = None;
                if !name.is_empty() {
                    this.pet.gallery.busy = Some(target.clone());
                    this.pet_call("pet.rename", json!({"slug": target, "name": name}), PetCall::Rename);
                }
                cx.notify();
            }
            InputEvent::Blur => {
                this.pet.gallery.renaming = None;
                cx.notify();
            }
            _ => {}
        });
        self.pet.gallery.renaming = Some((slug, input, subscription));
        cx.notify();
    }

    pub(super) fn pet_exported(
        &mut self,
        slug: &str,
        response: &Value,
        error: Option<&Value>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pet.gallery.busy = None;
        if let Some(error) = error {
            self.pet.error = Some(rpc_error(error).into());
            return;
        }
        let Some(bytes) = response["zipBase64"].as_str().and_then(|data| {
            use base64::Engine;
            base64::engine::general_purpose::STANDARD.decode(data).ok()
        }) else {
            self.pet.error = Some(tr("网关返回的宠物包无效").into());
            return;
        };
        let filename = response["filename"]
            .as_str()
            .filter(|name| !name.is_empty())
            .map_or_else(|| format!("{slug}.zip"), str::to_owned);
        let directory = dirs::download_dir().or_else(dirs::home_dir).unwrap_or_default();
        let destination = cx.prompt_for_new_path(&directory, Some(&filename));
        self.pet.gallery.save_job = Some(cx.spawn(async move |view, cx| {
            let saved = match destination.await {
                Ok(Ok(Some(path))) => std::fs::write(&path, bytes).map(|_| Some(path)).map_err(|error| error.to_string()),
                Ok(Ok(None)) => Ok(None),
                Ok(Err(error)) => Err(error.to_string()),
                Err(_) => Ok(None),
            };
            let _ = view.update(cx, |this, cx| {
                match saved {
                    Ok(Some(path)) => this.pet_say(
                        format_text!("已导出到 {}", "Exported to {}", path.display()),
                        None,
                        super::pet_controller::BubbleKind::Info,
                    ),
                    Ok(None) => {}
                    Err(error) => this.pet.error = Some(error.into()),
                }
                cx.notify();
            });
        }));
    }

    // ---------------------------------------------------------------------
    // Rendering
    // ---------------------------------------------------------------------

    pub(super) fn pet_scale_slider(&self) -> Option<Entity<SliderState>> {
        self.pet.gallery.scale.as_ref().map(|(slider, _)| slider.clone())
    }

    /// Reload the gallery, its thumbnails and the active pet.
    pub(super) fn pet_gallery_reload(&mut self, cx: &mut Context<Self>) {
        self.pet.gallery.thumbs.clear();
        self.pet_refresh_gallery(cx);
        self.pet_refresh_meta();
    }

    pub(super) fn pet_gallery_grid(&self, cx: &mut Context<Self>) -> Div {
        let gallery = &self.pet.gallery;
        let tabs = segments(
            "pet-gallery-filter",
            [(Filter::Installed, tr("已安装")), (Filter::Petdex, tr("Petdex 图鉴"))],
            gallery.filter,
            |this, filter, _, cx| {
                this.pet.gallery.filter = filter;
                this.pet.gallery.limit = PAGE;
                this.pet_queue_thumbs(cx);
            },
            cx,
        );
        let visible = gallery.visible();
        let more = gallery.filter == Filter::Petdex
            && gallery
                .pets
                .iter()
                .filter(|entry| !entry.url.is_empty() || !entry.installed)
                .count()
                > visible.len();
        let body: AnyElement = if !gallery.loaded {
            empty(if gallery.loading { tr("正在读取宠物…") } else { tr("连接网关后可以浏览宠物") })
                .into_any_element()
        } else if visible.is_empty() {
            empty(match gallery.filter {
                Filter::Installed => tr("还没有安装宠物，去图鉴挑一只，或者生成一只吧"),
                Filter::Petdex => tr("暂时无法读取 Petdex 图鉴，请检查网关的网络"),
            })
            .into_any_element()
        } else {
            div()
                .flex()
                .flex_wrap()
                .gap_3()
                .children(visible.into_iter().enumerate().map(|(index, entry)| self.pet_card(index, entry, cx)))
                .into_any_element()
        };
        div()
            .mt_4()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_size(px(13.)).text_color(ink(0x29374a)).child(tr("宠物图鉴")))
                    .child(tabs),
            )
            .child(body)
            .children(more.then(|| {
                div().flex().justify_center().child(control("pet-gallery-more", tr("加载更多")).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.pet.gallery.limit = this.pet.gallery.limit.max(PAGE) + PAGE;
                        this.pet_queue_thumbs(cx);
                    }),
                ))
            }))
    }

    fn pet_card(&self, index: usize, entry: &Entry, cx: &mut Context<Self>) -> AnyElement {
        let gallery = &self.pet.gallery;
        let active = gallery.enabled && gallery.active == entry.slug;
        let busy = gallery.busy.as_deref() == Some(entry.slug.as_str());
        let thumb: AnyElement = match gallery.thumbs.get(&entry.slug) {
            Some(Some(image)) => img(image.pixels.clone()).size(px(84.)).into_any_element(),
            _ => div()
                .size(px(84.))
                .flex()
                .items_center()
                .justify_center()
                .child(super::view::svg_symbol(crate::icons::PET, 26., 0xd3dae5))
                .into_any_element(),
        };
        let renaming = gallery
            .renaming
            .as_ref()
            .filter(|(slug, _, _)| slug == &entry.slug)
            .map(|(_, input, _)| input.clone());
        let confirming = gallery.confirm_remove.as_deref() == Some(entry.slug.as_str());
        let slug = entry.slug.clone();
        let name = entry.name.clone();
        let label: AnyElement = match renaming {
            Some(input) => Input::new(&input).small().into_any_element(),
            None => div()
                .w_full()
                .text_size(px(12.))
                .text_color(ink(0x29374a))
                .text_ellipsis()
                .overflow_hidden()
                .whitespace_nowrap()
                .child(entry.name.clone())
                .into_any_element(),
        };
        let badge = if active {
            Some((tr("使用中"), 0x2563eb))
        } else if entry.generated {
            Some((tr("AI 生成"), 0x9333ea))
        } else if entry.bundled {
            Some((tr("Lite 自带"), 0xea580c))
        } else if !entry.installed {
            Some((tr("未安装"), 0x94a3b8))
        } else {
            None
        };
        let actions = entry.installed.then(|| {
            let (rename_slug, rename_name) = (slug.clone(), name.clone());
            let (export_slug, remove_slug) = (slug.clone(), slug.clone());
            div()
                .flex()
                .gap_1()
                .justify_center()
                .child(mini("pet-rename", index, tr("改名")).on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.pet_begin_rename(rename_slug.clone(), rename_name.clone(), window, cx);
                })))
                .child(mini("pet-export", index, tr("导出")).on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.pet.gallery.busy = Some(export_slug.clone());
                    this.pet_call("pet.export", json!({"slug": export_slug}), PetCall::Export(export_slug.clone()));
                    cx.notify();
                })))
                .child(
                    mini("pet-remove", index, if confirming { tr("确认删除") } else { tr("删除") })
                        .when(confirming, |button| button.text_color(ink(0xdc2626)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if this.pet.gallery.confirm_remove.as_deref() == Some(remove_slug.as_str()) {
                                this.pet.gallery.confirm_remove = None;
                                if remove_slug == crate::pet_bundle::SLUG {
                                    this.settings.display.pet.bundle_removed = true;
                                }
                                this.pet.gallery.busy = Some(remove_slug.clone());
                                this.pet_call("pet.remove", json!({"slug": remove_slug}), PetCall::Remove);
                            } else {
                                this.pet.gallery.confirm_remove = Some(remove_slug.clone());
                            }
                            cx.notify();
                        })),
                )
        });
        let select_slug = slug.clone();
        let bundled = entry.bundled;
        div()
            .id(("pet-card", index))
            .w(px(128.))
            .p_2()
            .rounded(px(10.))
            .border_1()
            .border_color(rgb(if active { 0x7aa2f7 } else { 0xe5eaf2 }))
            .bg(rgb(if active { 0xf1f6ff } else { 0xffffff }))
            .flex()
            .flex_col()
            .items_center()
            .gap_1()
            .cursor_pointer()
            .hover(|style| style.border_color(rgb(0xa9c1ef)))
            .when(busy, |card| card.opacity(0.55))
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.pet.gallery.busy.is_none() {
                    if bundled {
                        this.pet_adopt(true, cx);
                    } else {
                        this.pet_select(select_slug.clone(), cx);
                    }
                }
            }))
            .child(thumb)
            .child(label)
            .children(badge.map(|(text, color)| {
                div()
                    .px_2()
                    .rounded_full()
                    .text_size(px(10.))
                    .text_color(ink(color))
                    .bg(rgb(0xf3f5f9))
                    .child(text)
            }))
            .children(actions)
            .into_any_element()
    }
}

fn mini(id: &'static str, index: usize, label: &'static str) -> gpui::Stateful<Div> {
    div()
        .id((id, index))
        .px_1()
        .rounded(px(4.))
        .text_size(px(10.5))
        .text_color(ink(0x64748b))
        .hover(|style| style.bg(rgb(0xeef2f7)).text_color(ink(0x334155)))
        .child(label)
}

fn empty(text: &'static str) -> Div {
    div()
        .py_6()
        .flex()
        .justify_center()
        .text_size(px(12.))
        .text_color(ink(0x8391a5))
        .child(text)
}
