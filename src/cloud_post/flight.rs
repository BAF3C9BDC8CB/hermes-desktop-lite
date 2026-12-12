//! The envelope’s wings and the butterfly fold about their own hinges before projection.
use super::*;

pub(super) fn butterfly(window: &mut Window, (x, y): Point, scale: f32, t: f32, tilt: f32) {
    let (sin, cos) = tilt.sin_cos();
    let flap = 0.75 + 0.64 * t.sin();
    for side in [-1., 1.] {
        let p = |u: f32, v: f32| {
            let depth = u * flap.sin();
            let k = scale * 110. / (110. - depth);
            let dx = side * u * flap.cos();
            let dy = v - depth * 0.39;
            (x + k * (dx * cos - dy * sin), y + k * (dx * sin + dy * cos))
        };
        let upper = [
            p(0., 0.),
            p(4., -8.),
            p(11., -15.),
            p(19., -17.),
            p(21., -13.),
            p(18., -5.),
            p(11., 1.),
            p(0., 0.),
        ];
        let lower = [
            p(0., 0.),
            p(9., -3.),
            p(15., 1.),
            p(14., 6.),
            p(10., 10.),
            p(5., 9.),
            p(0., 0.),
        ];
        for wing in [&lower[..], &upper[..]] {
            shape(
                window,
                wing,
                linear_gradient(
                    160.,
                    linear_color_stop(tint(0x8574e5, 0.97), 0.),
                    linear_color_stop(tint(0xf0a8ef, 0.98), 1.),
                ),
            );
            stroke(window, wing, 1.35, tint(0x684699, 0.92));
        }
        shape(
            window,
            &[p(2., -2.), p(7., -8.), p(17., -13.), p(12., -5.)],
            tint(0x96edff, 0.86),
        );
        stroke(window, &[p(0., 0.), p(16., -10.)], 0.7, tint(PAPER, 0.89));
        for (u, v) in [(14., -13.), (17., -14.), (17., -10.), (10., 6.)] {
            let q = p(u, v);
            disc(window, q.0, q.1, 1.1 * scale, tint(PAPER, 0.95));
        }
        stroke(
            window,
            &[p(0., -2.), p(2., -9.), p(5., -12.)],
            0.82,
            tint(0x623d7f, 0.96),
        );
    }
    stroke(
        window,
        &[(x + 3. * sin, y - 3. * cos), (x - 6. * sin, y + 6. * cos)],
        2.4,
        tint(0x593f84, 1.),
    );
}

fn route(start: Point, end: Point, u: f32) -> Point {
    // A rising loop out of the bow, easing to a stop on the wax seal.
    let u = u.clamp(0., 1.);
    let ease = u * u * (3. - 2. * u);
    let arc = (start.1 - end.1).clamp(45., 250.);
    let spread = arc.min(start.0 * 0.35);
    (
        start.0 + (end.0 - start.0) * ease - spread * 0.89 * (u * PI).sin().powi(2),
        start.1 + (end.1 - start.1) * ease
            - arc * 0.37 * (u * PI).sin()
            - arc * 0.12 * (u * TAU).sin(),
    )
}

pub(super) fn deliver(window: &mut Window, start: Point, end: Point, age: f32) {
    let p = (age / 2.65).min(1.);
    for i in 1..=23 {
        let u = p - i as f32 * 0.012;
        if u <= 0. {
            break;
        }
        let (x, y) = route(start, end, u);
        let k = (1. - i as f32 / 24.) * (1. - p).min(0.16) * 6.;
        let s = (age * 5. + i as f32 * 2.7).sin();
        disc(window, x, y, 2.3 * k, tint(PAPER, k));
        if i % 3 == 1 {
            sparkle(
                window,
                x + 9. * s,
                y - 11. * s,
                6. * k,
                tint(if i % 2 == 0 { ROSE } else { GOLD }, k),
            );
        }
    }
    if p < 1. {
        let pos = route(start, end, p);
        let scale = 0.4 + 0.85 * (p * PI).sin();
        envelope(window, pos, scale, age);
    } else {
        let v = (age - 2.65) / 0.95;
        let (x, y) = end;
        glow(window, x, y, 19., 25., tint(0xffedab, 0.75 * (1. - v)));
        for i in 0..16 {
            let a = i as f32 * TAU / 16.;
            let d = 12. + v.sqrt() * (54. + 24. * (a * 3.).sin());
            let pt = (x + d * a.cos(), y + d * a.sin() + v * v * 22.);
            if i % 4 == 1 {
                stationery::heart(window, pt.0, pt.1, 7. - v * 4., 1. - v);
            } else {
                sparkle(
                    window,
                    pt.0,
                    pt.1,
                    7. - v * 5.,
                    tint(if i % 2 == 0 { PAPER } else { GOLD }, 1. - v),
                );
            }
        }
    }
}

fn envelope(window: &mut Window, (x, y): Point, scale: f32, t: f32) {
    let (s, c) = (0.31 * (t * 3.8).cos() - 0.14).sin_cos();
    let p = |dx: f32, dy: f32| (x + scale * (c * dx - s * dy), y + scale * (s * dx + c * dy));
    glow(window, x, y, 22. * scale, 27. * scale, tint(0xf6a2c8, 0.58));
    let flap = 0.47 + 0.79 * (t * 14.).sin();
    for side in [-1., 1.] {
        for j in (0..3).rev() {
            let wing = |u: f32, v: f32| {
                let z = u * flap.sin();
                let k = 160. / (160. - z);
                p(
                    side * (19. + u * flap.cos() * k),
                    v + j as f32 * 6. - z * 0.6,
                )
            };
            let span = 23. - j as f32 * 4.;
            let feather = [
                wing(0., -6.),
                wing(9., -9.),
                wing(span, -18.),
                wing(span - 1., -9.),
                wing(span - 6., -4.),
                wing(0., 1.),
                wing(0., -6.),
            ];
            shape(window, &feather, tint(PAPER, 1.));
            stroke(window, &feather, 1., tint(0xac8fca, 0.97));
        }
    }
    let card = [
        p(-22., -14.),
        p(22., -14.),
        p(22., 14.),
        p(-22., 14.),
        p(-22., -14.),
    ];
    shape(window, &card, tint(0xffefd9, 1.));
    stroke(window, &card, 1.4, tint(0xbb7892, 1.));
    stroke(
        window,
        &[p(-22., 14.), p(0., -3.), p(22., 14.)],
        1.,
        tint(0xe69a87, 1.),
    );
    let flap = [p(-22., -14.), p(0., 3.), p(22., -14.)];
    shape(window, &flap, tint(PAPER, 1.));
    stroke(window, &flap, 1.3, tint(0xc88696, 1.));
    disc(window, x, y, 6. * scale, tint(0xd57b74, 1.));
    stationery::heart(window, x, y, 5.4 * scale, 1.);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delivery_starts_at_the_ribbon_and_lands_on_the_seal() {
        let from = (937., 710.);
        let to = (1050., 440.);
        assert_eq!(route(from, to, 0.), from);
        assert_eq!(route(from, to, 1.), to);
    }
}
