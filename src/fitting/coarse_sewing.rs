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
use std::sync::Arc;

/// Maximum separation of corresponding stitch points on both meshes.
const JOIN_GAP_M: f64 = 0.005;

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
            && coarse.max_seam_gap(&joined.x) > JOIN_GAP_M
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
        Ok(Self {
            fine,
            coarse,
            to_fine,
            signature,
        })
    }

    fn fine_state(&self, state: &State) -> Result<State, String> {
        let fine = transfer(state, &self.fine, &self.to_fine)?;
        if self.fine.max_seam_gap(&fine.x) > JOIN_GAP_M {
            return Err("Detailed seam gap still exceeds 5 mm".into());
        }
        Ok(fine)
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
        self.is_coarse_sewing() && self.garment.max_seam_gap(&self.state.x) <= JOIN_GAP_M
    }

    /// Build and validate the detailed solver before changing the scene.
    pub fn finish_coarse_sewing(&mut self) -> Result<VbdSolver, String> {
        if !self.coarse_seams_joined() {
            return Err("Coarse seams must be within 5 mm before the handoff".into());
        }
        let session = self.sewing.as_mut().expect("checked active coarse session");
        let fine = session.meshes.fine_state(&self.state)?;
        let garment = session.meshes.fine.clone();
        let solver = VbdSolver::new(garment.clone(), Some(&self.collider.surface), &fine)?;
        session.joined = Some(Arc::new(std::mem::replace(&mut self.state, fine)));
        self.garment = garment;
        Ok(solver)
    }

    pub fn reset_to_joined(&mut self) -> Result<(), String> {
        let session = self.sewing.as_ref().ok_or("Coarse sewing is disabled")?;
        let joined = session
            .joined
            .as_ref()
            .ok_or("No joined sewing checkpoint")?;
        let fine = session.meshes.fine_state(joined)?;
        let garment = session.meshes.fine.clone();
        VbdSolver::new(garment.clone(), Some(&self.collider.surface), &fine)?;
        self.garment = garment;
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
        project.template.panels[1].placement.rotation_degrees = DVec3::ZERO;
        project.template.panels[1].placement.translation = DVec3::new(0.003, 1., 0.);
        let mut scene = project.compile().unwrap();
        let detailed_vertices = scene.state.x.len();
        scene.start_coarse_sewing(&project.template).unwrap();
        let coarse_vertices = scene.state.x.len();
        assert!(coarse_vertices < detailed_vertices);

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
        let mut solver = VbdSolver::new(
            scene.garment.clone(),
            Some(&scene.collider.surface),
            &scene.state,
        )
        .unwrap();
        solver.step(&mut scene.state, &settings, None).unwrap();
        assert!(scene.coarse_seams_joined());
        let joined_time = scene.state.time;
        let mut detailed_solver = scene.finish_coarse_sewing().unwrap();
        assert_eq!(scene.state.time, joined_time);
        assert!(scene.has_joined_checkpoint());
        assert_eq!(scene.state.x.len(), detailed_vertices);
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
}
