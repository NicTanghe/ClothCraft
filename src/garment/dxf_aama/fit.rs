//! Cubic recovery for sampled apparel DXF boundaries.
use glam::DVec2;

fn bezier(c: &[DVec2; 4], t: f64) -> DVec2 {
    let u = 1. - t;
    c[0] * (u * u * u) + c[1] * (3. * u * u * t) + c[2] * (3. * u * t * t) + c[3] * (t * t * t)
}

fn bezier_d1(c: &[DVec2; 4], t: f64) -> DVec2 {
    let u = 1. - t;
    (c[1] - c[0]) * (3. * u * u) + (c[2] - c[1]) * (6. * u * t) + (c[3] - c[2]) * (3. * t * t)
}

fn bezier_d2(c: &[DVec2; 4], t: f64) -> DVec2 {
    (c[2] - c[1] * 2. + c[0]) * (6. * (1. - t)) + (c[3] - c[2] * 2. + c[1]) * (6. * t)
}

/// One cubic from `samples[0]` to the last sample, leaving along `start_dir` and arriving
/// along `end_dir` (both pointing forward along the curve). A zero direction pins that handle
/// on its end point (a sharp end). Returns the control points and the largest distance from a
/// sample to the curve.
pub(super) fn fit_cubic(samples: &[DVec2], start_dir: DVec2, end_dir: DVec2) -> ([DVec2; 4], f64) {
    let (p0, p3) = (samples[0], *samples.last().unwrap());
    let chord = p0.distance(p3).max(1e-12);
    let t1 = start_dir.normalize_or_zero();
    let t2 = -end_dir.normalize_or_zero();
    // Chord-length parameters.
    let mut u: Vec<f64> = vec![0.];
    for w in samples.windows(2) {
        u.push(u.last().unwrap() + w[0].distance(w[1]));
    }
    let total = u.last().copied().unwrap_or(0.).max(1e-15);
    for v in &mut u {
        *v /= total;
    }
    // Start from the linear least-squares handles at chord-length parameters.
    let (mut alpha1, mut alpha2) = {
        let (mut c11, mut c12, mut c22, mut x1, mut x2) = (0., 0., 0., 0., 0.);
        for (q, &t) in samples.iter().zip(&u) {
            let s = 1. - t;
            let (b0, b1, b2, b3) = (s * s * s, 3. * s * s * t, 3. * s * t * t, t * t * t);
            let (a1, a2) = (t1 * b1, t2 * b2);
            c11 += a1.dot(a1);
            c12 += a1.dot(a2);
            c22 += a2.dot(a2);
            let rest = *q - (p0 * (b0 + b1) + p3 * (b2 + b3));
            x1 += rest.dot(a1);
            x2 += rest.dot(a2);
        }
        let det = c11 * c22 - c12 * c12;
        if c11 < 1e-18 && c22 < 1e-18 {
            (0., 0.)
        } else if c11 < 1e-18 {
            (0., (x2 / c22).max(0.))
        } else if c22 < 1e-18 {
            ((x1 / c11).max(0.), 0.)
        } else if det.abs() > 1e-18 * c11 * c22 {
            ((x1 * c22 - x2 * c12) / det, (c11 * x2 - c12 * x1) / det)
        } else {
            (chord / 3., chord / 3.)
        }
    };
    if !(alpha1 > 0. && alpha1.is_finite()) {
        alpha1 = if t1 == DVec2::ZERO { 0. } else { chord / 3. };
    }
    if !(alpha2 > 0. && alpha2.is_finite()) {
        alpha2 = if t2 == DVec2::ZERO { 0. } else { chord / 3. };
    }
    let build = |a1: f64, a2: f64| [p0, p0 + t1 * a1, p3 + t2 * a2, p3];
    let mut curve = build(alpha1, alpha2);
    // Gauss–Newton on the distances along the curve normal: moving along the curve does not
    // change a sample's distance, so only the normal part of each handle's effect counts.
    for _ in 0..12 {
        for _ in 0..3 {
            for (q, t) in samples.iter().zip(u.iter_mut()).skip(1) {
                let d = bezier(&curve, *t) - *q;
                let d1 = bezier_d1(&curve, *t);
                let d2 = bezier_d2(&curve, *t);
                let denominator = d1.dot(d1) + d.dot(d2);
                if denominator.abs() > 1e-18 {
                    *t = (*t - d.dot(d1) / denominator).clamp(0., 1.);
                }
            }
            if let Some(last) = u.last_mut() {
                *last = 1.;
            }
        }
        let (mut j11, mut j12, mut j22, mut g1, mut g2) = (0., 0., 0., 0., 0.);
        for (q, &t) in samples.iter().zip(&u) {
            let normal = bezier_d1(&curve, t).perp().normalize_or_zero();
            let e = normal.dot(*q - bezier(&curve, t));
            let s = 1. - t;
            let (ja, jb) = (
                normal.dot(t1) * 3. * s * s * t,
                normal.dot(t2) * 3. * s * t * t,
            );
            j11 += ja * ja;
            j12 += ja * jb;
            j22 += jb * jb;
            g1 += ja * e;
            g2 += jb * e;
        }
        let damping = 1e-12 * (j11 + j22 + 1e-30);
        let (j11, j22) = (j11 + damping, j22 + damping);
        let det = j11 * j22 - j12 * j12;
        if det.abs() < 1e-30 {
            break;
        }
        let (d1, d2) = ((g1 * j22 - g2 * j12) / det, (j11 * g2 - j12 * g1) / det);
        if t1 != DVec2::ZERO {
            alpha1 = (alpha1 + d1).max(0.);
        }
        if t2 != DVec2::ZERO {
            alpha2 = (alpha2 + d2).max(0.);
        }
        curve = build(alpha1, alpha2);
        if d1.abs() + d2.abs() < chord * 1e-12 {
            break;
        }
    }
    let error = samples
        .iter()
        .zip(&u)
        .map(|(q, &t)| q.distance(bezier(&curve, t)))
        .fold(0., f64::max);
    (curve, error)
}
