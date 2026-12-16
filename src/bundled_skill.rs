//! All bundled skills use one conservative write policy, scoped to a gateway profile.
use crate::gateway::{Gateway, is_not_found, missing_skill_api};
use anyhow::{Result, ensure};
use reqwest::Method;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

#[path = "skill_merge.rs"]
mod skill_merge;
const ENDPOINT: &str = "api/skills/content";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Ready,
    Preserved,
    Customized,
    Disabled,
    Unavailable,
}

pub(super) fn normalized(raw: &str) -> String {
    raw.trim_start_matches('\u{feff}')
        .trim()
        .replace("\r\n", "\n")
}
pub(super) fn digest(raw: &str) -> String {
    Sha256::digest(normalized(raw).as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
pub(super) fn editable(row: &Value) -> bool {
    row["locked"] == false
        && row["enabled"] == true
        && !matches!(
            row["provenance"].as_str(),
            Some("external" | "hub" | "bundled")
        )
}

pub(super) async fn ensure_skill(
    gateway: &Gateway,
    profile: &str,
    name: &str,
    content: &str,
    known_old: impl FnMut(&str) -> bool,
) -> Result<Outcome> {
    reconcile(gateway, profile, name, content, true, known_old).await
}

pub(super) async fn update_existing(
    gateway: &Gateway,
    profile: &str,
    name: &str,
    expected: &str,
    content: &str,
) -> Result<Outcome> {
    reconcile(gateway, profile, name, content, false, |raw| {
        raw == expected
    })
    .await
}

async fn reconcile(
    gateway: &Gateway,
    profile: &str,
    name: &str,
    content: &str,
    create: bool,
    mut known_old: impl FnMut(&str) -> bool,
) -> Result<Outcome> {
    let scope = if profile.is_empty() {
        vec![]
    } else {
        vec![("profile", profile.to_owned())]
    };
    let mut query = vec![("name", name.to_owned())];
    query.extend(scope.clone());
    let read = || gateway.api(Method::GET, ENDPOINT, &query, None);
    let baseline = skill_merge::baseline(gateway, profile, name);
    let bundled = content;
    let mut next = content.to_owned();
    let method = match read().await {
        Ok(reply) => {
            let rows = gateway.api(Method::GET, "api/skills", &scope, None).await?;
            let Some(row) = rows
                .as_array()
                .and_then(|list| list.iter().find(|r| r["name"] == name))
            else {
                return Ok(Outcome::Preserved);
            };
            if row["enabled"] == false {
                return Ok(Outcome::Disabled);
            }
            if !editable(row) {
                return Ok(Outcome::Preserved);
            }
            let Some(raw) = reply["content"].as_str() else {
                return Ok(Outcome::Preserved);
            };
            if normalized(raw) == normalized(bundled) {
                if create {
                    skill_merge::remember(baseline.as_ref(), bundled);
                }
                return Ok(Outcome::Ready);
            }
            if !known_old(raw) {
                if !create {
                    return Ok(Outcome::Customized);
                }
                let Some(base) = baseline
                    .as_ref()
                    .and_then(|p| std::fs::read_to_string(p).ok())
                else {
                    return Ok(Outcome::Customized);
                };
                let Some(merged) = skill_merge::merge(&base, raw, bundled) else {
                    return Ok(Outcome::Customized);
                };
                next = merged;
                if normalized(&next) == normalized(raw) {
                    skill_merge::remember(baseline.as_ref(), bundled);
                    return Ok(Outcome::Ready);
                }
            }
            if read().await?["content"] != reply["content"] {
                return Ok(Outcome::Preserved);
            }
            Method::PUT
        }
        Err(e) if missing_skill_api(&e) => return Ok(Outcome::Unavailable),
        Err(e) if is_not_found(&e) && !create => return Ok(Outcome::Preserved),
        Err(e) if is_not_found(&e) => Method::POST,
        Err(e) => return Err(e),
    };
    let url = if method == Method::POST {
        "api/skills"
    } else {
        ENDPOINT
    };
    let result = gateway
        .api(
            method.clone(),
            url,
            &scope,
            Some(json!({"name":name,"profile":profile,"content":next})),
        )
        .await;
    if result.as_ref().is_err_and(missing_skill_api) {
        return Ok(Outcome::Unavailable);
    }
    // A second client may have created the same skill while our POST was in flight.
    if method == Method::PUT {
        result?;
    }
    let back = read().await?;
    ensure!(
        back["content"]
            .as_str()
            .is_some_and(|raw| normalized(raw) == normalized(&next)),
        "Skill verification failed"
    );
    if create {
        skill_merge::remember(baseline.as_ref(), bundled);
    }
    Ok(Outcome::Ready)
}
