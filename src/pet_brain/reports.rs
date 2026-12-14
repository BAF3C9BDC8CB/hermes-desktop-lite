//! Report timing and pending observations belong to one brain session.
use super::{Brain, Duration, Instant};

const LONG_TURN: Duration = Duration::from_secs(120);
const AFTER_TURN: Duration = Duration::from_secs(120);

impl Brain {
    pub(in crate::app) fn last_report(&self) -> Option<Instant> {
        self.last_report
    }

    pub(in crate::app) fn discard_reports(&mut self) {
        self.capture_generation = self.capture_generation.wrapping_add(1);
        for (path, _) in self.glances.drain(..) {
            let _ = std::fs::remove_file(path);
        }
        self.inbox.clear();
        self.dropped = 0;
        self.urgent = false;
        self.noteworthy = false;
        self.persona_dirty = false;
        self.focus = None;
        self.focus_since = None;
        self.reported_focus = None;
        self.glanced_focus = None;
        self.last_fingerprint = None;
        self.away_since = None;
        self.busy_since = None;
        self.busy_told = 0;
    }

    pub(super) fn finish_turn(&mut self, now: Instant) {
        if self
            .waiting
            .as_ref()
            .is_some_and(|w| now.duration_since(w.since) >= LONG_TURN)
        {
            self.report_after = Some(now + AFTER_TURN);
        }
        self.waiting = None;
    }

    pub(super) fn reports_allowed(&self, interval: u32, now: Instant) -> bool {
        interval != 0 && self.report_after.is_none_or(|until| now >= until)
    }
}

impl super::Desktop {
    /// Something the pet noticed. Urgent notes are reported sooner.
    pub(in crate::app) fn pet_brain_note(&mut self, text: String, urgent: bool) {
        if self.pet_brain_inbox(text) {
            self.pet.brain.noteworthy = true;
            self.pet.brain.urgent |= urgent;
        }
    }

    /// Background noticed in passing (a window switch, a song): it rides
    /// along with the next report and never earns one quickly by itself.
    pub(in crate::app) fn pet_brain_aside(&mut self, text: String) {
        self.pet_brain_inbox(text);
    }

    fn pet_brain_inbox(&mut self, text: String) -> bool {
        if self.settings.display.pet.brain.report_secs == 0 || !self.pet_brain_ready() {
            return false;
        }
        let brain = &mut self.pet.brain;
        if brain.inbox.last().is_some_and(|(_, last)| *last == text) {
            return false;
        }
        brain.inbox.push((super::now_label(), text));
        if brain.inbox.len() > super::INBOX_CAP {
            brain.inbox.remove(0);
            brain.dropped += 1;
        }
        true
    }
}
#[cfg(test)]
mod report_tests {
    use super::super::Waiting;
    use super::*;

    #[test]
    fn long_turns_delay_even_urgent_reports_but_short_turns_do_not() {
        let now = Instant::now();
        let mut brain = Brain::default();
        brain.waiting = Some(Waiting { since: now });
        brain.finish_turn(now + Duration::from_secs(1));
        assert!(brain.reports_allowed(60, now + Duration::from_secs(2)));
        brain.waiting = Some(Waiting { since: now });
        let end = now + Duration::from_secs(3600);
        brain.finish_turn(end);
        assert!(!brain.reports_allowed(60, end + Duration::from_secs(119)));
        assert!(brain.reports_allowed(60, end + Duration::from_secs(120)));
    }

    #[test]
    fn off_discards_unsent_observations_but_keeps_the_current_turn() {
        let mut b = Brain::default();
        b.inbox.push(("15:00".into(), "event".into()));
        b.urgent = true;
        b.noteworthy = true;
        b.waiting = Some(Waiting {
            since: Instant::now(),
        });
        b.discard_reports();
        assert!(!b.reports_allowed(0, Instant::now()));
        assert!(b.inbox.is_empty() && !b.urgent && !b.noteworthy && b.thinking());
    }
}
