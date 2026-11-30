//! Startup and short OGC recovery for either resident fitting solver.
use super::{ContactMethod, GpuAvbd, StepError};
use crate::{
    gpu_vbd::GpuVbd,
    model::State,
    vbd::{Grab, HybridPhase, VbdMetrics, VbdSettings, VbdSolver},
};
use std::time::Instant;

enum NextStep {
    Startup,
    Resident,
    Settling,
}

pub struct FittingGpu {
    resident: GpuAvbd,
    hybrid: Option<GpuVbd>,
    next: NextStep,
}

impl FittingGpu {
    pub fn new(device: wgpu::Device, queue: wgpu::Queue) -> Self {
        Self {
            resident: GpuAvbd::new(device, queue),
            hybrid: None,
            next: NextStep::Startup,
        }
    }

    /// Rebuild the resident checkpoint and prime the next adaptive run.
    pub fn reset(&mut self) {
        self.resident.reset();
        self.next = NextStep::Startup;
    }

    pub fn step(
        &mut self,
        solver: &mut VbdSolver,
        state: &mut State,
        settings: &VbdSettings,
        grab: Option<&Grab>,
        method: ContactMethod,
        adaptive: bool,
    ) -> Result<VbdMetrics, String> {
        self.resident.contact_method = method;
        if !adaptive {
            return self.resident.step(solver, state, settings, grab);
        }

        let started = Instant::now();
        let (phase, reason) = match self.next {
            NextStep::Startup => (HybridPhase::Startup, None),
            NextStep::Settling => (HybridPhase::Settling, None),
            NextStep::Resident => {
                let reason = match self
                    .resident
                    .step_classified(solver, state, settings, grab, true)
                {
                    Ok(metrics) => return Ok(metrics),
                    Err(error @ (StepError::Numerical(_) | StepError::UnstableMotion)) => {
                        error.into_message()
                    }
                    Err(error) => return Err(error.into_message()),
                };
                (HybridPhase::Recovery, Some(reason))
            }
        };

        let mut candidate = state.clone();
        let hybrid = self.hybrid.get_or_insert_with(|| {
            let mut hybrid = GpuVbd::new(self.resident.device.clone(), self.resident.queue.clone());
            // Use the original exact CPU detector for recovery and GPU VBD
            // for local solves. Precision-limited solves stay in CPU f64.
            hybrid.filter_contacts = false;
            hybrid
        });
        let mut metrics = hybrid
            .step(solver, &mut candidate, settings, grab)
            .map_err(|error| match reason {
                Some(reason) => format!("{reason}; CPU/GPU recovery failed: {error}"),
                None => error,
            })?;
        self.next =
            if phase == HybridPhase::Recovery && chaotic(solver, state, &candidate, settings) {
                NextStep::Settling
            } else {
                NextStep::Resident
            };
        *state = candidate;
        metrics.hybrid_phase = Some(phase);
        metrics.step_ms = started.elapsed().as_secs_f64() * 1000.0;
        Ok(metrics)
    }
}

/// Velocity change relative to damped free flight, expressed in step-length units.
pub(super) struct MotionGuard {
    dt: f64,
    damp: f64,
    gravity_step: glam::DVec3,
    radius_squared: f64,
}

impl MotionGuard {
    pub(super) fn new(settings: &VbdSettings) -> Self {
        let dt = settings.dt;
        Self {
            dt,
            damp: 1.0 + settings.damping * dt,
            gravity_step: settings.gravity * (dt * dt),
            radius_squared: settings.contact.radius.powi(2),
        }
    }

    pub(super) fn unstable(&self, before: glam::DVec3, after: glam::DVec3) -> bool {
        let old = before * self.dt;
        let new = after * self.dt;
        let free = (old + self.gravity_step) / self.damp;
        let kick = (new - free).length_squared();
        !kick.is_finite()
            || kick >= 16.0 * self.radius_squared
            || (kick >= self.radius_squared
                && old.dot(new) < 0.0
                && old.length_squared().min(new.length_squared()) >= 0.0625 * self.radius_squared)
    }
}

/// Check the hybrid retry to decide if it needs one more settling step.
fn chaotic(solver: &VbdSolver, before: &State, after: &State, settings: &VbdSettings) -> bool {
    let guard = MotionGuard::new(settings);
    before
        .v
        .iter()
        .zip(&after.v)
        .zip(&solver.garment.mesh.pins)
        .any(|((&before, &after), pin)| pin.is_none() && guard.unstable(before, after))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        avatar::SurfaceMesh,
        garment::{CompiledGarment, GarmentTemplate},
    };
    use glam::DVec3;
    use std::sync::Arc;

    fn panel() -> Arc<CompiledGarment> {
        let mut template = GarmentTemplate::two_panel_demo();
        template.panels.truncate(1);
        template.seams.clear();
        Arc::new(template.compile().unwrap())
    }

    #[test]
    fn detects_kicks_and_reversals_while_ignoring_damped_free_flight_and_pins() {
        let garment = panel();
        let settings = VbdSettings::default();
        let mut before = garment.initial_state.clone();
        before.v.fill(DVec3::X);
        let solver = VbdSolver::new(garment.clone(), None, &before).unwrap();
        let free = garment.mesh.pins.iter().position(Option::is_none).unwrap();
        let pin = garment.mesh.pins.iter().position(Option::is_some).unwrap();
        let mut after = before.clone();
        let expected =
            (DVec3::X + settings.gravity * settings.dt) / (1.0 + settings.damping * settings.dt);
        after.v.fill(expected);
        after.v[pin] = DVec3::Z * 1e6;
        assert!(!chaotic(&solver, &before, &after, &settings));

        after.v[free] = expected + DVec3::Y * 4.1 * settings.contact.radius / settings.dt;
        assert!(chaotic(&solver, &before, &after, &settings));

        before.v[free] = DVec3::Z * 0.6 * settings.contact.radius / settings.dt;
        after.v[free] = -before.v[free];
        assert!(chaotic(&solver, &before, &after, &settings));
    }

    #[test]
    #[ignore = "opt-in dense GPU trajectory and step-time comparison"]
    fn dense_quiet_steps_match_plain_solver() {
        let (device, queue) = super::super::tests::test_device();
        let mut template = GarmentTemplate::two_panel_demo();
        template.panels.truncate(1);
        template.seams.clear();
        template.panels[0].pattern.nx = 64;
        template.panels[0].pattern.ny = 64;
        let garment = Arc::new(template.compile().unwrap());
        let settings = VbdSettings {
            dt: 1. / 240.,
            iterations: 8,
            ..Default::default()
        };
        let mut adaptive = FittingGpu::new(device.clone(), queue.clone());
        let mut plain = GpuAvbd::new(device, queue);
        for method in [ContactMethod::Ipc, ContactMethod::BarrierAl] {
            adaptive.reset();
            plain.reset();
            plain.contact_method = method;
            let mut state = garment.initial_state.clone();
            let mut solver = VbdSolver::new(garment.clone(), None, &state).unwrap();
            let startup = adaptive
                .step(&mut solver, &mut state, &settings, None, method, true)
                .unwrap();
            assert_eq!(startup.hybrid_phase, Some(HybridPhase::Startup));
            let mut control = state.clone();
            let mut control_solver = VbdSolver::new(garment.clone(), None, &control).unwrap();
            let mut differences = Vec::new();
            for pair in 0..13 {
                let mut adaptive_step = || {
                    let metrics = adaptive
                        .step(&mut solver, &mut state, &settings, None, method, true)
                        .unwrap();
                    assert!(
                        metrics.hybrid_phase.is_none(),
                        "unexpected recovery on quiet cloth"
                    );
                    metrics.step_ms
                };
                let mut plain_step = || {
                    plain
                        .step(&mut control_solver, &mut control, &settings, None)
                        .unwrap()
                        .step_ms
                };
                // Alternate order so one mode does not always get a warmer device.
                let difference = if pair % 2 == 0 {
                    let baseline = plain_step();
                    adaptive_step() - baseline
                } else {
                    let adaptive_ms = adaptive_step();
                    adaptive_ms - plain_step()
                };
                assert_eq!(state.x, control.x);
                assert_eq!(state.v, control.v);
                assert_eq!(state.time, control.time);
                if pair >= 4 {
                    differences.push(difference);
                }
            }
            differences.sort_by(f64::total_cmp);
            eprintln!(
                "{method:?}, {} vertices: median paired adaptive minus plain = {:.3} ms",
                state.x.len(),
                differences[differences.len() / 2]
            );
        }
    }

    #[test]
    #[ignore = "opt-in wgpu integration check for both adaptive solvers"]
    fn adaptive_gpu_starts_recovers_and_returns_to_each_resident_solver() {
        let (device, queue) = super::super::tests::test_device();

        let garment = panel();
        let settings = VbdSettings {
            dt: 1.0 / 60.0,
            gravity: DVec3::ZERO,
            iterations: 2,
            ..Default::default()
        };
        let mut gpu = FittingGpu::new(device, queue);
        for method in [ContactMethod::Ipc, ContactMethod::BarrierAl] {
            gpu.reset();
            let mut state = garment.initial_state.clone();
            let mut solver = VbdSolver::new(garment.clone(), None, &state).unwrap();

            let startup = gpu
                .step(&mut solver, &mut state, &settings, None, method, true)
                .unwrap();
            assert_eq!(startup.hybrid_phase, Some(HybridPhase::Startup));
            assert_eq!(startup.detection_updates, 1);
            assert_eq!(state.time, settings.dt);

            let resident = gpu
                .step(&mut solver, &mut state, &settings, None, method, true)
                .unwrap();
            assert_eq!(resident.hybrid_phase, None);
            assert_eq!(
                resident.barrier_al.is_some(),
                method == ContactMethod::BarrierAl
            );

            let free = garment.mesh.pins.iter().position(Option::is_none).unwrap();
            state.v[free] = DVec3::Z * 8.0;
            let checkpoint = state.clone();
            assert!(matches!(
                gpu.resident
                    .step_classified(&mut solver, &mut state, &settings, None, true),
                Err(StepError::UnstableMotion)
            ));
            assert_eq!(state.x, checkpoint.x);
            assert_eq!(state.v, checkpoint.v);
            assert_eq!(state.time, checkpoint.time);
            let recovery = gpu
                .step(&mut solver, &mut state, &settings, None, method, true)
                .unwrap();
            assert_eq!(recovery.hybrid_phase, Some(HybridPhase::Recovery));
            assert_eq!(state.time, checkpoint.time + settings.dt);
            assert!(matches!(gpu.next, NextStep::Settling));
            let settling = gpu
                .step(&mut solver, &mut state, &settings, None, method, true)
                .unwrap();
            assert_eq!(settling.hybrid_phase, Some(HybridPhase::Settling));
            assert!(matches!(gpu.next, NextStep::Resident));
            assert_eq!(state.time, checkpoint.time + 2.0 * settings.dt);

            // Restore quiet motion to observe the backend chosen on the next
            // requested step after the two-frame recovery.
            state.x.clone_from(&garment.initial_state.x);
            state.v.fill(DVec3::ZERO);
            let resumed = gpu
                .step(&mut solver, &mut state, &settings, None, method, true)
                .unwrap();
            assert_eq!(resumed.hybrid_phase, None);
            assert_eq!(
                resumed.barrier_al.is_some(),
                method == ContactMethod::BarrierAl
            );
        }

        // One micrometre is separable for the f64 contact solver and within
        // the resident solver's f32 clearance. The retry should need one step.
        gpu.reset();
        let obstacle = SurfaceMesh {
            vertices: vec![
                DVec3::new(-3.0, -3.0, -1e-6),
                DVec3::new(3.0, -3.0, -1e-6),
                DVec3::new(0.0, 3.0, -1e-6),
            ],
            triangles: vec![[0, 1, 2]],
        };
        let mut state = garment.initial_state.clone();
        let mut solver = VbdSolver::new(garment.clone(), Some(&obstacle), &state).unwrap();
        let startup = gpu
            .step(
                &mut solver,
                &mut state,
                &settings,
                None,
                ContactMethod::Ipc,
                true,
            )
            .unwrap();
        assert_eq!(startup.hybrid_phase, Some(HybridPhase::Startup));
        assert!(startup.contact_terms > 0);
        state.x.clone_from(&garment.initial_state.x);
        state.v.fill(DVec3::ZERO);
        let mut trial = state.clone();
        assert!(matches!(
            gpu.resident
                .step_classified(&mut solver, &mut trial, &settings, None, true),
            Err(StepError::Numerical(_))
        ));
        assert_eq!(trial.time, state.time);
        let recovery = gpu
            .step(
                &mut solver,
                &mut state,
                &settings,
                None,
                ContactMethod::Ipc,
                true,
            )
            .unwrap();
        assert_eq!(recovery.hybrid_phase, Some(HybridPhase::Recovery));
        assert!(matches!(gpu.next, NextStep::Resident));
        assert_eq!(state.time, 2.0 * settings.dt);
    }
}
