use super::Desktop;
use super::view::{SURFACE, control, primary};
use crate::settings::DeviceMode;
use crate::theme::{ink, rgb};
use crate::{device_exec, device_host::Host, gateway::Outgoing, i18n::text as tr};
use gpui::{Context, Window, div, prelude::*, px};
use gpui_component::WindowExt;
use serde_json::{Value, json};
use std::{cell::Cell, rc::Rc};
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

#[cfg(windows)]
#[path = "work_panel.rs"]
mod work_panel;
#[cfg(windows)]
#[path = "event_channels.rs"]
pub(super) mod event_channels;

#[path = "mcp_relay.rs"]
mod relay;

type Sender = mpsc::UnboundedSender<Outgoing>;

#[cfg_attr(not(windows), allow(dead_code))]
#[path = "screen_command.rs"]
mod screen_command;
#[cfg(not(windows))]
#[path = "unix_work.rs"]
mod unix_work;
#[cfg(windows)]
#[path = "screen_queue.rs"]
mod screen_queue;
struct Grant {
    session: String,
    expiry: Instant,
}
struct Running {
    session: String,
    cancel: Option<oneshot::Sender<()>>,
    #[cfg(windows)]
    screen: bool,
    #[cfg(windows)]
    input: bool,
}

#[derive(Default)]
pub(super) struct DeviceAccess {
    pub supported: bool,
    pub(super) relay: relay::Relay,
    #[cfg(not(windows))]
    pub(super) install_status: Option<&'static str>,
    #[cfg(not(windows))]
    unix: unix_work::UnixWork,
    pub(super) epoch: Uuid,
    pub(super) skills: super::work_skill::Sync,
    #[cfg(windows)]
    work: Option<work_panel::Workspace>,
    #[cfg(windows)]
    main_controls: HashMap<String, crate::device_workspace::MainControl>,
    pub(super) host: Option<Arc<Host>>,
    pub(super) capabilities:super::mcp_panel::deploy::Capabilities,
    prompt: bool,
    grants: HashMap<String, Grant>,
    running: HashMap<String, Running>,
    #[cfg(windows)]
    indicator: Option<crate::device_indicator::Indicator>,
    #[cfg(windows)]
    panel: Option<crate::device_panel::ControlPanel>,
    #[cfg(windows)]
    restoring: Option<String>,
    #[cfg(windows)]
    control: screen_queue::Control,
    #[cfg(windows)]
    stopped: std::collections::HashSet<String>,
}

fn answer(out: &Sender, id: Value, result: Value) {
    let _ = out.send(json!({"jsonrpc":"2.0","id":id,"result":result}).into());
}
fn refuse(out: &Sender, id: Value, code: i32, message: &str) {
    let _ =
        out.send(json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}}).into());
}
fn field<'a>(p: &'a Value, key: &str) -> &'a str {
    p[key].as_str().unwrap_or("")
}

fn device_dialog(
    window: &mut Window,
    cx: &mut Context<Desktop>,
    title: &'static str,
    detail: String,
    labels: Vec<&'static str>,
    accent: usize,
    cancel: usize,
    enter: usize,
) -> oneshot::Receiver<usize> {
    let (send, receive) = oneshot::channel();
    let response = Rc::new(Cell::new(Some(send)));
    window.open_dialog(cx, move |dialog, window, _| {
        let close = response.clone();
        let confirm = response.clone();
        let buttons = labels.iter().enumerate().map(|(index, &label)| {
            let response = response.clone();
            let button = if index == accent {
                primary("device-dialog-primary", label, true)
            } else {
                control(("device-dialog-option", index), label)
            };
            button.on_click(move |_, window, cx| {
                if let Some(send) = response.take() {
                    let _ = send.send(index);
                }
                window.close_dialog(cx);
            })
        });
        dialog
            .title(title)
            .w((window.viewport_size().width - px(32.)).min(px(470.)))
            .bg(rgb(SURFACE))
            .text_color(ink(0x28374d))
            .overlay_closable(false)
            .child(
                div()
                    .id("device-dialog-detail")
                    .max_h(window.viewport_size().height * 0.40)
                    .overflow_y_scroll()
                    .text_sm()
                    .child(detail.clone()),
            )
            .footer(div().flex().justify_end().gap_2().children(buttons))
            .on_ok(move |_, _, _| {
                if let Some(send) = confirm.take() {
                    let _ = send.send(enter);
                }
                true
            })
            .on_close(move |_, _, _| {
                if let Some(send) = close.take() {
                    let _ = send.send(cancel);
                }
            })
    });
    receive
}

#[cfg(windows)]
impl DeviceAccess {
    pub(super) fn end_screen_session(&mut self, runtime: &str, stored: &str) {
        self.grants.retain(|_, grant| grant.session != runtime && grant.session != stored);
        self.finish_screen_turn(runtime, stored);
    }

    pub(super) fn finish_screen_turn(&mut self, runtime: &str, stored: &str) {
        for sid in [runtime, stored].into_iter().filter(|sid| !sid.is_empty()) {
            self.relay.end(sid);
            self.stopped.remove(sid);
            self.release_control(sid);
        }
    }

    pub(super) fn stop_screen_turn(&mut self, runtime: &str, stored: &str) {
        for sid in [runtime, stored].into_iter().filter(|sid| !sid.is_empty()) {
            self.stopped.insert(sid.to_owned());
            self.relay.end(sid);
            self.release_control(sid);
        }
    }

    fn release_control(&mut self, sid: &str) {
        self.control.cancel(sid);
        self.main_controls.remove(sid);
        if !self.control.owns(sid) { return; }
        self.control.owner = None;
        self.relay.release_screen(sid);
        for call in self.running.values_mut().filter(|call| call.screen && call.session == sid) {
            if let Some(cancel) = call.cancel.take() { let _ = cancel.send(()); }
        }
        if let Some(work) = self.work.as_mut().filter(|w| w.owner == sid) {
            work.finish_turn();
        }
        self.hide_if_idle();
    }

    fn close_workspace(&mut self) {
        if let Some(label) = self.work.take().and_then(work_panel::Workspace::close) {
            self.restoring = Some(label);
        }
        if self.restoring.is_none() {
            self.panel = None;
        }
    }

    fn hide_if_idle(&mut self) {
        // Another chat's main-screen turn must not keep this worker alive.
        if self.work.as_ref().is_some_and(|w| w.unused()
            && !self.running.values().any(|call| call.screen && call.session == w.owner))
        {
            self.close_workspace();
        }
        if self.control.owner.is_none() && !self.running.values().any(|call| call.screen) {
            self.indicator = None;
            if self.work.is_none() {
                self.close_workspace();
            }
        }
    }
}

impl Desktop {
    #[cfg(windows)]
    fn show_control_signal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.device.indicator.is_some() { return; }
        let (exit, stop) = oneshot::channel();
        let skip = self.device.work.as_ref().and_then(|w| w.work_origin());
        let shared = self.device.work.is_none() && !self.settings.independent_device_pointer;
        let signal = crate::device_indicator::Indicator::show(shared, skip, exit);
        let id = signal.id;
        self.device.indicator = Some(signal);
        cx.spawn_in(window, async move |view, cx| {
            if stop.await.is_err() { return; }
            let _ = view.update_in(cx, |this, window, cx| {
                if this.device.indicator.as_ref().is_none_or(|i| i.id != id) { return; }
                this.device.indicator = None;
                this.device.stop_waiting();
                if this.device.work.is_some() {
                    this.work_command("stop", window, cx);
                } else if let Some(owner) = this.device.control.owner.clone() {
                    let key = this.sessions.iter()
                        .find(|(key, s)| **key == owner || s.runtime == owner)
                        .map(|(k, _)| k.clone());
                    this.device.stop_screen_turn(&owner, "");
                    if let Some(key) = key { this.stop_session(key); }
                }
                cx.notify();
            });
        }).detach();
    }

    #[cfg(windows)]
    fn open_control_panel(&mut self, window: &Window) {
        let prefs = self.settings.control_panel;
        if prefs.enabled && self.device.panel.is_none()
            && let Some(mut panel) = crate::device_panel::ControlPanel::open(window, prefs.alpha(), self.work_prefs().mode != crate::settings::ScreenMode::Main) {
            for _ in self.device.running.values().filter(|call| call.input) {
                panel.begin_call();
            }
            self.device.panel = Some(panel);
        }
    }

    #[cfg(windows)]
    pub(super) fn enable_control_panel(&mut self, enabled: bool, window: &Window) {
        self.settings.control_panel.enabled = enabled;
        if !enabled {
            self.device.panel = None;
        } else if self.device.indicator.is_some() && self.device.work.as_ref().is_none_or(|w| w.on_main()) {
            self.open_control_panel(window);
        }
    }

    #[cfg(windows)]
    pub(super) fn set_control_transparency(&mut self, value: u8) {
        self.settings.control_panel.set_transparency(value);
        if let Some(panel) = &self.device.panel {
            panel.set_alpha(self.settings.control_panel.alpha());
        }
    }

    pub(super) fn control_panel_open(&self) -> bool {
        #[cfg(windows)]
        { self.device.panel.is_some() }
        #[cfg(not(windows))]
        { false }
    }

    pub(super) fn device_dependency_note(&self) -> Option<&'static str> {
        if !self.device_enabled() {
            return None;
        }
        let host = self.device.host.as_ref()?;
        if host.shell.is_none() {
            return Some(tr(
                "需要 Bash 才能执行本机操作。Windows 请安装 Git for Windows。",
            ));
        }
        host.engine
            .is_none()
            .then(|| tr("文件和终端已就绪。当前设备无法使用屏幕控制。"))
    }

    pub(super) fn work_prefs(&self) -> crate::settings::WorkPreferences {
        self.gateway.as_ref()
            .and_then(|g| self.settings.work_screens.get(g.device_key()).copied()).unwrap_or_default()
    }


    pub(super) fn device_mode(&self) -> DeviceMode {
        self.gateway
            .as_ref()
            .and_then(|g| self.settings.device_modes.get(g.device_key()).copied())
            .unwrap_or(DeviceMode::Off)
    }

    fn device_enabled(&self) -> bool {
        self.device_mode() != DeviceMode::Off
    }

    pub(super) fn offer_device_access(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(gateway) = self.gateway.as_ref() else {
            return;
        };
        if !self.device.supported
            || gateway.is_local()
            || self
                .settings
                .device_modes
                .contains_key(gateway.device_key())
        {
            return;
        }
        let endpoint = gateway.url.to_string();
        let epoch = self.device.epoch;
        let detail = format!(
            "{}\n\n{}",
            endpoint,
            tr("允许电脑使用后，Lite 会为网关档案自动配置桌面 MCP 插件。选择「总是允许」后，网关可访问本机文件、运行命令和控制屏幕。")
        );
        let prompt = device_dialog(
            window,
            cx,
            tr("允许此网关访问这台电脑？"),
            detail,
            vec![tr("总是允许"), tr("每次询问"), tr("关闭")],
            0,
            2,
            0,
        );
        cx.spawn_in(window, async move |view, cx| {
            let mode = match prompt.await {
                Ok(0) => DeviceMode::Always,
                Ok(1) => DeviceMode::Ask,
                _ => DeviceMode::Off,
            };
            let _ = view.update_in(cx, |this, _, cx| {
                if this.device.epoch == epoch
                    && this.out.as_ref().is_some_and(|out| !out.is_closed())
                {
                    this.set_device_mode(mode, cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn set_device_mode(&mut self, mode: DeviceMode, cx: &mut Context<Self>) {
        let Some(gateway) = &self.gateway else { return };
        if !self.device.supported {
            return;
        }
        self.settings
            .device_modes
            .insert(gateway.device_key().to_owned(), mode);
        if self.settings.device_id.is_empty() {
            self.settings.device_id = Uuid::new_v4().to_string();
        }
        self.persist(cx);
        #[cfg(windows)]
        if mode == DeviceMode::Off {
            self.events.revoke_all();
        }
        self.device_connected(true);
        cx.notify();
    }

    pub(super) fn device_connected(&mut self, supported: bool) {
        // Dropping the cancellation senders stops active process trees, even on reconnect to the same URL.
        #[cfg(windows)]
        {
            self.device.stop_waiting();
            self.device.close_workspace();
        }
        self.device = DeviceAccess {
            #[cfg(windows)]
            panel: self.device.panel.take(),
            #[cfg(windows)]
            restoring: self.device.restoring.take(),
            #[cfg(not(windows))]
            unix: std::mem::take(&mut self.device.unix),
            supported,
            epoch: Uuid::new_v4(),
            ..Default::default()
        };
        if !supported || self.gateway.is_none() {
            return;
        }
        if self.settings.device_id.is_empty() {
            return;
        }
        let id = &self.settings.device_id;
        let mut descriptor = json!({"device_id":id,"mode":"off"});
        if self.device_enabled() {
            let independent = self.settings.independent_device_pointer || self.work_prefs().mode != crate::settings::ScreenMode::Main;
            if let Some(host) = Host::detect(independent) {
                descriptor = host.declaration(
                    id,
                    if self.device_mode() == DeviceMode::Always {
                        "always"
                    } else {
                        "ask"
                    },
                );
                self.device.host = Some(Arc::new(host));
            }
        }
        if let Some(out) = &self.out {
            let mut params=json!({"server_requests":true,"device":descriptor});
            if self.device_enabled(){params["client"]=json!({"name":self.device.relay.identity.name,"kind":"desktop"});}
            let _ = out.send(json!({"jsonrpc":"2.0","id":format!("lite-device-{}",self.device.epoch),
                "method":"client.capabilities","params":params}).into());
        }
    }

    #[cfg(windows)]
    fn screen_session<'a>(&'a self, sid: &'a str) -> &'a str {
        self.sessions.get(sid).map(|s| s.runtime.as_str()).filter(|s| !s.is_empty()).unwrap_or(sid)
    }

    pub(super) fn device_request(
        &mut self,
        frame: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(out) = self.out.clone() else { return };
        let id = frame["id"].clone();
        if id.is_null() {
            return;
        }
        let p = &frame["params"];
        let session = field(p, "session_id");
        if !self.device_enabled() || !self.device.supported || self.device.host.is_none() {
            refuse(&out, id, 4403, "Device access is off.");
            return;
        }
        if session.is_empty() || field(p, "device_id") != self.settings.device_id {
            refuse(&out, id, 4404, "Different device or missing session.");
            return;
        }
        self.device.grants.retain(|_, g| g.expiry > Instant::now());
        match field(frame, "method") {
            "device.authorize" => self.authorize_device(out, id, p, window, cx),
            "device.release" => {
                let key = field(p, "grant");
                let owned = self
                    .device
                    .grants
                    .get(key)
                    .is_some_and(|g| g.session == session);
                if owned {
                    self.device.grants.remove(key);
                    #[cfg(windows)]
                    self.device.control.cancel_grant(key);
                }
                answer(&out, id, json!({"released":owned}));
            }
            "device.cancel" => {
                #[cfg(windows)]
                let runtime = self.screen_session(session).to_owned();
                #[cfg(windows)]
                let session = runtime.as_str();
                let cancel = self
                    .device
                    .running
                    .get_mut(field(p, "exec_id"))
                    .filter(|r| r.session == session)
                    .and_then(|r| r.cancel.take());
                let stopped = cancel.is_some_and(|c| c.send(()).is_ok());
                #[cfg(windows)]
                let stopped = self.device.control.cancel_exec(session, field(p, "exec_id")) || stopped;
                #[cfg(windows)]
                if stopped && self.device.running.get(field(p, "exec_id")).is_some_and(|r| r.screen) {
                    self.device.release_control(session);
                }
                answer(&out, id, json!({"cancelled":stopped}));
            }
            "device.exec" => self.execute_device(out, id, p, window, cx),
            _ => refuse(&out, id, -32601, "Unsupported device request."),
        }
    }

    fn authorize_device(
        &mut self,
        out: Sender,
        id: Value,
        p: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tool = field(p, "tool");
        if self.device.prompt
            || !matches!(
                tool,
                "terminal" | "read_file" | "write_file" | "patch" | "search_files" | "computer_use"
            )
        {
            answer(
                &out,
                id,
                json!({"denied":true,"reason":"busy or unsupported action"}),
            );
            return;
        }
        let session = field(p, "session_id").to_owned();
        if self.device_mode() == DeviceMode::Always {
            self.grant_device(&out, id, session, true);
            return;
        }
        let host = self.gateway.as_ref().map(|g| g.url.as_str()).unwrap_or("");
        let details = format!(
            "{host}\n{session}\n\n{tool}\n{}\n{}",
            field(p, "summary"),
            field(p, "detail")
        );
        let choice = device_dialog(
            window,
            cx,
            tr("允许远程 Hermes 在本机执行这次操作？"),
            details,
            vec![tr("拒绝"), tr("允许这次操作")],
            1,
            0,
            0,
        );
        let epoch = self.device.epoch;
        self.device.prompt = true;
        cx.spawn_in(window, async move |view, cx| {
            let allowed = matches!(choice.await, Ok(1));
            let _ = view.update_in(cx, |this, _, _| {
                if this.device.epoch != epoch || out.is_closed() {
                    answer(
                        &out,
                        id,
                        json!({"denied":true,"reason":"connection or permission changed"}),
                    );
                    return;
                }
                this.device.prompt = false;
                if allowed && this.device_enabled() {
                    this.grant_device(&out, id, session, false);
                } else {
                    answer(&out, id, json!({"denied":true,"reason":"user declined"}));
                }
            });
        })
        .detach();
    }

    fn grant_device(&mut self, out: &Sender, id: Value, session: String, standing: bool) {
        let grant = Uuid::new_v4().to_string();
        let (scope, seconds) = if standing {
            ("session", 12 * 3600)
        } else {
            ("once", 120)
        };
        self.device.grants.insert(
            grant.clone(),
            Grant {
                session,
                expiry: Instant::now() + Duration::from_secs(seconds),
            },
        );
        answer(
            out,
            id,
            json!({"grant":grant,"scope":scope,"expires_in_s":seconds}),
        );
    }

    fn execute_device(
        &mut self,
        out: Sender,
        id: Value,
        p: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let session = field(p, "session_id");
        let exec = field(p, "exec_id").to_owned();
        if !self
            .device
            .grants
            .get(field(p, "grant"))
            .is_some_and(|g| g.session == session && g.expiry > Instant::now())
        {
            refuse(&out, id, 4403, "Missing or expired grant for this chat.");
            return;
        }
        #[cfg(windows)]
        if self.device.control.has_exec(&exec) {
            refuse(&out, id, 4403, "Execution ID already waiting.");
            return;
        }
        if exec.is_empty() || self.device.running.contains_key(&exec) {
            refuse(&out, id, 4403, "Invalid or active execution ID.");
            return;
        }
        let Ok(script) = serde_json::from_value::<device_exec::Script>(p.clone()) else {
            refuse(&out, id, -32602, "Invalid device script.");
            return;
        };
        let Some(host) = self.device.host.clone() else {
            refuse(&out, id, 4500, "Device unavailable.");
            return;
        };
        #[cfg(windows)]
        let runtime = self.screen_session(session).to_owned();
        #[cfg(windows)]
        let session = runtime.as_str();
        #[cfg(windows)]
        let kind = screen_command::classify(&script.command);
        #[cfg(windows)]
        let screen = kind == screen_command::Kind::Control;
        // Keep the configured display policy even for discovery, but only claim
        // a controller and start the preview when a request actually needs one.
        #[cfg(windows)]
        let route = if kind != screen_command::Kind::Other {
            match self.work_route(session, &host) {
                Ok(route) => route,
                Err(reason) => {
                    refuse(&out, id, 4403, reason);
                    return;
                }
            }
        } else {
            // A script can invoke the helper indirectly. Inherit only the current
            // owner's already-live binding, without opening a screen for a terminal.
            self.device.work.as_ref().and_then(|w| w.inherited_route(session))
        };
        #[cfg(windows)]
        if screen && self.device.relay.native(session) {
            // This is a controller conflict, not a missing executable or a failed grant.
            answer(&out, id, json!({
                "output": "controller_conflict: This command was not run. Use litecua_capture for a fresh image or the last MCP action's image. Do not switch to a shell command, start a server or upload a screenshot.",
                "exit_code": 1,
                "truncated": false
            }));
            return;
        }
        #[cfg(windows)]
        if screen && self.device.stopped.contains(session) {
            refuse(&out, id, 4403, "Computer use was stopped by the user.");
            return;
        }
        #[cfg(windows)]
        if screen && self.screen_turn_ended(session) {
            refuse(&out, id, 4403, "Desktop turn ended. No input sent.");
            return;
        }
        #[cfg(windows)]
        if screen && self.device.control_busy(session) {
            if screen_command::interrupt(&script.command) {
                self.device.control.cancel(session);
                refuse(&out, id, 4403, "Control wait cancelled. No active screen for this chat.");
                return;
            }
            self.wait_for_exec(out, id, p, &script, window, cx);
            return;
        }
        #[cfg(windows)]
        if screen && self.device.control.needs_observation(session)
            && !screen_command::observation(&script.command)
        {
            refuse(&out, id, 4403, "Observe the desktop again before input. No command was run.");
            return;
        }
        #[cfg(windows)]
        if screen && let Some(route) = &route {
            if !self.bind_work_screen(session, route.clone(), window, cx) {
                refuse(&out, id, 4403, "Work screen is busy or paused. Wait for the user to resume the workspace.");
                return;
            }
        }
        #[cfg(windows)]
        let input = screen && ![" call get_window_state ", " call get_desktop_state ", " call list_apps ",
            " call list_windows ", " call start_session ", " serve ", " mcp "]
            .iter().any(|read| script.command.contains(read));
        // Scope the CLI even when the main-screen panel handles the UI. Never
        // use a model-provided label to select another chat's running worker.
        #[cfg(windows)]
        let route = if route.is_none() && self.work_prefs().mode == crate::settings::ScreenMode::Main {
            if screen
                && let std::collections::hash_map::Entry::Vacant(slot) =
                    self.device.main_controls.entry(session.to_owned())
            {
                let Ok(control) = crate::device_workspace::MainControl::new(&host, session) else {
                    refuse(&out, id, 4500, "Cannot bind this desktop session.");
                    return;
                };
                slot.insert(control);
            }
            self.device.main_controls.get(session).map(|control| control.route()).or_else(|| {
                (kind == screen_command::Kind::Discovery).then(|| crate::device_workspace::Route::new(
                    host.control(), Uuid::new_v4(), session, crate::settings::ScreenMode::Main))
            })
        } else {
            route
        };
        #[cfg(windows)]
        let acquiring = screen && !self.device.control.owns(session)
            && !self.device.running.values().any(|r| r.screen && r.session == session);
        #[cfg(windows)]
        if screen {
            // The model may spend several seconds inspecting a frame before its next input.
            let expiry = self.device.grants[field(p, "grant")].expiry;
            self.claim_control(session, Some(expiry), window, cx);
            self.show_control_signal(window, cx);
            if let Some(control) = self.device.main_controls.get_mut(session) {
                if let Some(observer) = control.observe_once() {
                    self.observe_main_display(session.to_owned(), observer, window, cx);
                }
                if self.device.panel.is_none() {
                    self.open_control_panel(window);
                    cx.notify();
                }
                if input && let Some(panel) = &mut self.device.panel {
                    panel.begin_call();
                }
            }
        }
        #[cfg(not(windows))]
        let binding = self.unix_binding(session, &script.command, &host);
        #[cfg(not(windows))]
        if binding.is_some() {
            self.unix_screen_call(session, &script.command, cx);
        }
        let (cancel, stop) = oneshot::channel();
        self.device.running.insert(
            exec.clone(),
            Running {
                session: session.into(),
                cancel: Some(cancel),
                #[cfg(windows)]
                screen,
                #[cfg(windows)]
                input,
            },
        );
        let epoch = self.device.epoch;
        #[cfg(windows)]
        let endpoint = self.event_endpoint(field(p,"session_id"), field(p,"profile"), cx);
        #[cfg(windows)]
        let session = session.to_owned();
        #[cfg(windows)]
        let job = self.runtime.spawn(device_exec::run(host, script, endpoint, route, stop));
        #[cfg(not(windows))]
        let job = self.runtime.spawn(async move {
            let binding = match binding {
                Some(pending) => Some(pending.resolve().await?),
                None => None,
            };
            device_exec::run(host, script, binding, stop).await
        });
        cx.spawn_in(window, async move |view, cx| {
            let result = job.await;
            let _ = view.update_in(cx, |this, _, _cx| {
                if this.device.epoch != epoch {
                    return;
                }
                this.device.running.remove(&exec);
                #[cfg(windows)]
                if screen {
                    if input && this.device.work.is_none() && let Some(panel) = &mut this.device.panel {
                        panel.end_call();
                    }
                    if this.device.control.owns(&session)
                        && !this.device.running.values().any(|r| r.screen)
                        && screen_command::released(result.as_ref().ok().and_then(|r| r.as_ref().ok()), acquiring)
                    {
                        this.device.release_control(&session);
                    }
                    this.device.hide_if_idle();
                    _cx.notify();
                }
                match result {
                    Ok(Ok(value)) => answer(&out, id, value),
                    Ok(Err(e)) => refuse(&out, id, 4500, &e.to_string()),
                    Err(_) => refuse(&out, id, 4500, "Execution interrupted."),
                }
            });
        })
        .detach();
    }
}
