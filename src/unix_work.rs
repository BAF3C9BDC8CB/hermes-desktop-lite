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
        if prefs.mode == ScreenMode::Main || !prefs.preview {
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
        self.open_unix_preview(engine, session.to_owned(), cx);
    }

    fn open_unix_preview(&mut self, engine: PathBuf, owner: String, cx: &mut Context<Self>) {
        let height = PREVIEW_W * 10. / 16. + BAR_H + 2.;
        let origin = cx
            .primary_display()
            .map(|d| {
                let b = d.bounds();
                point(
                    b.origin.x + b.size.width - px(PREVIEW_W + 24.),
                    b.origin.y + b.size.height - px(height + 64.),
                )
            })
            .unwrap_or(point(px(80.), px(80.)));
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(origin, size(px(PREVIEW_W), px(height))))),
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
                let entity = cx.new(|_| Preview::new(engine, owner.clone(), desktop.clone()));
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
            let _ = handle.update(cx, |_, window, _| window.remove_window());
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
    desktop: WeakEntity<Desktop>,
    file: PathBuf,
    frame: Option<Arc<gpui::Image>>,
    status: Value,
    busy: bool,
}

impl Preview {
    fn new(engine: PathBuf, owner: String, desktop: WeakEntity<Desktop>) -> Self {
        let file = std::env::temp_dir().join(format!("hermes-lite-preview-{}.png", std::process::id()));
        Self { engine, owner, desktop, file, frame: None, status: Value::Null, busy: false }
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
        let weak = entity.downgrade();
        cx.spawn(async move |cx| {
            let mut idle = 0u32;
            loop {
                let Ok((engine, file)) = weak.read_with(cx, |p, _| (p.engine.clone(), p.file.clone())) else {
                    break;
                };
                let polled = cx
                    .background_executor()
                    .spawn(async move {
                        let out = Self::command(&engine)
                            .args(["frame", &FRAME_MAX.to_string()])
                            .arg(&file)
                            .output()
                            .ok()?;
                        let reply: Value = serde_json::from_slice(&out.stdout).ok()?;
                        let image = (reply["ok"] == true)
                            .then(|| std::fs::read(&file).ok())
                            .flatten()
                            .map(|png| Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, png)));
                        Some((reply, image))
                    })
                    .await;
                let mut ended = false;
                let mut calm = false;
                let alive = weak.update(cx, |p, cx| {
                    if let Some((reply, image)) = polled {
                        let status = reply["status"].clone();
                        calm = status["paused"] == true || status["stopped"] == true;
                        // The work screen closed and no chat holds the engine.
                        ended = status["display_active"] != true && status["running"] != true;
                        if image.is_some() {
                            p.frame = image;
                        }
                        p.status = status;
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
                idle = if ended { idle + 1 } else { 0 };
                if idle >= 8 {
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
        let _ = std::fs::remove_file(&self.file);
        let owner = self.owner.clone();
        let _ = self.desktop.update(cx, |this, cx| this.unix_preview_closed(&owner, by_user, cx));
    }

    fn send(&mut self, action: &'static str, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        let engine = self.engine.clone();
        let task = cx.background_executor().spawn(async move {
            let _ = Self::command(&engine).args(["control", action]).output();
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
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_size(px(12.))
                    .text_color(ink(MUTED))
                    .child(apps),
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
                icon("preview-close", icons::TAB_CLOSE, tr("隐藏预览"), MUTED)
                    .on_click(cx.listener(|p, _, _, cx| p.close(true, cx))),
            );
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
    }
}
