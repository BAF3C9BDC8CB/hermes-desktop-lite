#[path = "skills_api.rs"]
mod api;

use std::collections::HashSet;

use gpui::{Context, Div, Entity, FontWeight, ScrollHandle, Subscription, Task, Window, div, prelude::*, px};
use super::settings_view::{panel_action, panel_link, panel_progress};
use gpui_component::{
    Disableable, Sizable,
    button::{Button, ButtonVariants},
    input::{InputEvent, InputState},
    switch::Switch,
};

use super::{
    Desktop,
    settings_view::{SettingsPage, segments},
    view::{markdown, text_field},
};
use crate::{
    gateway::Gateway,
    i18n::{format_text, text as tr},
    style::MUTED,
    theme::{ink, rgb},
};
use api::{Action, Document, Entry, Failure, Reply};

const TABS: [Action; 3] = [Action::Installed, Action::Official, Action::Search];

pub(super) struct Panel {
    gateway: Gateway,
    profile: String,
    tab: Action,
    missing: HashSet<&'static str>,
    input: Entity<InputState>,
    _watch: Subscription,
    rows: Option<Vec<Entry>>,
    partial: bool,
    updates: Option<Vec<String>>,
    document: Option<(String, Document)>,
    confirm: Option<(Action, String)>,
    notice: Option<&'static str>,
    job: Option<(Action, Task<()>)>,
    list_scroll: ScrollHandle,
    detail_scroll: ScrollHandle,
}

impl Panel {
    pub(super) fn scroll(&self) -> &ScrollHandle {
        if self.document.is_some() || self.confirm.is_some() {
            &self.detail_scroll
        } else {
            &self.list_scroll
        }
    }

    fn supports(&self, action: Action) -> bool {
        !self.missing.contains(action.path())
    }

    fn writing(&self) -> bool {
        self.job.as_ref().is_some_and(|(action, _)| action.writes())
    }

    fn query(&self, cx: &Context<Desktop>) -> String {
        self.input.read(cx).value().trim().to_owned()
    }
}

impl Desktop {
    pub(super) fn sync_skills_scope(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let visible = self.settings_open && self.settings_view.page == SettingsPage::Skills;
        let Some(gateway) = self.gateway.as_ref().filter(|_| self.out.is_some()) else {
            self.settings_view.skills = None;
            return;
        };
        if let Some(panel) = &self.settings_view.skills
            && (visible || panel.writing())
            && (panel.writing() || panel.profile == self.settings_profile())
            && panel.gateway.uses_same_connection(gateway)
        {
            return;
        }
        if !visible {
            self.settings_view.skills = None;
            return;
        }

        let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("搜索技能")));
        let watch = cx.subscribe(&input, |this, field, event, cx| {
            let Some(panel) = &mut this.settings_view.skills else { return };
            if panel.input != field || panel.writing() || panel.confirm.is_some() || panel.document.is_some()
            {
                return;
            }
            match event {
                InputEvent::Change => {
                    panel.list_scroll.set_offset(Default::default());
                    if panel.tab == Action::Search {
                        panel.job = None;
                        panel.rows = None;
                        panel.partial = false;
                        panel.notice = None;
                    }
                    cx.notify();
                }
                InputEvent::PressEnter { .. } if panel.tab == Action::Search && panel.job.is_none() => {
                    panel.notice = None;
                    this.refresh_skills(cx);
                }
                _ => {}
            }
        });
        let tab = self.settings_view.skills.as_ref().map_or(Action::Installed, |panel| panel.tab);
        self.settings_view.skills = Some(Panel {
            gateway: gateway.clone(),
            profile: self.settings_profile().to_owned(),
            tab,
            missing: Default::default(),
            input,
            _watch: watch,
            rows: None,
            partial: false,
            updates: None,
            document: None,
            confirm: None,
            notice: None,
            job: None,
            list_scroll: Default::default(),
            detail_scroll: Default::default(),
        });
        self.refresh_skills(cx);
    }

    fn refresh_skills(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.settings_view.skills else { return };
        if panel.writing() {
            return;
        }
        panel.job = None;
        panel.rows = None;
        panel.partial = false;
        panel.updates = None;
        let tab = panel.tab;
        let query = panel.query(cx);
        if tab != Action::Search || !query.is_empty() {
            self.skill_request(tab, query, cx);
        }
        cx.notify();
    }

    fn skill_request(&mut self, action: Action, key: String, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.settings_view.skills else { return };
        if panel.job.is_some() || !panel.supports(action) {
            return;
        }
        if !TABS.contains(&action) {
            panel.notice = None;
        }
        let gateway = panel.gateway.clone();
        let profile = panel.profile.clone();
        let target = key.clone();
        let request = self.runtime.spawn(async move { action.run(gateway, profile, target).await });
        let job = cx.spawn(async move |view, cx| {
            let result = request.await.unwrap_or(Err(Failure::Failed));
            let _ = view.update(cx, |this, cx| {
                this.skill_reply(action, key, result, cx);
                cx.notify();
            });
        });
        panel.job = Some((action, job));
        cx.notify();
    }

    fn skill_reply(
        &mut self,
        action: Action,
        key: String,
        result: Result<Reply, Failure>,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = &mut self.settings_view.skills else { return };
        panel.job = None;
        panel.confirm = None;
        if result.is_err() || matches!(result, Ok(Reply::Completed)) {
            panel.scroll().set_offset(Default::default());
        }
        match result {
            Ok(Reply::List(rows, partial)) => {
                panel.rows = Some(rows);
                panel.partial = partial;
            }
            Ok(Reply::Document(document)) => {
                panel.document = Some((key, document));
                panel.detail_scroll.set_offset(Default::default());
                panel.notice = None;
            }
            Ok(Reply::Updates(updates)) => {
                panel.updates = Some(updates);
                panel.notice = None;
            }
            Ok(Reply::Toggled) => {
                #[cfg(windows)]
                if key=="lite-desktop-control" {
                    self.device.skills.invalidate(&panel.profile);
                }
                if panel.profile==crate::pet::BRAIN_PROFILE && matches!(key.as_str(),"pet-evolution"|"pet-games") {
                    self.pet.skills=Default::default();
                }
                if let Action::Toggle(enabled) = action
                    && let Some(row) = panel.rows.iter_mut().flatten().find(|row| row.name == key)
                {
                    row.enabled = Some(enabled);
                }
                panel.notice = None;
                self.refresh_slash_connection(cx);
            }
            Ok(Reply::Completed) | Err(Failure::Unconfirmed) => {
                panel.document = None;
                panel.notice = Some(match (result, action) {
                    (Err(_), _) => tr("无法确认任务结果，请稍后刷新"),
                    (_, Action::Install) => tr("技能已安装"),
                    (_, Action::Uninstall) => tr("技能已卸载"),
                    _ => tr("技能更新任务已完成"),
                });
                self.refresh_slash_connection(cx);
                if self.settings_open && self.settings_view.page == SettingsPage::Skills {
                    self.refresh_skills(cx);
                }
            }
            Err(Failure::Missing) => {
                panel.missing.insert(action.path());
                panel.notice = Some(tr("当前网关不支持此操作"));
                if action == panel.tab
                    && let Some(next) = TABS.into_iter().find(|tab| panel.supports(*tab))
                {
                    panel.tab = next;
                    panel.notice = None;
                    // A local filter must never be sent to remote sources automatically.
                    if next != Action::Search {
                        self.refresh_skills(cx);
                    }
                }
            }
            Err(Failure::Failed) => {
                panel.notice = Some(match action {
                    Action::Content | Action::Preview => tr("技能加载失败"),
                    Action::Install | Action::Uninstall | Action::Update => {
                        tr("技能操作失败，请查看网关日志")
                    }
                    _ => tr("操作失败，请检查配置或网关连接后重试"),
                });
            }
        }
    }

    pub(super) fn skills_preferences(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let mut body = div().flex().flex_col().gap_2().text_size(px(12.));
        let Some(panel) = &self.settings_view.skills else {
            return body.child(tr("网关未连接"));
        };
        let busy = panel.job.is_some();
        let browsing = panel.document.is_none() && panel.confirm.is_none();
        let progress = panel.job.as_ref().map(|(action, _)| match action {
            Action::Updates => tr("正在检查技能更新…"),
            Action::Search => tr("正在搜索技能…"),
            _ => tr("正在处理…"),
        });
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(self.settings_profile_tabs(&panel.profile, panel.writing(), cx))
                .min_h(px(30.))
                .flex_none()
                .children(progress.map(panel_progress))
                .when(browsing && panel.supports(panel.tab) && panel.tab != Action::Search, |header| {
                    header.child(
                        panel_link("skills-refresh", cx)
                            .disabled(busy)
                            .label(tr("刷新"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(panel) = &mut this.settings_view.skills {
                                    panel.notice = None;
                                }
                                this.refresh_skills(cx);
                            })),
                    )
                }),
        );
        if !browsing || !panel.supports(panel.tab) {
            body = body.children(panel.notice);
        }
        if let Some((action, key)) = &panel.confirm {
            return body.child(panel.confirmation(*action, key, cx));
        }
        if let Some((key, document)) = &panel.document {
            return panel.detail(body, key, document, window, cx);
        }
        if !panel.supports(panel.tab) {
            return body;
        }

        let tabs = TABS
            .into_iter()
            .zip([tr("已安装"), tr("官方技能"), tr("搜索技能中心")])
            .filter(|(tab, _)| panel.supports(*tab))
            .collect::<Vec<_>>();
        if tabs.len() > 1 {
            body = body.child(div().flex().child(segments(
                "skills-tab",
                tabs,
                panel.tab,
                |this, tab, window, cx| {
                    let Some(panel) = &mut this.settings_view.skills else { return };
                    if tab == panel.tab || panel.writing() {
                        return;
                    }
                    panel.tab = tab;
                    panel.list_scroll.set_offset(Default::default());
                    panel.notice = None;
                    panel.input.update(cx, |input, cx| input.set_value("", window, cx));
                    this.refresh_skills(cx);
                },
                cx,
            )));
        }
        let remote = panel.tab == Action::Search;
        let query = panel.query(cx).to_lowercase();
        body = body.child(
            div()
                .flex()
                .gap_2()
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(text_field(&panel.input).cleanable(true).disabled(panel.writing())),
                )
                .when(remote, |line| {
                    line.child(
                        panel_action("skills-search", cx).h(px(34.)).min_w(px(68.))
                            .label(tr("搜索"))
                            .disabled(busy || query.is_empty())
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(panel) = &mut this.settings_view.skills {
                                    panel.notice = None;
                                }
                                this.refresh_skills(cx);
                            })),
                    )
                }),
        );
        body = body.children(panel.notice);
        if panel.tab == Action::Installed {
            body = panel.update_controls(body, cx);
        }
        if panel.partial {
            body = body.child(tr("部分来源响应超时，搜索结果可能不完整"));
        }
        let Some(rows) = &panel.rows else { return body };
        let mut found = false;
        for (index, row) in rows.iter().enumerate() {
            if !remote
                && !query.is_empty()
                && ![Some(row.name.as_str()), row.description.as_deref(), row.category.as_deref()]
                    .into_iter()
                    .flatten()
                    .any(|text| text.to_lowercase().contains(&query))
            {
                continue;
            }
            found = true;
            body = body.child(panel.row(index, row, cx));
        }
        if !found {
            body = body.child(tr("没有匹配的技能"));
        }
        body
    }
}

impl Panel {
    fn update_controls(&self, mut body: Div, cx: &mut Context<Desktop>) -> Div {
        if self.rows.is_none() || (!self.supports(Action::Updates) && !self.supports(Action::Update)) {
            return body;
        }
        let mut controls = div().flex().items_center().gap_2();
        if self.supports(Action::Updates) {
            controls = controls.child(
                panel_link("skills-check", cx)
                    .label(tr("检查更新"))
                    .disabled(self.job.is_some())
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(panel) = &mut this.settings_view.skills {
                            panel.updates = None;
                            panel.notice = None;
                        }
                        this.skill_request(Action::Updates, String::new(), cx);
                    })),
            );
        }
        if self.supports(Action::Update) {
            controls = controls.child(self.action_button(0, Action::Update, "", cx));
        }
        body = body.child(controls);
        if let Some(updates) = &self.updates {
            body = body.child(if updates.is_empty() {
                tr("暂无可更新的技能").to_owned()
            } else {
                let names = updates.join(", ");
                format_text!("可更新的技能 · {names}", "Available updates · {names}")
            });
        }
        body
    }

    fn row(&self, index: usize, row: &Entry, cx: &mut Context<Desktop>) -> Div {
        let local = self.tab == Action::Installed;
        let busy = self.job.is_some();
        let mut tags = Vec::new();
        if let Some(category) = row.category.as_deref().filter(|s| !s.is_empty()) {
            tags.push(category);
        }
        if local {
            if row.installed_name.is_some() {
                tags.push(tr("技能中心"));
            }
            if row.enabled == Some(false) {
                tags.push(tr("已禁用"));
            }
        } else {
            if self.tab == Action::Search
                && let Some(source) = row.source.as_deref().filter(|s| !s.is_empty())
            {
                tags.push(if source == "official" { tr("官方技能") } else { source });
            }
            match row.trust_level.as_deref() {
                Some("community") => tags.push(tr("社区来源")),
                Some("trusted") => tags.push(tr("可信来源")),
                _ => {}
            }
            if row.installed {
                tags.push(tr("已安装"));
            }
        }
        let mut info = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().truncate().child(row.name.clone()));
        if !tags.is_empty() {
            info = info.child(div().text_size(px(11.)).text_color(ink(MUTED)).child(tags.join(" · ")));
        }
        if let Some(description) = row.description.as_ref().filter(|s| !s.is_empty()) {
            info = info.child(div().text_size(px(11.)).text_color(ink(MUTED)).child(description.clone()));
        }
        let mut controls = div().flex().flex_wrap().gap_2().items_center().justify_end();
        let (read, key, label) = if local {
            (Action::Content, &row.name, tr("查看"))
        } else {
            (Action::Preview, &row.identifier, tr("预览"))
        };
        if !key.is_empty() && self.supports(read) {
            let key = key.clone();
            controls = controls.child(
                panel_link(("skill-read", index), cx).label(label).disabled(busy).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.skill_request(read, key.clone(), cx);
                    }),
                ),
            );
        }
        if !local && !row.installed && !row.identifier.is_empty() && self.supports(Action::Install) {
            controls = controls.child(self.action_button(index, Action::Install, &row.identifier, cx));
        }
        if let Some(name) = &row.installed_name
            && self.supports(Action::Uninstall)
        {
            controls = controls.child(self.action_button(index, Action::Uninstall, name, cx));
        }
        if local
            && let Some(enabled) = row.enabled
            && self.supports(Action::Toggle(enabled))
        {
            let name = row.name.clone();
            controls = controls.child(
                Switch::new(("skill-toggle", index))
                    .small()
                    .checked(enabled)
                    .accessibility_label(name.clone())
                    .disabled(busy)
                    .on_click(cx.listener(move |this, enabled: &bool, _, cx| {
                        this.skill_request(Action::Toggle(*enabled), name.clone(), cx);
                    })),
            );
        }
        div()
            .flex()
            .items_center()
            .gap_2()
            .py_1()
            .min_h(px(40.))
            .border_b_1()
            .border_color(rgb(0xecf0f5))
            .child(info)
            .child(controls)
    }

    fn action_button(&self, index: usize, action: Action, key: &str, cx: &mut Context<Desktop>) -> Button {
        let key = key.to_owned();
        let label = match action {
            Action::Install => tr("安装"),
            Action::Uninstall => tr("卸载"),
            _ => tr("全部更新"),
        };
        panel_action((action.path(), index), cx)
            .label(label)
            .disabled(self.job.is_some())
            .when(action == Action::Uninstall, |button| button.ghost())
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(panel) = &mut this.settings_view.skills {
                    panel.confirm = Some((action, key.clone()));
                    panel.notice = None;
                    panel.detail_scroll.set_offset(Default::default());
                    cx.notify();
                }
            }))
    }

    fn confirmation(&self, action: Action, key: &str, cx: &mut Context<Desktop>) -> Div {
        let key = key.to_owned();
        let (prompt, label) = match action {
            Action::Install => (
                format_text!(
                    "安装技能 {key}？请仅安装来源可信的技能。",
                    "Install {key}? Only install skills from sources you trust."
                ),
                tr("安装"),
            ),
            Action::Uninstall => (
                format_text!("从当前配置档案卸载技能 {key}？", "Uninstall {key} from this profile?"),
                tr("确认卸载"),
            ),
            _ => (tr("更新此配置档案中所有从技能中心安装的技能？").to_owned(), tr("全部更新")),
        };
        div().flex().flex_col().gap_3().child(prompt).child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    panel_action("skill-confirm", cx)
                        .label(label)
                        .disabled(self.job.is_some())
                        .when(action == Action::Uninstall, |button| button.danger())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.skill_request(action, key.clone(), cx);
                        })),
                )
                .child(
                    panel_link("skill-cancel", cx)
                        .label(tr("取消"))
                        .disabled(self.job.is_some())
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(panel) = &mut this.settings_view.skills {
                                panel.confirm = None;
                                cx.notify();
                            }
                        })),
                ),
        )
    }

    fn detail(
        &self,
        mut body: Div,
        key: &str,
        document: &Document,
        window: &Window,
        cx: &mut Context<Desktop>,
    ) -> Div {
        let mut header = div()
            .flex()
            .items_center()
            .gap_2()
            .child(panel_link("skill-back", cx).label(tr("返回")).on_click(cx.listener(
                |this, _, _, cx| {
                    if let Some(panel) = &mut this.settings_view.skills {
                        panel.document = None;
                        panel.notice = None;
                        cx.notify();
                    }
                },
            )))
            .child(div().flex_1().min_w_0().font_weight(FontWeight::SEMIBOLD).child(key.to_owned()));
        if self.tab != Action::Installed
            && let Some(entry) = self.rows.iter().flatten().find(|row| row.identifier == key)
        {
            if !entry.installed && self.supports(Action::Install) {
                header = header.child(self.action_button(0, Action::Install, key, cx));
            } else if entry.installed {
                header = header.child(tr("已安装"));
            }
        }
        body = body.child(header);
        if !document.files.is_empty() {
            let files = document.files.join(", ");
            body = body
                .child(div().text_color(ink(MUTED)).child(format_text!("文件 · {files}", "Files · {files}")));
        }
        if document.content.is_empty() {
            return body.child(tr("暂无技能内容"));
        }
        // Render the original instructions as selectable, literal text, including
        // frontmatter. Uninstalled skills must not load remote Markdown images.
        body.child(
            div().p_3().rounded(px(4.)).bg(rgb(0xf5f7fb)).font_family(crate::theme::code_family()).child(
                markdown(
                    format!("skill-document-{key}").into(),
                    document.content.clone().into(),
                    true,
                    px(12.),
                    window,
                ),
            ),
        )
    }
}
