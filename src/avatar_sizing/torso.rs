use super::{Measure, charts::A_CUP_CM, tape};
use glam::{DVec2, DVec3};
use std::collections::BTreeMap;

struct BustRegion {
    centre_x: f64,
    half_width: f64,
    band_y: f64,
    bust_y: f64,
    upper_radius: f64,
    side_z: f64,
    depth: f64,
}

fn smoothstep(value: f64) -> f64 {
    let t = value.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

impl BustRegion {
    fn weights(&self, point: DVec3) -> (f64, f64) {
        let height = point.y - self.bust_y;
        let span = if height < 0. {
            self.bust_y - self.band_y
        } else {
            self.upper_radius
        };
        // A squared distance keeps the cap broad near the tape line.
        let vertical = smoothstep(1. - (height / span).powi(2));
        let front = smoothstep((point.z - self.side_z) / self.depth);
        (
            (point.x - self.centre_x) / self.half_width,
            vertical * front,
        )
    }

    fn width(&self, point: DVec3) -> DVec3 {
        let (x, mask) = self.weights(point);
        DVec3::X * (x * smoothstep(1. - x * x) * mask)
    }

    fn projection(&self, point: DVec3) -> DVec3 {
        let (x, mask) = self.weights(point);
        DVec3::Z * (smoothstep(2.5 * (1. - x.abs())) * mask)
    }
}

fn fit_band(
    vertices: &mut [DVec3],
    anchors: &mut BTreeMap<String, DVec3>,
    held: &[bool],
    centre: DVec3,
    ratio: f64,
) -> Result<(), String> {
    if !(0.8..=1.25).contains(&ratio) {
        return Err("The underbust tape is too far from the source torso".into());
    }
    let mut lower = f64::INFINITY;
    let mut upper = f64::NEG_INFINITY;
    let mut half_width = 0.0_f64;
    for (&point, &pin) in vertices.iter().zip(held) {
        if pin {
            lower = lower.min(point.y);
            upper = upper.max(point.y);
            half_width = half_width.max((point.x - centre.x).abs());
        }
    }
    let vertical_spread = half_width * 0.25;
    let side_spread = half_width * 0.75;
    let adjust = |point: DVec3| {
        let side = ((point.x - centre.x).abs() - half_width).max(0.);
        let height = (lower - point.y).max(point.y - upper).max(0.);
        let weight =
            smoothstep(1. - side / side_spread) * smoothstep(1. - height / vertical_spread);
        point + (point - centre).with_y(0.) * ((ratio - 1.) * weight)
    };
    for point in vertices.iter_mut().chain(anchors.values_mut()) {
        *point = adjust(*point);
    }
    Ok(())
}

struct FitSection<'a> {
    vertices: &'a mut [DVec3],
    anchors: &'a mut BTreeMap<String, DVec3>,
    tape: &'a [tape::Sample],
    held: &'a [bool],
}

impl FitSection<'_> {
    fn length(&self) -> f64 {
        tape::length(self.tape.iter().map(|sample| sample.point(self.vertices)))
    }

    fn fit(&mut self, direction: impl Fn(DVec3) -> DVec3, target: f64, limits: (f64, f64)) -> f64 {
        let delta: Vec<_> = self
            .vertices
            .iter()
            .zip(self.held)
            .map(|(&p, &pin)| {
                if pin {
                    DVec2::ZERO
                } else {
                    tape::horizontal(direction(p))
                }
            })
            .collect();
        let samples: Vec<_> = self
            .tape
            .iter()
            .map(|sample| (sample.point(self.vertices), sample.sample(&delta)))
            .collect();
        let length_at = |amount| tape::length(samples.iter().map(|&(p, d)| p + amount * d));
        let initial = length_at(0.);
        if (initial - target).abs() < 1e-10 {
            return initial;
        }
        // The hull perimeter is convex in the displacement. For shrink, find
        // its minimum so bisection takes the branch nearest the source shape.
        let (mut lo, mut hi) = if target > initial {
            (0., limits.1)
        } else {
            let (mut a, mut b) = (limits.0, 0.);
            for _ in 0..32 {
                let left = (2. * a + b) / 3.;
                let right = (a + 2. * b) / 3.;
                if length_at(left) < length_at(right) {
                    b = right;
                } else {
                    a = left;
                }
            }
            ((a + b) * 0.5, 0.)
        };
        for _ in 0..40 {
            let mid = (lo + hi) * 0.5;
            if length_at(mid) < target {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let amount = (lo + hi) * 0.5;
        for (p, d) in self.vertices.iter_mut().zip(delta) {
            *p += DVec3::new(d.x, 0., d.y) * amount;
        }
        for p in self.anchors.values_mut() {
            *p += direction(*p) * amount;
        }
        length_at(amount)
    }
}

/// Fit and measure the band and bust on the mesh. Keep the two vertices of
/// every underbust tape sample fixed while changing cup width and projection.
pub(super) fn fit_cup(
    vertices: &mut [DVec3],
    triangles: &[[usize; 3]],
    anchors: &mut BTreeMap<String, DVec3>,
    band_target: Option<f64>,
    added: f64,
) -> Result<[f64; 2], String> {
    let band = Measure::points(&Measure::Underbust.sites(), anchors)
        .ok_or("Place all Underbust anchors before fitting a cup")?;
    let band_tape = tape::section(vertices, triangles, &band)?;
    let mut held = vec![false; vertices.len()];
    for sample in &band_tape {
        for i in sample.edge {
            held[i] = true;
        }
    }
    let band_length = tape::length(band_tape.iter().map(|sample| sample.point(vertices)));
    if let Some(target) = band_target {
        let centre = band.iter().sum::<DVec3>() / band.len() as f64;
        fit_band(vertices, anchors, &held, centre, target / band_length)?;
    }
    let band_length = tape::length(band_tape.iter().map(|sample| sample.point(vertices)));
    let band_y = band.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max);
    let bust = Measure::points(&Measure::Bust.sites(), anchors)
        .ok_or("Place all Bust / Chest anchors before fitting a cup")?;
    let left = bust[4];
    let right = bust[12];
    let bust_y = bust.iter().map(|p| p.y).sum::<f64>() / bust.len() as f64;
    let side_z = (left.z + right.z) * 0.5;
    let rise = bust_y - band_y;
    let shoulder_y = ["shoulder_2", "shoulder_4"]
        .iter()
        .filter_map(|&id| anchors.get(id).map(|p| p.y))
        .fold(f64::INFINITY, f64::min);
    let region = BustRegion {
        centre_x: (left.x + right.x) * 0.5,
        half_width: (left.x - right.x).abs() * 0.5,
        band_y,
        bust_y,
        upper_radius: (rise * 3.).min(shoulder_y - bust_y),
        side_z,
        depth: (bust[0].z.max(bust[2].z).max(bust[14].z) - side_z) * 0.8,
    };
    if rise < 0.005
        || region.upper_radius < 0.005
        || region.depth < 0.005
        || region.half_width < 0.01
    {
        return Err("Place a level bust ring above the underbust and below the shoulders".into());
    }
    let bust_tape = tape::section(vertices, triangles, &bust)?;
    let mut section = FitSection {
        vertices,
        anchors,
        tape: &bust_tape,
        held: &held,
    };
    let initial = section.length();
    let target = band_length + added;
    let width_gain = (added - A_CUP_CM * 0.01).max(0.) * 0.35;
    if width_gain > 0. && target > initial {
        // At this limit the lateral map stays increasing across each breast.
        section.fit(
            |p| region.width(p),
            initial + (target - initial).min(width_gain),
            (0., region.half_width * 0.25),
        );
    }
    // Limiting shrink to 0.6 × depth keeps the Z derivative >= 0.1.
    let bust_length = section.fit(
        |p| region.projection(p),
        target,
        (-0.6 * region.depth, region.half_width * 1.5),
    );
    if (bust_length - target).abs() > 1e-8 {
        return Err("The bust target is too far from the source shape for this band".into());
    }
    Ok([band_length, bust_length])
}
