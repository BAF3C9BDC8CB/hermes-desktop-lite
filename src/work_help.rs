//! Explicit handoff requests use the gateway's normal single-question protocol.
use super::*;
use crate::{
    app::clarify::choice_label,
    session::{ClarifyQuestion, PromptRoute, Session},
};

#[derive(Clone, PartialEq)]
pub(super) struct Help {
    key: String,
    runtime: String,
    generation: u64,
    prompt: String,
    route: Value,
    question: ClarifyQuestion,
    answer: &'static str,
}

impl Help {
    fn read(key: &str, session: &Session, id: &str) -> Option<Self> {
        let prompt = session.prompts.get(id)?;
        let [q] = prompt.questions.as_slice() else {
            return None;
        };
        let [done, stop] = q.choices.as_slice() else {
            return None;
        };
        if !prompt.clarify || q.multi || !prompt.submitted_answers.is_empty() {
            return None;
        }
        let answer = match (choice_label(done), choice_label(stop)) {
            ("已完成，继续", "停止电脑操作") if q.text.starts_with("工作屏协助") => {
                "已完成，继续"
            }
            ("Done, continue", "Stop computer use") if q.text.starts_with("Work screen help") => {
                "Done, continue"
            }
            _ => return None,
        };
        let route = match &prompt.route {
            PromptRoute::Canonical {
                id,
                generation,
                kind,
            } if kind == "clarify" && *generation == session.generation => {
                json!(["canonical", id, generation])
            }
            PromptRoute::Request(id) => json!(["request", id]),
            _ => return None,
        };
        Some(Self {
            key: key.into(),
            runtime: session.runtime.clone(),
            generation: session.generation,
            prompt: id.into(),
            route,
            question: q.clone(),
            answer,
        })
    }

    pub(super) fn current(&self, sessions: &HashMap<String, Session>) -> bool {
        sessions
            .get(&self.key)
            .and_then(|s| Self::read(&self.key, s, &self.prompt))
            .as_ref()
            == Some(self)
    }

    pub(super) fn message(&self) -> &str {
        let text = self.question.text.as_str();
        text.strip_prefix("工作屏协助")
            .or_else(|| text.strip_prefix("Work screen help"))
            .unwrap_or(text)
            .trim_start_matches([' ', '·', '：', ':', '—'])
    }
}

impl Desktop {
    pub(in crate::app) fn handled_work_question(&self, key: &str, id: &str) -> bool {
        self.device
            .work
            .as_ref()
            .and_then(|w| w.help.as_ref().or_else(|| w.answered.as_ref().filter(|_| {
                self.pending.values().any(|call| matches!(call,crate::app::Call::Answer(k,p) if k == key && p == id))
            })))
            .is_some_and(|h| h.key == key && h.prompt == id && h.current(&self.sessions))
    }

    pub(in crate::app) fn sync_work_help(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = self.device.work.as_mut() else {
            return;
        };
        if w.closing || w.return_pending || !self.device.screen_turns.contains(&w.owner) {
            return;
        }
        // Only mirror an outstanding question. Showing or closing the card must
        // never pause the device, choose a window or change its placement.
        let next = self
            .sessions
            .iter()
            .find(|(k, s)| **k == w.owner || s.runtime == w.owner)
            .filter(|(_, s)| {
                s.attached
                    && !s.loading
                    && !w.paused
                    && !w.on_main()
                    && w.status["display_active"] == true
            })
            .and_then(|(key, s)| s.prompts.keys().find_map(|id| Help::read(key, s, id)))
            .filter(|h| w.answered.as_ref() != Some(h));
        if next != w.help {
            w.help = next;
            if w.show_preview {
                self.watch_work(window, cx);
            }
            cx.notify();
        }
    }

    pub(super) fn finish_work_help(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = self.device.work.as_mut() else {
            return;
        };
        if w.closing || w.busy || w.paused || w.return_pending {
            return;
        }
        let Some(help) = w
            .help
            .as_ref()
            .filter(|h| h.current(&self.sessions))
            .cloned()
        else {
            return;
        };
        w.answered = Some(help.clone());
        w.help = None;
        if w.show_preview {
            self.watch_work(window, cx);
        }
        self.send_question_answers(
            help.key,
            help.prompt,
            [(help.question.id, Some(help.answer.into()))]
                .into_iter()
                .collect(),
            false,
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_is_bound_to_question_and_turn() {
        let mut s = Session::default();
        s.runtime = "chat".into();
        s.generation = 7;
        let mut q = json!({"prompt_id":"p", "execution_generation":7,
            "question":"工作屏协助 · 请在主屏完成登录", "choices":["已完成，继续 (Recommended)","停止电脑操作"]});
        s.canonical_prompt("clarify", &q);
        let h = Help::read("key", &s, "p").unwrap();
        assert_eq!(h.message(), "请在主屏完成登录");
        let mut sessions = HashMap::from([("key".into(), s)]);
        assert!(h.current(&sessions));
        let s = sessions.get_mut("key").unwrap();
        s.generation += 1;
        assert!(!h.current(&sessions));
        q["question"] = json!("Continue another task?");
        q["execution_generation"] = json!(8);
        let s = sessions.get_mut("key").unwrap();
        s.canonical_prompt("clarify", &q);
        assert!(Help::read("key", s, "p").is_none());
    }

    #[test]
    fn legacy_question_preserves_wire_id_and_rejects_batches() {
        let mut s = Session::default();
        let q = json!({"qid":"q0","question":"Work screen help · Sign in locally",
            "choices":["Done, continue","Stop computer use"]});
        let mut req = json!({"id":7,"method":"clarify","params":{"questions":[q]}});
        assert!(s.server_request(&req));
        let h = Help::read("key", &s, "7").unwrap();
        assert_eq!(h.question.id, "q0");
        req["params"]["questions"] = json!([q, q]);
        s.server_request(&req);
        assert!(Help::read("key", &s, "7").is_none());
    }
}
