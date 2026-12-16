use crate::theme::{ink, rgb};

use crate::i18n::text as tr;

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
    time::Duration,
};

use gpui::{
    AnyElement, App, ClipboardItem, Context, Div, Entity, ListAlignment, ListState, ScrollHandle,
    SharedString, Stateful, Window, div, list, prelude::*, px,
};
use gpui_component::scroll::{Scrollbar, ScrollbarMode};
use serde_json::Value;
use uuid::Uuid;

use crate::{
    icons,
    session::{Row, Tool, compact_preview},
    session_timing::{format_duration, format_stopwatch, stopwatch_millis},
    style::{MESSAGE_INSET, MUTED, SCAFFOLD_INK},
};

use super::{
    Desktop,
    clarify::completed_questions,
    media_view::TranscriptImages,
    timeline::{ToolGroup, tool_group},
    view::{icon_button, svg_symbol},
};

#[derive(Clone)]
enum FetchState {
    Loading(Uuid),
    Empty,
    Failed(SharedString),
}

#[derive(Default)]
pub(super) struct ToolHistory {
    pub groups: HashSet<usize>,
    results: HashMap<(String, String), FetchState>,
}

pub(super) fn tool_run(
    start: usize,
    tools: Vec<Tool>,
    images: &TranscriptImages<'_>,
    entity: &Entity<Desktop>,
    window: &mut Window,
    app: &mut App,
) -> AnyElement {
    let desktop = entity.read(app);
    let open = desktop.tool_history.groups.contains(&start);
    let pending = tools.iter().filter(|tool| !tool.done).count();
    let failed = tools.iter().filter(|tool| tool.failed).count();
    let group = tools.first().and_then(tool_group);
    let title = match (group, tools.first()) {
        (Some(ToolGroup::Commands), Some(first)) => {
            let first = command_preview(first);
            if first.is_empty() {
                ToolGroup::Commands.label(tools.len(), pending, failed)
            } else {
                crate::i18n::format_text!(
                    "{} {} + {} 条命令",
                    "{} {} + {} more command(s)",
                    if pending == 0 {
                        tr("已运行")
                    } else {
                        tr("正在运行")
                    },
                    compact_preview(&first, 80),
                    tools.len() - 1
                )
            }
        }
        (Some(ToolGroup::Skills), Some(first))
            if pending == 0 && failed == 0 && !first.context.is_empty() =>
        {
            let name = compact_preview(&first.context, 80);
            let more = tools.len() - 1;
            crate::i18n::format_text!(
                "已加载技能 · {name} + {more} 项技能",
                "Loaded skill · {name} + {more} more"
            )
        }
        (Some(group), _) => group.label(tools.len(), pending, failed),
        _ => crate::i18n::format_text!("{} 项工具活动", "{} tool action(s)", tools.len()),
    };
    let key = desktop.selected.as_deref().unwrap_or_default();
    let (total, measured, ticking) = tools.iter().filter_map(|tool| tool_time(desktop, key, tool))
        .fold((0_u64, false, false), |(sum, _, ticking), (ms, active)| {
            (sum.saturating_add(ms), true, ticking || active)
        });
    let duration = measured.then(|| {
        let duration = if ticking { format_stopwatch(total) } else { format_duration(total) };
        badge(crate::i18n::format_text!("累计 {duration}", "{duration} total"), false)
    });
    let weak = entity.downgrade();
    let header = disclosure(("tool-run", start), open, title.into(), tool_icon(group))
        .children(duration)
        .when(failed > 0, |row| {
            row.child(badge(
                crate::i18n::format_text!("{failed} 项失败", "{failed} failed"),
                true,
            ))
        })
        .on_click(move |_, _, app| {
            let _ = weak.update(app, |desktop, cx| {
                desktop.hold_transcript_row_position(start);
                if !desktop.tool_history.groups.remove(&start) {
                    desktop.tool_history.groups.insert(start);
                }
                cx.notify();
            });
        });
    let thumbnails = (group == Some(ToolGroup::Images))
        .then(|| {
            let inputs: Vec<_> = tools
                .iter()
                .filter_map(|tool| tool.input_image.clone())
                .collect();
            images.tool_thumbnails(&inputs, entity, app)
        })
        .flatten();
    div()
        .w_full()
        .child(header)
        .children(thumbnails.map(tool_thumbnail_row))
        .when(open, |run| {
            run.child(
                div()
                    .ml_2()
                    .pl_2()
                    .border_l_1()
                    .border_color(rgb(0xe4e9ef))
                    .children(tools.into_iter().enumerate().map(|(offset, tool)| {
                        tool_row(start + offset, tool, None, entity, window, app)
                    })),
            )
        })
        .into_any_element()
}

fn tool_time(desktop: &Desktop, key: &str, tool: &Tool) -> Option<(u64, bool)> {
    if tool.done {
        let measured = tool.duration.or_else(|| {
            desktop.transcript_timings(key)?.tools.get(&tool.id).copied()
        });
        measured.map(|milliseconds| (milliseconds, false))
    } else {
        let session = desktop.sessions.get(key).filter(|session| session.running)?;
        let started = session.clock.tool_start(&tool.id)?;
        Some((stopwatch_millis(started), true))
    }
}

pub(super) fn tool_row(
    index: usize,
    tool: Tool,
    images: Option<&TranscriptImages<'_>>,
    entity: &Entity<Desktop>,
    window: &mut Window,
    app: &mut App,
) -> AnyElement {
    let desktop = entity.read(app);
    let key = desktop.selected.as_deref().unwrap_or_default();
    let duration = tool_time(desktop, key, &tool).map(|(ms, active)| {
        let label = if active { format_stopwatch(ms) } else { format_duration(ms) };
        badge(label, false).when(active, |badge| badge.min_w(px(48.)))
    });
    if tool.name.as_ref() == "clarify"
        && tool.done
        && let Some(answers) = completed_questions(&tool.output)
    {
        return div()
            .child(answers)
            .children(duration.map(|duration| duration.px(px(MESSAGE_INSET))))
            .into_any_element();
    }
    let open = desktop.expanded.contains(&index);
    let missing = open && tool.done && tool.output.is_empty() && !tool.id.is_empty();
    let fetch = if missing {
        desktop
            .tool_history
            .results
            .get(&(key.to_owned(), tool.id.clone()))
            .cloned()
    } else {
        None
    };
    let retry = matches!(fetch, Some(FetchState::Failed(_)));
    let show_fetch = missing && (retry || fetch.is_none());
    let scope = open.then(|| format!("tool-details-{key}-{index}-{}", tool.id));
    let title = tool_title(&tool);
    let icon = tool_icon(tool_group(&tool));
    let weak = entity.downgrade();
    let weak_retry = weak.clone();
    let id = tool.id.clone();
    let state = if tool.failed {
        Some(badge(tr("失败"), true))
    } else if !tool.done {
        Some(badge(tr("运行中"), false))
    } else {
        None
    };
    let thumbnail = images
        .zip(tool.input_image.as_ref())
        .and_then(|(images, image)| {
            images.tool_thumbnails(std::slice::from_ref(image), entity, app)
        });
    div()
        .id(("tool-entry", index))
        .w_full()
        .child(
            disclosure(("tool-call", index), open, title, icon)
                .children(state)
                .children(duration)
                .on_click(move |_, _, app| {
                    let _ = weak.update(app, |desktop, cx| {
                        desktop.hold_transcript_row_position(index);
                        if !desktop.expanded.remove(&index) {
                            desktop.expanded.insert(index);
                            desktop.load_tool_result(index, &id, false, cx);
                        }
                        cx.notify();
                    });
                }),
        )
        .children(thumbnail.map(tool_thumbnail_row))
        .when_some(scope, |row, scope| {
            let id = tool.id.clone();
            row.child(
                tool_details(&scope, tool, fetch, window, app).when(show_fetch, |details| {
                    details.child(
                        div()
                            .id("read-tool-result")
                            .text_size(px(11.))
                            .text_color(ink(0x2459a9))
                            .cursor_pointer()
                            .px_2()
                            .py_1()
                            .child(if retry {
                                tr("重试读取结果")
                            } else {
                                tr("读取已保存结果")
                            })
                            .on_click(move |_, _, app| {
                                let _ = weak_retry.update(app, |this, cx| {
                                    this.load_tool_result(index, &id, true, cx)
                                });
                            }),
                    )
                }),
            )
        })
        .into_any_element()
}

fn tool_thumbnail_row(thumbnails: Div) -> Div {
    div().ml_4().px_2().pb_1().child(thumbnails)
}

fn tool_icon(group: Option<ToolGroup>) -> &'static str {
    match group {
        Some(ToolGroup::Commands) => icons::TERMINAL,
        Some(ToolGroup::Reading) => icons::FILE_TEXT,
        Some(ToolGroup::Search) => icons::SIDEBAR_SEARCH,
        Some(ToolGroup::Images) => icons::EYE,
        Some(ToolGroup::Computer) => icons::DESKTOP,
        Some(ToolGroup::Skills) | None => icons::LIST_DETAILS,
    }
}

fn disclosure(
    id: (&'static str, usize),
    open: bool,
    title: SharedString,
    icon: &'static str,
) -> Stateful<Div> {
    div()
        .id(id)
        .group("tool-summary")
        .w_full()
        .h(px(20.))
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(MESSAGE_INSET))
        .rounded(px(3.))
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(ink(SCAFFOLD_INK))
        .cursor_pointer()
        .hover(|row| row.text_color(ink(MUTED)))
        .child(svg_symbol(icon, 13., SCAFFOLD_INK).flex_none())
        .child(div().min_w_0().truncate().child(title))
        .child(
            div()
                .flex_none()
                .when(!open, |chevron| {
                    chevron
                        .invisible()
                        .group_hover("tool-summary", |style| style.visible())
                })
                .child(svg_symbol(
                    if open {
                        icons::CHEVRON_DOWN
                    } else {
                        icons::CHEVRON_RIGHT
                    },
                    10.,
                    SCAFFOLD_INK,
                )),
        )
}

/// One tool from a group chat's `turn.tools` record: the same icon, title,
/// failure and duration as a session's tool row, without anything to open
/// (the gateway keeps no arguments or results for these).
pub(super) fn recorded_tool_row(name: &str, failed: bool, duration: Option<u64>) -> Div {
    let tool = Tool {
        id: String::new(),
        name: name.to_owned().into(),
        context: SharedString::default(),
        args: SharedString::default(),
        output: SharedString::default(),
        image: None,
        input_image: None,
        done: true,
        failed,
        duration,
        diff: SharedString::default(),
    };
    div()
        .w_full()
        .h(px(20.))
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(ink(SCAFFOLD_INK))
        .child(svg_symbol(tool_icon(tool_group(&tool)), 13., SCAFFOLD_INK).flex_none())
        .child(div().min_w_0().truncate().child(tool_title(&tool)))
        .when(failed, |row| row.child(badge(tr("失败"), true)))
        .when_some(duration, |row, ms| row.child(badge(format_duration(ms), false)))
}

/// The folded line over a group chat member's recorded tools.
pub(super) fn recorded_tools_summary(
    id: usize,
    open: bool,
    total: usize,
    failed: usize,
) -> Stateful<Div> {
    let title = crate::i18n::format_text!("用了 {total} 个工具", "Used {total} tool(s)");
    disclosure(("room-tools", id), open, title.into(), icons::LIST_DETAILS)
        .px(px(0.))
        .when(failed > 0, |row| {
            row.child(badge(
                crate::i18n::format_text!("{failed} 个失败", "{failed} failed"),
                true,
            ))
        })
}

fn badge(value: impl Into<SharedString>, error: bool) -> Div {
    div()
        .flex_none()
        .text_size(px(10.))
        .text_color(ink(if error { 0xaf3e35 } else { MUTED }))
        .child(value.into())
}

fn tool_title(tool: &Tool) -> SharedString {
    if tool.name.as_ref() == "tool_call"
        && let Ok(v) = serde_json::from_str::<serde_json::Value>(tool.args.as_ref())
    {
        let calls = v["calls"].as_array().map(Vec::as_slice).unwrap_or(std::slice::from_ref(&v));
        let mut labels = Vec::new();
        for item in calls {
            let Some(name) = ["name", "tool", "tool_name"].iter().find_map(|k| item[*k].as_str())
                .filter(|s| s.starts_with("litecua_") || s.starts_with("desktop_mcp_"))
            else { break };
            let arguments = &item["arguments"];
            let label = if name == "desktop_mcp_call"
                && let (Some(server), Some(method)) = (arguments["server"].as_str(), arguments["tool"].as_str())
            {
                format!("{server} · {method}")
            } else {
                name.to_owned()
            };
            labels.push(label);
        }
        if !labels.is_empty() && labels.len() == calls.len() {
            return labels.join(" / ").into();
        }
    }
    let label = match tool.name.as_ref() {
        "terminal" | "execute_code" if tool.done => tr("已运行"),
        "terminal" | "execute_code" => tr("正在运行"),
        "skill_view" if tool.failed => tr("技能加载失败"),
        "skill_view" if tool.done => tr("已加载技能"),
        "skill_view" => tr("正在加载技能"),
        "vision_analyze" if tool.done => tr("已分析图片"),
        "vision_analyze" => tr("正在分析图片"),
        "read_file" if tool.done => tr("已读取文件"),
        "read_file" => tr("正在读取文件"),
        "list_files" if tool.done => tr("已查看目录"),
        "list_files" => tr("正在查看目录"),
        "file_search" | "search_files" if tool.done => tr("已搜索文件"),
        "file_search" | "search_files" => tr("正在搜索文件"),
        "web_search" if tool.done => tr("已搜索网页"),
        "web_search" => tr("正在搜索网页"),
        other => other,
    };
    if tool_group(tool) == Some(ToolGroup::Commands) {
        let command = command_preview(tool);
        if !command.is_empty() {
            return format!("{label} {command}").into();
        }
    }
    if tool.context.is_empty() || tool.name.as_ref() == "vision_analyze" {
        label.to_owned().into()
    } else {
        format!("{label} · {}", tool.context).into()
    }
}

fn command_preview(tool: &Tool) -> SharedString {
    if !tool.context.is_empty() {
        return compact_preview(&tool.context, 240);
    }
    serde_json::from_str::<Value>(&tool.args)
        .ok()
        .and_then(|args| {
            args["command"]
                .as_str()
                .or_else(|| args["code"].as_str())
                .map(|text| compact_preview(text, 240))
        })
        .unwrap_or_default()
}

fn tool_details(
    scope: &str,
    tool: Tool,
    fetch: Option<FetchState>,
    window: &mut Window,
    app: &mut App,
) -> Div {
    let params: Option<Value> = serde_json::from_str(&tool.args).ok();
    let param_body = match tool.name.as_ref() {
        "terminal" | "execute_code" => params
            .as_ref()
            .and_then(|data| data["command"].as_str().or_else(|| data["code"].as_str()))
            .map(|command| format!("$ {command}").into())
            .unwrap_or_else(|| tool.args.clone()),
        _ => tool.args.clone(),
    };
    let result: Option<Value> = (tool.output.len() <= 256 * 1024)
        .then(|| serde_json::from_str(&tool.output).ok())
        .flatten();
    let exit = result.as_ref().and_then(|data| data["exit_code"].as_i64());
    let output = result
        .as_ref()
        .and_then(|data| {
            if tool.name.as_ref() == "vision_analyze" {
                return data["analysis"]
                    .as_str()
                    .filter(|text| !text.is_empty())
                    .map(SharedString::from);
            }
            matches!(tool.name.as_ref(), "terminal" | "execute_code").then_some(())?;
            let stdout = data["output"]
                .as_str()
                .or_else(|| data["stdout"].as_str())
                .unwrap_or_default();
            let stderr = data["stderr"].as_str().unwrap_or_default();
            if stdout.is_empty() && stderr.is_empty() {
                return None;
            }
            Some(
                if stderr.is_empty() {
                    stdout.to_owned()
                } else if stdout.is_empty() {
                    stderr.to_owned()
                } else {
                    crate::i18n::format_text!(
                        "{stdout}\n\n标准错误\n{stderr}",
                        "{stdout}\n\nStandard error\n{stderr}"
                    )
                }
                .into(),
            )
        })
        .unwrap_or_else(|| tool.output.clone());
    let pending = match fetch {
        Some(FetchState::Loading(_)) => Some(tr("正在读取工具结果…").into()),
        Some(FetchState::Empty) => Some(tr("历史记录没有返回工具结果").into()),
        Some(FetchState::Failed(error)) => Some(error),
        None => None,
    };
    div()
        .ml_4()
        .mt_1()
        .mb_1()
        .border_1()
        .border_color(rgb(0xe2e8f0))
        .rounded(px(4.))
        .bg(rgb(0xf8fafd))
        .overflow_hidden()
        .flex()
        .flex_col()
        .when(!tool.args.is_empty(), |card| {
            card.child(tool_section(
                scope,
                tr("参数"),
                "copy-args",
                param_body,
                tool.args,
                None,
                window,
                app,
            ))
        })
        .when(!tool.diff.is_empty(), |card| {
            card.child(tool_section(
                scope,
                tr("变更"),
                "copy-diff",
                tool.diff.clone(),
                tool.diff,
                None,
                window,
                app,
            ))
        })
        .when(!tool.output.is_empty(), |card| {
            card.child(tool_section(
                scope,
                tr("结果"),
                "copy-result",
                output,
                tool.output,
                exit,
                window,
                app,
            ))
        })
        .children(pending.map(|text| {
            div()
                .px_2()
                .py_1()
                .text_size(px(11.))
                .text_color(ink(0x637286))
                .child(text)
        }))
}

fn tool_section(
    scope: &str,
    label: &'static str,
    copy_id: &'static str,
    display: SharedString,
    raw: SharedString,
    exit: Option<i64>,
    window: &mut Window,
    app: &mut App,
) -> Div {
    let body = tool_section_body(format!("{scope}-{copy_id}"), display, window, app);
    div()
        .w_full()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .h(px(23.))
                .bg(rgb(0xf0f4f9))
                .text_size(px(10.))
                .text_color(ink(0x687589))
                .child(div().flex_1().child(label))
                .children(exit.map(|code| badge(format!("exit {code}"), code != 0)))
                .child(
                    icon_button(copy_id, crate::icons::COPY, tr("复制完整内容"))
                        .size(px(20.))
                        .on_click(move |_, _, app| {
                            app.write_to_clipboard(ClipboardItem::new_string(raw.to_string()))
                        }),
                ),
        )
        .child(body)
}

fn tool_section_body(id: String, text: SharedString, window: &mut Window, app: &mut App) -> Div {
    let scrollbar_id = format!("{id}-bar");
    let body = div()
        .relative()
        .font_family(crate::theme::code_family())
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(ink(0x354153));
    if text.len() > 24_000 {
        let state = window.use_keyed_state(format!("{id}-chunks"), app, |_, _| {
            ToolText::new(text.clone())
        });
        if state.read(app).text != text {
            state.update(app, |state, _| *state = ToolText::new(text));
        }
        let ToolText {
            text,
            chunks,
            list: scroll,
        } = state.read(app);
        let (text, chunks, scroll) = (text.clone(), chunks.clone(), scroll.clone());
        return body
            .child(
                div()
                    .id(id)
                    .on_scroll({
                        let scroll = scroll.clone();
                        move |_, _, cx| {
                            if scroll.max_offset_for_scrollbar().y > px(0.) {
                                cx.stop_propagation();
                            }
                        }
                    })
                    .child(
                        list(scroll.clone(), move |index, _, _| {
                            let chunk = &text[chunks[index].clone()];
                            div()
                                .w_full()
                                .child(chunk.strip_suffix('\n').unwrap_or(chunk).to_owned())
                                .into_any_element()
                        })
                        .h(px(160.))
                        .px_2()
                        .pr(px(16.))
                        .py_1(),
                    ),
            )
            .child(
                Scrollbar::vertical(&scroll)
                    .id(scrollbar_id)
                    .mode(ScrollbarMode::Always),
            );
    }

    let scroll = window
        .use_keyed_state(format!("{id}-scroll"), app, |_, _| ScrollHandle::new())
        .read(app)
        .clone();
    body.child(
        div()
            .id(id)
            .max_h(px(160.))
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .on_scroll({
                let scroll = scroll.clone();
                move |_, _, cx| {
                    if scroll.max_offset().y > px(0.) {
                        cx.stop_propagation();
                    }
                }
            })
            .px_2()
            .pr(px(16.))
            .py_1()
            .child(div().w_full().flex_none().child(text)),
    )
    .child(
        Scrollbar::vertical(&scroll)
            .id(scrollbar_id)
            .mode(ScrollbarMode::Always),
    )
}

struct ToolText {
    text: SharedString,
    chunks: Rc<Vec<Range<usize>>>,
    list: ListState,
}

impl ToolText {
    fn new(text: SharedString) -> Self {
        let chunks = Rc::new(text_chunks(&text));
        let list = ListState::new(chunks.len(), ListAlignment::Top, px(120.));
        Self { text, chunks, list }
    }
}

fn text_chunks(text: &str) -> Vec<Range<usize>> {
    let mut chunks = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let limit = text.floor_char_boundary((start + 2048).min(text.len()));
        let end = if limit < text.len() {
            text[start..limit]
                .rfind('\n')
                .map_or(limit, |line| start + line + 1)
        } else {
            limit
        };
        chunks.push(start..end);
        start = end;
    }
    chunks
}

#[cfg(test)]
mod tool_detail_tests {
    use super::{Tool, text_chunks};
    use crate::media::ImageSource;
    use serde_json::json;

    #[test]
    fn long_result_chunks_preserve_every_byte_including_multibyte_lines_and_the_tail() {
        let input = format!("{}\n{}\nEND", "第 1 行\n".repeat(3_000), "宽".repeat(3_000));
        let chunks = text_chunks(&input);
        assert!(chunks.len() > 10);
        assert!(chunks.iter().all(|part| part.len() <= 2048));
        assert_eq!(
            chunks
                .into_iter()
                .map(|part| &input[part])
                .collect::<String>(),
            input
        );
    }

    #[test]
    fn only_the_vision_tool_input_is_used_as_its_thumbnail() {
        let args = json!({"image_url": "/workspace/check.jpg", "question": "Compare other.jpg."});
        let live = Tool::from_payload(&json!({"name":"vision_analyze","args":args}), false);
        let image = live.input_image.unwrap();
        assert!(
            matches!(image.source, ImageSource::Gateway(path) if path.as_ref() == "/workspace/check.jpg")
        );
        let stored = Tool::from_payload(
            &json!({"name":"vision_analyze","arguments":args.to_string()}),
            true,
        );
        assert!(
            matches!(stored.input_image.unwrap().source, ImageSource::Gateway(path) if path.as_ref() == "/workspace/check.jpg")
        );
        assert!(
            Tool::from_payload(&json!({"name":"terminal","args":args}), false)
                .input_image
                .is_none()
        );
        assert!(
            Tool::from_payload(
                &json!({"name":"vision_analyze","args":{"question":"look.jpg"}}),
                false
            )
            .input_image
            .is_none()
        );
    }
}

impl Desktop {
    pub(super) fn hold_transcript_row_position(&mut self, row: usize) {
        self.following = false;
        if self.list.logical_scroll_top().item_ix >= self.visible_count
            && let Some(item_ix) = self.visible_item_for(row)
        {
            self.list.scroll_to(gpui::ListOffset {
                item_ix,
                offset_in_item: px(0.),
            });
        }
    }

    fn load_tool_result(&mut self, index: usize, id: &str, retry: bool, cx: &mut Context<Self>) {
        let (Some(session), Some(gateway)) = (self.selected.clone(), self.gateway.clone()) else {
            return;
        };
        let Some(Row::Tool(tool)) = self
            .sessions
            .get(&session)
            .and_then(|session| session.row(index))
        else {
            return;
        };
        if tool.id != id || id.is_empty() || !tool.done || !tool.output.is_empty() {
            return;
        }
        let profile = self.sessions[&session].profile.clone();
        let key = (session, id.to_owned());
        if self
            .tool_history
            .results
            .get(&key)
            .is_some_and(|state| !retry || !matches!(state, FetchState::Failed(_)))
        {
            return;
        }
        let request = Uuid::new_v4();
        self.tool_history
            .results
            .insert(key.clone(), FetchState::Loading(request));
        let fetch = self.runtime.spawn({
            let (session, id) = key.clone();
            async move {
                tokio::time::timeout(
                    Duration::from_secs(45),
                    gateway.stored_tool_result(&session, &profile, &id),
                )
                .await
            }
        });
        cx.spawn(async move |view, cx| {
            let result = fetch.await;
            let _ = view.update(cx, |desktop, cx| {
                if !matches!(desktop.tool_history.results.get(&key), Some(FetchState::Loading(current)) if *current == request) {
                    return;
                }
                match result {
                    Ok(Ok(Ok(Some(output)))) => {
                        desktop.tool_history.results.remove(&key);
                        if let Some(session) = desktop.sessions.get_mut(&key.0) {
                            session.store_tool_result(&key.1, output);
                        }
                    }
                    Ok(Ok(Ok(None))) => {
                        desktop.tool_history.results.insert(key, FetchState::Empty);
                    }
                    Ok(Ok(Err(error))) => {
                        desktop.tool_history.results.insert(key, FetchState::Failed(error.to_string().into()));
                    }
                    _ => {
                        desktop.tool_history.results.insert(key, FetchState::Failed(tr("读取工具结果超时").into()));
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}
