use crate::i18n::{format_text, text as tr};

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use anyhow::{Context as _, Result, bail};
use gpui::{AppContext, Context, Entity, Focusable, SharedString, Subscription, Window};
use gpui_component::input::{InputEvent, InputState, TextareaState};
use reqwest::Method;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{encode_path, gateway::Gateway};

use super::Desktop;

#[derive(Clone, Deserialize, PartialEq, Eq)]
struct SoulDocument {
    content: String,
    exists: bool,
}

pub(super) struct SoulBuffer {
    pub field: Entity<TextareaState>,
    original: SoulDocument,
    _changes: Subscription,
}

impl SoulBuffer {
    pub fn changed(&self, cx: &Context<Desktop>) -> bool {
        self.field.read(cx).value().as_ref() != self.original.content
    }

    pub fn exists(&self) -> bool {
        self.original.exists
    }
}

#[derive(Default)]
pub(super) struct SoulPage {
    pub buffer: Option<SoulBuffer>,
    pub loading: bool,
    pub saving: bool,
    pub saved: bool,
    pub conflict: bool,
    pub error: Option<SharedString>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum ProfileAction {
    Create,
    Rename,
    Delete,
    Import,
    Export,
    Download,
}

pub(super) struct ProfileForm {
    pub action: ProfileAction,
    pub target: String,
    pub archive: Option<Entity<InputState>>,
    pub name: Entity<InputState>,
    pub source: Option<String>,
    pub busy: bool,
    pub error: Option<SharedString>,
    _changes: Subscription,
}

#[derive(Default)]
pub(super) struct ProfileEditor {
    pub open: bool,
    pub memory_file: Option<&'static str>,
    pub memory_text: Option<Result<String, String>>,
    pub memory_query: Option<Entity<InputState>>,
    memory_job: Option<gpui::Task<()>>,
    pub roster_failed: bool,
    pub selected: String,
    pub pages: HashMap<String, SoulPage>,
    pub search: Option<Entity<InputState>>,
    pub form: Option<ProfileForm>,
    pub unavailable: HashSet<ProfileAction>,
    pub notice: Option<SharedString>,
    pub exported: Option<String>,
    search_changes: Option<Subscription>,
    identity: Arc<()>,
}

impl Desktop {
    pub(super) fn open_profile_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.out.is_none() || self.profile_editor.open {
            return;
        }
        self.close_cron(window, cx);
        if !self.close_files(window, cx) {
            return;
        }
        self.close_review(window, cx);
        self.close_palette(window, cx);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(tr("搜索配置档案")));
        self.profile_editor.search_changes =
            Some(cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }));
        self.profile_editor.search = Some(search);
        self.profile_editor.open = true;
        self.profile_editor.selected = self.active_profile().to_owned();
        self.workspace_focus.focus(window, cx);
        self.sync_profile_editor(window, cx);
        if self
            .profile_editor
            .pages
            .get(&self.profile_editor.selected)
            .and_then(|page| page.buffer.as_ref())
            .is_some_and(|buffer| !buffer.changed(cx))
        {
            self.load_profile_soul(true, window, cx);
        }
        self.load_profiles(window, cx);
        cx.notify();
    }

    pub(super) fn escape_profile_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(form) = &self.profile_editor.form {
            if !form.busy {
                self.profile_editor.form = None;
                self.sync_profile_editor(window, cx);
                self.workspace_focus.focus(window, cx);
                cx.notify();
            }
        } else {
            self.close_profile_editor(window, cx);
        }
    }

    pub(super) fn close_profile_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .profile_editor
            .form
            .as_ref()
            .is_some_and(|form| form.busy)
        {
            return;
        }
        self.profile_editor.memory_file = None;
        self.profile_editor.memory_job = None;
        self.profile_editor.memory_text = None;
        self.profile_editor.memory_query = None;
        self.profile_editor.open = false;
        self.profile_editor.notice = None;
        self.profile_editor.exported = None;
        self.profile_editor.form = None;
        self.profile_editor.search = None;
        self.profile_editor.search_changes = None;
        self.workspace_focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn sync_profile_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.profile_editor.open
            || self.profile_editor.form.is_some()
            || self.profiles.entries.is_empty()
        {
            return;
        }
        if !self
            .profiles
            .entries
            .iter()
            .any(|profile| profile.name == self.profile_editor.selected)
        {
            self.select_profile_editor(self.profiles.entries[0].name.clone(), window, cx);
            return;
        }
        self.load_profile_soul(false, window, cx);
    }

    pub(super) fn select_profile_editor(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .profile_editor
            .form
            .as_ref()
            .is_some_and(|form| form.busy)
        {
            return;
        }
        self.profile_editor.form = None;
        self.profile_editor.notice = None;
        self.profile_editor.exported = None;
        self.profile_editor.selected = name;
        if let Some(file) = self.profile_editor.memory_file {
            self.select_profile_document(Some(file), window, cx);
        }
        self.load_profile_soul(false, window, cx);
        cx.notify();
    }

    pub(super) fn select_profile_document(
        &mut self,
        file: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.profile_editor.memory_job = None;
        self.profile_editor.memory_file = file;
        self.profile_editor.memory_text = None;
        self.profile_editor.memory_query = None;
        cx.notify();
        let Some(file) = file else { return };
        let name = self.profile_editor.selected.clone();
        let query = cx.new(|cx| InputState::new(window, cx).placeholder(tr("查找记忆内容")));
        cx.subscribe(&query, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify()
            }
        })
        .detach();
        self.profile_editor.memory_query = Some(query);
        let Some(profile) = self
            .profiles
            .entries
            .iter()
            .find(|p| p.name == name && !p.path.is_empty())
        else {
            self.profile_editor.memory_text = Some(Err(tr("网关未提供该档案的目录").into()));
            return;
        };
        let Some(gateway) = self.gateway.clone() else {
            self.profile_editor.memory_text = Some(Err(tr("网关未连接").into()));
            return;
        };
        let path = format!(
            "{}/memories/{file}",
            profile.path.trim_end_matches(['/', char::from(92)])
        );
        let request = self.runtime.spawn(async move {
            let wire = gateway
                .api(
                    Method::GET,
                    "api/fs/read-text",
                    &[("profile", name), ("path", path)],
                    None,
                )
                .await?;
            if wire["truncated"] == true {
                bail!(tr("记忆文件超过网关的预览上限"))
            }
            Ok::<_, anyhow::Error>(
                wire["text"]
                    .as_str()
                    .context(tr("网关未返回记忆原文"))?
                    .to_owned(),
            )
        });
        self.profile_editor.memory_job = Some(cx.spawn(async move |view, cx| {
            let result = request
                .await
                .context(tr("读取任务中断"))
                .and_then(|r| r)
                .map_err(|e| e.to_string());
            let _ = view.update(cx, |this, cx| {
                this.profile_editor.memory_text = Some(result);
                cx.notify();
            });
        }));
    }

    pub(super) fn load_profile_soul(
        &mut self,
        reload: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = self.profile_editor.selected.clone();
        let Some(gateway) = self
            .gateway
            .clone()
            .filter(|_| self.out.is_some() && !name.is_empty())
        else {
            return;
        };
        let page = self.profile_editor.pages.entry(name.clone()).or_default();
        if page.loading || page.saving || page.buffer.is_some() && !reload {
            return;
        }
        page.loading = true;
        page.error = None;
        page.saved = false;
        let identity = self.profile_editor.identity.clone();
        let request_name = name.clone();
        let request = self
            .runtime
            .spawn(async move { get_soul(&gateway, &request_name).await });
        cx.spawn_in(window, async move |view, cx| {
            let result = request
                .await
                .context(tr("读取 SOUL.md 失败"))
                .and_then(|result| result);
            let _ = view.update_in(cx, |this, window, cx| {
                if !Arc::ptr_eq(&this.profile_editor.identity, &identity) {
                    return;
                }
                match result {
                    Ok(document) => this.install_soul(name, document, window, cx),
                    Err(error) => {
                        let page = this.profile_editor.pages.entry(name).or_default();
                        page.loading = false;
                        page.error = Some(error.to_string().into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn install_soul(
        &mut self,
        name: String,
        document: SoulDocument,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let field = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(10)
                .placeholder(tr("写下这个配置档案的人格与行为指令"))
                .default_value(document.content.clone())
        });
        let owner = name.clone();
        let changes = cx.subscribe(&field, move |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                if let Some(page) = this.profile_editor.pages.get_mut(&owner) {
                    page.saved = false;
                }
                cx.notify();
            }
        });
        self.profile_editor.pages.insert(
            name,
            SoulPage {
                buffer: Some(SoulBuffer {
                    field,
                    original: document,
                    _changes: changes,
                }),
                ..SoulPage::default()
            },
        );
    }

    pub(super) fn save_profile_soul(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.profile_editor.open
            || self.profile_editor.memory_file.is_some()
            || self.profile_editor.form.is_some()
        {
            return;
        }
        let name = self.profile_editor.selected.clone();
        let Some(gateway) = self.gateway.clone().filter(|_| self.out.is_some()) else {
            return;
        };
        let Some(page) = self
            .profile_editor
            .pages
            .get_mut(&name)
            .filter(|page| !page.loading && !page.saving && !page.conflict)
        else {
            return;
        };
        let Some(buffer) = page.buffer.as_ref().filter(|buffer| buffer.changed(cx)) else {
            return;
        };
        let new_content = buffer.field.read(cx).value().to_string();
        let original = buffer.original.clone();
        page.saving = true;
        page.saved = false;
        page.error = None;
        let identity = self.profile_editor.identity.clone();
        let request_name = name.clone();
        let request = self.runtime.spawn(async move {
            let remote = get_soul(&gateway, &request_name).await?;
            if remote.exists && remote.content == new_content {
                return Ok::<_, anyhow::Error>(Some(new_content));
            }
            if remote != original {
                return Ok::<_, anyhow::Error>(None);
            }
            let (path, query) = soul_endpoint(&request_name);
            let result = gateway
                .api(
                    Method::PUT,
                    &path,
                    &query,
                    Some(json!({"content": new_content})),
                )
                .await?;
            if result["ok"] != true {
                bail!(tr("网关未确认保存 SOUL.md"));
            }
            Ok(Some(new_content))
        });
        cx.spawn_in(window, async move |view, cx| {
            let result = request
                .await
                .context(tr("保存 SOUL.md 失败"))
                .and_then(|result| result);
            let _ = view.update_in(cx, |this, _, cx| {
                if !Arc::ptr_eq(&this.profile_editor.identity, &identity) {
                    return;
                }
                let Some(page) = this.profile_editor.pages.get_mut(&name) else {
                    return;
                };
                page.saving = false;
                match result {
                    Ok(Some(content)) => {
                        if let Some(buffer) = page.buffer.as_mut() {
                            buffer.original = SoulDocument {
                                content,
                                exists: true,
                            };
                        }
                        page.saved = true;
                    }
                    Ok(None) => {
                        page.conflict = true;
                        page.error = Some(tr("远端 SOUL.md 已更新，当前编辑内容尚未保存。").into());
                    }
                    Err(error) => page.error = Some(error.to_string().into()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
fn valid_profile_name(name: &str) -> bool {
    let letters_or_digits = |ch: u8| ch.is_ascii_lowercase() || ch.is_ascii_digit();
    name.len() <= 64
        && name.bytes().next().is_some_and(letters_or_digits)
        && name
            .bytes()
            .all(|ch| letters_or_digits(ch) || matches!(ch, b'-' | b'_'))
}

fn soul_endpoint(name: &str) -> (String, [(&'static str, String); 1]) {
    (
        format!("api/profiles/{}/soul", encode_path(name)),
        [("profile", name.to_owned())],
    )
}

async fn get_soul(gateway: &Gateway, name: &str) -> Result<SoulDocument> {
    let (path, query) = soul_endpoint(name);
    let wire = gateway.api(Method::GET, &path, &query, None).await?;
    serde_json::from_value(wire).context(tr("网关返回了无法读取的 SOUL.md"))
}

struct ProfileRequest {
    method: Method,
    path: String,
    query: Vec<(&'static str, String)>,
    body: Option<Value>,
}

impl ProfileAction {
    fn request(
        self,
        target: &str,
        name: &str,
        source: Option<&str>,
        archive: &str,
    ) -> Result<ProfileRequest> {
        use ProfileAction::*;
        let mut query = Vec::new();
        let named = matches!(self, Rename | Delete | Export | Download);
        if named {
            anyhow::ensure!(valid_profile_name(target), tr("无效的配置档案名称"));
            // LocalTickets mints the registry grant against this selector.
            query.push(("profile", target.to_owned()));
        }
        let path = format!("api/profiles/{}", encode_path(target));
        let (method, path, body) = match self {
            Create => (
                Method::POST,
                "api/profiles".into(),
                Some(json!({
                    "name":name,"clone_from":source,"clone_channels":false,
                    "mirror_credentials":false,"share_auth":false
                })),
            ),
            Rename => (Method::PATCH, path, Some(json!({"new_name":name}))),
            Delete => {
                anyhow::ensure!(
                    target != "default" && name == target,
                    tr("请输入要删除的配置档案名称")
                );
                (Method::DELETE, path, None)
            }
            Import => {
                anyhow::ensure!(!archive.is_empty(), tr("请输入网关上的压缩包路径"));
                (
                    Method::POST,
                    "api/profiles/import".into(),
                    Some(json!({
                        "archive":archive, "name":(!name.is_empty()).then_some(name)
                    })),
                )
            }
            Export => (
                Method::POST,
                format!("{path}/export"),
                Some(json!({"output":""})),
            ),
            Download => (
                Method::POST,
                format!("{path}/export/download"),
                Some(json!({})),
            ),
        };
        Ok(ProfileRequest {
            method,
            path,
            query,
            body,
        })
    }
}

enum ProfileResult {
    Selected(String),
    Deleted(Option<String>),
    Exported(String),
    Downloaded,
}

fn confirmed(action: ProfileAction, target: &str, wire: &Value) -> Result<ProfileResult> {
    let message = tr("网关未确认配置档案操作");
    anyhow::ensure!(wire["ok"] == true, message);
    match action {
        ProfileAction::Delete => Ok(ProfileResult::Deleted(
            (wire["settlement_pending"] == true || wire["identity_settled"] == false)
                .then(|| crate::session::string(wire, "retry_command").to_owned()),
        )),
        ProfileAction::Export => {
            let path = crate::session::string(wire, "archive");
            anyhow::ensure!(!path.is_empty(), message);
            Ok(ProfileResult::Exported(path.to_owned()))
        }
        ProfileAction::Download => bail!(message),
        _ => {
            let name = crate::session::string(wire, "name");
            let display_only = action == ProfileAction::Rename && target == "default";
            anyhow::ensure!(
                valid_profile_name(name)
                    && (name == "default") == display_only
                    && (display_only || action != ProfileAction::Rename || name != target),
                message
            );
            Ok(ProfileResult::Selected(name.to_owned()))
        }
    }
}

impl Desktop {
    pub(super) fn profile_action_available(&self, action: ProfileAction) -> bool {
        use ProfileAction::*;
        let Some(gateway) = &self.gateway else {
            return false;
        };
        let target = &self.profile_editor.selected;
        if self.profile_editor.unavailable.contains(&action) {
            return false;
        }
        match action {
            // Native HTTP tickets have no grant for the collection import route.
            Import => !gateway.is_local(),
            Create => true,
            _ => self.profiles.entries.iter().any(|p| {
                &p.name == target
                    && match action {
                        Delete if p.is_default => false,
                        Rename | Delete => {
                            target == "default"
                                || !gateway.is_local()
                                || *target != self.profiles.serving
                        }
                        _ => true,
                    }
            }),
        }
    }

    pub(super) fn start_profile_action(
        &mut self,
        action: ProfileAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use ProfileAction::*;
        if self.profile_editor.form.is_some()
            || self.out.is_none()
            || !self.profile_action_available(action)
        {
            return;
        }
        let target = self.profile_editor.selected.clone();
        self.profile_editor.notice = None;
        self.profile_editor.exported = None;
        if matches!(action, Rename | Delete) {
            if let Some(page) = self.profile_editor.pages.get(&target)
                && (page.loading
                    || page.saving
                    || page.buffer.as_ref().is_some_and(|b| b.changed(cx)))
            {
                self.profile_editor.notice =
                    Some(tr("请等 SOUL.md 加载完成并保存修改后再试。").into());
                cx.notify();
                return;
            }
        }
        let initial = match action {
            Rename if target == "default" => self.profile_label(&target).to_string(),
            Rename => target.clone(),
            _ => String::new(),
        };
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(if action == Delete {
                    tr("档案名称")
                } else {
                    tr("例如 research")
                })
                .default_value(initial)
        });
        let archive = (action == Import).then(|| {
            cx.new(|cx| InputState::new(window, cx).placeholder(tr("网关上的 .tar.gz 文件路径")))
        });
        let immediate = matches!(action, Export | Download);
        if !immediate {
            archive
                .as_ref()
                .unwrap_or(&name)
                .focus_handle(cx)
                .focus(window, cx);
        }
        let changes = cx.subscribe(&name, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                if let Some(form) = &mut this.profile_editor.form {
                    form.error = None;
                }
                cx.notify();
            }
        });
        self.profile_editor.form = Some(ProfileForm {
            action,
            target,
            name,
            archive,
            source: None,
            busy: false,
            error: None,
            _changes: changes,
        });
        if immediate {
            self.submit_profile_action(window, cx);
        }
        cx.notify();
    }

    fn profile_request(&self, form: &ProfileForm, cx: &Context<Self>) -> Result<ProfileRequest> {
        use ProfileAction::*;
        let action = form.action;
        let target = form.target.as_str();
        let name = form.name.read(cx).value().trim().to_owned();
        let archive = form
            .archive
            .as_ref()
            .map(|f| f.read(cx).value().trim().to_owned())
            .unwrap_or_default();
        let display_only = action == Rename && target == "default";
        if matches!(action, Rename | Create | Import) && !(action == Import && name.is_empty()) {
            if display_only {
                anyhow::ensure!(!name.is_empty(), tr("请输入显示名称"));
            } else {
                anyhow::ensure!(
                    valid_profile_name(&name),
                    tr("请用小写字母或数字开头，最多 64 个字符，可包含短横线和下划线。")
                );
                anyhow::ensure!(
                    name != "default"
                        && !self
                            .profiles
                            .entries
                            .iter()
                            .any(|profile| profile.name == name),
                    tr("这个档案名称已存在。")
                );
            }
        }
        if matches!(action, Rename | Delete) && !display_only {
            anyhow::ensure!(
                !self.pending.values().any(
                    |call| matches!(call, super::Call::Create { profile, .. } if profile == target)
                ) && !self.agents.panel.busy
                    && !self.agent_opening(target)
                    && !self
                        .sessions
                        .values()
                        .any(|s| self.timing_profile(s) == target
                            && (s.running || s.loading || s.submitting || s.upload.is_some())),
                tr("配置档案正在使用中，请稍后重试")
            );
        }
        action.request(target, &name, form.source.as_deref(), &archive)
    }

    pub(super) fn submit_profile_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(gateway) = self.gateway.clone().filter(|_| self.out.is_some()) else {
            return;
        };
        let Some(form) = self.profile_editor.form.as_ref().filter(|f| !f.busy) else {
            return;
        };
        let action = form.action;
        let target = form.target.clone();
        if !self.profile_action_available(action) || target != self.profile_editor.selected {
            return;
        }
        let request = self.profile_request(form, cx);
        let form = self.profile_editor.form.as_mut().unwrap();
        let request = match request {
            Ok(request) => request,
            Err(error) => {
                form.error = Some(error.to_string().into());
                cx.notify();
                return;
            }
        };
        let destination = (action == ProfileAction::Download).then(|| {
            let directory = dirs::download_dir()
                .or_else(dirs::document_dir)
                .unwrap_or_default();
            cx.prompt_for_new_path(&directory, Some(&format!("{target}.tar.gz")))
        });
        form.busy = true;
        form.error = None;
        let identity = self.profile_editor.identity.clone();
        let runtime = self.runtime.clone();
        cx.spawn_in(window, async move |view, cx| {
            let owner = target.clone();
            let result = async {
                let path = if let Some(destination) = destination {
                    let Some(path) = destination.await.context(tr("保存对话框已关闭"))??
                    else {
                        return Ok(None);
                    };
                    Some(path)
                } else {
                    None
                };
                runtime
                    .spawn(request.execute(gateway, action, owner, path))
                    .await?
                    .map(Some)
            }
            .await;
            let _ = view.update_in(cx, |this, window, cx| {
                if !Arc::ptr_eq(&this.profile_editor.identity, &identity) {
                    return;
                }
                this.finish_profile_action(action, &target, result, window, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn finish_profile_action(
        &mut self,
        action: ProfileAction,
        target: &str,
        result: Result<Option<ProfileResult>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let result = match result {
            Err(error) if crate::gateway::missing_rest_method(&error) => {
                self.profile_editor.unavailable.insert(action);
                self.profile_editor.notice = Some(tr("当前网关不支持此操作").into());
                None
            }
            Err(error) => {
                if let Some(form) = &mut self.profile_editor.form {
                    form.busy = false;
                    form.error = Some(error.to_string().into());
                }
                return;
            }
            Ok(result) => result,
        };
        self.profile_editor.form = None;
        self.workspace_focus.focus(window, cx);
        match result {
            Some(ProfileResult::Exported(path)) => self.profile_editor.exported = Some(path),
            Some(ProfileResult::Downloaded) => {
                self.profile_editor.notice = Some(tr("配置档案已下载").into());
            }
            Some(ProfileResult::Selected(name)) => {
                self.device.skills.invalidate(&name);
                self.device.capabilities.checked.remove(&name);
                if action == ProfileAction::Rename && name != target {
                    self.change_profile_identity(target, Some(&name), window, cx);
                }
                if name != target {
                    self.profile_editor.pages.remove(&name);
                }
                if let Some(search) = &self.profile_editor.search {
                    search.update(cx, |field, cx| field.set_value("", window, cx));
                }
                self.select_profile_document(None, window, cx);
                self.select_profile_editor(name, window, cx);
                self.refresh_profile_rosters(window, cx);
            }
            Some(ProfileResult::Deleted(retry)) => {
                self.change_profile_identity(target, None, window, cx);
                self.select_profile_document(None, window, cx);
                self.select_profile_editor(self.profiles.serving.clone(), window, cx);
                if let Some(command) = retry {
                    let message = format_text!(
                        "配置档案已删除，身份清理尚未完成。请在网关上重试。{command}",
                        "Profile deleted. Identity cleanup is pending. Retry on the gateway. {command}"
                    );
                    self.profile_editor.notice = Some(message.into());
                }
                self.refresh_profile_rosters(window, cx);
            }
            None => self.sync_profile_editor(window, cx),
        }
    }
}

impl ProfileRequest {
    async fn execute(
        self,
        gateway: Gateway,
        action: ProfileAction,
        target: String,
        destination: Option<std::path::PathBuf>,
    ) -> Result<ProfileResult> {
        let response = gateway
            .api_request_builder(self.method, &self.path, &self.query, self.body)
            .await?
            .timeout(std::time::Duration::from_secs(300))
            .send()
            .await
            .map_err(|error| error.without_url())?;
        if let Some(path) = destination
            && response.status().is_success()
        {
            // Never replace an existing file with a login page or an error envelope.
            let mime = response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.split(';').next());
            anyhow::ensure!(
                matches!(
                    mime,
                    Some("application/gzip" | "application/x-gzip" | "application/octet-stream")
                ),
                tr("网关未返回配置档案压缩包")
            );
            Gateway::save_download(response, path, |_, _| {}).await?;
            return Ok(ProfileResult::Downloaded);
        }
        let wire = Gateway::api_response(response).await.map_err(|error| {
            if action == ProfileAction::Import
                && crate::gateway::is_not_found(&error)
                && !crate::gateway::missing_rest_method(&error)
            {
                error.context(tr("请检查网关上的压缩包路径，并使用未被占用的档案名称。"))
            } else {
                error
            }
        })?;
        confirmed(action, &target, &wire)
    }
}

#[cfg(test)]
mod tests {
    use super::{ProfileAction::*, ProfileResult, confirmed};
    use reqwest::Method;
    use serde_json::json;

    #[test]
    fn registry_requests_target_the_old_name_even_for_collection_names() {
        let patch = Rename.request("import", "work", None, "").unwrap();
        assert_eq!(patch.method, Method::PATCH);
        assert_eq!(patch.path, "api/profiles/import");
        assert_eq!(patch.query, [("profile", "import".to_owned())]);
        assert_eq!(patch.body.unwrap(), json!({"new_name":"work"}));
        let delete = Delete.request("work", "work", None, "").unwrap();
        assert_eq!(delete.method, Method::DELETE);
        assert_eq!(delete.query, [("profile", "work".to_owned())]);
        assert!(delete.body.is_none());
        assert!(Delete.request("default", "default", None, "").is_err());
        assert!(Delete.request("work", "other", None, "").is_err());
        assert!(Rename.request("../invalid", "name", None, "").is_err());
    }

    #[test]
    fn archives_use_named_exports_and_an_unscoped_import() {
        let export = Export.request("alpha", "", None, "").unwrap();
        assert_eq!(export.path, "api/profiles/alpha/export");
        assert_eq!(export.query, [("profile", "alpha".to_owned())]);
        assert_eq!(
            Download.request("alpha", "", None, "").unwrap().path,
            "api/profiles/alpha/export/download"
        );
        let import = Import
            .request("alpha", "", None, "/archive.tar.gz")
            .unwrap();
        assert_eq!(import.path, "api/profiles/import");
        assert!(import.query.is_empty());
        assert_eq!(
            import.body.unwrap(),
            json!({"archive":"/archive.tar.gz","name":null})
        );
        assert!(Import.request("alpha", "beta", None, "").is_err());
        assert_eq!(
            Import
                .request("alpha", "beta", None, "a.tgz")
                .unwrap()
                .body
                .unwrap()["name"],
            "beta"
        );
    }

    #[test]
    fn response_must_confirm_the_change_and_preserve_default_identity() {
        let default = json!({"ok":true,"name":"default","display_name":"My assistant"});
        assert!(
            matches!(confirmed(Rename, "default", &default), Ok(ProfileResult::Selected(id)) if id == "default")
        );
        assert!(confirmed(Rename, "work", &default).is_err());
        assert!(confirmed(Import, "", &json!({"ok":true})).is_err());
        assert!(confirmed(Delete, "work", &json!({"ok":false})).is_err());
        let pending = json!({"ok":true,"settlement_pending":true,"retry_command":"retry"});
        assert!(
            matches!(confirmed(Delete, "work", &pending), Ok(ProfileResult::Deleted(Some(cmd))) if cmd == "retry")
        );
    }
}
