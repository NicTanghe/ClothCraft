//! The 2D Sew tool waits for an explicit easing choice before committing.

use super::super::super::{DocumentFiles, worker};
use super::super::actions::{RunnerUiOp, apply_runner_ui_op};
use super::super::board::geometry::panel_edge_length_m;
use super::super::board::rendering::render_runner_2d_paths;
use super::super::board::types::ToolDraft2d;
use super::super::editing::{
    commit_authoring_command, confirm_pending_sew, sew_lengths_equal, undo_redo_2d,
};
use super::super::input::handle_runner_event;
use super::super::state::CssRunnerState;
use super::support::{count_class, selection_test_state};
use clothcraft::authoring::Command;
use clothcraft::fitting::FittingProject;
use clothcraft::garment::GarmentTemplate;
use clothcraft::garment::presets::GarmentKind;
use cssimpler::renderer::EngineEvent;
use glam::DVec2;

fn named_key(name: &str) -> EngineEvent {
    EngineEvent::Key(cssimpler::renderer::KeyboardEvent {
        logical_key: cssimpler::renderer::KeyIdentity::Named(name.into()),
        physical_key: None,
        location: cssimpler::renderer::KeyLocation::Standard,
        state: cssimpler::renderer::ButtonState::Pressed,
        repeat: false,
        modifiers: cssimpler::renderer::KeyboardModifiers::default(),
    })
}

type EdgeLen = (String, String, f64);

/// One pair of boundaries on different panels whose lengths are equal (as the
/// seam compiler measures equality) and one pair that clearly differs.
fn sew_pairs(template: &GarmentTemplate) -> ((EdgeLen, EdgeLen), (EdgeLen, EdgeLen)) {
    let mut edges = Vec::new();
    for panel in &template.panels {
        if let Some(poly) = &panel.polygon {
            for edge in &poly.edges {
                if let Some(len) = panel_edge_length_m(panel, edge) {
                    edges.push((panel.id.clone(), edge.clone(), len));
                }
            }
        }
    }
    let mut equal = None;
    let mut unequal = None;
    for (i, x) in edges.iter().enumerate() {
        for y in &edges[i + 1..] {
            if x.0 == y.0 {
                continue;
            }
            if sew_lengths_equal(x.2, y.2) {
                equal.get_or_insert((x.clone(), y.clone()));
            } else if (x.2 - y.2).abs() > 1e-3 {
                unequal.get_or_insert((x.clone(), y.clone()));
            }
        }
    }
    (
        equal.expect("fixture has an equal-length pair"),
        unequal.expect("fixture has an unequal-length pair"),
    )
}

fn pending_sew(pair: &(EdgeLen, EdgeLen)) -> ToolDraft2d {
    ToolDraft2d::SewConfirm {
        a: (pair.0.0.clone(), pair.0.1.clone()),
        b: (pair.1.0.clone(), pair.1.1.clone()),
        reverse: false,
        a_len_m: pair.0.2,
        b_len_m: pair.1.2,
    }
}

#[test]
fn native_sewing_requires_an_explicit_easing_choice() {
    let _guard = worker::WORKER_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().expect("tempdir");
    let avatar = dir.path().join("avatar.obj");
    std::fs::write(&avatar, "v 0 0 -10\nv 1 0 -10\nv 0 1 -10\nf 1 2 3\n").expect("write avatar");
    let mut project = FittingProject::basic(GarmentKind::Tshirt, 1, avatar);
    // Free every boundary so the fixture's own seams cannot overlap the test seams.
    project.template.seams.clear();
    let scene = project.compile().expect("compile scene");
    let files = DocumentFiles {
        output: dir.path().join("out"),
        source: None,
        modified: false,
    };
    let (tx, latest) = worker::start_cpu().expect("start cpu worker");
    let mut state = CssRunnerState::new(project, scene, files, tx, latest);
    let (equal, unequal) = sew_pairs(&state.project.template);

    // Unequal lengths: plain confirmation (button or Enter) is refused and
    // keeps the draft; nothing is committed.
    state.draft_2d = Some(pending_sew(&unequal));
    assert!(!confirm_pending_sew(&mut state, false));
    assert!(handle_runner_event(&mut state, &named_key("Enter")));
    assert!(state.project.template.seams.is_empty());
    assert!(matches!(
        state.draft_2d,
        Some(ToolDraft2d::SewConfirm { .. })
    ));
    assert!(state.status_message.contains("Sew with easing"));

    // Escape cancels: document and history unchanged.
    assert!(handle_runner_event(&mut state, &named_key("Escape")));
    assert!(state.draft_2d.is_none());
    assert!(state.project.template.seams.is_empty());
    assert!(
        !undo_redo_2d(&mut state, false),
        "cancel must not create history"
    );

    // Cancel button behaves the same way.
    state.draft_2d = Some(pending_sew(&unequal));
    apply_runner_ui_op(&mut state, RunnerUiOp::CancelSew);
    assert!(state.draft_2d.is_none());
    assert!(state.project.template.seams.is_empty());

    // Explicit easing commits one eased seam as one undo entry.
    state.draft_2d = Some(pending_sew(&unequal));
    apply_runner_ui_op(&mut state, RunnerUiOp::ConfirmSew { ease: true });
    assert_eq!(
        state.project.template.seams.len(),
        1,
        "{}",
        state.status_message
    );
    assert!(state.project.template.seams[0].allow_ease);
    assert!(state.status_message.contains("easing"));
    assert!(undo_redo_2d(&mut state, false));
    assert!(state.project.template.seams.is_empty());

    // Equal lengths: Enter sews without easing.
    state.draft_2d = Some(pending_sew(&equal));
    assert!(handle_runner_event(&mut state, &named_key("Enter")));
    assert_eq!(
        state.project.template.seams.len(),
        1,
        "{}",
        state.status_message
    );
    assert!(!state.project.template.seams[0].allow_ease);
    assert!(state.draft_2d.is_none());
}

#[test]
fn mirror_sewing_previews_both_pairs_and_checks_reflected_easing_before_commit() {
    let _guard = worker::WORKER_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let mut state = selection_test_state(dir.path());
    let fabric = state.project.template.panels[0].fabric.clone();
    assert!(commit_authoring_command(
        &mut state,
        Command::Polygon {
            points: vec![
                DVec2::ZERO,
                DVec2::new(0.3, 0.),
                DVec2::new(0.3, 0.2),
                DVec2::new(0., 0.2),
            ],
            tangents: vec![],
            meshing: Default::default(),
            fabric,
            replace: true,
        },
        "Created test panel",
    ));
    let id = state.project.template.panels[0].id.clone();
    assert!(commit_authoring_command(
        &mut state,
        Command::Duplicate { panel: id },
        "Duplicated test panel",
    ));
    let panel = state.project.template.panels[1].id.clone();
    assert!(commit_authoring_command(
        &mut state,
        Command::Anchor {
            panel,
            anchor: 3,
            position: DVec2::new(0., 0.2001),
        },
        "Adjusted the reflected boundary",
    ));
    let side = |i: usize| {
        let panel = &state.project.template.panels[i];
        let edge = panel.polygon.as_ref().unwrap().edges[1].clone();
        let len = panel_edge_length_m(panel, &edge).unwrap();
        (panel.id.clone(), edge, len)
    };
    let pair = (side(0), side(1));
    assert!(sew_lengths_equal(pair.0.2, pair.1.2));
    state
        .mirrored_pieces
        .extend([pair.0.0.clone(), pair.1.0.clone()]);
    state.draft_2d = Some(pending_sew(&pair));
    let (paths, _) = render_runner_2d_paths(&state);
    assert_eq!(count_class(&paths, "tool-draft-sew"), 2);
    assert_eq!(count_class(&paths, "tool-draft-sew-reflected"), 2);
    assert!(!confirm_pending_sew(&mut state, false));
    assert!(state.status_message.contains("Sew with easing"));
    assert!(state.project.template.seams.is_empty());
    assert!(state.draft_2d.is_some());
    assert!(
        confirm_pending_sew(&mut state, true),
        "{}",
        state.status_message
    );
    assert_eq!(state.project.template.seams.len(), 2);
    assert!(state.project.template.seams[1].allow_ease);
    assert!(state.draft_2d.is_none());
    assert!(undo_redo_2d(&mut state, false));
    assert!(state.project.template.seams.is_empty());
}

/// Two equal straight edges with opposing boundary directions and a large
/// placement gap. The second piece starts rotated, as in a rough arrangement.
fn alignment_fixture(dir: &std::path::Path) -> (CssRunnerState, ToolDraft2d) {
    use clothcraft::garment::template::Placement;
    use glam::DVec3;

    let mut state = selection_test_state(dir);
    let fabric = state.project.template.panels[0].fabric.clone();
    assert!(commit_authoring_command(
        &mut state,
        Command::Polygon {
            points: vec![
                DVec2::ZERO,
                DVec2::new(0.3, 0.0),
                DVec2::new(0.3, 0.2),
                DVec2::new(0.0, 0.2),
            ],
            tangents: vec![],
            meshing: Default::default(),
            fabric,
            replace: true,
        },
        "Created rectangle",
    ));
    let first = state.project.template.panels[0].id.clone();
    assert!(commit_authoring_command(
        &mut state,
        Command::Duplicate { panel: first },
        "Duplicated rectangle",
    ));
    let second = state.project.template.panels[1].id.clone();
    assert!(commit_authoring_command(
        &mut state,
        Command::Place {
            panel: second,
            placement: Placement {
                translation: DVec3::new(0.8, 1.5, 0.7),
                rotation_degrees: DVec3::new(0.0, 0.0, 35.0),
            },
        },
        "Roughly placed second rectangle",
    ));
    let side = |idx: usize, edge: usize| {
        let panel = &state.project.template.panels[idx];
        (
            panel.id.clone(),
            panel.polygon.as_ref().unwrap().edges[edge].clone(),
        )
    };
    let draft = ToolDraft2d::SewConfirm {
        a: side(0, 1),
        b: side(1, 3),
        reverse: true,
        a_len_m: 0.2,
        b_len_m: 0.2,
    };
    (state, draft)
}

fn publish_worker_result(state: &mut CssRunnerState, done: worker::Done) {
    use super::super::actions::update_runner;
    use cssimpler::renderer::FrameInfo;
    use std::time::Duration;

    *state.worker_latest.lock().unwrap() = Some(done);
    update_runner(
        state,
        FrameInfo {
            frame_index: state.step_count,
            delta: Duration::from_millis(16),
        },
    );
}

#[test]
fn joining_new_edges_advances_the_surrounding_cloth_and_enables_the_stitch_at_contact() {
    use super::super::actions::{RunnerAction, apply_runner_action};
    use clothcraft::{garment::template::Placement, vbd::VbdSolver};
    use glam::DVec3;
    use std::sync::mpsc;

    let _guard = worker::WORKER_TEST_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let (mut state, draft) = alignment_fixture(dir.path());
    let placement_a = state.project.template.panels[0].placement.clone();
    let panel_b = state.project.template.panels[1].id.clone();
    assert!(commit_authoring_command(
        &mut state,
        Command::Place {
            panel: panel_b,
            placement: Placement {
                translation: placement_a.translation + DVec3::new(0.34, 0.0, 0.0),
                ..placement_a
            },
        },
        "Placed rectangles next to one another",
    ));
    let original = state.scene.state.clone();
    let (send, receive) = mpsc::channel();
    state.worker_tx = send;
    state.draft_2d = Some(draft);
    apply_runner_ui_op(&mut state, RunnerUiOp::AlignAndSew { ease: false });
    assert!(state.seam_assembly.is_none());
    assert!(state.project.template.seams[0].join_on_play);
    assert!(receive.try_iter().all(|work| !work.playing && !work.once));
    apply_runner_action(&mut state, RunnerAction::Step, false);
    let mut work = receive.try_recv().unwrap();
    assert!(!work.playing && work.once);

    let mut join = work.edge_join.take().unwrap().joins.remove(0);
    let mut solver = VbdSolver::new_with_inactive_seams(
        work.scene.garment.clone(),
        Some(&work.scene.collider.surface),
        &work.scene.state,
        &work.inactive_seams,
    )
    .unwrap();
    assert!(solver.garment.seams.is_empty());
    let [seam] = work.scene.garment.seams.as_slice() else {
        panic!("Expected one pending seam");
    };
    let pair = seam.probes[0].terms.clone();
    assert_eq!(pair.len(), 2);
    let [a, b] = [pair[0].0, pair[1].0];
    let midpoint = (original.x[a] + original.x[b]) * 0.5;
    let other = (0..original.x.len())
        .find(|v| {
            seam.probes
                .iter()
                .all(|probe| probe.terms.iter().all(|term| term.0 != *v))
        })
        .unwrap();

    for step in 0..180 {
        let metrics = join
            .step(&mut solver, &mut work.scene.state, &work.settings)
            .unwrap();
        let pose = &work.scene.state;
        assert!((pose.x[a] + pose.x[b]).distance(midpoint * 2.0) < 1e-12);
        if step == 0 {
            assert_ne!(pose.x[a], original.x[a]);
            assert_ne!(pose.x[b], original.x[b]);
            assert!(pose.x[other].y < original.x[other].y);
            assert!(pose.v[other].y < 0.0);
        }
        publish_worker_result(
            &mut state,
            worker::Done {
                generation: work.generation,
                had_grab: false,
                join_errors: Default::default(),
                result: Ok((pose.clone(), metrics)),
            },
        );
        if join.finished() {
            break;
        }
        assert_eq!(state.scene.state.x, pose.x);
        assert!(state.joined_seams.is_empty());
    }
    assert!(join.finished());
    assert!(state.seam_assembly.is_none());
    assert!(state.project.template.seams[0].join_on_play);
    assert!(state.joined_seams.contains(&seam.id));
    assert!(receive.try_recv().unwrap().inactive_seams.is_empty());
    assert!(seam.max_gap(&state.scene.state.x) < 1e-8);
    assert!(state.scene.state.time > original.time);
    let mut solver = VbdSolver::new(
        state.scene.garment.clone(),
        Some(&state.scene.collider.surface),
        &state.scene.state,
    )
    .unwrap();
    solver
        .step(&mut state.scene.state, &state.settings, None)
        .unwrap();
    assert!(undo_redo_2d(&mut state, false));
    assert!(state.project.template.seams.is_empty());
}

#[test]
fn playback_keeps_running_and_starts_the_next_seam_after_a_blocked_join() {
    use super::super::actions::{RunnerAction, apply_runner_action};
    use std::sync::mpsc;

    let _guard = worker::WORKER_TEST_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let (mut state, draft) = alignment_fixture(dir.path());
    let [first, second] = add_adjacent_seams(&mut state, draft);
    let (send, receive) = mpsc::channel();
    state.worker_tx = send;
    for id in [&first, &second] {
        enable_join(&mut state, id);
    }
    assert!(receive.try_iter().all(|work| !work.playing && !work.once));

    apply_runner_action(&mut state, RunnerAction::PlayPause, false);
    let first_work = receive.try_recv().unwrap();
    assert!(first_work.playing);
    assert_eq!(first_work.edge_join.unwrap().joins[0].seam_id, first);
    assert_eq!(first_work.inactive_seams.len(), 2);
    let mut accepted_pose = state.scene.state.clone();
    accepted_pose.time += state.settings.dt;
    publish_worker_result(
        &mut state,
        worker::Done {
            generation: first_work.generation,
            had_grab: false,
            join_errors: Default::default(),
            result: Ok((accepted_pose.clone(), Default::default())),
        },
    );
    publish_worker_result(
        &mut state,
        worker::Done {
            generation: first_work.generation,
            had_grab: false,
            join_errors: Default::default(),
            result: Err("Contact blocked the moving edges".into()),
        },
    );
    let second_work = receive.try_recv().unwrap();
    assert!(state.playing && second_work.playing);
    assert_eq!(second_work.edge_join.unwrap().joins[0].seam_id, second);
    assert_eq!(second_work.scene.state.time, accepted_pose.time);
    assert_eq!(second_work.inactive_seams.len(), 2);
    assert!(state.seam_join_errors.contains_key(&first));
    assert!(
        state
            .project
            .template
            .seams
            .iter()
            .all(|seam| seam.join_on_play)
    );

    publish_worker_result(
        &mut state,
        worker::Done {
            generation: second_work.generation,
            had_grab: false,
            join_errors: Default::default(),
            result: Err("Contact blocked the moving edges".into()),
        },
    );
    let normal_work = receive.try_recv().unwrap();
    assert!(normal_work.playing && normal_work.edge_join.is_none());
    assert_eq!(normal_work.inactive_seams.len(), 2);
    state.reset_simulation();
    assert!(state.seam_join_errors.is_empty());
    assert!(
        state
            .project
            .template
            .seams
            .iter()
            .all(|seam| seam.join_on_play)
    );
}

fn add_adjacent_seams(state: &mut CssRunnerState, draft: ToolDraft2d) -> [String; 2] {
    state.draft_2d = Some(draft);
    assert!(confirm_pending_sew(state, false));
    let side = |index: usize| {
        let panel = &state.project.template.panels[index];
        (
            panel.id.clone(),
            panel.polygon.as_ref().unwrap().edges[0].clone(),
        )
    };
    state.draft_2d = Some(ToolDraft2d::SewConfirm {
        a: side(0),
        b: side(1),
        reverse: false,
        a_len_m: 0.3,
        b_len_m: 0.3,
    });
    assert!(confirm_pending_sew(state, false));
    [
        state.project.template.seams[0].id.clone(),
        state.project.template.seams[1].id.clone(),
    ]
}

fn enable_join(state: &mut CssRunnerState, id: &str) {
    apply_runner_ui_op(state, RunnerUiOp::SelectSeam(id.to_owned()));
    apply_runner_ui_op(
        state,
        RunnerUiOp::SetSeamMode {
            id: id.to_owned(),
            join_on_play: true,
        },
    );
}

#[test]
fn sew_tab_saves_independent_modes_for_multiple_seams() {
    use super::super::actions::{RunnerAction, apply_runner_action};
    use super::super::app::create_runner_app;
    use cssimpler::renderer::{FrameInfo, ViewportSize, dispatch_click};
    use std::{sync::mpsc, time::Duration};

    let _guard = worker::WORKER_TEST_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let (mut state, draft) = alignment_fixture(dir.path());
    let [first, second] = add_adjacent_seams(&mut state, draft);
    let first_row = format!("#sew-select-{first}");
    let second_row = format!("#sew-select-{second}");

    let (send, receive) = mpsc::channel();
    state.worker_tx = send;

    let stylesheet = clothcraft::css_ui::load_studio_stylesheet().unwrap();
    let mut app = create_runner_app(state, &stylesheet);
    app.set_viewport(ViewportSize::new(1440, 960));
    let frame = |index| FrameInfo {
        frame_index: index,
        delta: Duration::from_nanos(16_666_667),
    };
    app.frame(frame(0));
    for (index, selector) in [
        "#sewing-tab",
        first_row.as_str(),
        "#selected-seam-join",
        second_row.as_str(),
        "#selected-seam-join",
        first_row.as_str(),
        "#selected-seam-solver",
        "#selected-seam-join",
    ]
    .into_iter()
    .enumerate()
    {
        let bounds = app.find_element_bounds_by_id(selector).expect(selector);
        assert!(
            dispatch_click(
                app.scene(),
                bounds.x + bounds.width * 0.5,
                bounds.y + bounds.height * 0.5
            ),
            "{selector} at {bounds:?}"
        );
        app.frame(frame(index as u64 + 1));
        assert!(app.state().seam_assembly.is_none());
        let seams = &app.state().project.template.seams;
        assert_eq!(seams[0].join_on_play, index >= 2 && index != 6);
        assert_eq!(seams[1].join_on_play, index >= 4);
    }
    assert!(receive.try_iter().all(|work| !work.playing && !work.once));
    let path = dir.path().join("seam-modes.usda");
    app.state_mut().save_project_to_path(&path);
    let restored = FittingProject::load(&path).unwrap();
    assert!(restored.template.seams.iter().all(|seam| seam.join_on_play));
    restored.compile().unwrap();
    assert!(undo_redo_2d(app.state_mut(), false));
    assert!(!app.state().project.template.seams[0].join_on_play);
    assert!(app.state().project.template.seams[1].join_on_play);
    assert!(undo_redo_2d(app.state_mut(), true));
    assert!(receive.try_iter().all(|work| !work.playing && !work.once));

    apply_runner_action(app.state_mut(), RunnerAction::Step, false);
    let work = receive.try_recv().unwrap();
    assert!(!work.playing && work.once);
    assert_eq!(work.edge_join.unwrap().joins[0].seam_id, first);
    assert_eq!(work.inactive_seams.len(), 2);
}

#[test]
fn play_drives_two_registered_joins_and_then_continues_simulating() {
    use super::super::actions::{RunnerAction, apply_runner_action, update_runner};
    use clothcraft::{
        garment::template::Placement,
        usd_scene::{
            VIEWPORT_GARMENT_PATH, garment_stage_usda, viewport_panel_path,
            viewport_scene_from_usda,
        },
    };
    use cssimpler::renderer::{FrameInfo, gpu::openusd::gf};
    use glam::DVec3;
    use std::time::{Duration, Instant};

    let _guard = worker::WORKER_TEST_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let (mut state, draft) = alignment_fixture(dir.path());
    let placement_a = state.project.template.panels[0].placement.clone();
    let panel_b = state.project.template.panels[1].id.clone();
    assert!(commit_authoring_command(
        &mut state,
        Command::Place {
            panel: panel_b,
            placement: Placement {
                translation: placement_a.translation + DVec3::X * 0.34,
                ..placement_a
            },
        },
        "Place the first pair",
    ));
    state.draft_2d = Some(draft.clone());
    apply_runner_ui_op(&mut state, RunnerUiOp::AlignAndSew { ease: false });
    for i in 0..2 {
        let panel = state.project.template.panels[i].clone();
        assert!(commit_authoring_command(
            &mut state,
            Command::Duplicate { panel: panel.id },
            "Duplicate a rectangle",
        ));
        let copy = state.project.template.panels.last().unwrap().id.clone();
        assert!(commit_authoring_command(
            &mut state,
            Command::Place {
                panel: copy,
                placement: Placement {
                    translation: panel.placement.translation + DVec3::X * 2.0,
                    ..panel.placement
                },
            },
            "Place the second pair",
        ));
    }
    let ToolDraft2d::SewConfirm {
        mut a,
        mut b,
        reverse,
        a_len_m,
        b_len_m,
    } = draft
    else {
        unreachable!("fixture contains a seam")
    };
    a.0.clone_from(&state.project.template.panels[2].id);
    b.0.clone_from(&state.project.template.panels[3].id);
    state.draft_2d = Some(ToolDraft2d::SewConfirm {
        a,
        b,
        reverse,
        a_len_m,
        b_len_m,
    });
    apply_runner_ui_op(&mut state, RunnerUiOp::AlignAndSew { ease: false });
    assert_eq!(state.project.template.seams.len(), 2);

    let usd = viewport_scene_from_usda(
        &garment_stage_usda(&state.scene.garment, &state.scene.state).unwrap(),
    )
    .unwrap()
    .with_deforming_meshes(VIEWPORT_GARMENT_PATH)
    .unwrap();
    let points_path = format!(
        "{}.points",
        viewport_panel_path(&state.project.template.panels[0].id)
    );
    let read_points = || {
        usd.stage()
            .attribute(points_path.as_str())
            .unwrap()
            .get::<Vec<gf::Vec3f>>()
            .unwrap()
            .unwrap()
    };
    let original_points = read_points();
    state.usd_scene = Some(usd.clone());
    state.settings.dt = 1.0 / 120.0;
    state.settings.iterations = 4;
    apply_runner_action(&mut state, RunnerAction::PlayPause, false);
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut frame_index = 0;
    let mut displayed_motion = false;
    let mut joined_at = None;
    while Instant::now() < deadline && state.playing && state.seam_join_errors.is_empty() {
        let delta = Duration::from_millis(5);
        std::thread::sleep(delta);
        update_runner(&mut state, FrameInfo { frame_index, delta });
        frame_index += 1;
        if !displayed_motion {
            displayed_motion = read_points() != original_points;
        }
        if state.joined_seams.len() == 2 {
            let meeting_time = *joined_at.get_or_insert(state.scene.state.time);
            if state.scene.state.time > meeting_time {
                break;
            }
        }
    }

    assert!(state.playing, "{}", state.status_message);
    assert!(
        state.seam_join_errors.is_empty(),
        "{:?}",
        state.seam_join_errors
    );
    assert!(
        displayed_motion,
        "The viewport should show motion during the guided join"
    );
    assert_eq!(state.joined_seams.len(), 2, "{}", state.status_message);
    assert!(joined_at.is_some_and(|time| state.scene.state.time > time));
    assert!(state.seam_assembly.is_none());
    apply_runner_action(&mut state, RunnerAction::PlayPause, false);
}

#[test]
#[ignore = "full-resolution T-shirt and mannequin playback takes about a minute on CPU"]
fn tshirt_play_joins_both_side_seams_on_the_mannequin() {
    check_tshirt_playback(false);
}

#[test]
#[ignore = "opt-in wgpu test with both side seams on the bundled mannequin"]
fn tshirt_gpu_play_joins_both_side_seams_on_the_mannequin() {
    check_tshirt_playback(true);
}

fn check_tshirt_playback(use_gpu: bool) {
    use super::super::actions::{RunnerAction, apply_runner_action, update_runner};
    use cssimpler::renderer::FrameInfo;
    use std::{
        collections::BTreeSet,
        time::{Duration, Instant},
    };

    let _guard = worker::WORKER_TEST_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let software = use_gpu && std::env::var("CLOTHCRAFT_TEST_SOFTWARE_WGPU").as_deref() == Ok("1");
    let subdivisions = if software {
        std::env::var("CLOTHCRAFT_TEST_WGPU_SUBDIVISIONS").map_or(2, |value| value.parse().unwrap())
    } else {
        2
    };
    let project = FittingProject::basic(
        GarmentKind::Tshirt,
        subdivisions,
        "assets/makehuman/mannequin.obj".into(),
    );
    let scene = project.compile().unwrap();
    let files = DocumentFiles {
        output: dir.path().to_owned(),
        source: None,
        modified: false,
    };
    let (tx, latest) = if use_gpu {
        let (device, queue) = if software {
            let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
            descriptor.backends = wgpu::Backends::VULKAN;
            let instance = wgpu::Instance::new(descriptor);
            let adapter =
                pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
            let info = adapter.get_info();
            eprintln!(
                "wgpu adapter: {} / {:?} / {:?}",
                info.name, info.backend, info.device_type
            );
            pollster::block_on(adapter.request_device(&Default::default())).unwrap()
        } else {
            clothcraft::gpu_avbd::request_device().unwrap()
        };
        worker::start(device, queue).unwrap()
    } else {
        worker::start_cpu().unwrap()
    };
    let mut state = CssRunnerState::new(project, scene, files, tx, latest);
    state.gpu_sim = use_gpu;
    if software && let Ok(sweeps) = std::env::var("CLOTHCRAFT_TEST_WGPU_SWEEPS") {
        state.settings.iterations = sweeps.parse().unwrap();
    }
    let seam_ids = ["side-right", "side-left"];
    let original = state.scene.state.clone();
    let edges: Vec<BTreeSet<_>> = seam_ids
        .iter()
        .flat_map(|id| {
            state
                .scene
                .garment
                .panels
                .iter()
                .map(move |panel| panel.boundaries[*id].iter().copied().collect())
        })
        .collect();
    for id in seam_ids {
        enable_join(&mut state, id);
    }
    let max_gap = |state: &CssRunnerState, id: &str| {
        state
            .scene
            .garment
            .seams
            .iter()
            .find(|seam| seam.id == id)
            .unwrap()
            .max_gap(&state.scene.state.x)
    };
    eprintln!(
        "T-shirt: {} cloth vertices, {} mannequin triangles, initial side gap {:.0} mm",
        state.scene.state.x.len(),
        state.scene.collider.surface.triangles.len(),
        max_gap(&state, seam_ids[0]) * 1000.0,
    );
    let started = Instant::now();
    // Step exactly once to observe the first accepted positions before the
    // worker can coalesce them with later steps.
    apply_runner_action(&mut state, RunnerAction::Step, false);
    assert_eq!(state.seam_assembly.as_ref().unwrap().joins.len(), 2);
    let timeout = Duration::from_secs(300);
    let mut frame_index = 0;
    let delta = Duration::from_millis(10);
    while started.elapsed() < timeout && state.worker_pending && state.seam_join_errors.is_empty() {
        std::thread::sleep(delta);
        update_runner(&mut state, FrameInfo { frame_index, delta });
        frame_index += 1;
    }
    assert_eq!(
        state.scene.state.time, state.settings.dt,
        "{}",
        state.status_message
    );
    if use_gpu {
        // This is the resident backend's metric. CPU VBD reports a measured
        // detection time and must not be selected for the guided step.
        assert!(state.last_metrics.as_ref().unwrap().detection_ms.is_nan());
    }
    for edge in &edges {
        assert!(
            edge.iter()
                .all(|&v| state.scene.state.x[v] != original.x[v]),
            "an entire edge should move on the first guided step"
        );
    }
    assert!(
        (0..original.x.len()).any(|v| !edges.iter().any(|edge| edge.contains(&v))
            && state.scene.state.v[v].length() > 1e-5),
        "surrounding cloth should gain velocity under simulation"
    );
    for id in seam_ids {
        assert!(max_gap(&state, id) < 0.530);
    }
    eprintln!(
        "First guided step moved all four edges in {:.1}s",
        started.elapsed().as_secs_f64()
    );

    let mut guide_samples = Vec::new();
    let mut sample_clock = original.time;
    let mut sample = |state: &CssRunnerState| {
        if state.scene.state.time > sample_clock {
            sample_clock = state.scene.state.time;
            if let Some(metrics) = &state.last_metrics
                && let Some(check) = metrics.guide_check_ms
            {
                assert!(metrics.iterations <= 2);
                guide_samples.push([check, metrics.step_ms - check, metrics.step_ms]);
            }
        }
    };
    sample(&state);
    apply_runner_action(&mut state, RunnerAction::PlayPause, false);
    let mut joined_at = None;
    let mut verified = BTreeSet::new();
    let mut next_sample = 0.1;
    while started.elapsed() < timeout && state.playing && state.seam_join_errors.is_empty() {
        std::thread::sleep(delta);
        update_runner(&mut state, FrameInfo { frame_index, delta });
        frame_index += 1;
        sample(&state);
        if state.scene.state.time >= next_sample {
            eprintln!(
                "t={:.3}s: right {:.1} mm, left {:.1} mm",
                state.scene.state.time,
                max_gap(&state, seam_ids[0]) * 1000.0,
                max_gap(&state, seam_ids[1]) * 1000.0,
            );
            next_sample += 0.1;
        }
        for id in seam_ids {
            if state.joined_seams.contains(id) && verified.insert(id) {
                assert!(
                    max_gap(&state, id) <= 1e-8,
                    "{id} did not meet along its full length"
                );
                eprintln!(
                    "{id} reached full contact after {:.1}s wall time, {:.3}s simulated",
                    started.elapsed().as_secs_f64(),
                    state.scene.state.time
                );
            }
        }
        if state.joined_seams.len() == seam_ids.len() {
            let meeting_time = *joined_at.get_or_insert(state.scene.state.time);
            if state.scene.state.time > meeting_time {
                break;
            }
        }
    }

    assert!(state.playing, "{}", state.status_message);
    assert!(
        state.seam_join_errors.is_empty(),
        "{:?}",
        state.seam_join_errors
    );
    assert_eq!(
        state.joined_seams.len(),
        seam_ids.len(),
        "{}",
        state.status_message
    );
    assert!(joined_at.is_some_and(|time| state.scene.state.time > time));
    assert!(state.seam_assembly.is_none());
    let normal = state.last_metrics.as_ref().unwrap();
    assert_eq!(normal.iterations, state.settings.iterations);
    assert!(normal.guide_check_ms.is_none());
    let count = guide_samples.len() as f64;
    let mean = |i: usize| guide_samples.iter().map(|sample| sample[i]).sum::<f64>() / count;
    eprintln!(
        "{} observed guide snapshots: guide check {:.2} ms, cloth backend {:.2} ms, total {:.2} ms (means); first ordinary step {:.2} ms",
        guide_samples.len(),
        mean(0),
        mean(1),
        mean(2),
        normal.step_ms,
    );
    apply_runner_action(&mut state, RunnerAction::PlayPause, false);
}
