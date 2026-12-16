#[path = "mcp_api.rs"]
mod api;
#[path = "mcp_deploy.rs"]
pub(super) mod deploy;
pub(super) use api::local;

use std::{collections::HashSet, time::Duration};

use super::settings_view::{panel_action, panel_link, panel_progress};
use gpui::{
    ClipboardItem, Context, Div, Entity, FontWeight, ScrollHandle, Task, Window, div, prelude::*,
    px,
};
use gpui_component::{Disableable, Sizable, button::Button, input::InputState, switch::Switch};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    Call, Desktop, rpc_error,
    settings_view::{SettingsPage, segments},
    view::text_field,
};
use crate::{
    i18n::{format_text, text as tr},
    style::MUTED,
    theme::ink,
};
use api::{Failure, Login, Op, Probe, Reply, Scope, Server, ToolFilter};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Action {
    Status,
    Reload,
}

#[derive(Deserialize)]
struct Status {
    name: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    needs_auth: bool,
    #[serde(default)]
    tools: usize,
}

impl Status {
    fn label(&self) -> String {
        if self.needs_auth {
            return tr("需要登录").into();
        }
        match self.status.as_str() {
            "connected" => format_text!("已连接 · {} 个工具", "Connected · {} tools", self.tools),
            "disabled" => tr("已禁用").into(),
            "connecting" => tr("连接中").into(),
            "failed" => tr("连接失败").into(),
            "lazy" => tr("按需连接").into(),
            "configured" => tr("已配置").into(),
            _ => tr("状态未知").into(),
        }
    }
}

type Field = Entity<InputState>;

struct Editor {
    original: Option<Value>,
    name: Field,
    http: bool,
    url: Field,
    command: Field,
    args: Field,
    env: Field,
    token: Field,
    oauth: bool,
}

impl Editor {
    fn new(
        name: &str,
        original: Option<Value>,
        window: &mut Window,
        cx: &mut Context<Desktop>,
    ) -> Self {
        let mut input = |value: &str, masked| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(masked)
                    .default_value(value.to_owned())
            })
        };
        let entry = original.as_ref().unwrap_or(&Value::Null);
        let args = if entry["args"].is_null() {
            String::new()
        } else {
            entry["args"].to_string()
        };
        Self {
            name: input(name, false),
            http: original.is_none() || entry["url"].is_string(),
            url: input(entry["url"].as_str().unwrap_or_default(), false),
            command: input(entry["command"].as_str().unwrap_or_default(), false),
            args: input(&args, false),
            env: input("", true),
            token: input("", true),
            oauth: entry["auth"] == "oauth",
            original,
        }
    }

    fn submission(&self, cx: &Context<Desktop>) -> Result<(Op, String, Value), &'static str> {
        let read = |field: &Field| field.read(cx).value().trim().to_owned();
        let name = if self.original.is_some() {
            self.name.read(cx).value().to_string()
        } else {
            read(&self.name)
        };
        let address = read(if self.http { &self.url } else { &self.command });
        let secret = read(if self.http { &self.token } else { &self.env });
        let body = api::entry(
            self.original.as_ref(),
            &name,
            self.http,
            &address,
            &read(&self.args),
            &secret,
            self.oauth,
        )?;
        Ok((
            if self.original.is_some() {
                Op::Edit
            } else {
                Op::Add
            },
            name,
            body,
        ))
    }
}

#[derive(Default)]
enum Page {
    #[default]
    List,
    Edit(Editor),
    Remove(String),
    Tools(String, Probe),
    Login(Login),
}

#[derive(Default)]
pub(super) struct Panel {
    scope: Option<Scope>,
    local: bool,
    relay_ready: Option<bool>,
    relay_version: String,
    native_tools: bool,
    expanded: bool,
    runtime_info: String,
    probe_id: Option<String>,
    entries: Option<Vec<Server>>,
    page: Page,
    missing: HashSet<Op>,
    job: Option<(Op, Task<()>)>,
    list_scroll: ScrollHandle,
    detail_scroll: ScrollHandle,
    request: u64,
    rpc: Option<Action>,
    servers: Option<Vec<Status>>,
    unavailable: bool,
    reload_unavailable: bool,
    confirm_reload: bool,
    changed: bool,
    notice: Option<String>,
}

impl Panel {
    pub(super) fn scroll(&self) -> &ScrollHandle {
        if matches!(self.page, Page::List) {
            &self.list_scroll
        } else {
            &self.detail_scroll
        }
    }

    fn show(&mut self, page: Page) {
        self.page = page;
        self.confirm_reload = false;
        self.notice = None;
        self.detail_scroll.set_offset(Default::default());
    }

    fn supports(&self, op: Op) -> bool {
        !(self.local && matches!(op, Op::Auth | Op::Poll)) && !self.missing.contains(&op)
    }

    fn busy(&self) -> bool {
        self.rpc.is_some() || self.job.is_some()
    }

    fn server(&self, name: &str) -> Option<&Server> {
        self.entries.as_ref()?.iter().find(|row| row.name == name)
    }
}

impl Desktop {
    pub(super) fn sync_mcp_scope(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let visible = self.settings_open && self.settings_view.page == SettingsPage::Mcp;
        let panel = &self.settings_view.mcp;
        let gateway = self
            .gateway
            .as_ref()
            .filter(|_| visible && self.out.is_some());
        if match (&panel.scope, gateway) {
            (Some(scope), Some(gateway)) => {
                panel.local == scope.local
                    && scope.profile == self.settings_profile()
                    && scope.gateway.uses_same_connection(gateway)
            }
            (None, None) => true,
            _ => false,
        } {
            return;
        }
        let scope = gateway.map(|gateway| Scope {
            local: panel.local,
            gateway: gateway.clone(),
            profile: self.settings_profile().to_owned(),
        });
        let request = panel.request.wrapping_add(1);
        self.settings_view.mcp = Panel {
            request,
            scope,
            local: panel.local,
            ..Default::default()
        };
        if visible && self.out.is_some() {
            self.refresh_mcp(window, cx);
        }
    }

    fn refresh_mcp(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let panel = &mut self.settings_view.mcp;
        panel.confirm_reload = false;
        panel.entries = None;
        panel.servers = None;
        if panel.local {
            panel.runtime_info = ["python", "uv", "node", "npx"]
                .into_iter()
                .map(|bin| {
                    format!(
                        "{} {bin}",
                        if which::which(bin).is_ok() {
                            "✓"
                        } else {
                            "–"
                        }
                    )
                })
                .collect::<Vec<_>>()
                .join("    ");
            let id = format!("lite-relay-{}", uuid::Uuid::new_v4());
            panel.relay_ready = None;
            panel.probe_id = Some(id.clone());
            if let (Some(out), Some(scope)) = (&self.out, &panel.scope) {
                let _=out.send(json!({"jsonrpc":"2.0","id":id,"method":"plugin.litecua_relay.status","params":{"profile":scope.profile}}).into());
            }
            cx.spawn(async move |view, cx| {
                cx.background_executor().timer(Duration::from_secs(5)).await;
                let _ = view.update(cx, |this, cx| {
                    let panel = &mut this.settings_view.mcp;
                    if panel.probe_id.as_deref() == Some(&id) && panel.relay_ready.is_none() {
                        panel.relay_ready = Some(false);
                        cx.notify();
                    }
                });
            })
            .detach();
        } else {
            self.mcp_request(Action::Status, cx);
        }
        self.mcp_rest(Op::List, String::new(), None, window, cx);
    }

    pub(super) fn relay_status(&mut self, frame: &Value, cx: &mut Context<Self>) {
        let panel = &mut self.settings_view.mcp;
        if panel.probe_id.as_deref() == frame["id"].as_str() {
            panel.relay_ready = Some(frame["result"]["protocol"] == 1);
            panel.native_tools = frame["result"]["windows"] == true;
            panel.relay_version = frame["result"]["version"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            panel.probe_id = None;
            cx.notify();
        }
    }

    fn mcp_request(&mut self, action: Action, cx: &mut Context<Self>) {
        let panel = &mut self.settings_view.mcp;
        let Some(Scope { profile, .. }) = panel.scope.as_ref() else {
            return;
        };
        if panel.rpc.is_some() || (action == Action::Status && panel.unavailable) {
            return;
        }
        let mut params = json!({"profile":profile});
        let method = match action {
            Action::Status => "mcp.servers.status",
            Action::Reload => {
                if !panel.confirm_reload {
                    panel.confirm_reload = true;
                    cx.notify();
                    return;
                }
                params["confirm"] = json!(true);
                if let Some(session) = self
                    .selected
                    .as_ref()
                    .and_then(|key| self.sessions.get(key))
                    && session.attached
                    && !session.runtime.is_empty()
                    && session.profile.as_str() == profile
                {
                    params["session_id"] = json!(session.runtime);
                }
                "reload.mcp"
            }
        };
        panel.confirm_reload = false;
        panel.request = panel.request.wrapping_add(1);
        panel.rpc = Some(action);
        let request = panel.request;
        if !self.call(method, params, Call::Mcp(request, action)) {
            self.mcp_lost(request);
        }
    }

    pub(super) fn mcp_lost(&mut self, request: u64) {
        let panel = &mut self.settings_view.mcp;
        if request == panel.request {
            panel.rpc = None;
            panel.notice = Some(tr("未收到网关响应，请刷新").into());
        }
    }

    pub(super) fn mcp_reply(
        &mut self,
        request: u64,
        action: Action,
        result: &Value,
        error: Option<&Value>,
        cx: &mut Context<Self>,
    ) {
        let panel = &mut self.settings_view.mcp;
        if request != panel.request {
            return;
        }
        panel.rpc = None;
        if let Some(error) = error {
            if error["code"].as_i64() == Some(-32601) {
                match action {
                    Action::Status => panel.unavailable = true,
                    Action::Reload => panel.reload_unavailable = true,
                }
                if action == Action::Reload || !panel.supports(Op::List) {
                    panel.notice = Some(tr("当前网关不支持此操作").into());
                }
            } else {
                panel.notice = Some(rpc_error(error));
            }
            return;
        }
        match action {
            Action::Status => match serde_json::from_value(result["servers"].clone()) {
                Ok(rows) => panel.servers = Some(rows),
                Err(_) => panel.notice = Some(tr("网关返回的 MCP 状态无法读取").into()),
            },
            Action::Reload => {
                let unavailable = result["unavailable"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ");
                panel.notice = Some(if !unavailable.is_empty() {
                    format_text!("未连接：{unavailable}", "Unavailable: {unavailable}")
                } else if result["session"] == "busy" {
                    tr("当前会话正在运行，可在结束后重新连接").into()
                } else if result["status"] == "reloaded" {
                    panel.changed = false;
                    tr("MCP 连接已刷新").into()
                } else {
                    tr("请查看服务连接状态").into()
                });
                self.mcp_request(Action::Status, cx);
            }
        }
    }

    fn mcp_rest(
        &mut self,
        op: Op,
        key: String,
        body: Option<Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = &mut self.settings_view.mcp;
        let Some(scope) = panel.scope.clone() else {
            return;
        };
        if panel.job.is_some() || !panel.supports(op) {
            return;
        }
        if op != Op::List {
            panel.notice = None;
            panel.confirm_reload = false;
        }
        let original = match &panel.page {
            Page::Edit(editor) if op == Op::Edit => editor.original.clone(),
            _ => None,
        };
        let runtime = self.runtime.clone();
        let job = cx.spawn_in(window, async move |view, cx| {
            if op == Op::Poll {
                cx.background_executor().timer(Duration::from_secs(2)).await;
            }
            let target = key.clone();
            let result = runtime
                .spawn(async move { scope.run(op, &target, body, original).await })
                .await
                .unwrap_or(Err(Failure::Failed));
            let _ = view.update_in(cx, |this, window, cx| {
                this.mcp_result(op, key, result, window, cx);
                cx.notify();
            });
        });
        panel.job = Some((op, job));
        if !matches!(op, Op::List | Op::Poll) {
            cx.notify();
        }
    }

    fn mcp_result(
        &mut self,
        op: Op,
        key: String,
        result: Result<Reply, Failure>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = &mut self.settings_view.mcp;
        panel.job = None;
        match result {
            Ok(Reply::List(entries)) => panel.entries = Some(entries),
            Ok(Reply::Entry(entry)) => {
                panel.show(Page::Edit(Editor::new(&key, Some(entry), window, cx)));
            }
            Ok(Reply::Probe(probe)) => panel.show(Page::Tools(key, probe)),
            Ok(Reply::Filter(filter)) => {
                panel.changed = true;
                if let Some(row) = panel.entries.iter_mut().flatten().find(|s| s.name == key) {
                    row.tools = filter;
                }
                panel.notice = Some(
                    if panel.local {
                        tr("已保存")
                    } else {
                        tr("已保存，重新连接后生效")
                    }
                    .into(),
                );
            }
            Ok(Reply::Login(login)) => {
                let id = login.id.clone();
                panel.show(Page::Login(login));
                self.mcp_rest(Op::Poll, id, None, window, cx);
            }
            Ok(Reply::Pending(url)) => {
                if let Page::Login(login) = &mut panel.page {
                    login.url = url;
                    self.mcp_rest(Op::Poll, key, None, window, cx);
                }
            }
            Ok(Reply::Done) => {
                panel.changed = true;
                if let Page::Login(login) = &mut panel.page {
                    login.settled();
                }
                panel.show(Page::List);
                panel.notice = Some(
                    match op {
                        Op::Import => tr("已导入，请核对命令与地址后启用"),
                        _ if panel.local => tr("已保存"),
                        Op::Auth | Op::Poll => tr("登录成功"),
                        Op::Remove => tr("MCP 服务已移除，重新连接后生效"),
                        _ => tr("已保存，重新连接后生效"),
                    }
                    .into(),
                );
                panel.list_scroll.set_offset(Default::default());
                self.refresh_mcp(window, cx);
            }
            Err(error) => {
                if error == Failure::Missing {
                    panel.missing.insert(op);
                    if op == Op::List && !panel.unavailable {
                        return;
                    }
                }
                if op == Op::Poll
                    || error == Failure::Changed
                    || (error == Failure::Missing && matches!(op, Op::Add | Op::Edit | Op::Remove))
                {
                    panel.show(Page::List);
                }
                panel.scroll().set_offset(Default::default());
                panel.notice = Some(
                    match error {
                        Failure::Invalid => tr("请检查 MCP JSON 格式和服务名称"),
                        Failure::Missing => tr("当前网关不支持此操作"),
                        Failure::Changed => tr("服务配置已更改，请刷新后重新编辑"),
                        Failure::Failed => tr("操作失败，请检查配置或网关连接后重试"),
                        Failure::Denied => tr("登录未获授权"),
                    }
                    .into(),
                );
            }
        }
    }

    pub(super) fn mcp_preferences(&self, cx: &mut Context<Self>) -> Div {
        let panel = &self.settings_view.mcp;
        let mut body = div().flex().flex_col().gap_2().text_size(px(12.));
        let Some(scope) = &panel.scope else {
            return body.child(tr("网关未连接"));
        };
        let busy = panel.busy();
        let locked =
            busy || panel.confirm_reload || !matches!(panel.page, Page::List | Page::Tools(..));
        if matches!(panel.page, Page::List) {
            body = body.child(div().flex().child(segments(
                "mcp-location",
                [(false, tr("网关端")), (true, tr("这台电脑"))],
                panel.local,
                |this, local, window, cx| {
                    if !this.settings_view.mcp.busy() {
                        this.settings_view.mcp.local = local;
                        this.sync_mcp_scope(window, cx);
                        cx.notify();
                    }
                },
                cx,
            )));
            if panel.local {
                use deploy::setup::State;
                let setup = self.device.capabilities.setup.state(&scope.profile);
                let automatic = !self.settings.desktop_relay_disabled.get(scope.gateway.device_key())
                    .is_some_and(|m| m.contains(&scope.profile));
                let state = match panel.relay_ready {
                    _ if setup==Some(State::Checking) => tr("正在配置桌面 MCP…"),
                    _ if automatic && setup==Some(State::Review) => tr("请在网关插件管理中检查桌面 MCP 的安装或更新权限。"),
                    _ if setup==Some(State::Disabled) => tr("网关已禁用此档案的桌面 MCP。"),
                    _ if automatic && setup==Some(State::Reload) => tr("插件已安装，等待网关重新加载。"),
                    _ if automatic && setup==Some(State::Unsupported) => tr("当前网关不支持自动管理桌面 MCP。"),
                    _ if automatic && setup==Some(State::Failed) => tr("暂时无法配置桌面 MCP，稍后自动重试。"),
                    None => tr("正在检测桌面 MCP…"),
                    Some(false) => tr("此档案的桌面 MCP 插件不可用。仍可测试本机服务。"),
                    Some(true) if self.device_mode() == crate::settings::DeviceMode::Off => {
                        tr("已连接桌面 MCP。请在「电脑使用」中允许访问这台电脑。")
                    }
                    Some(true) => tr("桌面 MCP 已连接"),
                };
                let mut status = div().flex().items_center().gap_2().child(state);
                if setup!=Some(State::Checking) && (scope.gateway.is_local() || scope.gateway.ssh_target().is_some()) {
                    if panel.relay_ready == Some(true) {
                        let version = &panel.relay_version;
                        status = status.child(format!("v{version}"));
                        if deploy::outdated(version) {
                            status = status.child(
                                panel_link("relay-update", cx)
                                    .label(tr("更新插件"))
                                    .disabled(busy)
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        this.install_desktop_plugin("update", w, cx)
                                    })),
                            );
                        }
                        status = status.child(
                            panel_link("relay-remove", cx)
                                .label(tr("卸载插件"))
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, w, cx| {
                                    this.install_desktop_plugin("remove", w, cx)
                                })),
                        );
                    } else if panel.relay_ready == Some(false) {
                        status = status.child(
                            panel_action("relay-install", cx)
                                .label(tr("安装插件"))
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, w, cx| {
                                    this.install_desktop_plugin("install", w, cx)
                                })),
                        );
                    }
                }
                if self.device_mode()!=crate::settings::DeviceMode::Off && self.device.capabilities.enabled {
                    let profile=scope.profile.clone();
                    let key=scope.gateway.device_key().to_string();
                    body=body.child(div().flex().items_center().gap_2()
                        .child(Switch::new("auto-desktop-relay").small().checked(automatic).disabled(busy)
                            .on_click(cx.listener(move|this, enabled:&bool,_,cx|{
                                let set=this.settings.desktop_relay_disabled.entry(key.clone()).or_default();
                                if *enabled {set.remove(&profile);} else {set.insert(profile.clone());}
                                this.device.capabilities.setup.invalidate(&profile);
                                this.persist(cx);
                                this.ensure_desktop_relay(&profile,cx);
                                cx.notify();
                            })))
                        .child(tr("为此档案自动安装和更新桌面 MCP 插件")));
                }
                body = body.child(status);
                if scope.profile == self.active_profile()
                    && self.device_mode() != crate::settings::DeviceMode::Off
                {
                    let pc = std::env::var("COMPUTERNAME")
                        .or_else(|_| std::env::var("HOSTNAME"))
                        .unwrap_or_default();
                    let mode = if self.device.capabilities.native
                        && setup != Some(State::Disabled)
                        && panel.relay_ready == Some(true)
                        && panel.native_tools
                    {
                        "LiteCUA MCP"
                    } else {
                        "computer_use"
                    };
                    body = body.child(format!("{}  ·  {pc}  ·  {mode}", tr("当前设备")));
                    if !self.device.capabilities.peers.is_empty() {
                        body = body.child(format!(
                            "{}  ·  {}",
                            tr("其他在线设备"),
                            self.device.capabilities.peers.join(" · ")
                        ));
                    }
                }
            }
        }
        let mut header = div()
            .flex()
            .items_center()
            .gap_2()
            .child(self.settings_profile_tabs(&scope.profile, locked, cx));
        if matches!(panel.page, Page::List) {
            if panel.local && panel.entries.is_some() {
                header = header.child(
                    panel_link("mcp-import", cx)
                        .label(tr("从剪贴板导入"))
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, w, cx| {
                            let value = cx
                                .read_from_clipboard()
                                .and_then(|v| v.text())
                                .filter(|s| s.len() < 1024 * 1024)
                                .and_then(|s| serde_json::from_str::<Value>(&s).ok());
                            if let Some(v) = value {
                                this.mcp_rest(Op::Import, String::new(), Some(v), w, cx);
                            } else {
                                this.settings_view.mcp.notice =
                                    Some(tr("请检查 MCP JSON 格式和服务名称").into());
                                cx.notify();
                            }
                        })),
                );
            }
            if panel.entries.is_some() && panel.supports(Op::Add) {
                header = header.child(
                    panel_action("mcp-add", cx)
                        .label(tr("添加 MCP 服务"))
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.settings_view
                                .mcp
                                .show(Page::Edit(Editor::new("", None, window, cx)));
                            cx.notify();
                        })),
                );
            }
            if !panel.unavailable || panel.supports(Op::List) {
                header = header.child(
                    panel_link("mcp-refresh", cx)
                        .label(tr("刷新"))
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.settings_view.mcp.notice = None;
                            this.refresh_mcp(window, cx);
                            cx.notify();
                        })),
                );
            }
        } else {
            let login = matches!(panel.page, Page::Login(_));
            header = header.child(
                panel_link("mcp-back", cx)
                    .label(if matches!(panel.page, Page::Tools(..)) {
                        tr("返回")
                    } else {
                        tr("取消")
                    })
                    .disabled(busy && !login)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let panel = &mut this.settings_view.mcp;
                        panel.job = None;
                        panel.show(Page::List);
                        cx.notify();
                    })),
            );
        }
        let progress = match (panel.rpc, &panel.job) {
            (Some(Action::Status), _) => Some(tr("正在读取连接状态…")),
            (Some(Action::Reload), _) => Some(tr("正在重新连接…")),
            (None, Some((Op::Test, _))) => Some(tr("正在测试")),
            (None, Some((Op::Poll, _)) | None) => None,
            _ => Some(tr("正在处理…")),
        };
        body = body.child(header.min_h(px(30.)).children(progress.map(panel_progress)));
        if !matches!(panel.page, Page::Edit(_)) {
            body = body.children(panel.notice.clone());
        }
        match &panel.page {
            Page::List => panel.list(body, self, cx),
            Page::Edit(editor) => body.child(panel.form(editor, cx)),
            Page::Remove(name) => body
                .child(format_text!(
                    "移除 MCP 服务“{name}”？",
                    "Remove MCP server “{name}”?"
                ))
                .child(
                    div()
                        .flex()
                        .child(panel.button(0, Op::Remove, name, tr("确认移除"), cx)),
                ),
            Page::Tools(name, probe) => panel.tools(body, name, probe, cx),
            Page::Login(login) => {
                body = body.child(format_text!(
                    "等待登录 · {}",
                    "Waiting for sign-in · {}",
                    login.name
                ));
                if let Some(url) = &login.url {
                    let link = url.to_string();
                    let copy = link.clone();
                    body = body.child(url.origin().ascii_serialization()).child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                panel_action("mcp-open", cx)
                                    .label(tr("在浏览器中登录"))
                                    .on_click(move |_, _, cx| cx.open_url(&link)),
                            )
                            .child(panel_link("mcp-copy", cx).label(tr("复制链接")).on_click(
                                move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))
                                },
                            )),
                    );
                }
                body
            }
        }
    }
}

impl Panel {
    fn button(
        &self,
        index: usize,
        op: Op,
        name: &str,
        label: &'static str,
        cx: &mut Context<Desktop>,
    ) -> Button {
        let name = name.to_owned();
        let id = match op {
            Op::Read => "mcp-edit",
            Op::Remove => "mcp-remove",
            Op::Auth => "mcp-auth",
            _ => "mcp-test",
        };
        panel_link((id, index), cx)
            .label(label)
            .disabled(self.busy())
            .on_click(cx.listener(move |this, _, window, cx| {
                this.mcp_rest(op, name.clone(), None, window, cx);
            }))
    }

    fn list(&self, mut body: Div, desktop: &Desktop, cx: &mut Context<Desktop>) -> Div {
        let busy = self.busy();
        if self.local && cfg!(windows) {
            static CATALOG: std::sync::LazyLock<Vec<String>> = std::sync::LazyLock::new(|| {
                let data: Value = serde_json::from_str(include_str!(
                    "../experiments/litecua-mcp-relay/litecua_relay/tools.json"
                ))
                .expect("LiteCUA tools");
                data["tools"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|t| format!("litecua_{}", t["name"].as_str().unwrap()))
                    .collect()
            });
            let mode = if desktop.device_mode() == crate::settings::DeviceMode::Off {
                tr("未允许访问")
            } else if self.relay_ready.is_none() {
                tr("检测中")
            } else if self.relay_ready == Some(true)
                && self.native_tools
                && desktop.device.capabilities.enabled
            {
                "MCP"
            } else {
                "computer_use"
            };
            let detail = format!("{}  ·  {mode}", tr("内置"));
            let toggle = if self.expanded {
                tr("收起工具")
            } else {
                tr("查看工具")
            };
            let count = CATALOG.len();
            body = body.child(
                row("LiteCUA", &detail)
                    .child(
                        panel_link("built-in-tools", cx)
                            .label(format!("{toggle} ({count})"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let panel = &mut this.settings_view.mcp;
                                panel.expanded = !panel.expanded;
                                cx.notify();
                            })),
                    )
                    .child(
                        panel_link("built-in-settings", cx)
                            .label(tr("电脑使用"))
                            .on_click(cx.listener(|this, _, w, cx| {
                                this.open_settings(SettingsPage::ComputerUse, w, cx);
                            })),
                    ),
            );
            if self.expanded {
                body = body.child(div().flex().flex_wrap().gap_2().py_1().children(
                    CATALOG.iter().map(|name| {
                        div()
                            .px_2()
                            .py_1()
                            .rounded(px(4.))
                            .bg(ink(MUTED).alpha(0.08))
                            .child(name.clone())
                    }),
                ));
            }
        }
        if self.local {
            body = body.child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .text_color(ink(MUTED))
                    .child(tr("自定义服务"))
                    .child(self.runtime_info.clone()),
            );
        }
        let statuses = self.servers.as_deref().unwrap_or_default();
        if let Some(entries) = &self.entries {
            for (index, server) in entries.iter().enumerate() {
                let name = &server.name;
                let status = statuses.iter().find(|s| s.name == *name);
                let mut detail = if !server.enabled {
                    tr("已禁用").to_owned()
                } else {
                    status
                        .map(Status::label)
                        .unwrap_or_else(|| tr("已配置").into())
                };
                if let Some(plugin) = &server.plugin {
                    detail.push_str(&format_text!(" · 来自插件 {plugin}", " · Plugin {plugin}"));
                }
                let mut row = row(name, &detail);
                if server.supports_oauth()
                    && self.supports(Op::Auth)
                    && self.supports(Op::Poll)
                    && (status.is_some_and(|s| s.needs_auth)
                        || server.auth.as_deref() == Some("oauth"))
                {
                    row = row.child(self.button(index, Op::Auth, name, tr("登录"), cx));
                }
                if server.addressable() && self.supports(Op::Test) {
                    row = row.child(self.button(index, Op::Test, name, tr("测试与工具"), cx));
                }
                if server.editable() && self.supports(Op::Read) && self.supports(Op::Edit) {
                    row = row.child(self.button(index, Op::Read, name, tr("编辑"), cx));
                }
                if server.editable() && server.addressable() && self.supports(Op::Remove) {
                    let name = name.clone();
                    row = row.child(
                        panel_link(("mcp-delete", index), cx)
                            .label(tr("移除"))
                            .disabled(busy)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.settings_view.mcp.show(Page::Remove(name.clone()));
                                cx.notify();
                            })),
                    );
                }
                if server.addressable() && self.supports(Op::Enabled) {
                    let name = name.clone();
                    row = row.child(
                        Switch::new(("mcp-enabled", index))
                            .small()
                            .accessibility_label(name.clone())
                            .checked(server.enabled)
                            .disabled(busy)
                            .on_click(cx.listener(move |this, enabled: &bool, window, cx| {
                                this.mcp_rest(
                                    Op::Enabled,
                                    name.clone(),
                                    Some(json!({"enabled":enabled})),
                                    window,
                                    cx,
                                );
                            })),
                    );
                }
                body = body.child(row);
            }
        } else {
            for status in statuses {
                body = body.child(row(&status.name, &status.label()));
            }
        }
        if self.local
            && let Some(scope) = &self.scope
        {
            let caps = &desktop.device.capabilities;
            if let Some(ms) = caps.transit
                && scope.profile == desktop.active_profile()
            {
                body = body.child(format_text!(
                    "最近一次传输与调度约 {ms} ms",
                    "Last transfer and scheduling ≈ {ms} ms"
                ));
            }
            for (_, info) in caps
                .recent
                .iter()
                .filter(|(p, _)| p == &scope.profile)
                .take(5)
            {
                body = body.child(div().text_color(ink(MUTED)).child(info.clone()));
            }
        }
        let empty = self
            .entries
            .as_ref()
            .map(Vec::is_empty)
            .or_else(|| self.servers.as_ref().map(Vec::is_empty));
        if !self.local && empty == Some(true) {
            body = body.child(tr("当前配置档案没有 MCP 服务"));
        }
        if !self.local && !self.reload_unavailable && (empty == Some(false) || self.changed) {
            body = body.child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        panel_action("mcp-reconnect", cx)
                            .label(if self.confirm_reload {
                                tr("确认重连此配置档案的 MCP 服务")
                            } else {
                                tr("重新连接全部")
                            })
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings_view.mcp.notice = None;
                                this.mcp_request(Action::Reload, cx);
                                cx.notify();
                            })),
                    )
                    .when(self.confirm_reload, |row| {
                        row.child(panel_link("mcp-cancel", cx).label(tr("取消")).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.settings_view.mcp.confirm_reload = false;
                                cx.notify();
                            }),
                        ))
                    }),
            );
        }
        body
    }

    fn tools(&self, mut body: Div, name: &str, probe: &Probe, cx: &mut Context<Desktop>) -> Div {
        let Some(server) = self.server(name) else {
            return body;
        };
        body = body.child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child(name.to_owned()),
        );
        if !probe.ok {
            body = body.child(tr("连接失败"));
            if let Some(error) = &probe.error {
                body = body.child(div().text_color(ink(MUTED)).child(error.clone()));
            }
            if server.supports_oauth() && self.supports(Op::Auth) && self.supports(Op::Poll) {
                body =
                    body.child(
                        div()
                            .flex()
                            .child(self.button(0, Op::Auth, name, tr("登录"), cx)),
                    );
            }
            return body;
        }
        body = body.child(format_text!(
            "测试成功 · {} 个工具",
            "Test passed · {} tools",
            probe.tools.len()
        ));
        let filter = ToolFilter::read(&server.tools);
        let mut protected = false;
        for (index, tool) in probe.tools.iter().enumerate() {
            let mut item = row(&tool.name, tool.description.as_deref().unwrap_or_default());
            if self.supports(Op::Tools) {
                if let Some(filter) = &filter {
                    let (checked, editable) = filter.state(&tool.name);
                    protected |= !editable;
                    let name = name.to_owned();
                    let tool = tool.name.clone();
                    item = item.child(
                        Switch::new(("mcp-tool", index))
                            .small()
                            .checked(checked)
                            .accessibility_label(tool.clone())
                            .disabled(self.busy() || !editable)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(server) = this.settings_view.mcp.server(&name)
                                    && let Some(filter) = ToolFilter::read(&server.tools)
                                    && filter.state(&tool).1
                                {
                                    this.mcp_rest(
                                        Op::Tools,
                                        name.clone(),
                                        Some(filter.toggle(&tool)),
                                        window,
                                        cx,
                                    );
                                }
                            })),
                    );
                } else {
                    protected = true;
                }
            }
            body = body.child(item);
        }
        if protected {
            body = body.child(tr(
                "工具筛选规则包含通配符或格式不受支持，请在网关配置中修改",
            ));
        }
        body
    }

    fn form(&self, editor: &Editor, cx: &mut Context<Desktop>) -> Div {
        let busy = self.busy();
        let new = editor.original.is_none();
        let mut form = div().flex().flex_col().gap_3().max_w(px(650.)).child(field(
            tr("MCP 服务名称"),
            &editor.name,
            busy || !new,
        ));
        if new {
            form = form.child(div().flex().child(segments(
                "mcp-transport",
                [(true, tr("HTTP 服务")), (false, tr("本地命令"))],
                editor.http,
                |this, http, _, cx| {
                    let panel = &mut this.settings_view.mcp;
                    if !panel.busy()
                        && let Page::Edit(editor) = &mut panel.page
                    {
                        editor.http = http;
                        panel.notice = None;
                        cx.notify();
                    }
                },
                cx,
            )));
        }
        form = form.children(self.notice.clone());
        if editor.http {
            form = form.child(field(tr("服务地址"), &editor.url, busy));
            if editor
                .original
                .as_ref()
                .is_some_and(|v| !v["headers"].is_null() || v["auth"] == "oauth")
            {
                form = form.child(
                    div()
                        .text_color(ink(MUTED))
                        .child(tr("更改地址前，请确认新服务可以使用现有凭据。")),
                );
            }
            if self.supports(Op::Auth)
                && self.supports(Op::Poll)
                && editor
                    .original
                    .as_ref()
                    .is_none_or(|v| v["headers"].is_null() || v["auth"] == "oauth")
            {
                form = form.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(tr("使用 OAuth 登录"))
                        .child(
                            Switch::new("mcp-oauth")
                                .small()
                                .checked(editor.oauth)
                                .disabled(busy)
                                .on_click(cx.listener(|this, enabled: &bool, _, cx| {
                                    if let Page::Edit(editor) = &mut this.settings_view.mcp.page {
                                        editor.oauth = *enabled;
                                        cx.notify();
                                    }
                                })),
                        ),
                );
            }
            if new && !editor.oauth {
                form = form.child(field(tr("Bearer 令牌（可选）"), &editor.token, busy));
            }
        } else {
            form = form
                .child(field(tr("启动命令"), &editor.command, busy))
                .child(field(tr("参数（JSON 字符串数组）"), &editor.args, busy))
                .child(field(
                    tr("环境变量（JSON 对象，留空保留原值）"),
                    &editor.env,
                    busy,
                ))
                .when_some(
                    editor
                        .original
                        .as_ref()
                        .and_then(|v| v["env"].as_object())
                        .filter(|env| !env.is_empty()),
                    |form, env| {
                        let keys = env.keys().cloned().collect::<Vec<_>>().join(", ");
                        form.child(div().text_color(ink(MUTED)).child(format_text!(
                            "填写后将替换现有环境变量（{keys}）",
                            "A new object replaces all existing variables ({keys})."
                        )))
                    },
                )
                .child(
                    div()
                        .text_color(ink(MUTED))
                        .child(tr("命令将在网关上运行，请只添加可信的服务。")),
                );
        }
        form.child(
            div().flex().child(
                panel_action("mcp-save", cx)
                    .disabled(busy)
                    .label(tr("保存"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        let panel = &mut this.settings_view.mcp;
                        let Page::Edit(editor) = &panel.page else {
                            return;
                        };
                        let message = match editor.submission(cx) {
                            Ok((Op::Add, name, _)) if panel.server(&name).is_some() => {
                                tr("MCP 服务名称已存在")
                            }
                            Ok((op, name, body)) => {
                                return this.mcp_rest(op, name, Some(body), window, cx);
                            }
                            Err(message) => message,
                        };
                        panel.notice = Some(message.into());
                        panel.detail_scroll.set_offset(Default::default());
                        cx.notify();
                    })),
            ),
        )
    }
}

fn field(label: &'static str, input: &Field, disabled: bool) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(label)
        .child(text_field(input).disabled(disabled))
}

fn row(name: &str, detail: &str) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .py_1()
        .min_h(px(40.))
        .border_b_1()
        .border_color(ink(MUTED).alpha(0.15))
        .child(
            div()
                .flex_1()
                .min_w(px(110.))
                .flex()
                .flex_col()
                .gap_1()
                .child(div().truncate().child(name.to_owned()))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(ink(MUTED))
                        .child(detail.to_owned()),
                ),
        )
}
