use super::{TimelineItem, at_bottom, splice_older_page};
use gpui::{ListAlignment, ListOffset, ListState, px};

fn items(count: usize) -> Vec<TimelineItem> {
    (0..count)
        .map(|i| TimelineItem {
            rows: i..i + 1,
            receipt: None,
        })
        .collect()
}

#[cfg(windows)]
#[test]
#[ignore = "requires a Windows graphics session"]
fn wrapped_prompt_expands_and_collapses_without_folding_its_neighbors() {
    use super::super::{transcript_text::TranscriptText, view::prompt_preview};
    use gpui::{
        Context, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput, Render, Window,
        WindowOptions, list, point, prelude::*,
    };
    use std::{cell::Cell, rc::Rc};

    struct Chat(ListState);
    impl Render for Chat {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let cache = TranscriptText::bind(&self.0, "preview", window, cx);
            list(self.0.clone(), move |index, window, app| {
                let row = TranscriptText::row(&cache, index);
                let text = if index == 0 {
                    "短消息".to_owned()
                } else {
                    "这是自然换行的中文消息。".repeat(12)
                };
                let bubble = gpui::div()
                    .id(("message-body", index))
                    .relative()
                    .w_full()
                    .px(px(12.))
                    .py(px(8.))
                    .text_size(px(16.))
                    .line_height(px(22.));
                prompt_preview(
                    bubble,
                    &row,
                    format!("row-{index}").into(),
                    &text,
                    None,
                    px(16.),
                    window,
                    app,
                    |_| {},
                )
                .into_any_element()
            })
            .with_sizing_behavior(gpui::ListSizingBehavior::Auto)
            .w(px(320.))
            .h(px(600.))
        }
    }

    let completed = Rc::new(Cell::new(false));
    let success = completed.clone();
    gpui_platform::application().run(move |cx| {
        gpui_component::init(cx);
        let handle = cx
            .open_window(
                WindowOptions {
                    focus: false,
                    ..Default::default()
                },
                |_, cx| cx.new(|_| Chat(ListState::new(3, ListAlignment::Top, px(260.)))),
            )
            .unwrap();
        let state = handle.entity(cx).unwrap().read(cx).0.clone();
        gpui::AnyWindowHandle::from(handle)
            .update(cx, |_, window, cx| {
                let draw = |window: &mut Window, cx: &mut gpui::App| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                    window.draw(cx).clear(cx);
                };
                draw(window, cx);
                let bounds = |index| state.bounds_for_item(index).unwrap();
                let height = bounds(1).size.height;
                assert!(bounds(0).size.height < height);
                assert!((height - px(126.)).abs() <= px(1.), "{height:?}");
                for (expand, drag) in [(false, true), (true, false), (false, false)] {
                    let position = if expand || drag {
                        bounds(1).origin + point(px(40.), px(20.))
                    } else {
                        point(bounds(1).center().x, bounds(1).bottom() - px(16.))
                    };
                    window.dispatch_event(
                        PlatformInput::MouseDown(MouseDownEvent {
                            position,
                            button: MouseButton::Left,
                            click_count: 1,
                            ..Default::default()
                        }),
                        cx,
                    );
                    let position = if drag {
                        let end = position + point(px(80.), px(0.));
                        window.dispatch_event(
                            PlatformInput::MouseMove(gpui::MouseMoveEvent {
                                position: end,
                                pressed_button: Some(MouseButton::Left),
                                ..Default::default()
                            }),
                            cx,
                        );
                        end
                    } else {
                        position
                    };
                    window.dispatch_event(
                        PlatformInput::MouseUp(MouseUpEvent {
                            position,
                            button: MouseButton::Left,
                            click_count: 1,
                            ..Default::default()
                        }),
                        cx,
                    );
                    draw(window, cx);
                    if expand {
                        assert!(bounds(1).size.height > height + px(22.));
                    } else {
                        assert!((bounds(1).size.height - height).abs() < px(1.));
                    }
                    assert!((bounds(2).size.height - height).abs() < px(1.));
                }
            })
            .unwrap();
        success.set(true);
        cx.quit();
    });
    assert!(completed.get());
}

#[test]
fn repeated_prepends_keep_the_same_message_and_pixel_with_unmeasured_rows() {
    let state = ListState::new(80, ListAlignment::Top, px(260.));
    let mut timeline = items(80);
    for _ in 0..3 {
        state.scroll_to(ListOffset {
            item_ix: 2,
            offset_in_item: px(1725.),
        });
        let next = items(timeline.len() + 79);
        assert!(splice_older_page(&state, &timeline, &next, 79));
        assert_eq!(
            state.logical_scroll_top(),
            ListOffset {
                item_ix: 81,
                offset_in_item: px(1725.)
            }
        );
        assert!(!at_bottom(&state));
        timeline = next;
    }
}

#[cfg(windows)]
#[test]
#[ignore = "requires a Windows graphics session"]
fn wheel_crosses_three_pages_without_following_the_tail() {
    use gpui::{
        Context, IntoElement, PlatformInput, Render, ScrollDelta, ScrollEvent, Window,
        WindowOptions, div, list, point, prelude::*,
    };
    use std::{cell::Cell, rc::Rc};

    struct Chat {
        list: ListState,
        timeline: Vec<TimelineItem>,
        pages: usize,
        following: bool,
    }

    impl Render for Chat {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .w(px(360.))
                .h(px(260.))
                .on_scroll(cx.listener(|chat, event: &ScrollEvent, _, cx| {
                    let y = event.delta.pixel_delta(px(20.)).y;
                    let Some(nav) = super::wheel_navigation(&chat.list, y) else {
                        return;
                    };
                    chat.following = nav.following;
                    let top = chat.list.logical_scroll_top();
                    if nav.load_older && chat.pages < 3 {
                        let next = items(chat.timeline.len() + 79);
                        assert!(splice_older_page(&chat.list, &chat.timeline, &next, 79));
                        let anchored = chat.list.logical_scroll_top();
                        assert_eq!(anchored.item_ix, top.item_ix + 79);
                        assert_eq!(anchored.offset_in_item, top.offset_in_item);
                        chat.timeline = next;
                        chat.pages += 1;
                    }
                    cx.notify();
                }))
                .child(
                    list(self.list.clone(), |_, _, _| {
                        div().w_full().h(px(45.)).into_any_element()
                    })
                    .with_sizing_behavior(gpui::ListSizingBehavior::Auto)
                    .w(px(360.))
                    .h(px(260.)),
                )
        }
    }

    let completed = Rc::new(Cell::new(false));
    let success = completed.clone();
    gpui_platform::application().run(move |cx| {
        let handle = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::new(
                        point(px(0.), px(0.)),
                        gpui::size(px(360.), px(260.)),
                    ))),
                    show: true,
                    focus: false,
                    ..Default::default()
                },
                |_, cx| {
                    cx.new(|_| Chat {
                        list: ListState::new(80, ListAlignment::Top, px(260.)),
                        timeline: items(80),
                        pages: 0,
                        following: true,
                    })
                },
            )
            .unwrap();
        let chat = handle.entity(cx).unwrap();
        gpui::AnyWindowHandle::from(handle)
            .update(cx, |_, window, cx| {
                assert!(
                    window.viewport_size().height > px(0.),
                    "empty native viewport {:?}",
                    window.viewport_size()
                );
                chat.read(cx).list.scroll_to_end();
                window.refresh();
                window.draw(cx).clear(cx);
                let viewport = chat.read(cx).list.viewport_bounds();
                assert!(viewport.size.height > px(0.), "unlaid list: {viewport:?}");
                let mut previous = chat.read(cx).list.logical_scroll_top().item_ix as isize;
                for _ in 0..300 {
                    window.dispatch_event(
                        PlatformInput::Scroll(ScrollEvent {
                            position: viewport.center(),
                            delta: ScrollDelta::Pixels(point(px(0.), px(70.))),
                            ..Default::default()
                        }),
                        cx,
                    );
                    window.draw(cx).clear(cx);
                    let view = chat.read(cx);
                    assert!(
                        !view.following,
                        "wheel at {:?}, top {:?}, previous {previous}, viewport {viewport:?}",
                        window.mouse_position(),
                        view.list.logical_scroll_top()
                    );
                    let logical = view.list.logical_scroll_top().item_ix as isize
                        - (view.pages * 79) as isize;
                    assert!(
                        logical <= previous,
                        "wheel jumped from {previous} to {logical}"
                    );
                    previous = logical;
                    if view.pages == 3 {
                        break;
                    }
                }
                assert_eq!(chat.read(cx).pages, 3);
                for _ in 0..400 {
                    window.dispatch_event(
                        PlatformInput::Scroll(ScrollEvent {
                            position: viewport.center(),
                            delta: ScrollDelta::Pixels(point(px(0.), px(-100.))),
                            ..Default::default()
                        }),
                        cx,
                    );
                    window.draw(cx).clear(cx);
                    if chat.read(cx).following {
                        break;
                    }
                }
                assert!(
                    chat.read(cx).following,
                    "scrolling to the last message should resume following"
                );
            })
            .unwrap();
        success.set(true);
        cx.quit();
    });
    assert!(completed.get());
}

#[cfg(windows)]
#[test]
#[ignore = "requires a Windows graphics session"]
fn long_prompt_round_trip_preserves_pixel_offset() {
    use gpui::{
        Context, IntoElement, PlatformInput, Render, ScrollDelta, ScrollEvent, Window,
        WindowOptions, div, list, point, prelude::*,
    };
    use std::{cell::Cell, rc::Rc, time::Duration};

    struct Chat {
        list: ListState,
    }

    impl Render for Chat {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            use super::super::transcript_text::TranscriptText;
            let cache = TranscriptText::bind(&self.list, "test", window, cx);
            let prompt = self.list.item_count() - 30;
            list(self.list.clone(), move |index, window, app| {
                let row = TranscriptText::row(&cache, index);
                if index == prompt {
                    return super::super::view::transcript_markdown(
                        &row,
                        "long".into(),
                        "重复的超长中文消息。".repeat(250).into(),
                        true,
                        px(16.),
                        window,
                        app,
                    );
                }
                div().h(px(50.)).into_any_element()
            })
            .with_sizing_behavior(gpui::ListSizingBehavior::Auto)
            .w(px(360.))
            .h(px(260.))
        }
    }

    let completed = Rc::new(Cell::new(false));
    let success = completed.clone();
    gpui_platform::application().run(move |cx| {
        gpui_component::init(cx);
        let handle = cx
            .open_window(
                WindowOptions {
                    focus: false,
                    ..Default::default()
                },
                |_, cx| {
                    cx.new(|_| Chat {
                        list: ListState::new(40, ListAlignment::Top, px(260.)),
                    })
                },
            )
            .unwrap();
        let state = handle.entity(cx).unwrap().read(cx).list.clone();
        let start = ListOffset {
            item_ix: 11,
            offset_in_item: px(0.),
        };
        state.scroll_to(start);
        let window = gpui::AnyWindowHandle::from(handle);
        window
            .update(cx, |_, w, cx| {
                w.refresh();
                w.draw(cx).clear(cx);
            })
            .unwrap();
        cx.spawn(async move |cx| {
            // The prompt is just above the viewport. Wait for its actual
            // measurement, without forcing a repaint to wake up the parser.
            for _ in 0..120 {
                if -state.scroll_px_offset_for_scrollbar().y > px(600.) {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
            }
            window
                .update(cx, |_, w, cx| {
                    w.refresh();
                    w.draw(cx).clear(cx);
                    let mut step = |dy| {
                        if dy == 0. {
                            w.refresh();
                            w.draw(cx).clear(cx);
                            return;
                        }
                        w.dispatch_event(
                            PlatformInput::Scroll(ScrollEvent {
                                position: state.viewport_bounds().center(),
                                delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
                                ..Default::default()
                            }),
                            cx,
                        );
                        w.draw(cx).clear(cx);
                    };
                    for page in 0..3 {
                        let prompt = 10 + page * 79;
                        let start = ListOffset {
                            item_ix: prompt + 1,
                            offset_in_item: px(0.),
                        };
                        step(70.);
                        let top = state.logical_scroll_top();
                        assert_eq!(top.item_ix, prompt);
                        let height = state.bounds_for_item(prompt).unwrap().size.height;
                        assert!(height > state.viewport_bounds().size.height);
                        assert!((height - top.offset_in_item - px(70.)).abs() < px(1.));
                        step(-70.);
                        assert_eq!(state.logical_scroll_top(), start);
                        for _ in 0..10 {
                            step(-60.);
                        }
                        for _ in 0..10 {
                            step(60.);
                        }
                        assert_eq!(state.logical_scroll_top(), start);
                        if page < 2 {
                            state.splice(0..0, 79);
                            step(0.);
                        }
                    }
                    success.set(true);
                    cx.quit();
                })
                .unwrap();
        })
        .detach();
    });
    assert!(completed.get());
}
