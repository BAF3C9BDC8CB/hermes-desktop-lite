use crate::i18n::text as tr;

use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use gpui::{Entity, ScrollHandle, SharedString, Subscription};
use gpui_component::input::InputState;
use serde_json::Value;

use crate::session::{compact_preview, string};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Processes,
    Agents,
}

impl Kind {
    pub const ALL: [Self; 2] = [Self::Processes, Self::Agents];

    pub fn method(self) -> &'static str {
        match self {
            Self::Processes => "process.list",
            Self::Agents => "subagent.list",
        }
    }
}

#[derive(Default)]
pub struct Poll {
    pending: bool,
    last: Option<Instant>,
    unavailable: bool,
}

impl Poll {
    pub fn start(&mut self, gap: Duration) -> bool {
        if self.pending || self.unavailable || self.last.is_some_and(|last| last.elapsed() < gap) {
            return false;
        }
        self.pending = true;
        self.last = Some(Instant::now());
        true
    }

    pub fn settle(&mut self, error: Option<&Value>) {
        self.pending = false;
        self.unavailable = error.is_some_and(|error| error["code"] == -32601);
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Process {
    pub id: String,
    pub title: SharedString,
    pub output: SharedString,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Agent {
    pub id: String,
    pub controllable: bool,
    pub accepting_steer: bool,
    pub stop_requested: bool,
    pub title: SharedString,
    pub tool: SharedString,
    pub model: SharedString,
    pub queued: bool,
    pub depth: usize,
}

#[derive(Default, PartialEq, Eq)]
pub struct Transcript {
    pub available: bool,
    pub text: SharedString,
    pub truncated: bool,
}

impl Transcript {
    pub fn read(response: &Value, id: &str) -> Self {
        if response["subagent_id"] != id || response["available"] != true {
            return Self::default();
        }
        let text = string(response, "text");
        let start = text.ceil_char_boundary(text.len().saturating_sub(16_384));
        Self {
            available: true,
            text: text[start..].trim_end().replace('\r', "").into(),
            truncated: start > 0 || response["truncated"] == true,
        }
    }
}

pub struct AgentPanel {
    pub input: Entity<InputState>,
    pub _events: Subscription,
    pub scroll: ScrollHandle,
    pub transcript: Option<Transcript>,
    pub steer_queued: bool,
}

#[derive(Default)]
pub struct Activity {
    pub processes: Vec<Process>,
    pub agents: Vec<Agent>,
    pub processes_open: bool,
    pub agents_open: bool,
    pub detail: Option<String>,
    pub expanded_agent: Option<String>,
    pub panels: HashMap<String, AgentPanel>,
    pub agent_revision: u64,
    pub process_revision: u64,
    pub processes_read: bool,
    pub agents_read: bool,
    pub failed_goals: Vec<String>,
    process_poll: Poll,
    agent_poll: Poll,
    retired_agents: HashSet<String>,
}

impl Activity {
    pub fn running_agent(&self, id: &str) -> Option<&Agent> {
        self.agents
            .iter()
            .find(|agent| agent.id == id && agent.controllable)
    }

    fn prune_panels(&mut self) {
        self.panels.retain(|id, _| {
            self.agents
                .iter()
                .any(|agent| agent.id == *id && agent.controllable)
        });
        if self
            .expanded_agent
            .as_ref()
            .is_some_and(|id| !self.panels.contains_key(id))
        {
            self.expanded_agent = None;
        }
    }

    pub fn has_work(&self) -> bool {
        !self.processes.is_empty() || !self.agents.is_empty()
    }

    pub fn poll(&mut self, kind: Kind) -> &mut Poll {
        match kind {
            Kind::Processes => &mut self.process_poll,
            Kind::Agents => &mut self.agent_poll,
        }
    }

    pub fn process_stopped(&mut self, id: &str) {
        self.processes.retain(|p| p.id != id);
        if self.detail.as_deref() == Some(id) {
            self.detail = None;
        }
        // An older process.list response must not restore a confirmed stop.
        self.process_revision = self.process_revision.wrapping_add(1);
    }

    pub fn replace_processes(&mut self, response: &Value, revision: u64) {
        if self.process_revision != revision {
            return;
        }
        let Some(rows) = response["processes"].as_array() else {
            return;
        };
        self.processes_read = true;
        self.processes = rows
            .iter()
            .filter_map(|row| {
                if row["status"] != "running" {
                    return None;
                }
                let id = string(row, "session_id");
                if id.is_empty() {
                    return None;
                }
                let title = string(row, "command")
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .trim();
                let output = row["output_tail"]
                    .as_str()
                    .or_else(|| row["output_preview"].as_str())
                    .unwrap_or_default();
                let output = output.trim().replace('\r', "");
                let limit = output.ceil_char_boundary(output.len().saturating_sub(6_000));
                Some(Process {
                    id: id.to_owned(),
                    title: if title.is_empty() {
                        tr("后台进程").into()
                    } else {
                        compact_preview(title, 200)
                    },
                    output: output[limit..].to_owned().into(),
                })
            })
            .collect();
        if self.processes.is_empty() {
            self.detail = None;
        }
    }

    pub fn replace_agents(&mut self, response: &Value, revision: u64) {
        let Some(rows) = response["subagents"].as_array() else {
            return;
        };
        if self.agent_revision != revision {
            return;
        }
        self.agents_read = true;
        self.failed_goals = response["delegations"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| row["goal"].as_str())
            .map(|goal| goal.chars().take(220).collect())
            .collect();
        self.agents = rows
            .iter()
            .filter_map(|row| {
                if !matches!(string(row, "status"), "running" | "queued") {
                    return None;
                }
                let id = agent_id(row)?;
                if self.retired_agents.contains(&id) {
                    return None;
                }
                let previous = self.agents.iter().find(|agent| agent.id == id);
                Some(agent_row(id, row, previous, row["status"] == "queued"))
            })
            .collect();
        self.prune_panels();
    }

    pub fn agent_event(&mut self, kind: &str, payload: &Value) {
        let Some(id) = agent_id(payload) else {
            return;
        };
        if kind == "subagent.complete"
            || matches!(
                string(payload, "status"),
                "completed" | "failed" | "timeout" | "cancelled" | "interrupted"
            )
        {
            self.agents.retain(|agent| agent.id != id);
            self.retired_agents.insert(id);
        } else if !self.retired_agents.contains(&id) {
            let previous = self.agents.iter().position(|agent| agent.id == id);
            let queued = kind == "subagent.spawn_requested" || payload["status"] == "queued";
            let agent = agent_row(id, payload, previous.map(|i| &self.agents[i]), queued);
            if let Some(index) = previous {
                self.agents[index] = agent;
            } else {
                self.agents.push(agent);
            }
        } else {
            return;
        }
        self.agent_revision = self.agent_revision.wrapping_add(1);
        self.prune_panels();
    }
}

fn agent_id(payload: &Value) -> Option<String> {
    let id = string(payload, "subagent_id").trim();
    if !id.is_empty() {
        return Some(id.to_owned());
    }
    let goal = string(payload, "goal");
    (!goal.is_empty()).then(|| {
        format!(
            "{}:{}:{goal}",
            string(payload, "parent_id"),
            payload["task_index"].as_u64().unwrap_or(0)
        )
    })
}

fn agent_row(id: String, payload: &Value, previous: Option<&Agent>, queued: bool) -> Agent {
    let title = string(payload, "goal").trim();
    let tool = payload["tool_name"]
        .as_str()
        .or_else(|| payload["last_tool"].as_str())
        .or_else(|| payload["output_tail"].as_array()?.last()?["tool"].as_str())
        .unwrap_or_default();
    let model = string(payload, "model").trim();
    Agent {
        // Goal-based keys identify display rows only. Never send them to a control RPC.
        controllable: !queued && !string(payload, "subagent_id").trim().is_empty(),
        stop_requested: previous.is_some_and(|agent| agent.stop_requested),
        accepting_steer: payload["accepting_steer"]
            .as_bool()
            .or_else(|| previous.map(|agent| agent.accepting_steer))
            .unwrap_or(true),
        id,
        title: if title.is_empty() {
            previous
                .map(|row| row.title.clone())
                .unwrap_or_else(|| tr("子代理").into())
        } else {
            compact_preview(title, 220)
        },
        tool: if tool.is_empty() {
            previous.map(|row| row.tool.clone()).unwrap_or_default()
        } else {
            compact_preview(tool, 70)
        },
        model: if model.is_empty() {
            previous.map(|row| row.model.clone()).unwrap_or_default()
        } else {
            compact_preview(model, 70)
        },
        queued,
        depth: payload["depth"]
            .as_u64()
            .and_then(|value| usize::try_from(value).ok())
            .or_else(|| previous.map(|row| row.depth))
            .unwrap_or(0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_running_children_with_wire_ids_are_controllable() {
        let mut work = Activity::default();
        work.replace_agents(
            &json!({"subagents": [
                {"goal":"legacy", "status":"running"},
                {"subagent_id":"waiting", "status":"queued"},
                {"subagent_id":"child", "status":"running", "accepting_steer":false}
            ]}),
            0,
        );
        assert_eq!(work.agents.len(), 3);
        assert!(work.running_agent(&work.agents[0].id).is_none());
        assert!(work.running_agent("waiting").is_none());
        work.agent_event(
            "subagent.tool",
            &json!({"subagent_id":"child","tool_name":"read"}),
        );
        assert!(!work.running_agent("child").unwrap().accepting_steer);
        work.agent_event("subagent.start", &json!({"subagent_id":"waiting"}));
        assert!(work.running_agent("waiting").unwrap().accepting_steer);
        work.agent_event("subagent.complete", &json!({"subagent_id":"child"}));
        assert!(work.running_agent("child").is_none());
        assert!(work.running_agent("waiting").is_some());
    }

    #[test]
    fn transcript_is_bounded_and_belongs_to_the_requested_child() {
        let reply = json!({"subagent_id":"a","available":true,"text":"界".repeat(5500)});
        let tail = Transcript::read(&reply, "a");
        assert!(tail.available && tail.truncated);
        assert_eq!(tail.text.len(), 16_383);
        assert!(!Transcript::read(&reply, "b").available);
        let pending = json!({"subagent_id":"a","available":false,"text":"ignore"});
        assert!(Transcript::read(&pending, "a").text.is_empty());
        let partial =
            json!({"subagent_id":"a","available":true,"text":"tool\r\nresult\n","truncated":true});
        let tail = Transcript::read(&partial, "a");
        assert!(tail.truncated);
        assert_eq!(tail.text.as_ref(), "tool\nresult");
    }

    #[test]
    fn stale_process_list_cannot_restore_a_stopped_job() {
        let mut work = Activity::default();
        let list = json!({"processes":[
            {"session_id":"one","status":"running"},
            {"session_id":"two","status":"running"}
        ]});
        work.replace_processes(&list, 0);
        work.detail = Some("one".into());
        work.process_stopped("one");
        work.replace_processes(&list, 0);
        assert!(work.detail.is_none());
        assert_eq!(work.processes.len(), 1);
        assert_eq!(work.processes[0].id, "two");
    }
}
