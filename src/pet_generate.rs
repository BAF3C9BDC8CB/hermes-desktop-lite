//! "Generate a new pet": describe it (or give a reference picture), pick
//! one of the drafted looks, then hatch it into a full animated sheet while
//! a pixel egg wobbles. The gateway does the image work (`pet.generate`,
//! `pet.hatch`) and streams progress; the hatched pet is installed but only
//! adopted when the user says so.

use crate::i18n::text as tr;

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use base64::Engine;
use gpui::{
    AnyElement, Context, Div, Entity, ObjectFit, PathPromptOptions, SharedString, Stateful, Task,
    Window, div, img, prelude::*, px,
};
use gpui_component::input::InputState;
use serde_json::{Value, json};

use crate::{
    i18n::format_text,
    pet::{PetArt, PetState, SheetLayout, SheetPayload, render_data_uri},
    pet_egg::{CRACK_FRAMES, EggFrames},
    session::string,
    theme::{ink, rgb, rgba},
};

use super::{
    Desktop, rpc_error,
    pet_controller::{Beat, BubbleKind, PetCall},
    view::{control, icon_button, primary},
};

const STYLES: [(&str, &str); 7] = [
    ("auto", "像素风"),
    ("plush", "毛绒玩具"),
    ("clay", "黏土"),
    ("sticker", "贴纸"),
    ("flat-vector", "扁平插画"),
    ("3d-toy", "3D 玩具"),
    ("painterly", "手绘"),
];
const MAX_REFERENCE_BYTES: u64 = 8 * 1024 * 1024;
const EGG_TICK: Duration = Duration::from_millis(140);
const PREVIEW_STATES: [PetState; 7] = PetState::ALL;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Stage {
    #[default]
    Compose,
    Drafting,
    Pick,
    Hatching,
    Done,
}

struct Reference {
    data_uri: String,
    preview: super::media_view::MediaTexture,
    name: SharedString,
}

struct Hatched {
    slug: String,
    name: SharedString,
    art: Option<Arc<PetArt>>,
    layout: SheetLayout,
    warnings: usize,
}

#[derive(Default)]
enum ServiceStatus {
    #[default]
    Checking,
    Available,
    Unavailable,
    Failed(SharedString),
}

#[derive(Default)]
pub(super) struct Generate {
    pub open: bool,
    stage: Stage,
    run: u64,
    prompt: Option<Entity<InputState>>,
    name: Option<Entity<InputState>>,
    reference: Option<Reference>,
    count: u32,
    style: &'static str,
    providers: Vec<(String, SharedString, bool)>,
    provider: Option<String>,
    service: ServiceStatus,
    checked_at: Option<Instant>,
    token: Option<String>,
    cancel_token: Option<String>,
    expected: u32,
    drafts: Vec<(u32, super::media_view::MediaTexture)>,
    picked: Option<u32>,
    progress: Option<(u32, u32)>,
    step: SharedString,
    hatched: Option<Hatched>,
    error: Option<SharedString>,
    egg: Option<EggFrames>,
    tick: u64,
    done_at: Option<Instant>,
    clock: Option<Task<()>>,
    jobs: Vec<Task<()>>,
}

impl Generate {
    pub fn busy(&self) -> bool {
        matches!(self.stage, Stage::Drafting | Stage::Hatching)
    }

    pub fn connection_lost(&mut self) {
        if self.busy() {
            self.error = Some(tr("连接已断开，生成被中断").into());
            self.stage = if self.drafts.is_empty() {
                Stage::Compose
            } else {
                Stage::Pick
            };
            self.progress = None;
        }
        self.service = ServiceStatus::Checking;
        self.checked_at = None;
    }
}

fn row_label(row: &str) -> &'static str {
    match row {
        "idle" => tr("发呆"),
        "running-right" => tr("向右跑"),
        "running-left" => tr("向左跑"),
        "waving" | "wave" => tr("挥手"),
        "jumping" | "jump" => tr("跳跃"),
        "failed" => tr("沮丧"),
        "waiting" => tr("等待"),
        "running" | "run" => tr("奔跑"),
        "review" => tr("思考"),
        "compose" => tr("拼合精灵图"),
        "save" => tr("安装到宠物库"),
        _ => tr("动作"),
    }
}

fn state_label(state: PetState) -> &'static str {
    match state {
        PetState::Idle => tr("发呆"),
        PetState::Wave => tr("完成时挥手"),
        PetState::Run => tr("干活时奔跑"),
        PetState::Review => tr("思考时琢磨"),
        PetState::Waiting => tr("等你确认"),
        PetState::Jump => tr("全部完成时跳起来"),
        PetState::Failed => tr("出错时沮丧"),
    }
}

impl Desktop {
    pub(super) fn pet_open_generator(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let generate = &mut self.pet.generate;
        generate.open = true;
        if generate.count == 0 {
            generate.count = 4;
            generate.style = "auto";
        }
        if generate.prompt.is_none() {
            generate.prompt = Some(cx.new(|cx| {
                InputState::new(window, cx).placeholder(tr("描述你想要的宠物，比如：戴小耳机的胖橘猫"))
            }));
        }
        if generate.name.is_none() {
            generate.name = Some(cx.new(|cx| InputState::new(window, cx).placeholder(tr("给它起个名字"))));
        }
        if generate.egg.is_none() {
            generate.egg = Some(EggFrames::new(4));
        }
        if self.pet.generate.stage == Stage::Compose
            && let Some(prompt) = &self.pet.generate.prompt
        {
            prompt.update(cx, |input, cx| input.focus(window, cx));
        }
        if self.pet.generate.stage == Stage::Compose {
            self.pet_check_generator(cx);
        }
        self.close_settings(window, cx);
        self.pet_generator_clock(cx);
        cx.notify();
    }

    pub(super) fn pet_generator_seed(
        &mut self,
        concept: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let concept = concept.trim();
        if concept.is_empty() {
            return;
        }
        if let Some(prompt) = &self.pet.generate.prompt {
            let concept = concept.to_owned();
            prompt.update(cx, |input, cx| input.set_value(concept, window, cx));
        }
    }

    fn pet_close_generator(&mut self, cx: &mut Context<Self>) {
        self.pet.generate.open = false;
        if self.pet.generate.stage == Stage::Done {
            self.pet_reset_generator(cx);
        }
        cx.notify();
    }

    fn pet_reset_generator(&mut self, cx: &mut Context<Self>) {
        let generate = &mut self.pet.generate;
        generate.stage = Stage::Compose;
        generate.drafts.clear();
        generate.picked = None;
        generate.token = None;
        generate.cancel_token = None;
        generate.hatched = None;
        generate.progress = None;
        generate.error = None;
        generate.done_at = None;
        if let Some(name) = generate.name.clone() {
            self.window_handle
                .update(cx, |_, window, cx| name.update(cx, |input, cx| input.set_value("", window, cx)))
                .ok();
        }
    }

    /// Egg wobble and reveal preview tick while the dialog is open.
    fn pet_generator_clock(&mut self, cx: &mut Context<Self>) {
        if self.pet.generate.clock.is_some() {
            return;
        }
        self.pet.generate.clock = Some(cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor().timer(EGG_TICK).await;
                let alive = view.update(cx, |this, cx| {
                    let generate = &mut this.pet.generate;
                    if !generate.open {
                        generate.clock = None;
                        return false;
                    }
                    generate.tick = generate.tick.wrapping_add(1);
                    if generate.stage != Stage::Compose && generate.stage != Stage::Pick {
                        cx.notify();
                    }
                    if generate.stage == Stage::Compose
                        && !matches!(generate.service, ServiceStatus::Available)
                        && generate.checked_at.is_none_or(|at| at.elapsed() >= Duration::from_secs(10))
                        && this.out.is_some()
                    {
                        this.pet_check_generator(cx);
                    }
                    true
                });
                if !matches!(alive, Ok(true)) {
                    break;
                }
            }
        }));
    }

    fn pet_check_generator(&mut self, cx: &mut Context<Self>) {
        if self.pending.values().any(|call| matches!(call, super::Call::Pet(PetCall::GenerateStatus))) {
            return;
        }
        self.pet.generate.checked_at = Some(Instant::now());
        self.pet.generate.service = if self.pet_call("pet.generate.status", json!({}), PetCall::GenerateStatus) {
            ServiceStatus::Checking
        } else {
            ServiceStatus::Failed(tr("网关未连接").into())
        };
        cx.notify();
    }

    pub(super) fn pet_status_lost(&mut self) {
        self.pet.generate.service = ServiceStatus::Failed(tr("网关没有及时响应，请稍后重试").into());
    }

    pub(super) fn pet_generate_status(&mut self, response: &Value, error: Option<&Value>, cx: &mut Context<Self>) {
        let generate = &mut self.pet.generate;
        generate.checked_at = Some(Instant::now());
        generate.service = match (error, response["available"].as_bool()) {
            (Some(err), _) => ServiceStatus::Failed(rpc_error(err).into()),
            (None, Some(true)) => ServiceStatus::Available,
            (None, Some(false)) => ServiceStatus::Unavailable,
            (None, None) => ServiceStatus::Failed(tr("网关返回的服务状态无效").into()),
        };
        cx.notify();
        generate.providers = response["providers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|provider| {
                Some((
                    provider["name"].as_str()?.to_owned(),
                    string(provider, "label").to_owned().into(),
                    provider["default"] == true,
                ))
            })
            .collect();
        if !generate.providers.iter().any(|(name, _, _)| Some(name) == generate.provider.as_ref()) {
            generate.provider = generate
                .providers
                .iter()
                .find(|(_, _, default)| *default)
                .map(|(name, _, _)| name.clone());
        }
    }

    fn pet_pick_reference(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("选择参考图").into()),
        });
        let job = cx.spawn(async move |view, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    let size = std::fs::metadata(&path)?.len();
                    anyhow::ensure!(size <= MAX_REFERENCE_BYTES, tr("参考图不能超过 8 MB"));
                    let bytes = std::fs::read(&path)?;
                    let format = image::guess_format(&bytes)?;
                    let mime = format.to_mime_type();
                    let preview = crate::media::render_encoded_image(&bytes, 240, 240)?;
                    let data_uri = format!(
                        "data:{mime};base64,{}",
                        base64::engine::general_purpose::STANDARD.encode(&bytes)
                    );
                    let name = path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    Ok::<_, anyhow::Error>((data_uri, preview, name))
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                match loaded {
                    Ok((data_uri, preview, name)) => {
                        this.pet.generate.reference = Some(Reference {
                            data_uri, preview: super::media_view::MediaTexture::new(preview, cx), name: name.into(),
                        });
                        this.pet.generate.error = None;
                    }
                    Err(error) => this.pet.generate.error = Some(error.to_string().into()),
                }
                cx.notify();
            });
        });
        self.pet.generate.jobs.push(job);
    }

    fn pet_start_drafts(&mut self, cx: &mut Context<Self>) {
        let prompt = self
            .pet
            .generate
            .prompt
            .as_ref()
            .map(|input| input.read(cx).value().trim().to_owned())
            .unwrap_or_default();
        let generate = &mut self.pet.generate;
        if prompt.is_empty() && generate.reference.is_none() {
            generate.error = Some(tr("先描述一下你想要的宠物，或者上传一张参考图").into());
            cx.notify();
            return;
        }
        generate.run += 1;
        let run = generate.run;
        let mut params = json!({
            "prompt": prompt,
            "count": generate.count,
            "style": generate.style,
        });
        if let Some(reference) = &generate.reference {
            params["referenceImage"] = json!(reference.data_uri);
        }
        if let Some(provider) = &generate.provider {
            params["provider"] = json!(provider);
        }
        generate.stage = Stage::Drafting;
        generate.expected = generate.count;
        generate.drafts.clear();
        generate.picked = None;
        generate.token = None;
        generate.error = None;
        generate.progress = None;
        if !self.pet_call("pet.generate", params, PetCall::Generate(run)) {
            self.pet_generation_failed(run, tr("还没有连接网关").into());
        }
        self.pet_generator_clock(cx);
        cx.notify();
    }

    pub(super) fn pet_draft_progress(&mut self, payload: &Value, cx: &mut Context<Self>) {
        let generate = &mut self.pet.generate;
        if generate.stage != Stage::Drafting {
            return;
        }
        let token = string(payload, "token");
        match &generate.token {
            Some(current) if !token.is_empty() && current != token => return,
            None if !token.is_empty() => generate.token = Some(token.to_owned()),
            _ => {}
        }
        if let Some(count) = payload["count"].as_u64() {
            generate.expected = count as u32;
        }
        let (Some(index), Some(uri)) = (payload["index"].as_u64(), payload["dataUri"].as_str()) else {
            return;
        };
        self.pet_add_draft(index as u32, uri.to_owned(), cx);
    }

    fn pet_add_draft(&mut self, index: u32, uri: String, cx: &mut Context<Self>) {
        if self.pet.generate.drafts.iter().any(|(existing, _)| *existing == index) {
            return;
        }
        let run = self.pet.generate.run;
        let decode = cx
            .background_executor()
            .spawn(async move { render_data_uri(&uri, 360, 360) });
        let job = cx.spawn(async move |view, cx| {
            let image = decode.await;
            let _ = view.update(cx, |this, cx| {
                let generate = &mut this.pet.generate;
                if generate.run != run {
                    return;
                }
                if let Some(image) = image
                    && !generate.drafts.iter().any(|(existing, _)| *existing == index)
                {
                    generate.drafts.push((index, super::media_view::MediaTexture::new(image, cx)));
                    generate.drafts.sort_by_key(|(index, _)| *index);
                    if generate.picked.is_none() {
                        generate.picked = Some(index);
                    }
                }
                cx.notify();
            });
        });
        self.pet.generate.jobs.retain(|job| !job.is_ready());
        self.pet.generate.jobs.push(job);
    }

    pub(super) fn pet_drafts_ready(&mut self, run: u64, response: &Value, error: Option<&Value>, cx: &mut Context<Self>) {
        if run != self.pet.generate.run || self.pet.generate.stage != Stage::Drafting {
            return;
        }
        if let Some(error) = error {
            let error = rpc_error(error);
            self.pet_offer_backend_fix(&error, cx);
            self.pet_generation_failed(run, error.into());
            return;
        }
        let generate = &mut self.pet.generate;
        generate.token = Some(string(response, "token").to_owned());
        generate.stage = Stage::Pick;
        let drafts: Vec<(u32, String)> = response["drafts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|draft| Some((draft["index"].as_u64()? as u32, draft["dataUri"].as_str()?.to_owned())))
            .collect();
        for (index, uri) in drafts {
            self.pet_add_draft(index, uri, cx);
        }
        self.pet_beat(Beat::Completed);
        self.pet_say(tr("候选外观画好啦，挑一只吧").to_owned(), None, BubbleKind::Info);
    }

    pub(super) fn pet_generation_failed(&mut self, run: u64, error: SharedString) {
        let generate = &mut self.pet.generate;
        if run != generate.run {
            return;
        }
        generate.error = Some(error);
        generate.progress = None;
        generate.stage = match generate.stage {
            Stage::Hatching => Stage::Pick,
            Stage::Drafting if !generate.drafts.is_empty() => Stage::Pick,
            Stage::Drafting => Stage::Compose,
            stage => stage,
        };
    }

    fn pet_start_hatch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self
            .pet
            .generate
            .name
            .as_ref()
            .map(|input| input.read(cx).value().trim().to_owned())
            .unwrap_or_default();
        let prompt = self
            .pet
            .generate
            .prompt
            .as_ref()
            .map(|input| input.read(cx).value().trim().to_owned())
            .unwrap_or_default();
        let generate = &mut self.pet.generate;
        let (Some(token), Some(index)) = (generate.token.clone(), generate.picked) else {
            return;
        };
        if name.is_empty() {
            generate.error = Some(tr("给它起个名字吧").into());
            if let Some(input) = generate.name.clone() {
                input.update(cx, |input, cx| input.focus(window, cx));
            }
            cx.notify();
            return;
        }
        generate.run += 1;
        let run = generate.run;
        let cancel = uuid::Uuid::new_v4().simple().to_string();
        generate.cancel_token = Some(cancel.clone());
        generate.stage = Stage::Hatching;
        generate.error = None;
        generate.progress = Some((0, 9));
        generate.step = tr("正在准备孵化…").into();
        let mut params = json!({
            "token": token,
            "index": index,
            "name": name,
            "cancelToken": cancel,
            "prompt": prompt,
            "style": generate.style,
        });
        if let Some(provider) = &generate.provider {
            params["provider"] = json!(provider);
        }
        if !self.pet_call("pet.hatch", params, PetCall::Hatch(run)) {
            self.pet_generation_failed(run, tr("还没有连接网关").into());
        }
        cx.notify();
    }

    pub(super) fn pet_hatch_progress(&mut self, payload: &Value, cx: &mut Context<Self>) {
        let generate = &mut self.pet.generate;
        if generate.stage != Stage::Hatching {
            return;
        }
        let event = string(payload, "event");
        if event == "row" {
            let done = string(payload, "done").parse().unwrap_or(0);
            let total = string(payload, "total").parse().unwrap_or(9);
            generate.progress = Some((done, total));
            generate.step = format_text!(
                "画好了「{}」（{done}/{total}）",
                "Drew \u{201c}{}\u{201d} ({done}/{total})",
                row_label(string(payload, "state"))
            )
            .into();
        } else if !event.is_empty() {
            generate.step = row_label(event).into();
        }
        cx.notify();
    }

    pub(super) fn pet_hatched(
        &mut self,
        run: u64,
        response: &Value,
        error: Option<&Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if run != self.pet.generate.run {
            return;
        }
        if let Some(error) = error {
            let error = rpc_error(error);
            self.pet_offer_backend_fix(&error, cx);
            self.pet_generation_failed(run, error.into());
            return;
        }
        let payload = SheetPayload::parse(&response["pet"]);
        let generate = &mut self.pet.generate;
        generate.stage = Stage::Done;
        generate.progress = None;
        generate.done_at = Some(Instant::now());
        let name: SharedString = string(response, "displayName").to_owned().into();
        generate.hatched = Some(Hatched {
            slug: string(response, "slug").to_owned(),
            name: name.clone(),
            art: None,
            layout: payload.layout.clone(),
            warnings: response["warnings"].as_array().map_or(0, Vec::len),
        });
        if let Some(bytes) = payload.bytes {
            let layout = payload.layout;
            let scale = 0.62 * window.scale_factor();
            let decode = cx
                .background_executor()
                .spawn(async move { PetArt::decode(&bytes, &layout, scale) });
            let job = cx.spawn(async move |view, cx| {
                let art = decode.await.ok();
                let _ = view.update(cx, |this, cx| {
                    if this.pet.generate.run == run
                        && let Some(hatched) = this.pet.generate.hatched.as_mut() {
                        hatched.art = art.map(|art| { art.publish(cx); Arc::new(art) });
                    }
                    cx.notify();
                });
            });
            self.pet.generate.jobs.push(job);
        }
        self.pet_beat(Beat::Celebrate);
        self.pet_say(
            format_text!("{name} 孵出来啦！", "{name} has hatched!"),
            None,
            BubbleKind::Done,
        );
        self.pet_refresh_gallery(cx);
        if !self.pet.generate.open {
            // Hatched while the dialog was closed: reopen to show it off.
            self.pet_open_generator(window, cx);
        }
    }

    fn pet_cancel_generation(&mut self, cx: &mut Context<Self>) {
        let generate = &mut self.pet.generate;
        let token = match generate.stage {
            Stage::Drafting => generate.token.clone(),
            Stage::Hatching => generate.cancel_token.clone(),
            _ => None,
        };
        if let Some(token) = token {
            self.pet_call("pet.cancel", json!({"token": token}), PetCall::Cancel);
        }
        // Ignore whatever the cancelled request eventually returns.
        self.pet.generate.run += 1;
        let generate = &mut self.pet.generate;
        generate.progress = None;
        generate.stage = if generate.stage == Stage::Hatching || !generate.drafts.is_empty() {
            Stage::Pick
        } else {
            Stage::Compose
        };
        if generate.stage == Stage::Pick && generate.token.is_none() {
            generate.stage = Stage::Compose;
        }
        cx.notify();
    }

    fn pet_finish_hatched(&mut self, adopt: Option<bool>, cx: &mut Context<Self>) {
        let Some(hatched) = self.pet.generate.hatched.as_ref() else { return };
        let slug = hatched.slug.clone();
        match adopt {
            Some(true) => {
                self.pet.gallery.busy = Some(slug.clone());
                if !self.settings.display.pet.show {
                    self.pet_set_shown(true, cx);
                }
                self.pet_call("pet.select", json!({"slug": slug}), PetCall::Select(slug));
            }
            Some(false) => {
                self.pet_call("pet.remove", json!({"slug": slug}), PetCall::Remove);
            }
            None => {}
        }
        self.pet_reset_generator(cx);
        self.pet.generate.open = false;
        cx.notify();
    }

    // ---------------------------------------------------------------------
    // Rendering
    // ---------------------------------------------------------------------

    pub(super) fn pet_generator_overlay(&self, window: &Window, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if !self.pet.generate.open {
            return None;
        }
        let generate = &self.pet.generate;
        let viewport = window.viewport_size();
        let width = (f32::from(viewport.width) - 48.).clamp(420., 700.);
        let height = (f32::from(viewport.height) - 72.).clamp(380., 600.);
        let body: AnyElement = match generate.stage {
            Stage::Compose => self.pet_compose(cx).into_any_element(),
            Stage::Drafting => self.pet_drafting(cx).into_any_element(),
            Stage::Pick => self.pet_pick(cx).into_any_element(),
            Stage::Hatching => self.pet_hatching(cx).into_any_element(),
            Stage::Done => self.pet_reveal(cx).into_any_element(),
        };
        let title = match generate.stage {
            Stage::Compose => tr("生成新宠物"),
            Stage::Drafting => tr("正在画候选外观"),
            Stage::Pick => tr("挑一只喜欢的"),
            Stage::Hatching => tr("孵化中"),
            Stage::Done => tr("孵出来啦"),
        };
        Some(
            div()
                .id("pet-generate-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba(0x22334a4d))
                .flex()
                .items_center()
                .justify_center()
                .on_click(cx.listener(|this, _, _, cx| {
                    if !this.pet.generate.busy() {
                        this.pet_close_generator(cx);
                    }
                }))
                .child(
                    div()
                        .id("pet-generate")
                        .w(px(width))
                        .h(px(height))
                        .rounded(px(10.))
                        .shadow_lg()
                        .bg(rgb(0xfdfefe))
                        .border_1()
                        .border_color(rgb(0xe2e9f5))
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .h(px(46.))
                                .flex_none()
                                .px_4()
                                .flex()
                                .items_center()
                                .gap_2()
                                .border_b_1()
                                .border_color(rgb(0xedf1f6))
                                .child(super::view::svg_symbol(crate::icons::PET, 16., 0x5b6b82))
                                .child(div().flex_1().text_size(px(13.)).text_color(ink(0x243247)).child(title))
                                .child(
                                    icon_button("pet-generate-close", crate::icons::TAB_CLOSE, tr("关闭")).on_click(
                                        cx.listener(|this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.pet_close_generator(cx);
                                        }),
                                    ),
                                ),
                        )
                        .child(
                            div()
                                .id("pet-generate-body")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .p_4()
                                .child(body),
                        )
                        .children(generate.error.clone().map(|error| {
                            div()
                                .flex_none()
                                .mx_4()
                                .mb_3()
                                .px_3()
                                .py_2()
                                .rounded(px(6.))
                                .bg(rgb(0xfff1ee))
                                .text_size(px(12.))
                                .text_color(ink(0xb42318))
                                .child(error)
                        })),
                ),
        )
    }

    fn pet_compose(&self, cx: &mut Context<Self>) -> Div {
        let generate = &self.pet.generate;
        let ready = matches!(generate.service, ServiceStatus::Available) && self.out.is_some();
        let notice: Option<SharedString> = match &generate.service {
            ServiceStatus::Available => None,
            ServiceStatus::Checking => Some(tr("正在检查图像生成服务…").into()),
            ServiceStatus::Unavailable => Some(tr("网关未检测到支持参考图的图像生成服务").into()),
            ServiceStatus::Failed(reason) => Some(format_text!("无法检查图像生成服务 · {reason}", "Could not check image generation · {reason}").into()),
        };
        let mut column = div().flex().flex_col().gap_4();
        if let Some(notice) = notice {
            column = column.child(div().flex().items_center().gap_2().px_3().py_2().rounded(px(6.))
                .bg(rgb(0xfff7e6)).text_size(px(12.)).text_color(ink(0x8a5a00))
                .child(div().flex_1().child(notice))
                .when(!matches!(generate.service, ServiceStatus::Checking) && self.out.is_some(), |bar| {
                    bar.child(control("pet-recheck-service", tr("重新检查")).on_click(cx.listener(|this, _, _, cx| this.pet_check_generator(cx))))
                }));
        }
        column = column.child(field(
            tr("它长什么样？"),
            generate.prompt.as_ref().map(|prompt| super::view::text_field(prompt).into_any_element()),
        ));
        let reference = match &generate.reference {
            Some(reference) => div()
                .flex()
                .items_center()
                .gap_3()
                .child(img(reference.preview.pixels.clone()).size(px(56.)).rounded(px(6.)))
                .child(div().flex_1().text_size(px(12.)).text_color(ink(0x475569)).child(reference.name.clone()))
                .child(control("pet-reference-clear", tr("移除")).on_click(cx.listener(|this, _, _, cx| {
                    this.pet.generate.reference = None;
                    cx.notify();
                }))),
            None => div().flex().items_center().gap_2().child(
                control("pet-reference-pick", tr("上传参考图…")).on_click(cx.listener(|this, _, _, cx| this.pet_pick_reference(cx))),
            )
            .child(div().text_size(px(11.)).text_color(ink(0x8391a5)).child(tr("可选：比如你家猫的照片"))),
        };
        column = column.child(field(tr("参考图"), Some(reference.into_any_element())));
        column = column.child(field(
            tr("风格"),
            Some(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .children(STYLES.iter().enumerate().map(|(index, (key, label))| {
                        let key = *key;
                        chip(("pet-style", index), tr(label), generate.style == key)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.pet.generate.style = key;
                                cx.notify();
                            }))
                    }))
                    .into_any_element(),
            ),
        ));
        column = column.child(field(
            tr("候选数量"),
            Some(
                div()
                    .flex()
                    .gap_2()
                    .children((1..=4u32).map(|count| {
                        chip(("pet-count", count as usize), ["1", "2", "3", "4"][count as usize - 1], generate.count == count)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.pet.generate.count = count;
                                cx.notify();
                            }))
                    }))
                    .into_any_element(),
            ),
        ));
        if generate.providers.len() > 1 {
            column = column.child(field(
                tr("图像服务"),
                Some(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .children(generate.providers.iter().enumerate().map(|(index, (name, label, _))| {
                            let name = name.clone();
                            chip(("pet-provider", index), label.clone(), generate.provider.as_deref() == Some(name.as_str()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.pet.generate.provider = Some(name.clone());
                                    cx.notify();
                                }))
                        }))
                        .into_any_element(),
                ),
            ));
        }
        let cost = format_text!(
            "会调用 {} 次图像模型画候选；孵化时再画约 8 行动作。整个过程大约 1–3 分钟。",
            "Uses the image model {} times for drafts, then about 8 more for the animation rows. Takes about 1–3 minutes.",
            generate.count
        );
        column
            .child(div().text_size(px(11.)).text_color(ink(0x8391a5)).child(cost))
            .child(
                div().flex().justify_end().child(
                    primary("pet-generate-start", tr("生成候选外观"), ready)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if matches!(this.pet.generate.service, ServiceStatus::Available) && this.out.is_some() {
                                this.pet_start_drafts(cx);
                            }
                        })),
                ),
            )
    }

    fn pet_egg(&self, size: f32) -> AnyElement {
        let generate = &self.pet.generate;
        let Some(egg) = &generate.egg else {
            return div().size(px(size)).into_any_element();
        };
        // Long rests between short bounces read as "stirring", not spinning.
        let phase = (generate.tick % 22) as usize;
        let frame = if phase < egg.bounce.len() { phase } else { 0 };
        img(egg.bounce[frame].clone())
            .w(px(size))
            .h(px(size * 26. / 22.))
            .into_any_element()
    }

    fn pet_drafting(&self, cx: &mut Context<Self>) -> Div {
        let generate = &self.pet.generate;
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap_3()
            .child(self.pet_egg(84.))
            .child(
                div().text_size(px(12.5)).text_color(ink(0x475569)).child(format_text!(
                    "正在画候选外观…（{}/{}）",
                    "Drawing looks… ({}/{})",
                    generate.drafts.len(),
                    generate.expected.max(1)
                )),
            )
            .child(progress_bar(Some((generate.drafts.len() as u32, generate.expected.max(1)))))
            .child(self.pet_draft_grid(false, cx))
            .child(control("pet-generate-cancel", tr("停止")).on_click(cx.listener(|this, _, _, cx| this.pet_cancel_generation(cx))))
    }

    fn pet_draft_grid(&self, selectable: bool, cx: &mut Context<Self>) -> Div {
        let card_size = px(136.);
        let image_size = card_size - px(20.);
        let generate = &self.pet.generate;
        div()
            .flex()
            .flex_wrap()
            .justify_center()
            .gap_3()
            .children(generate.drafts.iter().map(|(index, image)| {
                let index = *index;
                let picked = generate.picked == Some(index);
                div()
                    .id(("pet-draft", index as usize))
                    .size(card_size)
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .rounded(px(10.))
                    .border_2()
                    .border_color(rgb(if picked && selectable { 0x3b82f6 } else { 0xe5eaf2 }))
                    .bg(rgb(0xf8fafc))
                    .when(selectable, |card| {
                        card.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                            this.pet.generate.picked = Some(index);
                            cx.notify();
                        }))
                    })
                    .child(img(image.pixels.clone()).size(image_size).object_fit(ObjectFit::Contain))
            }))
    }

    fn pet_pick(&self, cx: &mut Context<Self>) -> Div {
        let generate = &self.pet.generate;
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(self.pet_draft_grid(true, cx))
            .child(field(
                tr("名字"),
                generate.name.as_ref().map(|name| super::view::text_field(name).into_any_element()),
            ))
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(ink(0x8391a5))
                    .child(tr("孵化会为它画全套动作，约 1–2 分钟。孵出来后会先放进宠物库，由你决定要不要换上。")),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(control("pet-generate-again", tr("重新描述")).on_click(cx.listener(|this, _, _, cx| {
                        this.pet.generate.stage = Stage::Compose;
                        cx.notify();
                    })))
                    .child(
                        primary("pet-hatch-start", tr("孵化这只"), generate.picked.is_some())
                            .on_click(cx.listener(|this, _, window, cx| this.pet_start_hatch(window, cx))),
                    ),
            )
    }

    fn pet_hatching(&self, cx: &mut Context<Self>) -> Div {
        let generate = &self.pet.generate;
        let picked = generate
            .picked
            .and_then(|picked| generate.drafts.iter().find(|(index, _)| *index == picked))
            .map(|(_, image)| image.pixels.clone());
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .child(self.pet_egg(120.))
            .child(div().text_size(px(13.)).text_color(ink(0x334155)).child(generate.step.clone()))
            .child(div().w(px(260.)).child(progress_bar(generate.progress)))
            .children(picked.map(|image| {
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(11.))
                    .text_color(ink(0x8391a5))
                    .child(img(image).size(px(36.)))
                    .child(tr("关掉这个窗口也没关系，孵好了它会叫你"))
            }))
            .child(control("pet-hatch-cancel", tr("停止孵化")).on_click(cx.listener(|this, _, _, cx| this.pet_cancel_generation(cx))))
    }

    fn pet_reveal(&self, cx: &mut Context<Self>) -> Div {
        let generate = &self.pet.generate;
        let Some(hatched) = &generate.hatched else { return div() };
        let elapsed = generate
            .done_at
            .map_or(Duration::MAX, |at| at.elapsed());
        let crack_ms = (CRACK_FRAMES as u128) * 180;
        let stage: AnyElement = match (&hatched.art, generate.egg.as_ref()) {
            (_, Some(egg)) if elapsed.as_millis() < crack_ms => {
                let frame = (elapsed.as_millis() / 180) as usize;
                img(egg.crack[frame.min(CRACK_FRAMES - 1)].clone())
                    .w(px(120.))
                    .h(px(120. * 26. / 22.))
                    .into_any_element()
            }
            (Some(art), _) => {
                // Show off every pose, a couple of seconds each.
                let state_index = ((generate.tick / 14) as usize) % PREVIEW_STATES.len();
                let state = PREVIEW_STATES[state_index];
                let row = hatched.layout.state_row(state);
                let frames = hatched.layout.frames_in_row(row, Some(state));
                let frame_ticks = (hatched.layout.frame_ms(frames) / EGG_TICK.as_millis() as u64).max(1);
                let frame = ((generate.tick / frame_ticks) % u64::from(frames)) as u32;
                let h = 176.;
                let w = h * hatched.layout.frame_w as f32 / hatched.layout.frame_h as f32;
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .child(super::pet_view::sprite_cell(art, row, frame, w, h))
                    .child(
                        div()
                            .px_2()
                            .rounded_full()
                            .bg(rgb(0xeef3fb))
                            .text_size(px(11.))
                            .text_color(ink(0x3b5b8f))
                            .child(state_label(state)),
                    )
                    .into_any_element()
            }
            _ => self.pet_egg(120.),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .child(stage)
            .child(div().text_size(px(18.)).text_color(ink(0x1f2a3a)).child(hatched.name.clone()))
            .children((hatched.warnings > 0).then(|| {
                div()
                    .text_size(px(11.))
                    .text_color(ink(0x9a6b00))
                    .child(tr("有几帧画得不太完美，不过已经可以用了"))
            }))
            .child(
                div()
                    .mt_2()
                    .flex()
                    .gap_2()
                    .child(control("pet-hatched-discard", tr("不要了")).on_click(cx.listener(|this, _, _, cx| this.pet_finish_hatched(Some(false), cx))))
                    .child(control("pet-hatched-keep", tr("先放进宠物库")).on_click(cx.listener(|this, _, _, cx| this.pet_finish_hatched(None, cx))))
                    .child(
                        primary("pet-hatched-adopt", tr("就用它"), true)
                            .on_click(cx.listener(|this, _, _, cx| this.pet_finish_hatched(Some(true), cx))),
                    ),
            )
    }
}

pub(super) fn field(label: &'static str, body: Option<AnyElement>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1p5()
        .child(div().text_size(px(12.)).text_color(ink(0x334155)).child(label))
        .children(body)
}

pub(super) fn chip(id: impl Into<gpui::ElementId>, label: impl Into<SharedString>, selected: bool) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(26.))
        .px_3()
        .rounded_full()
        .flex()
        .items_center()
        .text_size(px(12.))
        .cursor_pointer()
        .border_1()
        .border_color(rgb(if selected { 0x3b82f6 } else { 0xdde3ec }))
        .bg(rgb(if selected { 0xeaf1ff } else { 0xffffff }))
        .text_color(ink(if selected { 0x1d4ed8 } else { 0x475569 }))
        .hover(|style| style.border_color(rgb(0x93b4f5)))
        .child(label.into())
}

fn progress_bar(progress: Option<(u32, u32)>) -> Div {
    let fraction = progress
        .filter(|(_, total)| *total > 0)
        .map_or(0.08, |(done, total)| (done as f32 / total as f32).clamp(0.04, 1.));
    div()
        .w_full()
        .min_w(px(200.))
        .h(px(6.))
        .rounded_full()
        .bg(rgb(0xe8eef7))
        .child(div().h_full().w(gpui::relative(fraction)).rounded_full().bg(rgb(0x3b82f6)))
}
