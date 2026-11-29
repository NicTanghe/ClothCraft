//! Schedule the document's guided seams during desktop playback.

use super::state::CssRunnerState;
use clothcraft::fitting::seam_placement;

pub(super) fn start_next(state: &mut CssRunnerState) {
    if state.seam_assembly.is_some() {
        return;
    }
    for seam in &state.project.template.seams {
        if !seam.join_on_play
            || state.joined_seams.contains(&seam.id)
            || state.seam_join_errors.contains_key(&seam.id)
        {
            continue;
        }
        match seam_placement::prepare_join(&state.scene, &state.project.template, &seam.id) {
            Ok(join) if join.at_target(&state.scene.state) => {
                state.joined_seams.insert(seam.id.clone());
            }
            Ok(join) => {
                state.generation = state.generation.wrapping_add(1);
                state.worker_pending = false;
                state.status_message = format!("Joining {} · CPU VBD", seam.id);
                state.seam_assembly = Some(join);
                break;
            }
            Err(error) => {
                state.status_message = format!("Could not join {} · {error}", seam.id);
                state.seam_join_errors.insert(seam.id.clone(), error);
            }
        }
    }
}

pub(super) fn consume_pose(state: &mut CssRunnerState) {
    if state
        .seam_assembly
        .as_ref()
        .is_some_and(|join| join.at_target(&state.scene.state))
    {
        let id = state
            .seam_assembly
            .take()
            .expect("completed edge join")
            .seam_id;
        state.status_message = format!("Joined {id}");
        state.joined_seams.insert(id);
        // Resume ordinary playback or start the next seam. Step sends no new
        // simulation step until the user asks for one.
        reschedule(state);
    }
}

pub(super) fn failed(state: &mut CssRunnerState, error: String) {
    let join = state.seam_assembly.take().expect("active edge join");
    state.status_message = format!("Could not join {} · {error}", join.seam_id);
    state.seam_join_errors.insert(join.seam_id, error);
    reschedule(state);
}

pub(super) fn reschedule(state: &mut CssRunnerState) {
    state.seam_assembly = None;
    state.generation = state.generation.wrapping_add(1);
    state.worker_pending = false;
    state.send_control_state(false);
}

pub(super) fn cancel(state: &mut CssRunnerState) -> bool {
    if state.seam_assembly.is_none() {
        return false;
    }
    state.playing = false;
    reschedule(state);
    state.status_message = "Seam joining paused".into();
    true
}
