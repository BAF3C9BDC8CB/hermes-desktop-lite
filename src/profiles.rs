use crate::i18n::text as tr;

use std::collections::HashMap;

use gpui::{Context, ListOffset, SharedString, Task, Window};
use serde_json::Value;

use crate::{
    session::{Summary, string},
    settings::{ChatTab, ModelChoice},
};

use super::Desktop;

#[derive(Clone)]
pub(super) struct Profile {
    pub name: String,
    pub label: SharedString,
    pub model: Option<ModelChoice>,
    pub path: SharedString,
    pub is_default: bool,
    pub has_env: bool,
    pub skill_count: Option<u64>,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct ListScope {
    pub profile: String,
    pub archived: bool,
    pub query: String,
}

#[derive(Default)]
struct CachedPage {
    rows: Vec<Summary>,
    next: Option<usize>,
    scroll: Option<ListOffset>,
    ready: bool,
}

#[derive(Default)]
pub(super) struct Profiles {
    pub entries: Vec<Profile>,
    pub serving: String,
    pub scope: ListScope,
    pub ready: bool,
    pub last_tabs: HashMap<String, String>,
    pages: HashMap<(String, bool), CachedPage>,
    job: Option<Task<()>>,
}

impl Desktop {
    pub(super) fn active_profile(&self) -> &str {
        self.workspace()
            .and_then(|workspace| {
                let id = workspace.active_tab.as_ref()?;
                workspace.tabs.iter().find(|tab| &tab.id == id)
            })
            .map(|tab| self.tab_profile(tab))
            .unwrap_or(&self.profiles.serving)
    }

    pub(super) fn tab_profile<'a>(&'a self, tab: &'a ChatTab) -> &'a str {
        if tab.profile.is_empty() {
            &self.profiles.serving
        } else {
            &tab.profile
        }
    }

    pub(super) fn profile_label(&self, name: &str) -> SharedString {
        self.profiles
            .entries
            .iter()
            .find(|profile| profile.name == name)
            .map(|profile| profile.label.clone())
            .unwrap_or_else(|| {
                if name.is_empty() {
                    tr("默认").into()
                } else {
                    name.to_owned().into()
                }
            })
    }

    pub(super) fn profile_model(&self, name: &str) -> Option<ModelChoice> {
        self.profiles
            .entries
            .iter()
            .find(|profile| profile.name == name)?
            .model
            .clone()
    }

    pub(super) fn profile_summary(&self, profile: &str, id: &str) -> Option<&Summary> {
        self.rows
            .iter()
            .find(|row| row.profile == profile && row.id == id)
            .or_else(|| {
                self.profiles
                    .pages
                    .iter()
                    .filter(|((owner, _), _)| owner == profile)
                    .find_map(|(_, page)| page.rows.iter().find(|row| row.id == id))
            })
    }

    pub(super) fn watch_desktop_profiles(&mut self,window:&mut Window,cx:&mut Context<Self>){
        let Some(out)=self.out.as_ref().map(|s|s.downgrade()) else{return};
        cx.spawn_in(window,async move|view,cx|{
            loop{
                cx.background_executor().timer(std::time::Duration::from_secs(60)).await;
                let keep=view.update_in(cx,|this,window,cx|{
                    if !out.upgrade().is_some_and(|s|this.out.as_ref().is_some_and(|current|s.same_channel(current))){return false;}
                    if this.device.supported && this.device_mode()!=crate::settings::DeviceMode::Off {
                        this.load_profiles(window,cx);
                    }
                    true
                });
                if !matches!(keep,Ok(true)){return;}
            }
        }).detach();
    }
    pub(super) fn load_profiles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(gateway) = self.gateway.clone() else {
            return;
        };
        self.profile_editor.roster_failed = false;
        let runtime = self.runtime.clone();
        self.profiles.job = Some(cx.spawn_in(window, async move |view, cx| {
            let roster = runtime
                .spawn(async move {
                    tokio::join!(
                        gateway.api(reqwest::Method::GET, "api/profiles", &[], None),
                        gateway.api(reqwest::Method::GET, "api/profiles/active", &[], None),
                    )
                })
                .await;
            let Ok((Ok(roster), status)) = roster.as_ref() else {
                let _ = view.update_in(cx, |this, _, cx| {
                    this.profile_editor.roster_failed = true;
                    cx.notify();
                });
                return;
            };
            let Some(rows) = roster["profiles"].as_array() else {
                let _ = view.update_in(cx, |this, _, cx| {
                    this.profile_editor.roster_failed = true;
                    cx.notify();
                });
                return;
            };
            let serving = status
                .as_ref()
                .ok()
                .map(|status| string(status, "current"))
                .filter(|name| rows.iter().any(|row| row["name"] == *name))
                .or_else(|| {
                    rows.iter()
                        .find(|row| row["is_default"] == true)
                        .map(|row| string(row, "name"))
                })
                .or_else(|| rows.first().map(|row| string(row, "name")))
                .unwrap_or_default()
                .to_owned();
            let mut entries: Vec<_> = rows.iter().filter_map(profile_entry).collect();
            entries.sort_by(|left, right| {
                (left.name != serving, &left.name).cmp(&(right.name != serving, &right.name))
            });
            let _ = view.update_in(cx, |this, window, cx| {
                for old in &this.profiles.entries {
                    if !entries.iter().any(|p|p.name == old.name && p.path == old.path && p.skill_count == old.skill_count) {
                        this.device.skills.invalidate(&old.name);
                        this.device.capabilities.checked.remove(&old.name);
                        if !entries.iter().any(|p|p.name==old.name && p.path==old.path){
                            this.device.capabilities.setup.invalidate(&old.name);
                            this.device.capabilities.versions.remove(&old.name);
                            this.device.relay.forget_profile(&old.name);
                            if let Some(g)=&this.gateway {super::mcp_panel::local::retire(g,&old.name,None);}
                        }
                    }
                }
                this.profiles.entries = entries;
                let serving_changed = this.profiles.serving != serving;
                this.terminals.resolve_serving_profile(&serving);
                this.profiles.serving = serving;
                this.sync_desktop_profiles(cx);
                this.sync_profile_editor(window, cx);
                this.sync_tab_sidebar(window, cx);
                if serving_changed {
                    this.refresh_busy_input(cx);
                }
                if serving_changed
                    && this.workspace().is_some_and(|workspace| {
                        workspace
                            .tabs
                            .iter()
                            .any(|tab| tab.profile.is_empty() && tab.session.is_some())
                    })
                {
                    this.refresh_unread_sessions(this.profiles.serving.clone(), cx);
                }
                cx.notify();
            });
        }));
    }

    pub(super) fn open_profile(
        &mut self,
        profile: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_profile() == profile {
            return;
        }
        let preferred = self.profiles.last_tabs.get(profile);
        let existing = self.workspace().and_then(|workspace| {
            let mut tabs = workspace
                .tabs
                .iter()
                .filter(|tab| self.tab_profile(tab) == profile);
            tabs.clone()
                .find(|tab| Some(&tab.id) == preferred)
                .or_else(|| tabs.next())
                .map(|tab| tab.id.clone())
        });
        if let Some(id) = existing {
            self.select_tab(&id, window, cx);
            return;
        }
        let mut tab = ChatTab::draft();
        tab.profile = profile.to_owned();
        let id = tab.id.clone();
        self.workspace_mut().tabs.push(tab);
        self.select_tab(&id, window, cx);
    }

    pub(super) fn sync_tab_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.profiles.scope.profile == self.active_profile() {
            return;
        }
        self.archived_only = false;
        self.archived_hint = false;
        self.archived_hint_job = None;
        self.query.clear();
        self.search
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.fetch_list(0, false, window, cx);
        self.sync_cron(window, cx);
        self.apply_reasoning_visibility();
        self.refresh_display_preferences(cx);
        self.refresh_unread_sessions(self.active_profile().to_owned(), cx);
    }

    pub(super) fn update_list_scope(&mut self) -> ListScope {
        let next_scope = ListScope {
            profile: self.active_profile().to_owned(),
            archived: self.archived_only,
            query: self.query.clone(),
        };
        if next_scope != self.profiles.scope {
            let previous = std::mem::replace(&mut self.profiles.scope, next_scope.clone());
            self.list_job = None;
            self.refreshing = false;
            if previous.query.is_empty() && (self.profiles.ready || !self.rows.is_empty()) {
                self.profiles.pages.insert(
                    (previous.profile, previous.archived),
                    CachedPage {
                        rows: std::mem::take(&mut self.rows),
                        next: self.next,
                        scroll: Some(self.sidebar_list.scroll_position()),
                        ready: self.profiles.ready,
                    },
                );
            }
            let page = if next_scope.query.is_empty() {
                self.profiles
                    .pages
                    .remove(&(next_scope.profile.clone(), next_scope.archived))
            } else {
                None
            }
            .unwrap_or_default();
            self.rows = page.rows;
            self.next = page.next;
            self.profiles.ready = page.ready;
            self.sidebar_list.change_scope(page.scroll);
        }
        next_scope
    }

    pub(super) fn insert_profile_session(&mut self, row: Summary) {
        let scope = &self.profiles.scope;
        let rows = if scope.profile == row.profile && !scope.archived && scope.query.is_empty() {
            self.sidebar_list.invalidate();
            &mut self.rows
        } else {
            &mut self
                .profiles
                .pages
                .entry((row.profile.clone(), false))
                .or_default()
                .rows
        };
        if !rows.iter().any(|existing| existing.id == row.id) {
            rows.insert(0, row);
        }
    }

    pub(super) fn patch_profile_rows(&mut self, profile: &str, id: &str, patch: &Value) {
        if self.profiles.scope.profile == profile {
            patch_rows(&mut self.rows, self.profiles.scope.archived, id, patch);
            self.sidebar_list.invalidate();
        }
        for ((owner, archived), page) in &mut self.profiles.pages {
            if owner == profile {
                patch_rows(&mut page.rows, *archived, id, patch);
            }
        }
    }

    pub(super) fn forget_pin_position(&mut self, profile: &str, id: &str, cx: &mut Context<Self>) {
        let key = self
            .rows
            .iter()
            .chain(
                self.profiles
                    .pages
                    .iter()
                    .filter(|((owner, _), _)| owner == profile)
                    .flat_map(|(_, page)| &page.rows),
            )
            .find(|row| row.id == id && row.profile == profile)
            .map_or(id, Summary::pin_order_key)
            .to_owned();
        let positions = &mut self.workspace_mut().pinned_order;
        let Some(order) = positions.get_mut(profile) else {
            return;
        };
        let old_length = order.len();
        order.retain(|saved| saved != &key);
        if order.len() != old_length {
            if order.is_empty() {
                positions.remove(profile);
            }
            self.persist(cx);
        }
    }
}

fn patch_rows(rows: &mut Vec<Summary>, archived: bool, id: &str, patch: &Value) {
    if patch["hidden"] == true
        || patch["archived"]
            .as_bool()
            .is_some_and(|value| value != archived)
    {
        rows.retain(|row| row.id != id);
    } else if let Some(row) = rows.iter_mut().find(|row| row.id == id) {
        if let Some(title) = patch["title"].as_str() {
            row.title = title.to_owned().into();
        }
        if let Some(pinned) = patch["pinned"].as_bool() {
            row.pinned = pinned;
        }
        if let Some(unread) = patch["unread"].as_bool() {
            row.unread = unread;
        }
    }
}

fn profile_entry(row: &Value) -> Option<Profile> {
    let name = string(row, "name").trim();
    if name.is_empty() {
        return None;
    }
    let label = string(row, "display_name").trim();
    let model = string(row, "model").trim();
    Some(Profile {
        name: name.to_owned(),
        label: if label.is_empty() { name } else { label }
            .to_owned()
            .into(),
        model: (!model.is_empty()).then(|| ModelChoice {
            id: model.to_owned(),
            provider: string(row, "provider").to_owned(),
        }),
        path: string(row, "path").to_owned().into(),
        is_default: row["is_default"] == true || name == "default",
        has_env: row["has_env"] == true,
        skill_count: row["skill_count"].as_u64(),
    })
}

fn update_workspace_profile(
    ws: &mut crate::settings::Workspace,
    old: &str,
    new: Option<&str>,
    serving: &str,
) {
    fn rekey<T>(map: &mut std::collections::BTreeMap<String, T>, old: &str, new: Option<&str>) {
        if let Some(value) = map.remove(old)
            && let Some(new) = new
        {
            map.insert(new.to_owned(), value);
        }
    }
    rekey(&mut ws.pinned_order, old, new);
    rekey(&mut ws.agent_seen, old, new);
    rekey(&mut ws.session_title_colors, old, new);
    rekey(&mut ws.command_receipts, old, new);
    rekey(&mut ws.transcript_timings, old, new);
    let prefix = format!("{old}\n");
    for key in ws
        .model_preferences
        .keys()
        .filter(|key| key.starts_with(&prefix))
        .cloned()
        .collect::<Vec<_>>()
    {
        let replacement = new.map(|name| format!("{name}{}", &key[old.len()..]));
        rekey(&mut ws.model_preferences, &key, replacement.as_deref());
    }
    let owns = |profile: &str| profile == old || (profile.is_empty() && old == serving);
    ws.bookmarks.retain_mut(|mark| {
        if !owns(&mark.profile) {
            return true;
        }
        let Some(new) = new else {
            return false;
        };
        mark.profile = new.to_owned();
        true
    });
    for tabs in [&mut ws.tabs, &mut ws.closed_tabs] {
        tabs.retain_mut(|tab| {
            if !owns(&tab.profile) {
                return true;
            }
            if let Some(new) = new {
                tab.profile = new.to_owned();
                return true;
            }
            // A group belongs to the gateway. Only its tab's sidebar scope changes.
            if tab.room_id().is_some() {
                tab.profile = "default".into();
                return true;
            }
            false
        });
    }
}

impl Desktop {
    pub(super) fn change_profile_identity(
        &mut self,
        old: &str,
        new: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.device.relay.forget_profile(old);
        self.device.capabilities.checked.remove(old);
        self.device.capabilities.versions.remove(old);
        self.device.capabilities.setup.invalidate(old);
        if let Some(g)=self.gateway.as_ref(){
            if let Some(disabled)=self.settings.desktop_relay_disabled.get_mut(g.device_key())
                && disabled.remove(old) && let Some(new)=new {
                disabled.insert(new.to_owned());
            }
            super::mcp_panel::local::retire(g,old,new);
        }
        let serving = self.profiles.serving.clone();
        let owns = |profile: &str| profile == old || (profile.is_empty() && old == serving);
        self.device.skills.invalidate(old);
        #[cfg(windows)]
        self.events.forget(old);
        let sessions: std::collections::HashSet<_> = self
            .sessions
            .iter()
            .filter(|(_, session)| owns(&session.profile))
            .map(|(id, _)| id.clone())
            .chain(
                self.workspace()
                    .into_iter()
                    .flat_map(|ws| ws.tabs.iter().chain(&ws.closed_tabs))
                    .filter(|tab| owns(&tab.profile) && tab.room_id().is_none())
                    .map(|tab| tab.session.clone().unwrap_or_else(|| tab.id.clone())),
            )
            .collect();
        if let Some(name) = new {
            for id in sessions {
                if let Some(session) = self.sessions.get_mut(&id).filter(|s| owns(&s.profile)) {
                    #[cfg(windows)]
                    self.device.end_screen_session(&session.runtime, &id);
                    session.profile = name.to_owned();
                    session.attached = false;
                    session.seq = 0;
                    self.history_reads.remove(&id);
                }
            }
        } else {
            // Switch before closing tabs, so closing the final tab cannot create
            // a fresh draft owned by the just-deleted profile.
            if self.active_profile() == old && self.active_room().is_none() {
                self.open_profile(
                    if serving == old { "default" } else { &serving },
                    window,
                    cx,
                );
            }
            for id in sessions {
                self.forget_deleted_session(old, &id, window, cx);
            }
        }
        update_workspace_profile(self.workspace_mut(), old, new, &serving);
        if serving == old {
            self.profiles.serving = new.unwrap_or("default").to_owned();
        }
        self.profiles.entries.retain(|p| p.name != old);
        self.profile_editor.pages.remove(old);
        if let Some(tab) = self.profiles.last_tabs.remove(old)
            && let Some(new) = new
        {
            self.profiles.last_tabs.insert(new.to_owned(), tab);
        }
        self.unread_sessions.forget_profile(old);
        self.model_controls.forget_profile(old);
        self.terminals.forget_profile(old);
        self.retire_agent_name(old, new);
        self.sync_tab_sidebar(window, cx);
        self.profiles.pages.retain(|(profile, _), _| profile != old);
        if Some(self.active_profile()) == new
            && let Some(key) = self.selected.clone()
        {
            self.attach(&key, true);
        }
        self.persist(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Workspace;

    #[test]
    fn rename_and_delete_follow_profile_ownership_including_closed_tabs() {
        let mut ws = Workspace::default();
        for profile in ["work", "other", ""] {
            let mut tab = ChatTab::draft();
            tab.profile = profile.to_owned();
            ws.tabs.push(tab.clone());
            ws.closed_tabs.push(tab);
        }
        ws.tabs.push(ChatTab::room("group", "Group", "work"));
        ws.pinned_order.insert("work".into(), vec!["s".into()]);
        ws.model_preferences
            .insert("work\nprovider\nmodel".into(), Default::default());
        ws.model_preferences
            .insert("worker\nprovider\nmodel".into(), Default::default());
        update_workspace_profile(&mut ws, "work", Some("new"), "default");
        assert_eq!(ws.tabs[0].profile, "new");
        assert_eq!(ws.closed_tabs[0].profile, "new");
        assert_eq!(ws.pinned_order["new"], ["s"]);
        assert!(ws.model_preferences.contains_key("new\nprovider\nmodel"));
        update_workspace_profile(&mut ws, "new", None, "default");
        assert_eq!(ws.tabs.len(), 3);
        assert_eq!(ws.closed_tabs.len(), 2);
        assert_eq!(ws.tabs[0].profile, "other");
        assert_eq!(ws.tabs[1].profile, "");
        assert_eq!(ws.tabs[2].room_id(), Some("group"));
        assert_eq!(ws.tabs[2].profile, "default");
        assert!(ws.pinned_order.is_empty());
        assert_eq!(ws.model_preferences.len(), 1);
        assert!(ws.model_preferences.contains_key("worker\nprovider\nmodel"));
    }
}
