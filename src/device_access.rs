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

type Sender = mpsc::UnboundedSender<Outgoing>;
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
    pub(super) epoch: Uuid,
    #[cfg(windows)]
    pub(super) skills: super::work_skill::Sync,
    #[cfg(windows)]
    work: Option<work_panel::Workspace>,
    host: Option<Arc<Host>>,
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
    screen_turns: std::collections::HashSet<String>,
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
        if self.work.as_ref().is_some_and(|w| w.owner == runtime || w.owner == stored) {
            for call in self.running.values_mut().filter(|call| call.screen && (call.session == runtime || call.session == stored)) {
                if let Some(cancel) = call.cancel.take() { let _ = cancel.send(()); }
            }
            self.close_workspace();
            self.indicator = None;
        }
        self.finish_screen_turn(runtime, stored);
    }

    pub(super) fn finish_screen_turn(&mut self, runtime: &str, stored: &str) {
        self.stopped.remove(runtime);
        self.stopped.remove(stored);
        let finished = self.screen_turns.remove(runtime) | self.screen_turns.remove(stored);
        if finished && let Some(work) = self.work.as_mut().filter(|w| w.owner == runtime || w.owner == stored) {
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
        if self.screen_turns.is_empty() && !self.running.values().any(|call| call.screen) {
            self.indicator = None;
            if self.work.as_ref().is_none_or(|w| w.unused()) {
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
                if this.device.work.is_some() {
                    this.work_command("stop", window, cx);
                } else {
                    let users = &this.device.screen_turns;
                    this.device.stopped.extend(users.iter().cloned());
                    for call in this.device.running.values_mut().filter(|c| c.screen) {
                        if let Some(cancel) = call.cancel.take() { let _ = cancel.send(()); }
                    }
                    let keys = this.sessions.iter()
                        .filter(|(key, s)| users.contains(*key) || users.contains(&s.runtime))
                        .map(|(k, _)| k.clone()).collect::<Vec<_>>();
                    this.device.panel = None;
                    for key in keys { this.stop_session(key); }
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
        #[cfg(windows)]
        if self.work_prefs().mode != crate::settings::ScreenMode::Main && !self.settings_view.work_setup.ready() {
            return Some(tr("工作屏需要 .NET 8 或更高版本的桌面运行时"));
        }
        if host.shell.is_none() {
            return Some(tr(
                "需要 Bash 才能执行本机操作。Windows 请安装 Git for Windows。",
            ));
        }
        host.driver
            .is_none()
            .then(|| tr("文件和终端已就绪。屏幕操作需要本机安装 cua-driver。"))
    }

    pub(super) fn work_prefs(&self) -> crate::settings::WorkPreferences {
        self.gateway.as_ref().filter(|g| !g.is_local())
            .and_then(|g| self.settings.work_screens.get(g.url.as_str()).copied()).unwrap_or_default()
    }


    pub(super) fn device_mode(&self) -> DeviceMode {
        self.gateway
            .as_ref()
            .filter(|g| !g.is_local())
            .and_then(|g| self.settings.device_modes.get(g.url.as_str()).copied())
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
                .contains_key(gateway.url.as_str())
        {
            return;
        }
        let endpoint = gateway.url.to_string();
        let epoch = self.device.epoch;
        let detail = format!(
            "{}\n\n{}",
            endpoint,
            tr("总是允许后，此网关可以访问本机文件、运行命令和控制屏幕。")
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
        if gateway.is_local() || !self.device.supported {
            return;
        }
        self.settings
            .device_modes
            .insert(gateway.url.to_string(), mode);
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
        self.device.close_workspace();
        self.device = DeviceAccess {
            #[cfg(windows)]
            panel: self.device.panel.take(),
            #[cfg(windows)]
            restoring: self.device.restoring.take(),
            supported,
            epoch: Uuid::new_v4(),
            ..Default::default()
        };
        if !supported || self.gateway.as_ref().is_none_or(|g| g.is_local()) {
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
            let _ = out.send(json!({"jsonrpc":"2.0","id":format!("lite-device-{}",self.device.epoch),
                "method":"client.capabilities","params":{"server_requests":true,"device":descriptor}}).into());
        }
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
                }
                answer(&out, id, json!({"released":owned}));
            }
            "device.cancel" => {
                let cancel = self
                    .device
                    .running
                    .get_mut(field(p, "exec_id"))
                    .filter(|r| r.session == session)
                    .and_then(|r| r.cancel.take());
                let stopped = cancel.is_some_and(|c| c.send(()).is_ok());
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
            .is_some_and(|g| g.session == session)
        {
            refuse(&out, id, 4403, "Missing or expired grant for this chat.");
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
        let screen = (script.command.contains("cua-driver") && script.command.contains("--socket"))
            || script.command.contains("lite-control");
        #[cfg(windows)]
        let route = if screen {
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
        if screen && self.device.stopped.contains(session) {
            refuse(&out, id, 4403, "Computer use was stopped by the user.");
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
        #[cfg(windows)]
        if screen {
            // The model may spend several seconds inspecting a frame before its next input.
            self.device.screen_turns.insert(session.to_owned());
            self.show_control_signal(window, cx);
            if route.is_none() && self.device.panel.is_none() {
                self.open_control_panel(window);
                cx.notify();
            }
            if input && route.is_none() && let Some(panel) = &mut self.device.panel {
                panel.begin_call();
            }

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
        let endpoint = self.event_endpoint(session, field(p,"profile"), cx);
        let job = self.runtime.spawn(device_exec::run(
            host, script,
            #[cfg(windows)]
            endpoint,
            #[cfg(windows)]
            route,
            stop,
        ));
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
