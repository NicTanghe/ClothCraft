//! Two-resolution sewing with handoff in panel-local material coordinates.
use super::{FittingProject, FittingScene, mesh_signature};
use crate::{
    garment::{
        CompiledGarment, GarmentTemplate,
        embedding::{EmbeddedPoint, MaterialPathIndex},
    },
    model::State,
    vbd::VbdSolver,
};
use glam::DVec3;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Arc};

/// The coarse mesh can leave wider gaps near seam ends, where unsewn cloth
/// still collides. Allow transfer once those gaps are small enough to align.
const COARSE_JOIN_GAP_M: f64 = 0.010;
const FINE_JOIN_GAP_M: f64 = 0.005;

/// The editable template defines the detailed mesh. A deterministic coarsening
/// rule reconstructs the coarse mesh, with a fingerprint guarding both poses.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedSewing {
    signature: String,
    enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    active: Option<State>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    joined: Option<State>,
}

#[derive(Clone)]
pub struct SewingSession {
    enabled: bool,
    meshes: Arc<SewingMeshes>,
    joined: Option<Arc<State>>,
}

struct SewingMeshes {
    fine: Arc<CompiledGarment>,
    coarse: Arc<CompiledGarment>,
    to_fine: Vec<EmbeddedPoint>,
    seam_groups: Vec<Vec<usize>>,
    signature: String,
}

fn coarse_template(template: &GarmentTemplate) -> GarmentTemplate {
    let mut coarse = template.clone();
    for panel in &mut coarse.panels {
        // Frozen panels depend on their full, exact material triangulation.
        if template
            .frozen_panels
            .iter()
            .any(|hold| hold.panel == panel.id)
        {
            continue;
        }
        if let Some(polygon) = &mut panel.polygon {
            let mut settings = polygon.meshing_settings();
            settings.target_edge_m = (3.0 * settings.target_edge_m).min(0.5);
            settings.physics_sizing = None;
            polygon.meshing = Some(settings);
        } else {
            panel.pattern.nx = panel.pattern.nx.div_ceil(3);
            panel.pattern.ny = panel.pattern.ny.div_ceil(3);
        }
    }
    coarse
}

fn resolution_signature(
    template: &GarmentTemplate,
    fine: &CompiledGarment,
    coarse_template: &GarmentTemplate,
    coarse: &CompiledGarment,
) -> Result<String, String> {
    Ok(format!(
        "{}-{}",
        mesh_signature(template, fine)?,
        mesh_signature(coarse_template, coarse)?
    ))
}

fn validate_state(state: &State, garment: &CompiledGarment) -> Result<(), String> {
    let count = garment.mesh.uv.len();
    if state.x.len() != count
        || state.v.len() != count
        || !state.time.is_finite()
        || state.x.iter().chain(&state.v).any(|p| !p.is_finite())
        || garment
            .mesh
            .pins
            .iter()
            .enumerate()
            .any(|(i, pin)| pin.is_some_and(|p| p.distance(state.x[i]) > 1e-10))
    {
        return Err("Invalid coarse sewing checkpoint".into());
    }
    Ok(())
}

impl SavedSewing {
    pub(crate) fn compiled_coarse(
        &self,
        template: &GarmentTemplate,
        fine: &CompiledGarment,
    ) -> Result<CompiledGarment, String> {
        let template_coarse = coarse_template(template);
        let coarse = template_coarse.compile()?;
        self.validate_meshes(
            &coarse,
            &resolution_signature(template, fine, &template_coarse, &coarse)?,
        )?;
        Ok(coarse)
    }

    pub(crate) fn poses(&self) -> [Option<&State>; 2] {
        [self.active.as_ref(), self.joined.as_ref()]
    }

    fn validate_meshes(&self, coarse: &CompiledGarment, signature: &str) -> Result<(), String> {
        if self.signature != signature {
            return Err("Coarse sewing checkpoint belongs to a different garment mesh".into());
        }
        if !self.enabled && self.active.is_some() {
            return Err("An active coarse checkpoint requires Coarse Sew to be enabled".into());
        }
        for state in self.active.iter().chain(&self.joined) {
            validate_state(state, coarse)?;
        }
        if let Some(joined) = &self.joined
            && coarse.max_seam_gap(&joined.x) > COARSE_JOIN_GAP_M
        {
            return Err("Joined coarse checkpoint has an open seam".into());
        }
        Ok(())
    }
}

fn material_map(
    source: &Arc<CompiledGarment>,
    target: &CompiledGarment,
) -> Result<Vec<EmbeddedPoint>, String> {
    let mut mapping = Vec::with_capacity(target.mesh.uv.len());
    for panel in &target.panels {
        let material = MaterialPathIndex::new(source.clone(), &panel.id)?;
        for uv in &target.mesh.uv[panel.vertices.clone()] {
            mapping.push(material.point(*uv)?);
        }
    }
    Ok(mapping)
}

fn transfer(
    source: &State,
    target: &CompiledGarment,
    mapping: &[EmbeddedPoint],
) -> Result<State, String> {
    let mut x = Vec::with_capacity(mapping.len());
    let mut v = Vec::with_capacity(mapping.len());
    for (point, pin) in mapping.iter().zip(&target.mesh.pins) {
        if let Some(pin) = pin {
            x.push(*pin);
            v.push(DVec3::ZERO);
        } else {
            x.push(point.evaluate(&source.x)?);
            v.push(point.evaluate(&source.v)?);
        }
    }
    Ok(State {
        x,
        v,
        time: source.time,
    })
}

/// Group matching vertices by the compiled rest-arclength correspondence.
/// A corner can belong to more than one seam, so align its whole group once.
fn matching_seam_vertices(garment: &CompiledGarment) -> Vec<Vec<usize>> {
    let mut neighbors = BTreeMap::<usize, Vec<usize>>::new();
    for point in garment.seams.iter().flat_map(|seam| &seam.probes) {
        let mut terms = point.terms.iter().filter(|(_, w)| w.abs() > 1e-10);
        if let (Some(&(a, wa)), Some(&(b, wb)), None) = (terms.next(), terms.next(), terms.next())
            && wa * wb < 0.
            && (wa.abs() - 1.).abs() <= 1e-10
            && (wb.abs() - 1.).abs() <= 1e-10
        {
            neighbors.entry(a).or_default().push(b);
            neighbors.entry(b).or_default().push(a);
        }
    }

    let mut groups = Vec::new();
    while let Some((&first, _)) = neighbors.first_key_value() {
        let mut group = Vec::new();
        let mut pending = vec![first];
        while let Some(vertex) = pending.pop() {
            if let Some(adjacent) = neighbors.remove(&vertex) {
                group.push(vertex);
                pending.extend(adjacent);
            }
        }
        groups.push(group);
    }
    groups
}

fn seam_alignment_targets(
    garment: &CompiledGarment,
    groups: &[Vec<usize>],
    pose: &State,
) -> Vec<(usize, DVec3)> {
    let mut targets = Vec::new();
    for group in groups {
        let mut pins = group.iter().filter_map(|&v| garment.mesh.pins[v]);
        let target = if let Some(pin) = pins.next() {
            if pins.any(|other| other != pin) {
                continue;
            }
            pin
        } else {
            let (sum, mass) = group.iter().fold((DVec3::ZERO, 0.), |(sum, mass), &v| {
                let m = garment.mesh.masses[v];
                (sum + m * pose.x[v], mass + m)
            });
            sum / mass
        };
        // A chain of junctions could span more than any individual stitch.
        if group
            .iter()
            .any(|&v| pose.x[v].distance(target) > COARSE_JOIN_GAP_M)
        {
            continue;
        }
        targets.extend(group.iter().filter_map(|&v| {
            (garment.mesh.pins[v].is_none() && pose.x[v] != target).then_some((v, target))
        }));
    }
    targets
}

impl SewingMeshes {
    fn new(template: &GarmentTemplate, fine: Arc<CompiledGarment>) -> Result<Self, String> {
        if fine.seams.is_empty() {
            return Err("Add seams before starting coarse sewing".into());
        }
        let template_coarse = coarse_template(template);
        let coarse = Arc::new(template_coarse.compile()?);
        if coarse.mesh.uv.len() >= fine.mesh.uv.len() {
            return Err("The garment already uses the coarse resolution".into());
        }
        let signature = resolution_signature(template, &fine, &template_coarse, &coarse)?;
        let to_fine = material_map(&coarse, &fine)?;
        let seam_groups = matching_seam_vertices(&fine);
        Ok(Self {
            fine,
            coarse,
            to_fine,
            seam_groups,
            signature,
        })
    }

    fn prepare_fine(
        &self,
        state: &State,
        avatar: &crate::avatar::SurfaceMesh,
    ) -> Result<(State, VbdSolver), String> {
        let transferred = transfer(state, &self.fine, &self.to_fine)?;
        let targets = seam_alignment_targets(&self.fine, &self.seam_groups, &transferred);
        let mut pose = transferred.clone();
        let max_gap = self.fine.max_seam_gap(&transferred.x).min(FINE_JOIN_GAP_M);
        let mut error = "Detailed seam gap still exceeds 5 mm".into();
        let fractions = if targets.is_empty() {
            &[0.0][..]
        } else {
            &[1., 0.75, 0.5, 0.25, 0.]
        };
        for &fraction in fractions {
            for &(v, target) in &targets {
                pose.x[v] = match fraction {
                    1. => target,
                    0. => transferred.x[v],
                    _ => transferred.x[v].lerp(target, fraction),
                };
            }
            if self.fine.max_seam_gap(&pose.x) > max_gap + 1e-12 {
                continue;
            }
            match VbdSolver::new(self.fine.clone(), Some(avatar), &pose) {
                Ok(solver) => return Ok((pose, solver)),
                Err(reason) => error = reason,
            }
        }
        Err(error)
    }
}

impl FittingScene {
    pub fn coarse_sewing_enabled(&self) -> bool {
        self.sewing.as_ref().is_some_and(|session| session.enabled)
    }

    pub fn is_coarse_sewing(&self) -> bool {
        self.sewing
            .as_ref()
            .is_some_and(|s| Arc::ptr_eq(&self.garment, &s.meshes.coarse))
    }

    pub fn has_joined_checkpoint(&self) -> bool {
        self.sewing.as_ref().is_some_and(|s| s.joined.is_some())
    }

    pub fn save_sewing(&self, project: &mut FittingProject) {
        project.state = (!self.is_coarse_sewing()).then(|| self.state.clone());
        project.coarse_sewing = self.sewing.as_ref().map(|session| SavedSewing {
            signature: session.meshes.signature.clone(),
            enabled: session.enabled,
            active: self.is_coarse_sewing().then(|| self.state.clone()),
            joined: session.joined.as_deref().cloned(),
        });
    }

    pub fn start_coarse_sewing(&mut self, template: &GarmentTemplate) -> Result<(), String> {
        let mut session = match &self.sewing {
            Some(session) => session.clone(),
            None => SewingSession {
                enabled: true,
                meshes: Arc::new(SewingMeshes::new(template, self.garment.clone())?),
                joined: None,
            },
        };
        let coarse = &session.meshes.coarse;
        let pose = coarse.initial_state.clone();
        VbdSolver::new(coarse.clone(), Some(&self.collider.surface), &pose)?;
        session.enabled = true;
        self.garment = coarse.clone();
        self.state = pose;
        self.sewing = Some(session);
        Ok(())
    }

    pub fn stop_coarse_sewing(&mut self) {
        if let Some(session) = &mut self.sewing {
            session.enabled = false;
            if Arc::ptr_eq(&self.garment, &session.meshes.coarse) {
                self.garment = session.meshes.fine.clone();
                self.state = self.garment.initial_state.clone();
            }
            if session.joined.is_none() {
                self.sewing = None;
            }
        }
    }

    pub fn resume_coarse_sewing(&mut self, project: &FittingProject) -> Result<(), String> {
        let Some(saved) = &project.coarse_sewing else {
            return Ok(());
        };
        let meshes = Arc::new(SewingMeshes::new(&project.template, self.garment.clone())?);
        saved.validate_meshes(&meshes.coarse, &meshes.signature)?;
        if let Some(pose) = &saved.active {
            VbdSolver::new(meshes.coarse.clone(), Some(&self.collider.surface), pose)?;
            self.garment = meshes.coarse.clone();
            self.state = pose.clone();
        }
        self.sewing = Some(SewingSession {
            enabled: saved.enabled,
            meshes,
            joined: saved.joined.clone().map(Arc::new),
        });
        Ok(())
    }

    pub fn coarse_seams_joined(&self) -> bool {
        self.is_coarse_sewing() && self.garment.max_seam_gap(&self.state.x) <= COARSE_JOIN_GAP_M
    }

    /// Build and validate the detailed solver before changing the scene.
    pub fn finish_coarse_sewing(&mut self) -> Result<VbdSolver, String> {
        if !self.coarse_seams_joined() {
            return Err("Coarse seams must be within 10 mm before the handoff".into());
        }
        let session = self.sewing.as_mut().expect("checked active coarse session");
        let (fine, solver) = session
            .meshes
            .prepare_fine(&self.state, &self.collider.surface)?;
        session.joined = Some(Arc::new(std::mem::replace(&mut self.state, fine)));
        self.garment = session.meshes.fine.clone();
        Ok(solver)
    }

    pub fn reset_to_joined(&mut self) -> Result<(), String> {
        let session = self.sewing.as_ref().ok_or("Coarse sewing is disabled")?;
        let joined = session
            .joined
            .as_ref()
            .ok_or("No joined sewing checkpoint")?;
        let (fine, _) = session
            .meshes
            .prepare_fine(joined, &self.collider.surface)?;
        self.garment = session.meshes.fine.clone();
        self.state = fine;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{garment::presets::GarmentKind, vbd::VbdSettings};

    #[test]
    fn usd_resumes_coarse_sewing_and_restores_the_joined_handoff() {
        let directory = tempfile::tempdir().unwrap();
        let avatar = directory.path().join("avatar.obj");
        std::fs::write(&avatar, "v 10 0 0\nv 11 0 0\nv 10 1 0\nf 1 2 3\n").unwrap();
        let path = directory.path().join("sewn.usda");
        let mut project = FittingProject::basic(GarmentKind::Tshirt, 1, avatar);
        project.template = GarmentTemplate::two_panel_demo();
        project.template.panels[1].pattern.ny = project.template.panels[0].pattern.ny;
        project.template.panels[1].placement.rotation_degrees = DVec3::ZERO;
        project.template.panels[1].placement.translation = DVec3::new(0.008, 1., 0.);
        let mut scene = project.compile().unwrap();
        let detailed_vertices = scene.state.x.len();
        scene.start_coarse_sewing(&project.template).unwrap();
        let coarse_vertices = scene.state.x.len();
        assert!(coarse_vertices < detailed_vertices);
        scene.state.time = 8.;
        for (velocity, pin) in scene.state.v.iter_mut().zip(&scene.garment.mesh.pins) {
            if pin.is_none() {
                *velocity = DVec3::new(0.01, 0., 0.);
            }
        }

        scene.save_sewing(&mut project);
        project.save(&path).unwrap();
        let mut project = FittingProject::load(&path).unwrap();
        scene = project.compile().unwrap();
        scene.resume_coarse_sewing(&project).unwrap();
        assert!(scene.is_coarse_sewing());
        assert_eq!(scene.state.x.len(), coarse_vertices);

        let settings = VbdSettings {
            gravity: DVec3::ZERO,
            ..Default::default()
        };
        assert!(scene.garment.max_seam_gap(&scene.state.x) > FINE_JOIN_GAP_M);
        assert!(scene.coarse_seams_joined());
        let joined_time = scene.state.time;
        let mut detailed_solver = scene.finish_coarse_sewing().unwrap();
        assert_eq!(scene.state.time, joined_time);
        assert!(scene.has_joined_checkpoint());
        assert_eq!(scene.state.x.len(), detailed_vertices);
        assert!(scene.garment.max_seam_gap(&scene.state.x) <= FINE_JOIN_GAP_M);
        let groups = matching_seam_vertices(&scene.garment);
        assert!(!groups.is_empty());
        for group in groups {
            let first = scene.state.x[group[0]];
            assert!(group.iter().all(|&v| scene.state.x[v] == first));
        }
        let joined_x = scene.state.x.clone();
        let joined_v = scene.state.v.clone();
        assert!(joined_v.iter().any(|v| v.length() > 0.));
        detailed_solver
            .step(&mut scene.state, &settings, None)
            .unwrap();
        assert!(scene.state.time > joined_time);

        scene.save_sewing(&mut project);
        project.save(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        for group in ["Coarse", "Detailed", "JoinedCoarse"] {
            assert!(text.contains(&format!("def Xform \"{group}\"")));
        }
        let mut project = FittingProject::load(&path).unwrap();
        let mut reopened = project.compile().unwrap();
        reopened.resume_coarse_sewing(&project).unwrap();
        assert!(!reopened.is_coarse_sewing());
        assert_eq!(reopened.state.time, scene.state.time);
        assert_eq!(reopened.state.x, scene.state.x);
        reopened.reset_to_joined().unwrap();
        assert_eq!(reopened.state.time, joined_time);
        assert_eq!(reopened.state.x, joined_x);
        assert_eq!(reopened.state.v, joined_v);

        reopened.stop_coarse_sewing();
        assert!(!reopened.coarse_sewing_enabled());
        reopened.save_sewing(&mut project);
        project.save(&path).unwrap();
        let mut project = FittingProject::load(&path).unwrap();
        let mut disabled = project.compile().unwrap();
        disabled.resume_coarse_sewing(&project).unwrap();
        assert!(!disabled.coarse_sewing_enabled());
        disabled.reset_to_joined().unwrap();
        assert_eq!(disabled.state.x, joined_x);

        project.template.panels[0].pattern.nx += 1;
        project.state = None;
        project.mesh_signature = None;
        assert!(
            project
                .compile()
                .unwrap()
                .resume_coarse_sewing(&project)
                .is_err()
        );
    }

    #[test]
    fn handoff_backs_off_alignment_against_the_avatar() {
        let directory = tempfile::tempdir().unwrap();
        let avatar = directory.path().join("avatar.obj");
        std::fs::write(
            &avatar,
            "v 0.0015 0.3 -0.1\nv 0.0015 0.5 -0.1\nv 0.0015 0.4 0.1\nf 1 2 3\n",
        )
        .unwrap();
        let mut project = FittingProject::basic(GarmentKind::Tshirt, 1, avatar);
        project.template = GarmentTemplate::two_panel_demo();
        project.template.panels[0].pins.clear();
        project.template.panels[1].pattern.ny = project.template.panels[0].pattern.ny;
        project.template.panels[1].placement.rotation_degrees = DVec3::ZERO;
        project.template.panels[1].placement.translation = DVec3::new(0.003, 1., 0.);
        let mut scene = project.compile().unwrap();
        scene.start_coarse_sewing(&project.template).unwrap();
        let initial_gap = scene.garment.max_seam_gap(&scene.state.x);
        scene.finish_coarse_sewing().unwrap();
        let detailed_gap = scene.garment.max_seam_gap(&scene.state.x);
        assert!(detailed_gap > 1e-6 && detailed_gap < initial_gap);
    }
}
