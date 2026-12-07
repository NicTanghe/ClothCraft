//! Static avatar sizing from editable landmarks, in metres in the source frame.
use crate::avatar::SurfaceMesh;
use glam::{DMat3, DVec3};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub mod charts;
mod tape;
mod torso;
pub(crate) mod usd;

const BUNDLED_SOURCE: &str = "179c321460dfe119";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Measure {
    #[default]
    Bust,
    Underbust,
    Waist,
    Hips,
    WaistToFloor,
    Inseam,
    BackLength,
    FrontLength,
    Shoulder,
    Arm,
    Foot,
    Cup,
}

impl Measure {
    // Shared controls follow their earlier adjustments. The waist ring, for
    // example, is sized before its front and back length origins are read.
    pub const ALL: [Self; 12] = [
        Self::Bust,
        Self::Underbust,
        Self::Waist,
        Self::Hips,
        Self::WaistToFloor,
        Self::Inseam,
        Self::BackLength,
        Self::FrontLength,
        Self::Shoulder,
        Self::Arm,
        Self::Foot,
        Self::Cup,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Bust => "bust",
            Self::Underbust => "underbust",
            Self::Waist => "waist",
            Self::Hips => "hips",
            Self::WaistToFloor => "waist_to_floor",
            Self::Inseam => "inseam",
            Self::BackLength => "back_length",
            Self::FrontLength => "front_length",
            Self::Shoulder => "shoulder",
            Self::Arm => "arm",
            Self::Foot => "foot",
            Self::Cup => "cup",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Bust => "Bust / Chest",
            Self::Underbust => "Underbust",
            Self::Waist => "Natural Waist",
            Self::Hips => "Hips",
            Self::WaistToFloor => "Waist to Floor",
            Self::Inseam => "Inseam",
            Self::BackLength => "Back Length",
            Self::FrontLength => "Front Length",
            Self::Shoulder => "Shoulder Length",
            Self::Arm => "Arm Length",
            Self::Foot => "Foot Length",
            Self::Cup => "Bra",
        }
    }

    pub fn help(self) -> &'static str {
        match self {
            Self::Bust => "Level ring around the fullest bust or chest.",
            Self::Underbust => "Level ring directly below the bust.",
            Self::Waist => "Level ring at the natural waist crease.",
            Self::Hips => "Level ring around the fullest hips, typically 21–23 cm below the waist.",
            Self::WaistToFloor => "Floor under the foot to the outer natural waist.",
            Self::Inseam => "Floor under the foot to the crotch on the inside leg.",
            Self::BackLength => "Centre-back waist to the prominent neck bone.",
            Self::FrontLength => "Centre-front waist to the front neckline.",
            Self::Shoulder => "Side of neck to shoulder tip, one path per side.",
            Self::Arm => {
                "Shoulder tip, elbow and wrist on each side. Follow the intended arm pose."
            }
            Self::Foot => "Heel to longest toe, one path per foot.",
            Self::Cup => "Fit the band and cup together using the Bust and Underbust rings.",
        }
    }

    fn ring(self) -> bool {
        matches!(
            self,
            Self::Bust | Self::Underbust | Self::Waist | Self::Hips
        )
    }

    fn vertical(self) -> bool {
        matches!(self, Self::WaistToFloor | Self::Inseam)
    }

    pub fn sites(self) -> Vec<String> {
        if self == Self::Cup {
            return Self::Bust.sites();
        }
        let count = match self {
            m if m.ring() => 16,
            Self::Arm => 6,
            Self::Shoulder | Self::Foot => 4,
            _ => 2,
        };
        (1..=count)
            .map(|i| match (self, i) {
                (Self::BackLength, 1) => "waist_9".into(),
                (Self::FrontLength, 1) => "waist_1".into(),
                (Self::WaistToFloor, 2) => "waist_5".into(),
                (Self::Arm, 1) => "shoulder_2".into(),
                (Self::Arm, 4) => "shoulder_4".into(),
                _ => format!("{}_{i}", self.id()),
            })
            .collect()
    }

    pub fn site_label(self, index: usize) -> String {
        if self.ring() || self == Self::Cup {
            return match index {
                0 => "Front centre".into(),
                4 => "Avatar left".into(),
                8 => "Back centre".into(),
                12 => "Avatar right".into(),
                _ => format!("Ring point {}", index + 1),
            };
        }
        let name = match self {
            Self::WaistToFloor => ["Floor", "Outer waist"][index],
            Self::Inseam => ["Floor", "Crotch"][index],
            Self::BackLength => ["Back waist", "Neck bone"][index],
            Self::FrontLength => ["Front waist", "Front neckline"][index],
            Self::Shoulder => [
                "Left neck",
                "Left shoulder tip",
                "Right neck",
                "Right shoulder tip",
            ][index],
            Self::Arm => [
                "Left shoulder tip",
                "Left elbow",
                "Left wrist",
                "Right shoulder tip",
                "Right elbow",
                "Right wrist",
            ][index],
            Self::Foot => ["Left heel", "Left toe", "Right heel", "Right toe"][index],
            _ => unreachable!("ring sites handled above"),
        };
        name.into()
    }

    fn paths(self) -> Vec<Vec<String>> {
        let mut sites = self.sites();
        if matches!(self, Self::Arm | Self::Shoulder | Self::Foot) {
            let other = sites.split_off(sites.len() / 2);
            vec![sites, other]
        } else {
            vec![sites]
        }
    }

    fn length(self, points: &[DVec3]) -> f64 {
        let segment = |a: DVec3, b: DVec3| {
            let d = a - b;
            if self.vertical() {
                d.y.abs()
            } else if self.ring() || self == Self::Foot {
                d.with_y(0.0).length()
            } else {
                d.length()
            }
        };
        let open: f64 = points.windows(2).map(|p| segment(p[0], p[1])).sum();
        open + if self.ring() {
            segment(points[0], points[points.len() - 1])
        } else {
            0.
        }
    }

    fn anchor_length(self, anchors: &BTreeMap<String, DVec3>) -> Option<f64> {
        if self == Self::Cup {
            return Some(
                Self::Bust.anchor_length(anchors)? - Self::Underbust.anchor_length(anchors)?,
            );
        }
        let paths = self.paths();
        let sum: f64 = paths
            .iter()
            .map(|path| Self::points(path, anchors).map(|points| self.length(&points)))
            .collect::<Option<Vec<_>>>()?
            .into_iter()
            .sum();
        Some(sum / paths.len() as f64)
    }

    pub fn target_range_cm(self) -> std::ops::RangeInclusive<f64> {
        if self == Self::Cup {
            0.0..=50.0
        } else {
            2.0..=300.0
        }
    }

    fn points(path: &[String], anchors: &BTreeMap<String, DVec3>) -> Option<Vec<DVec3>> {
        path.iter().map(|name| anchors.get(name).copied()).collect()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AvatarSizing {
    pub source: String,
    pub anchors: BTreeMap<String, DVec3>,
    #[serde(default)]
    pub targets_m: BTreeMap<Measure, f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stature_m: Option<f64>,
    #[serde(default)]
    localized_torso: bool,
}

pub struct SizedAvatar {
    pub mesh: SurfaceMesh,
    pub anchors: BTreeMap<String, DVec3>,
    bra_tape: Option<[f64; 2]>,
}

impl SizedAvatar {
    pub fn length(&self, measure: Measure) -> Option<f64> {
        if let Some([band, bust]) = self.bra_tape {
            match measure {
                Measure::Underbust => return Some(band),
                Measure::Bust => return Some(bust),
                Measure::Cup => return Some(bust - band),
                _ => {}
            }
        }
        measure.anchor_length(&self.anchors)
    }
}

impl AvatarSizing {
    pub fn for_source(mesh: &SurfaceMesh) -> Self {
        let source = fingerprint(mesh);
        let anchors = if source == BUNDLED_SOURCE {
            Self::bundled_anchors()
        } else {
            BTreeMap::new()
        };
        Self {
            source,
            anchors,
            targets_m: BTreeMap::new(),
            stature_m: None,
            localized_torso: true,
        }
    }

    fn bundled_anchors() -> BTreeMap<String, DVec3> {
        serde_json::from_str(include_str!("../assets/makehuman/sizing-anchors.json"))
            .expect("bundled avatar anchors")
    }

    fn legacy_bust_anchors() -> BTreeMap<String, DVec3> {
        serde_json::from_str(include_str!("../assets/makehuman/legacy-bust-anchors.json"))
            .expect("legacy bust anchors")
    }

    /// Keep a saved fit reproducible until its sizing draft is edited and applied.
    pub fn prepare_for_edit(&mut self) {
        if self.localized_torso {
            return;
        }
        if self.source == BUNDLED_SOURCE {
            let legacy = Self::legacy_bust_anchors();
            if legacy
                .iter()
                .all(|(id, point)| self.anchors.get(id) == Some(point))
            {
                self.anchors.extend(
                    Self::bundled_anchors()
                        .into_iter()
                        .filter(|(id, _)| legacy.contains_key(id)),
                );
            }
        }
        if let Some(&bust) = self.targets_m.get(&Measure::Bust)
            && let Some(&band) = self.targets_m.get(&Measure::Underbust)
            && (0.0..=0.5).contains(&(bust - band))
        {
            self.targets_m.remove(&Measure::Bust);
            self.targets_m.insert(Measure::Cup, bust - band);
        }
        self.localized_torso = true;
    }

    pub fn clear_targets(&mut self) {
        self.targets_m.clear();
        self.stature_m = None;
    }

    pub fn length(&self, measure: Measure) -> Option<f64> {
        measure.anchor_length(&self.anchors)
    }

    pub fn deform(&self, source: &SurfaceMesh) -> Result<SizedAvatar, String> {
        source.validate()?;
        if self.source != fingerprint(source) {
            return Err("Sizing anchors belong to a different source avatar".into());
        }
        let known: std::collections::BTreeSet<_> =
            Measure::ALL.into_iter().flat_map(Measure::sites).collect();
        if self
            .anchors
            .iter()
            .any(|(id, point)| !known.contains(id) || !point.is_finite())
        {
            return Err("Invalid avatar sizing anchors".into());
        }
        let (lo, hi) = source
            .vertices
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
                (lo.min(p.y), hi.max(p.y))
            });
        let scale = self.stature_m.map_or(1.0, |height| height / (hi - lo));
        if !(0.35..=1.8).contains(&scale) {
            return Err("Stature is too far from the source avatar".into());
        }
        let floor = DVec3::new(0., lo, 0.);
        let scaled = |p| floor + (p - floor) * scale;
        let rest: BTreeMap<_, _> = self
            .anchors
            .iter()
            .map(|(id, &p)| (id.clone(), scaled(p)))
            .collect();
        let mut moved = rest.clone();
        let mut active = std::collections::BTreeSet::new();
        let cup_target = self.targets_m.get(&Measure::Cup).copied();
        if let Some(cup) = cup_target
            && !(0.0..=0.5).contains(&cup)
        {
            return Err("Invalid Cup target".into());
        }
        for measure in Measure::ALL {
            let Some(&target) = self.targets_m.get(&measure) else {
                continue;
            };
            if measure == Measure::Cup || (measure == Measure::Bust && cup_target.is_some()) {
                continue;
            }
            if !target.is_finite() || !(0.02..=3.0).contains(&target) {
                return Err(format!("Invalid {} target", measure.label()));
            }
            for path in measure.paths() {
                let points = Measure::points(&path, &moved)
                    .ok_or_else(|| format!("Place all {} anchors first", measure.label()))?;
                active.extend(path.iter().cloned());
                let ratio = target / measure.length(&points);
                if !(0.4..=1.8).contains(&ratio) {
                    return Err(format!(
                        "{} target is too far from the source anchors",
                        measure.label()
                    ));
                }
                if measure == Measure::WaistToFloor {
                    let delta = points[0].y + target - points[1].y;
                    for name in Measure::Waist.sites() {
                        if let Some(point) = moved.get_mut(&name) {
                            point.y += delta;
                            active.insert(name);
                        }
                    }
                } else {
                    let centre = if measure.ring() {
                        points.iter().sum::<DVec3>() / points.len() as f64
                    } else {
                        points[0]
                    };
                    for (id, point) in path.into_iter().zip(points) {
                        let d = point - centre;
                        let axis = if measure.vertical() {
                            DVec3::new(0., d.y, 0.)
                        } else if measure.ring() || measure == Measure::Foot {
                            d.with_y(0.)
                        } else {
                            d
                        };
                        moved.insert(id, point + axis * (ratio - 1.));
                    }
                }
            }
        }
        if moved == rest && scale == 1. && cup_target.is_none() {
            return Ok(SizedAvatar {
                mesh: source.clone(),
                anchors: moved,
                bra_tape: None,
            });
        }
        let radius = ((hi - lo) * scale * 0.23).clamp(0.05, 0.60);
        let mut controls = active
            .iter()
            .map(|id| (rest[id], moved[id] - rest[id]))
            .collect::<Vec<_>>();
        let held: &[Measure] = if !self.localized_torso {
            &[]
        } else if self.targets_m.contains_key(&Measure::Waist) {
            &[Measure::Underbust, Measure::Hips]
        } else if self.targets_m.contains_key(&Measure::Underbust) {
            &[Measure::Waist]
        } else {
            &[]
        };
        // Hold adjacent tape lines unless active targets already control them.
        for measure in held {
            for id in measure.sites() {
                if let Some(&point) = rest.get(&id)
                    && controls
                        .iter()
                        .all(|(p, _)| p.distance(point) > 0.005 * scale)
                {
                    controls.push((point, DVec3::ZERO));
                }
            }
        }
        let field = RadialField::new(&controls, radius)?;
        let mut vertices: Vec<_> = source
            .vertices
            .iter()
            .map(|&p| {
                let p = scaled(p);
                let (displacement, determinant) = field.sample(p);
                if determinant > 0.05 && determinant.is_finite() {
                    Ok(p + displacement)
                } else {
                    Err("These targets would fold or overly compress the avatar around an anchor")
                }
            })
            .collect::<Result<_, _>>()?;
        let mut anchors = rest
            .into_iter()
            .map(|(id, point)| (id, point + field.sample(point).0))
            .collect();
        let bra_tape = cup_target
            .map(|added| {
                torso::fit_cup(
                    &mut vertices,
                    &source.triangles,
                    &mut anchors,
                    self.targets_m.get(&Measure::Underbust).copied(),
                    added,
                )
            })
            .transpose()?;
        let mesh = SurfaceMesh {
            vertices,
            triangles: source.triangles.clone(),
        };
        mesh.validate()?;
        Ok(SizedAvatar {
            mesh,
            anchors,
            bra_tape,
        })
    }
}

/// Wendland C2 compact radial basis. One shared system for XYZ displacements.
fn basis(distance: f64, radius: f64) -> f64 {
    let q = distance / radius;
    (1. - q).max(0.).powi(4) * (4. * q + 1.)
}

struct RadialField {
    sites: Vec<DVec3>,
    weights: Vec<DVec3>,
    radius: f64,
}

impl RadialField {
    fn new(controls: &[(DVec3, DVec3)], radius: f64) -> Result<Self, String> {
        let (sites, mut weights): (Vec<_>, Vec<_>) = controls.iter().copied().unzip();
        let mut kernel: Vec<Vec<f64>> = sites
            .iter()
            .map(|a| {
                sites
                    .iter()
                    .map(|b| basis(a.distance(*b), radius))
                    .collect()
            })
            .collect();
        for col in 0..sites.len() {
            let row = (col..sites.len())
                .max_by(|&a, &b| kernel[a][col].abs().total_cmp(&kernel[b][col].abs()))
                .unwrap();
            let pivot = kernel[row][col];
            if !pivot.is_finite() || pivot.abs() < 1e-10 {
                return Err("Sizing anchors overlap or are too close to resolve".into());
            }
            kernel.swap(col, row);
            weights.swap(col, row);
            for value in &mut kernel[col][col..] {
                *value /= pivot;
            }
            weights[col] /= pivot;
            let rhs = weights[col];
            let pivot_row = kernel[col][col..].to_vec();
            for (i, (row, weight)) in kernel.iter_mut().zip(&mut weights).enumerate() {
                if i != col {
                    let factor = row[col];
                    for (value, coefficient) in row[col..].iter_mut().zip(&pivot_row) {
                        *value -= factor * coefficient;
                    }
                    *weight -= factor * rhs;
                }
            }
        }
        Ok(Self {
            sites,
            weights,
            radius,
        })
    }

    fn sample(&self, point: DVec3) -> (DVec3, f64) {
        let mut displacement = DVec3::ZERO;
        let mut jacobian = DMat3::IDENTITY;
        for (&site, &weight) in self.sites.iter().zip(&self.weights) {
            let delta = point - site;
            let distance = delta.length();
            if distance < self.radius {
                displacement += weight * basis(distance, self.radius);
                // Gradient of the C2 basis with respect to the sample point.
                let q = distance / self.radius;
                let gradient = -20.0 * (1.0 - q).powi(3) / self.radius.powi(2) * delta;
                jacobian += DMat3::from_cols(
                    weight * gradient.x,
                    weight * gradient.y,
                    weight * gradient.z,
                );
            }
        }
        (displacement, jacobian.determinant())
    }
}

pub fn fingerprint(mesh: &SurfaceMesh) -> String {
    let values = mesh
        .vertices
        .iter()
        .flat_map(|p| p.to_array().map(|c| if c == 0. { 0 } else { c.to_bits() }))
        .chain(mesh.triangles.iter().flat_map(|t| t.map(|i| i as u64)));
    let hash = values
        .flat_map(u64::to_le_bytes)
        .fold(0xcbf29ce484222325u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
        });
    format!("{hash:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{fitting::FittingProject, garment::presets::GarmentKind};
    use std::path::PathBuf;

    fn mannequin() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/makehuman/mannequin.obj")
    }

    #[test]
    fn mannequin_rbf_interpolates_targets_across_all_preset_categories() {
        let mesh = SurfaceMesh::load_obj(&mannequin()).unwrap();
        let base = AvatarSizing::for_source(&mesh);
        assert!(Measure::ALL.into_iter().all(|m| base.length(m).is_some()));
        let charts = charts::SizeChart::bundled();
        assert_eq!(charts.len(), 10);
        for chart in &charts {
            chart.validate().unwrap();
            assert!(
                charts::Category::ALL
                    .into_iter()
                    .all(|category| chart.sizes.iter().any(|row| row.category == category))
            );
        }
        for preset in charts.iter().flat_map(|chart| &chart.sizes) {
            let mut sizing = base.clone();
            preset.apply(&mut sizing).unwrap();
            let result = sizing.deform(&mesh).unwrap_or_else(|error| {
                panic!("{} {}: {error}", preset.category.label(), preset.label)
            });
            assert_eq!(result.mesh.triangles, mesh.triangles);
            assert_ne!(result.mesh.vertices, mesh.vertices);
            for (&metric, &target) in &sizing.targets_m {
                let actual = result.length(metric).unwrap();
                assert!(
                    (actual - target).abs() < 1e-10,
                    "{} {actual} != {target}",
                    metric.label()
                );
            }
        }
        let field =
            RadialField::new(&[(DVec3::ZERO, DVec3::X), (0.25 * DVec3::X, DVec3::Y)], 0.6).unwrap();
        assert!(field.sample(DVec3::ZERO).0.distance(DVec3::X) < 1e-12);
        assert!(field.sample(0.25 * DVec3::X).0.distance(DVec3::Y) < 1e-12);
        assert_eq!(field.sample(2. * DVec3::X).0, DVec3::ZERO);
    }

    #[test]
    fn cup_presets_add_front_width_from_b_while_holding_the_band_and_shoulders() {
        let mesh = SurfaceMesh::load_obj(&mannequin()).unwrap();
        let mut sizing = AvatarSizing::for_source(&mesh);
        assert!(sizing.anchors["bust_1"].y < 1.28);
        sizing.targets_m.insert(Measure::Underbust, 0.80);
        let chart = charts::SizeChart::european();
        let fit = |sizing: &mut AvatarSizing, label| {
            chart
                .sizes
                .iter()
                .find(|row| row.label == label)
                .unwrap()
                .apply(sizing)
                .unwrap();
            sizing.deform(&mesh).unwrap()
        };
        let smallest = fit(&mut sizing, "AA");
        let small = fit(&mut sizing, "A");
        let medium = fit(&mut sizing, "B");
        let large = fit(&mut sizing, "F");
        for fit in [&smallest, &small, &medium, &large] {
            for measure in [Measure::Underbust, Measure::Bust] {
                let points = Measure::points(&measure.sites(), &fit.anchors).unwrap();
                let samples =
                    tape::section(&fit.mesh.vertices, &fit.mesh.triangles, &points).unwrap();
                let actual = tape::length(
                    samples
                        .into_iter()
                        .map(|sample| sample.point(&fit.mesh.vertices)),
                );
                assert!(
                    (actual - fit.length(measure).unwrap()).abs() < 0.002,
                    "{measure:?}: {actual}"
                );
            }
        }
        assert!((smallest.length(Measure::Cup).unwrap() - 0.07).abs() < 1e-10);
        assert!((small.length(Measure::Cup).unwrap() - 0.10).abs() < 1e-10);
        assert!((medium.length(Measure::Cup).unwrap() - 0.14).abs() < 1e-10);
        assert!((large.length(Measure::Bust).unwrap() - 1.02).abs() < 1e-10);
        assert!((large.length(Measure::Cup).unwrap() - 0.22).abs() < 1e-10);
        assert!(large.anchors["bust_2"].z - small.anchors["bust_2"].z > 0.02);
        for measure in [Measure::Underbust, Measure::Shoulder, Measure::Waist] {
            for id in measure.sites() {
                assert!(
                    small.anchors[&id].distance(large.anchors[&id]) < 1e-10,
                    "{id}"
                );
            }
        }
        for id in ["bust_5", "bust_9", "bust_13"] {
            assert!(
                small.anchors[id].distance(large.anchors[id]) < 1e-10,
                "{id}"
            );
        }
        assert!(
            smallest
                .mesh
                .vertices
                .iter()
                .zip(&small.mesh.vertices)
                .all(|(a, b)| a.x == b.x)
        );
        assert!(
            small
                .mesh
                .vertices
                .iter()
                .zip(&medium.mesh.vertices)
                .any(|(a, b)| b.x - a.x > 0.002)
        );
        assert!(
            small
                .mesh
                .vertices
                .iter()
                .zip(&large.mesh.vertices)
                .all(|(a, b)| a.y == b.y)
        );
        sizing.targets_m.insert(Measure::Underbust, 0.84);
        let wider_band = sizing.deform(&mesh).unwrap();
        assert!((wider_band.length(Measure::Bust).unwrap() - 1.06).abs() < 1e-10);
        assert!((wider_band.length(Measure::Cup).unwrap() - 0.22).abs() < 1e-10);
    }

    #[test]
    fn large_cup_has_a_rounded_side_profile_on_the_mannequin() {
        let mesh = SurfaceMesh::load_obj(&mannequin()).unwrap();
        let mut sizing = AvatarSizing::for_source(&mesh);
        sizing.targets_m.insert(Measure::Cup, 0.24);
        let fit = sizing.deform(&mesh).unwrap();
        let front_at_height = |height| {
            fit.mesh
                .triangles
                .iter()
                .flat_map(|triangle| {
                    let [a, b, c] = triangle.map(|index| fit.mesh.vertices[index]);
                    [(a, b), (b, c), (c, a)]
                })
                .filter_map(|(a, b)| {
                    if (a.y <= height) == (b.y <= height) {
                        return None;
                    }
                    let point = a.lerp(b, (height - a.y) / (b.y - a.y));
                    // Restrict the side silhouette to the torso.
                    (point.x.abs() < 0.14).then_some(point.z)
                })
                .reduce(f64::max)
                .unwrap()
        };
        let tape_height = fit.anchors["bust_1"].y;
        let crest = front_at_height(tape_height);
        assert!((crest - front_at_height(tape_height - 0.012)).abs() < 0.009);
        assert!((crest - front_at_height(tape_height + 0.026)).abs() < 0.012);
        assert!((fit.length(Measure::Cup).unwrap() - 0.24).abs() < 1e-10);
    }

    #[test]
    fn waist_and_band_targets_hold_adjacent_measurements() {
        let mesh = SurfaceMesh::load_obj(&mannequin()).unwrap();
        let base = AvatarSizing::for_source(&mesh);
        for (changed, target, held) in [
            (
                Measure::Waist,
                0.78,
                &[Measure::Underbust, Measure::Hips][..],
            ),
            (Measure::Underbust, 0.82, &[Measure::Waist][..]),
        ] {
            let mut sizing = base.clone();
            sizing.targets_m.insert(changed, target);
            let fit = sizing.deform(&mesh).unwrap();
            assert!((fit.length(changed).unwrap() - target).abs() < 1e-10);
            for measure in held {
                assert!(
                    (fit.length(*measure).unwrap() - base.length(*measure).unwrap()).abs() < 1e-10
                );
            }
        }
    }

    #[test]
    fn legacy_avatar_fits_keep_their_markers_until_editing() {
        let mesh = SurfaceMesh::load_obj(&mannequin()).unwrap();
        let mut original = AvatarSizing::for_source(&mesh);
        original.anchors.extend(AvatarSizing::legacy_bust_anchors());
        original.localized_torso = false;
        original.targets_m.insert(Measure::Bust, 0.95);
        original.targets_m.insert(Measure::Underbust, 0.76);
        let mut serialized = serde_json::to_value(&original).unwrap();
        serialized
            .as_object_mut()
            .unwrap()
            .remove("localized_torso");
        let mut loaded: AvatarSizing = serde_json::from_value(serialized).unwrap();
        assert_eq!(
            loaded.deform(&mesh).unwrap().mesh.vertices,
            original.deform(&mesh).unwrap().mesh.vertices
        );
        loaded.prepare_for_edit();
        assert!(loaded.localized_torso);
        assert!((loaded.targets_m[&Measure::Cup] - 0.19).abs() < 1e-10);
        assert!(loaded.anchors["bust_1"].y < original.anchors["bust_1"].y);
        original.anchors.get_mut("bust_1").unwrap().y -= 0.001;
        let edited = original.anchors.clone();
        original.prepare_for_edit();
        assert_eq!(original.anchors, edited);
    }

    #[test]
    fn project_save_references_source_layer_and_composes_deformed_avatar() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fitting.usda");
        let mut project = FittingProject::basic(GarmentKind::Tshirt, 0, mannequin());
        let base = project.source_avatar().unwrap();
        let mut sizing = AvatarSizing::for_source(&base);
        sizing.targets_m.insert(Measure::Waist, 0.73);
        sizing.targets_m.insert(Measure::Cup, 0.18);
        let expected = sizing.deform(&base).unwrap();
        project.avatar_sizing = Some(sizing);
        project.template.panels[1].placement.translation.z = -0.40;
        let mut scene = project.compile().unwrap();
        scene.start_coarse_sewing(&project.template).unwrap();
        scene.save_sewing(&mut project);
        project.save(&path).unwrap();
        let contents = std::fs::read_to_string(&path).unwrap();
        assert!(contents.contains("def Xform \"SimulationMeshes\""));
        assert!(contents.contains("prepend references"));
        assert!(contents.contains("clothcraft:anchorPositions"));
        let loaded = FittingProject::load(&path).unwrap();
        assert_eq!(
            loaded.avatar_sizing.as_ref().unwrap().targets_m[&Measure::Cup],
            0.18
        );
        assert_eq!(loaded.avatar_path.extension().unwrap(), "usda");
        assert_eq!(loaded.source_avatar().unwrap().vertices, base.vertices);
        let mut shape = loaded.compile().unwrap();
        shape.resume_coarse_sewing(&loaded).unwrap();
        assert!(shape.is_coarse_sewing());
        assert_eq!(shape.state.x, scene.state.x);
        assert_eq!(shape.collider.surface.vertices, expected.mesh.vertices);
        assert_eq!(shape.collider.surface.triangles, base.triangles);
        let stage = openusd::usd::Stage::open(path.to_str().unwrap()).unwrap();
        let points = stage
            .attribute("/World/Avatar/Body.points")
            .unwrap()
            .get::<Vec<openusd::gf::Vec3f>>()
            .unwrap()
            .unwrap();
        let indices = stage
            .attribute("/World/Avatar/Body.faceVertexIndices")
            .unwrap()
            .get::<Vec<i32>>()
            .unwrap()
            .unwrap();
        assert_eq!(indices.len(), base.triangles.len() * 3);
        assert_eq!(points.len(), expected.mesh.vertices.len());
        let i = base
            .vertices
            .iter()
            .zip(&expected.mesh.vertices)
            .position(|(a, b)| a.distance(*b) > 0.001)
            .unwrap();
        assert_eq!(points[i].x, expected.mesh.vertices[i].x as f32);
        assert_eq!(points[i].z, expected.mesh.vertices[i].z as f32);

        let relocated = dir.path().join("copy");
        std::fs::create_dir(&relocated).unwrap();
        let new_path = relocated.join("fitting.usda");
        loaded.save(&new_path).unwrap();
        assert_eq!(
            FittingProject::load(&new_path)
                .unwrap()
                .compile()
                .unwrap()
                .collider
                .surface
                .vertices,
            expected.mesh.vertices
        );
    }
}
