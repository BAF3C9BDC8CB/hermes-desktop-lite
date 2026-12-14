//! The local, user-owned screen is separate from the gateway's agent RFB viewer.
use super::*;
use crate::{
    app::settings_view::{segments, setting_row},
    device_workspace::{
        Event, Route,
        dotnet::{self, Setup},
    },
    settings::{ScreenMode, WorkPreferences},
};
use crate::{
    app::view::svg_symbol,
    icons,
    style::{INK, MUTED},
};
use gpui::{Div, Task};
use gpui_component::{Sizable, switch::Switch, tooltip::Tooltip};

#[path = "work_diagnostics.rs"]
mod work_diagnostics;
#[path = "work_help.rs"]
mod work_help;
use work_help::Help;

pub(super) struct Workspace {
    pub(super) owner: String,
    route: Route,
    watch: Option<Task<()>>,
    show_preview: bool,
    // Reopening the viewer within this turn should keep its layout.
    preview_bounds: Option<[i32; 4]>,
    status: Value,
    help: Option<Help>,
    answered: Option<Help>,
    busy: bool,
    unavailable: bool,
    lifetime: Arc<crate::device_workspace::Lifetime>,
    cleanup: Option<oneshot::Sender<()>>,
    return_pending: bool,
    paused: bool,
    running: bool,
    closing: bool,
}

impl Workspace {
    pub(super) fn inherited_route(&self, session: &str) -> Option<Route> {
        (self.owner == session && !self.paused && !self.closing && !self.return_pending)
            .then(|| self.route.clone())
    }
    pub(super) fn on_main(&self) -> bool {
        self.status["route"] == "main" && !self.paused
    }
    pub(super) fn work_origin(&self) -> Option<(i32, i32)> {
        let display = self.status["displays"]
            .as_array()?
            .iter()
            .find(|r| r["owned_virtual"] == true)?;
        Some((
            display["bounds"]["x"].as_i64()? as i32,
            display["bounds"]["y"].as_i64()? as i32,
        ))
    }
    fn has_targets(&self) -> bool {
        self.status["windows"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
    }
    pub(super) fn close(mut self) -> Option<String> {
        self.lifetime.end();
        if self.lifetime.display_closed() {
            return None;
        }
        self.cleanup.take()?.send(()).ok()?;
        Some(self.route.label.clone())
    }
    pub(super) fn unused(&self) -> bool {
        self.return_pending && !self.closing
    }
    pub(super) fn finish_turn(&mut self) {
        if !self.closing {
            // Drop closes the work display once all in-flight device calls have finished.
            self.return_pending = true;
            self.watch = None;
        }
    }
    fn caption(&self) -> &'static str {
        if self.unavailable || (!self.on_main() && self.status["display_issue"].is_string()) {
            return tr("工作屏不可用");
        }
        if self.busy {
            return tr("处理中");
        }
        if self.paused {
            return tr("工作屏已暂停");
        }
        if self.status["route"] == "main" {
            return tr("主屏控制");
        }
        if self.has_targets() {
            return tr("工作屏运行中");
        }
        if self.status["display_active"] == true {
            return tr("工作屏待命");
        }
        tr("等待目标窗口")
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        self.lifetime.end();
    }
}

impl Desktop {
    pub(super) fn work_route(
        &self,
        session: &str,
        host: &Host,
    ) -> Result<Option<Route>, &'static str> {
        if let Some(w) = self.device.work.as_ref().filter(|w| w.owner == session) {
            return Ok(Some(w.route.clone()));
        }
        let mode = self.work_prefs().mode;
        if mode == ScreenMode::Main {
            return Ok(None);
        }
        if !dotnet::installed() {
            return if mode == ScreenMode::Smart {
                Ok(None)
            } else {
                Err(
                    "Work screen requires .NET Desktop Runtime. Use Install runtime in Settings > Gateway connection > Computer use.",
                )
            };
        }
        Ok(Some(Route::new(host, Uuid::new_v4(), session, mode)))
    }
    pub(super) fn bind_work_screen(
        &mut self,
        session: &str,
        route: Route,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(w) = &self.device.work {
            return w.owner == session && !w.paused && !w.closing;
        }
        let Ok(lifetime) = crate::device_workspace::Lifetime::new(&route.label) else {
            return false;
        };
        let lifetime = Arc::new(lifetime);
        let (cleanup, start) = oneshot::channel();
        self.await_display_close(start, lifetime.clone(), route.label.clone(), cx);
        self.device.work = Some(Workspace {
            owner: session.into(),
            route,
            watch: None,
            show_preview: self.work_prefs().preview,
            preview_bounds: None,
            status: Value::Null,
            help: None,
            answered: None,
            busy: false,
            unavailable: false,
            lifetime,
            cleanup: Some(cleanup),
            return_pending: false,
            paused: false,
            running: false,
            closing: false,
        });
        self.watch_work(window, cx);
        cx.notify();
        true
    }
    fn await_display_close(
        &self,
        start: oneshot::Receiver<()>,
        lifetime: Arc<crate::device_workspace::Lifetime>,
        label: String,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |view, cx| {
            if start.await.is_err() {
                return;
            }
            // Windows can restore its remembered compact rectangle on disconnect.
            // Leave the original placement intact until the display has gone away.
            let started = Instant::now();
            while !lifetime.display_closed() && started.elapsed() < Duration::from_secs(30) {
                cx.background_executor()
                    .timer(Duration::from_millis(60))
                    .await;
            }
            cx.background_executor()
                .timer(Duration::from_millis(220))
                .await;
            let _ = view.update(cx, |this, cx| {
                if this.device.restoring.as_ref() == Some(&label) {
                    this.device.restoring = None;
                    if this.device.work.is_none() {
                        this.device.hide_if_idle();
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }
    fn watch_work(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let style = crate::device_workspace::PreviewStyle::new(
            self.background_view.image.clone(),
            self.settings.display.background().image_opacity(),
        );
        let Some(host) = self.device.host.clone() else {
            return;
        };
        let Some(w) = &mut self.device.work else {
            return;
        };
        let route = w.route.clone();
        let label = route.label.clone();
        let show = w.show_preview;
        let question = w.help.as_ref().map(|help| help.message().to_owned());
        let bounds = w.preview_bounds;
        let (tx, mut rx) = mpsc::channel(2);
        self.runtime.spawn(async move {
            if route
                .watch(host, show, bounds, style, question, tx.clone())
                .await
                .is_err()
            {
                let _ = tx.send(Event::Unavailable).await;
            }
        });
        w.watch = Some(cx.spawn_in(window, async move |view, cx| {
            while let Some(event) = rx.recv().await {
                let live = view.update_in(cx, |this, window, cx| {
                    let Some(work) = &mut this.device.work else {
                        return false;
                    };
                    if work.route.label != label {
                        return false;
                    }
                    match event {
                        Event::Unavailable => {
                            work.unavailable = true;
                            work.show_preview = false;
                        }
                        Event::Action(verb) => this.work_command(verb, window, cx),
                        Event::Hide => work.show_preview = false,
                        Event::Bounds(rect) => work.preview_bounds = Some(rect),
                        Event::Status(s) => {
                            if s["code"] == "waiting" {
                                return true;
                            }
                            if !work.busy && !work.unavailable && work.status == s {
                                this.sync_work_help(window, cx);
                                return true;
                            }
                            if s["ok"] == false {
                                work.unavailable = true;
                            }
                            if s["ok"] == true && !work.busy {
                                if s["running"] == false && work.running && !work.closing {
                                    this.device.close_workspace();
                                    this.device.indicator = None;
                                    cx.notify();
                                    return false;
                                }
                                work.running = s["running"] == true;
                                work.paused = s["paused"] == true;
                                work.unavailable = false;
                                work.status = s;
                                if work.on_main() && !this.device.screen_turns.is_empty() {
                                    this.open_control_panel(window);
                                } else if this.device.restoring.is_none() {
                                    this.device.panel = None;
                                }
                            }
                        }
                    }
                    this.sync_work_help(window, cx);
                    cx.notify();
                    true
                });
                if !matches!(live, Ok(true)) {
                    break;
                }
            }
        }));
    }

    pub(super) fn work_command(
        &mut self,
        verb: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(host) = self.device.host.clone() else {
            return;
        };
        let Some(w) = &mut self.device.work else {
            return;
        };
        if verb == "complete-assist" {
            self.finish_work_help(window, cx);
            return;
        }
        if w.closing || w.busy && verb != "stop" {
            return;
        }
        w.busy = true;
        let route = w.route.clone();
        let owner = w.owner.clone();
        let label = route.label.clone();
        if matches!(verb, "pause" | "stop" | "takeback") {
            w.paused = true;
            for call in self
                .device
                .running
                .values_mut()
                .filter(|call| call.session == owner && call.screen)
            {
                if let Some(cancel) = call.cancel.take() {
                    let _ = cancel.send(());
                }
            }
        }
        if verb == "stop" {
            w.closing = true;
            if self.device.screen_turns.contains(&owner) {
                self.device.stopped.insert(owner.clone());
            }
            if self.device.screen_turns.contains(&owner)
                && let Some(key) = self
                    .sessions
                    .iter()
                    .find(|(key, s)| s.runtime == owner || **key == owner)
                    .map(|(k, _)| k.clone())
            {
                self.stop_session(key);
            }
        }
        let task = self.runtime.spawn(async move {
            host.prepare().await?;
            route.run(verb).await
        });
        cx.spawn_in(window, async move |view, cx| {
            let result = task.await.ok().and_then(Result::ok);
            let _ = view.update_in(cx, |this, _, cx| {
                let Some(w) = &mut this.device.work else {
                    return;
                };
                if w.route.label != label || w.closing && verb != "stop" {
                    return;
                }
                w.busy = false;
                if verb == "stop" {
                    this.device.close_workspace();
                    this.device.indicator = None;
                    if result.is_none() {
                        this.banner = Some(tr("请检查工作屏和窗口的归还状态").into());
                    }
                } else if let Some(result) = result {
                    w.running = result["running"] == true;
                    w.paused = result["paused"] == true;
                    w.status = result;
                    w.unavailable = false;
                } else {
                    w.unavailable = true;
                    this.banner =
                        Some(tr("工作屏操作失败，请检查显示器状态和 .NET 桌面运行时").into());
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(in crate::app) fn work_panel(
        &self,
        _window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let w = self.device.work.as_ref()?;
        let paused = w.paused;
        let showing = w.show_preview;
        let apps = w.status["windows"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| row["app"].as_str())
            .collect::<Vec<_>>()
            .join(" · ");
        let same_chat = self.selected.as_ref().is_some_and(|key| {
            key == &w.owner
                || self.aliases.get(&w.owner) == Some(key)
                || self.sessions.get(key).is_some_and(|s| s.runtime == w.owner)
        });
        let helping = w.help.is_some();
        let caption = if !same_chat {
            tr("其他对话的工作屏")
        } else if helping {
            tr("等待你操作")
        } else {
            w.caption()
        };
        let color = if paused || w.unavailable || helping {
            0xae7710
        } else {
            0x23866a
        };
        let icon = |id: &'static str, asset, label: &'static str, tint| {
            div()
                .id(id)
                .size(px(25.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .cursor_pointer()
                .hover(|style| style.bg(rgb(0xe8f0fc).alpha(0.75)))
                .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
                .child(svg_symbol(asset, 15., tint))
        };
        let toolbar = div()
            .flex()
            .items_center()
            .min_w_0()
            .h(px(28.))
            .gap(px(3.))
            .pl_2()
            .pr_1()
            .child(svg_symbol(icons::DESKTOP, 15., MUTED))
            .child(
                div()
                    .ml_1()
                    .max_w(px(148.))
                    .truncate()
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(ink(INK))
                    .child(caption),
            )
            .child(
                div()
                    .mx_1()
                    .size(px(6.))
                    .flex_none()
                    .rounded_full()
                    .bg(ink(color)),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_size(px(12.))
                    .text_color(ink(MUTED))
                    .child(if same_chat { apps } else { String::new() }),
            )
            .when(w.status["route"] != "main", |bar| {
                bar.child(
                    icon(
                        "toggle-preview",
                        if showing {
                            icons::WORK_EYE
                        } else {
                            icons::WORK_EYE_OFF
                        },
                        if showing {
                            tr("隐藏预览")
                        } else {
                            tr("显示预览")
                        },
                        MUTED,
                    )
                    .on_click(cx.listener(move |this, _, win, cx| {
                        if let Some(w) = &mut this.device.work {
                            w.show_preview = !showing;
                            this.watch_work(win, cx);
                            cx.notify();
                        }
                    })),
                )
            })
            .when(paused && !helping, |bar| {
                bar.child(
                    icon("work-resume", icons::WORK_RESUME, tr("继续"), INK).on_click(
                        cx.listener(|this, _, win, cx| this.work_command("resume", win, cx)),
                    ),
                )
            })
            .when(!helping, |bar| {
                bar.child(
                    icon("work-take", icons::UNDO, tr("取回窗口并暂停"), INK).on_click(
                        cx.listener(|this, _, win, cx| this.work_command("takeback", win, cx)),
                    ),
                )
            })
            .child(div().mx_1().w(px(1.)).h(px(13.)).bg(ink(MUTED).alpha(0.28)))
            .child(
                icon("work-stop", icons::WORK_STOP, tr("停止电脑操作"), 0xbf4242)
                    .on_click(cx.listener(|this, _, win, cx| this.work_command("stop", win, cx))),
            );
        let mut strip = div()
            .w_full()
            .max_w(px(if helping { 560. } else { 428. }))
            .min_w_0()
            .rounded(px(9.))
            .border_1()
            .border_color(self.workspace_tint(0xd5e3f3, 0.65))
            .bg(self.workspace_tint(SURFACE, 0.74))
            .flex()
            .flex_col()
            .child(toolbar);
        if let Some(help) = &w.help
            && same_chat
        {
            strip = strip.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .pb_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .text_color(ink(INK))
                            .child(help.message().to_owned()),
                    )
                    .child(
                        primary("work-continue", tr("已完成，继续"), !w.busy).on_click(
                            cx.listener(|this, _, win, cx| {
                                this.work_command("complete-assist", win, cx)
                            }),
                        ),
                    ),
            );
        } else if w.status["route"] == "main" {
            let reason = match w.status["fallback"].as_str() {
                Some("driver_required") => tr("工作屏驱动未安装，正在使用主屏"),
                Some("window_unavailable") => tr("窗口无法移到副屏，正在原位操作"),
                Some("desktop_request") => tr("本次请求使用主屏桌面"),
                _ => tr("副屏未就绪，智能调度使用原窗口"),
            };
            strip = strip.child(
                div()
                    .px_3()
                    .pb_1()
                    .text_xs()
                    .text_color(ink(MUTED))
                    .child(reason),
            );
        }
        Some(
            div()
                .flex_none()
                .w_full()
                .flex()
                .justify_center()
                .px_2()
                .py(px(3.))
                .child(strip),
        )
    }

    fn set_work_pref(
        &mut self,
        change: impl FnOnce(&mut WorkPreferences),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(g) = &self.gateway else { return };
        let prefs = self
            .settings
            .work_screens
            .entry(g.url.to_string())
            .or_default();
        let before = *prefs;
        change(prefs);
        let after = *prefs;
        self.persist(cx);
        if before.mode != after.mode {
            self.device_connected(true);
        } else {
            if before.preview != after.preview
                && let Some(w) = &mut self.device.work
            {
                w.show_preview = after.preview;
                self.watch_work(window, cx);
            }
            if before.sync_skill != after.sync_skill {
                self.reset_work_skill();
            }
        }
        cx.notify();
    }
    fn install_runtime(&mut self, cx: &mut Context<Self>) {
        if self.settings_view.work_setup.busy() {
            return;
        }
        if dotnet::installed() {
            self.settings_view.work_setup = Setup::Ready;
            cx.notify();
            return;
        }
        self.settings_view.work_setup = Setup::Downloading;
        cx.notify();
        let download = self.runtime.spawn(dotnet::download());
        cx.spawn(async move |view, cx| {
            let result = match download.await {
                Ok(Ok(package)) => {
                    let Ok(install) = view.update(cx, |this, cx| {
                        this.settings_view.work_setup = Setup::Installing;
                        cx.notify();
                        this.runtime.spawn(package.install())
                    }) else {
                        return;
                    };
                    install.await.unwrap_or(Setup::InstallFailed)
                }
                _ => Setup::DownloadFailed,
            };
            let _ = view.update(cx, |this, cx| {
                this.settings_view.work_setup = result;
                cx.notify();
            });
        })
        .detach();
    }

    fn runtime_preferences(&self, state: Setup, cx: &mut Context<Self>) -> Div {
        use crate::app::settings_view::panel_progress;
        let title = tr("工作屏驱动");
        let description = match state {
            Setup::Downloading => tr("正在从微软下载 .NET 10 桌面运行时（x64）"),
            Setup::Installing => tr("正在验证并安装 .NET，请留意 Windows 管理员提示。"),
            Setup::DownloadFailed => tr("下载失败，请检查网络和磁盘空间，或从微软官网下载。"),
            Setup::Unverified => tr("安装包校验未通过，已取消安装。"),
            Setup::Cancelled => tr("已取消安装 .NET 桌面运行时。"),
            Setup::InstallFailed => tr("未能完成安装，请重试或从微软官网下载 x64 桌面运行时。"),
            Setup::Restart => tr("请重启 Windows 以完成 .NET 安装。"),
            _ => tr("需要 .NET 桌面运行时。将从微软下载并安装 .NET 10（x64）。"),
        };
        if state.busy() || state == Setup::Restart {
            let status = match state {
                Setup::Downloading => tr("下载中"),
                Setup::Installing => tr("安装中"),
                _ => tr("等待重启"),
            };
            return setting_row(title, Some(description), panel_progress(status));
        }
        let actions = div()
            .flex()
            .items_center()
            .gap_1()
            .when(
                matches!(
                    state,
                    Setup::DownloadFailed | Setup::Unverified | Setup::InstallFailed
                ),
                |row| {
                    row.child(
                        control("runtime-manual", tr("微软官网"))
                            .on_click(|_, _, cx| cx.open_url(dotnet::DOWNLOAD_PAGE)),
                    )
                },
            )
            .child(
                control("runtime-install", tr("安装运行环境"))
                    .on_click(cx.listener(|this, _, _, cx| this.install_runtime(cx))),
            );
        setting_row(title, Some(description), actions)
    }

    pub(in crate::app) fn driver_preferences(&self, cx: &mut Context<Self>) -> Div {
        let setup = self.settings_view.work_setup;
        if !setup.ready() {
            return self.runtime_preferences(setup, cx);
        }
        let installed = crate::device_workspace::driver_installed();
        let busy = setup.busy();
        let btn = control(
            "work-driver",
            if busy {
                tr("处理中")
            } else if installed {
                tr("卸载驱动")
            } else {
                tr("安装驱动")
            },
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            if this.settings_view.work_setup.busy() || this.settings_view.display_checking {
                return;
            }
            if !dotnet::installed() {
                this.settings_view.work_setup = Setup::Missing;
                cx.notify();
                return;
            }
            if this.device.work.is_some() {
                this.banner = Some(tr("请先关闭工作屏").into());
                cx.notify();
                return;
            }
            this.settings_view.display_report = None;
            this.settings_view.work_setup = Setup::Driver;
            cx.notify();
            let job = this
                .runtime
                .spawn(crate::device_workspace::manage_driver(installed));
            cx.spawn(async move |view, cx| {
                let ok = matches!(job.await, Ok(Ok(())));
                let _ = view.update(cx, |this, cx| {
                    this.settings_view.work_setup = Setup::detect();
                    if !ok {
                        this.banner = Some(
                            tr("驱动操作未完成，请检查管理员授权、已有显示驱动和 .NET 桌面运行时")
                                .into(),
                        );
                    }
                    cx.notify();
                });
            })
            .detach();
        }));
        let row = setting_row(
            tr("工作屏驱动"),
            Some(if installed {
                tr("已安装。日常开关副屏无需管理员权限。")
            } else {
                tr("运行环境已就绪。首次安装驱动需要管理员权限。")
            }),
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(self.display_check_button(cx))
                .child(btn),
        );
        div()
            .w_full()
            .child(row)
            .children(self.display_diagnosis(cx))
    }
    pub(in crate::app) fn work_preferences(&self, cx: &mut Context<Self>) -> Div {
        let prefs = self.work_prefs();
        let mode = segments(
            "work-screen-mode",
            [
                (ScreenMode::Main, tr("主屏")),
                (ScreenMode::Smart, tr("智能调度")),
                (ScreenMode::Work, tr("仅工作屏")),
            ],
            prefs.mode,
            |this, mode, win, cx| this.set_work_pref(|p| p.mode = mode, win, cx),
            cx,
        );
        let mut rows = div().flex().flex_col().gap_3().child(setting_row(
            tr("控制方式"),
            Some(tr("智能调度优先使用工作屏。仅工作屏会拒绝前台输入。")),
            mode,
        ));
        let channels = self.event_rows(cx);
        if !channels.is_empty() {
            rows = rows
                .child(div().text_size(px(13.)).child(tr("本地事件监听")))
                .children(channels);
        }
        if prefs.mode != ScreenMode::Main {
            rows = rows.child(setting_row(
                tr("实时预览"),
                Some(tr("在主屏显示可拖动、可调整大小的独立预览窗")),
                Switch::new("work-preview")
                    .small()
                    .checked(prefs.preview)
                    .on_click(cx.listener(|this, b: &bool, w, cx| {
                        this.set_work_pref(|p| p.preview = *b, w, cx)
                    })),
            ));
        }
        rows = rows.child(setting_row(
            tr("自动同步电脑控制技能"),
            Some(self.work_skill_status()),
            div()
                .flex()
                .items_center()
                .gap_2()
                .when(self.can_extend_work_skill(), |row| {
                    row.child(
                        control("work-skill-extend", tr("补充事件说明"))
                            .on_click(cx.listener(|this, _, _, cx| this.extend_work_skill(cx))),
                    )
                })
                .child(
                    Switch::new("work-skill")
                        .small()
                        .checked(prefs.sync_skill)
                        .on_click(cx.listener(|this, b: &bool, w, cx| {
                            this.set_work_pref(|p| p.sync_skill = *b, w, cx)
                        })),
                ),
        ));
        rows
    }
}
