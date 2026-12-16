use super::*;
use crate::device_workspace::DisplayAction;

fn display_state(state: &str) -> &'static str {
    match state {
        "active" => tr("工作屏已启用"),
        "ready" => tr("工作屏已关闭，可用显示路径正常"),
        "driver_required" => tr("未安装工作屏驱动"),
        "device_missing" => tr("找不到已安装的虚拟显卡"),
        "device_problem" => tr("虚拟显卡未正常启动"),
        "identity_unknown" => tr("无法确定虚拟屏所属的显卡"),
        "no_output" => tr("未找到虚拟显卡的显示输出"),
        "target_offline" => tr("虚拟屏未就绪"),
        "source_busy" => tr("没有可用的独立显示源"),
        "display_ambiguous" => tr("检测到多个匹配的虚拟屏"),
        _ => tr("无法读取 Windows 显示配置"),
    }
}

impl Desktop {
    fn check_display(&mut self, action: DisplayAction, cx: &mut Context<Self>) {
        let settings = &mut self.settings_view;
        if settings.display_checking || settings.driver_busy {
            return;
        }
        if action != DisplayAction::Diagnose && self.device.work.is_some() {
            self.banner = Some(tr("请先关闭工作屏").into());
            cx.notify();
            return;
        }
        settings.display_checking = true;
        settings.display_report = None;
        cx.notify();
        let job = self
            .runtime
            .spawn(crate::device_workspace::display_report(action));
        cx.spawn(async move |view, cx| {
            let result = job.await;
            let _ = view.update(cx, |this, cx| {
                this.settings_view.display_checking = false;
                match result {
                    Ok(Ok(report)) => this.settings_view.display_report = Some(report),
                    _ => {
                        this.banner = Some(
                            match action {
                                DisplayAction::Repair => tr("未能安装兼容驱动，请重新检测工作屏。"),
                                DisplayAction::Restart => tr("未能重启虚拟驱动，请重新检测。"),
                                DisplayAction::Diagnose => {
                                    tr("工作屏检测失败，请检查显示设置。")
                                }
                            }
                            .into(),
                        )
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn display_check_button(&self, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        control(
            "check-display",
            if self.settings_view.display_checking {
                tr("检测中…")
            } else {
                tr("检测工作屏")
            },
        )
        .on_click(cx.listener(|this, _, _, cx| this.check_display(DisplayAction::Diagnose, cx)))
    }

    pub(super) fn display_diagnosis(&self, cx: &mut Context<Self>) -> Option<Div> {
        let report = self.settings_view.display_report.as_ref()?;
        let title = match (report["backend"].as_str(), report["state"].as_str()?) {
            (Some("litedisplay"), "ready") => tr("LiteDisplay 驱动已就绪"),
            (Some("litedisplay"), "driver_error") => tr("无法读取 LiteDisplay 驱动信息"),
            (_, state) => display_state(state),
        };
        let restart = report["can_restart"] == true && self.device.work.is_none();
        let repair = restart && report["can_repair"] == true;
        let hint = if repair {
            Some(tr(
                "可换用 Windows 10 兼容驱动，需要管理员权限，屏幕可能短暂闪烁。",
            ))
        } else if restart {
            Some(tr("重启需要管理员权限，屏幕可能短暂闪烁。"))
        } else if report["remote"] == true {
            Some(tr("请在本机桌面检测工作屏。"))
        } else {
            None
        };
        let actions = div()
            .flex()
            .items_center()
            .gap_1()
            .child(
                control("copy-display-report", tr("复制检测结果")).on_click(cx.listener(
                    |this, _, _, cx| {
                        if let Some(report) = &this.settings_view.display_report {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                report.to_string(),
                            ));
                            this.banner = Some(tr("已复制检测结果").into());
                            cx.notify();
                        }
                    },
                )),
            )
            .when(restart, |row| {
                row.child(
                    control(
                        "restart-virtual-driver",
                        if repair {
                            tr("安装兼容驱动")
                        } else {
                            tr("重启虚拟驱动")
                        },
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.check_display(
                            if repair {
                                DisplayAction::Repair
                            } else {
                                DisplayAction::Restart
                            },
                            cx,
                        )
                    })),
                )
            });
        Some(setting_row(title, hint, actions))
    }
}
