//! Desktop pet controller: keeps the default profile's active pet loaded,
//! turns every open tab's activity into one pose, fires short reaction beats
//! and bubbles, and drives the animation clock. Rendering lives in
//! `pet_view`, the settings page in `pet_gallery`, generation in
//! `pet_generate`.

use crate::i18n::text as tr;

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{Context, SharedString, Task, Window};
use serde_json::{Value, json};

use crate::{
    i18n::format_text,
    pet::{self, PET_PROFILE, PetArt, PetMeta, PetState, SheetLayout, SheetPayload, Signals},
    session::{Row, string},
    settings::PetPlacement,
};

use super::{Call, Desktop, rpc_error};

/// How often the cheap metadata probe runs, so a pet changed from the TUI or
/// another client shows up here too.
const META_POLL: Duration = Duration::from_secs(45);
/// While this device shows its own pet instead of the gateway's active one,
/// how often to make sure that pet still exists on the gateway.
const MINE_CHECK: Duration = Duration::from_secs(120);
const BEAT: Duration = Duration::from_millis(1800);
const BUBBLE: Duration = Duration::from_secs(7);
/// ~60 Hz: Windows timers round to 15.6 ms, so 33 ms ticks land unevenly
/// (31 or 47 ms) and the walk visibly judders.
const WALK_TICK: Duration = Duration::from_millis(16);
const BLINK: Duration = Duration::from_millis(130);

pub(super) enum PetCall {
    Meta,
    Info,
    Gallery,
    Thumb(String),
    Select(String),
    Disable,
    Scale,
    Rename,
    Remove,
    Export(String),
    GenerateStatus,
    Generate(u64),
    Hatch(u64),
    Cancel,
    BrainCreate(String),
    QuickAsk(String),
    Outfit(super::pet_outfit::OutfitStep),
    /// Where the gateway keeps its profile (and so its pets).
    Home,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Beat {
    Failed,
    Completed,
    Celebrate,
    Wake,
}

impl Beat {
    fn signals(self) -> Signals {
        match self {
            Self::Failed => Signals {
                error: true,
                ..Default::default()
            },
            Self::Celebrate => Signals {
                celebrate: true,
                ..Default::default()
            },
            Self::Completed | Self::Wake => Signals {
                just_completed: true,
                ..Default::default()
            },
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum BubbleKind {
    Waiting,
    Failed,
    Done,
    Info,
    Performance,
    /// The pet's answer to a quick-ask question: stays until read.
    Answer,
}

#[derive(Clone)]
pub(super) struct Bubble {
    pub text: SharedString,
    pub session: Option<String>,
    pub kind: BubbleKind,
    until: Option<Instant>,
}

#[derive(Clone, Copy, Default)]
struct Mark {
    running: bool,
    todos_done: bool,
    waiting: bool,
}

#[derive(Clone)]
struct BaseKey {
    slug: String,
    source: Arc<Vec<u8>>,
    layout: SheetLayout,
    revision: String,
    cell: (u32, u32),
    sharp: bool,
}

impl PartialEq for BaseKey {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.source, &other.source)
            && self.slug == other.slug
            && self.revision == other.revision
            && self.layout == other.layout
            && self.cell == other.cell
            && self.sharp == other.sharp
    }
}

#[derive(Clone, PartialEq)]
pub(super) struct ArtKey {
    base: BaseKey,
    /// Each move by name and the drawing it holds: a redrawn move with the
    /// same name is new bytes, so only its page needs fitting.
    moves: Vec<(String, usize, u32)>,
}

#[derive(Default)]
pub(super) struct PetRuntime {
    pub connection_epoch: u64,
    pub skills: super::pet_skills::SkillSync,
    pub meta: PetMeta,
    pub layout: SheetLayout,
    sheet: Option<Arc<Vec<u8>>>,
    pub art: Option<Arc<PetArt>>,
    art_key: Option<ArtKey>,
    meta_pending: bool,
    info_pending: bool,
    mine_checked: Option<Instant>,
    pub hd: super::pet_sharpen::Sharpened,
    pub signals: Signals,
    pub(super) signals_current: bool,
    waiting_session: Option<String>,
    beat: Option<(Beat, Instant)>,
    marks: HashMap<String, Mark>,
    pub state: PetState,
    pub row: usize,
    pub frame: u32,
    frame_at: Option<Instant>,
    pub bubble: Option<Bubble>,
    pub unread: bool,
    clock: Option<Task<()>>,
    poll: Option<Task<()>>,
    pub view: super::pet_view::PetStage,
    pub gallery: super::pet_gallery::Gallery,
    pub generate: super::pet_generate::Generate,
    pub error: Option<SharedString>,
    /// Questions the user said "later" to from the pet.
    pub snoozed: std::collections::HashSet<String>,
    eyes: Eyes,
    redrawn: Option<Instant>,
    pub care: super::pet_care::Care,
    pub cast: super::pet_companion::Cast,
    pub household: super::pet_companion::Household,
    pub buddy_surface: super::pet_companion::BuddySurface,
    pub brain: super::pet_brain::Brain,
    pub brain_home: super::pet_brain_home::BrainHome,
    /// The missing-backend-fix question was asked this run.
    pub backend_fix_asked: bool,
    pub persona: super::pet_persona::PersonaDialog,
    /// Rows of learned moves appended below the sheet: name → (row, frames).
    pub move_rows: HashMap<String, (usize, u32)>,
    pub redecode: bool,
    pub world: super::pet_desktop::World,
    pub fun: super::pet_fun::Fun,
    pub wardrobe: super::pet_outfit::Wardrobe,
    pub share: super::pet_share::Share,
    pub adopt: super::pet_adopt::Adopt,
    pub habits: super::pet_habits::Habits,
    pub games: super::pet_game_view::Games,
    /// A clarify being answered step by step on the pet's card.
    pub ask: Option<super::pet_question::AskDraft>,
}

#[derive(Default)]
struct Eyes {
    next: Option<Instant>,
    closed_until: Option<Instant>,
    double: bool,
    rng: crate::pet_roam::Rng,
}

impl PetRuntime {
    /// Logical on-screen size of one frame at the pet's configured scale.
    pub fn size(&self) -> (f32, f32) {
        let scale = if self.meta.scale > 0. {
            self.meta.scale
        } else {
            pet::DEFAULT_SCALE
        };
        (
            (self.layout.frame_w as f32 * scale).round(),
            (self.layout.frame_h as f32 * scale).round(),
        )
    }

    fn install_art(&mut self, art: PetArt, cx: &mut gpui::App) {
        let rows = art.move_rows();
        // A learned row number can change when another move is inserted or removed.
        if let Some((name, _)) = self.move_rows.iter().find(|(_, (row, _))| *row == self.row) {
            if let Some(&(row, frames)) = rows.get(name) {
                self.row = row;
                self.frame = self.frame.min(frames.saturating_sub(1));
            } else {
                self.row = self.layout.state_row(self.state);
                self.frame = 0;
            }
        }
        art.publish(cx);
        self.move_rows = rows;
        self.art = Some(Arc::new(art));
    }

    pub fn ready(&self) -> bool {
        self.meta.enabled && self.art.is_some()
    }
}

impl Desktop {
    pub(super) fn pet_prepare_connection(&mut self, cx: &mut Context<Self>) {
        if self.settings.select_pet_gateway() {
            self.pet_game_close(cx);
            self.pet_close_overlay(cx);
            let connection_epoch = self.pet.connection_epoch.wrapping_add(1);
            self.pet.hd.cancel();
            self.pet = PetRuntime { connection_epoch, ..Default::default() };
            self.persist(cx);
        } else {
            self.pet_offline(cx);
        }
    }

    pub(super) fn pet_cache_dir(&self, area: &str) -> Option<std::path::PathBuf> {
        use sha2::{Digest, Sha256};

        let digest = Sha256::digest(self.settings.workspace_key().as_bytes());
        let folder: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        Some(crate::settings::Settings::config_dir().ok()?.join(area).join(folder))
    }

    /// The encoded sheet of the pet on screen.
    pub(super) fn pet_sheet(&self) -> Option<Arc<Vec<u8>>> {
        self.pet.sheet.clone()
    }

    pub(super) fn pet_visible(&self) -> bool {
        self.settings.display.pet.show && self.pet.ready() && self.out.is_some()
    }

    pub(super) fn pet_call(&mut self, method: &str, mut params: Value, call: PetCall) -> bool {
        if params.get("profile").is_none() {
            params["profile"] = json!(PET_PROFILE);
        }
        self.call(method, params, Call::Pet(call))
    }

    /// Connected: load the pet and start the slow metadata poll.
    pub(super) fn pet_online(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pet.meta_pending = false;
        self.pet.info_pending = false;
        self.pet_adopt_online();
        self.pet_refresh_meta();
        self.pet_brain_start(window, cx);
        if self.pet.poll.is_none() {
            self.pet.poll = Some(cx.spawn_in(window, async move |view, cx| {
                loop {
                    cx.background_executor().timer(META_POLL).await;
                    if view.update(cx, |this, _| this.pet_refresh_meta()).is_err() {
                        break;
                    }
                }
            }));
        }
    }

    pub(super) fn pet_offline(&mut self, cx: &mut Context<Self>) {
        self.pet.hd.cancel();
        self.pet.connection_epoch = self.pet.connection_epoch.wrapping_add(1);
        self.pet.skills = Default::default();
        self.pet.brain_home = Default::default();
        self.pet_close_companions(cx);
        self.pet.cast = Default::default();
        self.pet.household = Default::default();
        self.pet.adopt = Default::default();
        self.pet.gallery.busy = None;
        self.pet.games.sync = Default::default();
        self.pet.meta_pending = false;
        self.pet.info_pending = false;
        self.pet.marks.clear();
        self.pet.signals = Signals::default();
        self.pet.generate.connection_lost();
        self.pet.share.offline();
        self.pet_brain_offline();
        self.pet_sync_clock(cx);
        self.pet_sync_overlay(cx);
    }

    pub(super) fn pet_refresh_meta(&mut self) {
        if self.pet.meta_pending || self.out.is_none() {
            return;
        }
        self.pet.meta_pending = self.pet_call("pet.info.meta", json!({}), PetCall::Meta);
    }

    fn pet_fetch_info(&mut self) {
        if self.pet.info_pending {
            return;
        }
        let known = self
            .pet
            .sheet
            .as_ref()
            .map(|_| self.pet.meta.revision.clone())
            .unwrap_or_default();
        self.pet.info_pending =
            self.pet_call("pet.info", json!({"knownRevision": known}), PetCall::Info);
    }

    pub(super) fn pet_lost(&mut self, call: PetCall) {
        match call {
            PetCall::Meta => self.pet.meta_pending = false,
            PetCall::Info => self.pet.info_pending = false,
            PetCall::Home => self.pet.share.home_pending = false,
            PetCall::Generate(run) | PetCall::Hatch(run) => {
                self.pet_generation_failed(run, tr("网关没有及时响应，请稍后重试").into())
            }
            PetCall::GenerateStatus => self.pet_status_lost(),
            PetCall::BrainCreate(slug) => self.pet.brain.creation_lost(&slug),
            PetCall::QuickAsk(key) => {
                if self.pet_brain_key() == Some(&key) {
                    self.pet_say(tr("未收到网关确认，点此查看大脑会话").into(), Some(key), BubbleKind::Info);
                }
            }
            PetCall::Outfit(step) => self.pet_outfit_lost(step),
            PetCall::Gallery => self.pet.gallery.loading = false,
            PetCall::Select(_) | PetCall::Disable | PetCall::Rename | PetCall::Remove | PetCall::Export(_) => {
                self.pet.gallery.busy = None
            }
            _ => {}
        }
    }

    pub(super) fn pet_response(
        &mut self,
        call: PetCall,
        response: &Value,
        error: Option<&Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match call {
            PetCall::Meta => {
                self.pet.meta_pending = false;
                if error.is_none() {
                    self.pet_apply_meta(PetMeta::parse(response), window, cx);
                }
            }
            PetCall::Info => {
                self.pet.info_pending = false;
                if error.is_none() {
                    let payload = SheetPayload::parse(response);
                    if let Some(bytes) = payload.bytes.clone().filter(|_| !payload.meta.slug.is_empty())
                        && let Some(dir) = self.pet_cache_dir("pet-sheets")
                    {
                        let (slug, response) = (payload.meta.slug.clone(), response.clone());
                        cx.background_executor()
                            .spawn(async move { sheet_cache::save(&dir, &slug, response, &bytes) })
                            .detach();
                    }
                    self.pet_apply_info(payload, window, cx);
                }
            }
            PetCall::Gallery => self.pet_gallery_loaded(response, error, cx),
            PetCall::Thumb(slug) => self.pet_thumb_loaded(&slug, response, cx),
            PetCall::Select(slug) => {
                self.pet.gallery.busy = None;
                match error {
                    Some(error) => self.pet.error = Some(rpc_error(error).into()),
                    None => {
                        self.pet.error = None;
                        self.settings.display.pet.mine = slug.clone();
                        self.persist(cx);
                        self.pet.gallery.active = slug;
                        self.pet.gallery.enabled = true;
                        self.pet_say(
                            format_text!("你好，我是{}！", "Hi, I'm {}!", string(response, "displayName")),
                            None,
                            BubbleKind::Info,
                        );
                        self.pet_beat(Beat::Celebrate);
                    }
                }
                self.pet_refresh_meta();
            }
            PetCall::Disable => {
                self.pet.gallery.busy = None;
                if let Some(error) = error {
                    self.pet.error = Some(rpc_error(error).into());
                } else {
                    self.pet.gallery.enabled = false;
                    self.settings.display.pet.mine.clear();
                    self.persist(cx);
                }
                self.pet_refresh_meta();
            }
            PetCall::Scale => {
                if let Some(error) = error {
                    self.pet.error = Some(rpc_error(error).into());
                }
                self.pet_refresh_meta();
            }
            PetCall::Rename | PetCall::Remove => {
                self.pet.gallery.busy = None;
                if let Some(error) = error {
                    self.pet.error = Some(rpc_error(error).into());
                }
                self.pet_refresh_gallery(cx);
                self.pet_refresh_meta();
            }
            PetCall::Export(slug) => self.pet_exported(&slug, response, error, window, cx),
            PetCall::GenerateStatus => self.pet_generate_status(response, error, cx),
            PetCall::Generate(run) => self.pet_drafts_ready(run, response, error, cx),
            PetCall::Hatch(run) => self.pet_hatched(run, response, error, window, cx),
            PetCall::Cancel => {}
            PetCall::BrainCreate(slug) => self.pet_brain_created(slug, response, error, cx),
            PetCall::QuickAsk(key) => {
                if self.pet_brain_key() == Some(&key) {
                    if let Some(error) = error {
                        self.pet_say(rpc_error(error).into(), Some(key), BubbleKind::Info);
                        self.pet_repaint(cx);
                    } else if matches!(string(response, "status"), "started" | "streaming" | "steered") {
                        self.pet_question_started(&key);
                    }
                }
            }
            PetCall::Outfit(step) => self.pet_outfit_response(step, response, error, cx),
            PetCall::Home => {
                self.pet.share.home_pending = false;
                if error.is_none() {
                    self.pet_home_known(response, cx);
                }
                self.pet_share_sync(cx);
            }
        }
        cx.notify();
    }

    /// The gateway keeps one active pet for every client. When another
    /// computer picks a different pet (or turns the gateway's pet off), keep
    /// showing the one this device chose, from the sheet cached here.
    fn pet_own_meta(&mut self, gateway: PetMeta, cx: &mut Context<Self>) -> PetMeta {
        let mine = self.settings.display.pet.mine.clone();
        if mine.is_empty() || (gateway.enabled && gateway.slug == mine) {
            if mine.is_empty() && gateway.enabled && !gateway.slug.is_empty() {
                self.settings.display.pet.mine = gateway.slug.clone();
                self.persist(cx);
            }
            return gateway;
        }
        let Some(cached) = self.pet_cache_dir("pet-sheets").and_then(|dir| sheet_cache::payload(&dir, &mine)) else {
            // Never drawn on this device: the gateway's pet is all there is.
            self.settings.display.pet.mine = if gateway.enabled { gateway.slug.clone() } else { String::new() };
            self.persist(cx);
            return gateway;
        };
        self.pet_check_mine(&mine, cx);
        let mut meta = PetMeta::parse(&cached);
        meta.enabled = true;
        meta.slug = mine;
        if gateway.enabled {
            meta.scale = gateway.scale;
        } else if self.pet.meta.enabled {
            meta.scale = self.pet.meta.scale;
        }
        meta
    }

    /// This device's pet, shown from the cache, may have been deleted on the
    /// gateway (here or elsewhere): then follow the gateway again.
    fn pet_check_mine(&mut self, mine: &str, cx: &mut Context<Self>) {
        if self.pet.mine_checked.is_some_and(|at| at.elapsed() < MINE_CHECK) {
            return;
        }
        let Some(gateway) = self.gateway.clone() else { return };
        self.pet.mine_checked = Some(Instant::now());
        let path = format!("{}/{mine}/pet.json", self.pet_pets_root());
        let (mine, epoch) = (mine.to_owned(), self.pet.connection_epoch);
        let job = self.runtime.spawn(async move { gateway.read_text(&path, PET_PROFILE).await });
        cx.spawn(async move |view, cx| {
            let Ok(Ok(None)) = job.await else { return };
            let _ = view.update(cx, |this, cx| {
                if this.pet.connection_epoch == epoch && this.settings.display.pet.mine == mine {
                    this.settings.display.pet.mine.clear();
                    this.persist(cx);
                    this.pet_refresh_meta();
                }
            });
        })
        .detach();
    }

    fn pet_apply_meta(&mut self, meta: PetMeta, window: &mut Window, cx: &mut Context<Self>) {
        let meta = self.pet_own_meta(meta, cx);
        let resolve = !self.pet.share.meta_loaded || meta.slug != self.pet.meta.slug || meta.enabled != self.pet.meta.enabled;
        self.pet.share.meta_loaded = true;
        let changed = meta.slug != self.pet.meta.slug || meta.revision != self.pet.meta.revision;
        if changed || !meta.enabled { self.pet.hd.cancel(); }
        let rescaled = (meta.scale - self.pet.meta.scale).abs() > f32::EPSILON;
        if !meta.enabled {
            self.pet.meta = meta;
            self.pet.art = None;
            self.pet.sheet = None;
            self.pet.art_key = None;
        } else if changed || self.pet.sheet.is_none() {
            // Another sheet (another pet, outfit or redrawing): use the copy
            // cached on this device, or download it whole (the revision we'd
            // send describes the new sheet, not the bytes we hold).
            self.pet.sheet = None;
            if let Some((payload, bytes)) = self.pet_cache_dir("pet-sheets")
                .and_then(|dir| sheet_cache::load(&dir, &meta.slug, &meta.revision))
            {
                self.pet.layout = SheetLayout::parse(&payload);
                self.pet.sheet = Some(Arc::new(bytes));
                self.pet.meta = meta;
                if self.pet.art.is_none() || self.pet.art_key.as_ref().is_some_and(|k| k.base.slug != self.pet.meta.slug) { self.pet.frame = 0; }
                if resolve {
                    self.pet_share_sync(cx);
                }
                self.pet_decode(window, cx);
                self.pet_sync_clock(cx);
                self.pet_sync_overlay(cx);
                return;
            }
            self.pet.meta = meta;
            self.pet_fetch_info();
        } else {
            self.pet.meta = meta;
            if rescaled {
                self.pet_decode(window, cx);
            }
        }
        if resolve {
            self.pet_share_sync(cx);
        }
        self.pet_sync_clock(cx);
        self.pet_sync_overlay(cx);
    }

    fn pet_apply_info(&mut self, payload: SheetPayload, window: &mut Window, cx: &mut Context<Self>) {
        if !payload.meta.enabled {
            self.pet_apply_meta(payload.meta, window, cx);
            return;
        }
        let mine = &self.settings.display.pet.mine;
        if !mine.is_empty() && *mine != payload.meta.slug {
            // Another computer switched the gateway's pet while this sheet
            // was on its way: stay with this device's own when it's cached.
            if self.pet_cache_dir("pet-sheets").and_then(|dir| sheet_cache::payload(&dir, mine)).is_some() {
                self.pet_refresh_meta();
                return;
            }
            self.settings.display.pet.mine = payload.meta.slug.clone();
            self.persist(cx);
        }
        if payload.bytes.is_some() || self.pet.layout != payload.layout {
            self.pet.hd.forget_sheet();
        }
        self.pet.layout = payload.layout;
        let look_changed = self.pet.meta.slug != payload.meta.slug;
        self.pet.meta = payload.meta;
        if look_changed {
            self.pet_share_sync(cx);
        }
        if let Some(bytes) = payload.bytes {
            self.pet.sheet = Some(Arc::new(bytes));
        } else if !payload.unchanged {
            self.pet.sheet = None;
        }
        if look_changed || self.pet.art.is_none() { self.pet.frame = 0; }
        self.pet_decode(window, cx);
    }

    pub(super) fn pet_decode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sheet) = self.pet.sheet.clone() else {
            return;
        };
        if !self.pet.meta.enabled || self.out.is_none() {
            return;
        }
        let shown = self.settings.display.pet.show;
        let originals = if shown {
            self.pet_move_strips()
        } else {
            Vec::new()
        };
        let (sharp, mut moves) = self.pet_sharpened(&sheet, originals, window, cx);
        // Publish a first pose without waiting for every learned action.
        let has_moves = !moves.is_empty();
        let base_only = self.pet.art.is_none() && has_moves;
        if base_only { moves.clear(); }
        let (w, h) = self.pet.size();
        let dpi = window.scale_factor();
        let layout = if sharp.is_some() { self.pet.layout.scaled(crate::pet_hd::FACTOR) } else { self.pet.layout.clone() };
        let cell = layout.display_cell(((w * dpi).round() as u32, (h * dpi).round() as u32), has_moves);
        let base = BaseKey {
            slug: self.pet.meta.slug.clone(),
            source: sheet.clone(),
            layout: self.pet.layout.clone(),
            revision: self.pet.meta.revision.clone(),
            cell,
            sharp: sharp.is_some(),
        };
        let key = ArtKey {
            base,
            moves: moves
                .iter()
                .map(|(n, b, f)| (n.clone(), Arc::as_ptr(b) as usize, *f))
                .collect(),
        };
        // One worker per Desktop, including reconnects. Its slot always records
        // the newest requested appearance, not a queue of intermediate sheets.
        if let Some(wanted) = &mut self.pet_build {
            *wanted = key;
            return;
        }
        if self.pet.art_key.as_ref() == Some(&key) {
            return;
        }
        // The hidden pet's settings portrait can keep using the published art.
        if !shown
            && self.pet.art_key.as_ref().is_some_and(|k| {
                Arc::ptr_eq(&k.base.source, &sheet)
                    && k.base.slug == key.base.slug
                    && k.base.layout == key.base.layout
                    && (!k.base.sharp || self.settings.display.pet.hd)
            })
        {
            return;
        }
        let prior = self
            .pet
            .art_key
            .as_ref()
            .filter(|k| k.base == key.base)
            .and_then(|_| self.pet.art.clone());
        let input = sharp.unwrap_or_else(|| sheet.clone());
        let epoch = self.pet.connection_epoch;
        self.pet_build = Some(key.clone());
        let task = cx.background_executor().spawn(async move {
            let base = match prior {
                Some(prior) => (*prior).clone(),
                None => PetArt::decode_base(&input, &layout, cell)?,
            };
            Ok::<_, anyhow::Error>(base.with_moves(&moves))
        });
        cx.spawn_in(window, async move |view, cx| {
            let result = task.await;
            let _ = view.update_in(cx, |this, window, cx| {
                let newer = this.pet_build.take().as_ref() != Some(&key);
                if epoch != this.pet.connection_epoch
                    || !this.pet.meta.enabled
                    || this.out.is_none()
                    || !this
                        .pet
                        .sheet
                        .as_ref()
                        .is_some_and(|now| Arc::ptr_eq(now, &sheet))
                    || this.pet.meta.slug != key.base.slug
                    || this.pet.meta.revision != key.base.revision
                    || (key.base.sharp && !this.settings.display.pet.hd)
                    // Show the first valid pose immediately, even when its HD replacement is queued.
                    || (newer && this.pet.art.is_some())
                {
                    this.pet_decode(window, cx);
                    return;
                }
                match result {
                    Ok(art) => {
                        let first = this.pet.art.is_none();
                        this.pet.install_art(art, cx);
                        if this
                            .pet
                            .wardrobe
                            .switching
                            .as_ref()
                            .is_some_and(|(slug, _)| *slug == this.pet.meta.slug)
                        {
                            this.pet.wardrobe.switching = None;
                            let line = if crate::i18n::is_english() {
                                "All changed!"
                            } else {
                                "换好啦～"
                            };
                            this.pet_say(line.to_owned(), None, BubbleKind::Info);
                        }
                        this.pet.art_key = Some(key);
                        this.pet.error = None;
                        if first {
                            this.pet_beat(Beat::Wake);
                        }
                        this.pet_maybe_meet(window, cx);
                    }
                    Err(error) => {
                        this.pet.error = Some(
                            format_text!(
                                "宠物图片无法显示：{error}",
                                "Could not draw the pet: {error}"
                            )
                            .into(),
                        );
                    }
                }
                this.pet_sync_clock(cx);
                this.pet_sync_overlay(cx);
                cx.notify();
                if newer || (base_only && this.pet.art.is_some()) {
                    this.pet_decode(window, cx);
                }
            });
        })
        .detach();
    }

    /// Reaction beat: a short pose that decays back to the steady state.
    pub(super) fn pet_beat(&mut self, beat: Beat) {
        self.pet.beat = Some((beat, Instant::now() + BEAT));
    }

    pub(super) fn pet_say(&mut self, text: String, session: Option<String>, kind: BubbleKind) {
        // While a game is open she talks in its window.
        if self.pet_game_says(&text, kind) {
            return;
        }
        if !self.settings.display.pet.bubbles {
            return;
        }
        // Longer lines stay up longer, so there is time to read them.
        let reading = Duration::from_millis(120 * text.chars().count() as u64);
        let until = (!matches!(kind, BubbleKind::Waiting | BubbleKind::Answer)).then(|| Instant::now() + (BUBBLE + reading).min(BUBBLE * 2));
        self.pet.bubble = Some(Bubble {
            text: text.into(),
            session,
            kind,
            until,
        });
    }

    pub(super) fn pet_wake(&mut self) {
        self.pet_beat(Beat::Wake);
        self.pet_say(tr("我在听～").to_owned(), None, BubbleKind::Info);
    }

    fn session_title(&self, key: &str) -> String {
        self.workspace()
            .and_then(|workspace| {
                workspace
                    .tabs
                    .iter()
                    .find(|tab| tab.session.as_deref() == Some(key))
            })
            .map(|tab| tab.display_title().to_owned())
            .or_else(|| {
                self.rows
                    .iter()
                    .find(|row| row.id == key)
                    .map(|row| row.title.to_string())
            })
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| tr("会话").to_owned())
    }

    /// Fold every session's live state into the pet's signals, firing beats
    /// and bubbles on transitions. Runs on the animation clock.
    fn pet_observe(&mut self, window: &Window) {
        let mut steady = Signals::default();
        let mut transitions = Vec::new();
        let mut waiting = None;
        let mut seen = Vec::with_capacity(self.sessions.len());
        let mut new_waits = Vec::new();
        let brain_sessions = self.pet_brain_sessions();
        for (key, session) in &self.sessions {
            if brain_sessions.contains(key.as_str()) {
                continue;
            }
            let tool_running = session.running && session
                .live
                .iter()
                .any(|row| matches!(row, Row::Tool(tool) if !tool.done));
            let todos = session.todos.items();
            let todos_done = !todos.is_empty()
                && todos.iter().all(|todo| {
                    matches!(
                        todo.status,
                        crate::session_todos::TodoStatus::Completed
                            | crate::session_todos::TodoStatus::Cancelled
                    )
                });
            let mark = Mark {
                running: session.running,
                todos_done,
                waiting: !session.prompts.is_empty(),
            };
            steady = steady.merge(Signals {
                busy: session.running,
                awaiting_input: mark.waiting,
                tool_running,
                reasoning: session.running && session.has_streaming_reasoning(),
                ..Default::default()
            });
            let nagging = session.prompts.keys().any(|id| !self.pet.snoozed.contains(id));
            // Any waiting tab will do, but the open tab's question wins.
            if mark.waiting && nagging && (waiting.is_none() || self.selected.as_deref() == Some(key.as_str())) {
                waiting = Some(key.clone());
            }
            let previous = self.pet.marks.get(key).copied();
            if mark.waiting && previous.is_none_or(|previous| !previous.waiting) {
                new_waits.push(key.clone());
            }
            if let Some(previous) = previous {
                if previous.running && !mark.running {
                    let failed = session.turn_error.is_some();
                    transitions.push((key.clone(), failed, mark.todos_done && !previous.todos_done));
                }
            }
            seen.push((key.clone(), mark));
        }
        self.pet.marks = seen.into_iter().collect();
        if !self.pet.snoozed.is_empty() {
            let live: std::collections::HashSet<_> =
                self.sessions.values().flat_map(|session| session.prompts.keys()).collect();
            self.pet.snoozed.retain(|id| live.contains(id));
        }
        self.pet.signals = steady;
        let focused = window.is_window_active();
        let notices = self.settings.display.pet.brain.notices;
        for key in new_waits {
            if notices {
                let title = self.session_title(&key);
                self.pet_brain_note(format_text!("「{title}」有问题在等主人确认", "“{title}” is waiting for the owner's answer"), false);
            }
            self.pet_habit(crate::pet_rules::On::Question);
        }
        for (key, failed, celebrate) in transitions {
            let title = self.session_title(&key);
            if notices {
                self.pet_brain_note(
                    if failed {
                        format_text!("「{title}」出错了", "“{title}” hit an error")
                    } else if celebrate {
                        format_text!("「{title}」的任务全部完成", "All tasks in “{title}” are done")
                    } else {
                        format_text!("「{title}」回复好了", "“{title}” replied")
                    },
                    failed || celebrate,
                );
            }
            if !failed {
                self.pet_earn_snacks(if celebrate { 2 } else { 1 });
            }
            self.pet_habit(if failed { crate::pet_rules::On::TaskFailed } else { crate::pet_rules::On::TaskDone });
            if failed {
                self.pet_beat(Beat::Failed);
                self.pet_say(
                    format_text!("「{title}」出错了", "\u{201c}{title}\u{201d} hit an error"),
                    Some(key),
                    BubbleKind::Failed,
                );
            } else {
                self.pet_beat(if celebrate { Beat::Celebrate } else { Beat::Completed });
                let elsewhere = !focused || self.selected.as_deref() != Some(key.as_str());
                if elsewhere {
                    self.pet.unread = !focused || self.pet.unread;
                    self.pet_say(
                        if celebrate {
                            format_text!("「{title}」的任务全部完成！", "All tasks in \u{201c}{title}\u{201d} are done!")
                        } else {
                            format_text!("「{title}」回复好了", "\u{201c}{title}\u{201d} has a reply")
                        },
                        Some(key),
                        BubbleKind::Done,
                    );
                }
            }
        }
        self.pet.waiting_session = waiting;
    }

    fn pet_waiting_bubble(&mut self) {
        let current = self.pet.bubble.as_ref().map(|bubble| (bubble.kind, bubble.session.clone()));
        match (self.pet.waiting_session.clone(), current) {
            (Some(key), current)
                if !matches!(&current, Some((BubbleKind::Failed, _)))
                    && current != Some((BubbleKind::Waiting, Some(key.clone()))) =>
            {
                let title = self.session_title(&key);
                self.pet_say(
                    format_text!("「{title}」在等你确认", "\u{201c}{title}\u{201d} needs your answer"),
                    Some(key),
                    BubbleKind::Waiting,
                );
            }
            (None, Some((BubbleKind::Waiting, _))) => self.pet.bubble = None,
            _ => {}
        }
    }

    /// One animation step: refresh the pose, advance the frame, walk.
    /// Returns how long to sleep and whether anything visible changed.
    pub(super) fn pet_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) -> (Duration, bool) {
        let now = Instant::now();
        self.pet_bind_partner();
        self.pet_care_window(window, cx);
        let had_bubble = self.pet.bubble.as_ref().map(|bubble| bubble.text.clone());
        let had_flair = self.pet.care.flair.map(|flair| flair.seq);
        let was_asleep = self.pet.care.asleep;
        if !self.pet.signals_current {
            self.pet_observe(window);
            self.pet.signals_current = true;
        }
        self.pet_waiting_bubble();
        if self.pet.beat.is_some_and(|(_, until)| until <= now) {
            self.pet.beat = None;
        }
        if self
            .pet
            .bubble
            .as_ref()
            .is_some_and(|bubble| bubble.until.is_some_and(|until| until <= now))
        {
            self.pet.bubble = None;
        }
        let mut signals = self.pet.signals;
        if let Some((beat, _)) = self.pet.beat {
            signals = signals.merge(beat.signals());
        }
        let state = pet::derive_state(signals);
        self.pet_care_tick(state, now, cx);
        let head = self.pet_pointer_head(window);
        self.pet_track_rub(head, now, cx);
        let hover_changed = self.pet_update_hover(window, now);
        if hover_changed {
            self.pet_layout_overlay(cx);
        }
        let fun_changed = self.pet_fun_tick(now, cx);
        // On the desktop the pet lives in a little world (ledges, gravity);
        // in the window it strolls along the pane's floor.
        let pose = if self.pet_world_active() {
            self.pet_world_step(state, now, cx)
        } else if self.has_routine() {
            self.pet_pane_performance(now,cx)
        } else {
            let activity = (state == PetState::Idle && !self.pet.care.asleep && self.pet.care.emote.is_none())
                .then(|| self.pet_activity_pose(now))
                .flatten();
            match activity {
                Some(pose) => Some(pose),
                None => self.pet_roam_step(state, now, window, cx).map(|row| super::pet_desktop::Pose {
                    row,
                    frames: None,
                    moving: true,
                    pace: 0.65,
                    hold: None,
                }),
            }
        };
        if !self.has_routine() && self.pet.bubble.as_ref().is_some_and(|b| b.kind == BubbleKind::Performance) {
            self.pet.bubble = None;
        }
        let physics = self.pet_physics_sample(None);
        let choreographed = physics.is_some();
        let shift = physics.map_or([0.; 2], |sample| sample.owner);
        let shifted = shift != self.pet.view.pair_shift;
        if shifted {
            self.pet.view.pair_shift = shift;
            self.pet_layout_overlay(cx);
        }
        let walking = pose.as_ref().is_some_and(|pose| pose.moving) || self.pet.world.moving;
        let row = pose.as_ref().map_or_else(|| self.pet.layout.state_row(state), |pose| pose.row);
        let frames = pose
            .as_ref()
            .and_then(|pose| pose.frames)
            .unwrap_or_else(|| self.pet.layout.frames_in_row(row, Some(state)))
            .max(1);
        let mut frame_ms = Duration::from_millis(self.pet.layout.frame_ms(frames));
        if let Some(pose) = &pose {
            // Petdex walk rows are only 8 frames a loop; stepping them faster while
            // moving keeps the feet in step with the glide.
            frame_ms = frame_ms.mul_f32(pose.pace);
        }
        let mut changed = walking || shifted || choreographed
            || fun_changed
            || hover_changed
            || had_flair != self.pet.care.flair.map(|flair| flair.seq)
            || was_asleep != self.pet.care.asleep;
        let standing = pose.is_none() && state == PetState::Idle;
        // A requested move plays even over the work pose.
        let emote = if pose.is_none() { self.pet_emote_frame(now) } else { None };
        if let Some((row, frame)) = emote {
            if row != self.pet.row || frame != self.pet.frame {
                changed = true;
            }
            self.pet.row = row;
            self.pet.frame = frame;
            self.pet.state = state;
            self.pet.frame_at = None;
            frame_ms = Duration::from_millis(self.pet.layout.frame_ms(self.pet.care.emote.map_or(1, |emote| emote.frames)) / 2);
        } else if standing {
            // Standing still: hold the first idle frame and blink now and then,
            // instead of looping the whole-body idle sway.
            let frame = if self.pet.care.asleep {
                // Asleep: eyes stay shut.
                self.pet.art.as_ref().and_then(|art| art.blink).map_or(0, |(_, closed)| closed)
            } else {
                self.pet_blink_frame(now)
            };
            if row != self.pet.row || state != self.pet.state || frame != self.pet.frame {
                changed = true;
            }
            self.pet.row = row;
            self.pet.state = state;
            self.pet.frame = frame;
            frame_ms = if self.pet.care.asleep { Duration::from_millis(400) } else { self.pet_next_blink_event(now) };
        } else if let Some(frame) = pose.as_ref().and_then(|pose| pose.hold) {
            changed |= row != self.pet.row || frame != self.pet.frame;
            self.pet.row = row;
            self.pet.frame = frame;
            self.pet.state = state;
        } else if row != self.pet.row || state != self.pet.state {
            self.pet.row = row;
            self.pet.state = state;
            self.pet.frame = 0;
            self.pet.frame_at = Some(now);
            changed = true;
        } else if self.pet.frame_at.is_none_or(|at| now.duration_since(at) >= frame_ms) {
            let next = (self.pet.frame + 1) % frames;
            changed |= next != self.pet.frame;
            self.pet.frame = next;
            // Advance the frame clock by exactly one frame (not to "now"), so
            // frames land evenly even though ticks arrive on a coarser grid;
            // resetting to now alternated 3- and 4-tick frames and the stride
            // visibly hitched. Resync only after a real stall.
            self.pet.frame_at = Some(match self.pet.frame_at {
                Some(at) if now.duration_since(at) < frame_ms * 2 => at + frame_ms,
                _ => now,
            });
        }
        self.pet_sync_frame_pump(walking, cx);
        let bubble = self.pet.bubble.as_ref().map(|bubble| bubble.text.clone());
        if bubble != had_bubble {
            changed = true;
            self.pet.view.pops += 1;
            self.pet_layout_overlay(cx);
        }
        let fast = self.pet_hover_passthrough(window, cx);
        let mut delay = if walking { WALK_TICK } else { frame_ms };
        if self.pet_world_active() && !walking {
            // Riding a window or watching the cursor needs a steady look.
            delay = delay.min(Duration::from_millis(60));
        }
        if let Some(fast) = fast {
            delay = delay.min(fast);
        }
        if head.is_some() {
            // Poll the pointer often enough to feel a head rub.
            delay = delay.min(Duration::from_millis(40));
        }
        if self.pet.view.drag_active() {
            changed = true;
        }
        let moving = self.pet_step_companions(now, window.scale_factor(), cx);
        if self.pet_companion_present() {
            delay = delay.min(Duration::from_millis(if moving {16} else {80}));
            changed |= !self.pet_world_active();
        }
        if choreographed {
            delay = delay.min(WALK_TICK);
        }
        (delay, changed)
    }

    fn pet_blink_frame(&mut self, now: Instant) -> u32 {
        let Some((rest, blink)) = self.pet.art.as_ref().and_then(|art| art.blink) else {
            return 0;
        };
        let eyes = &mut self.pet.eyes;
        if let Some(end) = eyes.closed_until {
            if now < end {
                return blink;
            }
            eyes.closed_until = None;
            // A quick double blink now and then reads as alive.
            eyes.next = Some(if eyes.double {
                eyes.double = false;
                now + Duration::from_millis(170)
            } else {
                now + Duration::from_millis(2500 + (eyes.rng.next() * 3800.) as u64)
            });
        }
        let next = *eyes
            .next
            .get_or_insert_with(|| now + Duration::from_millis(1500 + (eyes.rng.next() * 2500.) as u64));
        if now >= next {
            eyes.next = None;
            eyes.closed_until = Some(now + BLINK);
            if eyes.rng.next() < 0.22 {
                eyes.double = true;
            }
            return blink;
        }
        rest
    }

    /// Sleep until the eyes next open or close (bounded so hover and
    /// activity still get polled).
    fn pet_next_blink_event(&self, now: Instant) -> Duration {
        let eyes = &self.pet.eyes;
        eyes.closed_until
            .or(eyes.next)
            .map_or(Duration::from_millis(250), |at| at.saturating_duration_since(now))
            .clamp(Duration::from_millis(20), Duration::from_millis(250))
    }

    /// Run the animation clock only while a pet is on screen.
    pub(super) fn pet_sync_clock(&mut self, cx: &mut Context<Self>) {
        if !self.pet_visible() {
            self.pet.clock = None;
            return;
        }
        if self.pet.clock.is_some() {
            return;
        }
        let handle = self.window_handle;
        self.pet.clock = Some(cx.spawn(async move |view, cx| {
            let mut delay = Duration::from_millis(120);
            loop {
                cx.background_executor().timer(delay).await;
                let Ok(next) = handle.update(cx, |_, window, cx| {
                    view.update(cx, |this, cx| {
                        // Resume timer ticks if the overlay stopped receiving frames.
                        if this.pet.view.pump_alive(Instant::now()) {
                            return Duration::from_millis(100);
                        }
                        let (next, mut changed) = this.pet_tick(window, cx);
                        // A slow safety redraw: surfaces dropped by a lock screen or a
                        // display change come back even while she stands still.
                        if this.pet.redrawn.is_none_or(|at| at.elapsed() > Duration::from_secs(1)) {
                            changed = true;
                        }
                        if changed {
                            this.pet.redrawn = Some(Instant::now());
                            this.pet_repaint(cx);
                        }
                        next
                    })
                }) else {
                    break;
                };
                match next {
                    Ok(next) => delay = next,
                    Err(_) => break,
                }
            }
        }));
    }

    /// Repaint only the surface the pet is on.
    pub(super) fn pet_repaint(&mut self, cx: &mut Context<Self>) {
        if self.settings.display.pet.placement == PetPlacement::Desktop
            && self.pet.view.overlay.is_some()
        {
            self.pet_notify_overlay(cx);
            if self.pet.generate.open || self.settings_open {
                cx.notify();
            }
        } else {
            self.pane_pet.update(cx, |_, cx| cx.notify());
            if self.settings_open || self.pet.generate.open { cx.notify(); }
        }
    }

    /// Click on the pet or its bubble: go where the pet is pointing.
    pub(super) fn pet_activate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = self
            .pet
            .bubble
            .as_ref()
            .and_then(|bubble| bubble.session.clone())
            .or_else(|| {
                self.sessions
                    .iter()
                    .find(|(_, session)| !session.prompts.is_empty())
                    .map(|(key, _)| key.clone())
            });
        self.pet.unread = false;
        window.activate_window();
        if let Some(key) = target {
            self.pet_open_session(&key, window, cx);
        }
        if self
            .pet
            .bubble
            .as_ref()
            .is_some_and(|bubble| bubble.kind != BubbleKind::Waiting)
        {
            self.pet.bubble = None;
        }
        cx.notify();
    }

    fn pet_open_session(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.close_settings(window, cx);
        self.close_palette(window, cx);
        if let Some(tab) = self.workspace().and_then(|workspace| {
            workspace
                .tabs
                .iter()
                .find(|tab| tab.session.as_deref() == Some(key))
                .map(|tab| tab.id.clone())
        }) {
            self.select_tab(&tab, window, cx);
        } else {
            let profile = self
                .sessions
                .get(key)
                .map(|session| session.profile.clone())
                .unwrap_or_default();
            let title = self.session_title(key);
            if let Some(summary) = crate::session::Summary::from_wire(&json!({
                "id": key, "profile": profile, "title": title,
            })) {
                self.open_session(&summary, true, window, cx);
            }
        }
        if let Some(prompt) = self
            .sessions
            .get(key)
            .and_then(|session| session.prompts.keys().next().cloned())
        {
            self.show_questions(&prompt, cx);
        }
    }

    /// Progress events for generation are session-less broadcasts.
    pub(super) fn pet_event(&mut self, kind: &str, payload: &Value, cx: &mut Context<Self>) {
        match kind {
            "pet.generate.progress" => self.pet_draft_progress(payload, cx),
            "pet.hatch.progress" => self.pet_hatch_progress(payload, cx),
            _ => {}
        }
    }

    pub(super) fn pet_set_scale(&mut self, scale: f32, cx: &mut Context<Self>) {
        let scale = (scale * 100.).round() / 100.;
        let scale = scale.clamp(pet::MIN_SCALE, pet::MAX_SCALE);
        self.pet.meta.scale = scale;
        self.pet_call("pet.scale", json!({"scale": scale}), PetCall::Scale);
        cx.notify();
    }

    pub(super) fn pet_set_shown(&mut self, show: bool, cx: &mut Context<Self>) {
        self.settings.display.pet.show = show;
        if show { self.pet.redecode = true; } else { self.pet.hd.cancel(); }
        self.persist(cx);
        self.pet_sync_clock(cx);
        self.pet_sync_overlay(cx);
        cx.notify();
    }
}

/// Sheets already downloaded, so switching looks (outfits) is instant:
/// `<config>/HermesDesktopLite/pet-sheets/<slug>.bin` plus the layout and
/// revision as JSON beside it.
mod sheet_cache {
    use std::path::Path;

    use serde_json::Value;

    fn safe(slug: &str) -> String {
        slug.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect()
    }

    pub fn save(dir: &Path, slug: &str, mut payload: Value, bytes: &[u8]) {
        if std::fs::create_dir_all(dir).is_err() {
            return;
        }
        if let Some(map) = payload.as_object_mut() {
            map.remove("spritesheetBase64");
        }
        let name = safe(slug);
        let _ = std::fs::write(dir.join(format!("{name}.bin")), bytes);
        let _ = std::fs::write(dir.join(format!("{name}.json")), payload.to_string());
    }

    /// The cached payload alone, whatever its revision, when the image is there too.
    pub fn payload(dir: &Path, slug: &str) -> Option<Value> {
        let name = safe(slug);
        if !dir.join(format!("{name}.bin")).is_file() {
            return None;
        }
        serde_json::from_slice(&std::fs::read(dir.join(format!("{name}.json"))).ok()?).ok()
    }

    /// The cached payload (without the image) and bytes, if the revision matches.
    pub fn load(dir: &Path, slug: &str, revision: &str) -> Option<(Value, Vec<u8>)> {
        let name = safe(slug);
        let payload: Value = serde_json::from_slice(&std::fs::read(dir.join(format!("{name}.json"))).ok()?).ok()?;
        if revision.is_empty() || payload["spritesheetRevision"].as_str() != Some(revision) {
            return None;
        }
        Some((payload, std::fs::read(dir.join(format!("{name}.bin"))).ok()?))
    }
}
