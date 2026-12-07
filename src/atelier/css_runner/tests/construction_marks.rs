//! Verify construction marks through the native inspector and metric board.

use super::super::{
    actions::{RunnerUiOp, apply_runner_ui_op},
    app::create_runner_app,
    board::{geometry::panel_to_board_pt, rendering::render_runner_2d_paths},
    construction_marks::MarkAction,
    editing::undo_redo_2d,
    ui::number::NumberField,
};
use super::support::{board_to_screen_px, pointer_btn_ev, pointer_move_ev, selection_test_state};
use clothcraft::{
    css_ui::load_studio_stylesheet, fitting::FittingProject, garment::trims::TrimKind,
};
use cssimpler::renderer::{FrameInfo, ViewportSize, dispatch_click};
use std::time::Duration;

#[test]
fn construction_marks_are_drawn_on_the_piece_and_save_without_resetting_drape() {
    let _guard = super::super::super::worker::WORKER_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let mut state = selection_test_state(dir.path());
    state.project.template.panels[0].layout_rotation_degrees = 17.;
    let garment = &state.scene.garment;
    let tri = &garment.mesh.triangles[garment.panels[0].triangles.start];
    let [a, b, c] = tri.vertices.map(|i| garment.mesh.uv[i]);
    let centre = (a + b + c) / 3.;
    let end = centre.lerp(b, 0.4);
    let drape = state.scene.state.x.clone();
    let generation = state.generation;
    let styles = load_studio_stylesheet().unwrap();
    let mut app = create_runner_app(state, &styles);
    app.set_viewport(ViewportSize::new(1200, 900));
    app.state_mut().window_size = (1200., 900.);
    app.state_mut().frame_all_2d();
    let mut frame = FrameInfo {
        delta: Duration::ZERO,
        frame_index: 0,
    };
    app.frame(frame);
    for (id, points, class) in [
        ("#mark-new-button", &[centre][..], "construction-button"),
        (
            "#mark-new-buttonhole",
            &[centre, end][..],
            "construction-buttonhole",
        ),
        ("#mark-new-drill", &[end][..], "construction-drill"),
    ] {
        let b = app.find_element_bounds_by_id(id).expect(id);
        assert!(
            dispatch_click(app.scene(), b.x + b.width / 2., b.y + b.height / 2.),
            "{id}"
        );
        frame.frame_index += 1;
        app.frame(frame);
        for &local in points {
            let board = panel_to_board_pt(&app.state().project.template, 0, local);
            let (x, y) = board_to_screen_px(app.state(), board);
            app.handle_engine_event(&pointer_move_ev(x, y));
            app.handle_engine_event(&pointer_btn_ev(true));
            app.handle_engine_event(&pointer_btn_ev(false));
            frame.frame_index += 1;
            app.frame(frame);
        }
        let b = app.find_element_bounds_by_id("#mark-apply").unwrap();
        assert!(dispatch_click(
            app.scene(),
            b.x + b.width / 2.,
            b.y + b.height / 2.
        ));
        frame.frame_index += 1;
        app.frame(frame);
        assert!(
            app.state().mark_draft.is_none(),
            "{}",
            app.state().status_message
        );
        assert!(
            render_runner_2d_paths(app.state())
                .0
                .iter()
                .any(|path| path.class == class)
        );
    }
    let state = app.state_mut();
    let trims = &state.project.template.trims;
    let [button, slot, drill] = trims.as_slice() else {
        panic!("expected three marks")
    };
    assert!(
        matches!(button.kind, TrimKind::Button { center_m, .. } if center_m.distance(centre) < 1e-6)
    );
    assert!(
        matches!(slot.kind, TrimKind::Buttonhole { start_m, end_m, .. } if start_m.distance(centre) < 1e-6 && end_m.distance(end) < 1e-6)
    );
    assert!(matches!(
        drill.kind,
        TrimKind::DrillHole {
            diameter_m: None,
            ..
        }
    ));
    let drill_id = drill.id.clone();
    let apply =
        |state: &mut _, action| apply_runner_ui_op(state, RunnerUiOp::ConstructionMark(action));
    apply(state, MarkAction::Edit(drill_id.clone()));
    apply_runner_ui_op(state, RunnerUiOp::SetNumber(NumberField::MarkSize, 2.5));
    apply(state, MarkAction::Apply);
    assert!(matches!(
        state.project.template.trims[2].kind,
        TrimKind::DrillHole {
            diameter_m: Some(0.0025),
            ..
        }
    ));
    let saved = dir.path().join("marks.usda");
    state.project.save(&saved).unwrap();
    assert_eq!(
        FittingProject::load(&saved).unwrap().template.trims,
        state.project.template.trims
    );
    apply(state, MarkAction::Edit(drill_id));
    apply(state, MarkAction::Remove);
    assert_eq!(state.project.template.trims.len(), 2);
    assert!(undo_redo_2d(state, false));
    assert_eq!(state.project.template.trims.len(), 3);
    assert_eq!(state.scene.state.x, drape);
    assert_eq!(state.generation, generation);
}
