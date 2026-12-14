use std::time::{Duration, Instant};

use super::bundled_skill::{self, Outcome};
use anyhow::Result;
use gpui::Context;

use super::Desktop;
use crate::{gateway::Gateway, pet::BRAIN_PROFILE, pet_games, pet_mind};

const RETRY: Duration = Duration::from_secs(60);

#[derive(Clone, Copy)]
pub(super) enum PetSkill {
    Evolution,
    Games,
}

impl PetSkill {
    fn definition(self) -> (&'static str, &'static str) {
        match self {
            Self::Evolution => ("pet-evolution", pet_mind::SKILL_MD),
            Self::Games => ("pet-games", pet_games::SKILL_MD),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Status {
    Installed,
    UseAttachment,
    Preserved,
}

#[derive(Default)]
struct Check {
    started: Option<Instant>,
    status: Option<Status>,
    checking: bool,
    attachment_sent: Option<Instant>,
    installed_path: Option<String>,
}

#[derive(Default)]
pub(super) struct SkillSync {
    evolution: Check,
    games: Check,
}

impl SkillSync {
    fn check(&mut self, skill: PetSkill) -> &mut Check {
        match skill {
            PetSkill::Evolution => &mut self.evolution,
            PetSkill::Games => &mut self.games,
        }
    }

    pub(super) fn needs_attachment(&self, skill: PetSkill) -> bool {
        let check = match skill {
            PetSkill::Evolution => &self.evolution,
            PetSkill::Games => &self.games,
        };
        check.status == Some(Status::UseAttachment)
            && check
                .attachment_sent
                .is_none_or(|at| at.elapsed() >= Duration::from_secs(5 * 60))
    }

    pub(super) fn sent_attachment(&mut self, skill: PetSkill) {
        self.check(skill).attachment_sent = Some(Instant::now());
    }

    pub(super) fn confirm_attachments(
        &mut self,
        session: &crate::session::Session,
        paths: &std::collections::BTreeMap<String, String>,
    ) {
        use crate::session::Row;
        if self.evolution.status != Some(Status::UseAttachment)
            && self.games.status != Some(Status::UseAttachment)
        {
            return;
        }
        // A skill_view receipt can confirm a release even on a gateway whose
        // workspace file reader cannot access the profile's skills directory.
        for row in session
            .rows
            .iter()
            .chain(&session.live)
            .rev()
            .take_while(|r| !matches!(r, Row::User(_) | Row::Background(_)))
        {
            let Row::Tool(tool) = row else { continue };
            if !tool.done || tool.failed || tool.name.as_ref() != "skill_view" {
                continue;
            }
            let Ok(view) = serde_json::from_str::<serde_json::Value>(&tool.output) else {
                continue;
            };
            let skill = match view["name"].as_str() {
                Some("pet-games") => PetSkill::Games,
                Some("pet-evolution") => PetSkill::Evolution,
                _ => continue,
            };
            let check = self.check(skill);
            if check.status == Some(Status::UseAttachment)
                && check.attachment_sent.is_some()
                && let Some((installed, required)) = view["content"]
                    .as_str()
                    .and_then(version)
                    .zip(version(skill.definition().1))
                && installed >= required
            {
                check.status = Some(Status::Installed);
            }
        }
        for skill in [PetSkill::Evolution, PetSkill::Games] {
            let check = self.check(skill);
            let (name, _) = skill.definition();
            if check.status == Some(Status::UseAttachment)
                && check.attachment_sent.is_some()
                && let Some(path) = paths.get(name)
            {
                let path = path.replace('\\', "/");
                if path.ends_with(&format!("/{name}/SKILL.md")) {
                    check.installed_path = Some(path);
                    check.started = None;
                }
            }
        }
    }

    pub(super) fn evolution_installed(&self) -> bool {
        self.evolution.status == Some(Status::Installed)
    }
}

fn version(content: &str) -> Option<(u32, u32, u32)> {
    let mut lines = content.trim_start_matches('\u{feff}').lines();
    if lines.next()?.trim() != "---" {
        return None;
    }
    let raw = lines
        .take_while(|line| line.trim() != "---")
        .find_map(|line| line.strip_prefix("version:"))?;
    let mut parts = raw.trim().trim_matches(['"', '\'']).split('.');
    Some((
        parts.next()?.parse().ok()?,
        parts.next().unwrap_or("0").parse().ok()?,
        parts.next().unwrap_or("0").parse().ok()?,
    ))
}

/// `content` is the bundled skill with the pets' folder spelled out.
async fn ensure_installed(
    gateway: &Gateway,
    skill: PetSkill,
    content: &str,
    root: &str,
) -> Result<Status> {
    let (name, bundled) = skill.definition();
    let state = bundled_skill::ensure_skill(gateway, BRAIN_PROFILE, name, content, |raw| {
        let old = raw
            .replace(root, "$HERMES_HOME/pets")
            .replace("~/.hermes/pets", "$HERMES_HOME/pets");
        let hashes: &[&str] = match skill {
            PetSkill::Games => &[
                "e6109a72f767fb5b38c12189b494c182cbc28c6340e542f9ae52cd35688094c8",
                "157d7f165b5b11e364c5b95038a059bced6a2d72efaedd53c5f948870df87114",
                "a36a12725928825c713b9623484fdd68ec98d31fef35a274abc0eee670412b10",
            ],
            PetSkill::Evolution => &[
                "3d036cbd24b7c11c5cef56ca3dd7b4c33cec1f6b0879ec8fdad37fed089940c3",
                "700f7c8e4c3c2f016efd4b2053a3a7e4a546f49a92fe4c19de8671640e053ade",
                "6396acedb5deda73967db4d7affe0fc046f9572d77511797e2ba9cb45318243e",
            ],
        };
        bundled_skill::normalized(&old) == bundled_skill::normalized(bundled)
            || hashes.contains(&bundled_skill::digest(&old).as_str())
    })
    .await?;
    Ok(match state {
        Outcome::Unavailable => Status::UseAttachment,
        Outcome::Ready | Outcome::Customized | Outcome::Preserved => Status::Installed,
        Outcome::Disabled => Status::Preserved,
    })
}

impl Desktop {
    pub(super) fn pet_check_skill(&mut self, skill: PetSkill, cx: &mut Context<Self>) {
        let brain_home = self.pet.brain_home.path.clone();
        let content = self.pet_paths(skill.definition().1);
        let root = self.pet_pets_root();
        let check = self.pet.skills.check(skill);
        if check.checking
            || check.started.is_some_and(|at| {
                at.elapsed()
                    < if check.status == Some(Status::Installed) {
                        Duration::from_secs(900)
                    } else {
                        RETRY
                    }
            })
        {
            return;
        }
        let Some(gateway) = self.gateway.clone() else {
            return;
        };
        check.started = Some(Instant::now());
        check.checking = true;
        let (name, bundled) = skill.definition();
        let path = check
            .installed_path
            .clone()
            .or_else(|| Some(format!("{}/skills/{name}/SKILL.md", brain_home?)));
        let epoch = self.pet.connection_epoch;
        let job = self.runtime.spawn(async move {
            let status = ensure_installed(&gateway, skill, &content, &root).await?;
            if status != Status::UseAttachment {
                return Ok(status);
            }
            if let Some(path) = path
                && let Ok(Some(content)) = gateway.read_text(&path, BRAIN_PROFILE).await
                && let Some((installed, required)) = version(&content).zip(version(bundled))
                && installed >= required
            {
                return Ok(Status::Installed);
            }
            anyhow::Ok(Status::UseAttachment)
        });
        cx.spawn(async move |view, cx| {
            let status = job.await.ok().and_then(Result::ok);
            let _ = view.update(cx, |this, _| {
                if this.pet.connection_epoch == epoch {
                    let check = this.pet.skills.check(skill);
                    check.checking = false;
                    if status.is_some() {
                        check.status = status;
                    }
                }
            });
        })
        .detach();
    }
}
