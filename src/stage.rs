//! The main window's root view. With a live theme's motion on, it paints the
//! theme's backdrop and the weather's back layer, then the desktop from its
//! view cache, then the weather's front layer. Animating notifies only the
//! front layer, so each frame repaints the two layers and replays the
//! desktop instead of laying the whole interface out again.

use gpui::{
    AppContext, Context, Entity, IntoElement, ParentElement, Render, StyleRefinement, Styled,
    Subscription, Window, div,
};

use super::Desktop;

pub struct Stage {
    desktop: Entity<Desktop>,
    front: Entity<crate::ambience::Layer>,
    _visibility: Subscription,
}

impl Stage {
    pub fn new(desktop: Entity<Desktop>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let front = cx.new(|_| crate::ambience::Layer);
        // The front layer stops animating while the window cannot be seen.
        let wake = front.downgrade();
        let visibility = window.observe_window_visibility(move |visibility, _, cx| {
            if visibility.is_visible() {
                let _ = wake.update(cx, |_, cx| cx.notify());
            }
        });
        Self { desktop, front, _visibility: visibility }
    }
}

impl Render for Stage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let desktop = self.desktop.read(cx);
        let effect = desktop.ambient_effect();
        crate::ambience::set_effect(effect, window);
        crate::ambience::set_frame_rate(desktop.motion_frame_rate());
        let Some(effect) = effect else {
            return div().size_full().child(self.desktop.clone());
        };
        div()
            .size_full()
            .relative()
            .child(desktop.ambient_backdrop(effect, window))
            .child(crate::ambience::back_layer())
            .child(self.desktop.clone().cached(StyleRefinement::default().size_full()))
            .child(self.front.clone())
    }
}
