use std::collections::{HashSet, VecDeque};

use gpui::{App, AppContext, Context, Entity, ListState, SharedString, Subscription, Window};
use gpui_component::text::{TextView, TextViewState};

// Keep parsed documents near the viewport even when GPUI recycles their rows.
// Each occurrence owns its selection and focus, including repeated prompts.
struct Document {
    id: SharedString,
    state: Entity<TextViewState>,
    _observe: Subscription,
}

#[derive(Default)]
pub(super) struct TranscriptText {
    recent: VecDeque<Document>,
    pending: HashSet<usize>,
    expanded: HashSet<SharedString>,
}

pub(super) struct RowText<'a> {
    cache: &'a Entity<TranscriptText>,
    index: usize,
}

impl TranscriptText {
    pub(super) fn bind(
        list: &ListState,
        session: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let cache = window.use_keyed_state(format!("transcript-text-{session}"), cx, |_, _| {
            Self::default()
        });
        // List slots can move when an older page arrives. Documents belong to
        // messages, but readiness describes only this layout's slots.
        cache.update(cx, |cache, _| {
            cache.pending.clear();
            cache.recent.truncate(32);
        });
        let observed = cache.downgrade();
        list.set_item_measurement_readiness(move |index, cx| {
            observed
                .upgrade()
                .is_none_or(|cache| !cache.read(cx).pending.contains(&index))
        });
        cache
    }

    pub(super) fn row(cache: &Entity<Self>, index: usize) -> RowText<'_> {
        RowText { cache, index }
    }

    fn document(
        &mut self,
        id: SharedString,
        source: &str,
        cx: &mut Context<Self>,
    ) -> Entity<TextViewState> {
        let doc = if let Some(pos) = self.recent.iter().position(|doc| doc.id == id) {
            let doc = self.recent.remove(pos).unwrap();
            doc.state.update(cx, |state, cx| state.set_text(source, cx));
            doc
        } else {
            let state = cx.new(|cx| TextViewState::markdown(source, cx));
            let observe = cx.observe(&state, |_, _, cx| cx.notify());
            Document {
                id,
                state,
                _observe: observe,
            }
        };
        let state = doc.state.clone();
        self.recent.push_front(doc);
        state
    }
}

impl RowText<'_> {
    pub(super) fn view(&self, id: SharedString, source: SharedString, cx: &mut App) -> TextView {
        // gpui-base parses small replacements synchronously. A larger document
        // starts empty; never commit that placeholder as the row's real height.
        if source.len() <= 4096 {
            return TextView::markdown(id, source);
        }
        TextView::new(&self.state(id, &source, cx))
    }

    pub(super) fn state(
        &self,
        id: SharedString,
        source: &str,
        cx: &mut App,
    ) -> Entity<TextViewState> {
        self.cache.update(cx, |cache, cx| {
            let state = cache.document(id, source, cx);
            if source.len() > 4096 && state.read(cx).rendered_text().source().is_empty() {
                cache.pending.insert(self.index);
            }
            state
        })
    }

    pub(super) fn expanded(&self, id: &SharedString, cx: &App) -> bool {
        self.cache.read(cx).expanded.contains(id)
    }

    pub(super) fn toggle(&self, id: SharedString) -> impl Fn(&mut App) + use<> {
        let cache = self.cache.clone();
        move |cx| {
            cache.update(cx, |cache, cx| {
                if !cache.expanded.remove(&id) {
                    cache.expanded.insert(id.clone());
                }
                cx.notify();
            })
        }
    }
}
