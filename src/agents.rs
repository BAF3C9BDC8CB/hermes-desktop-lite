//! Agents (Bot Chat) and group chats, over the official gateway's
//! `profiles.*` and `groups.*` RPCs.
//!
//! An agent is a profile. Its one long-running conversation is the session
//! titled exactly "Bot Chat" on that profile (the gateway's title index makes
//! that a registry, and `profiles.list` reports it as `canonical_session`).
//! As on the official desktop, every profile on the gateway is an agent; the
//! default one shows as "Hermes". `ui_meta["hermes-bots"]` in `profile.yaml`
//! holds its appearance and roster preferences. Lite never writes it just
//! for opening a chat.
//! (A gateway turns on agent-to-agent messaging once any profile carries it.)
//!
//! The mention rules and the identification note follow the official desktop's
//! Bot Mode plugin (MIT, © 2026 Nous Research; see THIRD_PARTY_NOTICES.md), so
//! an agent reads the same note from either client.

use crate::i18n::text as tr;

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use base64::Engine as _;
use gpui::{AppContext as _, Context, RenderImage, SharedString, Task, Window};
use serde_json::{Map, Value, json};

use crate::session::{Summary, string};
use crate::settings::{PendingRoomPost, RoomDraft, RoomReply};

use super::agent_config::{AgentConfig, ModelConfirmation};
use super::group_files::{Download, Previews, RoomFile, RoomPost};
use super::{Call, Desktop, rpc_error};

#[path = "agent_deliveries.rs"]
pub(super) mod deliveries;
#[path = "agent_duplicate.rs"]
mod duplicate;
#[path = "agent_roster.rs"]
pub(super) mod roster;

pub(super) const BOT_CHAT_TITLE: &str = "Bot Chat";
const META_KEY: &str = "hermes-bots";
pub(super) const MIN_MEMBERS: usize = 2;
pub(super) const MAX_MEMBERS: usize = 6;
const LOG_PAGE: u64 = 200;
const AVATAR_SIZE: u32 = 96;

/// Swatches for an agent without a picture; also offered in the editor.
pub(super) const COLORS: [u32; 8] = [
    0x3e7bd6, 0x3e8e83, 0x8a5cc2, 0xc2603e, 0xb08a1c, 0xc24a7a, 0x4a6b8a, 0x5c8a3e,
];

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Agent {
    pub name: String,
    pub title: String,
    pub description: String,
    pub display_name: String,
    pub color: Option<u32>,
    /// The profile carries `ui_meta["hermes-bots"]` (made or edited as an agent).
    pub enlisted: bool,
    /// Left out of the agent lists; it keeps working and can still be @-tagged.
    pub hidden: bool,
    pub is_default: bool,
    pub has_avatar: bool,
    pub model: String,
    pub provider: String,
    /// The Bot Chat's registry id and its live compression tip.
    pub chat: Option<String>,
    pub chat_tip: Option<String>,
    pub preview: String,
    pub last_active: f64,
    // Separate from the Bot Chat timestamp used for unread markers.
    latest_session_at: f64,
    latest_preview: String,
    pub previous_names: Vec<String>,
    pub working: bool,
    meta: Map<String, Value>,
    meta_revision: Option<u64>,
}

impl Agent {
    pub fn from_wire(row: &Value, now: f64) -> Option<Self> {
        let name = string(row, "name").trim();
        if name.is_empty() {
            return None;
        }
        let meta = row["ui_meta"][META_KEY].as_object().cloned();
        let enlisted = meta.is_some();
        let meta = meta.unwrap_or_default();
        let text = |key: &str| {
            meta.get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_owned()
        };
        let display_name = string(row, "display_name").trim().to_owned();
        let title = Some(text("title"))
            .filter(|title| !title.is_empty())
            .or_else(|| Some(display_name.clone()).filter(|title| !title.is_empty()))
            .unwrap_or_else(|| {
                if row["is_default"] == true && name == "default" {
                    "Hermes".to_owned()
                } else {
                    name.to_owned()
                }
            });
        let description = Some(text("description"))
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| string(row, "description").trim().to_owned());
        let canonical = &row["canonical_session"];
        let chat = Some(string(canonical, "id").to_owned()).filter(|id| !id.is_empty());
        let chat_tip =
            Some(string(canonical, "resolved_id").to_owned()).filter(|id| !id.is_empty());
        let (preview, last_active) = if chat.is_some() {
            (
                string(canonical, "preview").to_owned(),
                canonical["last_active"].as_f64().unwrap_or_default(),
            )
        } else {
            (String::new(), 0.)
        };
        let worker_active = row["worker_session"]["last_active"]
            .as_f64()
            .unwrap_or_default();
        Some(Self {
            name: name.to_owned(),
            title,
            description,
            display_name,
            color: meta
                .get("color")
                .and_then(Value::as_str)
                .and_then(parse_color),
            enlisted,
            // The pet's brain is hidden until someone shows it: it is not
            // an agent to chat with.
            hidden: match meta.get("hidden") {
                Some(Value::Bool(hidden)) => *hidden,
                _ => name == crate::pet::BRAIN_PROFILE,
            },
            is_default: row["is_default"] == true,
            has_avatar: row["has_avatar"] == true,
            model: string(row, "model").trim().to_owned(),
            provider: string(row, "provider").to_owned(),
            chat,
            chat_tip,
            preview,
            last_active,
            latest_session_at: last_active.max(
                row["last_session"]["last_active"]
                    .as_f64()
                    .unwrap_or_default(),
            ),
            latest_preview: string(&row["last_session"], "preview").to_owned(),
            previous_names: row["previous_names"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
            // Workers heartbeat at least once a minute while they run.
            working: worker_active > 0. && now - worker_active < 90.,
            meta_revision: row["ui_meta_revisions"]
                .as_object()
                .map(|_| row["ui_meta_revisions"][META_KEY].as_u64().unwrap_or(0)),
            meta,
        })
    }

    /// Colour for the initials badge: the agent's own, else one from its name.
    pub fn swatch(&self) -> u32 {
        self.color.unwrap_or_else(|| {
            let hash = self.name.bytes().fold(0u32, |hash, byte| {
                hash.wrapping_mul(31).wrapping_add(byte.into())
            });
            COLORS[hash as usize % COLORS.len()]
        })
    }

    pub fn initial(&self) -> String {
        self.title
            .chars()
            .find(|c| !c.is_whitespace())
            .map(|c| c.to_uppercase().collect())
            .unwrap_or_else(|| "?".into())
    }

    pub fn is_chat(&self, id: &str) -> bool {
        self.chat.as_deref() == Some(id) || self.chat_tip.as_deref() == Some(id)
    }

    /// The `ui_meta` patch that writes `fields` over this agent's block.
    fn meta_patch(&self, fields: Map<String, Value>) -> Value {
        let mut block = self.meta.clone();
        block.remove("image");
        for (key, value) in fields {
            if value.is_null() {
                block.remove(&key);
            } else {
                block.insert(key, value);
            }
        }
        if !block.contains_key("created") {
            block.insert(
                "created".into(),
                json!(chrono::Utc::now().timestamp_millis()),
            );
        }
        if !block.contains_key("title") {
            block.insert("title".into(), json!(self.title));
        }
        self.meta_request(block)
    }

    fn meta_request(&self, block: Map<String, Value>) -> Value {
        let mut patch = json!({"name": self.name, "ui_meta": {META_KEY: block}});
        if let Some(revision) = self.meta_revision {
            patch["ui_meta_expected_revisions"] = json!({META_KEY: revision});
        }
        patch
    }
}

fn parse_color(value: &str) -> Option<u32> {
    u32::from_str_radix(value.trim().trim_start_matches('#'), 16)
        .ok()
        .filter(|_| value.trim().trim_start_matches('#').len() == 6)
}

pub(super) fn color_text(color: u32) -> String {
    format!("#{color:06x}")
}

/// The handle `message_agent` resolves: `hermes` for the default profile
/// unless a real profile already holds that name.
pub(super) fn handle(name: &str, hermes_taken: bool) -> String {
    if name.trim().eq_ignore_ascii_case("default") && !hermes_taken {
        "hermes".into()
    } else {
        name.to_owned()
    }
}

pub(super) fn hermes_taken(roster: &[Agent]) -> bool {
    roster.iter().any(|agent| agent.name == "hermes")
}

/// Mention forms of a friendly name: a slug and a squashed form, ASCII only.
pub(super) fn name_forms(value: &str) -> Vec<String> {
    let name = value.trim().to_lowercase();
    if name.is_empty() {
        return Vec::new();
    }
    let allowed = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    let mut slug = String::new();
    for c in name.chars() {
        if allowed(c) {
            slug.push(c);
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches('-').to_owned();
    let collapsed: String = name.chars().filter(|c| allowed(*c)).collect();
    let mut forms = Vec::new();
    for form in [slug, collapsed] {
        if valid_form(&form)
            && !["all", "everyone", "user", "default", "hermes"].contains(&form.as_str())
            && !forms.contains(&form)
        {
            forms.push(form);
        }
    }
    forms
}

fn valid_form(form: &str) -> bool {
    form.chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric())
        && form
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// The tag autocomplete inserts: a friendly-name slug, else the handle.
pub(super) fn mention_tag(agent: &Agent, hermes_taken: bool) -> String {
    [agent.title.as_str(), agent.display_name.as_str()]
        .into_iter()
        .flat_map(name_forms)
        .next()
        .unwrap_or_else(|| handle(&agent.name, hermes_taken).to_lowercase())
}

fn strip_code(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("```") {
        out.push_str(&rest[..start]);
        match rest[start + 3..].find("```") {
            Some(end) => {
                out.push(' ');
                rest = &rest[start + 3 + end + 3..];
            }
            None => {
                rest = &rest[start..];
                break;
            }
        }
    }
    out.push_str(rest);
    let mut result = String::with_capacity(out.len());
    let mut chars = out.split('\n').peekable();
    while let Some(line) = chars.next() {
        let mut inside = false;
        let mut piece = String::new();
        for (index, part) in line.split('`').enumerate() {
            if index > 0 {
                inside = !inside;
            }
            if inside {
                piece.push(' ');
            } else {
                piece.push_str(part);
            }
        }
        // An unclosed backtick keeps the rest of the line as prose.
        if inside && line.matches('`').count() % 2 == 1 {
            piece = line.to_owned();
        }
        result.push_str(&piece);
        if chars.peek().is_some() {
            result.push('\n');
        }
    }
    result
}

/// The `@tokens` in prose, lowercased, in order.
fn mention_tokens(text: &str) -> Vec<String> {
    let prose = strip_code(text);
    let mut tokens = Vec::new();
    let bytes: Vec<char> = prose.chars().collect();
    for (index, c) in bytes.iter().enumerate() {
        if *c != '@' || (index > 0 && !bytes[index - 1].is_whitespace()) {
            continue;
        }
        let token: String = bytes[index + 1..]
            .iter()
            .take_while(|c| c.is_ascii_alphanumeric() || **c == '_' || **c == '-')
            .collect();
        if token
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
        {
            tokens.push(token.to_lowercase());
        }
    }
    tokens
}

/// The agents a message tags, skipping the one it is addressed to.
pub(super) fn resolve_mentions<'a>(
    text: &str,
    roster: &'a [Agent],
    active: Option<&str>,
) -> Vec<&'a Agent> {
    let taken = hermes_taken(roster);
    let mut by_form: HashMap<String, Option<usize>> = HashMap::new();
    for (index, agent) in roster.iter().enumerate() {
        if Some(agent.name.as_str()) == active {
            continue;
        }
        let mut forms = vec![
            handle(&agent.name, taken).to_lowercase(),
            agent.name.to_lowercase(),
        ];
        forms.extend(name_forms(&agent.title));
        forms.extend(name_forms(&agent.display_name));
        forms.sort();
        forms.dedup();
        for form in forms.into_iter().filter(|form| valid_form(form)) {
            match by_form.get(&form) {
                Some(Some(existing)) if *existing != index => {
                    by_form.insert(form, None);
                }
                Some(_) => {}
                None => {
                    by_form.insert(form, Some(index));
                }
            }
        }
    }
    // Earlier names fill gaps only; a live name always wins.
    for (index, agent) in roster.iter().enumerate() {
        if Some(agent.name.as_str()) == active {
            continue;
        }
        for name in &agent.previous_names {
            for form in name_forms(name) {
                by_form.entry(form).or_insert(Some(index));
            }
        }
    }
    let mut seen = HashSet::new();
    mention_tokens(text)
        .into_iter()
        .filter_map(|token| by_form.get(&token).copied().flatten())
        .filter(|index| seen.insert(*index))
        .map(|index| &roster[index])
        .collect()
}

/// Text appended to a message that tags agents, so the agent receiving it
/// knows who each tag means and reaches them with its own `message_agent`.
pub(super) fn mention_note(mentioned: &[&Agent], hermes_taken: bool) -> Option<String> {
    if mentioned.is_empty() {
        return None;
    }
    let lines: Vec<_> = mentioned
        .iter()
        .map(|agent| {
            let handle = handle(&agent.name, hermes_taken);
            let title = if agent.enlisted || !agent.display_name.is_empty() {
                format!(" (\"{}\")", agent.title)
            } else {
                String::new()
            };
            format!("@{handle} = agent profile \"{}\"{title}", agent.name)
        })
        .collect();
    Some(format!(
        "\n\n[@mentions resolved from the Bot Mode roster — the user is referring to: {}. If they want one of these agents contacted, compose your own message and send it with your message_agent tool (agents on other connected machines are reachable too — the Desktop relays it); never forward the user\u{2019}s text verbatim. If this session has no message_agent tool, agent messaging is unavailable here — say so.]",
        lines.join("; ")
    ))
}

/// Profile names the gateway accepts for a new profile.
pub(super) fn valid_profile_name(name: &str) -> bool {
    let name = name.trim();
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        && name != "default"
}

// ── Group chats ─────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Member {
    pub wire: Value,
    pub member_id: String,
    pub profile: String,
    pub handle: String,
    pub display_name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Room {
    pub id: String,
    pub name: String,
    pub members: Vec<Member>,
    pub revision: Option<u64>,
    pub latest_seq: u64,
    pub updated_at: f64,
}

impl Room {
    pub fn from_wire(row: &Value) -> Option<Self> {
        let id = string(row, "room_id");
        if id.is_empty() {
            return None;
        }
        Some(Self {
            id: id.to_owned(),
            name: string(row, "name").to_owned(),
            members: row["members"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|member| Member {
                    wire: member.clone(),
                    member_id: string(member, "member_id").to_owned(),
                    profile: string(member, "profile").to_owned(),
                    handle: string(member, "handle").to_owned(),
                    display_name: string(member, "display_name").to_owned(),
                })
                .collect(),
            revision: row["revision"].as_u64(),
            latest_seq: row["latest_seq"].as_u64().unwrap_or_default(),
            updated_at: row["updated_at"].as_f64().unwrap_or_default(),
        })
    }

    pub fn member_label(&self, id: &str) -> Option<String> {
        self.members
            .iter()
            .find(|member| member.member_id == id || member.profile == id)
            .map(|member| {
                if member.display_name.is_empty() {
                    format!("@{}", member.handle)
                } else {
                    member.display_name.clone()
                }
            })
    }
}

/// What a room log line shows.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Line {
    User(String),
    Member {
        member: String,
        text: String,
    },
    /// A quiet status line: a turn starting, failing, the room renamed…
    Status(String),
    /// The discussion hit the gateway's round or message cap and waits.
    Paused,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct RoomEvent {
    pub scheduled: Option<String>,
    pub round: Option<u64>,
    pub files: Vec<RoomFile>,
    pub seq: u64,
    pub kind: String,
    pub line: Option<Line>,
    pub member: String,
    pub event_id: String,
    pub thread: String,
    /// The user message a member turn, cap or Continue belongs to.
    pub discussion: String,
    pub status: String,
    /// `turn.tools`: the tools a member's reply used, as the gateway
    /// recorded them (names and outcomes only, never arguments or results).
    pub tools: Option<RoomTools>,
}

/// The gateway's tool record for one member message (`turn.tools`).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct RoomTools {
    /// The `message.member` event these tools belong to.
    pub message: String,
    pub records: Vec<RoomToolRecord>,
    /// Calls past the gateway's record cap, counted but not named.
    pub omitted: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct RoomToolRecord {
    pub name: String,
    pub failed: bool,
    pub duration: Option<u64>,
}

impl RoomTools {
    fn from_wire(payload: &Value) -> Option<Self> {
        let message = string(payload, "message_event_id");
        if message.is_empty() {
            return None;
        }
        let records = payload["tools"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|record| {
                let name = string(record, "name");
                (!name.is_empty()).then(|| RoomToolRecord {
                    name: name.to_owned(),
                    failed: string(record, "status") == "error",
                    duration: crate::session_timing::tool_duration(record),
                })
            })
            .collect::<Vec<_>>();
        let omitted = payload["omitted"].as_u64().unwrap_or(0);
        (!records.is_empty() || omitted > 0).then(|| Self {
            message: message.to_owned(),
            records,
            omitted,
        })
    }
}

/// A member identifies the discussion explicitly. A further user post in the
/// same thread has no parent id, so show the thread opener as context.
pub(super) fn room_quotes(events: &[RoomEvent]) -> HashMap<u64, &RoomEvent> {
    let mut discussions = HashMap::new();
    let mut roots = HashMap::new();
    let mut quotes = HashMap::new();
    for event in events {
        if event.kind == "message.user" {
            if !event.thread.is_empty() {
                if let Some(root) = roots.get(event.thread.as_str()) {
                    quotes.insert(event.seq, *root);
                }
                roots.entry(event.thread.as_str()).or_insert(event);
            }
            if !event.event_id.is_empty() {
                discussions.insert(event.event_id.as_str(), event);
            }
        } else if event.kind == "message.member"
            && let Some(parent) = discussions.get(event.discussion.as_str())
        {
            quotes.insert(event.seq, *parent);
        }
    }
    quotes
}

impl PendingRoomPost {
    fn matches_receipt(&self, response: &Value) -> bool {
        response["client_event_id"].as_str() == Some(self.id.as_str())
            && response
                .get("accepted")
                .is_none_or(|accepted| accepted.as_bool() == Some(true))
    }

    fn logged(&self, events: &[RoomEvent]) -> bool {
        use sha2::{Digest, Sha256};
        // gateway.hosted_rooms.user_event_id uses a server-owned namespace.
        let digest: String = Sha256::digest(self.id.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let id = format!("user:{digest}");
        events
            .iter()
            .any(|e| e.kind == "message.user" && e.event_id == id)
    }

    pub(super) fn request(&self, room: &str) -> Value {
        json!({"room_id":room,"event_id":self.id,"payload":self.payload})
    }
}

impl RoomEvent {
    pub fn reply(&self) -> Option<RoomReply> {
        let (author, text) = match self.line.as_ref()? {
            Line::User(text) => (
                self.scheduled
                    .clone()
                    .unwrap_or_else(|| tr("你").to_owned()),
                text,
            ),
            Line::Member { member, text } => (member.clone(), text),
            _ => return None,
        };
        let quote = text
            .trim()
            .lines()
            .next()
            .or_else(|| self.files.first().map(|f| f.name.as_str()))?
            .chars()
            .take(160)
            .collect();
        (!self.thread.is_empty()).then(|| RoomReply {
            thread: self.thread.clone(),
            author,
            quote,
        })
    }

    pub fn from_wire(event: &Value, room: Option<&Room>) -> Option<Self> {
        let seq = event["seq"].as_u64()?;
        let kind = string(event, "kind").to_owned();
        let payload = &event["payload"];
        let actor = &event["actor"];
        let actor_id = string(actor, "id");
        let scheduled = (kind == "message.user"
            && actor["kind"] == "user"
            && (actor_id.starts_with("cron:") || actor_id.starts_with("cron-notice:")))
        .then(|| {
            actor["display_name"]
                .as_str()
                .filter(|name| !name.is_empty())
                .unwrap_or(actor_id)
                .to_owned()
        });
        let member = Some(string(payload, "member_id"))
            .filter(|id| !id.is_empty())
            .or_else(|| Some(string(actor, "id")).filter(|id| !id.is_empty()))
            .unwrap_or_default()
            .to_owned();
        let who = || {
            room.and_then(|room| room.member_label(&member))
                .or_else(|| {
                    Some(string(actor, "display_name").to_owned()).filter(|n| !n.is_empty())
                })
                .unwrap_or_else(|| member.clone())
        };
        let names = |key: &str| {
            payload[key]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter_map(|id| room.and_then(|room| room.member_label(id)))
                .collect::<Vec<_>>()
                .join(tr("、"))
        };
        let status = string(payload, "status").to_owned();
        let line = match kind.as_str() {
            "message.user" => Some(Line::User(string(payload, "text").to_owned())),
            "message.member" => Some(Line::Member {
                member: who(),
                text: string(payload, "text").to_owned(),
            }),
            "turn.started" => Some(Line::Status(crate::i18n::format_text!(
                "{} 正在回复…",
                "{} is replying…",
                who()
            ))),
            "turn.failed" => Some(Line::Status(crate::i18n::format_text!(
                "{} 回复失败：{}",
                "{} failed: {}",
                who(),
                failure_text(&payload["error"])
            ))),
            "turn.cancelled" => Some(Line::Status(crate::i18n::format_text!(
                "{} 的回复已停止",
                "{}'s reply was stopped",
                who()
            ))),
            "member.unavailable" => Some(Line::Status(crate::i18n::format_text!(
                "{} 暂时不可用",
                "{} is unavailable",
                who()
            ))),
            "room.created" => Some(Line::Status(tr("群聊已创建").to_owned())),
            "room.renamed" => Some(Line::Status(crate::i18n::format_text!(
                "群聊改名为「{}」",
                "Group renamed to \"{}\"",
                string(payload, "name")
            ))),
            "room.members_changed" => Some(Line::Status(tr("成员已更新").to_owned())),
            "room.stop_requested" => Some(Line::Status(tr("已请求停止").to_owned())),
            "room.activity" if status == "bounded" => Some(Line::Paused),
            "room.continued" => Some(Line::Status(tr("已继续").to_owned())),
            "room.context_set" => Some(Line::Status(tr("群聊设置已更新").to_owned())),
            "room.routed" => Some(Line::Status(if payload["fallback"] == true {
                tr("无法确定由谁回答，所以所有人都会回答").to_owned()
            } else if payload["everyone"] == true || names("member_ids").is_empty() {
                tr("已分配给所有人").to_owned()
            } else {
                crate::i18n::format_text!("已分配给 {}", "Assigned to {}", names("member_ids"))
            })),
            "room.assignment" => {
                let lead = room
                    .and_then(|room| room.member_label(string(payload, "lead_member_id")))
                    .unwrap_or_else(|| string(payload, "lead_member_id").to_owned());
                let picked = names("member_ids");
                Some(Line::Status(
                    if payload["fallback"] == true || picked.is_empty() {
                        crate::i18n::format_text!("{} 亲自处理", "{} is handling it", lead)
                    } else {
                        crate::i18n::format_text!(
                            "{} 把这条交给了 {}",
                            "{} handed this to {}",
                            lead,
                            picked
                        )
                    },
                ))
            }
            _ => None,
        };
        let tools = (kind == "turn.tools")
            .then(|| RoomTools::from_wire(payload))
            .flatten();
        Some(Self {
            seq,
            scheduled,
            round: payload["round_index"].as_u64(),
            files: payload["attachments"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(RoomFile::parse)
                .collect(),
            kind,
            line,
            member,
            event_id: string(event, "event_id").to_owned(),
            thread: string(payload, "thread_id").to_owned(),
            discussion: string(payload, "discussion_event_id").to_owned(),
            status,
            tools,
        })
    }
}

fn failure_text(error: &Value) -> String {
    match error {
        Value::String(text) => text.clone(),
        Value::Object(map) => map
            .get("message")
            .or_else(|| map.get("code"))
            .and_then(Value::as_str)
            .unwrap_or("?")
            .to_owned(),
        _ => "?".into(),
    }
}

/// Web links only. Local paths and other URI schemes are never launch targets.
pub(super) fn shared_links(events: &[RoomEvent]) -> Vec<&str> {
    static WEB: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r#"(?i)https?://[^\s<>()\[\]"']+"#).unwrap());
    let mut seen = HashSet::new();
    let mut links = Vec::new();
    for event in events.iter().rev() {
        if let Some(Line::User(text) | Line::Member { text, .. }) = &event.line {
            for found in WEB.find_iter(text) {
                let link = found
                    .as_str()
                    .trim_end_matches(['.', ',', ';', ':', '!', '?', '。', '，', '！', '）']);
                if seen.insert(link) && url::Url::parse(link).is_ok_and(|u| u.has_host()) {
                    links.push(link);
                }
            }
        }
    }
    links
}

/// Members whose turn has started and not yet ended, in the order they started.
pub(super) fn replying(events: &[RoomEvent]) -> Vec<String> {
    let mut live: Vec<String> = Vec::new();
    for event in events {
        match event.kind.as_str() {
            "turn.started" => {
                if !live.contains(&event.member) {
                    live.push(event.member.clone());
                }
            }
            "turn.settled" | "turn.failed" | "turn.cancelled" | "turn.deferred"
            | "turn.reassigned" | "member.unavailable" => {
                live.retain(|member| member != &event.member);
            }
            _ => {}
        }
    }
    live
}

/// A discussion paused at the gateway's cap: how much it said, and whether
/// Continue still means something. Follows the official desktop's
/// `pausedDiscussions` (MIT, © 2026 Nous Research).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pause {
    pub count: usize,
    pub actionable: bool,
}

pub(super) fn paused_discussions(events: &[RoomEvent], max_continues: u64) -> HashMap<u64, Pause> {
    let bounded = |event: &RoomEvent| event.kind == "room.activity" && event.status == "bounded";
    let mut said: HashMap<&str, usize> = HashMap::new();
    let mut grants: HashMap<&str, u64> = HashMap::new();
    let mut counts: HashMap<u64, usize> = HashMap::new();
    for event in events {
        let discussion = event.discussion.as_str();
        if discussion.is_empty() {
            continue;
        }
        match event.kind.as_str() {
            "message.member" => *said.entry(discussion).or_default() += 1,
            "room.continued" => *grants.entry(discussion).or_default() += 1,
            _ => {}
        }
        if bounded(event) {
            counts.insert(event.seq, said.get(discussion).copied().unwrap_or_default());
        }
    }
    // Backward: a Stop retires every earlier pause, a Continue or later pause
    // its own discussion's, and a new user message its thread's.
    let mut moved: HashSet<u64> = HashSet::new();
    let mut later_discussions: HashSet<&str> = HashSet::new();
    let mut later_threads: HashSet<&str> = HashSet::new();
    let mut later_stop = false;
    for event in events.iter().rev() {
        let discussion = event.discussion.as_str();
        let thread = event.thread.as_str();
        if bounded(event)
            && (later_stop
                || later_discussions.contains(discussion)
                || (!thread.is_empty() && later_threads.contains(thread)))
        {
            moved.insert(event.seq);
        }
        if event.kind == "room.stop_requested" {
            later_stop = true;
        }
        if !discussion.is_empty() && (event.kind == "room.continued" || bounded(event)) {
            later_discussions.insert(discussion);
        }
        if event.kind == "message.user" && !thread.is_empty() {
            later_threads.insert(thread);
        }
    }
    let last_stop = events
        .iter()
        .filter(|event| {
            matches!(
                event.kind.as_str(),
                "room.stop_requested" | "room.members_changed"
            )
        })
        .map(|event| event.seq)
        .max()
        .unwrap_or_default();
    let source: HashMap<&str, u64> = events
        .iter()
        .filter(|event| event.kind == "message.user" && !event.event_id.is_empty())
        .map(|event| (event.event_id.as_str(), event.seq))
        .collect();
    let mut last_user_in_thread: HashMap<&str, u64> = HashMap::new();
    for event in events {
        if event.kind == "message.user" && !event.thread.is_empty() {
            last_user_in_thread.insert(event.thread.as_str(), event.seq);
        }
    }
    events
        .iter()
        .filter(|event| bounded(event))
        .map(|event| {
            let discussion = event.discussion.as_str();
            let from = source.get(discussion).copied().unwrap_or(event.seq);
            let fenced = last_stop > from
                || (!event.thread.is_empty()
                    && last_user_in_thread
                        .get(event.thread.as_str())
                        .copied()
                        .unwrap_or_default()
                        > from);
            let pause = Pause {
                count: counts.get(&event.seq).copied().unwrap_or_default(),
                actionable: !discussion.is_empty()
                    && !fenced
                    && !moved.contains(&event.seq)
                    && grants.get(discussion).copied().unwrap_or_default() < max_continues,
            };
            (event.seq, pause)
        })
        .collect()
}

/// The room's purpose, shared notes and routing, and what its driver is doing,
/// from `groups.state`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct RoomState {
    pub counts: HashMap<String, u64>,
    pub activity: Option<Vec<Value>>,
    pub max_rounds: Option<u64>,
    pub purpose: String,
    pub notes: String,
    pub routing: String,
    pub lead: String,
    pub working: bool,
    pub pending: Vec<Value>,
    pub last_error: Option<String>,
    pub max_continues: u64,
    pub routing_modes: Vec<String>,
}

impl RoomState {
    pub fn from_wire(response: &Value) -> Self {
        let context = &response["context"];
        let driver = &response["driver_status"];
        let routing = Some(string(context, "routing"))
            .filter(|routing| !routing.is_empty())
            .unwrap_or("everyone")
            .to_owned();
        Self {
            purpose: string(context, "purpose").to_owned(),
            notes: string(context, "notes").to_owned(),
            routing,
            lead: string(context, "lead_member_id").to_owned(),
            working: driver["working"] == true
                || driver["member_activity"]
                    .as_array()
                    .is_some_and(|rows| !rows.is_empty())
                || ["queued", "running", "stopping"]
                    .iter()
                    .any(|&k| driver["counts"][k].as_u64().unwrap_or(0) > 0),
            counts: driver["counts"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(key, n)| Some((key.clone(), n.as_u64()?)))
                .collect(),
            activity: driver["member_activity"].as_array().cloned(),
            max_rounds: driver["max_rounds"].as_u64().filter(|n| *n > 0),
            pending: driver["pending_actions"]
                .as_array()
                .cloned()
                .unwrap_or_default(),
            last_error: driver["last_error"]
                .as_str()
                .filter(|error| !error.is_empty())
                .map(str::to_owned),
            max_continues: driver["max_continues"].as_u64().unwrap_or(5),
            routing_modes: driver["routing_modes"]
                .as_array()
                .map(|modes| {
                    modes
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_else(|| vec!["everyone".into(), "lead".into()]),
        }
    }

    pub fn approvals(&self) -> impl Iterator<Item = &Value> {
        self.pending
            .iter()
            .filter(|action| action["kind"] == "approval")
    }

    pub fn failed(&self) -> bool {
        self.last_error.is_some() || self.pending.iter().any(|action| action["kind"] == "retry")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MemberPhase {
    Idle,
    Queued,
    Running,
    Stalled,
    Stopping,
    Failed,
    Settled,
    Cancelled,
    Unavailable,
}

impl MemberPhase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => tr("空闲"),
            Self::Queued => tr("排队中"),
            Self::Running => tr("运行中"),
            Self::Stalled => tr("已停滞"),
            Self::Stopping => tr("正在停止"),
            Self::Failed => tr("失败"),
            Self::Settled => tr("已完成"),
            Self::Cancelled => tr("已取消"),
            Self::Unavailable => tr("暂时不可用"),
        }
    }

    pub fn live(self) -> bool {
        matches!(
            self,
            Self::Queued | Self::Running | Self::Stalled | Self::Stopping
        )
    }
}

#[derive(Default)]
pub(super) struct RoomProgress {
    pub members: HashMap<String, MemberPhase>,
    pub round: Option<u64>,
}

impl RoomProgress {
    pub fn read(
        events: &[RoomEvent],
        state: Option<&RoomState>,
        reply: Option<&RoomReply>,
        now: f64,
    ) -> Self {
        let mut progress = Self::default();
        let discussions: HashMap<_, _> = events
            .iter()
            .filter(|e| e.kind == "message.user")
            .map(|e| (e.thread.as_str(), e.event_id.as_str()))
            .collect();
        // Counts include retained tasks from older discussions. Only the log
        // can identify a member's last outcome in a current discussion.
        for event in events {
            if event.member.is_empty()
                || (!event.discussion.is_empty()
                    && discussions.get(event.thread.as_str()).copied()
                        != Some(event.discussion.as_str()))
            {
                continue;
            }
            let phase = match event.kind.as_str() {
                "turn.failed" => MemberPhase::Failed,
                "turn.settled" => MemberPhase::Settled,
                "turn.cancelled" => MemberPhase::Cancelled,
                "turn.deferred" | "member.unavailable" => MemberPhase::Unavailable,
                _ => continue,
            };
            progress.members.insert(event.member.clone(), phase);
        }
        let Some(rows) = state.and_then(|s| s.activity.as_ref()) else {
            for id in replying(events) {
                progress.members.insert(id, MemberPhase::Running);
            }
            return progress;
        };
        let focus = reply.map(|r| r.thread.as_str()).or_else(|| {
            events
                .iter()
                .rev()
                .find(|e| e.kind == "message.user")
                .map(|e| e.thread.as_str())
        });
        // A running thread wins over a queued one. Prefer the focused
        // thread among equal candidates.
        let owner = rows
            .iter()
            .max_by_key(|row| {
                (
                    row["status"] != "queued",
                    row["thread_id"].as_str() == focus,
                )
            })
            .and_then(|row| row["thread_id"].as_str());
        for row in rows {
            let id = string(row, "member_id");
            if id.is_empty() {
                continue;
            }
            let last = row["progress_at"]
                .as_f64()
                .or_else(|| row["started_at"].as_f64());
            let phase = match string(row, "status") {
                "queued" => MemberPhase::Queued,
                "stopping" => MemberPhase::Stopping,
                "failed" => MemberPhase::Failed,
                "settled" => MemberPhase::Settled,
                "stalled" => MemberPhase::Stalled,
                _ if last.is_some_and(|t| now - t >= 120.) => MemberPhase::Stalled,
                _ => MemberPhase::Running,
            };
            if row["thread_id"].as_str() == owner {
                progress.round = progress
                    .round
                    .max(row["round_index"].as_u64().map(|r| r.saturating_add(1)));
            }
            if phase != MemberPhase::Queued || !progress.members.get(id).is_some_and(|p| p.live()) {
                progress.members.insert(id.to_owned(), phase);
            }
        }
        if !rows.is_empty()
            && progress.round.is_none()
            && let Some(thread) = owner.or(focus)
        {
            progress.round = events
                .iter()
                .rev()
                .find(|e| {
                    e.thread == thread
                        && e.round.is_some()
                        && discussions.get(thread).copied() == Some(e.discussion.as_str())
                })
                .and_then(|e| e.round)
                .map(|r| r.saturating_add(1));
        }
        progress
    }

    pub fn busy(&self) -> bool {
        self.members.values().any(|p| p.live())
    }
}

/// The gateway can send a tool label in place of a shell command. Only
/// that form may use the description as the operation to authorize.
pub(super) fn approval_operation(action: &Value) -> Option<&str> {
    let approval = &action["approval"];
    let command = string(approval, "command").trim();
    if command.is_empty() {
        return None;
    }
    if command.starts_with('<')
        && command
            .split_once('>')
            .is_some_and(|(_, tail)| tail.starts_with(" ("))
    {
        let description = string(approval, "description").trim();
        return (!description.is_empty()).then_some(description);
    }
    Some(command)
}

pub(super) fn action_method(action: &Value, choice: Option<&str>) -> Option<&'static str> {
    if string(action, "member_id").trim().is_empty()
        || string(action, "task_id").trim().is_empty()
        || action["execution_generation"].as_u64().unwrap_or(0) == 0
    {
        return None;
    }
    match (string(action, "kind"), choice) {
        ("retry", None) => Some("groups.retry"),
        ("discard", None) => Some("groups.discard"),
        ("approval", Some(choice @ ("once" | "deny"))) => {
            let approval = &action["approval"];
            let request = string(action, "request_id");
            if request.trim().is_empty()
                || ["request_id", "prompt_id"].iter().any(|&k| {
                    approval
                        .get(k)
                        .is_some_and(|v| !v.is_null() && v.as_str() != Some(request))
                })
                || !approval["choices"]
                    .as_array()?
                    .iter()
                    .any(|v| v.as_str() == Some(choice))
                || (choice == "once" && approval_operation(action).is_none())
            {
                return None;
            }
            Some("groups.approve")
        }
        _ => None,
    }
}

/// What a sidebar row's dot says, most urgent first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Activity {
    NeedsYou,
    Failed,
    Working,
    Unread,
}

impl Activity {
    pub fn color(self) -> u32 {
        match self {
            Self::NeedsYou => 0xc68723,
            Self::Failed => 0x9d3c32,
            Self::Working => 0x2b5fd9,
            Self::Unread => 0x179f8b,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::NeedsYou => tr("需要你处理"),
            Self::Failed => tr("有成员失败"),
            Self::Working => tr("工作中"),
            Self::Unread => tr("有新消息"),
        }
    }
}

/// SOUL.md for a new agent: who it is. The gateway adds the teammate
/// protocol itself when `bot_mode_protocol` is on; older ones need it here.
/// Follows the official desktop's `composeSoul` (MIT, © 2026 Nous Research).
pub(super) fn compose_soul(
    name: &str,
    title: &str,
    description: &str,
    protocol: Option<(&str, &[&Agent])>,
) -> String {
    let shown = if title.is_empty() { name } else { title };
    let mut lines = vec![format!("# {shown}"), String::new()];
    if !title.is_empty() {
        lines.push(format!("**Role:** {title}"));
    }
    if !description.is_empty() {
        lines.push(format!("**Mission:** {description}"));
    }
    lines.push(String::new());
    lines.push(format!(
        "You are {shown}, a persistent named agent (profile `{name}`) on this machine."
    ));
    lines
        .push("You keep your own memory, skills, and conversation history across sessions.".into());
    let identity = lines.join("\n");
    match protocol {
        Some((handle, teammates)) => {
            format!("{identity}\n\n{}", protocol_section(handle, teammates))
        }
        None => identity,
    }
}

fn protocol_section(handle: &str, teammates: &[&Agent]) -> String {
    let robot = '\u{1F916}';
    let mut lines: Vec<String> = [
        "## Messaging other agents",
        "",
        "You work alongside other named agents. Every agent (including you) has",
        "ONE canonical conversation titled \"Bot Chat\" — created with the agent,",
        "so it always exists. Agent-to-agent messages are delivered straight",
        "into it, like a DM. To message a teammate, run:",
        "",
        "```",
    ]
    .iter()
    .map(|line| (*line).to_owned())
    .collect();
    lines.push(format!(
        "hermes -p <agent-name> chat --in ~ -c \"Bot Chat\" --create-if-missing -Q -q \"Message from {robot} {handle} (@{handle}): your message\""
    ));
    lines.extend(
        [
            "",
            "Run the send with background=true and notify_on_complete=true on the",
            "terminal tool, then finish your turn — the reply arrives later as a",
            "background process notification. Never block waiting for it.",
            "```",
            "",
            "(`--in ~ -c \"Bot Chat\" --create-if-missing` resumes their canonical",
            "conversation in the home workspace, creating it if the target has no",
        ]
        .iter()
        .map(|line| (*line).to_owned()),
    );
    lines.push(format!(
        "\"Bot Chat\" yet. `-Q` keeps output clean. Always open with the"
    ));
    lines.push(format!(
        "\"Message from {robot} {handle} (@{handle}):\" prefix so they know"
    ));
    lines.extend(
        [
            "who is talking (the @handle lets the app show your avatar to them).",
            "Their reply prints to stdout — relay the relevant part back to the",
            "user, and say which agent it came from.)",
            "",
        ]
        .iter()
        .map(|line| (*line).to_owned()),
    );
    lines.push(format!(
        "If a message in YOUR chat starts with \"Message from {robot} <name>\", it is"
    ));
    lines.extend(
        [
            "a teammate messaging you, not the user. Answer it directly — your reply",
            "reaches them via their own delivery — and use the same command if you",
            "need to start a conversation yourself.",
            "",
            "When the user writes @<agent-name> or says \"ask <name> to ...\" /",
            "\"tell <name> ...\", that is a handoff: message that agent, wait for the",
            "reply, and report back.",
            "",
            "The roster grows over time — run `hermes profile list` for the LIVE",
            "teammate list before a handoff. Teammates when you were created:",
        ]
        .iter()
        .map(|line| (*line).to_owned()),
    );
    if teammates.is_empty() {
        lines.push("- (none yet)".into());
    }
    for mate in teammates {
        if mate.description.is_empty() {
            lines.push(format!("- `{}`", mate.name));
        } else {
            lines.push(format!("- `{}` — {}", mate.name, mate.description));
        }
    }
    lines.join("\n")
}

/// A roster for `groups.create`: unique handles, none of them reserved.
pub(super) fn room_members(picked: &[&Agent], hermes_taken: bool) -> Vec<Value> {
    let mut used: HashSet<String> = ["all".into(), "everyone".into()].into_iter().collect();
    picked
        .iter()
        .map(|agent| {
            let base = handle(&agent.name, hermes_taken).to_lowercase();
            let mut tag = base.clone();
            let mut n = 2;
            while !used.insert(tag.clone()) {
                tag = format!("{base}{n}");
                n += 1;
            }
            let mut member = json!({"member_id": agent.name, "profile": agent.name, "handle": tag});
            if agent.title != agent.name {
                member["display_name"] = json!(agent.title);
            }
            member
        })
        .collect()
}

#[derive(Default)]
pub(super) struct Feed {
    pub previews: Previews,
    pub post_error: Option<SharedString>,
    pub events: Vec<RoomEvent>,
    pub cursor: u64,
    pub loading: bool,
    pub again: bool,
    pub error: Option<SharedString>,
    pub sending: Option<String>,
    pub scroll: gpui::ScrollHandle,
}

// ── State ───────────────────────────────────────────────────────────────

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Selection {
    None,
    Agent(String),
    NewAgent,
    NewRoom,
}

pub(super) struct AgentForm {
    pub name: gpui::Entity<gpui_component::input::InputState>,
    pub title: gpui::Entity<gpui_component::input::InputState>,
    pub description: gpui::Entity<gpui_component::input::TextareaState>,
    pub color: Option<u32>,
    pub clone_default: bool,
    /// Editing this agent; `None` creates one.
    pub editing: Option<String>,
    pub appearance: Map<String, Value>,
    pub loading_config: bool,
    pub config: Option<AgentConfig>,
    pub confirmation: Option<ModelConfirmation>,
}

fn appearance(
    name: &str,
    title: &str,
    description: &str,
    color: Option<u32>,
) -> Map<String, Value> {
    let mut fields = Map::new();
    fields.insert(
        "title".into(),
        json!(if title.is_empty() { name } else { title }),
    );
    fields.insert(
        "description".into(),
        json!((!description.is_empty()).then_some(description)),
    );
    fields.insert("color".into(), json!(color.map(color_text)));
    fields
}

impl AgentForm {
    pub fn current_appearance(&self, cx: &gpui::App) -> Map<String, Value> {
        appearance(
            self.name.read(cx).value().trim(),
            self.title.read(cx).value().trim(),
            self.description.read(cx).value().trim(),
            self.color,
        )
    }
}

pub(super) struct RoomForm {
    pub name: gpui::Entity<gpui_component::input::InputState>,
    pub picked: Vec<String>,
}

pub(super) struct Panel {
    pub open: bool,
    pub selection: Selection,
    // The selected profile and its resolved model when profiles.list has no pin.
    detail_model: Option<(String, String)>,
    pub agent_form: Option<AgentForm>,
    pub room_form: Option<RoomForm>,
    pub busy: bool,
    pub error: Option<SharedString>,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            open: false,
            selection: Selection::None,
            detail_model: None,
            agent_form: None,
            room_form: None,
            busy: false,
            error: None,
        }
    }
}

/// The group chat open in the main area: its composer and header controls.
#[derive(Default)]
pub(super) struct RoomUi {
    pub discard: Option<Value>,
    pub overview: bool,
    pub overview_width: Option<u16>,
    pub room: String,
    pub composer: Option<gpui::Entity<gpui_component::input::InputState>>,
    _composer_events: Vec<gpui::Subscription>,
    /// `@` completion for the room's members.
    pub mention: RoomMention,
    pub rename: Option<gpui::Entity<gpui_component::input::InputState>>,
    pub settings: Option<RoomSettings>,
    pub busy: bool,
    pub error: Option<SharedString>,
    pub confirm_disband: bool,
}

/// The `@member` being typed in a group chat's composer and what it can be.
#[derive(Default)]
pub(super) struct RoomMention {
    /// Byte range of the `@word` and the word after `@`.
    token: Option<(std::ops::Range<usize>, String)>,
    dismissed: Option<(std::ops::Range<usize>, String)>,
    /// (tag to insert, who it is)
    pub rows: Vec<(String, String)>,
    pub selected: usize,
    pub scroll: gpui::ScrollHandle,
}

/// The `@word` that ends at `cursor`, when it can still name a member.
pub(super) fn mention_token(text: &str, cursor: usize) -> Option<(std::ops::Range<usize>, String)> {
    let before = text.get(..cursor)?;
    let start = before.rfind('@')?;
    if text[..start]
        .chars()
        .next_back()
        .is_some_and(|previous| !previous.is_whitespace() && !matches!(previous, '(' | '[' | '（' | '【'))
    {
        return None;
    }
    let word = &before[start + 1..];
    let tag = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.');
    if !word.chars().all(tag) {
        return None;
    }
    let tail = text[cursor..].find(|c: char| !tag(c)).unwrap_or(text.len() - cursor);
    Some((start..cursor + tail, word.to_owned()))
}

/// Keep the roster and revision together while polling updates the live room.
pub(super) struct MemberEditor {
    pub room: Room,
    pub picked: HashSet<String>,
    pub candidates: Vec<Value>,
    event_id: String,
}

impl MemberEditor {
    fn new(room: &Room, agents: &Agents) -> Self {
        let additions: Vec<_> = agents
            .roster
            .iter()
            .filter(|agent| {
                agents.seatable.contains(&agent.name)
                    && !room.members.iter().any(|m| {
                        m.member_id.eq_ignore_ascii_case(&agent.name)
                            || (m.wire["target"]["kind"] != "peer" && m.profile == agent.name)
                    })
            })
            .collect();
        let mut candidates: Vec<_> = room.members.iter().map(|m| m.wire.clone()).collect();
        candidates.extend(
            room_members(&additions, hermes_taken(&agents.roster))
                .into_iter()
                .filter(|row| {
                    !room
                        .members
                        .iter()
                        .any(|m| m.handle.eq_ignore_ascii_case(string(row, "handle")))
                }),
        );
        Self {
            room: room.clone(),
            picked: room.members.iter().map(|m| m.member_id.clone()).collect(),
            candidates,
            event_id: uuid::Uuid::new_v4().simple().to_string(),
        }
    }

    pub fn toggle(&mut self, id: &str) {
        if !self.picked.remove(id) && self.picked.len() < MAX_MEMBERS {
            self.picked.insert(id.to_owned());
        }
        self.event_id = uuid::Uuid::new_v4().simple().to_string();
    }

    pub fn request(&self, agents: &Agents) -> Option<Value> {
        let revision = self.room.revision?;
        if !(MIN_MEMBERS..=MAX_MEMBERS).contains(&self.picked.len())
            || (self.picked.len() == self.room.members.len()
                && self
                    .room
                    .members
                    .iter()
                    .all(|m| self.picked.contains(&m.member_id)))
            || self
                .room
                .members
                .iter()
                .any(|m| m.wire["target"]["kind"] == "peer" && !self.picked.contains(&m.member_id))
        {
            return None;
        }
        let members: Vec<_> = self
            .candidates
            .iter()
            .filter(|row| self.picked.contains(string(row, "member_id")))
            .collect();
        for row in &members {
            if !self
                .room
                .members
                .iter()
                .any(|m| m.member_id == string(row, "member_id"))
                && !agents
                    .seatable
                    .iter()
                    .any(|name| name == string(row, "profile"))
            {
                return None;
            }
        }
        Some(
            json!({"room_id":self.room.id, "event_id":self.event_id, "expected_revision":revision, "members":members}),
        )
    }
}

pub(super) struct RoomSettings {
    pub editor: Option<MemberEditor>,
    pub routing: String,
    pub lead: String,
    pub purpose: gpui::Entity<gpui_component::input::InputState>,
    pub notes: gpui::Entity<gpui_component::input::TextareaState>,
}

pub(super) const PURPOSE_LIMIT: usize = 500;
pub(super) const NOTES_LIMIT: usize = 4096;

#[derive(Default)]
pub(super) struct Agents {
    pub screens: super::screen::Screens,
    pub roster: Vec<Agent>,
    pub organization: roster::Organization,
    pub ready: bool,
    pub failed: bool,
    pub loading: bool,
    pub avatars: HashMap<String, Arc<RenderImage>>,
    avatar_requests: HashSet<String>,
    /// Stored ids of every Bot Chat this window has seen.
    pub bot_chats: HashMap<String, String>,
    pub deliveries: HashMap<String, deliveries::Receipts>,
    deliveries_unsupported: bool,
    opening: HashSet<String>,
    pub panel: Panel,
    describe_unsupported: bool,
    create_unsupported: bool,
    assets_unsupported: bool,
    pub configure_unsupported: bool,
    pub groups_capable: Option<bool>,
    /// The gateway can run members' turns (rooms can be read without it).
    pub groups_driver: bool,
    pub methods: HashSet<String>,
    pub seatable: Vec<String>,
    pub rooms: Vec<Room>,
    pub feeds: HashMap<String, Feed>,
    pub states: HashMap<String, RoomState>,
    pub room_ui: RoomUi,
    /// Discussions whose Continue is on its way.
    pub continuing: HashSet<String>,
    pub routines: HashMap<String, Vec<Routine>>,
    /// The gateway adds the teammate protocol to every prompt itself.
    pub protocol_injected: bool,
    default_soul: Option<String>,
    soul_checked: HashSet<String>,
    /// The sidebar shows its hidden agents (this run only, as on the
    /// official desktop).
    pub show_hidden: bool,
    /// Group chat messages whose folded tool record is open (this run only).
    pub tools_open: HashSet<String>,
    poll: Option<Task<()>>,
}

#[derive(Clone)]
pub(super) struct Routine {
    pub title: String,
    /// The job's `schedule` and `schedule_display`, shown in plain words.
    pub schedule: Value,
    pub enabled: bool,
}

impl Agents {
    pub fn agent(&self, name: &str) -> Option<&Agent> {
        self.roster.iter().find(|agent| agent.name == name)
    }

    pub fn detail_model<'a>(&'a self, agent: &'a Agent) -> &'a str {
        if !agent.model.is_empty() {
            return &agent.model;
        }
        if let Some((name, model)) = &self.panel.detail_model
            && name == &agent.name
            && !model.is_empty()
        {
            return model;
        }
        self.roster
            .iter()
            .find(|a| a.is_default)
            .map_or("", |a| a.model.as_str())
    }

    pub fn room(&self, id: &str) -> Option<&Room> {
        self.rooms.iter().find(|room| room.id == id)
    }

    /// Visible agents, pinned first and then by recent activity.
    pub fn listed(&self) -> Vec<&Agent> {
        self.sorted(false)
    }

    /// Hidden agents, for the folded "Hidden" part of the lists.
    pub fn hidden(&self) -> Vec<&Agent> {
        self.sorted(true)
    }

    fn sorted(&self, hidden: bool) -> Vec<&Agent> {
        let mut agents: Vec<_> = self
            .roster
            .iter()
            .filter(|agent| agent.hidden == hidden)
            .collect();
        agents.sort_by(|a, b| {
            b.pinned()
                .cmp(&a.pinned())
                .then_with(|| b.roster_time().total_cmp(&a.roster_time()))
                .then_with(|| a.title.cmp(&b.title))
        });
        agents
    }

    /// The current registry id or compression tip, excluding historical ids.
    pub fn canonical_chat_owner(&self, session: &str) -> Option<&str> {
        self.roster
            .iter()
            .find(|agent| agent.is_chat(session))
            .map(|agent| agent.name.as_str())
    }

    pub fn chat_owner(&self, session: &str) -> Option<&str> {
        self.bot_chats
            .get(session)
            .map(String::as_str)
            .or_else(|| self.canonical_chat_owner(session))
    }
}

pub(super) enum AgentCall {
    Roster,
    Deliveries(String),
    Duplicate(Box<duplicate::Duplicate>),
    Organize,
    Avatar(String),
    SetAvatar(String),
    Configure(String),
    EditorDescribe(gpui::EntityId),
    DetailModel(String),
    EditorModels(gpui::EntityId),
    SaveEdit(gpui::EntityId, Value),
    Create {
        name: String,
        meta: Value,
    },
    ChatCreate(String),
    ChatTitle {
        profile: String,
        stored: String,
    },
    Capabilities,
    Rooms,
    RoomCreate(String),
    Members(String),
    Log(String),
    Upload(Box<RoomPost>),
    Download(Box<Download>),
    Send {
        room: String,
        event: String,
        retry: bool,
    },
    RoomAction(String),
    State(String),
    Context(String),
    Continue {
        room: String,
        discussion: String,
    },
    Approve(String),
    DefaultSoul,
    Describe(String),
    Soul,
}

impl Desktop {
    pub(super) fn agents_connected(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.agents.ready = false;
        self.agents.describe_unsupported = false;
        self.agents.panel.detail_model = None;
        self.agents.create_unsupported = false;
        self.agents.assets_unsupported = false;
        self.agents.configure_unsupported = false;
        self.agents.deliveries_unsupported = false;
        for feed in self.agents.deliveries.values_mut() {
            feed.stale = true;
        }
        self.agents.groups_capable = None;
        self.agents.methods.clear();
        self.agents.avatar_requests.clear();
        self.agents.default_soul = None;
        self.agents.soul_checked.clear();
        self.load_agents(cx);
        self.call(
            "groups.capabilities",
            json!({}),
            Call::Agents(AgentCall::Capabilities),
        );
        self.agents.poll = Some(cx.spawn(async move |view, cx| {
            let mut ticks = 0;
            loop {
                cx.background_executor().timer(Duration::from_secs(5)).await;
                ticks = (ticks + 1) % 6;
                if view
                    .update(cx, |this, cx| {
                        this.poll_deliveries();
                        this.poll_screens(ticks == 0);
                        if let Some(room) = this.active_room()
                            && this.agents.states.get(&room).is_some_and(|s| s.working)
                            && this.agents.methods.contains("groups.state")
                        {
                            this.fetch_room_state(&room);
                        }
                        if ticks == 0 && this.out.is_some() && this.agents_visible() {
                            this.load_agents(cx);
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    pub(super) fn agents_visible(&self) -> bool {
        // A newly created teammate may still be missing from the local roster
        // when its receipt appears, even with the sidebar closed.
        self.agents.panel.open || self.sidebar_open || self.current_bot_chat().is_some()
    }

    pub(super) fn sidebar_agents(&self) -> bool {
        self.workspace().is_some_and(|workspace| workspace.sidebar_agents)
    }

    pub(super) fn show_sidebar_agents(&mut self, agents: bool, cx: &mut Context<Self>) {
        if self.sidebar_agents() == agents {
            return;
        }
        self.workspace_mut().sidebar_agents = agents;
        self.persist(cx);
        if agents {
            self.load_agents(cx);
        }
        cx.notify();
    }

    pub(super) fn refresh_profile_rosters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.load_profiles(window, cx);
        self.agents.organization.stale_poll |= self.agents.loading;
        self.load_agents(cx);
    }

    pub(super) fn retire_agent_name(&mut self, old: &str, new: Option<&str>) {
        self.agents.screens.forget(old);
        self.agents.roster.retain(|agent| agent.name != old);
        self.agents.avatar_requests.remove(old);
        self.agents.avatars.remove(old);
        self.agents.routines.remove(old);
        self.agents.deliveries.remove(old);
        if self.agents.soul_checked.remove(old)
            && let Some(name) = new
        {
            self.agents.soul_checked.insert(name.to_owned());
        }
        self.agents.bot_chats.retain(|_, owner| {
            if owner != old {
                return true;
            }
            let Some(name) = new else { return false };
            *owner = name.to_owned();
            true
        });
        if matches!(&self.agents.panel.selection, Selection::Agent(name) if name == old) {
            self.agents.panel.selection =
                new.map_or(Selection::None, |name| Selection::Agent(name.to_owned()));
            self.agents.panel.agent_form = None;
        }
    }

    pub(super) fn load_agents(&mut self, _cx: &mut Context<Self>) {
        if self.agents.loading || self.agents.organization.saving() || self.out.is_none() {
            return;
        }
        self.agents.loading = self.call(
            "profiles.list",
            json!({"include_sessions": true}),
            Call::Agents(AgentCall::Roster),
        );
        if self.agents.groups_capable == Some(true) {
            self.call(
                "groups.list",
                json!({"limit": 100}),
                Call::Agents(AgentCall::Rooms),
            );
        }
    }

    pub(super) fn agents_lost(&mut self, call: AgentCall, cx: &mut Context<Self>) {
        self.agents_response(
            call,
            &Value::Null,
            Some(&json!({"message": tr("未收到网关确认")})),
            None,
            cx,
        );
    }

    pub(super) fn agents_response(
        &mut self,
        call: AgentCall,
        response: &Value,
        error: Option<&Value>,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        if error.is_some_and(|error| error["code"] == -32601) {
            match &call {
                AgentCall::EditorDescribe(_)
                | AgentCall::DetailModel(_)
                | AgentCall::Describe(_)
                | AgentCall::DefaultSoul => {
                    self.agents.describe_unsupported = true;
                }
                AgentCall::Create { .. } => self.agents.create_unsupported = true,
                AgentCall::Avatar(_) | AgentCall::SetAvatar(_) => self.agents.assets_unsupported = true,
                AgentCall::SaveEdit(..)
                | AgentCall::Configure(_)
                | AgentCall::Organize
                | AgentCall::Soul => {
                    self.agents.configure_unsupported = true;
                }
                _ => {}
            }
        }
        match call {
            AgentCall::Deliveries(sender) => {
                self.finish_deliveries(&sender, response, error, cx);
            }
            AgentCall::Duplicate(copy) => self.duplicate_reply(copy, response, error, window, cx),
            AgentCall::Organize => self.finish_roster_write(response, error, cx),
            AgentCall::Roster => {
                self.agents.loading = false;
                if std::mem::take(&mut self.agents.organization.stale_poll) {
                    self.load_agents(cx);
                    return;
                }
                if error.is_some() {
                    self.agents.failed = true;
                } else if let Some(rows) = response["profiles"].as_array() {
                    let first_roster = !self.agents.ready;
                    let now = chrono::Utc::now().timestamp_millis() as f64 / 1000.;
                    self.agents.roster = rows
                        .iter()
                        .filter_map(|row| Agent::from_wire(row, now))
                        .collect();
                    self.agents.ready = true;
                    self.agents.failed = false;
                    self.agents.protocol_injected = response["bot_mode_protocol"] == true;
                    self.adopt_roster_sections(cx);
                    self.seed_agent_seen(cx);
                    self.backfill_souls();
                    for agent in &self.agents.roster {
                        for id in [&agent.chat, &agent.chat_tip].into_iter().flatten() {
                            self.agents.bot_chats.insert(id.clone(), agent.name.clone());
                        }
                    }
                    if first_roster {
                        self.poll_deliveries();
                    }
                    let wanted: Vec<_> = self
                        .agents
                        .roster
                        .iter()
                        .filter(|agent| {
                            agent.has_avatar && !self.agents.avatar_requests.contains(&agent.name)
                        })
                        .map(|agent| agent.name.clone())
                        .collect();
                    for name in wanted {
                        self.agents.avatar_requests.insert(name.clone());
                        self.call(
                            "profiles.get_asset",
                            json!({"name": name, "asset": "avatar"}),
                            Call::Agents(AgentCall::Avatar(name)),
                        );
                    }
                    self.refresh_agent_details(cx);
                }
                cx.notify();
            }
            AgentCall::Avatar(name) => {
                if error.is_some() || response["found"] != true {
                    self.agents.avatars.remove(&name);
                    cx.notify();
                    return;
                }
                let data = string(response, "data").to_owned();
                let job = self.runtime.spawn_blocking(move || {
                    let raw = data.split_once(',').map_or(data.as_str(), |(_, body)| body);
                    let bytes = base64::engine::general_purpose::STANDARD.decode(raw.trim())?;
                    crate::media::render_encoded_image(&bytes, AVATAR_SIZE, AVATAR_SIZE)
                });
                cx.spawn(async move |view, cx| {
                    if let Ok(Ok(image)) = job.await {
                        let _ = view.update(cx, |this, cx| {
                            if this.agents.avatar_requests.contains(&name)
                                && this.agents.agent(&name).is_some_and(|a| a.has_avatar)
                            {
                                this.agents.avatars.insert(name, image);
                                cx.notify();
                            }
                        });
                    }
                })
                .detach();
            }
            AgentCall::EditorDescribe(id) => {
                self.agent_config_snapshot(id, response, error, window, cx);
            }
            AgentCall::DetailModel(name) => {
                let model = string(&response["model"], "default").trim();
                if error.is_none()
                    && !model.is_empty()
                    && let Some((profile, value)) = &mut self.agents.panel.detail_model
                    && *profile == name
                {
                    *value = model.to_owned();
                    cx.notify();
                }
            }
            AgentCall::EditorModels(id) => self.agent_model_options(id, response, cx),
            AgentCall::SaveEdit(id, patch) => {
                self.finish_agent_edit(id, patch, response, error, cx)
            }
            AgentCall::SetAvatar(name) | AgentCall::Configure(name) => {
                self.agents.panel.busy = false;
                if let Some(error) = error {
                    self.agents.panel.error = Some(rpc_error(error).into());
                } else {
                    self.agents.avatar_requests.remove(&name);
                    self.agents.panel.error = None;
                }
                self.load_agents(cx);
                cx.notify();
            }
            AgentCall::Create { name, meta } => {
                if let Some(error) = error {
                    self.agents.panel.busy = false;
                    self.agents.panel.error = Some(rpc_error(error).into());
                    cx.notify();
                    return;
                }
                self.call(
                    "profiles.configure",
                    json!({"name": name, "ui_meta": {META_KEY: meta}}),
                    Call::Agents(AgentCall::Configure(name.clone())),
                );
                self.agents.panel.agent_form = None;
                self.agents.panel.selection = Selection::Agent(name.clone());
                // Its persona is already in place; nothing to backfill.
                self.agents.soul_checked.insert(name);
                cx.notify();
            }
            AgentCall::ChatCreate(profile) => {
                let runtime = string(response, "session_id").to_owned();
                let stored = string(response, "stored_session_id").to_owned();
                if let Some(error) = error
                    .or_else(|| (runtime.is_empty() || stored.is_empty()).then_some(&Value::Null))
                {
                    self.agents.opening.remove(&profile);
                    self.banner = Some(if error.is_null() {
                        tr("网关没有返回新会话").into()
                    } else {
                        rpc_error(error).into()
                    });
                    cx.notify();
                    return;
                }
                // The session authority resolves-or-creates a titled chat in
                // one step; the older route titles it lazily, so claim the
                // registry name at once before anything else can.
                if self.canonical {
                    self.agents.opening.remove(&profile);
                    self.agents
                        .bot_chats
                        .insert(stored.clone(), profile.clone());
                    if let Some(window) = window {
                        self.open_agent_tab(&profile, &stored, window, cx);
                    }
                    self.load_agents(cx);
                    return;
                }
                self.call(
                    "session.title",
                    json!({"session_id": runtime, "title": BOT_CHAT_TITLE}),
                    Call::Agents(AgentCall::ChatTitle { profile, stored }),
                );
            }
            AgentCall::ChatTitle { profile, stored } => {
                self.agents.opening.remove(&profile);
                if let Some(error) = error {
                    // Another writer may have claimed the name first: adopt it.
                    if rpc_error(error).to_lowercase().contains("already in use") {
                        self.load_agents(cx);
                    } else {
                        self.banner = Some(rpc_error(error).into());
                    }
                    cx.notify();
                    return;
                }
                self.agents
                    .bot_chats
                    .insert(stored.clone(), profile.clone());
                if let Some(window) = window {
                    self.open_agent_tab(&profile, &stored, window, cx);
                }
                self.load_agents(cx);
            }
            AgentCall::Capabilities => {
                let methods: HashSet<&str> = response["methods"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect();
                let capable = error.is_none()
                    && ["groups.list", "groups.create", "groups.send", "groups.log"]
                        .iter()
                        .all(|method| methods.is_empty() || methods.contains(method));
                self.agents.groups_capable = Some(capable);
                if !capable {
                    self.agents.organization.kind = roster::Kind::All;
                }
                self.agents.methods = methods
                    .into_iter()
                    .filter(|_| capable)
                    .map(str::to_owned)
                    .collect();
                self.agents.groups_driver = response["driver"] != false;
                self.agents.seatable = response["seatable_profiles"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|row| row.as_str().or_else(|| row["name"].as_str()))
                    .map(str::to_owned)
                    .collect();
                if capable {
                    self.call(
                        "groups.list",
                        json!({"limit": 100}),
                        Call::Agents(AgentCall::Rooms),
                    );
                }
                cx.notify();
            }
            AgentCall::Rooms => {
                if error.is_none() {
                    let mut rooms: Vec<_> = response["rooms"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Room::from_wire)
                        .collect();
                    rooms.sort_by(|a, b| {
                        b.updated_at
                            .partial_cmp(&a.updated_at)
                            .unwrap_or(std::cmp::Ordering::Equal)
                    });
                    self.agents.rooms = rooms;
                    self.agents
                        .feeds
                        .retain(|id, _| self.agents.rooms.iter().any(|room| &room.id == id));
                    self.agents
                        .states
                        .retain(|id, _| self.agents.rooms.iter().any(|room| &room.id == id));
                    let ids: Vec<String> = self
                        .agents
                        .rooms
                        .iter()
                        .map(|room| room.id.clone())
                        .collect();
                    for id in &ids {
                        self.fetch_room_state(id);
                    }
                    self.sync_room_tabs(window, cx);
                    if let Some(id) = self.active_room()
                        && self
                            .agents
                            .feeds
                            .get(&id)
                            .is_some_and(|f| !f.loading && f.cursor > 0)
                        && (self.pending_room_post(&id).is_some()
                            || self
                                .agents
                                .room(&id)
                                .is_some_and(|r| self.agents.feeds[&id].cursor < r.latest_seq))
                    {
                        self.fetch_room_log(&id);
                    }
                }
                cx.notify();
            }
            AgentCall::RoomCreate(id) => {
                self.agents.panel.busy = false;
                if let Some(error) = error {
                    self.agents.panel.error = Some(rpc_error(error).into());
                } else {
                    if let Some(room) = Room::from_wire(&response["room"]) {
                        self.agents.rooms.retain(|existing| existing.id != room.id);
                        self.agents.rooms.insert(0, room);
                    }
                    self.agents.panel.room_form = None;
                    self.agents.panel.error = None;
                    self.agents.panel.selection = Selection::None;
                    if let Some(window) = window {
                        self.open_room(&id, window, cx);
                    }
                }
                cx.notify();
            }
            AgentCall::Log(id) => {
                let room = self.agents.room(&id).cloned();
                let feed = self.agents.feeds.entry(id.clone()).or_default();
                feed.loading = false;
                if let Some(error) = error {
                    feed.error = Some(rpc_error(error).into());
                    cx.notify();
                    return;
                }
                feed.error = None;
                let events: Vec<_> = response["events"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|event| RoomEvent::from_wire(event, room.as_ref()))
                    .collect();
                let full = events.len() as u64 >= LOG_PAGE;
                let before = feed.events.len();
                for event in events {
                    // Apply only what follows the cursor, so the view stays a
                    // prefix of the log however pages overlap.
                    if event.seq > feed.cursor {
                        feed.cursor = event.seq;
                        feed.events.push(event);
                    }
                }
                if feed.events.len() > before {
                    feed.scroll.scroll_to_bottom();
                }
                let again = std::mem::take(&mut feed.again) || full;
                if let Some(pending) = self.pending_room_post(&id)
                    && self
                        .agents
                        .feeds
                        .get(&id)
                        .is_some_and(|f| pending.logged(&f.events))
                {
                    let event = pending.id.clone();
                    self.room_post_confirmed(&id, &event, window, cx);
                }
                if self.active_room().as_deref() == Some(id.as_str()) {
                    self.mark_room_seen(&id, cx);
                }
                if again {
                    self.fetch_room_log(&id);
                } else {
                    self.load_room_preview(&id, None);
                }
                cx.notify();
            }
            AgentCall::Download(download) => self.room_downloaded(*download, response, error, cx),
            AgentCall::Upload(mut post) => {
                if self
                    .agents
                    .feeds
                    .get(&post.room)
                    .and_then(|f| f.sending.as_ref())
                    != Some(&post.id)
                {
                    return;
                }
                if let Some(error) = error {
                    self.post_failed(&post.room, rpc_error(error), cx);
                } else if let Some(file) = RoomFile::parse(response) {
                    post.manifest.push(file);
                    self.continue_post(*post, cx);
                } else {
                    self.post_failed(&post.room, tr("无法读取附件").into(), cx);
                }
            }
            AgentCall::Send { room, event, retry } => {
                let Some(pending) = self.pending_room_post(&room).filter(|p| p.id == event) else {
                    return;
                };
                if error.is_none() && pending.matches_receipt(response) {
                    self.room_post_confirmed(&room, &event, window, cx);
                } else {
                    // A refusal of the retry says nothing about an earlier
                    // request whose receipt was lost.
                    if !retry && error.is_some_and(|e| e["data"]["admitted"] == false) {
                        self.workspace_mut()
                            .room_drafts
                            .entry(room.clone())
                            .or_default()
                            .pending = None;
                        self.persist(cx);
                    }
                    self.post_failed(
                        &room,
                        error
                            .map(rpc_error)
                            .unwrap_or_else(|| tr("未收到网关确认").to_owned()),
                        cx,
                    );
                }
                self.fetch_room_log(&room);
                self.fetch_room_state(&room);
                cx.notify();
            }
            AgentCall::Members(id) => {
                let ui = &mut self.agents.room_ui;
                if ui.room == id {
                    ui.busy = false;
                    ui.error = error.map(|error| {
                        if error["data"]["reason"] == "room_membership_busy"
                            || error["message"] == "room_membership_busy"
                        {
                            tr("请等群聊空闲后再修改成员").into()
                        } else {
                            rpc_error(error).into()
                        }
                    });
                }
                if error.is_none() {
                    if let Some(room) = Room::from_wire(&response["room"]).filter(|r| r.id == id) {
                        if ui.room == id
                            && let Some(settings) = &mut ui.settings
                        {
                            settings.editor = None;
                            if !room.members.iter().any(|m| m.member_id == settings.lead) {
                                settings.lead = room
                                    .members
                                    .first()
                                    .map(|m| m.member_id.clone())
                                    .unwrap_or_default();
                            }
                        }
                        if let Some(old) = self.agents.rooms.iter_mut().find(|r| r.id == id) {
                            *old = room;
                        }
                    }
                }
                self.fetch_room_state(&id);
                self.fetch_room_log(&id);
                self.call(
                    "groups.list",
                    json!({"limit":100}),
                    Call::Agents(AgentCall::Rooms),
                );
                cx.notify();
            }
            AgentCall::RoomAction(id) => {
                self.agents.room_ui.busy = false;
                self.agents.room_ui.confirm_disband = false;
                if let Some(error) = error {
                    self.agents.room_ui.error = Some(rpc_error(error).into());
                } else {
                    self.agents.room_ui.error = None;
                    if response.get("tombstone").is_some() {
                        self.agents.rooms.retain(|room| room.id != id);
                        self.agents.feeds.remove(&id);
                        self.agents.states.remove(&id);
                        self.sync_room_tabs(window, cx);
                    } else if let Some(room) = Room::from_wire(&response["room"]) {
                        if let Some(existing) =
                            self.agents.rooms.iter_mut().find(|r| r.id == room.id)
                        {
                            *existing = room;
                        }
                    }
                    self.fetch_room_log(&id);
                }
                self.call(
                    "groups.list",
                    json!({"limit": 100}),
                    Call::Agents(AgentCall::Rooms),
                );
                cx.notify();
            }
            AgentCall::State(id) => {
                if error.is_none() && response.is_object() {
                    let state = RoomState::from_wire(response);
                    let ui = &mut self.agents.room_ui;
                    if ui.room == id
                        && ui
                            .discard
                            .as_ref()
                            .is_some_and(|a| !state.pending.contains(a))
                    {
                        ui.discard = None;
                    }
                    self.agents.states.insert(id, state);
                    cx.notify();
                }
            }
            AgentCall::Context(id) => {
                self.agents.room_ui.busy = false;
                if let Some(error) = error {
                    self.agents.room_ui.error = Some(rpc_error(error).into());
                } else {
                    self.agents.room_ui.error = None;
                    self.agents.room_ui.settings = None;
                }
                self.fetch_room_state(&id);
                self.fetch_room_log(&id);
                cx.notify();
            }
            AgentCall::Continue { room, discussion } => {
                self.agents.continuing.remove(&discussion);
                if let Some(error) = error {
                    self.agents.room_ui.error = Some(rpc_error(error).into());
                }
                self.fetch_room_log(&room);
                cx.notify();
            }
            AgentCall::Approve(id) => {
                if self.agents.room_ui.room == id {
                    self.agents.room_ui.busy = false;
                    self.agents.room_ui.error = error.map(|e| rpc_error(e).into());
                }
                self.fetch_room_state(&id);
                self.fetch_room_log(&id);
                cx.notify();
            }
            AgentCall::DefaultSoul => {
                if error.is_none() {
                    self.agents.default_soul = Some(string(response, "soul").trim().to_owned());
                    self.backfill_souls();
                }
            }
            AgentCall::Describe(name) => {
                let Some(default) = self.agents.default_soul.clone() else {
                    return;
                };
                let soul = string(response, "soul").trim().to_owned();
                // Only a persona nobody wrote: the default's copy, or none.
                if error.is_none() && (soul.is_empty() || soul == default) {
                    if let Some(agent) = self.agents.agent(&name).cloned() {
                        let soul = self.soul_for(&agent.name, &agent.title, &agent.description);
                        self.call(
                            "profiles.configure",
                            json!({"name": name, "soul": soul}),
                            Call::Agents(AgentCall::Soul),
                        );
                    }
                }
            }
            AgentCall::Soul => {}
        }
    }

    /// The persona a new or unwritten agent gets.
    fn soul_for(&self, name: &str, title: &str, description: &str) -> String {
        let shown = if title == name { "" } else { title };
        if self.agents.protocol_injected {
            return compose_soul(name, shown, description, None);
        }
        let taken = hermes_taken(&self.agents.roster);
        let mates: Vec<&Agent> = self
            .agents
            .roster
            .iter()
            .filter(|agent| agent.name != name)
            .collect();
        compose_soul(
            name,
            shown,
            description,
            Some((&handle(name, taken), &mates)),
        )
    }

    /// Agents made or edited as agents that still carry the default persona
    /// (cloned from the default profile) get their own, once per connection.
    /// Profiles nobody touched as agents keep their SOUL.md as it is.
    fn backfill_souls(&mut self) {
        if self.agents.default_soul.is_none() {
            let Some(default) = self.agents.roster.iter().find(|agent| agent.is_default) else {
                return;
            };
            let default = default.name.clone();
            if self.agents.soul_checked.insert(String::new()) {
                self.call(
                    "profiles.describe",
                    json!({"name": default}),
                    Call::Agents(AgentCall::DefaultSoul),
                );
            }
            return;
        }
        let names: Vec<String> = self
            .agents
            .roster
            .iter()
            // Filing a plain profile must never rewrite its persona.
            .filter(|agent| agent.enlisted && !agent.is_default && !agent.only_roster_meta())
            .map(|agent| agent.name.clone())
            .filter(|name| !self.agents.soul_checked.contains(name))
            .collect();
        for name in names {
            self.agents.soul_checked.insert(name.clone());
            self.call(
                "profiles.describe",
                json!({"name": name}),
                Call::Agents(AgentCall::Describe(name)),
            );
        }
    }

    /// `groups.changed` names the rooms that moved; none means all of them.
    pub(super) fn groups_changed(&mut self, payload: &Value) {
        let named: Option<Vec<String>> = payload["room_ids"].as_array().map(|ids| {
            ids.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        });
        let open: Vec<String> = self.agents.feeds.keys().cloned().collect();
        for id in open {
            if named.as_ref().is_none_or(|named| named.contains(&id)) {
                self.fetch_room_log(&id);
            }
        }
        let known: Vec<String> = self
            .agents
            .rooms
            .iter()
            .map(|room| room.id.clone())
            .collect();
        for id in known {
            if named.as_ref().is_none_or(|named| named.contains(&id)) {
                self.fetch_room_state(&id);
            }
        }
        if self.agents.groups_capable == Some(true) {
            self.call(
                "groups.list",
                json!({"limit": 100}),
                Call::Agents(AgentCall::Rooms),
            );
        }
    }

    pub(super) fn fetch_room_log(&mut self, id: &str) {
        let feed = self.agents.feeds.entry(id.to_owned()).or_default();
        if feed.loading {
            feed.again = true;
            return;
        }
        let since = feed.cursor;
        let sent = self.call(
            "groups.log",
            json!({"room_id": id, "since_seq": since, "limit": LOG_PAGE}),
            Call::Agents(AgentCall::Log(id.to_owned())),
        );
        if let Some(feed) = self.agents.feeds.get_mut(id) {
            feed.loading = sent;
        }
    }

    // ── Bot Chat ────────────────────────────────────────────────────────

    /// The agent whose Bot Chat the current tab shows.
    pub(super) fn current_bot_chat(&self) -> Option<String> {
        let id = self.selected.as_ref()?;
        self.agents.chat_owner(id).map(str::to_owned)
    }

    pub(super) fn open_bot_chat(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(agent) = self.agents.agent(name).cloned() else {
            return;
        };
        if let Some(id) = agent.chat.clone() {
            self.open_agent_tab(name, &id, window, cx);
            return;
        }
        if !self.agents.opening.insert(name.to_owned()) {
            return;
        }
        let mut params =
            hermes_client_core::create(self.canonical, &uuid::Uuid::new_v4().to_string());
        params["profile"] = json!(name);
        params["title"] = json!(BOT_CHAT_TITLE);
        params["hidden"] = json!(true);
        params["follow_profile_config"] = json!(true);
        let sent = self.call(
            "session.create",
            params,
            Call::Agents(AgentCall::ChatCreate(name.to_owned())),
        );
        if !sent {
            self.agents.opening.remove(name);
        }
        cx.notify();
    }

    fn open_agent_tab(
        &mut self,
        name: &str,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = self
            .agents
            .agent(name)
            .map_or_else(|| name.to_owned(), |agent| agent.title.clone());
        self.agents.bot_chats.insert(id.to_owned(), name.to_owned());
        let summary = Summary {
            id: id.to_owned(),
            title: title.into(),
            pinned: false,
            archived: false,
            unread: false,
            profile: name.to_owned(),
            updated_at: chrono::Utc::now().timestamp(),
            lineage_root: String::new(),
            branch_parent: String::new(),
        };
        self.close_agents(window, cx);
        self.open_session(&summary, true, window, cx);
    }

    pub(super) fn agent_opening(&self, name: &str) -> bool {
        self.agents.opening.contains(name)
    }

    /// `/new` in a Bot Chat compacts it instead: the conversation never resets.
    pub(super) fn compact_bot_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.current_bot_chat().is_none() {
            return false;
        }
        self.notice =
            Some(tr("这个聊天不会重置：Bot Chat 是一段连续的对话，已改为压缩上下文").into());
        self.send_text("/compress".to_owned(), Vec::new(), None, None, window, cx);
        cx.notify();
        true
    }

    /// The text a message goes out with: the user's words plus, when they tag
    /// agents, the identification note.
    pub(super) fn agent_wire_text(&self, key: &str, text: &str) -> Option<String> {
        let profile = self
            .sessions
            .get(key)
            .map(|session| session.profile.as_str())
            .filter(|profile| !profile.is_empty())
            .unwrap_or(&self.profiles.serving);
        let mentioned = resolve_mentions(text, &self.agents.roster, Some(profile));
        let note = mention_note(&mentioned, hermes_taken(&self.agents.roster))?;
        Some(format!("{text}{note}"))
    }

    /// Agents offered by `@` completion, matching what was typed.
    pub(super) fn agent_completions(&self, word: &str) -> Vec<(String, String)> {
        let Some(typed) = word.strip_prefix('@') else {
            return Vec::new();
        };
        if typed.contains(':') {
            return Vec::new();
        }
        let typed = typed.to_lowercase();
        let taken = hermes_taken(&self.agents.roster);
        // An agent doesn't tag itself: leave out the profile this chat runs on
        // (a Bot Chat's own agent), as the official desktop does.
        let active = self
            .current_bot_chat()
            .or_else(|| {
                self.selected
                    .as_ref()
                    .and_then(|key| self.sessions.get(key))
                    .map(|session| session.profile.clone())
                    .filter(|profile| !profile.is_empty())
            })
            .unwrap_or_else(|| self.profiles.serving.clone());
        self.agents
            .roster
            .iter()
            .filter(|agent| agent.name != active)
            // Hidden agents stay taggable, as on the official desktop; only
            // the pet's brain, hidden by default, is not someone to tag.
            .filter(|agent| !(agent.hidden && agent.name == crate::pet::BRAIN_PROFILE))
            .filter_map(|agent| {
                let tag = mention_tag(agent, taken);
                let hit = tag.starts_with(&typed)
                    || agent.name.to_lowercase().starts_with(&typed)
                    || agent.title.to_lowercase().contains(&typed);
                hit.then(|| (format!("@{tag}"), agent.title.clone()))
            })
            .take(8)
            .collect()
    }

    // ── Agent details ──────────────────────────────────────────────────

    fn describe_agent_model(&mut self, name: &str, fallback: String) {
        self.agents.panel.detail_model = Some((name.to_owned(), fallback));
        if !self.agents.describe_unsupported {
            self.call(
                "profiles.describe",
                json!({"name": name}),
                Call::Agents(AgentCall::DetailModel(name.to_owned())),
            );
        }
    }

    fn refresh_agent_details(&mut self, cx: &mut Context<Self>) {
        let Selection::Agent(name) = self.agents.panel.selection.clone() else {
            return;
        };
        if !self.agents.panel.open {
            return;
        }
        // profiles.list reads the raw file. Resolve inherited settings with
        // profiles.describe once per selection, even as the roster refreshes.
        if self.agents.agent(&name).is_some_and(|a| a.model.is_empty()) {
            let cached = self.agents.panel.detail_model.as_ref();
            if cached.is_none_or(|(id, _)| id != &name) {
                self.describe_agent_model(&name, String::new());
            }
        } else {
            self.agents.panel.detail_model = None;
        }
        let Some(gateway) = self.gateway.clone() else {
            return;
        };
        let job = self.runtime.spawn({
            let name = name.clone();
            async move {
                gateway
                    .api(
                        reqwest::Method::GET,
                        "api/cron/jobs",
                        &[("profile", name)],
                        None,
                    )
                    .await
            }
        });
        cx.spawn(async move |view, cx| {
            let Ok(Ok(reply)) = job.await else { return };
            let rows = reply
                .as_array()
                .or_else(|| reply["jobs"].as_array())
                .cloned()
                .unwrap_or_default();
            let routines = rows
                .iter()
                .map(|job| Routine {
                    title: routine_title(string(job, "name")),
                    schedule: json!({
                        "schedule": job["schedule"],
                        "schedule_display": job["schedule_display"],
                    }),
                    enabled: job["enabled"] != false && job["state"] != "paused",
                })
                .collect();
            let _ = view.update(cx, |this, cx| {
                if this.agents.agent(&name).is_some() {
                    this.agents.routines.insert(name, routines);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn open_agent_routines(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The cron manager follows the active tab's profile, so open the
        // agent's chat first.
        self.open_bot_chat(name, window, cx);
        self.open_cron(None, window, cx);
    }

    // ── Panel ───────────────────────────────────────────────────────────

    pub(super) fn open_agents(
        &mut self,
        selection: Selection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.out.is_none() {
            return;
        }
        self.close_cron(window, cx);
        if !self.close_files(window, cx) {
            return;
        }
        self.close_review(window, cx);
        self.close_palette(window, cx);
        self.close_profile_editor(window, cx);
        self.agents.panel.open = true;
        self.agents.panel.error = None;
        self.load_agents(cx);
        match selection {
            Selection::NewAgent => self.start_agent_form(None, window, cx),
            Selection::NewRoom => self.start_room_form(window, cx),
            other => {
                self.agents.panel.selection = other;
                self.refresh_agent_details(cx);
            }
        }
        self.workspace_focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn close_agents(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.agents.panel.open {
            return;
        }
        if let Selection::Agent(profile) = &self.agents.panel.selection {
            self.agents.screens.dismiss(profile, std::time::Instant::now());
        }
        self.agents.panel.open = false;
        self.agents.panel.detail_model = None;
        self.agents.panel.agent_form = None;
        self.agents.panel.room_form = None;
        self.workspace_focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn select_agent(&mut self, name: &str, cx: &mut Context<Self>) {
        self.agents.panel.selection = Selection::Agent(name.to_owned());
        self.agents.panel.agent_form = None;
        self.agents.panel.room_form = None;
        self.agents.panel.error = None;
        self.refresh_agent_details(cx);
        cx.notify();
    }

    pub(super) fn start_agent_form(
        &mut self,
        editing: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let agent = editing
            .as_deref()
            .and_then(|name| self.agents.agent(name))
            .cloned();
        let name = cx.new(|cx| {
            let mut state = gpui_component::input::InputState::new(window, cx)
                .placeholder(tr("英文小写，例如 research"));
            if let Some(agent) = &agent {
                state.set_value(agent.name.clone(), window, cx);
            }
            state
        });
        let title = cx.new(|cx| {
            let mut state = gpui_component::input::InputState::new(window, cx)
                .placeholder(tr("显示名，例如 研究助理"));
            if let Some(agent) = &agent {
                state.set_value(agent.title.clone(), window, cx);
            }
            state
        });
        let description = cx.new(|cx| {
            let mut state = gpui_component::input::TextareaState::new(window, cx)
                .placeholder(tr("它负责什么（可选）"));
            if let Some(agent) = &agent {
                state.set_value(agent.description.clone(), window, cx);
            }
            state
        });
        let loading_config = agent.as_ref().is_some_and(|agent| {
            !self.agents.describe_unsupported
                && self.call(
                    "profiles.describe",
                    json!({"name": agent.name}),
                    Call::Agents(AgentCall::EditorDescribe(title.entity_id())),
                )
        });
        self.agents.panel.agent_form = Some(AgentForm {
            name,
            title,
            description,
            color: agent.as_ref().and_then(|agent| agent.color),
            clone_default: true,
            appearance: agent
                .as_ref()
                .map(|a| appearance(&a.name, &a.title, &a.description, a.color))
                .unwrap_or_default(),
            loading_config,
            config: None,
            confirmation: None,
            editing: agent.map(|agent| agent.name),
        });
        if self
            .agents
            .panel
            .agent_form
            .as_ref()
            .is_some_and(|form| form.editing.is_none())
        {
            self.agents.panel.selection = Selection::NewAgent;
        }
        self.agents.panel.room_form = None;
        self.agents.panel.error = None;
        cx.notify();
    }

    pub(super) fn submit_agent_form(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.agents.panel.agent_form.as_ref() else {
            return;
        };
        if self.agents.panel.busy {
            return;
        }
        let name = form.name.read(cx).value().trim().to_owned();
        let mut fields = form.current_appearance(cx);
        if let Some(editing) = form.editing.clone() {
            let Some(agent) = self.agents.agent(&editing) else {
                return;
            };
            let mut patch = if fields == form.appearance {
                json!({"name": editing})
            } else {
                agent.meta_patch(fields)
            };
            if let Some(config) = &form.config
                && let Err(message) = config.write(&mut patch, cx)
            {
                self.agents.panel.error = Some(message.into());
            } else if patch.as_object().is_some_and(|obj| obj.len() == 1) {
                self.agents.panel.agent_form = None;
                self.agents.panel.error = None;
            } else {
                self.save_agent_edit(patch);
            }
            cx.notify();
            return;
        }
        if !valid_profile_name(&name) {
            self.agents.panel.error =
                Some(tr("名字只能用英文小写字母、数字、- 和 _，并以字母或数字开头").into());
            cx.notify();
            return;
        }
        if self.agents.agent(&name).is_some() {
            self.agents.panel.error = Some(tr("已经有同名的档案了").into());
            cx.notify();
            return;
        }
        fields.retain(|_, value| !value.is_null());
        fields.insert(
            "created".into(),
            json!(chrono::Utc::now().timestamp_millis()),
        );
        let meta = Value::Object(fields);
        let mut params = json!({"name": name});
        if let Some(description) = meta["description"].as_str() {
            params["description"] = json!(description);
        }
        if form.clone_default {
            if let Some(default) = self.agents.roster.iter().find(|agent| agent.is_default) {
                params["clone_from"] = json!(default.name);
            }
        }
        // Its own persona, so it does not introduce itself as the default.
        params["soul"] = json!(self.soul_for(
            &name,
            meta["title"].as_str().unwrap_or_default(),
            meta["description"].as_str().unwrap_or_default(),
        ));
        self.agents.panel.error = None;
        self.agents.panel.busy = self.call(
            "profiles.create",
            params,
            Call::Agents(AgentCall::Create { name, meta }),
        );
        cx.notify();
    }

    pub(super) fn set_agent_hidden(&mut self, name: &str, hidden: bool, cx: &mut Context<Self>) {
        let Some(agent) = self.agents.agent(name) else {
            return;
        };
        let mut fields = Map::new();
        // An explicit false, as the official desktop writes, so unhiding the
        // pet's brain sticks.
        fields.insert("hidden".into(), json!(hidden));
        let patch = agent.meta_patch(fields);
        self.agents.panel.busy = self.call(
            "profiles.configure",
            patch,
            Call::Agents(AgentCall::Configure(name.to_owned())),
        );
        cx.notify();
    }

    pub(super) fn choose_agent_avatar(&mut self, name: &str, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        let name = name.to_owned();
        cx.spawn(async move |view, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let read = std::fs::read(&path);
            let _ = view.update(cx, |this, cx| match read {
                Ok(bytes) if bytes.len() <= 2 * 1024 * 1024 => {
                    let Ok(format) = image::guess_format(&bytes) else {
                        this.agents.panel.error = Some(tr("请选择 PNG、JPEG 或 WebP 图片").into());
                        cx.notify();
                        return;
                    };
                    let mime = match format {
                        image::ImageFormat::Png => "image/png",
                        image::ImageFormat::Jpeg => "image/jpeg",
                        image::ImageFormat::WebP => "image/webp",
                        _ => {
                            this.agents.panel.error =
                                Some(tr("请选择 PNG、JPEG 或 WebP 图片").into());
                            cx.notify();
                            return;
                        }
                    };
                    let data = format!(
                        "data:{mime};base64,{}",
                        base64::engine::general_purpose::STANDARD.encode(&bytes)
                    );
                    this.agents.panel.busy = this.call(
                        "profiles.set_asset",
                        json!({"name": name, "asset": "avatar", "data": data}),
                        Call::Agents(AgentCall::SetAvatar(name.clone())),
                    );
                    cx.notify();
                }
                Ok(_) => {
                    this.agents.panel.error = Some(tr("头像不能超过 2 MB").into());
                    cx.notify();
                }
                Err(error) => {
                    this.agents.panel.error = Some(error.to_string().into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn clear_agent_avatar(&mut self, name: &str, cx: &mut Context<Self>) {
        self.agents.avatars.remove(name);
        self.agents.panel.busy = self.call(
            "profiles.set_asset",
            json!({"name": name, "asset": "avatar", "clear": true}),
            Call::Agents(AgentCall::SetAvatar(name.to_owned())),
        );
        cx.notify();
    }

    // ── Group chats ─────────────────────────────────────────────────────

    pub(super) fn start_room_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = cx.new(|cx| {
            gpui_component::input::InputState::new(window, cx).placeholder(tr("群聊名字"))
        });
        self.agents.panel.room_form = Some(RoomForm {
            name,
            picked: Vec::new(),
        });
        self.agents.panel.agent_form = None;
        self.agents.panel.selection = Selection::NewRoom;
        self.agents.panel.error = None;
        // Who may take a seat changes as agents are made; ask again.
        self.call(
            "groups.capabilities",
            json!({}),
            Call::Agents(AgentCall::Capabilities),
        );
        cx.notify();
    }

    pub(super) fn seatable(&self, name: &str) -> bool {
        self.agents.seatable.iter().any(|seat| seat == name)
    }

    pub(super) fn toggle_room_member(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(form) = self.agents.panel.room_form.as_mut() else {
            return;
        };
        if let Some(index) = form.picked.iter().position(|picked| picked == name) {
            form.picked.remove(index);
        } else if form.picked.len() < MAX_MEMBERS {
            form.picked.push(name.to_owned());
        }
        cx.notify();
    }

    pub(super) fn submit_room_form(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.agents.panel.room_form.as_ref() else {
            return;
        };
        if self.agents.panel.busy {
            return;
        }
        let picked: Vec<_> = form
            .picked
            .iter()
            .filter_map(|name| self.agents.agent(name))
            .collect();
        if !(MIN_MEMBERS..=MAX_MEMBERS).contains(&picked.len()) {
            self.agents.panel.error = Some(tr("群聊需要 2 到 6 个成员").into());
            cx.notify();
            return;
        }
        let mut name = form.name.read(cx).value().trim().to_owned();
        if name.is_empty() {
            name = picked
                .iter()
                .map(|agent| agent.title.as_str())
                .collect::<Vec<_>>()
                .join("、");
        }
        let members = room_members(&picked, hermes_taken(&self.agents.roster));
        let id = format!("room-{}", uuid::Uuid::new_v4().simple());
        self.agents.panel.error = None;
        self.agents.panel.busy = self.call(
            "groups.create",
            json!({"room_id": id, "name": name, "members": members}),
            Call::Agents(AgentCall::RoomCreate(id.clone())),
        );
        cx.notify();
    }

    pub(super) fn room_draft(&self, id: &str) -> Option<&RoomDraft> {
        self.workspace()?.room_drafts.get(id)
    }

    pub(super) fn pending_room_post(&self, id: &str) -> Option<&PendingRoomPost> {
        self.room_draft(id)?.pending.as_ref()
    }

    pub(super) fn room_post_locked(&self, id: &str) -> bool {
        self.pending_room_post(id).is_some()
            || self
                .agents
                .feeds
                .get(id)
                .is_some_and(|f| f.sending.is_some())
    }

    fn room_post_confirmed(
        &mut self,
        room: &str,
        event: &str,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        if self.pending_room_post(room).is_none_or(|p| p.id != event) {
            return;
        }
        let workspace = self.workspace_mut();
        let Some(post) = workspace.room_drafts.remove(room).and_then(|d| d.pending) else {
            return;
        };
        if let Some(files) = workspace.draft_files.get_mut(&post.key) {
            files.retain(|file| !post.files.contains(file));
            if files.is_empty() {
                workspace.draft_files.remove(&post.key);
            }
        }
        if let Some(feed) = self.agents.feeds.get_mut(room) {
            feed.sending = None;
            feed.post_error = None;
        }
        if self.agents.room_ui.room == room
            && let Some(input) = self.agents.room_ui.composer.clone()
            && let Some(window) = window
        {
            input.update(cx, |field, cx| field.set_value("", window, cx));
        }
        self.persist(cx);
        cx.notify();
    }

    pub(super) fn cancel_room_reply(&mut self, cx: &mut Context<Self>) {
        let id = self.agents.room_ui.room.clone();
        if !self.room_post_locked(&id)
            && let Some(draft) = self.workspace_mut().room_drafts.get_mut(&id)
        {
            draft.reply = None;
            self.schedule_save(cx);
            cx.notify();
        }
    }

    pub(super) fn reply_in_room(&mut self, seq: u64, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.agents.room_ui.room.clone();
        if self.room_post_locked(&id) {
            return;
        }
        let Some(feed) = self.agents.feeds.get(&id) else {
            return;
        };
        let Some(event) = feed.events.iter().find(|e| e.seq == seq) else {
            return;
        };
        let reply = event.reply();
        let author = (event.kind == "message.member").then(|| event.member.clone());
        self.workspace_mut()
            .room_drafts
            .entry(id.clone())
            .or_default()
            .reply = reply;
        self.schedule_save(cx);
        let member = self.agents.room(&id).and_then(|r| {
            r.members
                .iter()
                .find(|m| Some(&m.member_id) == author.as_ref())
        });
        if let Some(input) = &self.agents.room_ui.composer {
            input.update(cx, |field, cx| {
                if let Some(member) = member {
                    let tag = format!("@{}", member.handle);
                    let draft = field.value();
                    if draft.split_whitespace().next() != Some(tag.as_str()) {
                        field.set_value(format!("{tag} {draft}"), window, cx);
                    }
                }
                field.focus(window, cx);
            });
        }
        cx.notify();
    }

    pub(super) fn send_room_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.active_room() else {
            return;
        };
        if self.agents.room_ui.room != id || self.agents.groups_capable != Some(true) {
            return;
        }
        let Some(composer) = self.agents.room_ui.composer.clone() else {
            return;
        };
        if self
            .agents
            .feeds
            .get(&id)
            .is_some_and(|f| f.sending.is_some())
        {
            return;
        }
        if let Some(post) = self.pending_room_post(&id).cloned() {
            if self.out.is_some() {
                self.dispatch_room_post(id, post, true, cx);
            }
            return;
        }
        if self.room_mention_open(window, cx) {
            self.choose_room_mention(None, window, cx);
            return;
        }
        let text = composer.read(cx).value().trim().to_owned();
        let files = self.draft_files();
        if (text.is_empty() && files.is_empty())
            || self.clipboard_loading()
            || (!files.is_empty() && !self.agents.methods.contains("groups.attachment.upload"))
            || self.out.is_none()
        {
            return;
        }
        let key = self.key();
        let event = uuid::Uuid::new_v4().simple().to_string();
        let draft = self
            .workspace_mut()
            .room_drafts
            .entry(id.clone())
            .or_default();
        draft.text = text.clone();
        let thread = draft
            .reply
            .as_ref()
            .map_or_else(|| event.clone(), |r| r.thread.clone());
        let feed = self.agents.feeds.entry(id.clone()).or_default();
        feed.sending = Some(event.clone());
        feed.post_error = None;
        self.continue_post(
            RoomPost {
                room: id,
                key,
                text,
                id: event,
                thread,
                files,
                manifest: Vec::new(),
            },
            cx,
        );
        cx.notify();
    }

    fn room_mentions_changed(&mut self, cx: &mut Context<Self>) {
        let Some(composer) = self.agents.room_ui.composer.clone() else {
            return;
        };
        let (value, cursor) = {
            let field = composer.read(cx);
            (field.value().to_string(), field.cursor())
        };
        let room = self.agents.room_ui.room.clone();
        if !self.room_post_locked(&room)
            && self.room_draft(&room).map_or("", |d| d.text.as_str()) != value
        {
            self.workspace_mut()
                .room_drafts
                .entry(room)
                .or_default()
                .text = value.clone();
            self.schedule_save(cx);
            cx.notify();
        }
        let token = mention_token(&value, cursor);
        let mention = &self.agents.room_ui.mention;
        if token == mention.token {
            return;
        }
        let rows = match &token {
            Some((_, word)) => self.room_mention_rows(&self.agents.room_ui.room, word),
            None => Vec::new(),
        };
        let mention = &mut self.agents.room_ui.mention;
        mention.token = token;
        mention.rows = rows;
        mention.selected = 0;
        mention.scroll = gpui::ScrollHandle::new();
        cx.notify();
    }

    /// The room's members whose tag, name or title starts with `word`, then `@all`.
    fn room_mention_rows(&self, room: &str, word: &str) -> Vec<(String, String)> {
        let Some(room) = self.agents.room(room) else {
            return Vec::new();
        };
        let word = word.to_lowercase();
        let mut rows: Vec<(String, String)> = room
            .members
            .iter()
            .filter_map(|member| {
                let title = self
                    .agents
                    .agent(&member.profile)
                    .map(|agent| agent.title.clone())
                    .filter(|title| !title.is_empty())
                    .unwrap_or_else(|| member.display_name.clone());
                let hit = member.handle.to_lowercase().starts_with(&word)
                    || member.profile.to_lowercase().starts_with(&word)
                    || title.to_lowercase().contains(&word);
                hit.then(|| (format!("@{}", member.handle), title))
            })
            .collect();
        if "all".starts_with(&word) {
            rows.push(("@all".to_owned(), tr("所有成员").to_owned()));
        }
        rows
    }

    pub(super) fn room_mention_open(&self, window: &Window, cx: &Context<Self>) -> bool {
        let mention = &self.agents.room_ui.mention;
        mention.token.is_some()
            && mention.token != mention.dismissed
            && !mention.rows.is_empty()
            && self
                .agents
                .room_ui
                .composer
                .as_ref()
                .is_some_and(|composer| gpui::Focusable::focus_handle(composer.read(cx), cx).is_focused(window))
    }

    pub(super) fn move_room_mention(&mut self, previous: bool, cx: &mut Context<Self>) {
        let mention = &mut self.agents.room_ui.mention;
        let count = mention.rows.len();
        if count > 0 {
            let delta = if previous { count - 1 } else { 1 };
            mention.selected = (mention.selected + delta) % count;
            mention.scroll.scroll_to_item(1 + mention.selected);
            cx.notify();
        }
    }

    pub(super) fn dismiss_room_mention(&mut self, cx: &mut Context<Self>) {
        let mention = &mut self.agents.room_ui.mention;
        mention.dismissed = mention.token.clone();
        cx.notify();
    }

    pub(super) fn choose_room_mention(
        &mut self,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mention = &self.agents.room_ui.mention;
        let Some((range, _)) = mention.token.clone() else {
            return;
        };
        let Some((tag, _)) = mention.rows.get(index.unwrap_or(mention.selected)).cloned() else {
            return;
        };
        let Some(composer) = self.agents.room_ui.composer.clone() else {
            return;
        };
        composer.update(cx, |field, cx| {
            use gpui::EntityInputHandler as _;
            let value = field.value().to_string();
            if value.get(range.clone()).is_none() {
                return;
            }
            let utf16 = value[..range.start].encode_utf16().count()
                ..value[..range.end].encode_utf16().count();
            let spaced = value[range.end..].chars().next().is_some_and(char::is_whitespace);
            let insert = if spaced { tag } else { format!("{tag} ") };
            field.replace_text_in_range(Some(utf16), &insert, window, cx);
            field.focus(window, cx);
        });
        self.room_mentions_changed(cx);
        self.dismiss_room_mention(cx);
    }

    pub(super) fn stop_room(&mut self, id: &str, cx: &mut Context<Self>) {
        self.agents.room_ui.busy = self.call(
            "groups.stop",
            json!({"room_id": id, "cancel_id": uuid::Uuid::new_v4().simple().to_string()}),
            Call::Agents(AgentCall::RoomAction(id.to_owned())),
        );
        cx.notify();
    }

    pub(super) fn continue_room(&mut self, id: &str, discussion: &str, cx: &mut Context<Self>) {
        if self.agents.continuing.contains(discussion) {
            return;
        }
        let sent = self.call(
            "groups.continue",
            json!({"room_id": id, "discussion_event_id": discussion}),
            Call::Agents(AgentCall::Continue {
                room: id.to_owned(),
                discussion: discussion.to_owned(),
            }),
        );
        if sent {
            self.agents.continuing.insert(discussion.to_owned());
        }
        cx.notify();
    }

    /// Act only on the exact attempt still offered in the most recent state.
    pub(super) fn answer_room_action(
        &mut self,
        id: &str,
        action: &Value,
        choice: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let Some(method) = action_method(action, choice) else {
            return;
        };
        if self.agents.room_ui.room != id
            || self.agents.room_ui.busy
            || !self.agents.methods.contains(method)
            || !self
                .agents
                .states
                .get(id)
                .is_some_and(|s| s.pending.contains(action))
        {
            return;
        }
        if method == "groups.discard" && self.agents.room_ui.discard.as_ref() != Some(action) {
            self.agents.room_ui.discard = Some(action.clone());
            cx.notify();
            return;
        }
        self.agents.room_ui.discard = None;
        let mut params = json!({
            "room_id": id,
            "member_id": action["member_id"],
            "task_id": action["task_id"],
            "execution_generation": action["execution_generation"],
        });
        if let Some(choice) = choice {
            params["choice"] = json!(choice);
            params["request_id"] = action["request_id"].clone();
        }
        self.agents.room_ui.busy = self.call(
            method,
            params,
            Call::Agents(AgentCall::Approve(id.to_owned())),
        );
        cx.notify();
    }

    pub(super) fn start_room_rename(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self
            .agents
            .room(id)
            .map(|room| room.name.clone())
            .unwrap_or_default();
        let field = cx.new(|cx| {
            let mut state = gpui_component::input::InputState::new(window, cx);
            state.set_value(current, window, cx);
            state
        });
        field.update(cx, |field, cx| field.focus(window, cx));
        self.agents.room_ui.rename = Some(field);
        cx.notify();
    }

    pub(super) fn submit_room_rename(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(field) = self.agents.room_ui.rename.take() else {
            return;
        };
        let name = field.read(cx).value().trim().to_owned();
        if name.is_empty() || self.agents.room(id).is_some_and(|room| room.name == name) {
            cx.notify();
            return;
        }
        self.agents.room_ui.busy = self.call(
            "groups.rename",
            json!({"room_id": id, "event_id": uuid::Uuid::new_v4().simple().to_string(), "name": name}),
            Call::Agents(AgentCall::RoomAction(id.to_owned())),
        );
        cx.notify();
    }

    pub(super) fn disband_room(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.agents.room_ui.confirm_disband {
            self.agents.room_ui.confirm_disband = true;
            cx.notify();
            return;
        }
        self.agents.room_ui.busy = self.call(
            "groups.disband",
            json!({"room_id": id}),
            Call::Agents(AgentCall::RoomAction(id.to_owned())),
        );
        cx.notify();
    }

    // ── Group settings ──────────────────────────────────────────────────

    pub(super) fn toggle_room_settings(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.agents.room_ui.settings.take().is_some() {
            cx.notify();
            return;
        }
        let state = self.agents.states.get(id).cloned().unwrap_or_default();
        let purpose = cx.new(|cx| {
            let mut field = gpui_component::input::InputState::new(window, cx)
                .placeholder(tr("用一句话说明这个群聊的用途"));
            field.set_value(state.purpose.clone(), window, cx);
            field
        });
        let notes = cx.new(|cx| {
            let mut field = gpui_component::input::TextareaState::new(window, cx)
                .placeholder(tr("每位成员都应记住的事项"));
            field.set_value(state.notes.clone(), window, cx);
            field
        });
        let lead = Some(state.lead.clone())
            .filter(|lead| !lead.is_empty())
            .or_else(|| {
                self.agents
                    .room(id)
                    .and_then(|room| room.members.first())
                    .map(|member| member.member_id.clone())
            })
            .unwrap_or_default();
        self.call(
            "groups.capabilities",
            json!({}),
            Call::Agents(AgentCall::Capabilities),
        );
        self.agents.room_ui.settings = Some(RoomSettings {
            editor: None,
            routing: state.routing.clone(),
            lead,
            purpose,
            notes,
        });
        self.agents.room_ui.rename = None;
        self.agents.room_ui.confirm_disband = false;
        cx.notify();
    }

    pub(super) fn edit_members(&mut self, cx: &mut Context<Self>) {
        let Some(room) = self.agents.room(&self.agents.room_ui.room) else {
            return;
        };
        let editor = MemberEditor::new(room, &self.agents);
        if let Some(settings) = &mut self.agents.room_ui.settings {
            settings.editor = Some(editor);
            self.agents.room_ui.error = None;
            cx.notify();
        }
    }

    pub(super) fn membership_busy(&self, id: &str) -> bool {
        self.agents.states.get(id).is_some_and(|s| {
            s.working
                || !s.pending.is_empty()
                || s.counts.get("indeterminate").copied().unwrap_or(0) > 0
        }) || self.agents.feeds.get(id).is_some_and(|f| {
            f.sending.is_some()
                || (self
                    .agents
                    .states
                    .get(id)
                    .is_none_or(|s| s.activity.is_none())
                    && !replying(&f.events).is_empty())
        })
    }

    pub(super) fn save_members(&mut self, cx: &mut Context<Self>) {
        let ui = &self.agents.room_ui;
        if ui.busy
            || self.membership_busy(&ui.room)
            || !self.agents.methods.contains("groups.members.update")
        {
            return;
        }
        let Some(params) = ui
            .settings
            .as_ref()
            .and_then(|s| s.editor.as_ref())
            .and_then(|editor| editor.request(&self.agents))
        else {
            return;
        };
        self.agents.room_ui.busy = self.call(
            "groups.members.update",
            params,
            Call::Agents(AgentCall::Members(ui.room.clone())),
        );
        cx.notify();
    }

    pub(super) fn save_room_settings(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(settings) = self.agents.room_ui.settings.as_ref() else {
            return;
        };
        if self.agents.room_ui.busy {
            return;
        }
        let purpose = settings.purpose.read(cx).value().trim().to_owned();
        let notes = settings.notes.read(cx).value().trim().to_owned();
        if purpose.chars().count() > PURPOSE_LIMIT {
            self.agents.room_ui.error = Some(tr("用途最多 500 个字").into());
            cx.notify();
            return;
        }
        if notes.len() > NOTES_LIMIT {
            self.agents.room_ui.error = Some(tr("共享笔记最多 4 KB").into());
            cx.notify();
            return;
        }
        let mut params = json!({
            "room_id": id,
            "event_id": uuid::Uuid::new_v4().simple().to_string(),
            "purpose": purpose,
            "notes": notes,
            "routing": settings.routing,
        });
        if settings.routing == "lead" {
            params["lead_member_id"] = json!(settings.lead);
        }
        self.agents.room_ui.error = None;
        self.agents.room_ui.busy = self.call(
            "groups.context",
            params,
            Call::Agents(AgentCall::Context(id.to_owned())),
        );
        cx.notify();
    }

    // ── Group chat tabs ─────────────────────────────────────────────────

    /// The group chat the active tab shows.
    pub(super) fn active_room(&self) -> Option<String> {
        let workspace = self.workspace()?;
        let active = workspace.active_tab.as_deref()?;
        workspace
            .tabs
            .iter()
            .find(|tab| tab.id == active)
            .and_then(|tab| tab.room_id())
            .map(str::to_owned)
    }

    /// Opens a group chat in a tab of its own, like any chat.
    pub(super) fn open_room(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.close_agents(window, cx);
        let name = self
            .agents
            .room(id)
            .map(|room| room.name.clone())
            .unwrap_or_else(|| tr("群聊").to_owned());
        let profile = self.active_profile().to_owned();
        let tab = crate::settings::ChatTab::room(id, &name, &profile);
        let tab_id = tab.id.clone();
        let workspace = self.workspace_mut();
        if !workspace.tabs.iter().any(|existing| existing.id == tab_id) {
            workspace.tabs.push(tab);
        }
        self.select_tab(&tab_id, window, cx);
    }

    /// Called when a room tab becomes active.
    pub(super) fn enter_room(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_room_composer(id, window, cx);
        if let Some(composer) = self.agents.room_ui.composer.clone() {
            composer.update(cx, |field, cx| field.focus(window, cx));
        }
        self.fetch_room_log(id);
        self.fetch_room_state(id);
        self.mark_room_seen(id, cx);
    }

    pub(super) fn ensure_room_composer(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.agents.room_ui.room == id && self.agents.room_ui.composer.is_some() {
            return;
        }
        let draft = self
            .room_draft(id)
            .map(|d| d.text.clone())
            .unwrap_or_default();
        let composer = cx.new(|cx| {
            let mut field = gpui_component::input::InputState::new(window, cx)
                .placeholder(tr("发消息，用 @ 点名某个成员，@all 叫所有人"));
            field.set_value(draft, window, cx);
            field
        });
        let events = vec![
            cx.subscribe_in(&composer, window, |this, _, event, window, cx| {
                if let gpui_component::input::InputEvent::PressEnter { shift: false, .. } = event {
                    this.send_room_message(window, cx);
                }
            }),
            cx.observe(&composer, |this, _, cx| this.room_mentions_changed(cx)),
        ];
        self.agents.room_ui = RoomUi {
            room: id.to_owned(),
            composer: Some(composer),
            _composer_events: events,
            ..RoomUi::default()
        };
        if !self.agents.feeds.contains_key(id) {
            self.fetch_room_log(id);
            self.fetch_room_state(id);
        }
    }

    pub(super) fn fetch_room_state(&mut self, id: &str) {
        self.call(
            "groups.state",
            json!({"room_id": id}),
            Call::Agents(AgentCall::State(id.to_owned())),
        );
    }

    /// Keeps room tabs' titles current and closes the tabs of rooms that are gone.
    fn sync_room_tabs(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        let rooms: HashMap<String, String> = self
            .agents
            .rooms
            .iter()
            .map(|room| (room.id.clone(), room.name.clone()))
            .collect();
        let Some(workspace) = self.workspace() else {
            return;
        };
        let gone: Vec<String> = workspace
            .tabs
            .iter()
            .filter(|tab| tab.room_id().is_some_and(|id| !rooms.contains_key(id)))
            .map(|tab| tab.id.clone())
            .collect();
        let renamed = workspace.tabs.iter().any(|tab| {
            tab.room_id()
                .and_then(|id| rooms.get(id))
                .is_some_and(|name| name != &tab.title)
        });
        if renamed {
            for tab in &mut self.workspace_mut().tabs {
                if let Some(name) = tab.room_id().and_then(|id| rooms.get(id)) {
                    tab.title = name.clone();
                }
            }
            self.persist(cx);
        }
        if let Some(window) = window {
            for tab in gone {
                self.close_chat_tabs(&tab, super::TabClose::Current, window, cx);
            }
        }
        // A room tab restored at launch rendered before the gateway answered, so its first fetch went nowhere.
        if let Some(id) = self.active_room().filter(|id| rooms.contains_key(id))
            && self
                .agents
                .feeds
                .get(&id)
                .is_none_or(|feed| !feed.loading && feed.cursor == 0 && feed.events.is_empty())
        {
            self.fetch_room_log(&id);
            self.fetch_room_state(&id);
        }
        let latest: Vec<(String, u64)> = self
            .agents
            .rooms
            .iter()
            .map(|room| (room.id.clone(), room.latest_seq))
            .collect();
        let seen = &mut self.workspace_mut().room_seen;
        let mut changed = false;
        for (id, seq) in latest {
            if !seen.contains_key(&id) {
                seen.insert(id, seq);
                changed = true;
            }
        }
        seen.retain(|id, _| rooms.contains_key(id));
        if changed {
            self.persist(cx);
        }
    }

    pub(super) fn mark_room_seen(&mut self, id: &str, cx: &mut Context<Self>) {
        let latest = self
            .agents
            .room(id)
            .map(|room| room.latest_seq)
            .into_iter()
            .chain(self.agents.feeds.get(id).map(|feed| feed.cursor))
            .max()
            .unwrap_or_default();
        let seen = self
            .workspace_mut()
            .room_seen
            .entry(id.to_owned())
            .or_default();
        if *seen < latest {
            *seen = latest;
            self.persist(cx);
        }
    }

    /// An agent's Bot Chat counts as read up to now the first time it is seen,
    /// and whenever its tab is open.
    fn seed_agent_seen(&mut self, cx: &mut Context<Self>) {
        let current = self.current_bot_chat();
        let rows: Vec<(String, f64)> = self
            .agents
            .roster
            .iter()
            .map(|agent| (agent.name.clone(), agent.last_active))
            .collect();
        let seen = &mut self.workspace_mut().agent_seen;
        let mut changed = false;
        for (name, active) in rows {
            let entry = seen.entry(name.clone()).or_insert_with(|| {
                changed = true;
                active
            });
            if (current.as_deref() == Some(name.as_str()) || *entry > active) && *entry != active {
                *entry = active;
                changed = true;
            }
        }
        if changed {
            self.persist(cx);
        }
    }

    pub(super) fn mark_agent_seen(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(active) = self.agents.agent(name).map(|agent| agent.last_active) else {
            return;
        };
        let seen = self
            .workspace_mut()
            .agent_seen
            .entry(name.to_owned())
            .or_default();
        if *seen < active {
            *seen = active;
            self.persist(cx);
        }
    }

    pub(super) fn agent_activity(&self, agent: &Agent) -> Option<Activity> {
        let session = agent
            .chat_tip
            .iter()
            .chain(agent.chat.iter())
            .find_map(|id| self.sessions.get(id));
        if session.is_some_and(|session| !session.prompts.is_empty()) {
            return Some(Activity::NeedsYou);
        }
        if agent.working
            || self.agent_opening(&agent.name)
            || session.is_some_and(|session| session.running)
        {
            return Some(Activity::Working);
        }
        let current = self.current_bot_chat();
        let seen = self
            .workspace()
            .and_then(|workspace| workspace.agent_seen.get(&agent.name).copied())
            .unwrap_or(agent.last_active);
        (current.as_deref() != Some(agent.name.as_str()) && agent.last_active > seen + 0.5)
            .then_some(Activity::Unread)
    }

    pub(super) fn room_activity(&self, room: &Room) -> Option<Activity> {
        let state = self.agents.states.get(&room.id);
        if state.is_some_and(|state| {
            state.approvals().next().is_some()
                || state.pending.iter().any(|a| a["kind"] == "discard")
        }) {
            return Some(Activity::NeedsYou);
        }
        if state.is_some_and(RoomState::failed) {
            return Some(Activity::Failed);
        }
        let live = self
            .agents
            .feeds
            .get(&room.id)
            .is_some_and(|feed| !replying(&feed.events).is_empty());
        if live || state.is_some_and(|state| state.working) {
            return Some(Activity::Working);
        }
        let seen = self
            .workspace()
            .and_then(|workspace| workspace.room_seen.get(&room.id).copied())
            .unwrap_or(room.latest_seq);
        (self.active_room().as_deref() != Some(room.id.as_str()) && room.latest_seq > seen)
            .then_some(Activity::Unread)
    }
}

/// A routine's own name, without the classic `[bot:<name>]` prefix.
pub(super) fn routine_title(name: &str) -> String {
    let trimmed = name.trim();
    if let Some(rest) = trimmed.strip_prefix("[bot:") {
        if let Some((_, title)) = rest.split_once(']') {
            return title.trim().to_owned();
        }
    }
    trimmed.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(name: &str, title: Option<&str>) -> Agent {
        let mut row = json!({"name": name, "is_default": name == "default"});
        if let Some(title) = title {
            row["ui_meta"] = json!({"hermes-bots": {"title": title}});
        }
        Agent::from_wire(&row, 0.).unwrap()
    }

    #[test]
    fn roster_row_reads_meta_chat_and_revision() {
        let row = json!({
            "name": "ops", "is_default": false, "model": "gpt", "has_avatar": true,
            "display_name": "", "description": "core text",
            "ui_meta_revisions": {"hermes-bots": 3},
            "ui_meta": {"hermes-bots": {"title": "Ops Desk", "color": "#3e8e83", "hidden": true}},
            "canonical_session": {"id": "s1", "resolved_id": "s2", "preview": "hi", "last_active": 10.0},
            "worker_session": {"last_active": 95.0},
        });
        let agent = Agent::from_wire(&row, 100.).unwrap();
        assert_eq!(agent.title, "Ops Desk");
        assert_eq!(agent.description, "core text");
        assert_eq!(agent.color, Some(0x3e8e83));
        assert!(agent.enlisted && agent.hidden && agent.has_avatar && agent.working);
        assert!(agent.is_chat("s1") && agent.is_chat("s2") && !agent.is_chat("s3"));
        assert_eq!(agent.preview, "hi");
        let patch = agent.meta_patch(Map::new());
        assert_eq!(patch["ui_meta_expected_revisions"]["hermes-bots"], 3);
        assert_eq!(patch["ui_meta"]["hermes-bots"]["title"], "Ops Desk");
        assert!(patch["ui_meta"]["hermes-bots"]["created"].is_i64());
    }

    #[test]
    fn details_prefer_the_profiles_own_model_over_fallbacks() {
        let mut agents = Agents::default();
        let mut default = agent("default", None);
        default.model = "gateway-default".into();
        agents.roster.push(default);
        let mut copy = agent("work-2", Some("Work (copy)"));
        assert_eq!(agents.detail_model(&copy), "gateway-default");
        agents.panel.detail_model = Some((copy.name.clone(), "inherited".into()));
        assert_eq!(agents.detail_model(&copy), "inherited");
        assert_eq!(agents.detail_model(&agent("other", None)), "gateway-default");
        copy.model = "custom".into();
        assert_eq!(agents.detail_model(&copy), "custom");
    }

    #[test]
    fn every_profile_is_listed_and_the_pet_brain_starts_hidden() {
        let mut agents = Agents::default();
        agents.roster = vec![
            agent("default", None),
            agent("plain", None),
            agent("ops", Some("Ops")),
            agent(crate::pet::BRAIN_PROFILE, None),
        ];
        let listed: Vec<_> = agents.listed().iter().map(|a| a.name.clone()).collect();
        assert_eq!(listed.len(), 3);
        assert!(listed.contains(&"plain".to_owned()) && listed.contains(&"default".to_owned()));
        let hidden: Vec<_> = agents.hidden().iter().map(|a| a.name.clone()).collect();
        assert_eq!(hidden, vec![crate::pet::BRAIN_PROFILE.to_owned()]);
        // Unhiding writes an explicit false, which wins over the default.
        let row = json!({"name": crate::pet::BRAIN_PROFILE, "ui_meta": {"hermes-bots": {"hidden": false}}});
        assert!(!Agent::from_wire(&row, 0.).unwrap().hidden);
        let row = json!({"name": "plain", "ui_meta": {"hermes-bots": {"hidden": true}}});
        assert!(Agent::from_wire(&row, 0.).unwrap().hidden);
    }

    #[test]
    fn plain_profile_is_not_enlisted_and_default_is_hermes() {
        let default = agent("default", None);
        assert!(!default.enlisted && !default.hidden);
        assert_eq!(default.title, "Hermes");
        assert_eq!(handle("default", false), "hermes");
        assert_eq!(handle("default", true), "default");
        let patch = default.meta_patch(Map::new());
        assert_eq!(patch["ui_meta"]["hermes-bots"]["title"], "Hermes");
        assert!(patch.get("ui_meta_expected_revisions").is_none());
    }

    #[test]
    fn meta_patch_removes_nulls_and_keeps_other_keys() {
        let row = json!({"name": "a", "ui_meta": {"hermes-bots": {"title": "A", "sectionId": "x", "image": "big"}}});
        let agent = Agent::from_wire(&row, 0.).unwrap();
        let mut fields = Map::new();
        fields.insert("title".into(), Value::Null);
        fields.insert("color".into(), json!("#112233"));
        let block = &agent.meta_patch(fields)["ui_meta"]["hermes-bots"];
        assert_eq!(block["sectionId"], "x");
        assert_eq!(block["color"], "#112233");
        assert!(block.get("image").is_none());
        // A missing title is filled from the roster so the block stays usable.
        assert_eq!(block["title"], "A");
    }

    #[test]
    fn name_forms_match_official_slugs() {
        assert_eq!(
            name_forms("Research Buddy"),
            ["research-buddy", "researchbuddy"]
        );
        assert_eq!(name_forms("ops"), ["ops"]);
        assert!(name_forms("研究助理").is_empty());
        assert!(name_forms("All").is_empty());
        assert!(name_forms("hermes").is_empty());
    }

    #[test]
    fn mentions_resolve_by_handle_title_and_previous_name() {
        let mut research = agent("research", Some("Research Buddy"));
        research.previous_names = vec!["scout".into()];
        let roster = vec![agent("default", None), research, agent("ops", Some("运维"))];
        let names = |text: &str, active: Option<&str>| -> Vec<String> {
            resolve_mentions(text, &roster, active)
                .into_iter()
                .map(|agent| agent.name.clone())
                .collect()
        };
        assert_eq!(
            names("@research-buddy and @OPS please", None),
            ["research", "ops"]
        );
        assert_eq!(names("ask @hermes", None), ["default"]);
        assert_eq!(names("ask @scout", None), ["research"]);
        assert_eq!(names("mail me at a@ops.com", None), Vec::<String>::new());
        assert_eq!(
            names("`@ops` and ```\n@research\n```", None),
            Vec::<String>::new()
        );
        assert_eq!(names("@ops @ops", None), ["ops"]);
        assert_eq!(names("@ops hi", Some("ops")), Vec::<String>::new());
        assert_eq!(names("@nobody", None), Vec::<String>::new());
    }

    #[test]
    fn ambiguous_titles_do_not_resolve() {
        let roster = vec![agent("a", Some("Helper")), agent("b", Some("Helper"))];
        assert!(resolve_mentions("@helper", &roster, None).is_empty());
        assert_eq!(resolve_mentions("@b", &roster, None)[0].name, "b");
    }

    #[test]
    fn note_matches_official_wording() {
        let roster = vec![
            agent("research", Some("Research Buddy")),
            agent("default", None),
        ];
        let mentioned = resolve_mentions("@research-buddy @hermes", &roster, None);
        let note = mention_note(&mentioned, false).unwrap();
        assert!(note.starts_with(
            "\n\n[@mentions resolved from the Bot Mode roster — the user is referring to: @research = agent profile \"research\" (\"Research Buddy\"); @hermes = agent profile \"default\"."
        ));
        assert!(note.ends_with("agent messaging is unavailable here — say so.]"));
        assert!(mention_note(&[], false).is_none());
    }

    #[test]
    fn tags_prefer_friendly_slug() {
        assert_eq!(
            mention_tag(&agent("research", Some("Research Buddy")), false),
            "research-buddy"
        );
        assert_eq!(mention_tag(&agent("ops", Some("运维")), false), "ops");
        assert_eq!(mention_tag(&agent("default", None), false), "hermes");
    }

    #[test]
    fn profile_names() {
        assert!(valid_profile_name("research_2") && valid_profile_name("ops-desk"));
        assert!(
            !valid_profile_name("Ops")
                && !valid_profile_name("-x")
                && !valid_profile_name("default")
        );
        assert!(!valid_profile_name("研究"));
    }

    #[test]
    fn room_roster_has_unique_unreserved_handles() {
        let picked = [
            agent("default", None),
            agent("ops", Some("Ops")),
            agent("all", None),
        ];
        let refs: Vec<_> = picked.iter().collect();
        let members = room_members(&refs, false);
        assert_eq!(members[0]["handle"], "hermes");
        assert_eq!(members[0]["profile"], "default");
        assert_eq!(members[0]["display_name"], "Hermes");
        assert_eq!(members[1]["handle"], "ops");
        assert_eq!(members[1]["display_name"], "Ops");
        assert_eq!(members[2]["handle"], "all2");
        assert!(members[2].get("display_name").is_none());
    }

    #[test]
    fn membership_preserves_existing_seats_and_revision() {
        let room = Room::from_wire(&json!({"room_id":"r","revision":4,"members":[
            {"member_id":"remote","profile":"ops","handle":"peer","target":{"kind":"peer","install_id":"p"}},
            {"member_id":"gone","profile":"old","handle":"old"}
        ]})).unwrap();
        let mut agents = Agents::default();
        agents.roster.push(agent("ops", None));
        agents.seatable.push("ops".into());
        let mut editor = MemberEditor::new(&room, &agents);
        assert!(editor.request(&agents).is_none());
        editor.toggle("gone");
        assert!(editor.request(&agents).is_none());
        editor.toggle("ops");
        let request = editor.request(&agents).unwrap();
        assert_eq!(request["expected_revision"], 4);
        assert_eq!(request["members"][0], room.members[0].wire);
        assert_eq!(request["members"][1]["profile"], "ops");
        assert_eq!(editor.request(&agents).unwrap(), request);
        agents.seatable.clear();
        assert!(editor.request(&agents).is_none());
    }

    #[test]
    fn room_events_become_lines_and_live_turns() {
        let room = Room::from_wire(&json!({
            "room_id": "r", "name": "Team", "revision": 1, "latest_seq": 4,
            "members": [{"member_id": "ops", "profile": "ops", "handle": "ops", "display_name": "Ops"}],
        }))
        .unwrap();
        let wire = [
            json!({"seq": 1, "kind": "message.user", "actor": {"kind": "user", "id": "u"}, "payload": {"text": "@ops hi", "thread_id": "t"}}),
            json!({"seq": 2, "kind": "turn.started", "actor": {"kind": "gateway", "id": "g"}, "payload": {"member_id": "ops"}}),
            json!({"seq": 3, "kind": "message.member", "actor": {"kind": "member", "id": "ops"}, "payload": {"member_id": "ops", "text": "hello"}}),
            json!({"seq": 4, "kind": "room.activity", "actor": {"kind": "gateway", "id": "g"}, "payload": {}}),
        ];
        let events: Vec<_> = wire
            .iter()
            .filter_map(|event| RoomEvent::from_wire(event, Some(&room)))
            .collect();
        assert_eq!(events[0].line, Some(Line::User("@ops hi".into())));
        assert_eq!(
            events[2].line,
            Some(Line::Member {
                member: "Ops".into(),
                text: "hello".into()
            })
        );
        assert_eq!(events[3].line, None);
        assert_eq!(replying(&events), ["ops"]);
        let settled = RoomEvent::from_wire(
            &json!({"seq": 5, "kind": "turn.settled", "actor": {"kind": "gateway"}, "payload": {"member_id": "ops"}}),
            Some(&room),
        )
        .unwrap();
        let mut all = events.clone();
        all.push(settled);
        assert!(replying(&all).is_empty());
    }

    fn event(seq: u64, kind: &str, payload: Value) -> RoomEvent {
        let mut wire =
            json!({"seq": seq, "kind": kind, "actor": {"kind": "gateway"}, "payload": payload});
        if kind == "message.user" {
            wire["event_id"] = wire["payload"]["thread_id"].clone();
        }
        RoomEvent::from_wire(&wire, None).unwrap()
    }

    #[test]
    fn replies_use_thread_and_only_quote_known_discussions() {
        let events = [
            event(1, "message.user", json!({"thread_id":"t","text":"first"})),
            event(
                2,
                "message.member",
                json!({"thread_id":"t","discussion_event_id":"t","text":"one\ntwo"}),
            ),
            event(3, "message.user", json!({"thread_id":"t","text":"more"})),
            event(4, "message.user", json!({"thread_id":"new","text":"other"})),
        ];
        let reply = events[1].reply().unwrap();
        assert_eq!(reply.thread, "t");
        assert_eq!(reply.quote, "one");
        let quotes = room_quotes(&events);
        assert_eq!(quotes[&2].seq, 1);
        assert_eq!(quotes[&3].seq, 1);
        assert!(!quotes.contains_key(&4));
    }

    #[test]
    fn shared_links_are_unique_web_urls_newest_first() {
        let messages = [
            event(
                1,
                "message.user",
                json!({"text":"[docs](https://a.test/docs) file:///tmp/x"}),
            ),
            event(
                2,
                "message.member",
                json!({"text":"http://b.test。 https://a.test/docs."}),
            ),
        ];
        assert_eq!(
            shared_links(&messages),
            vec!["http://b.test", "https://a.test/docs"]
        );
    }

    #[test]
    fn approval_needs_the_exact_offer_and_a_visible_operation() {
        let mut action = json!({"kind":"approval","task_id":"t","execution_generation":1,"member_id":"m",
            "request_id":"r","approval":{"description":"summary","choices":["deny","once"]}});
        assert_eq!(action_method(&action, Some("once")), None);
        assert_eq!(action_method(&action, Some("deny")), Some("groups.approve"));
        action["approval"]["command"] = json!("pwd");
        assert_eq!(approval_operation(&action), Some("pwd"));
        assert_eq!(action_method(&action, Some("once")), Some("groups.approve"));
        action["approval"]["prompt_id"] = json!("other");
        assert_eq!(action_method(&action, Some("once")), None);
        action["approval"] =
            json!({"command":"<terminal> (rule)","description":"Run pwd","choices":["deny"]});
        assert_eq!(approval_operation(&action), Some("Run pwd"));
        assert_eq!(action_method(&action, Some("once")), None);
        action["kind"] = json!("discard");
        assert_eq!(action_method(&action, None), Some("groups.discard"));
        action["execution_generation"] = json!(0);
        assert_eq!(action_method(&action, None), None);
    }

    #[test]
    fn scheduler_identity_is_never_inferred_from_a_name() {
        for (id, scheduled) in [("cron:1", true), ("cron-notice:2", true), ("uid:3", false)] {
            let row=RoomEvent::from_wire(&json!({"seq":1,"kind":"message.user","actor":{"kind":"user","id":id,"display_name":"cron:task"},"payload":{"text":"test"}}),None).unwrap();
            assert_eq!(row.scheduled.is_some(), scheduled);
        }
    }

    #[test]
    fn only_the_matching_receipt_or_durable_user_event_confirms_a_room_send() {
        let post = PendingRoomPost {
            id: "abc".into(),
            key: "room:r".into(),
            files: vec![],
            payload: json!({"thread_id":"topic","text":"hello"}),
        };
        assert!(!post.matches_receipt(&json!({"accepted":true})));
        assert!(!post.matches_receipt(&json!({"accepted":true,"client_event_id":"other"})));
        assert!(!post.matches_receipt(&json!({"accepted":false,"client_event_id":"abc"})));
        assert!(post.matches_receipt(&json!({"accepted":true,"client_event_id":"abc"})));
        let stored: PendingRoomPost = serde_json::from_value(json!(post)).unwrap();
        assert_eq!(post.request("r"), stored.request("r"));
        let mut message = event(
            1,
            "message.user",
            json!({"thread_id":"topic","text":"hello"}),
        );
        assert!(!post.logged(&[message.clone()]));
        message.event_id =
            "user:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into();
        assert!(post.logged(&[message]));
    }

    #[test]
    fn mention_token_finds_the_tag_being_typed() {
        assert_eq!(mention_token("hi @op", 6), Some((3..6, "op".into())));
        assert_eq!(mention_token("@", 1), Some((0..1, String::new())));
        assert_eq!(mention_token("hi @opsx there", 6), Some((3..8, "op".into())));
        assert_eq!(mention_token("（@小可", "（@小可".len()), Some((3..10, "小可".into())));
        assert_eq!(mention_token("mail a@b", 8), None);
        assert_eq!(mention_token("@ops done", 9), None);
    }

    #[test]
    fn turn_tools_attach_to_their_member_message() {
        let tools = event(
            7,
            "turn.tools",
            json!({
                "member_id": "ops",
                "message_event_id": "dmsg:abc",
                "tools": [
                    {"name": "terminal", "status": "ok", "duration_s": 1.25},
                    {"name": "web_search", "status": "error"},
                    {"name": ""}
                ],
                "omitted": 2
            }),
        );
        assert!(tools.line.is_none());
        let tools = tools.tools.unwrap();
        assert_eq!(tools.message, "dmsg:abc");
        assert_eq!(tools.omitted, 2);
        assert_eq!(
            tools.records,
            [
                RoomToolRecord {
                    name: "terminal".into(),
                    failed: false,
                    duration: Some(1250)
                },
                RoomToolRecord {
                    name: "web_search".into(),
                    failed: true,
                    duration: None
                },
            ]
        );
        let orphan = event(8, "turn.tools", json!({"tools": [{"name": "terminal"}]}));
        assert!(orphan.tools.is_none());
        let member = event(9, "message.member", json!({"member_id": "ops", "text": "hi"}));
        assert!(member.tools.is_none());
    }

    #[test]
    fn pauses_count_messages_and_retire_like_official() {
        let member = |seq, d: &str| {
            event(
                seq,
                "message.member",
                json!({"member_id": "a", "text": "x", "discussion_event_id": d, "thread_id": d}),
            )
        };
        let bounded = |seq, d: &str| {
            event(
                seq,
                "room.activity",
                json!({"status": "bounded", "reason_code": "max_rounds", "thread_id": d, "discussion_event_id": d}),
            )
        };
        let mut events = vec![
            event(1, "message.user", json!({"text": "go", "thread_id": "d1"})),
            member(2, "d1"),
            member(3, "d1"),
            bounded(4, "d1"),
        ];
        assert_eq!(events[3].line, Some(Line::Paused));
        let pauses = paused_discussions(&events, 5);
        assert_eq!(
            pauses[&4],
            Pause {
                count: 2,
                actionable: true
            }
        );
        // A Continue retires that pause; the next cap counts on from there.
        events.push(event(
            5,
            "room.continued",
            json!({"discussion_event_id": "d1", "thread_id": "d1", "grant": 1}),
        ));
        events.push(member(6, "d1"));
        events.push(bounded(7, "d1"));
        let pauses = paused_discussions(&events, 5);
        assert!(!pauses[&4].actionable);
        assert_eq!(
            pauses[&7],
            Pause {
                count: 3,
                actionable: true
            }
        );
        // Out of Continues.
        assert!(!paused_discussions(&events, 1)[&7].actionable);
        // A newer message in the thread fences it.
        events.push(event(
            8,
            "message.user",
            json!({"text": "new", "thread_id": "d1"}),
        ));
        assert!(!paused_discussions(&events, 5)[&7].actionable);
    }

    #[test]
    fn routing_events_name_members() {
        let room = Room::from_wire(&json!({
            "room_id": "r", "name": "Team",
            "members": [
                {"member_id": "ops", "profile": "ops", "handle": "ops", "display_name": "Ops"},
                {"member_id": "res", "profile": "res", "handle": "res", "display_name": "Res"},
            ],
        }))
        .unwrap();
        let line = |payload: Value, kind: &str| {
            RoomEvent::from_wire(
                &json!({"seq": 1, "kind": kind, "payload": payload}),
                Some(&room),
            )
            .unwrap()
            .line
        };
        assert_eq!(
            line(
                json!({"member_ids": ["ops"], "everyone": false, "fallback": false}),
                "room.routed"
            ),
            Some(Line::Status("已分配给 Ops".into()))
        );
        assert_eq!(
            line(
                json!({"member_ids": [], "everyone": true, "fallback": true}),
                "room.routed"
            ),
            Some(Line::Status("无法确定由谁回答，所以所有人都会回答".into()))
        );
        assert_eq!(
            line(
                json!({"lead_member_id": "ops", "member_ids": ["res"]}),
                "room.assignment"
            ),
            Some(Line::Status("Ops 把这条交给了 Res".into()))
        );
    }

    #[test]
    fn room_activity_prefers_live_tasks_and_current_discussions() {
        let events = [
            event(1, "message.user", json!({"thread_id":"a"})),
            event(
                2,
                "turn.failed",
                json!({"thread_id":"a","discussion_event_id":"a","member_id":"ops"}),
            ),
            event(
                3,
                "turn.settled",
                json!({"thread_id":"a","discussion_event_id":"a","member_id":"dev"}),
            ),
            event(4, "message.user", json!({"thread_id":"b"})),
        ];
        let state = RoomState::from_wire(&json!({"driver_status":{"max_rounds":5,
        "counts":{"failed":10,"queued":2},"member_activity":[
            {"member_id":"qa","thread_id":"a","round_index":2,"status":"running","progress_at":10},
            {"member_id":"qa","thread_id":"b","round_index":0,"status":"queued"},
            {"member_id":"pm","thread_id":"b","round_index":0,"status":"queued"}
        ]}}));
        let progress = RoomProgress::read(&events, Some(&state), None, 130.);
        assert_eq!(progress.round, Some(3));
        assert_eq!(progress.members["qa"], MemberPhase::Stalled);
        assert_eq!(progress.members["pm"], MemberPhase::Queued);
        assert_eq!(progress.members["ops"], MemberPhase::Failed);
        assert_eq!(progress.members["dev"], MemberPhase::Settled);
        assert_eq!(
            RoomProgress::read(&events, Some(&state), None, 129.).members["qa"],
            MemberPhase::Running
        );
        assert!(state.working);
        assert_eq!(state.counts["failed"], 10);
    }

    #[test]
    fn room_state_reads_context_and_driver() {
        let state = RoomState::from_wire(&json!({
            "context": {"purpose": "Ship", "notes": "", "routing": "auto", "lead_member_id": ""},
            "driver_status": {"working": true, "pending_actions": [{"kind": "approval", "member_id": "ops"}],
                "max_continues": 5, "routing_modes": ["everyone", "lead", "auto"]},
        }));
        assert_eq!(state.routing, "auto");
        assert!(state.working);
        assert_eq!(state.approvals().count(), 1);
        assert!(!state.failed());
        let old = RoomState::from_wire(&json!({"context": {}, "driver_status": {}}));
        assert_eq!(old.routing, "everyone");
        assert_eq!(old.routing_modes, ["everyone", "lead"]);
    }

    #[test]
    fn soul_matches_official_identity() {
        assert_eq!(
            compose_soul("research", "Research Buddy", "Finds sources", None),
            "# Research Buddy\n\n**Role:** Research Buddy\n**Mission:** Finds sources\n\nYou are Research Buddy, a persistent named agent (profile `research`) on this machine.\nYou keep your own memory, skills, and conversation history across sessions."
        );
        let plain = compose_soul("ops", "", "", None);
        assert!(plain.starts_with("# ops\n\n\nYou are ops,"));
        let mate = agent("research", Some("Research Buddy"));
        let with = compose_soul("ops", "", "", Some(("ops", &[&mate])));
        assert!(with.contains("## Messaging other agents"));
        assert!(with.contains("Message from \u{1F916} ops (@ops)"));
        assert!(with.ends_with("- `research`"));
    }

    #[test]
    fn room_tabs_are_not_drafts() {
        let tab = crate::settings::ChatTab::room("room-1", "Team", "default");
        assert_eq!(tab.room_id(), Some("room-1"));
        assert!(!tab.is_draft());
        assert_eq!(tab.display_title(), "Team");
        assert!(crate::settings::ChatTab::draft().is_draft());
    }

    #[test]
    fn routine_titles_drop_classic_prefix() {
        assert_eq!(routine_title("[bot:ops] Morning digest"), "Morning digest");
        assert_eq!(routine_title("Weekly report"), "Weekly report");
    }

    #[test]
    fn transcript_hides_the_mention_note() {
        let roster = vec![agent("ops", Some("Ops"))];
        let note = mention_note(&resolve_mentions("@ops hi", &roster, None), false).unwrap();
        let wire = format!("@ops hi{note}");
        assert_eq!(crate::media::strip_mention_note(&wire), Some("@ops hi"));
        assert_eq!(crate::media::strip_mention_note("@ops hi"), None);
        assert_eq!(
            crate::media::strip_mention_note("[@mentions resolved from the Bot Mode roster]"),
            None
        );
    }

    #[test]
    fn colors_parse_strictly() {
        assert_eq!(parse_color("#3E8E83"), Some(0x3e8e83));
        assert_eq!(parse_color("123"), None);
        assert_eq!(color_text(0x0a0b0c), "#0a0b0c");
    }
}
