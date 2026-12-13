//! Sync only the bundled desktop skill into the active gateway profile.
use super::Desktop;
use crate::{
    gateway::{Gateway, is_not_found, missing_skill_api},
    i18n::text as tr,
    settings::{DeviceMode, ScreenMode},
};
use anyhow::{Result, ensure};
use gpui::Context;
use reqwest::Method;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;

const SKILL: &str = "lite-desktop-control";
const CONTENT: &str = include_str!("../skills/lite-desktop-control/SKILL.md");
const ENDPOINT: &str = "api/skills/content";
// Recognize only exact revisions whose guidance is included in CONTENT.
// The second 2.0.0 variant adds screenshot coordinates and draft verification.
const BUNDLED: [&str; 6] = [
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
    Unavailable,
    Failed,
}
#[derive(Default)]
pub(super) struct Sync(HashMap<String, State>);

fn normalized(raw: &str) -> String {
    raw.trim_start_matches('\u{feff}')
        .trim()
        .replace("\r\n", "\n")
}
fn editable(row: &Value) -> bool {
    row["locked"] == false
        && row["enabled"] == true
        && !matches!(
            row["provenance"].as_str(),
            Some("external" | "hub" | "bundled")
        )
}
fn action(raw: &str) -> Option<State> {
    let remote = normalized(raw);
    if remote == normalized(CONTENT) {
        Some(State::Ready)
    } else if BUNDLED.contains(
        &Sha256::digest(remote.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
            .as_str(),
    ) {
        None
    } else {
        Some(State::Preserved)
    }
}
async fn sync(gateway: &Gateway, profile: &str) -> Result<State> {
    let profile_arg = [("profile", profile.to_owned())];
    let query = [("name", SKILL.into()), ("profile", profile.to_owned())];
    let (method, endpoint) = match gateway.api(Method::GET, ENDPOINT, &query, None).await {
        Ok(reply) => {
            let raw = reply["content"].as_str().unwrap_or("");
            let rows = gateway
                .api(Method::GET, "api/skills", &profile_arg, None)
                .await?;
            let Some(row) = rows
                .as_array()
                .and_then(|list| list.iter().find(|r| r["name"] == SKILL))
            else {
                return Ok(State::Preserved);
            };
            if !editable(row) {
                return Ok(State::Preserved);
            }
            if let Some(state) = action(raw) {
                return Ok(state);
            }
            // Avoid overwriting an intervening edit from another client.
            let latest = gateway.api(Method::GET, ENDPOINT, &query, None).await?;
            if latest["content"] != reply["content"] {
                return Ok(State::Preserved);
            }
            (Method::PUT, ENDPOINT)
        }
        Err(e) if missing_skill_api(&e) => return Ok(State::Unavailable),
        Err(e) if is_not_found(&e) => (Method::POST, "api/skills"),
        Err(e) => return Err(e),
    };
    let body = json!({"profile":profile,"name":SKILL,"content":CONTENT});
    if let Err(e) = gateway
        .api(method, endpoint, &profile_arg, Some(body))
        .await
    {
        if missing_skill_api(&e) {
            return Ok(State::Unavailable);
        }
        return Err(e);
    }
    let back = gateway.api(Method::GET, ENDPOINT, &query, None).await?;
    ensure!(
        action(back["content"].as_str().unwrap_or("")) == Some(State::Ready),
        "Skill verification failed"
    );
    Ok(State::Ready)
}

impl Desktop {
    pub(super) fn sync_work_skill(&mut self, cx: &mut Context<Self>) {
        if !self.device.supported || self.device_mode() == DeviceMode::Off || self.out.is_none() {
            return;
        }
        let prefs = self.work_prefs();
        if !prefs.sync_skill || prefs.mode == ScreenMode::Main {
            return;
        }
        let profile = self.active_profile().to_owned();
        if profile.is_empty()
            || profile == crate::pet::BRAIN_PROFILE
            || self.device.skills.0.contains_key(&profile)
        {
            return;
        }
        let Some(gateway) = self.gateway.clone() else {
            return;
        };
        self.device.skills.0.insert(profile.clone(), State::Syncing);
        let epoch = self.device.epoch;
        let runtime = self.runtime.clone();
        cx.spawn(async move |view, cx| {
            let dest = profile.clone();
            let result = runtime
                .spawn(async move { sync(&gateway, &dest).await })
                .await;
            let state = result.ok().and_then(Result::ok).unwrap_or(State::Failed);
            let _ = view.update(cx, |this, cx| {
                if this.device.epoch == epoch {
                    this.device.skills.0.insert(profile, state);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn work_skill_status(&self) -> &'static str {
        match self.device.skills.0.get(self.active_profile()) {
            Some(State::Ready) => tr("技能已就绪，新对话可用"),
            Some(State::Syncing) => tr("正在同步电脑控制技能"),
            Some(State::Preserved) => tr("保留当前配置档案的技能设置"),
            Some(State::Unavailable) => tr("网关不支持技能同步，可使用标准控制"),
            Some(State::Failed) => tr("技能同步失败，标准控制仍可用"),
            None => tr("首次使用时同步至当前对话的配置档案"),
        }
    }
    pub(super) fn reset_work_skill(&mut self) {
        let profile = self.active_profile().to_owned();
        self.device.skills.0.remove(&profile);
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
