//! Local Windows control channel. The gateway adapter shares the local control engine.
//! Preview frames go directly to the local renderer, never through device.exec.
use crate::{
    device_host::{Host, shell_path},
    settings::ScreenMode,
};
use anyhow::{Result, ensure};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{path::PathBuf, process::Stdio, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Command,
    sync::mpsc,
};
use uuid::Uuid;

pub(crate) struct PreviewStyle {
    colors: [u32; 8],
    wallpaper: Option<Arc<gpui::RenderImage>>,
    opacity: u8,
}

impl PreviewStyle {
    pub(crate) fn new(wallpaper: Option<Arc<gpui::RenderImage>>, opacity: u8) -> Self {
        let p = crate::theme::control_palette();
        Self {
            colors: [
                p.chrome,
                p.foreground,
                p.muted,
                p.line,
                p.selection,
                p.positive,
                p.warning,
                p.danger,
            ],
            wallpaper,
            opacity,
        }
    }

    // Sample only a small color wash for the window chrome. No file paths or
    // background images are written to disk or sent to the gateway.
    fn tint(&self) -> Option<Vec<u8>> {
        let picture = self.wallpaper.as_ref()?;
        let size = picture.size(0);
        let (w, h) = (size.width.0 as usize, size.height.0 as usize);
        let source = picture.as_bytes(0)?;
        if w == 0 || h == 0 || source.len() < 4 * w * h || self.opacity == 0 {
            return None;
        }
        let mut pixels = Vec::with_capacity(96 * 54 * 4);
        for y in 0..54 {
            for x in 0..96 {
                let offset = (y * h / 54 * w + x * w / 96) * 4;
                pixels.extend_from_slice(&source[offset..offset + 3]);
                pixels.push((source[offset + 3] as u32 * self.opacity as u32 / 160) as u8);
            }
        }
        Some(pixels)
    }
}


pub(crate) fn driver_installed() -> bool {
    use winreg::{RegKey, enums::HKEY_LOCAL_MACHINE};
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SOFTWARE\HermesDesktopLite\WorkDisplay")
        .and_then(|key| key.get_value::<String, _>("Instance"))
        .is_ok_and(|id| !id.is_empty())
}

pub(crate) async fn close_idle_display() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CMONITORS};
    // Windows 10 sometimes reattaches an empty virtual monitor at login.
    // The helper verifies ownership, layout, windows and the worker mutex.
    if !cfg!(feature = "litedisplay") && driver_installed() && unsafe { GetSystemMetrics(SM_CMONITORS) } > 1 {
        let _ = driver_command("--close-idle-display").await;
    }
}

async fn driver_command(action: &str) -> Result<std::process::Output> {
    let dir = crate::device_runtime::directory()
        .ok_or_else(|| anyhow::anyhow!("No local runtime directory"))?;
    let exe = dir.join("lite-control.exe");
    tokio::task::spawn_blocking(move || crate::device_runtime::prepare(&dir)).await??;
    let output = Command::new(exe)
        .arg(action)
        .creation_flags(0x0800_0000)
        .env("DOTNET_DISABLE_GUI_ERRORS", "1")
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output();
    let timeout = if action == "diagnose" { 15 } else { 180 };
    Ok(tokio::time::timeout(Duration::from_secs(timeout), output).await??)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DisplayAction {
    Diagnose,
    Restart,
    Repair,
}

pub(crate) async fn display_report(action: DisplayAction) -> Result<Value> {
    let result = driver_command(match action {
        DisplayAction::Diagnose => "diagnose",
        DisplayAction::Restart => "driver-restart",
        DisplayAction::Repair => "driver-repair",
    })
    .await?;
    let mut reply: Value = serde_json::from_slice(&result.stdout)?;
    ensure!(
        result.status.success() && reply["ok"] == true && reply["diagnostic"]["state"].is_string(),
        "Display check failed"
    );
    Ok(reply["diagnostic"].take())
}

pub(crate) async fn manage_driver(remove: bool) -> Result<()> {
    let result = driver_command(if remove {
        "driver-uninstall"
    } else {
        "driver-install"
    })
    .await?;
    ensure!(
        result.status.success() && driver_installed() != remove,
        "Work display operation failed"
    );
    Ok(())
}

// A manual-reset event belongs to exactly one compact-panel lifetime. It
// also reaches a busy worker when the command pipe or the viewer has closed.
pub(crate) struct Lifetime(
    std::os::windows::io::OwnedHandle,
    std::os::windows::io::OwnedHandle,
);

impl Lifetime {
    pub(crate) fn new(label: &str) -> Result<Self> {
        Ok(Self(
            Self::event(label, "End", false)?,
            Self::event(label, "Closed", true)?,
        ))
    }
    fn event(label: &str, kind: &str, ready: bool) -> Result<std::os::windows::io::OwnedHandle> {
        use std::os::windows::io::{FromRawHandle, OwnedHandle};
        use windows_sys::Win32::System::Threading::CreateEventW;
        let name: Vec<u16> = format!(r"Local\HermesLite-{kind}-{label}")
            .encode_utf16()
            .chain([0])
            .collect();
        let raw = unsafe { CreateEventW(std::ptr::null(), 1, ready as i32, name.as_ptr()) };
        if raw.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
    }
    pub(crate) fn display_closed(&self) -> bool {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::{
            Foundation::WAIT_OBJECT_0, System::Threading::WaitForSingleObject,
        };
        unsafe { WaitForSingleObject(self.1.as_raw_handle(), 0) == WAIT_OBJECT_0 }
    }
    pub(crate) fn end(&self) {
        use std::os::windows::io::AsRawHandle;
        unsafe {
            windows_sys::Win32::System::Threading::SetEvent(self.0.as_raw_handle());
        }
    }
}

#[derive(Clone)]
pub(crate) struct Route {
    pub(crate) label: String,
    pub(crate) exe: PathBuf,
    mode: ScreenMode,
}

/// Keep the same turn when a main-screen CLI client opens a work display.
pub(crate) struct MainControl {
    route: Route,
    lifetime: Arc<Lifetime>,
    observing: bool,
}

impl MainControl {
    pub(crate) fn new(host: &Host, session: &str) -> Result<Self> {
        let route = Route::new(host.control(), Uuid::new_v4(), session, ScreenMode::Main);
        Self::for_route(route)
    }

    fn for_route(route: Route) -> Result<Self> {
        let lifetime = Arc::new(Lifetime::new(&route.label)?);
        Ok(Self {
            route,
            lifetime,
            observing: false,
        })
    }

    pub(crate) fn route(&self) -> Route {
        self.route.clone()
    }

    pub(crate) fn observe_once(&mut self) -> Option<std::sync::Weak<Lifetime>> {
        if self.observing {
            return None;
        }
        self.observing = true;
        Some(Arc::downgrade(&self.lifetime))
    }

    pub(crate) fn owns_display(&self, lifetime: &Arc<Lifetime>) -> bool {
        Arc::ptr_eq(&self.lifetime, lifetime) && !lifetime.display_closed()
    }

    pub(crate) fn into_workspace(self) -> (Route, Arc<Lifetime>) {
        (self.route, self.lifetime)
    }
}

impl Drop for Lifetime {
    fn drop(&mut self) {
        self.end();
    }
}

impl Route {
    pub(crate) fn new(exe: PathBuf, epoch: Uuid, owner: &str, mode: ScreenMode) -> Self {
        Self {
            label: session_label(epoch, owner),
            exe,
            mode,
        }
    }

    pub(crate) fn configure(&self, cmd: &mut Command) {
        cmd.env("LITE_CONTROL_SESSION", &self.label)
            .env("LITE_CONTROL_SCOPED", "1")
            .env("LITE_CONTROL_PARENT", std::process::id().to_string())
            .env("LITE_CONTROL_BIN", shell_path(&self.exe))
            .env(
                "LITE_CONTROL_MODE",
                match self.mode {
                    ScreenMode::Work => "work",
                    ScreenMode::Smart => "smart",
                    ScreenMode::Main => "main",
                },
            )
            .env("DOTNET_DISABLE_GUI_ERRORS", "1");
    }

    fn helper(&self) -> Command {
        let mut cmd = Command::new(&self.exe);
        cmd.creation_flags(0x0800_0000)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::piped())
            .kill_on_drop(true);
        self.configure(&mut cmd);
        cmd.env("LITE_CONTROL_OPERATOR", "1");
        cmd
    }

    pub(crate) async fn run(&self, verb: &str) -> Result<Value> {
        let mut cmd = self.helper();
        cmd.arg(verb);
        let out = tokio::time::timeout(Duration::from_secs(160), cmd.output()).await??;
        let v: Value = serde_json::from_slice(&out.stdout)?;
        ensure!(
            v["ok"] == true,
            "{}",
            v["error"].as_str().unwrap_or("Work screen unavailable")
        );
        Ok(v)
    }

    pub(crate) async fn task_report(&self, id: &str) -> Result<Value> {
        loop {
            let mut cmd = self.helper();
            cmd.args(["task", "--task-id", id, "--operation", "wait", "--wait-ms", "12000"]);
            let out = tokio::time::timeout(Duration::from_secs(16), cmd.output()).await??;
            let v: Value = serde_json::from_slice(&out.stdout)?;
            ensure!(v["ok"] == true && v["task_id"] == id, "Task unavailable");
            if v.get("result").is_some() {
                return Ok(v);
            }
        }
    }

    pub(crate) async fn watch(
        &self,
        host: Arc<Host>,
        preview: bool,
        bounds: Option<[i32; 4]>,
        style: PreviewStyle,
        question: Option<String>,
        output: mpsc::Sender<Event>,
    ) -> Result<()> {
        host.prepare().await?;
        let mut cmd = self.helper();
        cmd.args([
            "--lite-watch",
            &self.label,
            if preview { "preview" } else { "quiet" },
        ]);
        cmd.env(
            "LITE_PREVIEW_LANG",
            if crate::i18n::is_english() {
                "en"
            } else {
                "zh"
            },
        );
        if let Some(rect) = bounds {
            cmd.env("LITE_PREVIEW_RECT", serde_json::to_string(&rect)?);
        } else {
            cmd.env_remove("LITE_PREVIEW_RECT");
        }
        if let Some(text) = question {
            cmd.env(
                "LITE_PREVIEW_QUESTION",
                text.replace('\0', "").chars().take(240).collect::<String>(),
            );
        } else {
            cmd.env_remove("LITE_PREVIEW_QUESTION");
        }
        cmd.env("LITE_PREVIEW_COLORS", serde_json::to_string(&style.colors)?);
        let tint = if preview { style.tint() } else { None };
        drop(style);
        if tint.is_some() {
            cmd.stdin(Stdio::piped()).env("LITE_PREVIEW_TINT", "1");
        } else {
            cmd.env_remove("LITE_PREVIEW_TINT");
        }
        let mut child = cmd.spawn()?;
        if let (Some(mut stdin), Some(pixels)) = (child.stdin.take(), tint) {
            use tokio::io::AsyncWriteExt;
            stdin.write_all(&pixels).await?;
        }
        let mut lines = BufReader::new(
            child
                .stdout
                .take()
                .ok_or_else(|| anyhow::anyhow!("No work screen stream"))?,
        )
        .lines();
        loop {
            let line = tokio::select! {
                _=output.closed()=>return Ok(()),
                line=lines.next_line()=>line?,
            };
            let Some(line) = line else {
                anyhow::bail!("Work screen viewer closed")
            };
            let event = match line.as_str() {
                "preview ready" => continue,
                "preview hide" => Event::Hide,
                "preview stop" => Event::Action("stop"),
                "preview pause" => Event::Action("pause"),
                "preview resume" => Event::Action("resume"),
                "preview complete-assist" => Event::Action("complete-assist"),
                "preview takeback" => Event::Action("takeback"),
                other => match other.strip_prefix("preview bounds ") {
                    Some(rect) => Event::Bounds(serde_json::from_str(rect)?),
                    None => Event::Status(serde_json::from_str(other)?),
                },
            };
            if output.send(event).await.is_err() {
                return Ok(());
            }
        }
    }
}

pub(crate) enum Event {
    Action(&'static str),
    Bounds([i32; 4]),
    Hide,
    Status(Value),
    Unavailable,
}

fn session_label(epoch: Uuid, owner: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(epoch.as_bytes());
    hash.update(owner.as_bytes());
    format!(
        "lite-{}",
        hash.finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn main_display_transfers_once_and_keeps_its_turn_alive() {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::{
            Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
            System::Threading::{ResetEvent, WaitForSingleObject},
        };
        let main = || MainControl::for_route(Route {
            label: session_label(Uuid::new_v4(), "chat"),
            exe: PathBuf::new(),
            mode: ScreenMode::Main,
        }).unwrap();
        let mut control = main();
        let label = control.route().label;
        let end = Lifetime::event(&label, "End", false).unwrap();
        let closed = Lifetime::event(&label, "Closed", true).unwrap();
        let observer = control.observe_once().unwrap();
        assert!(control.observe_once().is_none());
        let lifetime = observer.upgrade().unwrap();
        assert!(!control.owns_display(&lifetime));
        unsafe { ResetEvent(closed.as_raw_handle()) };
        assert!(control.owns_display(&lifetime));
        assert!(!main().owns_display(&lifetime));
        drop(lifetime);
        let (route, workspace) = control.into_workspace();
        assert_eq!(route.label, label);
        let state = || unsafe { WaitForSingleObject(end.as_raw_handle(), 0) };
        assert_eq!(state(), WAIT_TIMEOUT);
        drop(workspace);
        assert_eq!(state(), WAIT_OBJECT_0);
        assert!(observer.upgrade().is_none());
    }

    #[test]
    fn ending_one_turn_does_not_end_the_next() {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::{
            Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
            System::Threading::WaitForSingleObject,
        };
        let first = Lifetime::new(&session_label(Uuid::new_v4(), "chat")).unwrap();
        let second = Lifetime::new(&session_label(Uuid::new_v4(), "chat")).unwrap();
        let state = |turn: &Lifetime| unsafe { WaitForSingleObject(turn.0.as_raw_handle(), 0) };
        assert_eq!(state(&first), WAIT_TIMEOUT);
        assert!(first.display_closed());
        unsafe {
            windows_sys::Win32::System::Threading::ResetEvent(first.1.as_raw_handle());
        }
        first.end();
        assert!(!first.display_closed());
        assert!(second.display_closed());
        unsafe {
            windows_sys::Win32::System::Threading::SetEvent(first.1.as_raw_handle());
        }
        assert!(first.display_closed());
        assert_eq!(state(&first), WAIT_OBJECT_0);
        assert_eq!(state(&first), WAIT_OBJECT_0);
        assert_eq!(state(&second), WAIT_TIMEOUT);
    }

    #[test]
    fn session_bound_across_calls_and_rotated_on_reconnect() {
        let epoch = Uuid::new_v4();
        let label = session_label(epoch, "chat");
        assert_eq!(label, session_label(epoch, "chat"));
        assert_ne!(label, session_label(epoch, "other"));
        assert_ne!(label, session_label(Uuid::new_v4(), "chat"));
        assert!(label.len() <= 72);
    }
}
