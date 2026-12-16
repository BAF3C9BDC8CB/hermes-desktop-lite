//! Computer use on Linux and macOS through LiteCUA.
//!
//! LiteCUA speaks the same cua-driver command line as the Windows engine, so
//! the gateway path is shared. This module adds what differs on these
//! platforms: the control mode for each call, the Linux work display for the
//! agent's shell, and a small live preview window drawn by Lite.
use super::*;
use crate::{
    app::settings_view::{segments, setting_row},
    app::view::svg_symbol,
    icons,
    settings::{ScreenMode, WorkPreferences},
    style::{INK, MUTED},
};
use gpui::{
    AnyWindowHandle, App, Bounds, Div, Entity, WeakEntity, WindowBackgroundAppearance, WindowBounds,
    WindowKind, WindowOptions, point, size,
};
use gpui_component::{Root, Sizable, switch::Switch, tooltip::Tooltip};
use std::path::{Path, PathBuf};

const PREVIEW_W: f32 = 392.;
/// The main-screen panel: the control notice and the stop button.
const PANEL_W: f32 = 400.;
const BAR_H: f32 = 30.;
const FRAME_MAX: u32 = 720;

/// One chat's binding, resolved before its command runs.
pub(super) struct Pending {
    engine: PathBuf,
    mode: ScreenMode,
    session: String,
}

impl Pending {
    fn mode_label(&self) -> &'static str {
        match self.mode {
            ScreenMode::Main => "main",
            ScreenMode::Smart => "smart",
            ScreenMode::Work => "work",
        }
    }

    /// Open the Linux work display when the chat may only use it, so programs
    /// the agent starts from its shell appear there and not on the user's screen.
    pub(super) async fn resolve(self) -> anyhow::Result<device_exec::Binding> {
        let mut display = Vec::new();
        if cfg!(target_os = "linux") && self.mode == ScreenMode::Work {
            let out = tokio::process::Command::new(&self.engine)
                .args(["display", "open"])
                .env("HERMES_LITE_OWNER", std::process::id().to_string())
                .stdin(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .output()
                .await?;
            let reply: Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
            anyhow::ensure!(
                reply["ok"] == true,
                "Work screen unavailable: {}",
                reply["message"].as_str().unwrap_or("the engine did not open it")
            );
            if let Some(env) = reply["env"].as_object() {
                display = env
                    .iter()
                    .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                    .filter(|(k, _)| k == "DISPLAY" || k == "XAUTHORITY")
                    .collect();
            }
        }
        Ok(device_exec::Binding {
            mode: self.mode_label(),
            session: self.session,
            display,
        })
    }
}

#[derive(Default)]
pub(super) struct UnixWork {
    preview: Option<AnyWindowHandle>,
    view: Option<WeakEntity<Preview>>,
    /// Chats whose preview the user closed. It stays closed for that chat.
    dismissed: std::collections::HashSet<String>,
    /// Chats the user stopped. The engine refuses their input until the user
    /// sends the chat a new message.
    stopped: std::collections::HashSet<String>,
}

impl Desktop {
    /// The binding for a device command, when LiteCUA is the engine.
    /// Plain shell commands get one too in work mode, because a program they
    /// start must open on the work screen.
    pub(super) fn unix_binding(&self, session: &str, command: &str, host: &Host) -> Option<Pending> {
        let engine = host.litecua()?.to_owned();
        let mode = self.work_prefs().mode;
        let screen = screen_command::classify(command) != screen_command::Kind::Other;
        (screen || mode == ScreenMode::Work).then(|| Pending { engine, mode, session: session.to_owned() })
    }

    /// Show the live preview while a chat controls the work screen.
    pub(super) fn unix_screen_call(&mut self, session: &str, command: &str, cx: &mut Context<Self>) {
        let prefs = self.work_prefs();
        // On the main screen the panel always shows while the agent acts, as
        // the notice does on Windows: it carries the stop button and Esc.
        let compact = prefs.mode == ScreenMode::Main;
        if !compact && !prefs.preview {
            return;
        }
        if screen_command::classify(command) != screen_command::Kind::Control {
            return;
        }
        let Some(engine) = self.device.host.as_ref().and_then(|h| h.litecua()).map(Path::to_owned) else {
            return;
        };
        if self.device.unix.preview.is_some() || self.device.unix.dismissed.contains(session) {
            return;
        }
        self.open_unix_preview(engine, session.to_owned(), compact, cx);
    }

    fn open_unix_preview(&mut self, engine: PathBuf, owner: String, compact: bool, cx: &mut Context<Self>) {
        let panel = if crate::i18n::is_english() { PANEL_W + 70. } else { PANEL_W };
        let (width, height) = if compact { (panel, BAR_H + 2.) } else { (PREVIEW_W, PREVIEW_W * 10. / 16. + BAR_H + 2.) };
        let origin = cx
            .primary_display()
            .map(|d| {
                let b = d.bounds();
                if compact {
                    // Top centre, where the Windows notice sits.
                    point(b.origin.x + (b.size.width - px(width)) / 2., b.origin.y + px(40.))
                } else {
                    point(
                        b.origin.x + b.size.width - px(width + 24.),
                        b.origin.y + b.size.height - px(height + 64.),
                    )
                }
            })
            .unwrap_or(point(px(80.), px(80.)));
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(origin, size(px(width), px(height))))),
            titlebar: None,
            focus: false,
            show: true,
            kind: WindowKind::PopUp,
            is_movable: true,
            is_resizable: false,
            is_minimizable: false,
            window_background: WindowBackgroundAppearance::Transparent,
            #[cfg(target_os = "linux")]
            window_decorations: Some(gpui::WindowDecorations::Client),
            #[cfg(target_os = "linux")]
            app_id: Some("io.github.hejuntt1014.hermes-desktop-lite".into()),
            ..Default::default()
        };
        let desktop = cx.entity().downgrade();
        App::defer(cx, move |cx| {
            let mut created: Option<Entity<Preview>> = None;
            let result = cx.open_window(options, |window, cx| {
                let entity = cx.new(|_| Preview::new(engine, owner.clone(), compact, desktop.clone()));
                created = Some(entity.clone());
                cx.new(|cx| Root::new(entity, window, cx).bg(gpui::transparent_black()))
            });
            let Ok(handle) = result else { return };
            let Some(entity) = created else { return };
            let weak = entity.downgrade();
            let _ = desktop.update(cx, |this, _| {
                this.device.unix.preview = Some(handle.into());
                this.device.unix.view = Some(weak.clone());
            });
            Preview::start(entity, cx);
        });
    }

    pub(super) fn close_unix_preview(&mut self, cx: &mut Context<Self>) {
        self.device.unix.view = None;
        if let Some(handle) = self.device.unix.preview.take() {
            // The preview's own buttons land here while its window is being
            // updated, so remove it once that update is over.
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            });
        }
    }

    fn unix_preview_closed(&mut self, owner: &str, by_user: bool, cx: &mut Context<Self>) {
        if by_user {
            self.device.unix.dismissed.insert(owner.to_owned());
        }
        self.close_unix_preview(cx);
    }

    /// Stop from the preview: the engine refuses further input and the chat's
    /// turn ends, as with the Windows stop button.
    fn unix_stop(&mut self, owner: String, cx: &mut Context<Self>) {
        self.device.unix.stopped.insert(owner.clone());
        for call in self.device.running.values_mut().filter(|c| c.session == owner) {
            if let Some(cancel) = call.cancel.take() {
                let _ = cancel.send(());
            }
        }
        let key = self
            .sessions
            .iter()
            .find(|(key, s)| **key == owner || s.runtime == owner)
            .map(|(k, _)| k.clone());
        if let Some(key) = key {
            self.stop_session(key);
        }
        cx.notify();
    }

    /// The stored key of the chat a device session belongs to.
    fn unix_session_key(&self, owner: &str) -> Option<String> {
        if let Some(key) = self.aliases.get(owner) {
            return Some(key.clone());
        }
        self.sessions.iter().find(|(key, s)| *key == owner || s.runtime == owner).map(|(k, _)| k.clone())
    }

    /// Whether the chat's turn is still going.
    fn unix_turn_active(&self, owner: &str) -> bool {
        self.unix_session_key(owner)
            .and_then(|key| self.sessions.get(&key))
            .is_some_and(|s| s.running || s.submitting)
    }

    /// A new message from the user lifts their stop for that chat, as a new
    /// turn does on Windows.
    pub(in crate::app) fn unix_resume_chat(&mut self, key: &str) {
        let owners: Vec<String> = self
            .device
            .unix
            .stopped
            .iter()
            .filter(|owner| self.unix_session_key(owner).as_deref() == Some(key))
            .cloned()
            .collect();
        let Some(engine) = self.device.host.as_ref().and_then(|h| h.litecua()).map(Path::to_owned) else {
            return;
        };
        for owner in owners {
            self.device.unix.stopped.remove(&owner);
            self.device.unix.dismissed.remove(&owner);
            let engine = engine.clone();
            std::thread::spawn(move || {
                let _ = Preview::command(&engine).args(["control", "resume", &owner]).output();
            });
        }
    }

    pub(in crate::app) fn unix_work_preferences(&self, cx: &mut Context<Self>) -> Option<Div> {
        self.device.host.as_ref()?.litecua()?;
        let prefs = self.work_prefs();
        let mode = segments(
            "work-screen-mode",
            [
                (ScreenMode::Main, tr("主屏")),
                (ScreenMode::Smart, tr("智能调度")),
                (ScreenMode::Work, tr("仅工作屏")),
            ],
            prefs.mode,
            |this, mode, _, cx| this.set_unix_work_pref(|p| p.mode = mode, cx),
            cx,
        );
        let note = if cfg!(target_os = "macos") {
            tr("主屏也在后台操作，不抢鼠标和焦点。工作屏把窗口放到虚拟显示器，不用最小化。")
        } else {
            tr("主屏用独立的第二指针，不抢你的鼠标和焦点。仅工作屏会在独立显示上运行程序。")
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(setting_row(tr("控制方式"), Some(note), mode))
                .child(setting_row(
                    tr("实时预览"),
                    Some(tr("工作屏开启时，在主屏显示独立预览窗")),
                    Switch::new("work-preview")
                        .small()
                        .checked(prefs.preview)
                        .on_click(cx.listener(|this, b: &bool, _, cx| {
                            this.set_unix_work_pref(|p| p.preview = *b, cx)
                        })),
                )),
        )
    }

    fn set_unix_work_pref(&mut self, change: impl FnOnce(&mut WorkPreferences), cx: &mut Context<Self>) {
        let Some(g) = &self.gateway else { return };
        let prefs = self.settings.work_screens.entry(g.device_key().to_owned()).or_default();
        let before = *prefs;
        change(prefs);
        let after = *prefs;
        self.persist(cx);
        if before.mode != after.mode {
            self.device.unix.dismissed.clear();
            self.close_unix_preview(cx);
            self.device_connected(true);
        } else if before.preview && !after.preview {
            self.close_unix_preview(cx);
        }
        cx.notify();
    }
}

/// The preview window: the engine's current frame and three buttons.
pub(super) struct Preview {
    engine: PathBuf,
    owner: String,
    /// The main-screen panel: no picture, the control notice and Esc.
    compact: bool,
    desktop: WeakEntity<Desktop>,
    file: Option<PathBuf>,
    frame: Option<Arc<gpui::Image>>,
    status: Value,
    busy: bool,
    escape: Escape,
    watcher: Option<Arc<std::sync::Mutex<std::process::Child>>>,
}

/// The Esc watch on the real keyboard.
#[derive(Clone, PartialEq)]
enum Escape {
    Off,
    Watching,
    /// The system did not allow it (macOS asks for Input Monitoring).
    Unavailable(String),
}

/// A folder only this user can read, for the preview frames.
fn private_dir() -> Option<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let base = dirs::runtime_dir().or_else(dirs::data_local_dir)?;
    let dir = base.join("hermes-desktop-lite");
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir).ok()?;
    let meta = std::fs::symlink_metadata(&dir).ok()?;
    if !meta.is_dir() {
        return None;
    }
    if meta.permissions().mode() & 0o077 != 0 {
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).ok()?;
    }
    Some(dir)
}

impl Preview {
    fn new(engine: PathBuf, owner: String, compact: bool, desktop: WeakEntity<Desktop>) -> Self {
        let file = (!compact)
            .then(private_dir)
            .flatten()
            .map(|dir| dir.join(format!("preview-{}.png", std::process::id())));
        Self {
            engine,
            owner,
            compact,
            desktop,
            file,
            frame: None,
            status: Value::Null,
            busy: false,
            escape: Escape::Off,
            watcher: None,
        }
    }

    /// Watch the real keyboard for Esc while the panel shows. Keys the agent
    /// sends do not count; the engine filters them out.
    fn watch_escape(entity: &Entity<Self>, cx: &mut App) {
        let (engine, running) = entity.read_with(cx, |p, _| (p.engine.clone(), p.watcher.is_some()));
        if running {
            return;
        }
        let Ok(child) = Self::command(&engine).arg("watch-escape").stdout(std::process::Stdio::piped()).spawn() else {
            return;
        };
        let child = Arc::new(std::sync::Mutex::new(child));
        entity.update(cx, |p, cx| {
            p.watcher = Some(child.clone());
            p.escape = Escape::Watching;
            cx.notify();
        });
        let weak = entity.downgrade();
        cx.spawn(async move |cx| {
            let reply = loop {
                cx.background_executor().timer(Duration::from_millis(120)).await;
                let mut guard = match child.lock() {
                    Ok(g) => g,
                    Err(_) => return,
                };
                match guard.try_wait() {
                    Ok(None) => continue,
                    Ok(Some(_)) => {
                        let mut out = String::new();
                        if let Some(mut stdout) = guard.stdout.take() {
                            use std::io::Read;
                            let _ = stdout.read_to_string(&mut out);
                        }
                        break serde_json::from_str::<Value>(out.trim()).unwrap_or_default();
                    }
                    Err(_) => return,
                }
            };
            let _ = weak.update(cx, |p, cx| {
                // A watcher this panel ended itself is not an Esc.
                if !p.watcher.as_ref().is_some_and(|w| Arc::ptr_eq(w, &child)) {
                    return;
                }
                p.watcher = None;
                if reply["ok"] == true {
                    p.escape = Escape::Off;
                    p.send("stop", cx);
                } else {
                    let message = reply["message"].as_str().unwrap_or_default().to_owned();
                    p.escape = Escape::Unavailable(message);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn end_watch(&mut self) {
        if let Some(child) = self.watcher.take() {
            if let Ok(mut c) = child.lock() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
        if self.escape == Escape::Watching {
            self.escape = Escape::Off;
        }
    }

    fn command(engine: &Path) -> std::process::Command {
        let mut cmd = std::process::Command::new(engine);
        cmd.env("HERMES_LITE_OWNER", std::process::id().to_string())
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        cmd
    }

    /// Poll the engine for frames. The loop ends with the window.
    fn start(entity: Entity<Self>, cx: &mut App) {
        if entity.read(cx).compact {
            Self::watch_escape(&entity, cx);
        }
        let weak = entity.downgrade();
        cx.spawn(async move |cx| {
            let mut idle = 0u32;
            loop {
                let Ok((engine, file, compact)) = weak.read_with(cx, |p, _| (p.engine.clone(), p.file.clone(), p.compact))
                else {
                    break;
                };
                let polled = cx
                    .background_executor()
                    .spawn(async move {
                        let mut cmd = Self::command(&engine);
                        match &file {
                            Some(file) => cmd.args(["frame", &FRAME_MAX.to_string()]).arg(file),
                            None => cmd.arg("peek"),
                        };
                        let out = cmd.output().ok()?;
                        let reply: Value = serde_json::from_slice(&out.stdout).ok()?;
                        let image = file
                            .filter(|_| reply["ok"] == true)
                            .and_then(|file| std::fs::read(file).ok())
                            .map(|png| Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, png)));
                        // `peek` answers with the state itself, `frame` nests it.
                        let status = if reply.get("status").is_some() { reply["status"].clone() } else { reply };
                        Some((status, image))
                    })
                    .await;
                let mut ended = false;
                let mut calm = false;
                let alive = weak.update(cx, |p, cx| {
                    if let Some((status, image)) = polled {
                        calm = status["paused"] == true || status["stopped"] == true;
                        // The work screen closed and no chat holds the engine.
                        ended = status["display_active"] != true && status["running"] != true;
                        if image.is_some() {
                            p.frame = image;
                        }
                        p.status = status;
                    }
                    // The engine reports the chat that used it last; this
                    // window speaks for its own chat, which the user may have stopped.
                    let owner = p.owner.clone();
                    if p.desktop.read_with(cx, |d, _| d.device.unix.stopped.contains(&owner)).unwrap_or(false) {
                        p.status["stopped"] = json!(true);
                        calm = true;
                    }
                    if p.compact {
                        // The panel belongs to the chat's turn.
                        ended = !p.desktop.read_with(cx, |d, _| d.unix_turn_active(&owner)).unwrap_or(false);
                        if p.status["stopped"] == true {
                            p.end_watch();
                        }
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
                idle = if ended { idle + 1 } else { 0 };
                if idle >= if compact { 3 } else { 8 } {
                    let _ = weak.update(cx, |p, cx| p.close(false, cx));
                    break;
                }
                let wait = if calm || ended { 1500 } else { 600 };
                cx.background_executor().timer(Duration::from_millis(wait)).await;
            }
        })
        .detach();
    }

    fn close(&mut self, by_user: bool, cx: &mut Context<Self>) {
        self.end_watch();
        if let Some(file) = &self.file {
            let _ = std::fs::remove_file(file);
        }
        let owner = self.owner.clone();
        let _ = self.desktop.update(cx, |this, cx| this.unix_preview_closed(&owner, by_user, cx));
    }

    fn send(&mut self, action: &'static str, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        let engine = self.engine.clone();
        let owner = self.owner.clone();
        // Only this chat: another chat using the engine keeps going.
        let task = cx.background_executor().spawn(async move {
            let _ = Self::command(&engine).args(["control", action, &owner]).output();
        });
        cx.spawn(async move |this, cx| {
            task.await;
            let _ = this.update(cx, |p, cx| {
                p.busy = false;
                if action == "pause" {
                    p.status["paused"] = json!(true);
                } else if action == "resume" {
                    p.status["paused"] = json!(false);
                    p.status["stopped"] = json!(false);
                    let owner = p.owner.clone();
                    let _ = p.desktop.update(cx, |this, _| {
                        this.device.unix.stopped.remove(&owner);
                    });
                    if p.compact {
                        if let Some(me) = this.upgrade() {
                            cx.defer(move |cx| Preview::watch_escape(&me, cx));
                        }
                    }
                } else {
                    p.status["stopped"] = json!(true);
                    let owner = p.owner.clone();
                    let _ = p.desktop.update(cx, |this, cx| this.unix_stop(owner, cx));
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn caption(&self) -> &'static str {
        let s = &self.status;
        if self.compact {
            return if s["stopped"] == true {
                tr("电脑操作已停止")
            } else if s["paused"] == true {
                tr("电脑操作已暂停")
            } else {
                tr("Hermes Lite 正在控制你的电脑")
            };
        }
        if s["stopped"] == true {
            tr("电脑操作已停止")
        } else if s["paused"] == true {
            tr("工作屏已暂停")
        } else if s["display_active"] == true {
            tr("工作屏运行中")
        } else if s["running"] == true {
            tr("主屏控制")
        } else {
            tr("工作屏待命")
        }
    }
}

impl Render for Preview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let paused = self.status["paused"] == true;
        let stopped = self.status["stopped"] == true;
        let color = if paused || stopped { 0xae7710 } else { 0x23866a };
        let mut seen = std::collections::HashSet::new();
        let apps = self.status["windows"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| row["app"].as_str())
            .filter(|name| !name.is_empty() && seen.insert(name.to_ascii_lowercase()))
            .collect::<Vec<_>>()
            .join(" · ");
        // The panel names the way out; the preview names the apps it shows.
        let (detail, detail_tip): (gpui::SharedString, Option<gpui::SharedString>) = if self.compact {
            match &self.escape {
                Escape::Unavailable(message) if !stopped => (
                    tr("开启输入监控后可按 Esc 退出").into(),
                    Some(if message.is_empty() { tr("系统未允许监听键盘").into() } else { message.clone().into() }),
                ),
                _ if stopped || paused => ("".into(), None),
                _ => (tr("按 Esc 退出").into(), None),
            }
        } else {
            (apps.into(), None)
        };
        let icon = |id: &'static str, asset, label: &'static str, tint| {
            div()
                .id(id)
                .size(px(24.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .cursor_pointer()
                .hover(|style| style.bg(rgb(0xe8f0fc).alpha(0.75)))
                .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
                .child(svg_symbol(asset, 14., tint))
        };
        let toolbar = div()
            .id("preview-bar")
            .flex()
            .items_center()
            .flex_none()
            .h(px(BAR_H))
            .gap(px(3.))
            .pl_2()
            .pr_1()
            .on_mouse_down(gpui::MouseButton::Left, |_, window, _| window.start_window_move())
            .child(svg_symbol(icons::DESKTOP, 14., MUTED))
            .child(
                div()
                    .ml_1()
                    .flex_none()
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(ink(INK))
                    .child(self.caption()),
            )
            .child(div().mx_1().size(px(6.)).flex_none().rounded_full().bg(ink(color)))
            .child(
                div()
                    .id("preview-detail")
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_size(px(12.))
                    .text_color(ink(MUTED))
                    .when_some(detail_tip, |d, tip| {
                        d.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    })
                    .child(detail),
            )
            .when(!stopped, |bar| {
                bar.child(if paused {
                    icon("preview-resume", icons::WORK_RESUME, tr("继续"), INK)
                        .on_click(cx.listener(|p, _, _, cx| p.send("resume", cx)))
                } else {
                    icon("preview-pause", icons::WORK_PAUSE, tr("暂停"), INK)
                        .on_click(cx.listener(|p, _, _, cx| p.send("pause", cx)))
                })
            })
            .when(stopped, |bar| {
                bar.child(
                    icon("preview-resume", icons::WORK_RESUME, tr("继续"), INK)
                        .on_click(cx.listener(|p, _, _, cx| p.send("resume", cx))),
                )
            })
            .child(
                icon("preview-stop", icons::WORK_STOP, tr("停止电脑操作"), 0xbf4242)
                    .on_click(cx.listener(|p, _, _, cx| p.send("stop", cx))),
            )
            .child(div().mx_1().w(px(1.)).h(px(13.)).bg(ink(MUTED).alpha(0.28)))
            .child(
                icon("preview-close", icons::TAB_CLOSE, if self.compact { tr("隐藏") } else { tr("隐藏预览") }, MUTED)
                    .on_click(cx.listener(|p, _, _, cx| p.close(true, cx))),
            );
        if self.compact {
            return div()
                .size_full()
                .rounded(px(9.))
                .border_1()
                .border_color(rgb(0xd5e3f3))
                .bg(rgb(SURFACE))
                .flex()
                .flex_col()
                .justify_center()
                .overflow_hidden()
                .child(toolbar)
                .into_any_element();
        }
        let body = div()
            .flex_1()
            .min_h_0()
            .mx(px(4.))
            .mb(px(4.))
            .rounded(px(6.))
            .overflow_hidden()
            .bg(rgb(0x1f2328).alpha(0.06))
            .flex()
            .items_center()
            .justify_center()
            .child(match &self.frame {
                Some(image) => gpui::img(image.clone())
                    .size_full()
                    .object_fit(gpui::ObjectFit::Contain)
                    .into_any_element(),
                None => div()
                    .text_size(px(12.))
                    .text_color(ink(MUTED))
                    .child(tr("等待目标窗口"))
                    .into_any_element(),
            });
        div()
            .size_full()
            .rounded(px(9.))
            .border_1()
            .border_color(rgb(0xd5e3f3))
            .bg(rgb(SURFACE))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(toolbar)
            .child(body)
            .into_any_element()
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.end_watch();
    }
}
