//! Cached stationery. Decorative canvases paint without hit boxes.
use super::*;
use crate::ambience::{BUBBLE_CORNERS, brush::ring};
pub(crate) fn glass<E: Styled>(element: E, corners: [f32; 4], strong: bool) -> E {
    let note = corners == BUBBLE_CORNERS;
    let (a, b, r) = if note {
        (0xfff8e9, 0xffe7db, 6.)
    } else if strong {
        (0xfffdf7, 0xfff2fa, 16.)
    } else {
        (0xfff9f6, 0xf5f0ff, 16.)
    };
    let shadow = |y: f32, blur: f32, c: u32, alpha: f32| gpui::BoxShadow {
        color: tint(c, alpha),
        offset: gpui::point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.),
        inset: false,
    };
    element
        .rounded(px(r))
        .bg(linear_gradient(
            148.,
            linear_color_stop(tint(a, 0.95), 0.),
            linear_color_stop(tint(b, 0.89), 1.),
        ))
        .border_1()
        .border_color(edge(false))
        .shadow(vec![
            shadow(2., 0., 0xffffff, 0.99),
            shadow(4., 0., 0xa47ea8, 0.42),
            shadow(9., 20., 0x663264, 0.16),
        ])
}
pub(crate) fn edge(focused: bool) -> Hsla {
    if focused {
        tint(0xb14985, 1.)
    } else {
        tint(0xc1879d, 0.64)
    }
}

pub(crate) fn highlight<E: Styled>(element: E) -> E {
    element
        .bg(linear_gradient(
            108.,
            linear_color_stop(rgb(0xffd3df), 0.),
            linear_color_stop(rgb(0xf2dcfa), 1.),
        ))
        .rounded_tl(px(9.))
        .rounded_br(px(9.))
        .border_l_2()
        .border_color(rgb(0xc1638e))
}

pub(crate) fn stationery(surface: Surface) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |b, (), window, _| {
            let x = f32::from(b.left());
            let y = f32::from(b.top());
            let w = f32::from(b.size.width);
            let h = f32::from(b.size.height);
            if w < 50. || h < 16. {
                return;
            }
            match surface {
                Surface::Sidebar => notebook(window, x, y, w, h),
                Surface::Message(_) => memo(window, x, y, w, h),
                Surface::Composer => letter(window, x, y, w, h),
                _ => {}
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full()
}

fn notebook(window: &mut Window, x: f32, y: f32, w: f32, h: f32) {
    let line = tint(0x9578bc, 0.16);
    for i in 2..(h / 24.) as usize {
        window.paint_quad(fill(rect(x + 19., y + i as f32 * 24., w - 24., 0.8), line));
    }
    for (dx, width) in [(18., 1.3), (21., 0.6)] {
        window.paint_quad(fill(
            rect(x + dx, y + 1., width, h - 2.),
            tint(0xd47598, 0.34),
        ));
    }
    for i in 0..(h / 48.) as usize {
        for dy in [20., 28.] {
            let cy = y + i as f32 * 48. + dy;
            disc(window, x + 10., cy, 3.65, tint(0xd1a380, 0.91));
            disc(window, x + 10., cy, 2.8, tint(0x824872, 0.95));
            window.paint_quad(
                fill(rect(x, cy - 1.9, 11., 4.), tint(0x975e53, 0.94)).corner_radii(px(1.8)),
            );
            window.paint_quad(
                fill(rect(x, cy - 1.6, 10., 3.), tint(0xffbf78, 1.)).corner_radii(px(1.3)),
            );
            window.paint_quad(fill(rect(x, cy - 1.1, 9., 1.2), tint(0xfff3d6, 1.)));
        }
    }
    // Thread at the inner edge, with a little foil star at either end.
    for i in 0..((h - 40.) / 9.) as usize {
        window.paint_quad(fill(
            rect(x + w - 5., y + 20. + i as f32 * 9., 1., 4.),
            tint(0xcb92b6, 0.5),
        ));
    }
    for cy in [y + 11., y + h - 11.] {
        sparkle(window, x + w - 9., cy, 4., tint(GOLD, 1.));
    }
}

fn memo(window: &mut Window, x: f32, y: f32, w: f32, h: f32) {
    let r = x + w;
    let b = y + h;
    shape(
        window,
        &[(r - 17., b), (r, b - 17.), (r, b)],
        tint(0xc096a9, 0.6),
    );
    shape(
        window,
        &[(r - 17., b), (r, b - 17.), (r - 15., b - 15.)],
        tint(0xffc687, 1.),
    );
    stroke(
        window,
        &[(r - 17., b), (r - 15., b - 15.), (r, b - 17.)],
        0.9,
        tint(0xb27655, 0.62),
    );
    let cx = x + w * 0.69;
    let a = |u: f32, v: f32| (cx + u, y + v - 0.045 * u);
    shape(
        window,
        &[
            a(-32., -4.),
            a(32., -4.),
            a(30., 0.),
            a(32., 5.),
            a(-32., 5.),
            a(-30., 1.),
        ],
        tint(0xb198dc, 0.81),
    );
    for i in -3..=3 {
        let (dx, dy) = a(i as f32 * 8., 0.);
        if i % 2 == 0 {
            sparkle(window, dx, dy, 3.3, tint(0xfff8c3, 1.));
        } else {
            disc(window, dx, dy, 1.15, tint(0xffffff, 1.));
        }
    }
}

fn letter(window: &mut Window, x: f32, y: f32, w: f32, h: f32) {
    let len = w - 34.;
    for i in 0..(len / 18.) as usize {
        let start = x + 17. + i as f32 * 18.;
        let color = if i % 2 == 0 { 0x9983d1 } else { 0xf58dab };
        for top in [y + 1., y + h - 5.] {
            shape(
                window,
                &[
                    (start, top + 4.),
                    (start + 4., top),
                    (start + 14., top),
                    (start + 10., top + 4.),
                ],
                tint(color, 0.82),
            );
        }
    }
    let cx = bow_x(x, w);
    for side in [-1., 1.] {
        let p = |u: f32, v: f32| (cx + u * side, y + v);
        let tail = [
            p(2., 1.),
            p(16., 7.),
            p(24., 18.),
            p(14., 15.),
            p(9., 21.),
            p(6., 11.),
        ];
        shape(window, &tail, tint(0xd96794, 1.));
        stroke(
            window,
            &[p(4., 4.), p(11., 10.), p(15., 15.)],
            1.3,
            tint(0xffc6d3, 1.),
        );
        let fold = [
            p(0., 0.),
            p(12., -8.),
            p(22., -11.),
            p(27., -9.),
            p(29., -4.),
            p(27., 4.),
            p(24., 8.),
            p(17., 8.),
            p(0., 2.),
            p(0., 0.),
        ];
        shape(
            window,
            &fold,
            linear_gradient(
                155.,
                linear_color_stop(rgb(0xffd9e5), 0.),
                linear_color_stop(rgb(0xf16fa3), 1.),
            ),
        );
        stroke(window, &fold, 1.15, tint(0xaf4e82, 1.));
        shape(
            window,
            &[p(2., 0.), p(20., -4.), p(16., 2.)],
            tint(0x9e3c87, 0.39),
        );
        stroke(
            window,
            &[p(15., -7.), p(22., -9.), p(25., -7.)],
            1.5,
            tint(PAPER, 0.97),
        );
    }
    disc(window, cx, y, 9., tint(0xad627b, 1.));
    disc(window, cx, y, 8., tint(0xffcf79, 1.));
    ring(window, cx, y, 6.7, 1., tint(0xfff6d4, 1.));
    heart(window, cx, y, 5.7, 1.);
}

pub(super) fn heart(window: &mut Window, x: f32, y: f32, r: f32, alpha: f32) {
    let outline: [_; 28] = std::array::from_fn(|i| {
        let u = TAU * i as f32 / 28.;
        (
            x + r * u.sin().powi(3),
            y - r * (13. * u.cos() - 5. * (2. * u).cos() - 2. * (3. * u).cos() - (4. * u).cos())
                / 16.,
        )
    });
    shape(
        window,
        &outline,
        linear_gradient(
            164.,
            linear_color_stop(tint(0xffb6cc, alpha), 0.),
            linear_color_stop(tint(0xd63f7e, alpha), 1.),
        ),
    );
    disc(
        window,
        x - r * 0.43,
        y - r * 0.43,
        r * 0.17,
        tint(PAPER, alpha),
    );
}

/// This marker lives in the left gutter of the last line. It follows the
/// laid-out Markdown block, so tables, links and wrapping need no remeasurement.
pub(super) fn quill(window: &mut Window, (x, y): Point, t: f32) {
    let x = x + (t * 16.).sin() * 2.;
    let y = y + (t * 25.).sin() * 1.6;
    let a = 0.14 * (t * 11.).sin();
    let (sn, cs) = a.sin_cos();
    let p = |u: f32, v: f32| (x + u * cs - v * sn, y + u * sn + v * cs);
    let face = [
        p(2., -7.),
        p(1., -14.),
        p(4., -19.),
        p(5., -16.),
        p(6., -22.),
        p(11., -25.),
        p(18., -27.),
        p(16., -21.),
        p(13., -18.),
        p(16., -19.),
        p(12., -13.),
        p(7., -12.),
        p(10., -11.),
        p(5., -8.),
        p(2., -7.),
    ];
    shape(
        window,
        &face,
        linear_gradient(
            135.,
            linear_color_stop(rgb(0xffc5e6), 0.),
            linear_color_stop(rgb(0x9570d8), 1.),
        ),
    );
    stroke(window, &face, 1., tint(0x88579f, 0.93));
    stroke(
        window,
        &[p(1., -4.), p(7., -16.), p(16., -25.)],
        1.4,
        tint(PAPER, 1.),
    );
    shape(
        window,
        &[p(0., 0.), p(0., -7.), p(5., -5.)],
        tint(0xc08236, 1.),
    );
    stroke(
        window,
        &[(x - 4., y + 1.), (x + 6., y + 1.)],
        1.7,
        tint(ROSE, 0.84),
    );
    sparkle(
        window,
        x + 14.,
        y - 8.,
        3.2 + (t * 8.).cos(),
        tint(GOLD, 1.),
    );
}
