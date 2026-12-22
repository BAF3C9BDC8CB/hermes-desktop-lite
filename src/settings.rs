use crate::i18n::text as tr;

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub address: String,
    pub gateway_mode: GatewayMode,
    pub device_id: String,
    pub independent_device_pointer: bool,
    pub control_panel: ControlPanelPreferences,
    #[serde(skip_serializing)]
    device_gateways: BTreeSet<String>,
    pub device_modes: BTreeMap<String, DeviceMode>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub desktop_relay_disabled: BTreeMap<String, BTreeSet<String>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub work_screens: BTreeMap<String, WorkPreferences>,
    pub remote_auth: Option<RemoteAuth>,
    pub saved_gateways: BTreeMap<String, SavedGateway>,
    pub workspaces: BTreeMap<String, Workspace>,
    // Like the desktop plugin, keep order and empty sections on this device.
    // Membership and names travel with each profile's hermes-bots metadata.
    #[serde(
        rename = "bot-sections-v1",
        deserialize_with = "read_bot_sections",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub bot_sections: Vec<BotSection>,
    pub display: DisplayPreferences,
    pub attachment_transport: AttachmentTransport,
    pub attachment_download: AttachmentDownload,
    pub voice_engine: crate::voice::VoiceEngine,
    pub voice_auto_speak: bool,
    pub voice_wake: BTreeSet<String>,
    pub window: Option<SavedWindow>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub clipboard_files: BTreeSet<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BotSection {
    pub id: String,
    pub name: String,
}

fn read_bot_sections<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Vec<BotSection>, D::Error> {
    let value = serde_json::Value::deserialize(de)?;
    let mut seen = BTreeSet::new();
    Ok(value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let id = row["id"].as_str()?.trim();
            let name = row["name"].as_str()?.trim();
            (!id.is_empty() && !name.is_empty() && seen.insert(id)).then(|| BotSection {
                id: id.into(),
                name: name.into(),
            })
        })
        .collect())
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceMode { Off, Ask, Always }

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScreenMode {
    #[default]
    Main,
    Smart,
    Work,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkPreferences {
    pub mode: ScreenMode,
    pub preview: bool,
    pub sync_skill: bool,
}

impl Default for WorkPreferences {
    fn default() -> Self {
        Self { mode: ScreenMode::Main, preview: true, sync_skill: true }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub struct ControlPanelPreferences {
    pub enabled: bool,
    transparency: u8,
}

impl Default for ControlPanelPreferences {
    fn default() -> Self {
        Self { enabled: true, transparency: 20 }
    }
}

impl ControlPanelPreferences {
    pub const MAX_TRANSPARENCY: u8 = 80;

    pub fn transparency(self) -> u8 {
        self.transparency.min(Self::MAX_TRANSPARENCY)
    }

    pub fn set_transparency(&mut self, value: u8) {
        self.transparency = value.min(Self::MAX_TRANSPARENCY);
    }

    #[cfg(windows)]
    pub fn alpha(self) -> u8 {
        ((255 * u16::from(100 - self.transparency()) + 50) / 100) as u8
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct SavedGateway {
    pub name: String,
    pub auth: RemoteAuth,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttachmentTransport {
    #[default]
    Auto,
    Base64,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttachmentDownload {
    #[default]
    Auto,
    Manual,
}

impl AttachmentTransport {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => tr("自动"),
            Self::Base64 => "Base64",
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GatewayMode {
    Local,
    Ssh,
    #[default]
    Remote,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteAuth {
    Password,
    Token,
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SavedWindow {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct DisplayPreferences {
    pub language: crate::i18n::Language,
    pub theme: String,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub theme_backgrounds: BTreeMap<String, BackgroundPreferences>,
    pub background: BackgroundPreferences,
    pub terminal_background: Option<BackgroundPreferences>,
    pub wallpaper_history: Vec<PathBuf>,
    pub message_size: u8,
    /// Animated theme effects (the winter theme's snow and frost).
    pub motion_effects: bool,
    /// How often the animated theme repaints while the window is active.
    pub motion_frame_rate: MotionFrameRate,
    pub turn_rail: bool,
    pub reasoning: ReasoningVisibility,
    /// Show `[HH:MM]` timestamps on message rows and `/history` (default off).
    pub timestamps: bool,
    pub sidebar_open: bool,
    pub sidebar_glass: bool,
    pub alert_prompts: bool,
    pub alert_replies: bool,
    sidebar_transparency: u8,
    pub sidebar_width: u16,
    pub file_list_width: Option<u16>,
    pub restore_session: bool,
    pub pet: PetPreferences,
}

/// Where the desktop pet lives. Which pet (and its size) is gateway state in
/// the default profile; everything here is this device's presentation.
#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PetPlacement {
    #[default]
    Window,
    Desktop,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PetPreferences {
    pub show: bool,
    pub placement: PetPlacement,
    pub roam: bool,
    pub bubbles: bool,
    /// Draw the pet from a sheet redrawn at twice the size by the local
    /// super-resolution model (off: the original, for pixel-art fans).
    pub hd: bool,
    /// Pet's top-left as a fraction of the conversation pane.
    pub window_spot: Option<[f32; 2]>,
    /// Pet window's top-left in screen coordinates.
    pub desktop_spot: Option<[f32; 2]>,
    /// Each pet's persona, needs, brain session and learned moves, by slug.
    pub souls: std::collections::BTreeMap<String, crate::pet_life::PetSoul>,
    /// Outfit pets (installed slugs) mapped to the pet whose soul they share.
    pub outfit_of: std::collections::BTreeMap<String, String>,
    /// The gateway's pets folder, as the brain's image paths showed it (empty:
    /// not seen yet; the default profile home is assumed).
    pub pets_root: String,
    /// The owner said no to (or removed) the bundled 小可酱: stop offering her.
    pub bundle_removed: bool,
    /// The pet (or look) this device chose. The gateway keeps one active pet
    /// for every client, so another computer picking its own pet must not
    /// swap this one. Empty: follow the gateway.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub mine: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pet_gateway: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    other_pet_gateways: BTreeMap<String, PetGatewayState>,
    pub brain: crate::pet_life::BrainPrefs,
    pub play: crate::pet_life::PlayPrefs,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct PetGatewayState {
    souls: BTreeMap<String, crate::pet_life::PetSoul>,
    outfit_of: BTreeMap<String, String>,
    pets_root: String,
    bundle_removed: bool,
    mine: String,
}

impl PetPreferences {
    fn select_gateway(&mut self, key: &str) -> bool {
        if self.pet_gateway.as_deref() == Some(key) {
            return false;
        }
        let Some(previous) = self.pet_gateway.replace(key.to_owned()) else {
            // Legacy settings belong to the gateway saved alongside them.
            return false;
        };
        let next = self.other_pet_gateways.remove(key).unwrap_or_default();
        self.other_pet_gateways.insert(previous, PetGatewayState {
            souls: std::mem::replace(&mut self.souls, next.souls),
            outfit_of: std::mem::replace(&mut self.outfit_of, next.outfit_of),
            pets_root: std::mem::replace(&mut self.pets_root, next.pets_root),
            bundle_removed: std::mem::replace(&mut self.bundle_removed, next.bundle_removed),
            mine: std::mem::replace(&mut self.mine, next.mine),
        });
        true
    }
}

impl Default for PetPreferences {
    fn default() -> Self {
        Self {
            show: true,
            placement: PetPlacement::Window,
            roam: true,
            bubbles: true,
            hd: true,
            window_spot: None,
            desktop_spot: None,
            souls: Default::default(),
            outfit_of: Default::default(),
            pets_root: String::new(),
            bundle_removed: false,
            mine: String::new(),
            pet_gateway: None,
            other_pet_gateways: BTreeMap::new(),
            brain: Default::default(),
            play: Default::default(),
        }
    }
}

impl Default for DisplayPreferences {
    fn default() -> Self {
        Self {
            language: Default::default(),
            theme: "default".to_owned(),
            theme_backgrounds: BTreeMap::new(),
            background: BackgroundPreferences::default(),
            terminal_background: None,
            wallpaper_history: Vec::new(),
            message_size: 13,
            motion_effects: true,
            motion_frame_rate: MotionFrameRate::default(),
            turn_rail: true,
            reasoning: ReasoningVisibility::Gateway,
            timestamps: false,
            sidebar_open: true,
            sidebar_glass: true,
            alert_prompts: true,
            alert_replies: false,
            sidebar_transparency: 6,
            sidebar_width: 237,
            file_list_width: None,
            restore_session: true,
            pet: PetPreferences::default(),
        }
    }
}

impl DisplayPreferences {
    pub const MAX_SIDEBAR_TRANSPARENCY: u8 = 25;

    pub fn sidebar_transparency(&self) -> u8 {
        self.sidebar_transparency
            .min(Self::MAX_SIDEBAR_TRANSPARENCY)
    }

    pub fn set_sidebar_transparency(&mut self, value: u8) {
        self.sidebar_transparency = value.min(Self::MAX_SIDEBAR_TRANSPARENCY);
    }

    pub fn background(&self) -> &BackgroundPreferences {
        self.background_for(&self.theme)
    }

    /// The background a theme shows, whether or not it is the active one.
    pub fn background_for(&self, theme: &str) -> &BackgroundPreferences {
        match theme {
            "terminal" => self
                .terminal_background
                .as_ref()
                .unwrap_or(&BackgroundPreferences::TERMINAL),
            "default" => &self.background,
            id => self
                .theme_backgrounds
                .get(id)
                .unwrap_or_else(|| BackgroundPreferences::for_theme(id)),
        }
    }

    pub fn background_mut(&mut self) -> &mut BackgroundPreferences {
        let theme = self.theme.clone();
        self.background_mut_for(&theme)
    }

    /// The background a theme shows, for changing, whether or not it is the
    /// active one.
    pub fn background_mut_for(&mut self, theme: &str) -> &mut BackgroundPreferences {
        match theme {
            "terminal" => self
                .terminal_background
                .get_or_insert(BackgroundPreferences::TERMINAL),
            "default" => &mut self.background,
            id => self
                .theme_backgrounds
                .entry(id.to_owned())
                .or_insert_with(|| BackgroundPreferences::for_theme(id).clone()),
        }
    }

    pub fn window_background(&self) -> gpui::WindowBackgroundAppearance {
        if cfg!(windows) && self.sidebar_glass {
            gpui::WindowBackgroundAppearance::Blurred
        } else if self.background().window_transparency() > 0 {
            gpui::WindowBackgroundAppearance::Transparent
        } else {
            gpui::WindowBackgroundAppearance::Opaque
        }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BackgroundPreferences {
    pub image: Option<PathBuf>,
    pub use_theme_image: bool,
    #[serde(default, deserialize_with = "crate::wallpapers::read_optional_builtin")]
    pub builtin_image: Option<crate::wallpapers::Builtin>,
    pub image_opacity: u8,
    pub window_transparency: u8,
}

impl Default for BackgroundPreferences {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl BackgroundPreferences {
    pub const DEFAULT: Self = Self {
        image: None,
        builtin_image: None,
        use_theme_image: false,
        image_opacity: 18,
        window_transparency: 0,
    };

    pub const TERMINAL: Self = Self {
        image: None,
        builtin_image: Some(crate::wallpapers::Builtin::BlueHour),
        use_theme_image: false,
        image_opacity: 15,
        window_transparency: 0,
    };

    const fn seasonal(image: crate::wallpapers::Builtin) -> Self {
        Self {
            image: None,
            builtin_image: Some(image),
            use_theme_image: false,
            image_opacity: if image.postal_scene() { 100 } else { 72 },
            window_transparency: 0,
        }
    }

    /// What a theme starts with before the user picks a background: the
    /// seasonal themes come with their own picture.
    pub fn for_theme(id: &str) -> &'static Self {
        use crate::wallpapers::Builtin;
        static PLAIN: BackgroundPreferences = BackgroundPreferences::DEFAULT;
        static WINTER: BackgroundPreferences = BackgroundPreferences::seasonal(Builtin::WinterPosterFull);
        static FROST: BackgroundPreferences = BackgroundPreferences::seasonal(Builtin::WinterWink);
        static SPRING: BackgroundPreferences = BackgroundPreferences::seasonal(Builtin::Spring);
        static SUMMER: BackgroundPreferences = BackgroundPreferences::seasonal(Builtin::Summer);
        static AUTUMN: BackgroundPreferences = BackgroundPreferences::seasonal(Builtin::Autumn);
        static KAWAII: BackgroundPreferences = BackgroundPreferences::seasonal(Builtin::Kawaii);
        static XIAOKE: BackgroundPreferences = BackgroundPreferences::seasonal(Builtin::Xiaoke);
        static ABYSS: BackgroundPreferences = BackgroundPreferences::seasonal(Builtin::Abyss);
        static CLOUD_POST: BackgroundPreferences = BackgroundPreferences::seasonal(Builtin::CloudPostDusk);
        match id {
            "winter" => &WINTER,
            "frost" => &FROST,
            "spring" => &SPRING,
            "summer" => &SUMMER,
            "autumn" => &AUTUMN,
            "kawaii" => &KAWAII,
            "xiaoke" => &XIAOKE,
            "abyss" => &ABYSS,
            "cloud-post" => &CLOUD_POST,
            _ => &PLAIN,
        }
    }

    pub fn image_opacity(&self) -> u8 {
        self.image_opacity.min(100)
    }

    pub fn window_transparency(&self) -> u8 {
        self.window_transparency.min(Self::MAX_WINDOW_TRANSPARENCY)
    }

    pub const MAX_WINDOW_TRANSPARENCY: u8 = 60;
}

/// Frame rate of animated themes in the active window. Each frame repaints
/// the whole window, so a higher rate costs more CPU and battery.
#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MotionFrameRate {
    Fps30,
    #[default]
    Fps60,
    /// Every display refresh (up to 120–144 Hz on fast screens).
    Display,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasoningVisibility {
    #[default]
    Gateway,
    Visible,
    Hidden,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoomReply {
    pub thread: String,
    pub author: String,
    pub quote: String,
}

/// The exact request is retained once uploads have finished. A retry must
/// never rebuild the manifest from files that may have changed on disk.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PendingRoomPost {
    pub id: String,
    pub key: String,
    pub files: Vec<PathBuf>,
    pub payload: serde_json::Value,
}

#[derive(Default, Serialize, Deserialize)]
pub struct RoomDraft {
    pub text: String,
    pub reply: Option<RoomReply>,
    pub pending: Option<PendingRoomPost>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Workspace {
    pub selected: Option<String>,
    pub active_tab: Option<String>,
    pub tabs: Vec<ChatTab>,
    pub closed_tabs: Vec<ChatTab>,
    pub drafts: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub draft_skills: BTreeMap<String, String>,
    pub draft_files: BTreeMap<String, Vec<PathBuf>>,
    pub draft_launch: BTreeMap<String, LaunchOptions>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub model_preferences: BTreeMap<String, ModelPreference>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub pinned_order: BTreeMap<String, Vec<String>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub session_title_colors:
        BTreeMap<String, BTreeMap<String, crate::session_colors::SessionTitleColor>>,
    pub cron_expanded: bool,
    /// 侧栏「任务看板」折叠菜单是否展开。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub kanban_expanded: bool,
    /// The sidebar shows the Agents tab instead of Conversations.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub sidebar_agents: bool,
    /// The last activity seen in each agent's Bot Chat and each group chat,
    /// so the sidebar can mark what is new.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub agent_seen: BTreeMap<String, f64>,
    /// Failed teammate deliveries hidden locally, never their message text.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub dismissed_deliveries: BTreeSet<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub room_seen: BTreeMap<String, u64>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub room_drafts: BTreeMap<String, RoomDraft>,
    pub pending_submissions: BTreeMap<String, Prepared>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub followups: BTreeMap<String, Vec<Prepared>>,
    pub pending_rewrites: BTreeMap<String, PendingRewrite>,
    pub bookmarks: Vec<MessageBookmark>,
    pub reading_positions: BTreeMap<String, ReadingPosition>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub collapsed_composer_status: BTreeSet<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub command_receipts:
        BTreeMap<String, BTreeMap<String, Vec<crate::command_receipt::CommandReceipt>>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub transcript_timings:
        BTreeMap<String, BTreeMap<String, crate::session_timing::TranscriptTimings>>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct PendingRewrite {
    pub request_id: String,
    pub row_id: u64,
    pub revision: Option<u64>,
    pub generation: u64,
    pub phase: RewritePhase,
    pub wire_text: String,
    pub deep: bool,
    #[serde(default)]
    pub image_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<StagedImage>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct StagedImage {
    pub path: String,
    pub mime: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RewritePhase {
    StageCanonical,
    StageLegacy,
    Cut,
    Send,
    Legacy,
    Review,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct MessageBookmark {
    pub profile: String,
    pub session: String,
    pub title: String,
    pub excerpt: String,
    pub anchor: ReadingAnchor,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct ReadingPosition {
    pub anchor: ReadingAnchor,
    pub turn: Option<ReadingAnchor>,
    pub offset: f32,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct ReadingAnchor {
    pub row: usize,
    pub stored_id: Option<u64>,
    pub signature: Option<[u8; 12]>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct DraftProject {
    pub id: String,
    pub primary_path: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ChatTab {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<DraftProject>,
    pub id: String,
    pub session: Option<String>,
    pub title: String,
    #[serde(default)]
    pub profile: String,
    /// 看板标签当前显示的看板 slug（`id` 以 `kanban:` 开头时有效）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board: Option<String>,
}

const ROOM_TAB: &str = "room:";
const KANBAN_TAB: &str = "kanban:";

impl ChatTab {
    pub fn display_title(&self) -> &str {
        if self.is_draft() && self.project.is_none() {
            tr("新会话")
        } else {
            &self.title
        }
    }

    /// A tab showing a gateway group chat rather than a session.
    pub fn room(id: &str, name: &str, profile: &str) -> Self {
        Self {
            project: None,
            id: format!("{ROOM_TAB}{id}"),
            session: None,
            title: name.to_owned(),
            profile: profile.to_owned(),
            board: None,
        }
    }

    /// A tab showing one Kanban board page.
    pub fn kanban(slug: &str, title: &str, profile: &str) -> Self {
        Self {
            project: None,
            id: format!("{KANBAN_TAB}{}", uuid::Uuid::new_v4()),
            session: None,
            title: title.to_owned(),
            profile: profile.to_owned(),
            board: Some(slug.to_owned()),
        }
    }

    pub fn room_id(&self) -> Option<&str> {
        self.id.strip_prefix(ROOM_TAB).filter(|_| self.session.is_none())
    }

    pub fn is_kanban(&self) -> bool {
        self.session.is_none()
            && self.room_id().is_none()
            && self.id.starts_with(KANBAN_TAB)
    }

    pub fn kanban_slug(&self) -> Option<&str> {
        self.is_kanban().then_some(self.board.as_deref()).flatten()
    }

    /// A tab the composer can type a new chat into.
    pub fn is_draft(&self) -> bool {
        self.session.is_none() && self.room_id().is_none() && !self.is_kanban()
    }

    pub fn draft() -> Self {
        Self {
            project: None,
            id: format!("draft:{}", uuid::Uuid::new_v4()),
            session: None,
            title: "新会话".into(),
            profile: String::new(),
            board: None,
        }
    }
}

impl Workspace {
    pub fn select_empty_draft(&mut self) {
        self.restore_tabs();
        let id = self
            .tabs
            .iter()
            .find(|tab| {
                tab.is_draft()
                    && tab.project.is_none()
                    && !self.drafts.contains_key(&tab.id)
                    && !self.draft_files.contains_key(&tab.id)
                    && !self.draft_launch.contains_key(&tab.id)
                    && !self.pending_submissions.contains_key(&tab.id)
            })
            .map(|tab| tab.id.clone())
            .unwrap_or_else(|| {
                let tab = ChatTab::draft();
                let id = tab.id.clone();
                self.tabs.push(tab);
                id
            });
        self.active_tab = Some(id);
        self.selected = None;
    }

    pub fn remember_closed(&mut self, tab: ChatTab) {
        if tab.is_kanban()
            || tab.session.is_some()
            || tab.room_id().is_some()
            || self.drafts.contains_key(&tab.id)
            || self.draft_files.contains_key(&tab.id)
            || self.draft_launch.contains_key(&tab.id)
            || self.pending_submissions.contains_key(&tab.id)
        {
            self.closed_tabs.retain(|closed| {
                closed.id != tab.id && (tab.session.is_none() || closed.session != tab.session)
            });
            self.closed_tabs.push(tab);
        }
    }

    pub fn restore_tabs(&mut self) {
        if self.tabs.is_empty() {
            let mut tab = ChatTab::draft();
            if let Some(session) = &self.selected {
                tab.session = Some(session.clone());
                tab.title = "会话".into();
            }
            self.tabs.push(tab);
        }
        if self.drafts.contains_key("") || self.pending_submissions.contains_key("") {
            let index = self
                .tabs
                .iter()
                .position(ChatTab::is_draft)
                .unwrap_or_else(|| {
                    self.tabs.push(ChatTab::draft());
                    self.tabs.len() - 1
                });
            let id = self.tabs[index].id.clone();
            if let Some(text) = self.drafts.remove("") {
                self.drafts.insert(id.clone(), text);
            }
            if let Some(prepared) = self.pending_submissions.remove("") {
                self.pending_submissions.insert(id, prepared);
            }
        }
        let active = self
            .active_tab
            .as_deref()
            .and_then(|id| self.tabs.iter().find(|tab| tab.id == id))
            .or_else(|| self.tabs.iter().find(|tab| tab.session == self.selected))
            .unwrap_or(&self.tabs[0]);
        self.selected = active.session.clone();
        self.active_tab = Some(active.id.clone());
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Prepared {
    pub id: String,
    pub text: String,
    pub legacy: bool,
    #[serde(default)]
    pub launch: LaunchOptions,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<PathBuf>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub file_refs: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pictures: BTreeMap<usize, StagedImage>,
    #[serde(skip)]
    pub picture_urls: BTreeMap<usize, gpui::SharedString>,
    #[serde(default)]
    pub staging: bool,
    #[serde(default)]
    pub queued: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skill: Option<SkillSubmission>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct SkillSubmission {
    pub name: String,
    pub argument: String,
    #[serde(default)]
    pub prompt: Option<String>,
}

impl Prepared {
    pub fn wire_text(&self) -> String {
        let caption = self
            .skill
            .as_ref()
            .and_then(|skill| skill.prompt.as_deref())
            .unwrap_or(&self.text);
        self.with_references(caption)
    }

    pub fn display_text(&self) -> String {
        self.with_references(&self.text)
    }

    fn with_references(&self, caption: &str) -> String {
        let mut text = self
            .file_refs
            .iter()
            .filter(|reference| reference.starts_with("@file:"))
            .cloned()
            .collect::<Vec<_>>()
            .join("\n");
        if !caption.trim().is_empty() {
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            text.push_str(caption);
        }
        for image in self
            .file_refs
            .iter()
            .filter(|reference| reference.starts_with("@image:"))
        {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(image);
        }
        text
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LaunchOptions {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    pub model: Option<ModelChoice>,
    pub effort: Option<String>,
    pub speed: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ModelChoice {
    pub id: String,
    pub provider: String,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelPreference {
    pub favorite: bool,
    pub effort: Option<String>,
    pub speed: Option<String>,
}

impl Settings {
    pub fn select_pet_gateway(&mut self) -> bool {
        let key = self.workspace_key().to_owned();
        if key.is_empty() {
            return false;
        }
        self.display.pet.select_gateway(&key)
    }

    pub fn workspace_key(&self) -> &str {
        match self.gateway_mode {
            GatewayMode::Local => "local",
            GatewayMode::Remote | GatewayMode::Ssh => &self.address,
        }
    }

    pub fn suggested_auth(&self) -> RemoteAuth {
        if let Some(auth) = self.remote_auth {
            return auth;
        }
        if !self.address.is_empty()
            && Self::saved_token(&self.address).is_ok_and(|value| !value.is_empty())
        {
            return RemoteAuth::Token;
        }
        let official = dirs::config_dir()
            .map(|base| base.join("Hermes").join("connection.json"))
            .and_then(|path| fs::read(path).ok())
            .and_then(|data| serde_json::from_slice::<serde_json::Value>(&data).ok());
        if official.is_some_and(|entry| {
            entry["mode"] == "remote" && entry["remote"]["authMode"] == "token"
        }) {
            RemoteAuth::Token
        } else {
            RemoteAuth::Password
        }
    }

    pub fn saved_token(address: &str) -> Result<String> {
        match Self::credential(address)?.get_password() {
            Ok(token) => Ok(token),
            Err(keyring::Error::NoEntry) => Ok(String::new()),
            Err(error) => Err(error.into()),
        }
    }

    pub fn suggested_address(&self) -> String {
        if !self.address.is_empty() {
            return self.address.clone();
        }
        let Some(path) = dirs::config_dir().map(|base| base.join("Hermes").join("connection.json"))
        else {
            return String::new();
        };
        let config: Option<serde_json::Value> = fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok());
        config
            .filter(|value| value["mode"] == "remote")
            .and_then(|value| value["remote"]["url"].as_str().map(String::from))
            .unwrap_or_default()
    }
    pub fn config_dir() -> Result<PathBuf> {
        Ok(dirs::config_dir()
            .context(tr("无法定位应用配置目录"))?
            .join("HermesDesktopLite"))
    }

    fn path() -> Result<PathBuf> {
        Ok(Self::config_dir()?.join("settings.json"))
    }

    pub fn load() -> Result<Self> {
        match fs::read(Self::path()?) {
            Ok(data) => {
                let mut settings: Self = serde_json::from_slice(&data).context(tr("无法读取应用配置"))?;
                if !settings.address.is_empty() && !settings.saved_gateways.contains_key(&settings.address) {
                    let saved = SavedGateway { name: String::new(), auth: settings.suggested_auth() };
                    settings.saved_gateways.insert(settings.address.clone(), saved);
                }
                for url in std::mem::take(&mut settings.device_gateways) {
                    settings.device_modes.entry(url).or_insert(DeviceMode::Ask);
                }
                Ok(settings)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error.into()),
        }
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::path()?;
        fs::create_dir_all(path.parent().context(tr("无法定位应用配置目录"))?)?;
        let temp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
        fs::write(&temp, serde_json::to_vec(self)?)?;
        if let Err(error) = fs::rename(&temp, path) {
            let _ = fs::remove_file(temp);
            return Err(error.into());
        }
        Ok(())
    }

    pub fn credential(address: &str) -> Result<keyring::Entry> {
        Ok(keyring::Entry::new("Hermes Desktop Lite", address)?)
    }
}

#[cfg(test)]
mod appearance_tests {
    use super::*;
    #[test]
    fn work_screen_preferences_discard_previous_turn_geometry() {
        let prefs: WorkPreferences = serde_json::from_str(
            r#"{"mode":"smart","preview":false,"preview_bounds":[320,150,1100,710]}"#,
        ).unwrap();
        let saved = serde_json::to_value(prefs).unwrap();
        assert!(saved.get("preview_bounds").is_none());
        assert_eq!(saved["mode"], "smart");
        assert_eq!(saved["preview"], false);
    }

    #[test]
    fn terminal_changes_preserve_the_custom_background_from_an_existing_config() {
        let mut settings: DisplayPreferences = serde_json::from_str(
            r#"{"background":{"image":"wallpaper.jpg","image_opacity":27,"window_transparency":13}}"#,
        )
        .unwrap();
        assert_eq!(settings.theme, "default");
        settings.theme = "terminal".into();
        assert_eq!(settings.background().image_opacity(), 15);
        settings.background_mut().image_opacity = 42;
        settings.theme = "pink".into();
        assert_eq!(settings.background().image_opacity(), 18);
        settings.background_mut().image_opacity = 31;
        settings.theme = "default".into();
        assert_eq!(settings.background().image_opacity(), 27);
        assert_eq!(settings.background().window_transparency(), 13);
        let saved = serde_json::to_string(&settings).unwrap();
        let mut restored: DisplayPreferences = serde_json::from_str(&saved).unwrap();
        restored.theme = "terminal".into();
        assert_eq!(restored.background().image_opacity(), 42);
        restored.theme = "pink".into();
        assert_eq!(restored.background().image_opacity(), 31);
    }

    #[test]
    fn kanban_tabs_are_neither_drafts_nor_rooms_and_keep_their_board() {
        let tab = ChatTab::kanban("love-prompts", "恋爱话术提示词工程", "default");
        assert!(tab.is_kanban());
        assert!(!tab.is_draft());
        assert!(tab.room_id().is_none());
        assert_eq!(tab.kanban_slug(), Some("love-prompts"));
        assert_eq!(tab.display_title(), "恋爱话术提示词工程");
        let saved = serde_json::to_string(&tab).unwrap();
        let restored: ChatTab = serde_json::from_str(&saved).unwrap();
        assert!(restored.is_kanban());
        assert_eq!(restored.kanban_slug(), Some("love-prompts"));
        assert_eq!(restored.title, "恋爱话术提示词工程");
        // 旧配置里没有 board 字段的草稿/会话标签仍正常解析。
        let draft = ChatTab::draft();
        let mut legacy = serde_json::to_value(&draft).unwrap();
        legacy.as_object_mut().unwrap().remove("board");
        let legacy: ChatTab = serde_json::from_value(legacy).unwrap();
        assert!(legacy.is_draft());
        assert!(!legacy.is_kanban());
    }
}
