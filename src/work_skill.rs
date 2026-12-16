//! Sync only the bundled desktop skill into the active gateway profile.
use super::Desktop;
#[cfg(test)]
use super::bundled_skill::editable;
use super::bundled_skill::{self, Outcome};
use crate::{gateway::Gateway, i18n::text as tr, settings::DeviceMode};
use anyhow::Result;
use gpui::Context;
#[cfg(test)]
use serde_json::{Value, json};
use std::time::{Duration, Instant};

use std::collections::HashMap;

const SKILL: &str = "lite-desktop-control";
const CONTENT: &str = include_str!("../skills/lite-desktop-control/SKILL.md");

// Recognize only exact revisions whose guidance is included in CONTENT.
// The second 2.0.0 variant adds screenshot coordinates and draft verification.
const BUNDLED: [&str; 24] = [
    "af0729e6af0be3e4a3e346abc5725d6e842a4937ec818cbffc23530723672f2e",
    "4a183099bc07301be20023921a8a697a4d1319769c306b4bf695b60625dc3d2a",
    "8f7076f275269bfbe978ff3011981a83d192a94fad3007f97d8ac529f92b46cf",
    "1a72b3ddebbea372716a8c9750ff903e7a733d84dbc848b02065a1f46c11681a",
    "4dc46e753a42a7e184484a087581b6b00726cace97023842126536176ccb8dda",
    "f584417e2b4595213031308f29710b6145390a2d1df7341c9125ac2b838894ce",
    "82bdfcfed21dff2d56c9174d4cd71f067171b361f10a5eaf882d09cec1353fdd",
    "c7a184433fed0027925c9c4b85094eca1c1ece2f5afbef319ff6e4e2e9edf8f2",
    "8193ccc6a42f53f03ef6efeb75ecb4d23024e563f83bc9b9cc8d97ba8c14b117",
    "9af8af4acac61c6fafb4959e9339d82b98e592729c8cefe84ae15fa7415fecfa",
    "594d0a89056fbc22bedad605a39506b990e0873cd240633862e713eaf2302ee5",
    "8384a45d4106c573b2b646f08f39fd6ba4c6dbffa3faaca9872f573bef0bfb14",
    "129f978f7770138d19740f4dbcb1fd8289c79545d2d8eabfc16562bf02c8e197",
    "28f5cdb107933e894dcc11167f99befa01785acafbfb848fc097106625011b08",
    "d3a38c587d3de2c15392c6fdec7f35ab3f901ef1aff179bbf9ea106ae4a29a14",
    "36f92e5423e769997ba15cfd15fcfba0737e76781fe8c07e6141924c486a8e8e",
    "5ba1804c5bbf90b9b1c6059d2aef8036477b18822fc287f7b963aae9bae15bac",
    "77fab32debcd6ba9d3a1db3a1a0284a5008135ff10737ec370fead2ced43fc6f",
    // The 2.0.3 variant with unchanged-frame and interrupted-draft guidance.
    "5943dcc7424743af917e8ad761ad3bf254d262d9201a9dfadb16627e512620f6",
    "7d5cce180069105dd4d4413d3686b5813b0ed2e3a6c3db4e5a0378fc035a5b36",
    "355c8564f5ba8ef3db9557811466c4b944712555de697d56d9a4d26c8a4bc5b5",
    "28fc1f9849b765e0d0ef40a476084e1ff7274d02b87b2f650b1b058adcf891e7",
    "71eda650c081bda8c22e7789bc9dd41e3fe98b11d6626f284ad1cc991869304d",
    "b8052d7c7c128efc6cbaa06d5be4192b80389313584982e8b31b8e0e4ac24576",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Syncing,
    Ready,
    Preserved,
    Extendable,
    Unavailable,
    Failed,
}
struct Entry {
    state: State,
    since: Instant,
    finished: tokio::sync::watch::Receiver<bool>,
}
#[derive(Default)]
pub(super) struct Sync(HashMap<String, Entry>);
impl Sync {
    pub(super) fn invalidate(&mut self, profile: &str) {
        self.0.remove(profile);
    }
    pub(super) fn pending(&self, profile: &str) -> Option<tokio::sync::watch::Receiver<bool>> {
        self.0
            .get(profile)
            .filter(|e| e.state == State::Syncing)
            .map(|e| e.finished.clone())
    }
}

fn action(raw: &str) -> Option<State> {
    if bundled_skill::normalized(raw) == bundled_skill::normalized(CONTENT) {
        Some(State::Ready)
    } else if BUNDLED.contains(&bundled_skill::digest(raw).as_str()) {
        None
    } else {
        Some(State::Preserved)
    }
}
const EVENTS_HEADING: &str = "## Local events and programs";
fn supplement(raw: &str) -> Option<String> {
    if !raw
        .lines()
        .any(|l| l.trim() == "name: lite-desktop-control")
        || (raw.contains("litecua_status") && raw.contains("desktop_mcp_servers"))
    {
        return None;
    }
    let section = CONTENT
        .split_once(EVENTS_HEADING)?
        .1
        .split_once("## Windows compatibility path")?
        .0
        .trim();
    // Update only the unmodified old discovery line. All local instructions stay verbatim.
    let old = "description: Control Windows apps on a connected Lite computer.";
    let mut content = raw.to_owned();
    if raw.lines().nth(2) == Some(old) {
        content = raw.replacen(
            old,
            CONTENT.lines().find(|l| l.starts_with("description: "))?,
            1,
        );
    }
    if !raw.contains(EVENTS_HEADING) && !raw.contains("lite-event capabilities"){
        content.push_str(&format!("\n\n{EVENTS_HEADING}\n\n{section}"));
    }
    let routing=CONTENT.split_once("## Identify the connected desktop")?.1.split_once("## When to Use")?.0.trim();
    Some(format!("{content}\n\n## Identify the connected desktop\n\n{routing}\n"))
}
async fn sync(gateway: &Gateway, profile: &str) -> Result<State> {
    let mut extendable = false;
    let outcome = bundled_skill::ensure_skill(gateway, profile, SKILL, CONTENT, |raw| {
        let known = action(raw).is_none();
        extendable = !known && supplement(raw).is_some();
        known
    })
    .await?;
    Ok(match outcome {
        Outcome::Ready => State::Ready,
        Outcome::Unavailable => State::Unavailable,
        Outcome::Customized if extendable => State::Extendable,
        _ => State::Preserved,
    })
}
async fn extend(gateway: &Gateway, profile: &str) -> Result<State> {
    let query = [("name", SKILL.to_owned()), ("profile", profile.to_owned())];
    let doc = gateway
        .api(reqwest::Method::GET, "api/skills/content", &query, None)
        .await?;
    let Some(raw) = doc["content"].as_str() else {
        return Ok(State::Preserved);
    };
    let Some(combined) = supplement(raw) else {
        return Ok(State::Preserved);
    };
    let outcome = bundled_skill::update_existing(gateway, profile, SKILL, raw, &combined).await?;
    Ok(if outcome == Outcome::Ready {
        State::Ready
    } else {
        State::Preserved
    })
}

impl Desktop {
    pub(super) fn can_extend_work_skill(&self) -> bool {
        self.device
            .skills
            .0
            .get(self.active_profile())
            .is_some_and(|e| e.state == State::Extendable)
    }
    pub(super) fn extend_work_skill(&mut self, cx: &mut Context<Self>) {
        if !self.can_extend_work_skill() {
            return;
        }
        let profile = self.active_profile().to_owned();
        self.begin_sync(&profile, true, cx);
    }

    pub(super) fn sync_work_skill(&mut self, cx: &mut Context<Self>) {
        let profile = self.active_profile().to_owned();
        self.sync_profile_skill(&profile, cx);
    }

    pub(super) fn sync_profile_skill(&mut self, profile: &str, cx: &mut Context<Self>) {
        self.ensure_desktop_relay(profile,cx);
        self.begin_sync(profile, false, cx);
    }
    fn begin_sync(&mut self, profile: &str, manual: bool, cx: &mut Context<Self>) {
        if !self.device.supported
            || self.device_mode() == DeviceMode::Off
            || self.out.is_none()
            || !self.work_prefs().sync_skill
            || profile.is_empty()
            || profile == crate::pet::BRAIN_PROFILE
        {
            return;
        }
        if !manual && let Some(e) = self.device.skills.0.get(profile) {
            let ttl = match e.state {
                State::Syncing => return,
                State::Failed => 30,
                State::Unavailable => 300,
                _ => 900,
            };
            if e.since.elapsed() < Duration::from_secs(ttl) {
                return;
            }
        }
        let Some(gateway) = self.gateway.clone() else {
            return;
        };
        let profile = profile.to_owned();
        let (signal, finished) = tokio::sync::watch::channel(false);
        self.device.skills.0.insert(
            profile.clone(),
            Entry {
                state: State::Syncing,
                since: Instant::now(),
                finished,
            },
        );
        let dest = profile.clone();
        let job = self.runtime.spawn(async move {
            tokio::time::timeout(Duration::from_secs(15), async {
                if manual {
                    extend(&gateway, &dest).await
                } else {
                    sync(&gateway, &dest).await
                }
            })
            .await
        });
        cx.spawn(async move |view, cx| {
            let state = job
                .await
                .ok()
                .and_then(Result::ok)
                .and_then(Result::ok)
                .unwrap_or(State::Failed);
            let _ = view.update(cx, |this, cx| {
                if let Some(entry) = this.device.skills.0.get_mut(&profile)
                    && entry.finished.same_channel(&signal.subscribe())
                {
                    entry.state = state;
                    entry.since = Instant::now();
                    if state == State::Ready {
                        this.refresh_slash_connection(cx);
                    }
                    cx.notify();
                }
            });
            signal.send_replace(true);
            if state == State::Failed {
                cx.background_executor()
                    .timer(Duration::from_secs(31))
                    .await;
                let _ = view.update(cx, |this, cx| {
                    if this.device.skills.0.get(&profile)
                        .is_some_and(|e| e.finished.same_channel(&signal.subscribe())) {
                        this.begin_sync(&profile, false, cx);
                    }
                });
            }
        })
        .detach();
    }

    pub(super) fn work_skill_status(&self) -> &'static str {
        match self
            .device
            .skills
            .0
            .get(self.active_profile())
            .map(|e| e.state)
        {
            Some(State::Extendable) => tr("已保留自定义内容，可补充桌面工具说明"),
            Some(State::Ready) => tr("技能已就绪，新对话可用"),
            Some(State::Syncing) => tr("正在同步电脑控制技能"),
            Some(State::Preserved) => tr("已保留此档案的技能设置和自定义内容"),
            Some(State::Unavailable) => tr("网关不支持技能同步，可使用标准控制"),
            Some(State::Failed) => tr("技能同步失败，标准控制仍可用"),
            None => tr("首次使用时同步至当前对话的配置档案"),
        }
    }
    pub(super) fn reset_work_skill(&mut self) {
        self.device.skills.0.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn protect_remote_edits_and_disabled_skills() {
        // A Windows checkout may already have CRLF line endings in CONTENT.
        let crlf = CONTENT.replace("\r\n", "\n").replace('\n', "\r\n");
        assert_eq!(action(&crlf), Some(State::Ready));
        assert_eq!(
            action(&format!("{CONTENT}\nCustom rule")),
            Some(State::Preserved)
        );
        assert!(!editable(&json!({"enabled":false,"locked":false})));
        assert!(!editable(&json!({"enabled":true,"locked":true})));
        assert!(editable(
            &json!({"enabled":true,"locked":false,"provenance":"agent"})
        ));
    }
}

#[cfg(test)]
#[path = "work_skill_tests.rs"]
mod contracts;
