//! Track the one requested game independently from unrelated brain turns.
use super::super::{activity::Target, pet_controller::BubbleKind};
use super::*;
use crate::{
    pet_games::{GameBuild, Invite},
    session_activity::{Agent, Kind},
};

impl Desktop {
    pub(in crate::app) fn pet_game_build(&self) -> Option<&GameBuild> {
        let soul = self.settings.display.pet.souls.get(&self.pet_slug())?;
        soul.game_build
            .as_ref()
            .filter(|job| Some(job.session.as_str()) == soul.brain_session.as_deref())
    }

    pub(super) fn pet_game_make(&mut self, cx: &mut Context<Self>) {
        if self.pet_game_build().is_some() {
            return;
        }
        let Some(idea) = self.pet.games.idea.as_ref() else {
            return;
        };
        let idea = idea.read(cx).value().to_string();
        let job = GameBuild {
            id: format!("game-{}", &uuid::Uuid::new_v4().simple().to_string()[..16]),
            session: self.pet_brain_key().unwrap_or_default().to_owned(),
            started: chrono::Utc::now().timestamp(),
            agent: None,
        };
        let text = job.request(&idea, &self.pet_slug(), is_english());
        let files = if self
            .pet
            .skills
            .needs_attachment(super::super::pet_skills::PetSkill::Games)
        {
            self.pet_games_skill_file().into_iter().collect()
        } else {
            Vec::new()
        };
        if !job.session.is_empty() && self.pet_brain_tell(text, files, cx) {
            self.pet.games.idea = None;
            if let Some(s) = self.sessions.get_mut(&job.session) {
                s.activity.agents_read = false;
            }
            self.pet_soul().game_build = Some(job);
            self.persist(cx);
            self.pet_say(
                tr("好！我去做个新游戏～").to_owned(),
                None,
                BubbleKind::Info,
            );
        } else {
            self.pet_say(
                tr("我现在有点忙，等会儿再让我做吧").to_owned(),
                None,
                BubbleKind::Info,
            );
        }
        self.pet_repaint(cx);
    }

    fn game_worker(&self, job: &GameBuild) -> Option<&Agent> {
        let s = self.sessions.get(&job.session)?;
        s.activity
            .agents
            .iter()
            .find(|a| job.matches(&a.id, &a.title))
    }

    fn failed_game_job(&self, job: &GameBuild) -> bool {
        self.sessions.get(&job.session).is_some_and(|s| {
            s.activity
                .failed_goals
                .iter()
                .any(|goal| job.matches("", goal))
        })
    }

    pub(in crate::app) fn pet_game_build_tick(&mut self, cx: &mut Context<Self>) {
        let Some(job) = self.pet_game_build().cloned() else {
            return;
        };
        self.refresh_work(&job.session, Kind::Agents, false);
        if let Some(worker) = self.game_worker(&job) {
            if worker.controllable && job.agent.as_ref() != Some(&worker.id) {
                let mut updated = job;
                updated.agent = Some(worker.id.clone());
                self.pet_soul().game_build = Some(updated);
                self.persist(cx);
            }
            return;
        }
        if self.failed_game_job(&job) || self.out.is_none() {
            return;
        }
        if self
            .pet
            .games
            .remote
            .iter()
            .any(|g| g.id == job.id && g.folder.is_some())
        {
            self.pet_soul().game_build = None;
            self.persist(cx);
            self.pet_game_invite(
                Invite {
                    game: job.id,
                    say: None,
                },
                true,
            );
            self.pet_repaint(cx);
            cx.notify();
        }
    }

    fn pet_build_details(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let Some(job) = self.pet_game_build().cloned() else {
            return;
        };
        self.pet_open_brain(window, cx);
        let Some(worker) = self.game_worker(&job).filter(|w| w.controllable) else {
            return;
        };
        let id = worker.id.clone();
        let Some(s) = self.sessions.get_mut(&job.session) else {
            return;
        };
        s.activity.agents_open = true;
        if s.activity.expanded_agent.as_ref() != Some(&id) {
            let target = Target::new(&job.session, s, &id);
            self.toggle_agent(&target, window, cx);
        }
    }

    pub(super) fn pet_build_controls(&self, job: &GameBuild, cx: &mut Context<Self>) -> Div {
        let s = self.sessions.get(&job.session);
        let live = s.filter(|s| self.out.is_some() && s.attached && !s.uncertain && !s.loading);
        let worker = self.game_worker(job);
        let settled = live.is_some_and(|s| {
            !s.running
                && !s.submitting
                && s.queued.is_empty()
                && s.prompts.is_empty()
                && s.activity.agents_read
        }) && worker.is_none()
            && !self.pet.brain.thinking();
        let label = match worker {
            _ if live.is_none() => tr("正在连接…"),
            Some(a) if a.stop_requested => tr("已请求停止"),
            Some(a) if a.queued => tr("排队中"),
            Some(_) => tr("后台开发中"),
            None if self.failed_game_job(job) => tr("开发已停止，打开会话查看详情"),
            None if settled => tr("未检测到开发任务，等待游戏同步"),
            None => tr("正在确认开发状态…"),
        };
        let elapsed = (chrono::Utc::now().timestamp() - job.started).max(0) / 60;
        let mut status = format_text!("{label} · {elapsed} 分钟", "{label} · {elapsed} min");
        if let Some(agent) = worker {
            let tool = match agent.tool.as_ref() {
                "image_generate" => tr("绘制素材"),
                "vision_analyze" => tr("检查画面"),
                "write_file" | "patch" => tr("编写文件"),
                "terminal" => tr("运行命令"),
                "read_file" | "search_files" => tr("查看文件"),
                _ => "",
            };
            for item in [agent.model.as_ref(), tool] {
                if !item.is_empty() {
                    status.push_str(" · ");
                    status.push_str(item);
                }
            }
        }
        let id = job.id.clone();
        div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w(px(160.))
                    .text_size(px(11.5))
                    .text_color(ink(MUTED))
                    .child(status),
            )
            .child(
                control(
                    "pet-game-details",
                    if worker.is_some_and(|w| w.controllable) {
                        tr("详情与控制")
                    } else {
                        tr("打开会话")
                    },
                )
                .on_click(cx.listener(|this, _, window, cx| this.pet_build_details(window, cx))),
            )
            .when(settled, |bar| {
                bar.child(
                    control("pet-game-dismiss", tr("结束跟踪")).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if this
                                .pet_game_build()
                                .is_some_and(|j| j.id == id && this.game_worker(j).is_none())
                            {
                                this.pet_soul().game_build = None;
                                this.persist(cx);
                                cx.notify();
                            }
                        },
                    )),
                )
            })
    }

    pub(super) fn pet_confirm_brain_reset(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let Some(job) = self.pet_game_build() else {
            return self.pet_reset_brain(cx);
        };
        let id = job.id.clone();
        let view = cx.weak_entity();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let (view, id) = (view.clone(), id.clone());
            dialog
                .confirm()
                .title(tr("重置会话可能中断游戏开发，仍要重置吗？"))
                .cancel_text(tr("取消"))
                .ok_text(tr("重置"))
                .on_ok(move |_, _, cx| {
                    let _ = view.update(cx, |this, cx| {
                        if this.pet_game_build().is_some_and(|j| j.id == id) {
                            this.pet_reset_brain(cx);
                        }
                    });
                    true
                })
        });
    }
}
