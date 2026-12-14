//! Games the pet plays with the owner. A game is a folder: a manifest
//! (`game.json`), the page Lite opens (`index.html`) and any other files the
//! page loads. Lite ships a few; the brain writes more into
//! `pets/<slug>/games/<id>/` on the gateway with its `pet-games` skill. A
//! page talks to Lite through the `pet` object the bridge script defines.
//! Pure: no UI, no I/O.

use std::{path::PathBuf, sync::Arc};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const SKILL_MD: &str = include_str!("../assets/pet/GAMES.md");
/// Largest page Lite runs (the whole folder has the same limit).
pub const PAGE_MAX: usize = crate::pet_game_files::FOLDER_MAX as usize;
/// Largest `pet.save` record kept per game.
pub const SAVE_MAX: usize = 256 * 1024;
/// Content size limits (logical px).
const MIN_W: f32 = 320.;
const MAX_W: f32 = 960.;
const MIN_H: f32 = 220.;
const MAX_H: f32 = 680.;

#[derive(Clone, Debug, PartialEq)]
pub struct Game {
    pub id: String,
    name: String,
    name_en: String,
    pub icon: String,
    about: String,
    about_en: String,
    help: String,
    help_en: String,
    pub width: f32,
    pub height: f32,
    pub version: u32,
    /// Ships with Lite (cannot be deleted; a gateway game with the same id
    /// replaces it).
    pub builtin: bool,
    pub page: Arc<str>,
    /// This device's copy of the game's folder, for the files the page
    /// loads besides itself (none for built-ins).
    pub folder: Option<PathBuf>,
    /// A digest of the gateway folder's file list, sizes and change stamps
    /// when this copy was fetched (empty for built-ins and old caches).
    pub stamp: String,
}

/// A game id: short lowercase ASCII, safe as a folder name.
pub fn clean_id(text: &str) -> String {
    text.trim()
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(32)
        .collect()
}

fn line(value: &Value, key: &str, max: usize) -> String {
    value[key].as_str().unwrap_or_default().trim().chars().take(max).collect()
}

/// What a manifest says about itself before its page is fetched.
#[derive(Clone, Debug, PartialEq)]
pub struct Stub {
    pub id: String,
    pub version: u32,
    /// Deleted (on some device): every device drops it.
    pub gone: bool,
}

pub fn stub(manifest: &str, folder: &str) -> Option<Stub> {
    let value: Value = serde_json::from_str(manifest.trim_start_matches('\u{feff}')).ok()?;
    let id = clean_id(value["id"].as_str().unwrap_or(folder));
    let id = if id.is_empty() { clean_id(folder) } else { id };
    (!id.is_empty()).then(|| Stub {
        id,
        version: value["version"].as_u64().map_or(1, |version| version.min(u64::from(u32::MAX)) as u32),
        gone: value["gone"] == true,
    })
}

impl Game {
    pub fn parse(manifest: &str, page: Arc<str>, folder: &str, builtin: bool) -> Option<Self> {
        let value: Value = serde_json::from_str(manifest.trim_start_matches('\u{feff}')).ok()?;
        let stub = stub(manifest, folder)?;
        if stub.gone || page.trim().is_empty() || page.len() > PAGE_MAX {
            return None;
        }
        let name = line(&value, "name", 16);
        let name_en = line(&value, "name_en", 24);
        let size = |key: &str, default: f32, min: f32, max: f32| {
            value[key].as_f64().map_or(default, |size| (size as f32).clamp(min, max))
        };
        Some(Self {
            name: if name.is_empty() { if name_en.is_empty() { stub.id.clone() } else { name_en.clone() } } else { name },
            name_en,
            icon: value["icon"].as_str().map(|icon| icon.trim().chars().take(2).collect()).filter(|icon: &String| !icon.is_empty()).unwrap_or_else(|| "🎮".to_owned()),
            about: line(&value, "about", 80),
            about_en: line(&value, "about_en", 120),
            help: line(&value, "help", 400),
            help_en: line(&value, "help_en", 600),
            width: size("width", 560., MIN_W, MAX_W),
            height: size("height", 400., MIN_H, MAX_H),
            version: stub.version,
            builtin,
            id: stub.id,
            page,
            folder: None,
            stamp: String::new(),
        })
    }

    pub fn name(&self, english: bool) -> &str {
        if english && !self.name_en.is_empty() { &self.name_en } else { &self.name }
    }

    pub fn about(&self, english: bool) -> &str {
        if english && !self.about_en.is_empty() { &self.about_en } else { &self.about }
    }

    pub fn help(&self, english: bool) -> &str {
        let help = if english && !self.help_en.is_empty() { &self.help_en } else { &self.help };
        if help.is_empty() { self.about(english) } else { help }
    }
}

macro_rules! builtin {
    ($id:literal) => {
        (
            $id,
            include_str!(concat!("../assets/pet/games/", $id, "/game.json")),
            include_str!(concat!("../assets/pet/games/", $id, "/index.html")),
        )
    };
}

/// The games every pet knows out of the box.
pub fn builtins() -> Vec<Game> {
    [builtin!("gomoku"), builtin!("tictactoe")]
        .into_iter()
        .filter_map(|(id, manifest, page)| Game::parse(manifest, Arc::from(page), id, true))
        .collect()
}

/// How one game went, from the owner's side.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    OwnerWon,
    PetWon,
    Draw,
    /// Given up or left unfinished.
    Quit,
}

impl Outcome {
    fn parse(text: &str) -> Option<Self> {
        Some(match text.trim().to_lowercase().as_str() {
            "win" | "won" | "owner" => Self::OwnerWon,
            "lose" | "lost" | "loss" | "pet" => Self::PetWon,
            "draw" | "tie" => Self::Draw,
            "quit" | "abort" | "aborted" | "cancel" => Self::Quit,
            _ => return None,
        })
    }
}

/// A round as the page reported it with `pet.end`.
#[derive(Clone, Debug, PartialEq)]
pub struct Ending {
    pub outcome: Outcome,
    pub summary: String,
}

pub fn ending(value: &Value) -> Option<Ending> {
    let outcome = Outcome::parse(value["result"].as_str()?)?;
    Some(Ending { outcome, summary: line(value, "summary", 200) })
}

/// Games played on this device, per game.
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug, Default)]
#[serde(default)]
pub struct GameStats {
    pub played: u32,
    pub owner_won: u32,
    pub pet_won: u32,
    pub draws: u32,
    pub last_at: i64,
    /// The page's own `pet.save` record (JSON text).
    pub saved: String,
}

impl GameStats {
    pub fn record(&mut self, outcome: Outcome, now: i64) {
        self.played += 1;
        self.last_at = now;
        match outcome {
            Outcome::OwnerWon => self.owner_won += 1,
            Outcome::PetWon | Outcome::Quit => self.pet_won += 1,
            Outcome::Draw => self.draws += 1,
        }
    }

    /// "3 局 · 你赢 2 · 她赢 1".
    pub fn line(&self, english: bool) -> String {
        if self.played == 0 {
            return if english { "Not played yet".to_owned() } else { "还没玩过".to_owned() };
        }
        let mut text = if english {
            format!("{} played · you won {} · she won {}", self.played, self.owner_won, self.pet_won)
        } else {
            format!("{} 局 · 你赢 {} · 她赢 {}", self.played, self.owner_won, self.pet_won)
        };
        if self.draws > 0 {
            text.push_str(&if english { format!(" · {} draws", self.draws) } else { format!(" · 平 {}", self.draws) });
        }
        text
    }
}

/// The brain asks the owner to play.
#[derive(Clone, Debug, PartialEq)]
pub struct Invite {
    pub game: String,
    pub say: Option<String>,
}

/// The `game` field of a reply: `"gomoku"` or `{"id": "gomoku", "say": "…"}`.
pub fn invite(value: &Value) -> Option<Invite> {
    let (id, say) = match value {
        Value::String(id) => (id.as_str(), None),
        Value::Object(_) => (value["id"].as_str()?, Some(line(value, "say", 60)).filter(|say| !say.is_empty())),
        _ => return None,
    };
    let game = clean_id(id);
    (!game.is_empty()).then_some(Invite { game, say })
}

/// What the page learns about the pet when it loads (`pet.info`).
pub struct Info<'a> {
    pub name: &'a str,
    pub english: bool,
    pub owner: &'a str,
    pub mood: f32,
    pub energy: f32,
    pub level: usize,
    /// Frame colours as CSS hex: accent, soft background, ink.
    pub theme: [String; 3],
    pub saved: &'a str,
    pub game: &'a Game,
    /// The loading cover the page shows while the game gets ready: its
    /// background (CSS hex) and first line.
    pub cover: (String, &'a str),
}

/// The script every game page gets before its own code: defines `pet`.
/// `base`: the local address the page is served from when it runs in the
/// default browser (no web view), where messages go over HTTP.
pub fn bridge_script(info: &Info, base: Option<&str>) -> String {
    let info_cover = &info.cover;
    let saved: Value = serde_json::from_str(info.saved).unwrap_or(Value::Null);
    let info = json!({
        "name": info.name,
        "lang": if info.english { "en" } else { "zh" },
        "owner": info.owner,
        "mood": info.mood.round(),
        "energy": info.energy.round(),
        "level": info.level,
        "theme": {"accent": info.theme[0], "soft": info.theme[1], "ink": info.theme[2]},
        "saved": saved,
        "game": {"id": info.game.id, "version": info.game.version},
    });
    let cover = json!({"bg": info_cover.0, "text": info_cover.1});
    BRIDGE
        .replace("%COVER%", &cover.to_string())
        .replace("%INFO%", &info.to_string())
        .replace("%BASE%", &base.map_or("null".to_owned(), |base| Value::from(base).to_string()))
}

const BRIDGE: &str = r#"(function () {
  if (window.pet || window.top !== window) return;
  var BASE = %BASE%;
  var info = Object.freeze(%INFO%);
  function post(message) {
    var text = JSON.stringify(message);
    if (window.ipc && window.ipc.postMessage) { window.ipc.postMessage(text); return; }
    if (BASE) { try { fetch(BASE + "/ipc", { method: "POST", body: text, keepalive: true }); } catch (e) {} }
  }
  function clip(value, max) { value = String(value == null ? "" : value); return value.length > max ? value.slice(0, max) : value; }
  var seq = 0, waits = {}, listeners = {};
  // A loading cover in the frame's colours while the game gets ready (big
  // games load libraries and art first). The client lifts it once nothing
  // more is loading, or when the game calls pet.ready().
  var COVER = %COVER%, cover = null, coverText = null, coverTimer = null;
  function uncover() {
    if (coverTimer) { clearTimeout(coverTimer); coverTimer = null; }
    if (!cover) return;
    var node = cover;
    cover = null;
    node.style.opacity = "0";
    setTimeout(function () { if (node.parentNode) node.parentNode.removeChild(node); }, 220);
  }
  function showCover() {
    if (cover || coverTimer === false || !document.documentElement) return;
    var t = info.theme;
    cover = document.createElement("div");
    cover.style.cssText = "position:fixed;inset:0;z-index:2147483647;transition:opacity .2s;";
    var root = cover.attachShadow ? cover.attachShadow({ mode: "closed" }) : cover;
    root.innerHTML = "<style>" +
      ".c{position:absolute;inset:0;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:16px;" +
      "background:" + COVER.bg + ";color:" + t.ink + ";font:700 15px system-ui,-apple-system,'Segoe UI','PingFang SC','Microsoft YaHei',sans-serif;cursor:default;user-select:none}" +
      ".d{display:flex;gap:9px}.d i{width:12px;height:12px;border-radius:50%;background:" + t.accent + ";animation:b 1.1s infinite ease-in-out}" +
      ".d i:nth-child(2){animation-delay:.15s}.d i:nth-child(3){animation-delay:.3s}" +
      "@keyframes b{0%,80%,100%{transform:translateY(0);opacity:.45}40%{transform:translateY(-9px);opacity:1}}" +
      ".r{width:168px;height:6px;border-radius:3px;background:" + t.soft + ";overflow:hidden}" +
      ".r b{display:block;width:40%;height:100%;border-radius:3px;background:" + t.accent + ";animation:s 1.3s infinite ease-in-out}" +
      "@keyframes s{0%{transform:translateX(-100%)}100%{transform:translateX(250%)}}" +
      "</style><div class=c><div class=d><i></i><i></i><i></i></div><div class=t></div><div class=r><b></b></div></div>";
    coverText = root.querySelector(".t");
    coverText.textContent = COVER.text;
    document.documentElement.appendChild(cover);
    // Never stay over the game for good, even if the client stays quiet.
    coverTimer = setTimeout(uncover, 95000);
  }
  window.__petDeliver = function (message) {
    if (message.kind === "loading") {
      if (message.done) { uncover(); coverTimer = false; } else if (coverText && message.text) coverText.textContent = message.text;
      return;
    }
    if (message.kind === "reply") {
      var wait = waits[message.id];
      if (!wait) return;
      delete waits[message.id];
      if (message.ok) wait.resolve(message.value); else wait.reject(new Error(message.value || "failed"));
    } else if (message.kind === "event") {
      (listeners[message.name] || []).forEach(function (listener) { try { listener(message.data); } catch (e) {} });
    }
  };
  window.pet = Object.freeze({
    info: info,
    say: function (text) { post({ type: "say", text: clip(text, 120) }); },
    move: function (name) { post({ type: "move", name: clip(name, 40) }); },
    note: function (text) { post({ type: "note", text: clip(text, 200) }); },
    ask: function (question, context) {
      return new Promise(function (resolve, reject) {
        var id = ++seq;
        waits[id] = { resolve: resolve, reject: reject };
        post({ type: "ask", id: id, text: clip(question, 1000), context: context === undefined ? null : context });
      });
    },
    end: function (result) { post({ type: "end", result: result || {} }); },
    save: function (data) { post({ type: "save", data: data === undefined ? null : data }); },
    close: function () { post({ type: "close" }); },
    on: function (name, listener) { (listeners[name] = listeners[name] || []).push(listener); },
    ready: function () { uncover(); coverTimer = false; post({ type: "drawn" }); },
  });
  window.addEventListener("error", function (event) {
    post({ type: "error", text: clip((event.message || "error") + (event.lineno ? " (line " + event.lineno + ")" : ""), 300) });
  });
  window.addEventListener("unhandledrejection", function (event) {
    var reason = event.reason && event.reason.message ? event.reason.message : event.reason;
    post({ type: "error", text: clip("Unhandled rejection: " + reason, 300) });
  });
  document.addEventListener("contextmenu", function (event) { event.preventDefault(); });
  if (BASE) {
    (function poll() {
      fetch(BASE + "/poll").then(function (response) { return response.json(); })
        .then(function (list) { list.forEach(window.__petDeliver); poll(); })
        .catch(function () { setTimeout(poll, 1500); });
    })();
    window.addEventListener("pagehide", function () { navigator.sendBeacon(BASE + "/ipc", JSON.stringify({ type: "close" })); });
  }
  function parsed() { showCover(); post({ type: "dom" }); }
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", parsed); else parsed();
  if (document.readyState === "complete") post({ type: "loaded" });
  else window.addEventListener("load", function () { post({ type: "loaded" }); });
  post({ type: "ready" });
})();"#;

/// A message for the page (`window.__petDeliver`).
pub fn reply_message(id: u64, ok: bool, value: Value) -> Value {
    json!({"kind": "reply", "id": id, "ok": ok, "value": value})
}

/// A page served outside a web view gets its bridge inlined at the top.
pub fn with_bridge(page: &str, bridge: &str) -> String {
    let script = format!("<script>{bridge}</script>");
    let lower = page.to_ascii_lowercase();
    match lower.find("<head>").map(|at| at + "<head>".len()).or_else(|| lower.find("<html").and_then(|at| lower[at..].find('>').map(|end| at + end + 1))) {
        Some(at) => format!("{}{script}{}", &page[..at], &page[at..]),
        None => format!("{script}{page}"),
    }
}

// ---------------------------------------------------------------------------
// What the brain hears
// ---------------------------------------------------------------------------

/// How a round went, for the next report.
pub fn result_note(game: &str, ending: &Ending, notes: &[String], english: bool) -> String {
    let outcome = match (ending.outcome, english) {
        (Outcome::OwnerWon, true) => "your owner won",
        (Outcome::OwnerWon, false) => "主人赢了",
        (Outcome::PetWon, true) => "you won",
        (Outcome::PetWon, false) => "你赢了",
        (Outcome::Draw, true) => "a draw",
        (Outcome::Draw, false) => "平局",
        (Outcome::Quit, true) => "your owner gave up",
        (Outcome::Quit, false) => "主人没下完就不玩了",
    };
    let mut text = if english {
        format!("Played “{game}” with your owner: {outcome}.")
    } else {
        format!("和主人玩了「{game}」：{outcome}。")
    };
    if !ending.summary.is_empty() {
        text.push_str(&ending.summary);
        if !ending.summary.ends_with(['。', '.', '！', '!']) {
            text.push_str(if english { "." } else { "。" });
        }
    }
    if !notes.is_empty() {
        text.push_str(if english { " Along the way: " } else { "过程中：" });
        text.push_str(&notes.join(if english { "; " } else { "；" }));
    }
    text
}

/// A game she made broke while the owner played it.
pub fn errors_note(game: &Game, slug: &str, errors: &[String], english: bool) -> String {
    let id = &game.id;
    let errors = errors.join(" | ");
    if english {
        format!(
            "Your game “{}” hit errors while your owner played it: {errors}. When you have a moment, fix the game in $HERMES_HOME/pets/{slug}/games/{id}/ (pet-games skill) and raise \"version\" in its game.json by one.",
            game.name(true)
        )
    } else {
        format!(
            "你做的游戏「{}」在主人玩的时候报错了：{errors}。有空按 pet-games 技能修好 $HERMES_HOME/pets/{slug}/games/{id}/ 里的游戏，并把它 game.json 里的 version 加一。",
            game.name(false)
        )
    }
}

/// A game page asks the brain something (`pet.ask`).
pub fn ask_message(game: &str, question: &str, context: &Value, english: bool) -> String {
    let context = if context.is_null() { String::new() } else { context.to_string().chars().take(4000).collect() };
    if english {
        let mut text = format!("[Game · {game}] The game asks you:\n{question}");
        if !context.is_empty() {
            text.push_str(&format!("\nGame state: {context}"));
        }
        text.push_str("\n\nAnswer quickly, in character, with one <pet> block: {\"game_reply\": <the answer the game wants, a string or JSON>}; you may add say/emote. No tools, no long thinking: your owner is waiting.");
        text
    } else {
        let mut text = format!("【游戏 · {game}】游戏问你：\n{question}");
        if !context.is_empty() {
            text.push_str(&format!("\n游戏局面：{context}"));
        }
        text.push_str("\n\n快速、按你的性格回答，只回一个 <pet> 块：{\"game_reply\": 游戏要的答案（字符串或 JSON）}，可以附 say/emote。不要用工具，不要长考：主人在等你。");
        text
    }
}

/// The games she can invite the owner to, for a report.
pub fn catalog(games: &[(String, String, String)], english: bool) -> String {
    // (id, name, record line)
    games
        .iter()
        .map(|(id, name, record)| if english { format!("{id} ({name}; {record})") } else { format!("{id}（{name}，{record}）") })
        .collect::<Vec<_>>()
        .join(if english { ", " } else { "、" })
}

/// Contract fields added in version 6.
pub fn contract(english: bool) -> &'static str {
    if english {
        "· game: invite your owner to play a mini game with you, {\"id\": \"gomoku\", \"say\": \"Fancy a round of gomoku?\"}. The client shows the invitation above your head; the game opens only when the owner says yes. Invite at good moments (they're taking a break, came back, or said they want to play), never while they're busy, at most two or three times a day. Reports list the games you know; with the pet-games skill you can make new ones yourself.\n\
         · game_reply: when a game asks you something (the message starts with [Game · …]), answer with this field: exactly what the game asked for (a string or JSON).\n\
         · A habit (rules) may play \"game:<id>\" to invite your owner at that moment, e.g. {\"id\": \"gomoku-after-work\", \"play\": \"game:gomoku\", \"on\": \"back\", \"min\": 20, \"hours\": \"19-23\"}."
    } else {
        "· game：邀请主人和你玩小游戏，{\"id\": \"gomoku\", \"say\": \"来下一局五子棋吗？\"}。客户端会在你头顶弹出邀请，主人点「好呀」才会打开游戏。挑合适的时候邀请（主人在休息、刚回来、或者主人说想玩），主人忙的时候不要打扰，一天最多两三次。你会玩的游戏会写在简报里；用 pet-games 技能还能自己做新游戏。\n\
         · game_reply：游戏向你提问时（消息以【游戏 · …】开头），用这个字段回答，内容就是游戏要的答案（字符串或 JSON）。\n\
         · 习惯（rules）的 play 也可以写 \"game:<id>\"，到时候就邀请主人玩，比如 {\"id\": \"gomoku-after-work\", \"play\": \"game:gomoku\", \"on\": \"back\", \"min\": 20, \"hours\": \"19-23\"}。"
    }
}

/// Handing the brain its game-making skill.
pub fn skill_brief(slug: &str, english: bool, install: bool) -> String {
    if !install {
        return if english {
            format!("Use the pet-games skill to make mini games in $HERMES_HOME/pets/{slug}/games/<id>/ when asked, or at most once a week on your own.")
        } else {
            format!("用 pet-games 技能在 $HERMES_HOME/pets/{slug}/games/<id>/ 制作小游戏。主人让你做时就做，自己主动制作一周最多一次。")
        };
    }
    if english {
        format!(
            "Games: you can make mini games to play with your owner. The attached pet-games-SKILL.md is the skill \"pet-games\": inspect it with skill_view. Install the attachment verbatim using skill_manage only if missing or older. Read it back with skill_view and include its full SKILL.md path under pet-games in your <pet> block's skill_paths object. Your games go in $HERMES_HOME/pets/{slug}/games/<id>/. Make one when your owner asks, or when you genuinely have a fun idea (at most one a week on your own)."
        )
    } else {
        format!(
            "小游戏：你可以自己做小游戏和主人一起玩。附件 pet-games-SKILL.md 是技能「pet-games」：先用 skill_view 查版本，仅在缺失或较旧时用 skill_manage 原样安装。再用 skill_view 确认，并将 SKILL.md 实际完整路径填在 <pet> 块的 skill_paths 对象的 pet-games 字段。你的游戏放在 $HERMES_HOME/pets/{slug}/games/<id>/。主人让你做时就做；你自己有好玩的点子也可以做（自己主动的话一周最多一个）。"
        )
    }
}

/// A requested build needs an explicit manifest for its assigned slot.
/// Legacy games outside this workflow may infer their id from the directory.
pub fn valid_delivery(manifest: &str, page: &str, id: &str) -> bool {
    let Ok(value) = serde_json::from_str::<Value>(manifest.trim_start_matches('\u{feff}')) else {
        return false;
    };
    value["id"].as_str() == Some(id)
        && ["name", "name_en"].iter().any(|key| !line(&value,key,16).is_empty())
        && page.trim_start_matches('\u{feff}').trim_start().starts_with('<')
}

/// The requested folder is also the correlation key for child events and sync.
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub struct GameBuild {
    pub id: String,
    pub session: String,
    pub started: i64,
    pub agent: Option<String>,
}

impl GameBuild {
    pub fn matches(&self, id: &str, goal: &str) -> bool {
        self.agent.as_deref() == Some(id) || goal.trim_start().starts_with(&format!("[{}]", self.id))
    }

    pub fn request(&self, idea: &str, slug: &str, english: bool) -> String {
        let id = &self.id;
        let destination = format!("$HERMES_HOME/pets/{slug}/games/{id}/");
        let idea = idea.trim();
        if english {
            let idea = if idea.is_empty() { "surprise me with an original game" } else { idea };
            format!("Make a new game: {idea}\nUse delegate_task now for one background developer. Start its goal with [{id}] exactly. Pass the full brief, pet-games skill (including the actual skill path or contents), output directory {destination} and required manifest id {id}. Have the child implement and playtest offline in Lite, keep the package under 20 MiB, and publish game.json last. Respect the configured delegation model. Once dispatched, briefly acknowledge and end this turn without polling or inviting. If delegation fails, report the failure, do not start a duplicate. On completion verify the manifest, index.html and assets, then invite with game={id} in your <pet> block only on success.")
        } else {
            let idea = if idea.is_empty() { "设计一款适合一起玩的原创游戏" } else { idea };
            format!("主人想让你制作新游戏：{idea}\n请立即通过 delegate_task 派一名后台游戏开发子代理，goal 必须以 [{id}] 开头。将完整需求、pet-games 技能实际路径或全文、成品目录 {destination} 和清单 id {id} 都交给它。使用已配置的委派模型。请它实现游戏并离线试玩，游戏包小于 20 MiB，最后写入 game.json。派出后简短回应并结束本轮，无需轮询或提前邀请。派发失败请说明原因，勿重复创建。收到完成通知后核实清单、index.html 和资源，确认成功后才在 <pet> 块用 game 字段邀请主人试玩 {id}。")
        }
    }
}

#[cfg(test)]
mod build_tests {
    use super::*;

    #[test]
    fn incomplete_or_unrelated_packages_are_not_deliveries() {
        let manifest = r#"{"id":"game-a","name":"Tide"}"#;
        assert!(!valid_delivery(manifest, "", "game-a"));
        assert!(!valid_delivery(manifest, "<canvas>", "game-b"));
        assert!(!valid_delivery("{}", "<canvas>", "game-a"));
        assert!(valid_delivery(manifest, "<!DOCTYPE html><canvas>", "game-a"));
    }

    #[test]
    fn only_the_requested_game_or_its_known_worker_matches() {
        let mut job = GameBuild { id: "game-abc".into(), session: "pet".into(), started: 0, agent: None };
        assert!(job.matches("worker", "[game-abc] design"));
        assert!(!job.matches("other", "[game-abcd] design"));
        assert!(!job.matches("other", "review [game-abc]"));
        job.agent = Some("worker".into());
        assert!(job.matches("worker", ""));
        assert!(!job.matches("other", ""));
    }
}
