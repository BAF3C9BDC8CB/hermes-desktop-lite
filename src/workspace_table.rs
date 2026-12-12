use std::{cell::RefCell, ops::Range, rc::Rc, sync::Arc};

use crate::app::view::markdown;
use crate::theme;
use gpui::{
    AnyElement, App, AvailableSpace, Div, FontWeight, ScrollHandle, SharedString, Window, canvas,
    div, point, prelude::*, px, size,
};
use gpui_component::scroll::Scrollbar;
use markdown::mdast::AlignKind;

use super::workspace_markdown::{DocumentTable, InlineContent};

const MIN_COLUMN_WIDTH: f32 = 104.;
const INLINE_CELL_LIMIT: usize = 512;
const LINE_HEIGHT: f32 = 17.;
const CELL_PADDING_Y: f32 = 5.;

pub(super) fn render_table(
    table: &Arc<DocumentTable>,
    id: SharedString,
    available: f32,
    document_scroll: &ScrollHandle,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let cols = table.column_weights.len();
    let colors = theme::table();
    let mut grid = div()
        .flex_none()
        .flex()
        .flex_col()
        .border_1()
        .bg(colors.surface)
        .border_color(colors.line)
        .rounded(px(8.))
        .overflow_hidden();
    let table_width;
    if cols.saturating_mul(table.rows.len()) > INLINE_CELL_LIMIT {
        let state = window
            .use_keyed_state(format!("{id}:layout"), cx, |_, _| {
                Rc::new(RefCell::new(TableLayout::new(table, available)))
            })
            .read(cx)
            .clone();
        {
            let mut layout = state.borrow_mut();
            if !Arc::ptr_eq(table, &layout.table) || layout.available != available {
                *layout = TableLayout::new(table, available);
            }
            table_width = layout.width() + 2.;
        }
        grid = grid.child(virtual_grid(state, id.clone(), document_scroll.clone()));
    } else {
        let columns = column_offsets(&table.column_weights, available);
        table_width = columns[cols] + 2.;
        for row in 0..table.rows.len() {
            grid = grid.child(render_row(table, &id, row, &columns, 0..cols, window));
        }
    }
    let grid = grid.w(px(table_width));
    let element = div().w_full().min_w_0().my_2().relative();
    if table_width <= available + 1. {
        return element.child(grid);
    }
    let scroll = window
        .use_keyed_state(id.clone(), cx, |_, _| ScrollHandle::new())
        .read(cx)
        .clone();
    element
        .pb(px(6.))
        .child(
            div()
                .id(id)
                .w_full()
                .overflow_x_scroll()
                .track_scroll(&scroll)
                .child(grid),
        )
        .child(Scrollbar::horizontal(&scroll))
}

fn column_offsets(weights: &[f32], available: f32) -> Vec<f32> {
    let extra = (available - 2. - MIN_COLUMN_WIDTH * weights.len() as f32).max(0.);
    let total = weights.iter().sum::<f32>();
    let mut edges = Vec::with_capacity(weights.len() + 1);
    edges.push(0.);
    for weight in weights {
        edges.push(edges.last().unwrap() + MIN_COLUMN_WIDTH + extra * weight / total);
    }
    edges
}

fn render_row(
    table: &DocumentTable,
    id: &SharedString,
    row: usize,
    edges: &[f32],
    columns: Range<usize>,
    window: &Window,
) -> Div {
    let colors = theme::table();
    let mut line = div()
        .flex()
        .flex_none()
        .text_size(px(12.))
        .line_height(px(LINE_HEIGHT))
        .when(row == 0, |line| {
            line.bg(colors.header)
                .rounded_t(px(7.))
                .font_weight(FontWeight::SEMIBOLD)
        })
        .when(row > 0, |line| {
            line.border_t_1()
                .border_color(colors.line)
                .hover(move |style| style.bg(colors.hover))
        })
        .when(row + 1 == table.rows.len(), |line| line.rounded_b(px(7.)));
    for col in columns {
        let mut cell = div()
            .w(px(edges[col + 1] - edges[col]))
            .min_w_0()
            .flex_none()
            .px_2()
            .py(px(CELL_PADDING_Y))
            .when(col + 2 < edges.len(), |cell| {
                cell.border_r_1().border_color(colors.line)
            })
            .when_some(table.align.get(col), |cell, align| match align {
                AlignKind::Center => cell.text_center(),
                AlignKind::Right => cell.text_right(),
                _ => cell,
            });
        match table.rows[row].get(col) {
            Some(InlineContent::Text(text)) => cell = cell.child(text.clone()),
            Some(InlineContent::Markdown(text)) => {
                cell = cell.child(markdown(
                    format!("{id}:cell:{row}:{col}").into(),
                    text.clone(),
                    false,
                    px(12.),
                    window,
                ));
            }
            None => {}
        }
        line = line.child(cell);
    }
    line
}

// The parent document owns vertical scrolling and heading navigation. Reserve this table's
// extent in that flow and lay out only cells intersecting the parent's clip during prepaint.
struct TableLayout {
    table: Arc<DocumentTable>,
    available: f32,
    columns: Vec<f32>,
    rows: Vec<f32>,
}

impl TableLayout {
    fn new(table: &Arc<DocumentTable>, available: f32) -> Self {
        let line = LINE_HEIGHT + CELL_PADDING_Y * 2.;
        let rows = std::iter::once(0.)
            .chain((1..=table.rows.len()).map(|i| (line + 1.) * i as f32 - 1.))
            .collect();
        Self {
            table: table.clone(),
            available,
            rows,
            columns: column_offsets(&table.column_weights, available),
        }
    }

    fn width(&self) -> f32 {
        *self.columns.last().unwrap()
    }
    fn height(&self) -> f32 {
        *self.rows.last().unwrap()
    }

    fn apply_growth(&mut self, changes: &[(usize, f32)]) {
        let Some(&(first, _)) = changes.first() else {
            return;
        };
        let mut pending = changes.iter().copied().peekable();
        let mut shift = 0.;
        for (i, edge) in self.rows.iter_mut().enumerate().skip(first + 1) {
            if pending.peek().is_some_and(|(row, _)| row + 1 == i) {
                shift += pending.next().unwrap().1;
            }
            *edge += shift;
        }
    }
}

fn visible(edges: &[f32], start: f32, end: f32) -> Range<usize> {
    let count = edges.len() - 1;
    let first = edges
        .partition_point(|edge| *edge <= start)
        .saturating_sub(1)
        .min(count);
    first
        ..edges
            .partition_point(|edge| *edge < end)
            .min(count)
            .max(first)
}

fn virtual_grid(
    state: Rc<RefCell<TableLayout>>,
    id: SharedString,
    document_scroll: ScrollHandle,
) -> impl IntoElement {
    let height = state.borrow().height();
    canvas(
        move |bounds, window, cx| {
            let mut painted = Vec::<AnyElement>::new();
            let clip = window.content_mask().bounds.intersect(&bounds);
            if clip.size.width <= px(0.) || clip.size.height <= px(0.) {
                return painted;
            }
            let mut layout = state.borrow_mut();
            let cols = visible(
                &layout.columns,
                (clip.left() - bounds.left()).into(),
                (clip.right() - bounds.left()).into(),
            );
            let rows = visible(
                &layout.rows,
                (clip.top() - bounds.top()).into(),
                (clip.bottom() - bounds.top()).into(),
            );
            if cols.is_empty() || rows.is_empty() {
                return painted;
            }
            let x = bounds.left() + px(layout.columns[cols.start]);
            let width = px(layout.columns[cols.end] - layout.columns[cols.start]);
            let mut top = bounds.top() + px(layout.rows[rows.start]);
            let mut changes = Vec::new();
            for row in rows {
                if top >= clip.bottom() {
                    break;
                }
                let old = layout.rows[row + 1] - layout.rows[row];
                // Keep the tallest measured cell when panning past it. Wrapped text can
                // expand naturally without clipping or shrinking the row on horizontal scroll.
                let mut line = render_row(
                    &layout.table,
                    &id,
                    row,
                    &layout.columns,
                    cols.clone(),
                    window,
                )
                .w(width)
                .min_h(px(old))
                .into_any_element();
                let measured = line.layout_as_root(
                    size(AvailableSpace::Definite(width), AvailableSpace::MaxContent),
                    window,
                    cx,
                );
                let actual = f32::from(measured.height).max(old);
                line.prepaint_at(point(x, top), window, cx);
                painted.push(line);
                let growth = actual - old;
                // Far down a tall document a subpixel delta can fall below f32 precision.
                if layout.rows[row + 1] + growth > layout.rows[row + 1] {
                    changes.push((row, growth));
                }
                top += px(actual);
            }
            if !changes.is_empty() {
                let previous_height = layout.height();
                layout.apply_growth(&changes);
                // At the document end, discovering wrapped rows above the footer must
                // not push a freshly selected heading or the final paragraph offscreen.
                let offset = document_scroll.offset();
                let limit = document_scroll.max_offset().y;
                if limit > px(1.) && (limit + offset.y).abs() < px(1.) {
                    document_scroll.set_offset(point(
                        offset.x,
                        offset.y - px(layout.height() - previous_height),
                    ));
                }
                window.request_animation_frame();
            }
            painted
        },
        |_, mut rows, window, cx| {
            for row in &mut rows {
                row.paint(window, cx);
            }
        },
    )
    .w_full()
    .h(px(height))
    .flex_none()
}

#[cfg(test)]
mod tests {
    use super::super::workspace_markdown::{DocumentSection, prepare_markdown};
    use super::*;

    fn parse_table(input: &str) -> Arc<DocumentTable> {
        prepare_markdown(input, "demo.md")
            .unwrap()
            .sections
            .into_iter()
            .find_map(|section| {
                if let DocumentSection::Table(table) = section {
                    Some(table)
                } else {
                    None
                }
            })
            .unwrap()
    }

    #[test]
    fn two_million_slot_sparse_table_only_visits_the_clipped_rows_and_columns() {
        let input = format!(
            "|{}\n|{}\n{}",
            "x|".repeat(1000),
            "---|".repeat(1000),
            "|x|\n".repeat(2000)
        );
        let table = parse_table(&input);
        assert_eq!(table.rows.iter().map(Vec::len).sum::<usize>(), 3000);
        let layout = TableLayout::new(&table, 720.);
        let rows = visible(&layout.rows, layout.height() - 600., layout.height());
        let cols = visible(&layout.columns, layout.width() - 700., layout.width());
        assert_eq!((rows.end, cols.end), (2001, 1000));
        assert!(rows.len() * cols.len() <= 23 * 8);
        assert!(visible(&layout.rows, layout.height(), layout.height() + 100.).is_empty());
    }

    #[test]
    fn wrapped_rows_move_later_rows_without_overlapping_or_skipping_them() {
        let table =
            parse_table("| left | right |\n|:----|-----:|\n| text | **strong** |\n|last|x|");
        assert_eq!(table.align, [AlignKind::Left, AlignKind::Right]);
        assert!(matches!(table.rows[1][1], InlineContent::Markdown(_)));
        let mut layout = TableLayout::new(&table, 400.);
        let old = layout.rows.clone();
        layout.apply_growth(&[(0, 34.), (1, 51.)]);
        assert_eq!(layout.rows, [0., old[1] + 34., old[2] + 85., old[3] + 85.]);
        assert_eq!(visible(&layout.rows, layout.rows[1], layout.rows[2]), 1..2);
        assert_eq!(visible(&layout.columns, 0., layout.columns[1]), 0..1);
    }
}
