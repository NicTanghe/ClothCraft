//! Drive both sewing boundaries while the simulation worker advances the cloth.

use super::{editing::install_authoring_edit_with_pose, state::CssRunnerState};
use clothcraft::{
    fitting::seam_placement::{self, Approach},
    model::State,
    vbd::VbdMetrics,
};

pub(super) struct SeamAssembly {
    pub approach: Approach,
    draft: Option<super::board::types::ToolDraft2d>,
}

pub(super) fn begin(state: &mut CssRunnerState, approach: Approach) {
    state.generation = state.generation.wrapping_add(1);
    state.worker_pending = false;
    let draft = if approach.edit.is_some() {
        let scene = &approach.scene;
        if let Some(usd) = &state.usd_scene {
            let _ = clothcraft::usd_scene::update_panel_viewport_mesh(
                usd,
                &scene.garment,
                &scene.state,
                state.shading,
            );
        }
        state.draft_2d.clone()
    } else {
        None
    };
    state.seam_assembly = Some(SeamAssembly { approach, draft });
    state.status_message = if state.playing {
        "Joining seam"
    } else {
        "Press Play or Step to join the seam · Esc cancels"
    }
    .into();
}

pub(super) fn begin_existing(state: &mut CssRunnerState, id: &str) -> bool {
    match seam_placement::prepare_existing(&state.scene, &state.project.template, id) {
        Ok(approach) => {
            state.seam_mode_error = None;
            begin(state, approach);
            true
        }
        Err(error) => {
            state.generation = state.generation.wrapping_add(1);
            state.worker_pending = false;
            report_failure(state, Some(id), error);
            false
        }
    }
}

fn report_failure(state: &mut CssRunnerState, id: Option<&str>, error: String) {
    state.playing = false;
    state.active_category = super::state::ObjectCategory::Sewing;
    if let Some(id) = id {
        state.selected_seam = Some(id.into());
    }
    state.status_message = format!("Join on Play unavailable · {error}");
    state.seam_mode_error = Some(error);
}

pub(super) fn cancel(state: &mut CssRunnerState) -> bool {
    let queued = state.seam_to_join.take().is_some();
    let cancelled = cancel_motion(state).is_some() || queued;
    if cancelled {
        state.seam_mode_error = None;
        state.status_message = "Seam joining cancelled".into();
        state.send_control_state(false);
    }
    cancelled
}

pub(super) fn cancel_motion(state: &mut CssRunnerState) -> Option<SeamAssembly> {
    let assembly = state.seam_assembly.take()?;
    state.generation = state.generation.wrapping_add(1);
    state.worker_pending = false;
    state.playing = false;
    if assembly.approach.edit.is_some()
        && let Some(usd) = &state.usd_scene
    {
        let _ = clothcraft::usd_scene::update_panel_viewport_mesh(
            usd,
            &state.scene.garment,
            &state.scene.state,
            state.shading,
        );
        state.sync_usd_wireframe();
    } else {
        state.sync_usd_simulation_pose();
    }
    state.request_viewport_redraw();
    Some(assembly)
}

pub(super) fn receive(state: &mut CssRunnerState, result: Result<(State, VbdMetrics), String>) {
    let assembly = state.seam_assembly.as_mut().expect("active edge join");
    match result {
        Ok((pose, metrics)) => {
            state.step_count += 1;
            state.step_ms = metrics.step_ms;
            state.last_metrics = Some(metrics);
            if assembly.approach.join.at_target(&pose) {
                let Approach { edit, join, .. } = state
                    .seam_assembly
                    .take()
                    .expect("completed edge join")
                    .approach;
                state.seam_to_join = None;
                state.selected_seam = Some(join.seam_id);
                state.seam_mode_error = None;
                let message = "Joined the full seam".to_owned();
                if let Some(edit) = edit {
                    let old = state.project.template.clone();
                    state.draft_2d = None;
                    install_authoring_edit_with_pose(state, edit, Some(old), message, Some(pose));
                } else {
                    state.scene.state = pose;
                    state.generation = state.generation.wrapping_add(1);
                    state.files.modified = true;
                    state.sync_usd_simulation_pose();
                    state.send_control_state(false);
                    state.status_message = message;
                }
            } else {
                assembly.approach.scene.state = pose;
                state.sync_usd_simulation_pose();
            }
            state.request_viewport_redraw();
        }
        Err(error) => {
            let assembly = cancel_motion(state).expect("failed edge join");
            state.draft_2d = assembly.draft;
            let existing = assembly.approach.edit.is_none();
            report_failure(
                state,
                existing.then_some(&assembly.approach.join.seam_id),
                error,
            );
            state.send_control_state(false);
        }
    }
}
