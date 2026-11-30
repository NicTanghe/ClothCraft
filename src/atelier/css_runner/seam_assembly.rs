//! Schedule non-overlapping guided seams on the selected solver.

use super::state::CssRunnerState;
use clothcraft::fitting::seam_placement::{self, EdgeJoinBatch};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn start_next(state: &mut CssRunnerState) {
    if state.seam_assembly.is_some() {
        return;
    }
    let mut joins = Vec::new();
    let mut driven = BTreeSet::new();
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
            Ok(join) if join.vertices().all(|v| !driven.contains(&v)) => {
                driven.extend(join.vertices());
                joins.push(join);
            }
            Ok(_) => {
                // Seams sharing a vertex have to wait for the current guides.
            }
            Err(error) => {
                state.status_message = format!("Could not join {} · {error}", seam.id);
                state.seam_join_errors.insert(seam.id.clone(), error);
            }
        }
    }
    if !joins.is_empty() {
        let seams = joins
            .iter()
            .map(|join| join.seam_id.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let backend = if state.gpu_sim {
            state.contact_method.label()
        } else {
            "CPU VBD"
        };
        state.generation = state.generation.wrapping_add(1);
        state.worker_pending = false;
        state.status_message = format!("Joining {seams} · {backend}");
        state.seam_assembly = Some(EdgeJoinBatch::new(joins));
    }
}

pub(super) fn consume_pose(state: &mut CssRunnerState, errors: BTreeMap<String, String>) {
    let batch = state.seam_assembly.as_ref().expect("active seam batch");
    if !batch
        .joins
        .iter()
        .all(|join| join.at_target(&state.scene.state) || errors.contains_key(&join.seam_id))
    {
        return;
    }
    let batch = state.seam_assembly.take().expect("completed seam batch");
    state.joined_seams.extend(
        batch
            .joins
            .into_iter()
            .map(|join| join.seam_id)
            .filter(|id| !errors.contains_key(id)),
    );
    state.status_message = errors.first_key_value().map_or_else(
        || "Seam joins completed".into(),
        |(id, error)| format!("Could not join {id} · {error}"),
    );
    state.seam_join_errors.extend(errors);
    // Step waits for a fresh request. Play continues with the next group or
    // with the next guides and the newly active stitch forces.
    reschedule(state);
}

pub(super) fn failed(state: &mut CssRunnerState, error: String) {
    let batch = state.seam_assembly.take().expect("active seam batch");
    for join in batch.joins {
        if join.at_target(&state.scene.state) {
            state.joined_seams.insert(join.seam_id);
        } else {
            state.seam_join_errors.insert(join.seam_id, error.clone());
        }
    }
    state.status_message = format!("Could not complete seam joins · {error}");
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
