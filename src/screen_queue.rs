//! One desktop per connection. Queue only starts. An opaque shell request can
//! wait for a slot, but must be re-evaluated by the caller after a handoff.
use super::*;
use std::collections::VecDeque;

const WAIT: Duration = Duration::from_secs(15);
const CANCEL: &str = "Control wait cancelled. No input was sent. Do not resume.";
const TIMEOUT: &str = "Control wait expired. No input was sent. Observe again before continuing.";

#[derive(Default)]
pub(super) struct Control {
    pub(super) owner: Option<String>,
    owner_turn: Option<Turn>,
    expires: Option<Instant>,
    waiting: VecDeque<Waiter>,
    reserved: Option<(String, Instant)>,
    watching: bool,
}

#[derive(PartialEq)]
struct Turn {
    runtime: String,
    generation: u64,
    profile: String,
}

struct Waiter {
    sid: String,
    turn: Option<Turn>,
    deadline: Instant,
    out: Sender,
    request: Request,
}

enum Request {
    Start(Box<relay::Call>),
    Shell {
        id: Value,
        exec: String,
        grant: String,
        start: Option<Value>,
        began: Instant,
    },
}

impl Waiter {
    fn reject(self, message: &str) {
        match self.request {
            Request::Start(call) => call.explain(&self.out, message),
            Request::Shell { id, .. } => refuse(&self.out, id, 4403, message),
        }
    }
}

impl Control {
    pub(super) fn owns(&self, sid: &str) -> bool {
        self.owner.as_deref() == Some(sid)
    }

    pub(super) fn needs_observation(&self, sid: &str) -> bool {
        self.reserved.as_ref().is_some_and(|(next, _)| next == sid)
    }

    fn blocked(&self, sid: &str, draining: bool) -> bool {
        if let Some(owner) = &self.owner {
            return owner != sid;
        }
        draining
            || self
                .reserved
                .as_ref()
                .map_or(!self.waiting.is_empty(), |(next, _)| next != sid)
    }

    fn enqueue(&mut self, item: Waiter) {
        if item.deadline <= Instant::now() {
            item.reject(TIMEOUT);
        } else if self.waiting.len() >= 32 || self.waiting.iter().any(|w| w.sid == item.sid) {
            item.reject(
                "Desktop control queue full or this session is already waiting. No input sent.",
            );
        } else {
            self.waiting.push_back(item);
        }
    }

    fn remove(&mut self, predicate: impl Fn(&Waiter) -> bool) -> bool {
        if let Some(i) = self.waiting.iter().position(predicate) {
            self.waiting.remove(i).unwrap().reject(CANCEL);
            return true;
        }
        false
    }

    pub(super) fn cancel(&mut self, sid: &str) {
        self.remove(|w| w.sid == sid);
        if self.reserved.as_ref().is_some_and(|(next, _)| next == sid) {
            self.reserved = None;
        }
    }

    pub(super) fn cancel_grant(&mut self, key: &str) {
        self.remove(|w| matches!(&w.request, Request::Shell { grant, .. } if grant == key));
    }

    pub(super) fn has_exec(&self, key: &str) -> bool {
        self.waiting
            .iter()
            .any(|w| matches!(&w.request, Request::Shell { exec, .. } if exec == key))
    }

    pub(super) fn cancel_exec(&mut self, sid: &str, key: &str) -> bool {
        self.remove(|w| {
            w.sid == sid && matches!(&w.request, Request::Shell { exec, .. } if exec == key)
        })
    }

    fn next(&mut self, now: Instant, draining: bool) -> Option<Waiter> {
        if self
            .reserved
            .as_ref()
            .is_some_and(|(_, until)| *until <= now)
        {
            self.reserved = None;
        }
        if self.owner.is_some() || self.reserved.is_some() || draining {
            return None;
        }
        let next = self.waiting.pop_front()?;
        self.reserved = Some((
            next.sid.clone(),
            next.deadline.min(now + Duration::from_secs(8)),
        ));
        Some(next)
    }
}

impl DeviceAccess {
    fn draining(&self) -> bool {
        self.restoring.is_some() || self.work.is_some() || self.running.values().any(|r| r.screen)
    }

    pub(super) fn control_busy(&self, sid: &str) -> bool {
        self.control.blocked(sid, self.draining())
    }

    pub(super) fn stop_waiting(&mut self) {
        while let Some(w) = self.control.waiting.pop_front() {
            self.stopped.insert(w.sid.clone());
            w.reject(CANCEL);
        }
        if let Some((sid, _)) = self.control.reserved.take() {
            self.stopped.insert(sid);
        }
    }

    pub(in crate::app) fn cancel_mcp(&mut self, sid: &str, id: &Value) {
        self.control
            .remove(|w| w.sid == sid && matches!(&w.request, Request::Start(c) if c.id == *id));
        if self.relay.cancel(sid, &id.to_string()) {
            self.release_control(sid);
        }
    }
}

impl Desktop {
    pub(super) fn screen_turn_ended(&self, sid: &str) -> bool {
        let key = self.aliases.get(sid).map_or(sid, String::as_str);
        self.sessions
            .get(key)
            .is_some_and(|s| s.attached && !s.loading && !s.running && !s.submitting && s.seq > 0)
    }

    fn control_turn(&self, sid: &str) -> Option<Turn> {
        let key = self.aliases.get(sid).map_or(sid, String::as_str);
        let s = self.sessions.get(key)?;
        (s.attached && (s.running || s.submitting)).then(|| Turn {
            runtime: s.runtime.clone(),
            generation: s.generation,
            profile: s.profile.clone(),
        })
    }

    pub(super) fn claim_control(
        &mut self,
        sid: &str,
        expires: Option<Instant>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let turn = self.control_turn(sid);
        let control = &mut self.device.control;
        control.reserved = None;
        control.owner = Some(sid.to_owned());
        control.owner_turn = turn;
        control.expires = expires;
        self.watch_control(window, cx);
    }

    pub(super) fn wait_for_mcp(
        &mut self,
        out: Sender,
        call: relay::Call,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let turn = self.control_turn(&call.sid);
        self.device.control.enqueue(Waiter {
            sid: call.sid.clone(),
            turn,
            deadline: (call.deadline - Duration::from_secs(2)).min(Instant::now() + WAIT),
            out,
            request: Request::Start(Box::new(call)),
        });
        self.watch_control(window, cx);
    }

    pub(super) fn wait_for_exec(
        &mut self,
        out: Sender,
        id: Value,
        p: &Value,
        script: &device_exec::Script,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sid = self.screen_session(field(p, "session_id")).to_owned();
        let grant = field(p, "grant");
        let budget = Duration::from_secs_f64(script.timeout_s.unwrap_or(180.).clamp(1., 86400.));
        let began = Instant::now();
        let deadline = (began + WAIT.min(budget.saturating_sub(Duration::from_secs(2))))
            .min(self.device.grants[grant].expiry);
        let turn = self.control_turn(&sid);
        // Never defer a shell pipeline, even if part of it looks like a read.
        let start = (!script.login
            && script.stdin.is_none()
            && screen_command::safe_start(&script.command))
        .then(|| p.clone());
        self.device.control.enqueue(Waiter {
            sid,
            turn,
            deadline,
            out,
            request: Request::Shell {
                id,
                exec: field(p, "exec_id").into(),
                grant: grant.into(),
                start,
                began,
            },
        });
        self.watch_control(window, cx);
    }

    fn watch_control(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        if std::mem::replace(&mut self.device.control.watching, true) {
            return;
        }
        let epoch = self.device.epoch;
        cx.spawn_in(window, async move |view, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let live = view.update_in(cx, |this, window, cx| {
                    if this.device.epoch != epoch {
                        return false;
                    }
                    this.advance_control(window, cx);
                    let c = &mut this.device.control;
                    c.watching = c.owner.is_some() || !c.waiting.is_empty() || c.reserved.is_some();
                    c.watching
                });
                if !matches!(live, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    fn advance_control(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = Instant::now();
        let c = &self.device.control;
        if let Some(sid) = &c.owner
            && (c.expires.is_some_and(|end| end <= now)
                || self.screen_turn_ended(sid)
                || c.expires.is_none() && !self.device.relay.native(sid)
                || c.owner_turn.is_some() && self.control_turn(sid) != c.owner_turn)
        {
            self.device.release_control(&sid.clone());
            cx.notify();
        }
        for i in (0..self.device.control.waiting.len()).rev() {
            let w = &self.device.control.waiting[i];
            let reason = if now >= w.deadline {
                TIMEOUT
            } else if w.out.is_closed()
                || self.device.stopped.contains(&w.sid)
                || self.screen_turn_ended(&w.sid)
                || w.turn != self.control_turn(&w.sid)
                || matches!(&w.request,Request::Start(_) if w.turn.is_none() || !self.device.relay.live(&w.sid))
            {
                CANCEL
            } else {
                continue;
            };
            self.device
                .control
                .waiting
                .remove(i)
                .unwrap()
                .reject(reason);
            cx.notify();
        }
        let reserved = self.device.control.reserved.is_some();
        let Some(w) = self.device.control.next(now, self.device.draining()) else {
            if reserved && self.device.control.reserved.is_none() {
                cx.notify();
            }
            return;
        };
        cx.notify();
        match w.request {
            Request::Start(call) => self.run_desktop_mcp(*call, window, cx),
            Request::Shell {
                id,
                start: Some(mut p),
                began,
                ..
            } => {
                p["timeout_s"] =
                    json!(p["timeout_s"].as_f64().unwrap_or(180.) - began.elapsed().as_secs_f64());
                self.execute_device(w.out, id, &p, window, cx);
            }
            Request::Shell {
                id, start: None, ..
            } => {
                answer(
                    &w.out,
                    id,
                    json!({
                        "output":"control_ready: No command was run. The desktop changed while waiting. Capture a fresh image and verify the current target before any input. Never replay a previous click or send.",
                        "exit_code":1,"truncated":false
                    }),
                );
                return;
            }
        }
        self.device.control.reserved = None;
    }
}

impl Desktop {
    pub(in crate::app) fn control_status(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let c = &self.device.control;
        let selected = |sid: &str| {
            self.selected.as_ref().is_some_and(|key| {
                key == sid
                    || self.aliases.get(sid) == Some(key)
                    || self.sessions.get(key).is_some_and(|s| s.runtime == sid)
            })
        };
        let position = c.waiting.iter().position(|w| selected(&w.sid));
        let held = c.reserved.as_ref().map(|(sid, _)| sid);
        let owner = c.owner.as_ref().or(held);
        if owner.is_none() && c.waiting.is_empty() {
            return None;
        }
        let label = if let Some(sid) = owner {
            let key = self.aliases.get(sid).unwrap_or(sid);
            let title = self
                .rows
                .iter()
                .find(|r| &r.id == key)
                .map(|r| r.title.as_ref())
                .filter(|s| !s.is_empty())
                .unwrap_or(key);
            let state = if held.is_some() {
                tr("等待重新观察")
            } else {
                tr("正在控制电脑")
            };
            format!("{state} · {}", title.chars().take(28).collect::<String>())
        } else {
            tr("正在归还窗口").to_owned()
        };
        let mut bar = div()
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .h(px(30.))
            .text_xs()
            .text_color(ink(0x445572))
            .child(div().min_w_0().flex_1().truncate().child(label));
        if !c.waiting.is_empty() {
            let count = c.waiting.len();
            let queue = match position {
                Some(i) => format!("{} {}/{count}", tr("等待控制电脑"), i + 1),
                None => format!("{} {count}", tr("排队中")),
            };
            bar = bar.child(queue);
        }
        if let Some(sid) = position
            .map(|i| &c.waiting[i].sid)
            .or(held.filter(|sid| selected(sid)))
        {
            let sid = sid.clone();
            bar = bar.child(
                control("control-cancel", tr("取消等待")).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.device.stopped.insert(sid.clone());
                        this.device.control.cancel(&sid);
                        cx.notify();
                    },
                )),
            );
        } else if let Some(sid) = c.owner.clone()
            && self.device.work.is_none()
        {
            bar = bar.child(
                control("control-stop", tr("停止电脑操作")).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if this.device.control.owns(&sid) {
                            this.device.stop_waiting();
                            this.device.stop_screen_turn(&sid, "");
                            let key = this.aliases.get(&sid).unwrap_or(&sid).clone();
                            this.stop_session(key);
                            cx.notify();
                        }
                    },
                )),
            );
        }
        Some(bar)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::mcp_transport::{Client, Transport};
    use crate::device_workspace::{Lifetime, Route};
    use crate::settings::ScreenMode;

    fn pending(out: &Sender, sid: &str) -> Waiter {
        let began = Instant::now();
        Waiter {
            sid: sid.into(),
            turn: None,
            deadline: began + WAIT,
            out: out.clone(),
            request: Request::Shell {
                id: json!(sid),
                exec: sid.into(),
                grant: sid.into(),
                start: None,
                began,
            },
        }
    }

    #[test]
    fn no_barging_or_replaying_input_after_a_handoff() {
        let (out, mut rx) = mpsc::unbounded_channel();
        let mut device = DeviceAccess::default();
        device.control.owner = Some("a".into());
        assert!(!device.control_busy("a"));
        device.control.enqueue(pending(&out, "b"));
        device.control.enqueue(pending(&out, "c"));
        assert!(!device.control.cancel_exec("c", "b"));
        assert!(device.control.cancel_exec("b", "b"));
        assert_eq!(rx.try_recv().unwrap().message["id"], "b");
        device.control.enqueue(pending(&out, "b"));
        device.finish_screen_turn("a", "stored-a");
        let now = Instant::now();
        assert!(device.control_busy("a"));
        assert!(device.control.next(now, true).is_none());
        assert_eq!(device.control.next(now, false).unwrap().sid, "c");
        assert!(device.control_busy("b"));
        assert!(!device.control_busy("c"));
        assert_eq!(
            device
                .control
                .next(now + Duration::from_secs(9), false)
                .unwrap()
                .sid,
            "b"
        );
        device.stop_waiting();
        assert!(device.stopped.contains("b"));
        assert!(!device.control_busy("a"));
        let mut late = pending(&out, "a");
        late.deadline = Instant::now();
        device.control.enqueue(late);
        assert!(device.control.waiting.is_empty());
        assert!(
            rx.try_recv().unwrap().message["error"]["message"]
                .as_str()
                .unwrap()
                .contains("expired")
        );
        assert!(!screen_command::safe_start(
            "lite-control start && lite-control click"
        ));
        assert!(!screen_command::safe_start(
            "cua-driver call type '{}' --socket /tmp/test"
        ));
        assert_eq!(
            screen_command::classify("jl.exe do 'read'"),
            screen_command::Kind::Other
        );
    }

    #[tokio::test]
    #[ignore = "uses the desktop's real singleton worker without attaching any user window"]
    async fn cli_to_mcp_handoff() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        crate::device_runtime::prepare(temp.path())?;
        let route = |sid| {
            Route::new(
                temp.path().join("lite-control.exe"),
                Uuid::new_v4(),
                sid,
                ScreenMode::Main,
            )
        };
        let a = route("a");
        let b = route("b");
        let turn_a = Lifetime::new(&a.label)?;
        let turn_b = Lifetime::new(&b.label)?;
        assert_eq!(a.run("status").await?["running"], false);
        let (out, _rx) = mpsc::unbounded_channel();
        let mut device = DeviceAccess::default();
        device.control.owner = Some("a".into());
        for _ in 0..2 {
            assert_eq!(a.run("start").await?["running"], true);
            assert_eq!(a.run("status").await?["display_active"], false);
        }
        let mut cmd = tokio::process::Command::new(&b.exe);
        b.configure(&mut cmd);
        cmd.arg("mcp");
        let mut mcp = Client::connect(Transport::pipe(cmd)?).await?;
        let busy = mcp.call("start", &json!({})).await?;
        assert!(
            busy["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("workspace_busy"),
            "{busy}"
        );
        assert_eq!(a.run("status").await?["running"], true);
        assert!(device.control_busy("b"));
        device.control.enqueue(pending(&out, "b"));
        device.end_screen_session("a", "stored-a");
        turn_a.end();
        assert_eq!(device.control.next(Instant::now(), false).unwrap().sid, "b");
        assert!(!device.control_busy("b"));
        for name in ["start", "start", "status", "finish"] {
            let reply = mcp.call(name, &json!({})).await?;
            assert_eq!(reply["isError"], false, "{reply}");
        }
        turn_b.end();
        drop(mcp);
        tokio::time::sleep(Duration::from_millis(350)).await;
        assert_eq!(a.run("status").await?["running"], false);
        Ok(())
    }
}
