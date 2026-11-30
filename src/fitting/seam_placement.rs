//! Prescribed sewing-edge motion during an ordinary cloth simulation.
use std::{collections::BTreeMap, sync::Arc, time::Instant};

use super::FittingScene;
use crate::{
    avatar::MeshCollider,
    garment::{GarmentTemplate, seam::StitchPoint},
    gpu_avbd::GpuAvbd,
    model::State,
    vbd::{VbdMetrics, VbdSettings, VbdSolver},
};
use glam::DVec3;

const MEET_TOLERANCE_M: f64 = 1e-8;
// Limit the contact query and give the free cloth a chance to deform between moves.
const GUIDE_STRIDE_M: f64 = 0.0075;
const GUIDE_SWEEPS: usize = 2;
const STALL_TIMEOUT_S: f64 = 0.1;

#[derive(Clone)]
pub(crate) struct EdgeJoin {
    pub seam_id: String,
    // Each guide contains a vertex index, its starting position, and its target.
    guides: Arc<[(usize, DVec3, DVec3)]>,
    detour: DVec3,
    path_length: f64,
    progress: f64,
    stalled_for: f64,
}

impl EdgeJoin {
    fn new(scene: &FittingScene, id: &str) -> Result<Self, String> {
        let FittingScene { garment, state, .. } = scene;
        let seam = garment
            .seams
            .iter()
            .find(|seam| seam.id == id)
            .ok_or("The selected seam no longer exists")?;
        let mut targets = BTreeMap::new();
        let mut midpoints = Vec::with_capacity(seam.probes.len());
        let mut boundary_vertices = Vec::with_capacity(seam.probes.len());
        for probe in &seam.probes {
            let [a, b] = probe_positions(probe, &state.x);
            let midpoint = (a + b) * 0.5;
            let mut vertices = [None; 2];
            for &(v, weight) in &probe.terms {
                let target = targets.entry(v).or_insert(None);
                // This probe lies on a mesh vertex on one (or both) sides.
                if (weight.abs() - 1.0).abs() <= 1e-9 {
                    if target.is_some_and(|p: DVec3| p.distance(midpoint) > MEET_TOLERANCE_M) {
                        return Err("This seam assigns different targets to the same vertex".into());
                    }
                    *target = Some(midpoint);
                    vertices[usize::from(weight < 0.0)] = Some(v);
                }
            }
            midpoints.push(midpoint);
            boundary_vertices.push(vertices);
        }

        let mut joined = state.x.clone();
        for (v, target) in &targets {
            joined[*v] = target.ok_or("Join on Play needs matching full edges")?;
        }
        if seam.max_gap(&joined) > MEET_TOLERANCE_M {
            // Once the fabric drapes, edges with different mesh stations may
            // no longer be able to represent the exact midpoint at every
            // sample. Connect the midpoints at their shared mesh stations.
            let shared: Vec<_> = boundary_vertices
                .iter()
                .enumerate()
                .filter_map(|(i, pair)| pair.iter().all(Option::is_some).then_some(i))
                .collect();
            for interval in shared.windows(2) {
                let [lo, hi] = [interval[0], interval[1]];
                for (i, vertices) in boundary_vertices.iter().enumerate().take(hi).skip(lo + 1) {
                    for (side, v) in vertices.iter().enumerate() {
                        if let Some(v) = v {
                            let start = seam.probe_stations[lo][side];
                            let end = seam.probe_stations[hi][side];
                            let t = (seam.probe_stations[i][side] - start) / (end - start);
                            joined[*v] = midpoints[lo].lerp(midpoints[hi], t);
                        }
                    }
                }
            }
        }
        if seam.max_gap(&joined) > MEET_TOLERANCE_M {
            return Err("The matched edges cannot meet along a shared midpoint curve".into());
        }

        let mut guides = Vec::with_capacity(targets.len());
        let mut travel: f64 = 0.0;
        for &v in targets.keys() {
            let p = joined[v];
            if garment.mesh.pins[v].is_some() {
                if p.distance(state.x[v]) > MEET_TOLERANCE_M {
                    return Err("Release the pins on the selected edges before joining".into());
                }
                joined[v] = state.x[v];
            } else {
                travel = travel.max(state.x[v].distance(p));
                guides.push((v, state.x[v], p));
            }
        }
        if seam.max_gap(&joined) > MEET_TOLERANCE_M {
            return Err("Release the pins on the selected edges before joining".into());
        }
        let detour = if guides.len() == targets.len() {
            let paths: Vec<_> = seam
                .probes
                .iter()
                .map(|probe| {
                    let [a, b] = probe_positions(probe, &state.x);
                    let [end_a, end_b] = probe_positions(probe, &joined);
                    [a, b, (end_a + end_b) * 0.5]
                })
                .collect();
            avatar_detour(&scene.collider, &paths)
        } else {
            DVec3::ZERO
        };
        let path_length = travel + 2.0 * detour.length();
        Ok(Self {
            seam_id: id.into(),
            guides: guides.into(),
            detour,
            path_length,
            progress: 0.0,
            stalled_for: 0.0,
        })
    }

    pub fn finished(&self) -> bool {
        self.progress == 1.0
    }

    pub fn at_target(&self, state: &State) -> bool {
        self.guides.iter().all(|&(v, _, p)| state.x[v] == p)
    }

    pub fn vertices(&self) -> impl Iterator<Item = usize> + '_ {
        self.guides.iter().map(|&(vertex, _, _)| vertex)
    }

    fn requested_progress(&self) -> f64 {
        let requested = (self.progress + GUIDE_STRIDE_M / self.path_length).min(1.0);
        if self.detour != DVec3::ZERO && self.progress < 0.5 {
            // Reach the waypoint before following the second leg.
            requested.min(0.5)
        } else {
            requested
        }
    }

    fn targets(&self, requested: f64) -> Vec<(usize, DVec3)> {
        let offset = self.detour * (1.0 - (2.0 * requested - 1.0).abs());
        self.guides
            .iter()
            .map(|&(v, start, end)| {
                let target = if requested == 1.0 {
                    end
                } else {
                    start.lerp(end, requested) + offset
                };
                (v, target)
            })
            .collect()
    }

    fn advance(&mut self, requested: f64, fraction: f64, dt: f64) -> Option<String> {
        let advance = (requested - self.progress) * fraction;
        self.progress = if fraction == 1.0 {
            requested
        } else {
            self.progress + advance
        };
        // Leave time for the nearby cloth to settle if contact slows the path.
        if fraction >= 1.0 || advance > 1e-5 {
            self.stalled_for = 0.0;
        } else {
            self.stalled_for += dt;
        }
        (self.stalled_for >= STALL_TIMEOUT_S).then(|| format!(
            "Contact blocked the moving edges at {:.0}% of the join. Reposition the pieces and try again.",
            self.progress * 100.0
        ))
    }

    #[cfg(test)]
    pub fn step(
        &mut self,
        solver: &mut VbdSolver,
        state: &mut State,
        settings: &VbdSettings,
    ) -> Result<VbdMetrics, String> {
        let requested = self.requested_progress();
        let mut groups = [self.targets(requested)];
        let fractions = solver.bound_guided_motion(state, settings, &mut groups)?;
        let metrics =
            solver.step_with_prescribed_pins(state, &guide_settings(settings), &groups[0])?;
        if let Some(error) = self.advance(requested, fractions[0], settings.dt) {
            return Err(error);
        }
        Ok(metrics)
    }
}

#[derive(Clone)]
pub(crate) struct EdgeJoinBatch {
    pub joins: Vec<EdgeJoin>,
    pub errors: BTreeMap<String, String>,
}

impl EdgeJoinBatch {
    pub fn new(joins: Vec<EdgeJoin>) -> Self {
        Self {
            joins,
            errors: BTreeMap::new(),
        }
    }

    pub fn needs_handoff(&self) -> bool {
        self.joins
            .iter()
            .all(|join| join.finished() || self.errors.contains_key(&join.seam_id))
    }

    pub fn step(
        &mut self,
        solver: &mut VbdSolver,
        gpu: Option<&GpuAvbd>,
        state: &mut State,
        settings: &VbdSettings,
    ) -> Result<VbdMetrics, String> {
        let started = Instant::now();
        let requested: Vec<_> = self
            .joins
            .iter()
            .map(|join| {
                (!join.finished() && !self.errors.contains_key(&join.seam_id))
                    .then(|| join.requested_progress())
            })
            .collect();
        let mut groups: Vec<_> = self
            .joins
            .iter()
            .zip(&requested)
            .map(|(join, progress)| {
                // Hold completed edges together while the other guides move.
                progress.map_or_else(
                    || join.vertices().map(|v| (v, state.x[v])).collect(),
                    |progress| join.targets(progress),
                )
            })
            .collect();
        let fractions = solver.bound_guided_motion(state, settings, &mut groups)?;
        let guide_check_ms = started.elapsed().as_secs_f64() * 1000.0;
        let targets: Vec<_> = groups.into_iter().flatten().collect();
        let guided = guide_settings(settings);
        let mut metrics = match gpu {
            Some(gpu) => gpu.step_with_guides(solver, state, &guided, None, &targets)?,
            None => solver.step_with_prescribed_pins(state, &guided, &targets)?,
        };
        metrics.guide_check_ms = Some(guide_check_ms);
        for ((join, progress), fraction) in self.joins.iter_mut().zip(requested).zip(fractions) {
            if let Some(progress) = progress
                && let Some(error) = join.advance(progress, fraction, settings.dt)
            {
                self.errors.insert(join.seam_id.clone(), error);
            }
        }
        metrics.step_ms = started.elapsed().as_secs_f64() * 1000.0;
        Ok(metrics)
    }
}

fn guide_settings(settings: &VbdSettings) -> VbdSettings {
    VbdSettings {
        iterations: settings.iterations.min(GUIDE_SWEEPS),
        ..settings.clone()
    }
}

fn probe_positions(probe: &StitchPoint, x: &[DVec3]) -> [DVec3; 2] {
    let mut points = [DVec3::ZERO; 2];
    for &(v, weight) in &probe.terms {
        points[usize::from(weight < 0.0)] += x[v] * weight.abs();
    }
    points
}

// Choose a short sideways waypoint for edge sweeps that cross the avatar.
// This only suggests a route. The solver still bounds the actual cloth motion.
fn avatar_detour(collider: &MeshCollider, paths: &[[DVec3; 3]]) -> DVec3 {
    let crossed = |a: DVec3, b: DVec3| {
        let delta = b - a;
        collider.occludes_ray(a, delta, 1.0 + 1e-9)
    };
    let route_is_clear = |offset: DVec3| {
        paths.windows(2).all(|span| {
            let [a, b, meet_a] = span[0];
            let [c, d, meet_b] = span[1];
            // Sample across the whole edge, including between mesh vertices.
            let samples = (a.distance(c).max(b.distance(d)) / 0.005)
                .ceil()
                .clamp(1.0, 256.0) as usize;
            (0..=samples).all(|i| {
                let t = i as f64 / samples as f64;
                let a = a.lerp(c, t);
                let b = b.lerp(d, t);
                let meet = meet_a.lerp(meet_b, t);
                [a, b].into_iter().all(|start| {
                    let waypoint = start.lerp(meet, 0.5) + offset;
                    !crossed(start, waypoint) && !crossed(waypoint, meet)
                })
            })
        })
    };
    if route_is_clear(DVec3::ZERO) {
        return DVec3::ZERO;
    }
    let separation: DVec3 = paths.iter().map(|[a, b, _]| *a - *b).sum();
    let sideways = DVec3::Y.cross(separation).normalize_or_zero();
    if sideways == DVec3::ZERO {
        return DVec3::ZERO;
    }
    for distance in [0.025, 0.05, 0.1] {
        for offset in [sideways * distance, -sideways * distance] {
            if route_is_clear(offset) {
                return offset;
            }
        }
    }
    DVec3::ZERO
}

pub(crate) fn prepare_join(
    scene: &FittingScene,
    template: &GarmentTemplate,
    id: &str,
) -> Result<EdgeJoin, String> {
    let spec = template
        .seams
        .iter()
        .find(|seam| seam.id == id)
        .ok_or("The selected seam no longer exists")?;
    if spec.a.panel == spec.b.panel
        || !spec.a_tail.is_empty()
        || !spec.b_tail.is_empty()
        || spec.a.range != [0.0, 1.0]
        || spec.b.range != [0.0, 1.0]
    {
        return Err("Join on Play needs one full edge on each of two pieces".into());
    }
    EdgeJoin::new(scene, id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{fitting::FittingProject, garment::presets::GarmentKind};

    fn guided_solver(scene: &FittingScene, id: &str) -> VbdSolver {
        VbdSolver::new_with_inactive_seams(
            scene.garment.clone(),
            Some(&scene.collider.surface),
            &scene.state,
            &[id.to_string()].into_iter().collect(),
        )
        .unwrap()
    }

    #[test]
    fn stock_dress_side_edge_joins_at_the_midpoint() {
        let project = FittingProject::basic(
            GarmentKind::Dress,
            1,
            "assets/makehuman/mannequin.obj".into(),
        );
        let mut scene = project.compile().unwrap();
        let mut join = prepare_join(&scene, &project.template, "side-left").unwrap();
        assert_ne!(join.detour, DVec3::ZERO);
        let mut solver = guided_solver(&scene, &join.seam_id);
        let settings = VbdSettings::default();
        for _ in 0..240 {
            join.step(&mut solver, &mut scene.state, &settings)
                .unwrap_or_else(|e| panic!("{e} (t={:.3})", scene.state.time));
            if join.finished() {
                break;
            }
        }
        assert!(
            join.at_target(&scene.state),
            "progress: {:.3}",
            join.progress
        );
        VbdSolver::new(scene.garment, Some(&scene.collider.surface), &scene.state).unwrap();
    }

    #[test]
    fn edge_guides_stop_at_an_obstruction() {
        let dir = tempfile::tempdir().unwrap();
        let avatar = dir.path().join("wall.obj");
        std::fs::write(
            &avatar,
            "v -5 -5 0.05\nv 5 -5 0.05\nv 5 5 0.05\nv -5 5 0.05\nf 1 2 3\nf 1 3 4\n",
        )
        .unwrap();
        let mut project = FittingProject::basic(GarmentKind::Dress, 0, avatar);
        project.template.seams.retain(|seam| seam.id == "side-left");
        let mut scene = project.compile().unwrap();
        let mut join = prepare_join(&scene, &project.template, "side-left").unwrap();
        assert_eq!(join.detour, DVec3::ZERO);
        let mut solver = guided_solver(&scene, &join.seam_id);
        let settings = VbdSettings {
            dt: 1.0 / 60.0,
            iterations: 2,
            ..Default::default()
        };
        let error = (0..90)
            .find_map(|_| join.step(&mut solver, &mut scene.state, &settings).err())
            .expect("the back edge cannot cross the wall");
        assert!(error.contains("Contact blocked"), "{error}");
        assert!(!join.finished());
        assert!(
            join.guides
                .iter()
                .filter(|(_, start, _)| start.z < 0.05)
                .all(|(v, _, _)| scene.state.x[*v].z < 0.05)
        );
    }
}
