use super::*;
use anyhow::{Context as _, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{collections::HashMap, process::Stdio};
use tokio::io::AsyncWriteExt;

#[path = "mcp_setup.rs"]
pub(in crate::app) mod setup;

pub(super) const VERSION: &str = "0.5.1";
pub(super) fn outdated(version: &str) -> bool {
    let parse = |s: &str| {
        s.split('.')
            .map(str::parse::<u32>)
            .collect::<Result<Vec<_>, _>>()
            .ok()
            .filter(|v| v.len() == 3)
    };
    matches!((parse(version),parse(VERSION)),(Some(current),Some(latest)) if current<latest)
}
const INSTALL: &str = include_str!("../scripts/desktop_mcp.py");
fn program(profile: &str, action: &str, cli: Option<std::path::PathBuf>) -> String {
    macro_rules! file {
        ($file:literal) => {
            include_str!(concat!(
                "../experiments/litecua-mcp-relay/litecua_relay/",
                $file
            ))
            .replace("\r\n", "\n")
        };
    }
    let body = json!({"profile":profile,"action":action,"cli":cli,"files":{
        "__init__.py":file!("__init__.py"),"plugin.yaml":file!("plugin.yaml"),"tools.json":file!("tools.json"),"wire.py":file!("wire.py")}});
    let data = STANDARD.encode(body.to_string());
    format!("{INSTALL}\nimport base64\nprint(deploy(json.loads(base64.b64decode('{data}'))))\n")
}

// Prefer the environment that owns the selected CLI. A desktop app may not
// inherit an activated shell, and a PATH entry can be a Python store shim.
fn installer_python(cli: &std::path::Path) -> std::path::PathBuf {
    let python = if cfg!(windows) { "python.exe" } else { "python3" };
    let Some(bin) = cli.parent() else { return python.into() };
    if let Some(root) = bin.parent()
        && root.join("pyvenv.cfg").is_file() && bin.join(python).is_file()
    {
        return bin.join(python);
    }
    #[cfg(windows)]
    if let Some(home) = dirs::data_local_dir().map(|p| p.join("hermes"))
        && bin == home.join("bin")
    {
        for env in [".venv", "venv"] {
            let path = home.join("hermes-agent").join(env).join("Scripts").join(python);
            if path.is_file() {
                return path;
            }
        }
        if let Ok(entries) = std::fs::read_dir(home.join("tools"))
            && let Some(path) = entries.flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with("python-3."))
                .map(|e| e.path().join(python))
                .filter(|p| p.is_file())
                .max()
        {
            return path;
        }
    }
    python.into()
}

async fn deploy(scope: Scope, action: &'static str) -> Result<bool> {
    let (mut cmd, cli) = if let Some(target) = scope.gateway.ssh_target() {
        (target.relay_installer(), None)
    } else {
        ensure!(scope.gateway.is_local(), "Requires a local or SSH gateway");
        let cli = crate::local_gateway::hermes_command().context("Hermes CLI")?;
        let mut c = tokio::process::Command::new(installer_python(&cli));
        #[cfg(windows)]
        c.creation_flags(0x08000000);
        c.args(["-I", "-X", "utf8", "-"]);
        (c, Some(cli))
    };
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    child
        .stdin
        .take()
        .context("Missing installer input")?
        .write_all(program(&scope.profile, action, cli).as_bytes())
        .await?;
    let result = child.wait_with_output().await?;
    ensure!(result.status.success(), "Installer failed");
    let state = String::from_utf8_lossy(&result.stdout);
    ensure!(
        matches!(
            state.trim(),
            "ready" | "installed" | "reload_required" | "removed"
        ),
        "Installer did not activate the plugin"
    );
    Ok(String::from_utf8_lossy(&result.stdout).trim() == "reload_required")
}

#[derive(Default)]
pub(in crate::app) struct Capabilities {
    pub setup: setup::Setup,
    pub enabled: bool,
    pub native: bool,
    pub peers: Vec<String>,
    pub active: String,
    pub transit: Option<u64>,
    pub recent: std::collections::VecDeque<(String, String)>,
    pub checked: HashMap<String, std::time::Instant>,
    pub requests: HashMap<String, String>,
    pub versions: HashMap<String, String>,
}
impl Desktop {
    pub(in crate::app) fn announce_desktop(&mut self, cx: &mut Context<Self>) {
        if !self.device.capabilities.enabled
            || self.device_mode() == crate::settings::DeviceMode::Off
        {
            return;
        }
        let profile = self.active_profile().to_string();
        if profile.is_empty() || profile == crate::pet::BRAIN_PROFILE {
            return;
        }
        let Some(out) = self.out.clone() else { return };
        let cap = &mut self.device.capabilities;
        if cap.active != profile {
            cap.active = profile.clone();
            cap.native = false;
            cap.peers.clear();
            cap.transit = None;
            cap.checked.remove(&profile);
        }
        if cap.setup.state(&profile) == Some(setup::State::Disabled) {
            return;
        }
        if cap
            .checked
            .get(&profile)
            .is_some_and(|when| when.elapsed() < Duration::from_secs(40))
        {
            return;
        }
        cap.checked
            .insert(profile.clone(), std::time::Instant::now());
        let id = format!("lite-presence-{}", uuid::Uuid::new_v4());
        cap.requests.retain(|_, p| p != &profile);
        cap.requests.insert(id.clone(), profile.clone());
        let label = std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .unwrap_or_else(|_| std::env::consts::OS.into());
        let identity = &self.device.relay.identity.name;
        let msg = json!({"jsonrpc":"2.0","id":id,"method":"plugin.litecua_relay.status","params":{
            "profile":profile,"connection":identity,"label":label,"os":std::env::consts::OS,
            "native":cfg!(windows) && self.device.host.as_ref().is_some_and(|h|h.engine.is_some())}});
        let _ = out.send(msg.into());
        let epoch = self.device.epoch;
        cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(41))
                .await;
            let _ = view.update(cx, |this, cx| {
                if this.device.epoch == epoch && this.active_profile() == profile {
                    this.announce_desktop(cx);
                }
            });
        })
        .detach();
    }
    pub(in crate::app) fn desktop_presence(&mut self, frame: &Value, cx: &mut Context<Self>) {
        let cap = &mut self.device.capabilities;
        let Some(profile) = cap
            .requests
            .remove(frame["id"].as_str().unwrap_or_default())
        else {
            return;
        };
        let r = &frame["result"];
        let version = r["version"].as_str().unwrap_or_default().to_string();
        cap.versions.insert(profile.clone(), version);
        if cap.setup.state(&profile) == Some(setup::State::Disabled) || profile != self.active_profile() {
            return;
        }
        let cap = &mut self.device.capabilities;
        cap.native = cfg!(windows) && r["protocol"] == 1 && r["windows"] == true;
        cap.transit = r["devices"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|v| v["name"] == self.device.relay.identity.name)
            .and_then(|v| v["transport_ms"].as_u64());
        cap.peers = r["devices"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|v| v["name"] != self.device.relay.identity.name)
            .filter_map(|v| v["label"].as_str().map(|s| s.chars().take(64).collect()))
            .collect();
        cx.notify();
    }
    pub(super) fn install_desktop_plugin(
        &mut self,
        action: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = &mut self.settings_view.mcp;
        if panel.busy() || !panel.local {
            return;
        }
        let Some(scope) = panel.scope.clone() else {
            return;
        };
        let host_key = scope.gateway.device_key().to_string();
        let profile = scope.profile.clone();
        self.device.capabilities.setup.invalidate(&profile);
        let jobs = self.runtime.clone();
        panel.notice = Some(tr("正在管理桌面 MCP 插件…").into());
        let job = cx.spawn_in(window, async move |view, cx| {
            let result = jobs
                .spawn(async move {
                    tokio::time::timeout(Duration::from_secs(240), deploy(scope, action)).await
                })
                .await;
            let _ = view.update_in(cx, |this, w, cx| {
                if this
                    .gateway
                    .as_ref()
                    .is_none_or(|g| g.device_key() != host_key)
                {
                    return;
                }
                if matches!(result, Ok(Ok(Ok(_)))) {
                    let set = this
                        .settings
                        .desktop_relay_disabled
                        .entry(host_key)
                        .or_default();
                    if action == "remove" {
                        set.insert(profile.clone());
                    } else {
                        set.remove(&profile);
                    }
                    this.persist(cx);
                }
                this.device.capabilities.setup.invalidate(&profile);
                let panel = &mut this.settings_view.mcp;
                panel.job = None;
                panel.notice = Some(
                    match result {
                        Ok(Ok(Ok(false))) => tr("操作完成。请在新会话中使用。"),
                        Ok(Ok(Ok(true))) => tr("插件已安装，等待网关重新加载。"),
                        _ => tr("请检查网关上的 Python 3、Hermes CLI 和插件目录权限。"),
                    }
                    .into(),
                );
                this.device.capabilities.checked.clear();
                this.refresh_mcp(w, cx);
                cx.notify();
            });
        });
        panel.job = Some((Op::List, job));
    }
}
