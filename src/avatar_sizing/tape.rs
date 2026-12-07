//! A taut horizontal tape around the torso section of a triangulated avatar.
use glam::{DVec2, DVec3};

#[derive(Clone, Copy)]
pub(super) struct Sample {
    pub edge: [usize; 2],
    t: f64,
}

impl Sample {
    pub fn point(self, vertices: &[DVec3]) -> DVec2 {
        let [a, b] = self.edge.map(|i| vertices[i]);
        horizontal(a.lerp(b, self.t))
    }

    pub fn sample(self, values: &[DVec2]) -> DVec2 {
        let [a, b] = self.edge.map(|i| values[i]);
        a.lerp(b, self.t)
    }
}

pub(super) fn horizontal(point: DVec3) -> DVec2 {
    DVec2::new(point.x, point.z)
}

pub(super) fn section(
    vertices: &[DVec3],
    triangles: &[[usize; 3]],
    ring: &[DVec3],
) -> Result<Vec<Sample>, String> {
    let centre = ring.iter().sum::<DVec3>() / ring.len() as f64;
    let segments: Vec<_> = triangles
        .iter()
        .filter_map(|&[a, b, c]| {
            let mut hits = [[a, b], [b, c], [c, a]].into_iter().filter_map(|edge| {
                let [a, b] = edge.map(|i| vertices[i].y);
                ((a <= centre.y) != (b <= centre.y)).then(|| Sample {
                    edge,
                    t: (centre.y - a) / (b - a),
                })
            });
            let samples = [hits.next()?, hits.next()?];
            let [a, b] = samples.map(|s| s.point(vertices) - horizontal(centre));
            Some((samples, a, b - a))
        })
        .collect();

    // Keep the first skin segment along each ray from the tape centre.
    // Arms and other disconnected sections farther out do not enter the wrap.
    const RAYS: usize = 128;
    let mut selected = vec![false; segments.len()];
    let mut found = 0;
    for ray in 0..RAYS {
        let angle = ray as f64 * std::f64::consts::TAU / RAYS as f64;
        let direction = DVec2::from_angle(angle);
        let hit = segments
            .iter()
            .enumerate()
            .filter_map(|(i, &(_, start, edge))| {
                let det = direction.perp_dot(edge);
                if det.abs() < 1e-12 {
                    return None;
                }
                let t = start.perp_dot(edge) / det;
                let u = start.perp_dot(direction) / det;
                (t > 1e-9 && (0.0..=1.0).contains(&u)).then_some((i, t))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((i, _)) = hit {
            selected[i] = true;
            found += 1;
        }
    }
    if found < RAYS * 7 / 8 {
        return Err("Place a level ring around the torso to measure the bra fit".into());
    }
    Ok(segments
        .into_iter()
        .zip(selected)
        .filter(|&(_, keep)| keep)
        .flat_map(|((samples, _, _), _)| samples)
        .collect())
}

pub(super) fn length(points: impl Iterator<Item = DVec2>) -> f64 {
    let mut points: Vec<_> = points.collect();
    points.sort_unstable_by(|a, b| a.x.total_cmp(&b.x).then_with(|| a.y.total_cmp(&b.y)));
    points.dedup();
    let chain = |points: &mut dyn Iterator<Item = DVec2>| {
        let mut hull = Vec::<DVec2>::new();
        for p in points {
            while let [.., a, b] = hull.as_slice() {
                if (*b - *a).perp_dot(p - *b) > 0. {
                    break;
                }
                hull.pop();
            }
            hull.push(p);
        }
        hull.windows(2).map(|p| p[0].distance(p[1])).sum::<f64>()
    };
    chain(&mut points.iter().copied()) + chain(&mut points.iter().copied().rev())
}
