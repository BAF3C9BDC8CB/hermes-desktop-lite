//! Profile-scoped relay bootstrap over the already authenticated connection.
use super::{Scope, deploy, outdated};
use crate::{gateway::Outgoing, settings::DeviceMode};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot, watch};
use uuid::Uuid;
static INSTALL: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

const SOURCE: &str = "hejuntt1014/hermes-desktop-lite#experiments/litecua-mcp-relay/litecua_relay";
const REVISION: &str = "c23ab9453f08eb456932ae883d50a177e941c51e";
const NAME: &str = "litecua_relay";
type Replies = Arc<Mutex<HashMap<String, oneshot::Sender<Value>>>>;
type Output = mpsc::UnboundedSender<Outgoing>;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(in crate::app) enum State {
    Checking,
    Ready,
    Disabled,
    Review,
    Reload,
    Unsupported,
    Failed,
}
impl State {
    fn retry(self) -> Duration {
        Duration::from_secs(match self {
            Self::Failed => 90,
            Self::Reload => 120,
            Self::Ready => 300,
            Self::Disabled | Self::Review | Self::Unsupported => 900,
            Self::Checking => u64::MAX,
        })
    }
}

struct Entry {
    id: Uuid,
    state: State,
    // Keep a known state while refreshing so stale status RPCs cannot
    // temporarily re-enable a disabled plugin or delay an established chat.
    previous: Option<State>,
    since: Instant,
    ready: watch::Receiver<bool>,
    cancel: oneshot::Sender<()>,
}
#[derive(Default)]
pub(in crate::app) struct Setup {
    replies: Replies,
    entries: HashMap<String, Entry>,
}
impl Setup {
    pub(in crate::app) fn reply(&self, frame: Value) {
        if let Some(id) = frame["id"].as_str()
            && let Some(tx) = self.replies.lock().unwrap().remove(id)
        {
            let _ = tx.send(frame);
        }
    }
    pub(in crate::app) fn invalidate(&mut self, profile: &str) {
        if let Some(e) = self.entries.remove(profile) {
            let _ = e.cancel.send(());
        }
    }
    pub(in crate::app) fn pending(&self, profile: &str) -> Option<watch::Receiver<bool>> {
        self.entries
            .get(profile)
            .filter(|e| e.state == State::Checking && e.previous != Some(State::Ready))
            .map(|e| e.ready.clone())
    }
    pub(in crate::app) fn state(&self, profile: &str) -> Option<State> {
        self.entries
            .get(profile)
            .map(|e| match (e.state, e.previous) {
                (State::Checking, Some(previous @ (State::Ready | State::Disabled))) => previous,
                _ => e.state,
            })
    }
    fn due(&self, profile: &str) -> bool {
        self.entries
            .get(profile)
            .is_none_or(|e| e.since.elapsed() >= e.state.retry())
    }
}

struct Rpc {
    id: String,
    out: Output,
    replies: Replies,
}
impl Drop for Rpc {
    fn drop(&mut self) {
        self.replies.lock().unwrap().remove(&self.id);
    }
}
impl Rpc {
    async fn request(&mut self, method: &str, params: Value) -> Result<Value, State> {
        self.id = format!("lite-setup-{}", Uuid::new_v4());
        let (tx, rx) = oneshot::channel();
        self.replies.lock().unwrap().insert(self.id.clone(), tx);
        self.out
            .send(json!({"jsonrpc":"2.0","id":self.id,"method":method,"params":params}).into())
            .map_err(|_| State::Failed)?;
        let wait = if method == "plugins.manage" { 150 } else { 12 };
        let frame = tokio::time::timeout(Duration::from_secs(wait), rx)
            .await
            .map_err(|_| State::Failed)?
            .map_err(|_| State::Failed)?;
        if !frame["error"].is_null() {
            return Err(rpc_failure(&frame["error"]));
        }
        Ok(frame["result"].clone())
    }
    async fn status(&mut self, profile: &str) -> Result<Value, State> {
        self.request("plugin.litecua_relay.status", json!({"profile":profile}))
            .await
    }
}

fn rpc_failure(error: &Value) -> State {
    match error["code"].as_i64() {
        Some(-32601) => State::Unsupported,
        Some(4001)
            if matches!(
                error["message"].as_str(),
                Some(
                    "profile_unavailable"
                        | "profile_mismatch"
                        | "profile_starting"
                        | "runtime_retired"
                )
            ) =>
        {
            State::Failed
        }
        Some(4001 | 4019 | 4021 | 4403 | 5026) => State::Review,
        _ => State::Failed,
    }
}

fn install_result(frame: &Value) -> Result<bool, State> {
    if !frame["error"].is_null() {
        return Err(rpc_failure(&frame["error"]));
    }
    let r = &frame["result"];
    if ["scan_blocked", "consent_required", "held", "source_moved"]
        .iter()
        .any(|k| r[*k] == true)
    {
        return Err(State::Review);
    }
    if r["ok"] != true {
        // Git transport failures also come back as a successful JSON-RPC
        // envelope. Retry them without overriding gateway admission decisions.
        let error = r["error"].as_str().unwrap_or("").to_ascii_lowercase();
        return Err(
            if r["raced"] == true
                || [
                    "timeout",
                    "timed out",
                    "could not resolve",
                    "failed to connect",
                    "connection",
                    "temporarily",
                    "lock is busy",
                    "git clone",
                    "unable to access",
                    "unexpected eof",
                    "early eof",
                    "tls",
                    "http 5",
                ]
                .iter()
                .any(|s| error.contains(s))
            {
                State::Failed
            } else {
                State::Review
            },
        );
    }
    if r["enabled"] == false {
        return Err(State::Disabled);
    }
    Ok(r["restart_required"] == true)
}

fn disabled(config: &Value) -> bool {
    let plugins = &config["plugins"];
    plugins["disabled"]
        .as_array()
        .is_some_and(|v| v.iter().any(|x| x == NAME))
        || plugins["entries"][NAME]["settings"]["enabled"] == false
        || plugins["entries"][NAME]["enabled"] == false
}

// Only operate on an enabled, recognizable relay. A missing status method alone
// can mean disabled, a different version, or an unavailable gateway.
fn plan(
    roster: &Value,
    config: &Value,
    available: bool,
    local: bool,
) -> Result<&'static str, State> {
    let rows = roster["plugins"].as_array().ok_or(State::Failed)?;
    if !config.is_object() {
        return Err(State::Failed);
    }
    if disabled(config) {
        return Err(State::Disabled);
    }
    let item = rows.iter().find(|r| r["name"] == NAME || r["key"] == NAME);
    let Some(item) = item else {
        return if available {
            Err(State::Review)
        } else {
            Ok("install")
        };
    };
    if item["status"] != "enabled" {
        return Err(State::Disabled);
    }
    if !available {
        return Err(State::Reload);
    }
    if item["source"] != "user" || item["key"] != NAME {
        return Err(State::Review);
    }
    if !local && item["pinned_sha"].is_string() {
        return Err(State::Review);
    }
    Ok("update")
}
async fn ensure(scope: Scope, mut rpc: Rpc, automatic: bool) -> Result<Value, State> {
    let profile = &scope.profile;
    let status = rpc.status(profile).await;
    let available = match &status {
        Ok(v) if v["protocol"] == 1 => {
            v["version"]
                .as_str()
                .filter(|v| !v.is_empty())
                .ok_or(State::Review)?;
            true
        }
        Ok(_) => return Err(State::Review),
        Err(State::Unsupported) => false,
        Err(other) => return Err(*other),
    };
    let direct = scope.gateway.is_local() || scope.gateway.ssh_target().is_some();
    if let Ok(v) = status
        && (!automatic || !outdated(v["version"].as_str().unwrap_or_default()))
    {
        // A profile can disable a plugin before its previous RPC is unloaded.
        let config = scope
            .gateway
            .api(
                reqwest::Method::GET,
                "api/config",
                &[("profile", profile.clone())],
                None,
            )
            .await;
        if disabled(&config.map_err(|_| State::Failed)?) {
            return Err(State::Disabled);
        }
        return Ok(v);
    }
    if !automatic {
        return Err(State::Unsupported);
    }
    let _permit = INSTALL.acquire().await.map_err(|_| State::Failed)?;
    tokio::time::timeout(
        Duration::from_secs(210),
        install(&scope, &mut rpc, direct, available),
    )
    .await
    .unwrap_or(Err(State::Failed))
}

async fn install(
    scope: &Scope,
    rpc: &mut Rpc,
    direct: bool,
    available: bool,
) -> Result<Value, State> {
    let profile = &scope.profile;
    let roster = rpc
        .request("plugins.manage", json!({"profile":profile,"action":"list"}))
        .await?;
    let config = scope
        .gateway
        .api(
            reqwest::Method::GET,
            "api/config",
            &[("profile", profile.clone())],
            None,
        )
        .await
        .map_err(|_| State::Failed)?;
    let action = plan(&roster, &config, available, direct)?;
    let result = if direct {
        deploy(
            scope.clone(),
            if action == "install" {
                "ensure"
            } else {
                action
            },
        )
        .await
        .map_err(|_| State::Review)
    } else {
        let request = if action == "install" {
            json!({"profile":profile,"action":"install","identifier":SOURCE,"ref":REVISION,"enable":true})
        } else {
            json!({"profile":profile,"action":"update","name":NAME})
        };
        scope
            .gateway
            .manage_desktop_plugin(request)
            .await
            .map_err(|_| State::Failed)
            .and_then(|frame| install_result(&frame))
    };
    if result == Err(State::Disabled) {
        return Err(State::Disabled);
    }
    // A concurrent install from a second desktop can have won the race.
    for ms in [0, 500, 1500] {
        if ms > 0 {
            tokio::time::sleep(Duration::from_millis(ms)).await;
        }
        if let Ok(v) = rpc.status(profile).await
            && v["protocol"] == 1
            && v["version"]
                .as_str()
                .is_some_and(|version| !outdated(version))
        {
            return Ok(v);
        }
    }
    Err(result.err().unwrap_or(State::Reload))
}
impl super::Desktop {
    pub(in crate::app) fn sync_desktop_profiles(&mut self, cx: &mut gpui::Context<Self>) {
        if self.device_mode() == DeviceMode::Off || self.out.is_none() {
            return;
        }
        let names = self
            .profiles
            .entries
            .iter()
            .map(|e| e.name.clone())
            .collect::<Vec<_>>();
        let current = self.active_profile().to_owned();
        self.sync_profile_skill(&current, cx);
        for name in names {
            if name != current {
                self.sync_profile_skill(&name, cx);
            }
        }
    }
    pub(in crate::app) fn ensure_desktop_relay(
        &mut self,
        profile: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        if profile.is_empty()
            || profile == crate::pet::BRAIN_PROFILE
            || self.device_mode() == DeviceMode::Off
            || !self.device.capabilities.enabled
            || !self.device.capabilities.setup.due(profile)
            || (self.settings_view.mcp.busy()
                && self
                    .settings_view
                    .mcp
                    .scope
                    .as_ref()
                    .is_some_and(|s| s.local && s.profile == profile))
        {
            return;
        }
        let (Some(gateway), Some(out)) = (self.gateway.clone(), self.out.clone()) else {
            return;
        };
        let automatic = !self
            .settings
            .desktop_relay_disabled
            .get(gateway.device_key())
            .is_some_and(|set| set.contains(profile));
        let profile = profile.to_owned();
        let scope = Scope {
            gateway,
            profile: profile.clone(),
            local: true,
        };
        let setup = &mut self.device.capabilities.setup;
        let rpc = Rpc {
            id: String::new(),
            out,
            replies: setup.replies.clone(),
        };
        let id = Uuid::new_v4();
        let (cancel, mut stopped) = oneshot::channel();
        let (signal, ready) = watch::channel(false);
        let previous = setup.state(&profile);
        setup.entries.insert(
            profile.clone(),
            Entry {
                id,
                state: State::Checking,
                previous,
                since: Instant::now(),
                ready,
                cancel,
            },
        );
        let job = self.runtime.spawn(async move {
            tokio::select! {
                biased;
                _ = &mut stopped => None,
                result = ensure(scope, rpc, automatic) => Some(result),
            }
        });
        cx.spawn(async move |view, cx| {
            let result = job.await.ok().flatten().unwrap_or(Err(State::Failed));
            let _ = view.update(cx, |this, cx| {
                let cap = &mut this.device.capabilities;
                let Some(entry) = cap.setup.entries.get_mut(&profile).filter(|e| e.id == id) else {
                    return;
                };
                entry.since = Instant::now();
                entry.state = match &result {
                    Err(_) if entry.previous == Some(State::Disabled) => State::Disabled,
                    Err(state) => *state,
                    Ok(_) => State::Ready,
                };
                if entry.state == State::Disabled && cap.active == profile {
                    cap.native = false;
                    cap.peers.clear();
                }
                if let Ok(data) = result {
                    cap.versions.insert(
                        profile.clone(),
                        data["version"].as_str().unwrap_or_default().to_owned(),
                    );
                    let panel = &mut this.settings_view.mcp;
                    if panel
                        .scope
                        .as_ref()
                        .is_some_and(|s| s.local && s.profile == profile)
                    {
                        panel.relay_ready = Some(true);
                        panel.probe_id = None;
                        panel.native_tools = data["windows"] == true;
                        panel.relay_version =
                            data["version"].as_str().unwrap_or_default().to_string();
                    }
                    if this.active_profile() == profile {
                        this.device.capabilities.checked.remove(&profile);
                        this.announce_desktop(cx);
                    }
                }
                cx.notify();
            });
            signal.send_replace(true);
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_missing_and_allowed_profiles_are_bootstrapped() {
        let empty = json!({"plugins":[]});
        let off = json!({"plugins":{"disabled":[NAME]}});
        for local in [false, true] {
            assert_eq!(plan(&empty, &json!({}), false, local), Ok("install"));
            assert_eq!(plan(&empty, &off, false, local), Err(State::Disabled));
            let pending = json!({"plugins":[{"name":NAME,"status":"enabled"}]});
            assert_eq!(plan(&pending, &json!({}), false, local), Err(State::Reload));
        }
    }
    #[test]
    fn retry_download_errors_but_respect_review_and_gateway_disables() {
        let mut reply = json!({"result":{"ok":false,"error":"git clone timed out"}});
        assert_eq!(install_result(&reply), Err(State::Failed));
        reply["result"]["scan_blocked"] = json!(true);
        assert_eq!(install_result(&reply), Err(State::Review));
        reply["result"] = json!({"ok":true,"enabled":false});
        assert_eq!(install_result(&reply), Err(State::Disabled));
    }
}
