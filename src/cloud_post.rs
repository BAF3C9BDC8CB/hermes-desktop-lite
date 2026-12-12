//! 云端邮局. The scene only repaints its moving elements. Panel art stays
//! in the cached desktop, including when motion is disabled.
mod flight;
mod stationery;
pub(crate) use stationery::{edge, glass, highlight, stationery};

use crate::ambience::{
    Rng, Surface, View,
    brush::{Bounds, disc, glow, rect, ring, shape, stroke},
};
use gpui::{
    Corners, Div, Entity, Hsla, RenderImage, Window, canvas, div, fill, linear_color_stop,
    linear_gradient, prelude::*, px, rgb,
};
use gpui_component::input::TextareaState;
use std::{
    f32::consts::{PI, TAU},
    sync::Arc,
    time::Instant,
};

const GOLD: u32 = 0xf1ae3a;
const PAPER: u32 = 0xfffefa;
const ROSE: u32 = 0xea6a9a;
const LILAC: u32 = 0x9771da;
type Point = (f32, f32);

fn tint(c: u32, a: f32) -> Hsla {
    rgb(c).alpha(a.clamp(0., 1.)).into()
}
fn bow_x(left: f32, width: f32) -> f32 {
    left + width - width.min(680.) * 0.17
}

pub(crate) fn margin(room: f32, height: f32) -> f32 {
    (room - 520.).clamp(0., height * 0.62)
}

// Fit the complete figure below the tab bar. If the window is wider than
// the scene, stretch only the quiet band of sky to the left of the girl.
fn illustration(w: f32, h: f32) -> Bounds {
    let top = 30.;
    let full = (h - top).max(1.) * 1586. / 992.;
    rect(w - full, top, full, (h - top).max(1.))
}

pub(crate) fn sky(
    image: Arc<RenderImage>,
    margin: f32,
    opacity: f32,
    window_alpha: f32,
    dusk: bool,
) -> Div {
    let photo = opacity * window_alpha;
    let base = if photo >= 1. {
        1.
    } else {
        (window_alpha - photo) / (1. - photo)
    };
    div()
        .absolute()
        .inset_0()
        .overflow_hidden()
        .bg(rgb(0xfff5f9).alpha(base))
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, (), window, _| {
                    let w = f32::from(bounds.size.width);
                    let h = f32::from(bounds.size.height);
                    let art = illustration(w, h);
                    let mut paint = |clip, at| {
                        let _ = window.paint_image(
                            clip,
                            at,
                            Corners::default(),
                            image.clone(),
                            0,
                            false,
                        );
                    };
                    if art.left() <= px(0.) {
                        paint(bounds, art);
                    } else {
                        let left = f32::from(art.size.width) * 0.30;
                        let split = left + f32::from(art.left());
                        paint(rect(0., 0., split, h), rect(0., 30., split / 0.30, h - 30.));
                        paint(rect(split, 0., w - split, h), art);
                    }
                    let end = w - margin;
                    let veil = |a| tint(0xfffcfb, a);
                    window.paint_quad(fill(
                        rect(0., 30., end, h - 30.),
                        linear_gradient(
                            180.,
                            linear_color_stop(veil(0.73), 0.),
                            linear_color_stop(veil(0.58), 1.),
                        ),
                    ));
                    if margin > 0. {
                        let reveal = (margin / (0.46 * h).max(1.)).min(1.);
                        window.paint_quad(fill(
                            rect(end, 30., margin, h - 30.),
                            linear_gradient(
                                90.,
                                linear_color_stop(veil(0.66), 0.),
                                linear_color_stop(veil(0.72 * (1. - reveal)), 0.23),
                            ),
                        ));
                        if dusk && reveal > 0.8 {
                            let seal = (
                                w - f32::from(art.size.width) * 0.176,
                                30. + (h - 30.) * 0.566,
                            );
                            crate::ambience::postmark(seal);
                        }
                    }
                },
            )
            .absolute()
            .inset_0()
            .size_full()
            .opacity(photo),
        )
}

/// Read the input's current prepaint coordinates, including wrapped lines,
/// IME composition and the scroll offset of expanded drafts.
pub(crate) fn caret(input: Entity<TextareaState>) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), _, cx| {
            let Some(g) = input.read(cx).prepaint_caret_geometry() else {
                return;
            };
            let mut p = g.cursor_bounds().origin;
            p.y += g.scroll_offset().y;
            if bounds.contains(&p) {
                crate::ambience::caret(p.x.into(), p.y.into());
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full()
}

struct Ink {
    x: f32,
    y: f32,
    age: f32,
}
pub(crate) struct Sim {
    size: Point,
    last: Instant,
    pub(crate) t: f32,
    pub(crate) pen: Option<(Bounds, f32)>,
    pub(crate) typed: bool,
    pub(crate) seal: Option<Point>,
    ink: Vec<Ink>,
    thinking: bool,
    flight: Option<f32>,
    pulse: f32,
    error: f32,
    cursor: Option<Point>,
    breeze: f32,
}

impl Sim {
    pub(crate) fn new(size: Point) -> Self {
        Self {
            size,
            last: Instant::now(),
            t: 0.,
            pen: None,
            typed: false,
            seal: None,
            ink: vec![],
            thinking: false,
            flight: None,
            pulse: 0.,
            error: 0.,
            cursor: None,
            breeze: 0.,
        }
    }
    pub(crate) fn tick(&mut self, size: Point, window: &Window) {
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f32().min(0.08);
        self.last = now;
        if self.size != size {
            self.ink.clear();
        }
        self.size = size;
        self.t += dt;
        let old = self.cursor;
        self.cursor = window.is_window_hovered().then(|| {
            let p = window.mouse_position();
            (p.x.into(), p.y.into())
        });
        let wind = old
            .zip(self.cursor)
            .map_or(0., |(a, b)| (b.0 - a.0).clamp(-36., 36.));
        self.breeze = self.breeze * (-dt * 3.5).exp() + wind * 0.06;
        self.pulse = (self.pulse - dt * 1.3).max(0.);
        self.error = (self.error - dt * 1.5).max(0.);
        self.flight = self.flight.map(|age| age + dt).filter(|age| *age < 3.6);
        for p in &mut self.ink {
            p.age += dt;
        }
        self.ink.retain(|p| p.age < 0.68);
    }
    pub(crate) fn caret(&mut self, x: f32, y: f32) {
        if std::mem::take(&mut self.typed) {
            if self.ink.len() >= 10 {
                self.ink.remove(0);
            }
            self.ink.push(Ink { x, y, age: 0. });
        }
    }
    pub(crate) fn set_thinking(&mut self, on: bool) {
        self.thinking = on;
    }
    pub(crate) fn tool_call(&mut self) {
        self.pulse = 1.;
    }
    pub(crate) fn complete(&mut self) {
        self.flight = Some(0.);
        self.error = 0.;
    }
    pub(crate) fn error(&mut self) {
        self.flight = None;
        self.error = 1.;
    }

    pub(crate) fn paint_back(&self, _: Bounds, window: &mut Window) {
        let (w, h) = self.size;
        let t = self.t;
        let mut rng = Rng::new(0xa523b73);
        for index in 0..62 {
            let phase = rng.next() * TAU;
            let x = w * (rng.next() + 0.01 * t).fract() + self.breeze * 2.;
            let y = h * rng.next() + 13. * (phase + 0.72 * t).sin();
            let close = self
                .cursor
                .map_or(0., |(px, py)| (1. - (x - px).hypot(y - py) / 120.).max(0.));
            let a = (0.5 + 0.5 * (t * 1.6 + phase).sin()).powi(3);
            let r = 1.7 + rng.next() * 3. + 5. * close;
            let color = if rng.next() < 0.75 {
                0xffffff
            } else {
                0xffcc70
            };
            if index % 6 == 0 {
                glow(window, x, y, r, r * 1.4, tint(color, 0.6 * a));
            }
            sparkle(window, x, y, r, tint(color, 0.92 * a + close));
        }
        // Wind carries the petals across the writing area behind the text.
        for i in 0..19 {
            let phase = rng.next() * TAU;
            let depth = rng.next();
            let u = (t * (0.021 + depth * 0.014) + rng.next()).fract();
            let x = (w + 90.) * (rng.next() + t * 0.016).fract() - 40.
                + (phase + t * 1.5).sin() * 21.
                + self.breeze * 4.;
            let y = (h + 45.) * u - 20. + (t * 2. + phase).cos() * 7.;
            let (sn, cs) = (phase + t * 1.4).sin_cos();
            let r = 3. + depth * 5.;
            let width = r * 0.47 * (phase + t * 2.6).cos();
            let p = |a, b| {
                (
                    x + r * a * cs - width * b * sn,
                    y + r * a * sn + width * b * cs,
                )
            };
            shape(
                window,
                &[
                    p(-1., 0.),
                    p(-0.4, -0.7),
                    p(0.45, -1.),
                    p(1., -0.33),
                    p(0.7, 0.),
                    p(1., 0.32),
                    p(0.3, 1.),
                    p(-0.5, 0.64),
                ],
                tint(
                    if i % 3 == 0 { 0xad8edc } else { 0xf68cb0 },
                    0.22 + depth * 0.43,
                ),
            );
        }
    }

    pub(crate) fn frame(&mut self, view: &View, covered: bool, window: &mut Window) {
        let seal = self.seal.take();
        self.typed = false;
        if covered {
            self.ink.clear();
            self.pen = None;
            return;
        }
        let Some((_, b)) = view.framed.iter().find(|(s, _)| *s == Surface::Composer) else {
            return;
        };
        let (w, h) = self.size;
        let x = bow_x(b.left().into(), b.size.width.into());
        let y = f32::from(b.top());
        for drop in &self.ink {
            drop.paint(*b, window);
        }
        let t = self.t;
        if let (Some((line, last)), Some(area)) = (self.pen, view.area) {
            let baseline = f32::from(line.bottom()) - 10.;
            if self.thinking
                && t - last < 0.45
                && baseline > f32::from(area.top()) + 28.
                && baseline < y - 2.
            {
                stationery::quill(window, (f32::from(line.left()) - 13., baseline), t);
            }
        }
        let (tx, ty) = self.cursor.unwrap_or((-100., -100.));
        let close = (1. - (x - tx).hypot(y - ty) / 160.).max(0.);
        let flutter = if self.thinking { 1. } else { close };
        let pos = (
            x - 40. - (0.62 * t).sin() * 4. - flutter * (1. + (2.4 * t).cos()) * 42.,
            y - 10. - flutter * (30. + 16. * (3.9 * t).sin()) - (1.7 * t).sin() * 3.,
        );
        let beat = if flutter > 0.1 { t * 16. } else { t * 4. };
        flight::butterfly(
            window,
            pos,
            0.84 + 0.22 * flutter,
            beat,
            0.5 + 0.4 * (2.4 * t).sin(),
        );
        if self.pulse > 0. || self.error > 0. {
            let a = self.pulse.max(self.error);
            ring(
                window,
                x,
                y,
                9. + (1. - a) * 33.,
                1.7,
                tint(if self.error > 0. { 0xd43956 } else { GOLD }, a),
            );
        }
        if let Some(age) = self.flight {
            flight::deliver(
                window,
                (x, y - 15.),
                seal.unwrap_or((w - 0.26 * h.min(w), h * 0.42)),
                age,
            );
        }
    }
}

impl Ink {
    fn paint(&self, b: Bounds, window: &mut Window) {
        let (x, y) = (self.x, self.y);
        if !b.contains(&gpui::point(px(x), px(y))) {
            return;
        }
        let p = self.age / 0.68;
        let a = 1. - p;
        window.paint_quad(
            fill(rect(x - 13., y + 16., 13. * a, 2.5), tint(ROSE, a * 0.6)).corner_radii(px(1.2)),
        );
        glow(window, x, y, 5., 10., tint(0xffbc63, a * 0.46));
        stationery::heart(
            window,
            x - 4. + (p * 5.).sin() * 6.,
            y - 4. - p * 31.,
            5.5 * a.sqrt(),
            a,
        );
        sparkle(
            window,
            x + 15. * p,
            y + 3. - p * 19.,
            5. * a,
            tint(LILAC, a),
        );
        sparkle(window, x - 14. * p, y + 3. - p * 15., 4. * a, tint(GOLD, a));
    }
}

fn sparkle(window: &mut Window, x: f32, y: f32, r: f32, color: Hsla) {
    if color.a < 0.05 || r < 0.4 {
        return;
    }
    let d = r * 0.24;
    shape(
        window,
        &[
            (x, y - r),
            (x + d, y - d),
            (x + r * 0.85, y),
            (x + d, y + d),
            (x, y + r),
            (x - d, y + d),
            (x - r * 0.85, y),
            (x - d, y - d),
        ],
        color,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caret_repaints_do_not_repeat_keystrokes() {
        let mut sim = Sim::new((1280., 800.));
        sim.caret(12., 45.);
        assert!(sim.ink.is_empty());
        sim.typed = true;
        sim.caret(32., 45.);
        sim.caret(35., 45.);
        assert_eq!(sim.ink.len(), 1);
        assert_eq!(sim.ink[0].x, 32.);
        for _ in 0..100 {
            sim.typed = true;
            sim.caret(30., 45.);
        }
        assert!(sim.ink.len() <= 10);
    }

    #[test]
    fn a_small_window_keeps_the_reading_column() {
        for height in [420., 800., 1200.] {
            assert_eq!(margin(400., height), 0.);
            for width in [540., 700., 1024., 1440.] {
                assert!(width - margin(width, height) >= 520.);
            }
        }
    }
}
