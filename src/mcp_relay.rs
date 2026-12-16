use super::{
    Arc, Context, Desktop, DeviceMode, Duration, HashMap, Host, Value, Window, answer,
    device_dialog, field, json, oneshot, refuse, tr,
};
use crate::app::{
    mcp_cipher::{Identity, ReplyKey},
    mcp_panel::local,
    mcp_transport::{Client, Transport},
};
use anyhow::{Context as _, Result, ensure};
use std::{collections::HashSet, path::PathBuf};
use tokio::sync::Mutex;

#[derive(Default)]
pub(crate) struct Relay {
    pub identity: Identity,
    turns: HashMap<String, Turn>,
    seen: HashSet<String>,
}
#[derive(Default)]
struct Turn {
    profile: String,
    pending: HashMap<String, oneshot::Sender<()>>,
    servers: Arc<Mutex<HashMap<String, (Value, Client)>>>,
    native: bool,
    screen_rpc: Option<String>,
    #[cfg(windows)]
    notice: Option<(String, gpui::Task<()>)>,
}
impl Relay {
    pub fn begin(&mut self, sid: &str, profile: &str) {
        let t = self.turns.entry(sid.into()).or_default();
        if t.profile != profile {
            *t = Turn {
                profile: profile.into(),
                ..Default::default()
            }
        }
    }
    pub fn forget_profile(&mut self, profile: &str) {
        self.turns.retain(|_, t| t.profile != profile);
    }
    pub fn end(&mut self, sid: &str) {
        self.turns.remove(sid);
    }
    pub fn cancel(&mut self, sid: &str, id: &str) -> bool {
        let Some(turn) = self.turns.get_mut(sid) else { return false };
        turn.pending.remove(id);
        turn.screen_rpc.as_deref() == Some(id)
    }

    #[cfg(windows)]
    pub(super) fn live(&self, sid: &str) -> bool {
        self.turns.contains_key(sid)
    }

    #[cfg(windows)]
    pub(super) fn release_screen(&mut self, sid: &str) {
        if let Some(t) = self.turns.get_mut(sid) {
            t.native = false;
            t.notice = None;
            if let Ok(mut cache) = t.servers.try_lock() {
                cache.remove("");
            }
            if let Some(id) = t.screen_rpc.take() {
                t.pending.remove(&id);
            }
        }
    }

    #[cfg(windows)]
    pub fn native(&self, sid: &str) -> bool {
        self.turns.get(sid).is_some_and(|t| t.native)
    }
}

pub(super) struct Call {
    pub(super) id: Value,
    pub(super) sid: String,
    pub(super) deadline: std::time::Instant,
    key: ReplyKey,
    name: String,
    args: Value,
    config: PathBuf,
    #[cfg(windows)]
    route: Option<crate::device_workspace::Route>,
    #[cfg(windows)]
    host: Option<Arc<Host>>,
    #[cfg(windows)]
    shared: bool,
    #[cfg(windows)]
    monitor: bool,
    #[cfg(windows)]
    mode: crate::settings::ScreenMode,
}

fn text_result(value: Value) -> Value {
    json!({"content":[{"type":"text","text":value.to_string()}]})
}
impl Call {
    #[cfg(windows)]
    pub(super) fn explain(self, out: &super::Sender, message: &str) {
        let error = json!({"isError":true,"content":[{"type":"text","text":message}]});
        if let Some(packet) = self.key.seal(&error) {
            answer(out, self.id, packet);
        } else {
            refuse(out, self.id, 4500, "Cannot encode desktop result");
        }
    }

    fn is_screen(&self) -> bool {
        !matches!(self.name.as_str(), "mcp_servers" | "mcp_tools" | "mcp_call")
    }
    async fn run(&self, servers: &Mutex<HashMap<String, (Value, Client)>>) -> Result<Value> {
        // The normal stdio client owns the session. A bounded observer must never
        // inherit its cancellation token or block behind a synchronous action.
        #[cfg(windows)]
        if self.monitor {
            let route = self.route.as_ref().context("missing control session")?;
            let host = self.host.as_ref().context("missing host")?;
            host.prepare().await?;
            let mut cmd = tokio::process::Command::new(host.control());
            route.configure(&mut cmd);
            cmd.args(["mcp", "--monitor"]);
            let mut reader = Client::connect(Transport::pipe(cmd)?).await?;
            return reader.call(&self.name, &self.args).await;
        }
        let mut cache = servers.lock().await;
        let mut name = self.name.as_str();
        let mut args = &self.args;
        let (server, cfg) = if self.is_screen() {
            // The native MCP process owns a session. After start, discovery
            // must use that same process, including on the primary display.
            // A probe made before acquiring a work route has no session label.
            #[cfg(windows)]
            let binding = json!({"session":self.route.as_ref().map(|r| &r.label), "mode":self.mode, "shared":self.shared});
            #[cfg(not(windows))]
            let binding = Value::Null;
            (String::new(), binding)
        } else {
            let mut cfg = local::enabled(&self.config)?;
            if name == "mcp_servers" {
                return Ok(text_result(
                    json!({"os":std::env::consts::OS,"control":if cfg!(windows){"LiteCUA"}else{"computer_use(device=user)"},"windows_extensions":cfg!(windows),"servers":cfg.keys().collect::<Vec<_>>()}),
                ));
            }
            let server = field(args, "server");
            ensure!(!server.is_empty(), "missing server");
            let entry = cfg
                .remove(server)
                .context("server is disabled or not configured")?;
            if name == "mcp_call" {
                name = field(args, "tool");
                ensure!(local::allowed(&entry, name), "tool disabled");
                args = &args["arguments"];
                ensure!(args.is_object(), "arguments must be an object");
            }
            (server.into(), entry)
        };
        // Removing during an exchange ensures cancellation drops the connection, never replays a call.
        let mut cached = cache.remove(&server);
        if cached.as_mut().is_some_and(|(_, c)| !c.alive()) {
            cached = None;
        }
        let (cfg, mut client) = match cached {
            // A delayed read must never evict a controller started in the
            // meantime. Only a new start may replace a live session binding.
            Some((prev, client)) if prev == cfg || self.is_screen() && name != "start"
                && (prev["session"].is_string() || cfg["session"].is_null()) => (prev, client),
            _ => {
                let transport = if self.is_screen() {
                    #[cfg(not(windows))]
                    anyhow::bail!("Use computer_use with device=user on this desktop");
                    #[cfg(windows)]
                    {
                        let host = self.host.as_ref().context("missing host")?;
                        host.prepare().await?;
                        let mut command = tokio::process::Command::new(host.control());
                        command.args(["mcp", "--relay"]);
                        if let Some(route) = &self.route {
                            route.configure(&mut command)
                        } else {
                            use crate::settings::ScreenMode;
                            command.env("LITE_CONTROL_MODE", match self.mode {
                                ScreenMode::Main => "main",
                                ScreenMode::Smart => "smart",
                                ScreenMode::Work => "work",
                            });
                        }
                        command.env("LITE_MCP_SHARED", if self.shared { "1" } else { "0" });
                        Transport::pipe(command)?
                    }
                } else {
                    Transport::configured(&cfg)?
                };
                (cfg, Client::connect(transport).await?)
            }
        };
        let result = if self.name == "mcp_tools" {
            let keyword = field(args, "query").to_lowercase();
            let start = args["start"].as_u64().unwrap_or(0) as usize;
            let tools = client
                .tools
                .iter()
                .filter(|t| local::allowed(&cfg, field(t, "name")))
                .filter(|t| {
                    keyword.is_empty()
                        || ["name", "description"]
                            .iter()
                            .any(|k| field(t, k).to_lowercase().contains(&keyword))
                })
                .collect::<Vec<_>>();
            let page = tools.iter().skip(start).take(20).collect::<Vec<_>>();
            let next = (start.saturating_add(page.len()) < tools.len()).then(|| start + page.len());
            text_result(json!({"tools":page,"total":tools.len(),"next_start":next}))
        } else {
            let mut value = client.call(name, args).await?;
            if self.is_screen() {
                client.compress_frame(args, &mut value);
                value
            } else {
                let failed = value["isError"] == true;
                let mut result = text_result(value);
                result["isError"] = json!(failed);
                result
            }
        };
        if !self.is_screen() || self.name != "finish" {
            cache.insert(server, (cfg, client));
        }
        Ok(result)
    }
}
impl Desktop {
    pub(crate) fn plugin_request(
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
        let sid = field(p, "session_id");
        let body = &p["payload"];
        let sender = field(body, "sender");
        let Some(turn) = self.device.relay.turns.get(sid) else {
            refuse(&out, id, 4404, "No active local turn");
            return;
        };
        let profile = turn.profile.clone();
        if p["plugin"] != "litecua_relay"
            || p["name"] != "mcp.call"
            || self.device.capabilities.setup.state(&profile)==Some(crate::app::mcp_panel::deploy::setup::State::Disabled)
            || body["target"] != self.device.relay.identity.name
            || !self.device_enabled()
            || !self.device.supported
            || !self.sessions.values().any(|s| {
                s.runtime == sid
                    && s.profile == profile
                    && s.attached
                    && (s.running || s.submitting)
            })
        {
            refuse(&out, id, 4404, "No matching desktop");
            return;
        }
        let Some((call, key)) = self.device.relay.identity.open(sid, body) else {
            refuse(&out, id, 4403, "Invalid request");
            return;
        };
        if self.device.relay.seen.len() >= 65536
            || !self.device.relay.seen.insert(sender.into())
            || !call["arguments"].is_object()
        {
            refuse(&out, id, 4403, "Duplicate or invalid request");
            return;
        }
        let Some(config) = self
            .gateway
            .as_ref()
            .and_then(|g| local::path(g, &profile).ok())
        else {
            refuse(&out, id, 4403, "No local scope");
            return;
        };
        let call = Call {
            deadline: std::time::Instant::now() + Duration::from_secs(22),
            id: id.clone(),
            sid: sid.into(),
            key,
            name: field(&call, "name").into(),
            args: call["arguments"].clone(),
            config,
            #[cfg(windows)]
            route: None,
            #[cfg(windows)]
            host: self.device.host.clone(),
            #[cfg(windows)]
            monitor: false,
            #[cfg(windows)]
            shared: !self.settings.independent_device_pointer
                && self.work_prefs().mode == crate::settings::ScreenMode::Main,
            #[cfg(windows)]
            mode: self.work_prefs().mode,
        };
        if self.device_mode() == DeviceMode::Always {
            self.run_desktop_mcp(call, window, cx);
            return;
        }
        if self.device.prompt {
            refuse(&out, id, 4403, "Busy");
            return;
        }
        let details = format!(
            "{profile}\n{sid}\n{} {} {}",
            call.name,
            field(&call.args, "server"),
            field(&call.args, "tool")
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
        self.device.prompt = true;
        let epoch = self.device.epoch;
        let (tx, mut stop) = oneshot::channel();
        self.device
            .relay
            .turns
            .get_mut(sid)
            .unwrap()
            .pending
            .insert(id.to_string(), tx);
        cx.spawn_in(window, async move |view, cx| {
            let accepted = matches!(choice.await, Ok(1));
            let _ = view.update_in(cx, |this, w, cx| {
                if this.device.epoch != epoch {
                    return;
                }
                this.device.prompt = false;
                if stop.try_recv() != Err(oneshot::error::TryRecvError::Empty) {
                    return;
                }
                this.device.relay.cancel(&call.sid, &id.to_string());
                if !accepted || out.is_closed() {
                    refuse(&out, id, 4403, "Not authorized");
                    return;
                }
                this.run_desktop_mcp(call, w, cx)
            });
        })
        .detach();
    }

    pub(super) fn run_desktop_mcp(
        &mut self,
        #[allow(unused_mut)] mut call: Call,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(out) = self.out.clone() else { return };
        let sid = &call.sid;
        if !self.device.relay.turns.contains_key(sid) || !self.device_enabled()
            || out.is_closed() || std::time::Instant::now() >= call.deadline {
            refuse(&out, call.id, 4403, "Turn ended");
            return;
        }
        #[cfg(windows)]
        let mut acquiring = false;
        #[cfg(windows)]
        let mut controlling = false;
        #[cfg(windows)]
        if call.is_screen() {
            let Some(host) = &call.host else {
                refuse(&out, call.id, 4403, "Missing device");
                return;
            };
            let discovery = matches!(call.name.as_str(), "windows" | "status");
            if self.device.stopped.contains(sid) {
                call.explain(&out, "Computer control stopped by the user. Do not resume.");
                return;
            }
            if discovery && self.device.control_busy(sid) {
                call.explain(&out, "Desktop in use. Call litecua_start once to wait for control. Refresh windows after handoff.");
                return;
            }
            if call.name == "finish" && !self.device.control.owns(sid) {
                self.device.control.cancel(sid);
                call.explain(&out, "No active control for this chat. Any wait was cancelled.");
                return;
            }
            if !discovery && self.device.control.owns(sid) && !self.device.relay.native(sid) {
                call.explain(&out, "This turn is using computer_use or lite-control. Continue with that controller. This MCP action was not attempted.");
                return;
            }
            call.monitor = self.device.relay.native(sid)
                && self.device.control.owns(sid)
                && (call.name == "task"
                    || (discovery || call.name == "capture") && self.device.relay.turns[sid].screen_rpc.is_some());
            controlling = !discovery && !call.monitor;
            if controlling && self.device.relay.turns[sid].screen_rpc.is_some() {
                call.explain(&out, "A control call is still running. Observe again before input.");
                return;
            }
            if call.name == "start" {
                if self.device.control_busy(sid) {
                    self.wait_for_mcp(out, call, window, cx);
                    return;
                }
                acquiring = !self.device.control.owns(sid);
                let Ok(route) = self.work_route(sid, host) else {
                    refuse(&out, call.id, 4403, "No route");
                    return;
                };
                if let Some(r) = &route
                    && !self.bind_work_screen(sid, r.clone(), window, cx)
                {
                    refuse(&out, call.id, 4403, "Work screen busy");
                    return;
                }
                if route.is_none() && acquiring {
                    let Ok(control) = crate::device_workspace::MainControl::new(host, sid) else {
                        refuse(&out, call.id, 4500, "Cannot bind this desktop session.");
                        return;
                    };
                    self.device.main_controls.insert(sid.clone(), control);
                }
                self.device.relay.turns.get_mut(sid).unwrap().native = true;
                self.claim_control(sid, None, window, cx);
                self.show_control_signal(window, cx);
                if route.is_none() && self.device.panel.is_none() {
                    self.open_control_panel(window);
                }
            }
            call.route = self
                .device
                .work
                .as_ref()
                .and_then(|w| w.inherited_route(sid))
                .or_else(|| self.device.main_controls.get(sid).map(|m| m.route()));
            if (controlling || call.monitor) && self.device.relay.native(sid) && call.route.is_none() {
                call.explain(&out, "Desktop paused or closing. No input was sent.");
                return;
            }
            if !discovery && call.name != "start"
                && !self.device.relay.native(sid)
            {
                call.explain(&out, "Call litecua_start before binding a window. No input was sent.");
                return;
            }
        }
        let turn = self.device.relay.turns.get_mut(sid).unwrap();
        let servers = turn.servers.clone();
        let (tx, stop) = oneshot::channel();
        let token = call.id.to_string();
        #[cfg(windows)]
        if controlling {
            turn.screen_rpc = Some(token.clone());
        }
        #[cfg(windows)]
        let finish = call.name == "finish";
        let current = servers.clone();
        turn.pending.insert(token.clone(), tx);
        let epoch = self.device.epoch;
        let profile = turn.profile.clone();
        let label = if call.is_screen() {
            format!("litecua_{}", call.name)
        } else if call.name != "mcp_call" {
            format!("desktop_{}", call.name)
        } else {
            format!(
                "{} {}",
                field(&call.args, "server"),
                field(&call.args, "tool")
            )
        };
        #[cfg(windows)]
        let observer = call.route.clone().filter(|_| matches!(call.name.as_str(),"act_sequence"|"task"));
        let task=self.runtime.spawn(async move{
            let start=std::time::Instant::now();
            let mut lost = false;
            let mut result=tokio::select!{
                biased;
                _=stop=>return None,
                r=tokio::time::timeout_at(call.deadline.into(),call.run(&servers))=>match r{
                    Ok(Ok(v))=>v,
                    _=>{
                        lost = true;
                        json!({"isError":true,"content":[{"type":"text","text":"Desktop MCP failed or timed out. Check current state before retrying."}]})
                    }
                }
            };
            let ms=start.elapsed().as_millis() as u64;
            let failed=result["isError"]==true || !result.is_object();
            let size=result["content"][1]["data"].as_str().map(|s|s.len()*3/4096).unwrap_or_default();
            if result.is_object(){ result["_lite_ms"]=json!(ms); }
            let bytes=if size>0{format!(" · {size} KiB")}else{String::new()};
            let info=format!("{} {} · {ms} ms{bytes}",if failed{"×"}else{"✓"},label.chars().take(64).collect::<String>());
            let progress = if matches!(call.name.as_str(),"task"|"act_sequence") && !failed {
                serde_json::from_str::<Value>(field(&result["content"][0],"text")).ok()
                    .filter(|v| v["task_id"].is_string() && (call.args["notify_on_complete"]==true
                        || v.get("next").is_some() || v.get("result").is_some()))
            } else { None };
            Some((call.sid,call.id,call.key.seal(&result),info,failed,lost,progress))
        });
        cx.spawn_in(window, async move |view, cx| {
            let Ok(Some((sid, id, result, info, _failed, _lost, _progress))) = task.await else {
                return;
            };
            let _ = view.update_in(cx, |this, _, _cx| {
                if this.device.epoch != epoch
                    || !this
                        .device
                        .relay
                        .turns
                        .get_mut(&sid)
                        .is_some_and(|t| Arc::ptr_eq(&current, &t.servers) && t.pending.remove(&token).is_some())
                {
                    return;
                }
                #[cfg(windows)]
                if controlling {
                    this.device.relay.turns.get_mut(&sid).unwrap().screen_rpc = None;
                    if finish || _lost || acquiring && _failed {
                        this.device.release_control(&sid);
                    }
                    _cx.notify();
                }
                #[cfg(windows)]
                if let (Some(route), Some(progress)) = (observer, _progress) {
                    this.track_desktop_task(&sid, route, progress, _cx);
                }
                let recent = &mut this.device.capabilities.recent;
                recent.push_front((profile, info));
                recent.truncate(32);
                if let Some(v) = result {
                    answer(&out, id, v)
                } else {
                    refuse(&out, id, 4500, "Invalid MCP response");
                }
            });
        })
        .detach();
    }
    #[cfg(windows)]
    fn track_desktop_task(
        &mut self, sid: &str, route: crate::device_workspace::Route,
        progress: Value, cx: &mut Context<Self>,
    ) {
        let id = field(&progress, "task_id").to_owned();
        let Some(turn) = self.device.relay.turns.get_mut(sid) else { return };
        if progress.get("result").is_some() {
            if turn.notice.as_ref().is_some_and(|(key, _)| key == &id) {
                turn.notice = None;
            }
            return;
        }
        let key = self.aliases.get(sid).map_or(sid, String::as_str);
        let Some(session) = self.sessions.get(key) else { return };
        if !session.running || session.runtime != sid || !turn.native { return; }
        let generation = session.generation;
        let profile = turn.profile.clone();
        let sid = sid.to_owned();
        let task_id = id.clone();
        let (stop, mut cancel) = oneshot::channel::<()>();
        let job = self.runtime.spawn(async move {
            tokio::select! {
                _ = &mut cancel => None,
                result = route.task_report(&task_id) => result.ok(),
            }
        });
        let monitor = cx.spawn(async move |view,cx| {
            let _stop = stop;
            let Ok(Some(v)) = job.await else {return};
            let _ = view.update(cx, |this,_| {
                let Some(turn)=this.device.relay.turns.get(&sid) else {return};
                let key=this.aliases.get(&sid).unwrap_or(&sid);
                let Some(s)=this.sessions.get(key) else{return};
                if !s.running || s.runtime!=sid || s.generation!=generation || !turn.native
                    || turn.profile!=profile || !this.device.control.owns(&sid)
                    || !matches!(field(&v,"state"),"completed"|"cancelled"|"failed") {return;}
                let text=format!("[LiteCUA] Task {} {} ({}/{}). Check litecua_task for the result before further input.",
                    field(&v,"task_id"),field(&v,"state"),v["completed"],v["total"]);
                this.call("session.steer",json!({"session_id":sid,"profile":profile,
                    "execution_generation":generation,"text":text}),crate::app::Call::DesktopTaskNotice);
            });
        });
        turn.notice=Some((id,monitor));
    }
}
