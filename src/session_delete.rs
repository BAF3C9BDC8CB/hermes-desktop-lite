use gpui::{Context, Task, Window};
use gpui_component::{WindowExt, button::ButtonVariant};
use serde_json::json;

use super::{Call, Desktop, TabClose};
use crate::{
    gateway::missing_rest_method,
    i18n::{format_text, text as tr},
    session::{SessionTarget, compact_preview},
    settings::Workspace,
};

#[derive(Default)]
pub(super) struct SessionDeletion {
    pub unavailable: bool,
    pub job: Option<Task<()>>,
}

impl Desktop {
    pub(super) fn confirm_delete_session(
        &self,
        target: SessionTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(gateway) = self.gateway.clone().filter(|_| self.out.is_some()) else {
            return;
        };
        let view = cx.weak_entity();
        let title = compact_preview(
            if target.title.trim().is_empty() {
                &target.id
            } else {
                &target.title
            },
            72,
        );
        let profile = self.profile_label(&target.profile);
        let warning = format_text!(
            "将永久删除「{profile}」中的会话「{title}」及其全部消息。此操作无法撤销。",
            "“{title}” in {profile} and all its messages will be permanently deleted. This can’t be undone."
        );
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let view = view.clone();
            let target = target.clone();
            let gateway = gateway.clone();
            dialog
                .confirm()
                .title(tr("删除会话？"))
                .description(warning.clone())
                .cancel_text(tr("取消"))
                .ok_text(tr("删除"))
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    let _ = view.update(cx, |this, cx| {
                        if this
                            .gateway
                            .as_ref()
                            .is_some_and(|g| g.uses_same_connection(&gateway))
                        {
                            this.delete_session(target.clone(), window, cx);
                        }
                    });
                    true
                })
        });
    }

    fn delete_session(
        &mut self,
        target: SessionTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(gateway) = self.gateway.clone().filter(|_| self.out.is_some()) else {
            return;
        };
        if self.session_deletion.job.is_some() || self.session_deletion.unavailable {
            return;
        }
        let profile = target.profile.clone();
        let request = self
            .runtime
            .spawn(async move { gateway.delete_session(&target.id, &target.profile).await });
        self.session_deletion.job = Some(cx.spawn_in(window, async move |view, cx| {
            let result = request.await.map_err(anyhow::Error::from).and_then(|r| r);
            let _ = view.update_in(cx, |this, window, cx| {
                this.session_deletion.job = None;
                match result {
                    Ok(ids) => {
                        for id in ids {
                            this.forget_deleted_session(&profile, &id, window, cx);
                        }
                        if this.active_profile() == profile {
                            this.fetch_list(0, false, window, cx);
                        }
                        this.refresh_unread_sessions(profile, cx);
                        this.persist(cx);
                    }
                    Err(error) => {
                        this.session_deletion.unavailable = missing_rest_method(&error);
                        this.banner = Some(error.to_string().into());
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn forget_deleted_session(
        &mut self,
        profile: &str,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.forget_pin_position(profile, id, cx);
        self.patch_profile_rows(profile, id, &json!({"hidden":true}));
        self.unread_sessions.record(profile, id, false);
        let tabs: Vec<_> = self
            .workspace()
            .into_iter()
            .flat_map(|ws| &ws.tabs)
            .filter(|tab| tab.session.as_deref() == Some(id) && self.tab_profile(tab) == profile)
            .map(|tab| tab.id.clone())
            .collect();
        for tab in tabs {
            self.close_chat_tabs(&tab, TabClose::Deleted, window, cx);
        }

        let serving = self.profiles.serving.clone();
        let other_owner = self
            .sessions
            .get(id)
            .is_some_and(|s| self.timing_profile(s) != profile);
        forget_saved_session(self.workspace_mut(), profile, &serving, id, other_owner);
        if other_owner {
            return;
        }
        self.history_reads.remove(id);
        self.aliases.retain(|_, key| key != id);
        #[cfg(windows)]
        if let Some(s) = self.sessions.get(id) {
            self.events.remove(&s.runtime);
            self.device.end_screen_session(&s.runtime, id);
        }
        if let Some(upload) = self.sessions.remove(id).and_then(|s| s.upload) {
            upload.cancel.cancel();
        }
        // Late replies must not restore a deleted transcript or address its old session.
        self.pending.retain(|_, call| {
            !matches!(call,
                Call::Replay(key) | Call::Resume { key, .. } | Call::RunningReplay(key, _)
                | Call::Submit(key, _) | Call::CorrectTurn(key, _) | Call::Stop(key)
                | Call::Answer(key, _) | Call::Resolve(key, _) | Call::Rewrite(key, _)
                | Call::CancelQueued(key, _) | Call::ReplaceQueued(key, _, _)
                | Call::SkillDispatch(key, _) if key == id
            )
        });
    }
}

fn forget_saved_session(
    ws: &mut Workspace,
    profile: &str,
    serving: &str,
    id: &str,
    other_owner: bool,
) {
    let owns = |name: &str| (if name.is_empty() { serving } else { name }) == profile;
    ws.closed_tabs
        .retain(|tab| tab.session.as_deref() != Some(id) || !owns(&tab.profile));
    ws.bookmarks
        .retain(|mark| mark.session != id || !owns(&mark.profile));
    if let Some(colors) = ws.session_title_colors.get_mut(profile) {
        colors.remove(id);
    }
    if let Some(timings) = ws.transcript_timings.get_mut(profile) {
        timings.remove(id);
    }
    if let Some(receipts) = ws.command_receipts.get_mut(profile) {
        receipts.remove(id);
    }
    if other_owner
        || ws
            .tabs
            .iter()
            .chain(&ws.closed_tabs)
            .any(|tab| tab.session.as_deref() == Some(id))
    {
        return;
    }
    ws.drafts.remove(id);
    ws.draft_files.remove(id);
    ws.draft_skills.remove(id);
    ws.draft_launch.remove(id);
    ws.pending_submissions.remove(id);
    ws.pending_rewrites.remove(id);
    ws.followups.remove(id);
    ws.reading_positions.remove(id);
    ws.collapsed_composer_status.remove(id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::ChatTab;

    #[test]
    fn deleted_chat_cannot_be_reopened_and_other_profiles_keep_their_drafts() {
        let mut ws = Workspace::default();
        for profile in ["", "other"] {
            let mut tab = ChatTab::draft();
            tab.session = Some("same".into());
            tab.profile = profile.into();
            ws.closed_tabs.push(tab);
        }
        ws.drafts.insert("same".into(), "keep".into());
        forget_saved_session(&mut ws, "default", "default", "same", false);
        assert_eq!(ws.closed_tabs.len(), 1);
        assert_eq!(ws.closed_tabs[0].profile, "other");
        assert_eq!(ws.drafts["same"], "keep");
        forget_saved_session(&mut ws, "other", "default", "same", false);
        assert!(ws.closed_tabs.is_empty());
        assert!(ws.drafts.is_empty());
    }
}
