//! The pet's inner life: needs that drift while the computer is on, a
//! persona the owner gave it, and the affection that grows between them.
//!
//! Nothing here ever punishes: needs freeze while Lite is closed, a hungry or
//! tired pet only sulks until it is cared for, and affection never drops.
//! Pure data and arithmetic; the controller decides when things happen.

use serde::{Deserialize, Serialize};

/// Longest stretch of time one update may account for. Lite being closed (or
/// the machine asleep) freezes the pet instead of starving it.
const MAX_STEP_SECS: i64 = 15 * 60;
const FULLNESS_PER_HOUR: f32 = 6.;
const ENERGY_PER_HOUR_AWAKE: f32 = 5.;
const ENERGY_PER_HOUR_ASLEEP: f32 = 28.;
const MOOD_BASELINE: f32 = 62.;
const MOOD_DRIFT_PER_HOUR: f32 = 5.;
const MOOD_HUNGRY_PER_HOUR: f32 = 4.;
pub const SNACK_CAP: u32 = 30;
/// Affection needed for each level (index = level).
const LEVELS: [f32; 6] = [0., 20., 60., 150., 300., 520.];

/// Treats the pet can be fed. Fish is the classic (counted in
/// `Vitals::snacks`); the rest live in `Vitals::treats` by key. Each helps a
/// different need, so feeding picks what she needs most.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Treat {
    Fish,
    Onigiri,
    Milk,
    Cake,
    Candy,
}

pub const TREATS: [Treat; 5] = [Treat::Fish, Treat::Onigiri, Treat::Milk, Treat::Cake, Treat::Candy];

impl Treat {
    pub fn key(self) -> &'static str {
        match self {
            Treat::Fish => "fish",
            Treat::Onigiri => "onigiri",
            Treat::Milk => "milk",
            Treat::Cake => "cake",
            Treat::Candy => "candy",
        }
    }

    pub fn emoji(self) -> &'static str {
        match self {
            Treat::Fish => "🐟",
            Treat::Onigiri => "🍙",
            Treat::Milk => "🥛",
            Treat::Cake => "🍰",
            Treat::Candy => "🍬",
        }
    }

    /// (zh, en) names.
    pub fn name(self) -> (&'static str, &'static str) {
        match self {
            Treat::Fish => ("小鱼干", "dried fish"),
            Treat::Onigiri => ("饭团", "rice ball"),
            Treat::Milk => ("草莓牛奶", "strawberry milk"),
            Treat::Cake => ("小蛋糕", "little cake"),
            Treat::Candy => ("糖果", "candy"),
        }
    }

    /// (fullness, mood, energy, affection) it gives.
    fn effect(self) -> (f32, f32, f32, f32) {
        match self {
            Treat::Fish => (26., 5., 0., 1.5),
            Treat::Onigiri => (40., 3., 0., 1.2),
            Treat::Milk => (12., 4., 18., 1.2),
            Treat::Cake => (14., 14., 0., 2.),
            Treat::Candy => (4., 9., 4., 1.),
        }
    }

    /// How often each kind drops, out of 100.
    fn weight(self) -> f64 {
        match self {
            Treat::Fish => 40.,
            Treat::Onigiri => 15.,
            Treat::Milk => 15.,
            Treat::Cake => 10.,
            Treat::Candy => 20.,
        }
    }

    /// A random kind for a drop, from a roll in [0, 1).
    pub fn roll(roll: f64) -> Treat {
        let mut left = roll.clamp(0., 0.999_999) * TREATS.iter().map(|treat| treat.weight()).sum::<f64>();
        for treat in TREATS {
            if left < treat.weight() {
                return treat;
            }
            left -= treat.weight();
        }
        Treat::Fish
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(default)]
pub struct Vitals {
    pub fullness: f32,
    pub mood: f32,
    pub energy: f32,
    pub affection: f32,
    pub snacks: u32,
    /// Treats other than fish, by `Treat::key`.
    pub treats: std::collections::BTreeMap<String, u32>,
    /// Treats found while playing today (day number, count): a few a day.
    pub found: (i64, u32),
    /// Unix seconds of the last update.
    pub updated_at: i64,
    /// Pats in the current petting streak and when it started; petting has
    /// diminishing returns so a frantic rub doesn't max everything out.
    pub pats: u32,
    pub pats_since: i64,
    pub pokes: u32,
    pub pokes_since: i64,
}

impl Default for Vitals {
    fn default() -> Self {
        Self {
            fullness: 80.,
            mood: 70.,
            energy: 85.,
            affection: 0.,
            snacks: 3,
            treats: std::collections::BTreeMap::new(),
            found: (0, 0),
            updated_at: 0,
            pats: 0,
            pats_since: 0,
            pokes: 0,
            pokes_since: 0,
        }
    }
}

/// How the pet feels overall, from the most pressing need down.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Feeling {
    Sleepy,
    Hungry,
    Grumpy,
    Happy,
    Content,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fed {
    Ate(Treat),
    Full,
    NoSnacks,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Poked {
    Giggle,
    Annoyed,
}

impl Vitals {
    /// Advance the needs to `now`. `asleep` restores energy instead of
    /// spending it. Returns whether anything changed.
    pub fn advance(&mut self, now: i64, asleep: bool) -> bool {
        if self.updated_at == 0 || now <= self.updated_at {
            self.updated_at = now.max(self.updated_at);
            return false;
        }
        let secs = (now - self.updated_at).min(MAX_STEP_SECS);
        self.updated_at = now;
        let hours = secs as f32 / 3600.;
        self.fullness = (self.fullness - FULLNESS_PER_HOUR * hours).clamp(0., 100.);
        self.energy = if asleep {
            self.energy + ENERGY_PER_HOUR_ASLEEP * hours
        } else {
            self.energy - ENERGY_PER_HOUR_AWAKE * hours
        }
        .clamp(0., 100.);
        let toward = MOOD_BASELINE - self.mood;
        let drift = (MOOD_DRIFT_PER_HOUR * hours).min(toward.abs()) * toward.signum();
        self.mood += drift;
        if self.fullness < 25. {
            self.mood -= MOOD_HUNGRY_PER_HOUR * hours;
        }
        // Even a hungry, neglected pet keeps a little cheer: it sulks, it
        // never despairs.
        self.mood = self.mood.clamp(15., 100.);
        true
    }

    pub fn feeling(&self) -> Feeling {
        if self.energy < 18. {
            Feeling::Sleepy
        } else if self.fullness < 25. {
            Feeling::Hungry
        } else if self.mood < 35. {
            Feeling::Grumpy
        } else if self.mood >= 78. {
            Feeling::Happy
        } else {
            Feeling::Content
        }
    }

    /// How many of a treat she has.
    pub fn stash(&self, treat: Treat) -> u32 {
        match treat {
            Treat::Fish => self.snacks,
            other => self.treats.get(other.key()).copied().unwrap_or(0),
        }
    }

    fn set_stash(&mut self, treat: Treat, count: u32) {
        match treat {
            Treat::Fish => self.snacks = count,
            other => {
                self.treats.insert(other.key().to_owned(), count);
            }
        }
    }

    pub fn share_treat(&mut self) -> Option<Treat> {
        let treat = TREATS.into_iter().find(|t|self.stash(*t)>0)?;
        self.set_stash(treat,self.stash(treat)-1);
        Some(treat)
    }

    pub fn has_treats(&self) -> bool {
        TREATS.iter().any(|treat| self.stash(*treat) > 0)
    }

    /// Feed her the treat that does her the most good right now.
    pub fn feed(&mut self) -> Fed {
        if !self.has_treats() {
            return Fed::NoSnacks;
        }
        let good = |treat: Treat| {
            let (full, mood, energy, _) = treat.effect();
            full.min(100. - self.fullness) + mood.min(100. - self.mood) + energy.min(100. - self.energy)
        };
        // A full tummy still has room for a sweet, not a meal.
        let stuffed = self.fullness >= 96.;
        let Some(treat) = TREATS
            .into_iter()
            .filter(|treat| self.stash(*treat) > 0 && !(stuffed && treat.effect().0 > 5.))
            .max_by(|a, b| good(*a).total_cmp(&good(*b)).then(self.stash(*a).cmp(&self.stash(*b))))
        else {
            return Fed::Full;
        };
        self.set_stash(treat, self.stash(treat) - 1);
        let (full, mood, energy, love) = treat.effect();
        self.fullness = (self.fullness + full).min(100.);
        self.mood = (self.mood + mood).min(100.);
        self.energy = (self.energy + energy).min(100.);
        self.love(love);
        Fed::Ate(treat)
    }

    /// One stroke over the head. Returns whether this one still counted.
    pub fn pat(&mut self, now: i64) -> bool {
        if now - self.pats_since > 10 * 60 {
            self.pats = 0;
            self.pats_since = now;
        }
        self.pats += 1;
        let worth = 1. / (1. + self.pats as f32 * 0.25);
        if worth < 0.12 {
            return false;
        }
        self.mood = (self.mood + 7. * worth).min(100.);
        self.love(0.8 * worth);
        true
    }

    /// A tap on the pet. A few are fun; a barrage is not.
    pub fn poke(&mut self, now: i64) -> Poked {
        if now - self.pokes_since > 8 {
            self.pokes = 0;
            self.pokes_since = now;
        }
        self.pokes += 1;
        if self.pokes > 4 {
            self.mood = (self.mood - 3.).max(15.);
            Poked::Annoyed
        } else {
            self.mood = (self.mood + 1.5).min(100.);
            Poked::Giggle
        }
    }

    /// Something the owner did together with the pet (a chat, an answered
    /// question): a little affection, never more than `amount`.
    pub fn love(&mut self, amount: f32) {
        self.affection += amount.max(0.);
    }

    /// The brain may nudge the mood, within a small range per reply.
    pub fn nudge_mood(&mut self, delta: f32) {
        self.mood = (self.mood + delta.clamp(-3., 3.)).clamp(15., 100.);
    }

    /// A treat dropped (finished work, a lucky find). Returns whether it fit
    /// in the stash.
    pub fn earn(&mut self, treat: Treat) -> bool {
        let before = self.stash(treat);
        self.set_stash(treat, (before + 1).min(SNACK_CAP));
        self.stash(treat) != before
    }

    /// Whether today's lucky finds (while being petted or playing) aren't
    /// used up yet; counts this one.
    pub fn may_find(&mut self, now: i64) -> bool {
        const PER_DAY: u32 = 6;
        let day = now.div_euclid(86_400);
        if self.found.0 != day {
            self.found = (day, 0);
        }
        if self.found.1 >= PER_DAY {
            return false;
        }
        self.found.1 += 1;
        true
    }

    pub fn level(&self) -> usize {
        LEVELS.iter().rposition(|need| self.affection >= *need).unwrap_or(0)
    }

    /// Affection needed for the next level (None at the top).
    pub fn next_level_at(&self) -> Option<f32> {
        LEVELS.get(self.level() + 1).copied()
    }

    /// Progress toward the next level in [0, 1] (1 at the top level).
    pub fn level_progress(&self) -> f32 {
        let level = self.level();
        let Some(next) = LEVELS.get(level + 1) else { return 1. };
        let floor = LEVELS[level];
        ((self.affection - floor) / (next - floor)).clamp(0., 1.)
    }
}

/// Level names, shared by the UI and the brain's prompt.
pub fn level_name(level: usize) -> (&'static str, &'static str) {
    const NAMES: [(&str, &str); 6] = [
        ("初识", "New friend"),
        ("熟悉", "Familiar"),
        ("亲近", "Close"),
        ("知己", "Best friend"),
        ("家人", "Family"),
        ("灵魂伙伴", "Soulmate"),
    ];
    NAMES[level.min(NAMES.len() - 1)]
}

/// Who the pet is, as the owner described it on first meeting.
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Persona {
    pub name: String,
    /// A preset key from [`PERSONALITIES`] or `custom`.
    pub personality: String,
    /// How the pet addresses the owner.
    pub call_user: String,
    pub catchphrase: String,
    /// Free-form background: likes, quirks, story.
    pub notes: String,
}

/// (key, zh label, en label, description for the brain).
pub const PERSONALITIES: [(&str, &str, &str, &str); 5] = [
    ("cheerful", "元气", "Cheerful", "元气满满、爱撒娇、对什么都好奇，说话活泼，常用语气词和颜文字"),
    ("tsundere", "傲娇", "Tsundere", "嘴硬心软的傲娇，表面嫌弃主人，其实非常在意和关心主人"),
    ("gentle", "温柔", "Gentle", "温柔体贴、说话轻声细语，会照顾主人的情绪和作息"),
    ("snarky", "毒舌", "Snarky", "机灵毒舌、爱吐槽，但分寸得当，吐槽完会给出真正有用的建议"),
    ("calm", "沉稳", "Calm", "沉稳可靠、话不多，像个靠谱的小助手，关键时刻提醒主人"),
];

pub fn personality_text(key: &str) -> Option<&'static str> {
    PERSONALITIES.iter().find(|(id, ..)| *id == key).map(|(.., text)| *text)
}

/// A move the pet taught itself: a strip of frames the brain generated and
/// left on the gateway host.
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug, Default)]
#[serde(default)]
pub struct LearnedAction {
    /// ASCII id the brain uses in `emote`.
    pub name: String,
    pub label: String,
    /// Image path on the gateway host.
    pub image: String,
    pub frames: u32,
    pub learned_at: i64,
    #[serde(default, deserialize_with = "crate::pet_behavior::read_motion", skip_serializing_if = "Option::is_none")]
    pub motion: Option<crate::pet_behavior::Motion>,
    pub needs_companion: bool,
    /// The look (pet slug) it was drawn for; empty for the original look.
    pub look: String,
}

/// Everything that belongs to one pet on this device.
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug, Default)]
#[serde(default)]
pub struct PetSoul {
    /// The household this pet raises on this device; deliberately outside SharedPet.
    #[serde(alias = "family", deserialize_with = "crate::pet_family::read_members")]
    pub companions: Vec<crate::pet_family::Family>,
    pub adoption_ticket: Option<String>,
    pub next_adoption: u64,
    pub pause_adoptions: bool,
    pub persona: Option<Persona>,
    pub vitals: Vitals,
    /// The pet's own Hermes conversation, in `brain_profile`.
    pub brain_session: Option<String>,
    /// The profile the brain conversation lives in (empty: the default
    /// profile older Lite used; such a brain is reborn in `lite-pet`).
    pub brain_profile: String,
    #[serde(rename = "pending_questions", skip_serializing_if = "std::collections::VecDeque::is_empty")]
    pub legacy_questions: std::collections::VecDeque<String>,
    /// The brain has received its birth message.
    pub brain_born: bool,
    pub learned: Vec<LearnedAction>,
    /// Unix seconds of each evolution, for the monthly cap.
    pub evolutions: Vec<i64>,
    /// Highest level the brain has been told about.
    pub announced_level: usize,
    /// Reminders the brain set for the owner.
    pub reminders: Vec<Reminder>,
    /// The pet's diary, newest last.
    pub diary: Vec<DiaryEntry>,
    /// Day (YYYY-MM-DD) the brain was last asked for a diary entry.
    pub diary_asked: String,
    /// Version of the reply contract the brain knows.
    pub contract: u32,
    /// Moves asked to be drawn, by "look/name": when, and how often it failed.
    pub teach_log: std::collections::BTreeMap<String, TeachLog>,
    /// Other looks of this pet: each is its own installed pet (a full sheet)
    /// that shares this soul.
    pub outfits: Vec<Outfit>,
    /// Looks deleted here, shared so other devices drop them too.
    pub removed_outfits: Vec<String>,
    /// Habits: when the pet does a move by itself (shared across devices).
    pub rules: Vec<crate::pet_rules::MoveRule>,
    #[serde(default, deserialize_with = "crate::pet_behavior::read_catalog", skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub behaviors: crate::pet_behavior::Catalog,
    /// The habits as the brain last heard them, so changes are passed on.
    pub rules_told: String,
    /// A request made on this device, kept across reconnects.
    pub game_build: Option<crate::pet_games::GameBuild>,
    /// Games played on this device, by game id (with each game's own saved record).
    pub games: std::collections::BTreeMap<String, crate::pet_games::GameStats>,
    /// The games she can invite to, as the brain last heard them.
    pub games_told: String,
    /// The look and household briefs as the brain last heard them; resent
    /// only when they change, so restarting the app repeats neither.
    pub look_told: Option<String>,
    pub household_told: Option<String>,
    /// Unix seconds she last spoke up (none since this brain was born), and
    /// the reports since then she stayed quiet through.
    pub last_said: Option<i64>,
    pub quiet_reports: u32,
}

/// What a pet shares across devices through the gateway: the moves it learned
/// and the looks it owns. Needs, affection, reminders and its brain stay on
/// each device.
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug, Default)]
#[serde(default)]
pub struct SharedPet {
    pub learned: Vec<LearnedAction>,
    pub outfits: Vec<Outfit>,
    /// Looks deleted on some device, so the others drop them too.
    pub removed: Vec<String>,
    /// When the pet does a move by itself.
    pub rules: Vec<crate::pet_rules::MoveRule>,
    #[serde(default, deserialize_with = "crate::pet_behavior::read_catalog", skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub behaviors: crate::pet_behavior::Catalog,
}

impl SharedPet {
    /// Moves recorded before looks were named belong to the pet's own look:
    /// say so, so an old and a new drawing of one move count as one.
    pub fn name_looks(&mut self, slug: &str) {
        for action in &mut self.learned {
            if action.look.is_empty() {
                action.look = slug.to_owned();
            }
        }
    }

    /// Both sides together: the newest drawing of each move (per look), every
    /// look not deleted anywhere.
    pub fn merge(&self, other: &SharedPet) -> SharedPet {
        let mut removed: Vec<String> = self.removed.iter().chain(&other.removed).cloned().collect();
        removed.sort();
        removed.dedup();
        let mut learned: Vec<LearnedAction> = Vec::new();
        for action in self.learned.iter().chain(&other.learned) {
            match learned.iter_mut().find(|known| known.name == action.name && known.look == action.look) {
                Some(known) if known.learned_at >= action.learned_at => {
                    known.needs_companion |= action.needs_companion;
                    if known.motion.is_none() { known.motion.clone_from(&action.motion); }
                }
                Some(known) => {
                    let paired=known.needs_companion || action.needs_companion;
                    let motion = action.motion.clone().or_else(|| known.motion.clone());
                    *known = action.clone();
                    known.motion = motion;
                    known.needs_companion=paired;
                }
                None => learned.push(action.clone()),
            }
        }
        learned.retain(|action| !removed.contains(&action.look));
        learned.sort_by(|a, b| a.learned_at.cmp(&b.learned_at).then_with(|| a.name.cmp(&b.name)));
        let mut outfits: Vec<Outfit> = Vec::new();
        for outfit in self.outfits.iter().chain(&other.outfits) {
            if !removed.contains(&outfit.slug) && !outfits.iter().any(|known| known.slug == outfit.slug) {
                outfits.push(outfit.clone());
            }
        }
        outfits.sort_by(|a, b| a.created.cmp(&b.created).then_with(|| a.slug.cmp(&b.slug)));
        let mut rules = crate::pet_rules::merge(&self.rules, &other.rules);
        rules.sort_by(|a, b| a.id.cmp(&b.id));
        let mut behaviors = self.behaviors.clone();
        crate::pet_behavior::merge(&mut behaviors, &other.behaviors);
        SharedPet { learned, outfits, removed, rules, behaviors }
    }
}

impl PetSoul {
    pub fn shared(&self) -> SharedPet {
        SharedPet {
            learned: self.learned.clone(),
            outfits: self.outfits.clone(),
            removed: self.removed_outfits.clone(),
            rules: self.rules.clone(),
            behaviors: self.behaviors.clone(),
        }
    }

    /// Take on a merged record; returns whether anything here changed.
    pub fn absorb(&mut self, shared: &SharedPet) -> bool {
        let before = self.shared();
        self.learned = shared.learned.clone();
        self.outfits = shared.outfits.clone();
        self.removed_outfits = shared.removed.clone();
        self.rules = shared.rules.clone();
        self.behaviors = shared.behaviors.clone();
        before != self.shared()
    }
}

/// One look of a pet, installed on the gateway as its own sheet.
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Outfit {
    pub slug: String,
    pub label: String,
    pub created: i64,
}

impl PetSoul {
    pub fn evolutions_this_month(&self, now: i64) -> usize {
        self.evolutions.iter().filter(|at| now - **at < 30 * 24 * 3600).count()
    }

    pub fn pose_needs_companion(&self, name: &str) -> bool {
        matches!(name, "offer_paw" | "hold_companion") || self.learned.iter().any(|a| a.name == name && a.needs_companion)
    }

    pub fn evolution_slots_used(&self, now:i64)->usize {
        self.evolutions_this_month(now) + self.companions.iter().filter(|f| f.reserved).count()
    }

    pub fn motion(&self, name: &str) -> Option<&crate::pet_behavior::Motion> {
        self.learned.iter().filter(|a| a.name == name && a.motion.is_some())
            .max_by_key(|a| a.learned_at).and_then(|a| a.motion.as_ref())
    }

    pub fn find_outfit(&self, wanted: &str) -> Option<&Outfit> {
        let wanted = wanted.trim();
        self.outfits.iter().find(|outfit| outfit.slug == wanted || outfit.label == wanted)
    }

    pub fn learn(&mut self, action: LearnedAction) {
        self.evolutions.push(action.learned_at);
        self.remember_drawing(action);
    }

    pub fn remember_drawing(&mut self, mut action: LearnedAction) {
        action.needs_companion |= self.pose_needs_companion(&action.name);
        if action.motion.is_none() {
            action.motion = self.motion(&action.name).cloned();
        }
        self.learned.retain(|known| known.name != action.name || known.look != action.look);
        self.learned.push(action);
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug, Default)]
#[serde(default)]
pub struct TeachLog {
    /// Unix seconds of the last request.
    pub asked: i64,
    pub failures: u32,
    /// Unix seconds of the last failure.
    pub failed: i64,
}

impl TeachLog {
    pub fn failed_at(&self) -> i64 {
        self.failed
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Reminder {
    /// Unix seconds.
    pub at: i64,
    pub text: String,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug, Default)]
#[serde(default)]
pub struct DiaryEntry {
    /// YYYY-MM-DD, local.
    pub date: String,
    pub text: String,
}

impl PetSoul {
    pub fn remind(&mut self, reminder: Reminder) {
        self.reminders.retain(|known| known.at != reminder.at || known.text != reminder.text);
        self.reminders.push(reminder);
        self.reminders.sort_by_key(|reminder| reminder.at);
        self.reminders.truncate(50);
    }

    pub fn write_diary(&mut self, date: String, text: String) {
        match self.diary.iter_mut().find(|entry| entry.date == date) {
            Some(entry) => entry.text = text,
            None => self.diary.push(DiaryEntry { date, text }),
        }
        let excess = self.diary.len().saturating_sub(120);
        self.diary.drain(..excess);
    }
}

/// What the brain is allowed to notice and do.
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(default)]
pub struct BrainPrefs {
    pub enabled: bool,
    /// Session completions, failures and questions from every tab.
    pub notices: bool,
    /// The focused window's title and app.
    pub window: bool,
    /// Occasional screenshots.
    pub screenshot: bool,
    /// Silently teach itself new moves.
    pub evolve: bool,
    /// Shortest gap between two reports to the brain.
    pub report_secs: u32,
    /// How often the pet glances at the screen.
    pub glance_pace: GlancePace,
    /// Evolutions allowed per 30 days; 0 means no limit.
    pub evolve_cap: u32,
}

/// How eagerly the pet looks at the screen. Glances are event-driven (a
/// while after the owner settles on a new window) plus random peeks during
/// long stretches on one window; the pace scales both.
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum GlancePace {
    Rare,
    #[default]
    Normal,
    Often,
}

impl GlancePace {
    /// How long a new window must hold before a glance, in seconds (min, max).
    pub fn settle_secs(self) -> (u64, u64) {
        match self {
            Self::Rare => (120, 240),
            Self::Normal => (60, 150),
            Self::Often => (30, 90),
        }
    }

    /// Random peeks while staying on one window, in minutes (min, max).
    pub fn peek_minutes(self) -> (u64, u64) {
        match self {
            Self::Rare => (25, 50),
            Self::Normal => (10, 25),
            Self::Often => (4, 10),
        }
    }
}

impl BrainPrefs {
    /// Evolutions still allowed this month (None: unlimited).
    pub fn evolutions_left(&self, used: usize) -> Option<usize> {
        (self.evolve_cap > 0).then(|| (self.evolve_cap as usize).saturating_sub(used))
    }
}

impl Default for BrainPrefs {
    fn default() -> Self {
        Self {
            enabled: true,
            notices: true,
            window: true,
            screenshot: true,
            evolve: true,
            report_secs: 900,
            glance_pace: GlancePace::Normal,
            evolve_cap: 0,
        }
    }
}

/// Which desktop games the pet plays (desktop placement only).
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(default)]
pub struct PlayPrefs {
    /// Jump onto window tops, ride along when they move, fall when they go.
    pub windows: bool,
    /// Climb window sides and hang from the top of the screen.
    pub climb: bool,
    /// Peek out from behind the active window.
    pub peek: bool,
    /// Sink behind the taskbar and peek up over its edge.
    pub taskbar: bool,
    /// Push a small window a little. Mischief: off by default.
    pub push: bool,
    /// Walk over to a resting cursor and wave.
    pub chase: bool,
    /// Grab a resting cursor and carry it a little. Mischief: off by default.
    pub prank: bool,
    /// Tap along while you type.
    pub typing: bool,
    /// Dance while music plays.
    pub music: bool,
    /// Hide while something runs full screen on the pet's monitor.
    pub quiet: bool,
    /// React to low battery and a busy CPU.
    pub system: bool,
    /// Do moves by herself, by the habits her brain set.
    pub habits: bool,
    /// She may invite the owner to play a game.
    pub invite_games: bool,
    pub focus_minutes: u32,
    pub break_minutes: u32,
}

impl Default for PlayPrefs {
    fn default() -> Self {
        Self {
            windows: true,
            climb: true,
            peek: true,
            taskbar: true,
            push: false,
            chase: true,
            prank: false,
            typing: true,
            music: true,
            quiet: true,
            system: true,
            habits: true,
            invite_games: true,
            focus_minutes: 25,
            break_minutes: 5,
        }
    }
}

/// Poses the pet can teach itself, with what to draw. Behaviours use them
/// when learned and fall back to the built-in rows otherwise.
/// (name, zh label, en label, prompt for the image model, frames)
pub const POSES: [(&str, &str, &str, &str, u32); 17] = [
    ("sit", "坐下", "Sit", "seen from the front, sitting on a guide line: one straight horizontal line of pure magenta #FF00FF, a thin hairline exactly 3 pixels thick, runs across the whole image at the same height in every frame; her bottom rests right on top of it, thighs level, lower legs hanging straight down in front of it; relaxed, small idle sway of the dangling feet. The line is the only magenta in the picture; draw no seat, shelf or ledge", 4),
    ("wash_face", "揉脸洗脸", "Wash face", "Full body standing front view with feet planted. Raise both empty hands to the cheeks, close the eyes and rub the cheeks up and down twice, then lower the hands. Keep six distinct phases on one baseline.", 6),
    ("hold_companion", "接抱小伙伴", "Hug companion", "Face forward, holding both cupped palms together at the center of the chest, three fifths down the standing body. Open the arms, steady the palms, gently cradle and relax. Keep both palms at the same support point. Draw only the owner with empty hands.", 4),
    ("offer_paw", "伸手碰爪", "Offer a paw", "Facing right in side view, kneel and extend one open empty palm to a small friend near the ground. The palm is the rightmost part of the silhouette, about 15 percent of body height above the baseline. Prepare, reach, hold at full extension, retract. Draw the owner alone. Keep the feet planted.", 4),
    ("tiptoe", "踮脚轻步", "Tiptoe", "Upright right-facing side view, taking six quiet alternating steps on tiptoe. Knees slightly bent, finger to lips. Keep both hands away from the floor, walking in place with stable body size and baseline.", 6),
    ("crawl", "匍匐前进", "Crawl", "a right-facing seamless side-view crawling stride on level ground, alternating hands and knees in a low posture, with no net translation or ground line", 6),
    ("climb", "爬墙", "Climb", "seen from the side, climbing straight up a vertical surface on her right: in every frame one straight vertical line of pure magenta #FF00FF, a thin hairline exactly 3 pixels thick, runs the full image height just right of her, and her hands and the toes of her shoes touch it; alternating limbs reaching up. The line is the only magenta in the picture; draw no wall, pole or ladder", 6),
    ("hang", "挂着", "Hang", "hanging by both hands from a guide line: one straight horizontal line of pure magenta #FF00FF, a thin hairline exactly 3 pixels thick, runs across the whole image near the top at the same height in every frame; her hands grip it, arms straight up, legs dangling and gently swinging. The line is the only magenta in the picture; draw no bar, ledge or rope", 4),
    ("fall", "掉落", "Fall", "falling through the air, arms and legs flailing, surprised open mouth", 4),
    ("dizzy", "头晕", "Dizzy", "sitting dazed after a fall, swirly eyes, little stars circling the head, swaying", 6),
    ("dance", "跳舞", "Dance", "dancing happily to music, bouncing and swaying with arms up", 8),
    ("typing", "打字", "Type", "sitting and typing fast on a tiny laptop keyboard, focused", 6),
    ("eat", "吃东西", "Eat", "eating a small fish snack happily with both hands, chewing", 6),
    ("peek", "偷看", "Peek", "seen from the front, peeking round a corner on the right of the picture: she stands with her feet together and leans her head and upper body out to the right side of the image (her left), head tilted, as if looking out from behind a door frame; one hand raised beside her face at the right as if holding the frame's edge; curious, playful face, small head tilts from frame to frame. Draw her whole body from head to feet in every frame. Nothing but her: no wall, door, frame, line or edge of any kind; transparent background", 4),
    ("push", "推东西", "Push", "seen from the side facing right, pushing hard with both palms flat against a guide line: in every frame one straight vertical line of pure magenta #FF00FF, a thin hairline exactly 3 pixels thick, runs the full image height just right of her and both palms press on it; she leans forward, feet braced, straining. There is nothing else: no box, no wall, no object; the line is the only magenta in the picture", 6),
    ("pull", "拉东西", "Pull", "seen from the side facing right, pulling hard: in every frame one straight vertical line of pure magenta #FF00FF, a thin hairline exactly 3 pixels thick, runs the full image height just right of her and both hands grip it at chest height; she leans back away from it, arms stretched, heels dug in, stepping backwards to the left, straining. There is nothing else: no rope, no door, no wall, no object; the line is the only magenta in the picture", 6),
    ("held", "被拎起", "Held", "being lifted up by the back of the collar, legs dangling, surprised, arms limp", 4),
];

pub fn pose(name: &str) -> Option<&'static (&'static str, &'static str, &'static str, &'static str, u32)> {
    POSES.iter().find(|pose| pose.0 == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vitals() -> Vitals {
        Vitals {
            updated_at: 1_000,
            ..Default::default()
        }
    }

    #[test]
    fn closing_lite_freezes_needs_instead_of_starving_the_pet() {
        let mut pet = vitals();
        let before = pet.fullness;
        // A week away accounts for at most one step.
        pet.advance(1_000 + 7 * 24 * 3600, false);
        assert!(before - pet.fullness <= FULLNESS_PER_HOUR * 0.25 + 0.01);
    }

    #[test]
    fn a_neglected_pet_sulks_but_never_despairs_and_love_never_drops() {
        let mut pet = vitals();
        pet.affection = 40.;
        let mut now = 1_000;
        for _ in 0..(4 * 24 * 4) {
            now += 15 * 60;
            pet.advance(now, false);
        }
        assert_eq!(pet.fullness, 0.);
        assert!(pet.mood >= 15.);
        assert_eq!(pet.affection, 40.);
        assert_eq!(pet.feeling(), Feeling::Sleepy);
    }

    #[test]
    fn sleep_restores_energy() {
        let mut pet = vitals();
        pet.energy = 10.;
        pet.advance(1_000 + 15 * 60, true);
        assert!(pet.energy > 10.);
    }

    #[test]
    fn feeding_needs_snacks_and_room() {
        let mut pet = vitals();
        pet.snacks = 1;
        pet.fullness = 40.;
        assert_eq!(pet.feed(), Fed::Ate(Treat::Fish));
        assert_eq!(pet.feed(), Fed::NoSnacks);
        pet.snacks = 2;
        pet.fullness = 99.;
        assert_eq!(pet.feed(), Fed::Full);
        assert_eq!(pet.snacks, 2);
    }

    #[test]
    fn petting_has_diminishing_returns() {
        let mut pet = vitals();
        pet.mood = 20.;
        let counted = (0..60).filter(|_| pet.pat(2_000)).count();
        assert!(counted < 40, "{counted}");
        assert!(pet.mood < 100.);
        // A new session of petting counts again.
        assert!(pet.pat(2_000 + 11 * 60));
    }

    #[test]
    fn a_barrage_of_pokes_annoys() {
        let mut pet = vitals();
        let reactions: Vec<_> = (0..6).map(|_| pet.poke(5_000)).collect();
        assert_eq!(reactions[0], Poked::Giggle);
        assert_eq!(reactions[5], Poked::Annoyed);
        assert_eq!(pet.poke(5_020), Poked::Giggle);
    }

    #[test]
    fn levels_follow_affection() {
        let mut pet = vitals();
        assert_eq!(pet.level(), 0);
        pet.love(25.);
        assert_eq!(pet.level(), 1);
        assert!((0. ..1.).contains(&pet.level_progress()));
        pet.love(10_000.);
        assert_eq!(pet.level(), LEVELS.len() - 1);
        assert_eq!(pet.level_progress(), 1.);
    }

    #[test]
    fn brain_mood_nudges_are_bounded() {
        let mut pet = vitals();
        pet.mood = 50.;
        pet.nudge_mood(40.);
        assert_eq!(pet.mood, 53.);
    }

    #[test]
    fn evolutions_count_per_month_and_relearning_replaces() {
        let mut soul = PetSoul::default();
        let action = |name: &str, at| LearnedAction {
            name: name.into(),
            learned_at: at,
            ..Default::default()
        };
        soul.learn(action("stretch", 0));
        soul.learn(action("stretch", 40 * 24 * 3600));
        assert_eq!(soul.learned.len(), 1);
        assert_eq!(soul.evolutions_this_month(41 * 24 * 3600), 1);
    }
}
