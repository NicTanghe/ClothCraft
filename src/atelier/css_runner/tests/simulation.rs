//! USD camera and 3D navigation regressions.

use super::super::super::{DocumentFiles, worker};
use super::super::actions::{RunnerAction, apply_runner_action};
use super::super::app::create_runner_app;
use super::super::board::geometry::viewport_3d_rect;
use super::super::input::handle_runner_event;
use super::super::state::CssRunnerState;
use super::support::{pointer_btn_ev, pointer_move_ev, selection_test_state};
use clothcraft::css_ui::load_studio_stylesheet;
use clothcraft::fitting::FittingProject;
use clothcraft::garment::presets::GarmentKind;
use cssimpler::renderer::{EngineEvent, FrameInfo, RedrawSchedule, SceneProvider};
use std::time::Duration;

#[test]
fn accepted_solver_snapshot_publishes_points_without_reauthoring_normals() {
    use cssimpler::renderer::gpu::openusd::gf;

    let _guard = worker::WORKER_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let sheet = load_studio_stylesheet().unwrap();
    let mut app = create_runner_app(selection_test_state(dir.path()), &sheet);
    let panel = &app.state().scene.garment.panels[0];
    let path = clothcraft::usd_scene::viewport_panel_path(&panel.id);
    let vertex = panel.vertices.start;
    let stage = app.state().usd_scene.as_ref().unwrap().stage().clone();
    let read = |attribute| {
        stage
            .attribute(format!("{path}.{attribute}"))
            .unwrap()
            .get::<Vec<gf::Vec3f>>()
            .unwrap()
            .unwrap()
    };
    let initial_points = read("points");
    let initial_normals = read("normals");
    let state = app.state();
    let mut pose = state.scene.state.clone();
    pose.x[vertex].z += 0.1;
    *state.worker_latest.lock().unwrap() = Some(worker::Done {
        generation: state.generation,
        had_grab: false,
        sewing: None,
        result: Ok((pose, Default::default())),
    });
    app.frame(FrameInfo {
        delta: Duration::ZERO,
        frame_index: 0,
    });
    assert_eq!(app.state().step_count, 1);
    assert_ne!(read("points"), initial_points);
    assert_eq!(read("normals"), initial_normals);
}

#[test]
fn test_3d_camera_orbit_zoom_and_reset_usd() {
    let _guard = worker::WORKER_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let stylesheet = load_studio_stylesheet().expect("load studio stylesheet");
    let dir = tempfile::tempdir().expect("tempdir");
    let avatar = dir.path().join("avatar.obj");
    std::fs::write(&avatar, "v 0 0 -10\nv 1 0 -10\nv 0 1 -10\nf 1 2 3\n").expect("write avatar");
    let project = FittingProject::basic(GarmentKind::Tshirt, 0, avatar);
    let scene = project.compile().expect("compile scene");
    let files = DocumentFiles {
        output: dir.path().join("out_cam"),
        source: None,
        modified: false,
    };
    let (tx, latest) = worker::start_cpu().expect("start cpu worker");
    let state = CssRunnerState::new(project, scene, files, tx, latest);
    let mut app = create_runner_app(state, &stylesheet);
    app.set_viewport(cssimpler::renderer::ViewportSize::new(1600, 980));
    app.frame(FrameInfo {
        delta: Duration::from_millis(16),
        frame_index: 0,
    });

    let read_xform = |st: &CssRunnerState| {
        st.usd_camera_scene
            .as_ref()
            .unwrap()
            .stage()
            .attribute(format!(
                "{}.xformOp:transform",
                clothcraft::usd_scene::VIEWPORT_CAMERA_PATH
            ))
            .unwrap()
            .get::<cssimpler::renderer::gpu::openusd::gf::Matrix4d>()
            .unwrap()
            .unwrap()
            .0
    };
    let initial_xf = read_xform(app.state());
    let initial_yaw = app.state().camera.yaw;
    let initial_dist = app.state().camera.distance;
    let stage = app.state().usd_scene.as_ref().unwrap().stage().clone();
    let geometry_changes = std::rc::Rc::new(std::cell::Cell::new(0));
    let changes = geometry_changes.clone();
    stage.add_sink(
        move |_: &_, _: &cssimpler::renderer::gpu::openusd::usd::CommittedChange| {
            changes.set(changes.get() + 1);
        },
    );

    let vp3d = viewport_3d_rect(app.state());
    let cx = vp3d.x + vp3d.w * 0.5;
    let cy = vp3d.y + vp3d.h * 0.5;
    handle_runner_event(app.state_mut(), &pointer_move_ev(cx, cy));
    handle_runner_event(app.state_mut(), &pointer_btn_ev(true));
    // Pointer motion updates state but defers the repaint to the next frame.
    assert!(!handle_runner_event(
        app.state_mut(),
        &pointer_move_ev(cx + 45.0, cy - 20.0)
    ));
    handle_runner_event(app.state_mut(), &pointer_btn_ev(false));
    assert!((app.state().camera.yaw - initial_yaw).abs() > 0.1);
    assert!(!handle_runner_event(
        app.state_mut(),
        &EngineEvent::Scroll {
            delta: cssimpler::renderer::ScrollDelta::Lines { x: 0.0, y: 2.0 },
            modifiers: cssimpler::renderer::KeyboardModifiers::default(),
        }
    ));
    assert!((app.state().camera.distance - initial_dist).abs() > 0.1);
    assert_ne!(read_xform(app.state()), initial_xf);

    // Reset via RunnerAction::CamReset button in #rail-3d
    app.state_mut().actions.push(RunnerAction::CamReset);
    app.frame(FrameInfo {
        delta: Duration::from_millis(16),
        frame_index: 1,
    });
    assert!((app.state().camera.yaw - initial_yaw).abs() < 1e-6);
    assert!((app.state().camera.distance - initial_dist).abs() < 1e-6);
    assert_eq!(read_xform(app.state()), initial_xf);
    assert_eq!(
        geometry_changes.get(),
        0,
        "navigation must preserve the geometry cache"
    );
}

#[test]
fn paused_fitting_step_wakes_the_ui() {
    let _guard = worker::WORKER_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let sheet = load_studio_stylesheet().unwrap();
    let mut app = create_runner_app(selection_test_state(dir.path()), &sheet);
    let (wake, notifications) = std::sync::mpsc::channel();
    app.install_update_wake(std::sync::Arc::new(move || {
        let _ = wake.send(());
    }));
    app.frame(FrameInfo {
        delta: Duration::ZERO,
        frame_index: 0,
    });
    assert_eq!(app.redraw_schedule(), RedrawSchedule::OnInvalidation);
    assert_eq!(app.next_update_at(), None);

    app.state_mut().trigger_worker_step(true);
    notifications.recv_timeout(Duration::from_secs(10)).unwrap();
    app.frame(FrameInfo {
        delta: Duration::ZERO,
        frame_index: 1,
    });
    assert_eq!(app.state().step_count, 1, "{}", app.state().status_message);
    assert!(!app.state().playing);
    assert_eq!(app.next_update_at(), None);
}

#[test]
fn coarse_sew_action_hands_playback_to_the_detailed_mesh() {
    let _guard = worker::WORKER_TEST_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let avatar = dir.path().join("avatar.obj");
    std::fs::write(&avatar, "v 10 0 0\nv 11 0 0\nv 10 1 0\nf 1 2 3\n").unwrap();
    let mut project = FittingProject::basic(GarmentKind::Tshirt, 1, avatar);
    project.template = clothcraft::garment::GarmentTemplate::two_panel_demo();
    project.template.panels[1].placement.rotation_degrees = glam::DVec3::ZERO;
    project.template.panels[1].placement.translation = glam::DVec3::new(0.003, 1., 0.);
    let scene = project.compile().unwrap();
    let vertex_count = scene.state.x.len();
    let (tx, latest) = worker::start_cpu().unwrap();
    let files = DocumentFiles {
        output: dir.path().to_owned(),
        source: None,
        modified: false,
    };
    let state = CssRunnerState::new(project, scene, files, tx, latest);
    let stylesheet = load_studio_stylesheet().unwrap();
    let mut app = create_runner_app(state, &stylesheet);
    app.set_viewport(cssimpler::renderer::ViewportSize::new(1600, 980));
    app.state_mut().settings.gravity = glam::DVec3::ZERO;
    apply_runner_action(app.state_mut(), RunnerAction::ToggleCoarseSewing, false);
    assert!(app.state().scene.is_coarse_sewing());
    assert!(app.state().scene.state.x.len() < vertex_count);

    apply_runner_action(app.state_mut(), RunnerAction::Step, false);
    for frame_index in 0..2 {
        let start = std::time::Instant::now();
        while app.state().worker_latest.lock().unwrap().is_none() {
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(5));
        }
        app.frame(FrameInfo {
            delta: Duration::ZERO,
            frame_index,
        });
        assert_eq!(app.state().scene.state.x.len(), vertex_count);
        assert!(app.state().scene.has_joined_checkpoint());
        if frame_index == 0 {
            apply_runner_action(app.state_mut(), RunnerAction::Step, false);
        }
    }
    assert!(
        app.find_element_bounds_by_id("#sim-coarse-sew-btn")
            .is_some()
    );
    assert!(
        app.find_element_bounds_by_id("#sim-reset-joined-btn")
            .is_some()
    );
    let draped_time = app.state().scene.state.time;
    apply_runner_action(app.state_mut(), RunnerAction::ResetJoined, false);
    assert!(app.state().scene.state.time < draped_time);
    assert_eq!(app.state().scene.state.x.len(), vertex_count);
    assert!(!app.state().playing);
}
