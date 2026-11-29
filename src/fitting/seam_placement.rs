//! Prescribed sewing-edge motion during an ordinary cloth simulation.
use std::{collections::BTreeMap, sync::Arc};

use super::FittingScene;
use crate::{
    authoring::Edit,
    avatar::MeshCollider,
    garment::GarmentTemplate,
    model::State,
    vbd::{VbdMetrics, VbdSettings, VbdSolver},
};
use glam::DVec3;

const MEET_TOLERANCE_M: f64 = 1e-8;
const BASE_DURATION_S: f64 = 0.25;
// Smoothstep reaches 1.5 times its mean speed.
const MAX_EDGE_SPEED_M_S: f64 = 1.5;
const STALL_TIMEOUT_S: f64 = 0.1;

pub(crate) struct Approach {
    pub edit: Option<Edit>,
    pub scene: FittingScene,
    pub join: EdgeJoin,
}

#[derive(Clone)]
pub(crate) struct EdgeJoin {
    pub seam_id: String,
    // Each guide contains a vertex index, its starting position, and its target.
    guides: Arc<[(usize, DVec3, DVec3)]>,
    detour: DVec3,
    path_length: f64,
    start_time: f64,
    duration: f64,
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
        let mut pairs = Vec::with_capacity(seam.probes.len());
        for probe in &seam.probes {
            let mut pair = [DVec3::ZERO; 2];
            for &(v, weight) in &probe.terms {
                pair[usize::from(weight < 0.0)] += state.x[v] * weight.abs();
            }
            pairs.push(pair);
            let midpoint = (pair[0] + pair[1]) * 0.5;
            for &(v, weight) in &probe.terms {
                let target = targets.entry(v).or_insert(None);
                // This probe lies on a mesh vertex on one (or both) sides.
                if (weight.abs() - 1.0).abs() <= 1e-9 {
                    if target.is_some_and(|p: DVec3| p.distance(midpoint) > MEET_TOLERANCE_M) {
                        return Err("This seam assigns different targets to the same vertex".into());
                    }
                    *target = Some(midpoint);
                }
            }
        }
        let vertex_count = targets.len();
        let mut guides = Vec::with_capacity(vertex_count);
        let mut joined = state.x.clone();
        let mut travel: f64 = 0.0;
        for (v, target) in targets {
            let p = target.ok_or("Join on Play needs matching full edges")?;
            if garment.mesh.pins[v].is_some() && p.distance(state.x[v]) > MEET_TOLERANCE_M {
                return Err("Release the pins on the selected edges before joining".into());
            }
            if garment.mesh.pins[v].is_none() {
                travel = travel.max(state.x[v].distance(p));
                joined[v] = p;
                guides.push((v, state.x[v], p));
            }
        }
        if seam.max_gap(&joined) > MEET_TOLERANCE_M {
            return Err("The matched edges cannot meet along a shared midpoint curve".into());
        }
        let detour = if guides.len() == vertex_count {
            avatar_detour(&scene.collider, &pairs)
        } else {
            DVec3::ZERO
        };
        let path_length = travel + 2.0 * detour.length();
        Ok(Self {
            seam_id: id.into(),
            guides: guides.into(),
            detour,
            path_length,
            start_time: state.time,
            duration: BASE_DURATION_S.max(1.5 * path_length / MAX_EDGE_SPEED_M_S),
            progress: 0.0,
            stalled_for: 0.0,
        })
    }

    pub fn solver(&self, scene: &FittingScene) -> Result<VbdSolver, String> {
        VbdSolver::new_with_inactive_seam(
            scene.garment.clone(),
            Some(&scene.collider.surface),
            &scene.state,
            Some(&self.seam_id),
        )
    }

    pub fn finished(&self) -> bool {
        self.progress == 1.0
    }

    pub fn at_target(&self, state: &State) -> bool {
        self.guides.iter().all(|&(v, _, p)| state.x[v] == p)
    }

    pub fn step(
        &mut self,
        solver: &mut VbdSolver,
        state: &mut State,
        settings: &VbdSettings,
    ) -> Result<VbdMetrics, String> {
        let t = ((state.time + settings.dt - self.start_time) / self.duration).clamp(0.0, 1.0);
        let mut requested = (t * t * (3.0 - 2.0 * t))
            .min(self.progress + settings.dt * MAX_EDGE_SPEED_M_S / self.path_length);
        if self.detour != DVec3::ZERO && self.progress < 0.5 {
            // Reach the waypoint before following the second leg.
            requested = requested.min(0.5);
        }
        let offset = self.detour * (1.0 - (2.0 * requested - 1.0).abs());
        let targets: Vec<_> = self
            .guides
            .iter()
            .map(|&(v, start, end)| {
                (
                    v,
                    if requested == 1.0 {
                        end
                    } else {
                        start.lerp(end, requested) + offset
                    },
                )
            })
            .collect();
        let (metrics, fraction) = solver.step_with_moving_pins(state, settings, &targets)?;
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
            self.stalled_for += settings.dt;
            if self.stalled_for >= STALL_TIMEOUT_S {
                return Err(format!(
                    "Contact blocked the moving edges at {:.0}% of the join. Reposition the pieces and try again.",
                    self.progress * 100.0
                ));
            }
        }
        Ok(metrics)
    }
}

// Choose a short sideways waypoint for edge sweeps that cross the avatar.
// This only suggests a route. The solver still bounds the actual cloth motion.
fn avatar_detour(collider: &MeshCollider, pairs: &[[DVec3; 2]]) -> DVec3 {
    let crossed = |a: DVec3, b: DVec3| {
        let delta = b - a;
        collider.occludes_ray(a, delta, 1.0 + 1e-9)
    };
    let route_is_clear = |offset: DVec3| {
        pairs.windows(2).all(|span| {
            let [a, b] = span[0];
            let [c, d] = span[1];
            // Sample across the whole edge, including between mesh vertices.
            let samples = (a.distance(c).max(b.distance(d)) / 0.005)
                .ceil()
                .clamp(1.0, 256.0) as usize;
            (0..=samples).all(|i| {
                let t = i as f64 / samples as f64;
                let a = a.lerp(c, t);
                let b = b.lerp(d, t);
                let meet = (a + b) * 0.5;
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
    let separation: DVec3 = pairs.iter().map(|[a, b]| *a - *b).sum();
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

pub(crate) fn prepare(
    scene: &FittingScene,
    source: &GarmentTemplate,
    edit: Edit,
) -> Result<Approach, String> {
    let spec = edit.template.seams.last().ok_or("Missing new seam")?;
    if edit.template.seams.len() != source.seams.len() + 1 {
        return Err("Join on Play needs one edge on each of two pieces".into());
    }
    let mut candidate = scene.clone();
    candidate.state = edit.state_after(&scene.garment, &scene.state);
    candidate.garment = Arc::new(edit.garment.clone());
    let join = prepare_join(&candidate, &edit.template, &spec.id)?;
    Ok(Approach {
        edit: Some(edit),
        scene: candidate,
        join,
    })
}

pub(crate) fn prepare_existing(
    scene: &FittingScene,
    template: &GarmentTemplate,
    id: &str,
) -> Result<Approach, String> {
    Ok(Approach {
        edit: None,
        scene: scene.clone(),
        join: prepare_join(scene, template, id)?,
    })
}

fn prepare_join(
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
        let mut solver = join.solver(&scene).unwrap();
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
        let mut solver = join.solver(&scene).unwrap();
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
