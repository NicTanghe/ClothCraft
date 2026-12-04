use super::Measure;
use glam::DVec3;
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
    fn weight(&self, point: DVec3) -> f64 {
        let height = point.y - self.bust_y;
        let span = if height < 0. {
            self.bust_y - self.band_y
        } else {
            self.upper_radius
        };
        // A squared distance keeps the cap broad near the tape line. The
        // smooth fade joins the band and upper chest with zero slope.
        let vertical = smoothstep(1. - (height / span).powi(2));
        let lateral = smoothstep(2.5 * (1. - (point.x - self.centre_x).abs() / self.half_width));
        let front = smoothstep((point.z - self.side_z) / self.depth);
        vertical * lateral * front
    }

    fn project(&self, point: DVec3, amount: f64) -> DVec3 {
        point + DVec3::Z * (self.weight(point) * amount)
    }
}

/// Fit the cup after the rest of the torso so the band stays at its target.
/// Only front-to-back positions change, with zero displacement at the band
/// and outside the front chest.
pub(super) fn fit_cup(
    vertices: &mut [DVec3],
    anchors: &mut BTreeMap<String, DVec3>,
    target: f64,
) -> Result<(), String> {
    let bust = Measure::points(&Measure::Bust.sites(), anchors)
        .ok_or("Place all Bust / Chest anchors before fitting a cup")?;
    let band = Measure::points(&Measure::Underbust.sites(), anchors)
        .ok_or("Place all Underbust anchors before fitting a cup")?;
    let band_y = band.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max);
    let front = bust[0];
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
        depth: (front.z.max(bust[2].z).max(bust[14].z) - side_z) * 0.8,
    };
    if rise < 0.005
        || region.upper_radius < 0.005
        || region.depth < 0.005
        || region.half_width < 0.01
    {
        return Err("Place a level bust ring above the underbust and below the shoulders".into());
    }
    let length_at = |amount| {
        let fitted: [DVec3; 16] = std::array::from_fn(|i| region.project(bust[i], amount));
        Measure::Bust.length(&fitted)
    };
    let initial = length_at(0.);
    if (initial - target).abs() < 1e-10 {
        return Ok(());
    }
    // The deformation preserves X and Y. Limiting shrink to 0.6 × depth
    // keeps the Z derivative >= 0.1, since smoothstep's max derivative is 1.5.
    // Circumference is convex along this displacement. For shrink, locate
    // the minimum first so bisection picks the smallest change that fits.
    let (mut lo, mut hi) = if target > initial {
        (0., region.half_width * 1.5)
    } else {
        let (mut a, mut b) = (-0.6 * region.depth, 0.);
        for _ in 0..40 {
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
    if target < length_at(lo) || target > length_at(hi) {
        return Err("The bust target is too far from the source shape for this band".into());
    }
    for _ in 0..42 {
        let mid = (lo + hi) * 0.5;
        if length_at(mid) < target {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let amount = (lo + hi) * 0.5;
    for point in vertices.iter_mut().chain(anchors.values_mut()) {
        *point = region.project(*point, amount);
    }
    Ok(())
}
