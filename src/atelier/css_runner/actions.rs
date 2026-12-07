//! Queued UI actions, operation dispatch and frame updates.

use super::super::viewport_wireframe;
use super::board::interaction::set_active_2d_tool;
use super::board::selection::{has_single_dart_point, has_single_slide_point};
use super::board::types::ToolDraft2d;
use super::editing::{
    confirm_pending_sew, round_selected_corner, toggle_selected_curve, undo_redo_2d,
};
use super::imports::ImportKind;
use super::mesh_preparation;
use super::state::{
    CssRunnerState, DEFAULT_2D_ZOOM_SPEED, MAX_2D_ZOOM_SPEED, MIN_2D_ZOOM_SPEED, ObjectCategory,
};
use clothcraft::authoring::CornerRule;
use clothcraft::css_ui::ViewLayoutMode;
use clothcraft::fitting::FittingScene;
use clothcraft::garment::presets::{GarmentKind, basic as basic_garment};
use clothcraft::gpu_avbd::ContactMethod;
use cssimpler::ActionQueue;
use cssimpler::app::Invalidation;
use cssimpler::renderer::FrameInfo;
use std::fs;
use std::sync::Arc;

/// One typed command from native UI callbacks to the runner update.
///
/// The runner delivers these FIFO through [`cssimpler::ActionQueue`], so repeated
/// clicks, payloads and their order are preserved instead of being coalesced into
/// a bitmask.
#[derive(Clone, Debug, PartialEq)]
pub enum RunnerAction {
    PlayPause,
    Step,
    Reset,
    AvatarSizing(super::avatar_sizing::SizingAction),
    ToggleCoarseSewing,
    ResetJoined,
    Open,
    Save,
    SaveAs,
    ImportDxf,
    ImportSvg,
    ImportAvatar,
    ExportSvg,
    ExportDxf,
    ExportObj,
    CleanView,
    PaletteToggle,
    ThemeToggle,
    ViewSplit,
    View3d,
    View2d,
    DrawerToggle,
    TabPattern,
    TabSewing,
    TabForm,
    TabMaterial,
    TabEnv,
    CamReset,
    ToggleBodyOutline,
    PieceNext,
    AddViewportPiece,
    ToolSelect,
    ToolSew,
    ToolMeasure,
    ToolCorner,
    ToolGizmo,
    ToolGrab,
    ToolSew3d,
    ToolPin,
    ToolMeasure3d,
    ToolAvatarDiag,
    ToolEdit2d,
    ToolRect2d,
    ToolPen2d,
    ToolFree2d,
    ToolSew2d,
    ToolSplit2d,
    ToolInternal2d,
    ToolMeasure2d,
    ToolTrim2d,
    ToolCorner2d,
    PinModeToggle,
    CornerModeToggle,
    AccordionToggle,
    SolverMenu,
    SolverGpu,
    SolverCpu,
    SolverAl,
    Zoom2dIn,
    Zoom2dOut,
    Zoom2dFit,
    NextPiece2d,
    ToolCornerSelect2d,
    Accordion(usize),
    Piece(usize),
    /// A command carrying data, such as a numeric edit or preset choice.
    Ui(RunnerUiOp),
}

#[derive(Clone, Debug, PartialEq)]
pub enum RunnerUiOp {
    SetNumber(super::ui::number::NumberField, f64),
    /// End the pending Arrange edit; queued after the values it should include.
    CommitPlacement,
    /// Discard the pending Arrange edit; queued after the values it discards.
    CancelPlacement,
    MeshLevel(u8),
    MeshToggle(usize),
    MeshChoosePath(String),
    MeshReload,
    MeshEditValue(usize),
    MeshValueText(String),
    MeshFinishValue(bool),
    MeshToggleOpen,
    PrepareMesh(bool),

    CycleMeasurementBits,
    ToggleFileMenu,
    CloseFileMenu,
    ToggleSettings,
    CloseSettings,
    ToggleBodySettings,
    ToggleBodyFill,
    ToggleBodyBorder,
    ToggleBodyDetails,
    Adjust2dZoomSpeed(f64),
    Reset2dZoomSpeed,
    SetCornerMode(bool),
    ToggleMirrorDartBases,
    ToggleSlideOnEdge,
    ToggleMirrorPiece,
    SetCornerRule(CornerRule),
    SetShadingMode(clothcraft::usd_scene::ShadingMode),
    ToggleShading,
    ToggleWireframe,
    CycleWireframeColour,
    AdjustWireframeWidth(f32),
    ResetWireframeStyle,
    AdjustCornerRadiusMm(f64),
    AdjustCornerTension(f64),
    ApplyCornerRoundSelected,
    ToggleSelectedCurve(bool),
    Undo2d,
    Redo2d,
    SelectPiece(usize),
    LoadPreset(GarmentKind),
    StatusNote(String),
    ImportChoose,
    ImportRefresh,
    ImportToggleOutline(usize),
    ImportToggleMesh(usize),
    ImportSetFabric(String),
    ImportToggleAck,
    ImportApply,
    ImportCancel,
    DxfExport(super::dxf_export::DxfExportAction),
    ConstructionMark(super::construction_marks::MarkAction),
    ConfirmSew {
        ease: bool,
    },
    CancelSew,
}

pub fn update_runner(state: &mut CssRunnerState, frame: FrameInfo) -> Invalidation {
    // Consume one coalesced pointer batch per displayed frame. The event handler
    // feeds FrameAlignedDrag and defers pointer-driven invalidation to this update.
    let drag_update = state.frame_drag.begin_frame(frame.frame_index);
    let input_changed = std::mem::take(&mut state.input_dirty);
    if drag_update.as_ref().is_some_and(|update| update.overflowed) {
        state.frame_drag.reset();
    }
    let number_changed = super::input::number::tick_number_drag(state);
    // 1. Poll simulation worker result
    let done = state
        .worker_latest
        .lock()
        .ok()
        .and_then(|mut guard| guard.take());
    let mut had_result = false;
    if let Some(done) = done
        && done.generation == state.generation
    {
        state.worker_pending = false;
        had_result = true;
        let mut mesh_changed = false;
        let mut sewing_notice = None;
        if let Some(update) = done.sewing {
            mesh_changed = !Arc::ptr_eq(&state.scene.garment, &update.garment);
            state.scene.garment = update.garment;
            state.scene.sewing = Some(update.session);
            sewing_notice = update.notice;
            if let Some(pose) = update.state_on_error {
                state.scene.state = pose;
            }
        }
        match done.result {
            Ok((new_state, metrics)) => {
                state.scene.state = new_state;
                state.files.modified = true;
                state.step_count += 1;
                state.step_ms = metrics.step_ms;
                let residual = metrics.barrier_al.as_ref().map_or_else(
                    || {
                        metrics
                            .residual_rms_n
                            .map_or("N/A".into(), |r| format!("{r:.1e} N RMS"))
                    },
                    |al| {
                        format!(
                            "{:.1e} N max, gap {:.1e} m",
                            al.original_force_max_n, al.primal_m
                        )
                    },
                );
                state.status_message = if state.scene.is_coarse_sewing() {
                    format!(
                        "Coarse sewing · maximum seam gap {:.2} mm",
                        metrics.max_seam_gap_m * 1000.
                    )
                } else {
                    format!(
                        "Step {}: min dist {:.3} mm, residual {}, {:.1} ms",
                        state.step_count,
                        metrics.minimum_distance_m * 1000.,
                        residual,
                        metrics.step_ms
                    )
                };
                state.last_metrics = if mesh_changed { None } else { Some(metrics) };
                if let Some(notice) = sewing_notice {
                    state.status_message = notice;
                }
                if mesh_changed {
                    state.sync_simulation_mesh();
                } else {
                    state.sync_usd_simulation_pose();
                }
            }
            Err(e) => {
                state.playing = false;
                if mesh_changed {
                    state.files.modified = true;
                    state.sync_simulation_mesh();
                }
                state.status_message = format!("Worker error: {e}");
                state.send_control_state(false);
            }
        }
    }

    state.cadence.update(
        std::time::Instant::now(),
        state.scene.state.time,
        state.generation,
        state.playing,
    );

    if let Some(perf) = state.perf.as_mut() {
        let dt = state.settings.dt;
        if let Some(report) = perf.tick(state.scene.state.time, frame.frame_index, dt, true) {
            let _ = fs::create_dir_all(&state.files.output);
            let perf_path = state.files.output.join("ui-perf.json");
            let _ = fs::write(
                &perf_path,
                serde_json::to_string_pretty(&report).unwrap_or_default(),
            );
            state.should_exit = true;
        } else if perf.expired() {
            state.should_exit = true;
        }
    }

    // 2. Process queued typed actions in click order.
    let previous_piece = state.selected_piece_index;
    let mut batch = std::mem::take(&mut state.action_batch);
    state.actions.drain_into(&mut batch);
    let had_actions = !batch.is_empty();
    let has_accordion_action = batch
        .iter()
        .any(|action| matches!(action, RunnerAction::Accordion(_)));
    if had_actions {
        super::gizmo::cancel(state);
    }
    for action in batch.drain(..) {
        apply_runner_action(state, action, has_accordion_action);
    }
    state.action_batch = batch;
    if state.selected_piece_index != previous_piece {
        state.clear_2d_subselection();
        state.piece_selected_explicitly = true;
    }
    let placement_committed = super::placement::commit_finished_placement_draft(state);
    let avatar_preview_changed = super::avatar_sizing::refresh_preview(state);

    let selected_mesh_panel = state
        .project
        .template
        .panels
        .get(state.selected_piece_index);
    if state.mesh_draft.panel_id.as_deref() != selected_mesh_panel.map(|p| p.id.as_str()) {
        state.mesh_draft = mesh_preparation::MeshDraft::from_panel(selected_mesh_panel);
    }

    let shadow_changed = super::shadow_controls::tick(state);
    state.sync_view_cube_hover();
    super::gizmo::sync(state);
    let preferences_status_changed = state.flush_preferences(false);

    if number_changed
        || avatar_preview_changed
        || placement_committed
        || shadow_changed
        || input_changed
        || had_actions
        || preferences_status_changed
        || (had_result && !state.playing)
    {
        Invalidation::Structure
    } else if had_result {
        Invalidation::Paint
    } else {
        Invalidation::Clean
    }
}

pub(super) fn apply_runner_action(
    state: &mut CssRunnerState,
    action: RunnerAction,
    has_accordion_action: bool,
) {
    if action != RunnerAction::Ui(RunnerUiOp::ToggleFileMenu) {
        state.file_menu_open = false;
    }
    if let RunnerAction::AvatarSizing(action) = action {
        super::avatar_sizing::handle_action(state, action);
        return;
    }
    if state.sizing.is_some()
        && !matches!(
            action,
            RunnerAction::Ui(
                RunnerUiOp::ToggleSettings
                    | RunnerUiOp::CloseSettings
                    | RunnerUiOp::SetNumber(super::ui::number::NumberField::AvatarTarget(_), _)
            ) | RunnerAction::ThemeToggle
        )
    {
        return;
    }
    match action {
        RunnerAction::PlayPause => {
            state.playing = !state.playing;
            state.send_control_state(false);
        }
        RunnerAction::Step => state.send_control_state(true),
        RunnerAction::Reset => state.reset_simulation(),
        RunnerAction::AvatarSizing(_) => unreachable!("sizing actions handled above"),
        RunnerAction::ToggleCoarseSewing => state.toggle_coarse_sewing(),
        RunnerAction::ResetJoined => state.reset_joined(),
        RunnerAction::Open => state.open_project(),
        RunnerAction::Save => state.save_project(),
        RunnerAction::SaveAs => state.save_project_as(),
        RunnerAction::ImportDxf => state.open_import_dialog(ImportKind::Dxf),
        RunnerAction::ImportSvg => state.open_import_dialog(ImportKind::Svg),
        RunnerAction::ImportAvatar => state.open_import_dialog(ImportKind::Avatar),
        RunnerAction::ExportSvg => state.export_pattern_svg(),
        RunnerAction::ExportDxf => super::dxf_export::open(state),
        RunnerAction::ExportObj => state.export_obj(),
        RunnerAction::CleanView => state.clean_view = !state.clean_view,
        RunnerAction::PaletteToggle => {
            state.command_palette_open = !state.command_palette_open;
            state.settings_open = false;
        }
        RunnerAction::ThemeToggle => {
            state.theme = state.theme.toggled();
            state.sync_usd_backdrop();
        }
        RunnerAction::ViewSplit => state.layout_mode = ViewLayoutMode::Split,
        RunnerAction::View3d => state.layout_mode = ViewLayoutMode::ThreeDOnly,
        RunnerAction::View2d => state.layout_mode = ViewLayoutMode::TwoDOnly,
        RunnerAction::DrawerToggle => state.left_drawer_open = !state.left_drawer_open,
        RunnerAction::TabPattern => state.active_category = ObjectCategory::Pattern2D,
        RunnerAction::TabSewing => state.active_category = ObjectCategory::Sewing,
        RunnerAction::TabForm => state.active_category = ObjectCategory::Form3D,
        RunnerAction::TabMaterial => state.active_category = ObjectCategory::Material,
        RunnerAction::TabEnv => state.active_category = ObjectCategory::Environment,
        RunnerAction::CamReset => {
            state.camera = clothcraft::usd_scene::default_scene_camera(
                &state.scene.state.x,
                Some(state.avatar_display_surface()),
            );
            state.sync_usd_camera();
            state.status_message = "Reset 3D camera".to_string();
        }
        RunnerAction::ToggleBodyOutline => {
            state.show_body_outline = !state.show_body_outline;
            state.status_message = format!(
                "Body reference: {}",
                if state.show_body_outline { "ON" } else { "OFF" }
            );
        }
        RunnerAction::PieceNext => {
            let count = state.project.template.panels.len().max(1);
            state.selected_piece_index = (state.selected_piece_index + 1) % count;
        }
        RunnerAction::AddViewportPiece => super::gizmo::spawn_rectangle(state),
        RunnerAction::ToolGizmo => {
            let was_enabled = state.gizmo.enabled && state.active_3d_tool == "Gizmo";
            state.gizmo.enabled = !was_enabled;
            state.active_3d_tool = "Gizmo".to_string();
            state.status_message = if state.gizmo.enabled {
                "Click cloth to select · drag an axis · toggle Move/Rotate in the viewport".into()
            } else {
                "Placement handles hidden".into()
            };
        }
        RunnerAction::ToolSelect => {
            state.gizmo.enabled = false;
            state.active_3d_tool = "Gizmo".to_string();
            state.status_message = "Drag the 3D viewport to orbit".into();
        }
        RunnerAction::ToolGrab => {
            state.active_3d_tool = "Grab".to_string();
            state.status_message = "3D Tool: Grab".to_string();
        }
        RunnerAction::ToolSew3d => {
            state.active_3d_tool = "3D Sew".to_string();
            state.active_category = ObjectCategory::Sewing;
            state.status_message = "3D Tool: 3D Sew (inspect seams in Object Browser)".to_string();
        }
        RunnerAction::ToolPin => {
            state.active_3d_tool = "Pin".to_string();
            state.accordion_open[3] = true;
            state.open_accordion_idx = 3;
            state.status_message = "3D Tool: Pin".to_string();
        }
        RunnerAction::ToolMeasure3d => {
            state.active_3d_tool = "Measure".to_string();
            state.status_message = "3D Tool: 3D Measure".to_string();
        }
        RunnerAction::ToolAvatarDiag => {
            state.active_3d_tool = "Avatar Diagnostics".to_string();
            state.active_category = ObjectCategory::Environment;
            state.accordion_open[5] = true;
            state.open_accordion_idx = 5;
            state.status_message = "3D Tool: Avatar Diagnostics".to_string();
        }
        RunnerAction::ToolEdit2d => set_active_2d_tool(state, "Edit"),
        RunnerAction::ToolRect2d => set_active_2d_tool(state, "Rect"),
        RunnerAction::ToolPen2d => set_active_2d_tool(state, "Pen"),
        RunnerAction::ToolFree2d => set_active_2d_tool(state, "Freehand"),
        RunnerAction::ToolSew | RunnerAction::ToolSew2d => set_active_2d_tool(state, "Sew"),
        RunnerAction::ToolSplit2d => set_active_2d_tool(state, "Split"),
        RunnerAction::ToolInternal2d => set_active_2d_tool(state, "Internal Line"),
        RunnerAction::ToolMeasure | RunnerAction::ToolMeasure2d => {
            set_active_2d_tool(state, "Measure")
        }
        RunnerAction::ToolTrim2d => set_active_2d_tool(state, "Trim"),
        RunnerAction::ToolCornerSelect2d => set_active_2d_tool(state, "Corner Select"),
        RunnerAction::ToolCorner | RunnerAction::ToolCorner2d => {
            set_active_2d_tool(state, "Corner")
        }
        RunnerAction::PinModeToggle => state.pin_mode_contour = !state.pin_mode_contour,
        RunnerAction::CornerModeToggle => {
            state.corner_mode_radius = !state.corner_mode_radius;
            state.corner_preview_active = true;
        }
        RunnerAction::Accordion(index) => {
            if let Some(open) = state.accordion_open.get_mut(index) {
                *open = !*open;
                state.open_accordion_idx = index;
            }
        }
        RunnerAction::AccordionToggle => {
            // A direct accordion selection in the same batch owns the result,
            // matching the previous bitmask batch semantics.
            if !has_accordion_action {
                state.open_accordion_idx = (state.open_accordion_idx + 1) % 6;
                state.accordion_open[state.open_accordion_idx] =
                    !state.accordion_open[state.open_accordion_idx];
            }
        }
        RunnerAction::Piece(index) => {
            if state.project.template.panels.len() > index {
                state.selected_piece_index = index;
            }
        }
        RunnerAction::SolverMenu => {
            state.solver_menu_open = !state.solver_menu_open;
            state.settings_open = false;
        }
        RunnerAction::SolverGpu => state.select_solver(true),
        RunnerAction::SolverAl => state.select_solver_method(true, ContactMethod::BarrierAl),
        RunnerAction::SolverCpu => state.select_solver(false),
        RunnerAction::Zoom2dIn => {
            state.board_2d_zoom = (state.board_2d_zoom * 1.25).clamp(0.25, 10.0);
        }
        RunnerAction::Zoom2dOut => {
            state.board_2d_zoom = (state.board_2d_zoom / 1.25).clamp(0.25, 10.0);
        }
        RunnerAction::Zoom2dFit => state.frame_all_2d(),
        RunnerAction::NextPiece2d => {
            let count = state.project.template.panels.len().max(1);
            state.selected_piece_index = (state.selected_piece_index + 1) % count;
            if let Some(p) = state
                .project
                .template
                .panels
                .get(state.selected_piece_index)
            {
                state.status_message = format!("Selected piece: {} ({})", p.name, p.id);
            }
        }
        RunnerAction::Ui(op) => apply_runner_ui_op(state, op),
    }
}

pub(super) fn queue_action(
    actions: &ActionQueue<RunnerAction>,
    action: RunnerAction,
) -> impl Fn() + Send + Sync + 'static {
    let actions = actions.clone();
    move || actions.push(action.clone())
}

pub(super) fn queue_ui_op(
    actions: &ActionQueue<RunnerAction>,
    op: RunnerUiOp,
) -> impl Fn() + Send + Sync + 'static {
    queue_action(actions, RunnerAction::Ui(op))
}

pub(super) fn apply_runner_ui_op(state: &mut CssRunnerState, op: RunnerUiOp) {
    match op {
        RunnerUiOp::SetNumber(field, value) => {
            if !value.is_finite() {
                return;
            }
            use super::ui::number::NumberField;
            match field {
                NumberField::ZoomSpeed => {
                    state.board_2d_zoom_speed = value.clamp(MIN_2D_ZOOM_SPEED, MAX_2D_ZOOM_SPEED)
                }
                NumberField::CornerRadius => {
                    state.corner_radius_mm = value.clamp(1.0, 250.0);
                    state.corner_preview_active = true;
                }
                NumberField::CornerTension => {
                    state.corner_tension = value.clamp(0.05, 1.5);
                    state.corner_mode_radius = false;
                    state.corner_preview_active = true;
                }
                NumberField::Placement { ref panel, axis } => {
                    let (min, max, _, _) = field.spec();
                    super::placement::set_placement_draft(
                        state,
                        panel,
                        axis,
                        value.clamp(min, max),
                    );
                }
                NumberField::AvatarTarget(measure) => {
                    let text = super::ui::number::format_number(value);
                    super::avatar_sizing::handle_action(
                        state,
                        super::avatar_sizing::SizingAction::Target(measure, text),
                    );
                }
                NumberField::ImportTolerance => state.import_tolerance_mm = value.clamp(0.01, 5.0),
                NumberField::ImportMesh => state.import_mesh_mm = value.clamp(3.0, 500.0),
                NumberField::ImportScale => {
                    state.import_scale_mm_per_unit = value.clamp(0.0, 1000.0)
                }
                NumberField::MarkSize => {
                    if let Some(draft) = &mut state.mark_draft {
                        draft.size_mm = value.clamp(0., 1000.);
                    }
                }
            }
        }
        RunnerUiOp::CommitPlacement => {
            super::placement::commit_placement_draft(state);
        }
        RunnerUiOp::CancelPlacement => {
            super::placement::cancel_placement_draft(state);
        }
        RunnerUiOp::MeshToggleOpen => {
            state.mesh_draft.open = !state.mesh_draft.open;
        }
        RunnerUiOp::MeshEditValue(field) => {
            if let Some(value) = state.mesh_draft.fields.get(field) {
                state.mesh_draft.editing_value = Some((field, value.clone()));
            }
        }
        RunnerUiOp::MeshValueText(value) => {
            if let Some((_, draft)) = &mut state.mesh_draft.editing_value {
                *draft = value;
            }
        }
        RunnerUiOp::MeshFinishValue(commit) => {
            state.mesh_draft.finish_value(commit);
        }
        RunnerUiOp::MeshToggle(i) => {
            if let Some(option) = state.mesh_draft.options.get_mut(i) {
                *option = !*option;
            }
        }
        RunnerUiOp::MeshChoosePath(path) => {
            state.mesh_draft.choose_path(
                state
                    .project
                    .template
                    .panels
                    .get(state.selected_piece_index),
                path,
            );
        }
        RunnerUiOp::MeshReload => {
            state.mesh_draft = mesh_preparation::MeshDraft::from_panel(
                state
                    .project
                    .template
                    .panels
                    .get(state.selected_piece_index),
            );
        }
        RunnerUiOp::MeshLevel(level) => {
            state.mesh_draft.level = level.min(16);
        }
        RunnerUiOp::PrepareMesh(physics) => {
            if let Err(error) = mesh_preparation::apply(state, physics) {
                state.status_message = format!("Mesh preparation rejected: {error}");
            }
        }

        RunnerUiOp::CycleMeasurementBits => {
            let bits = match state.project.template.measurement_precision() {
                8 => 10,
                10 => 16,
                _ => 8,
            };
            super::editing::commit_authoring_command(
                state,
                clothcraft::authoring::Command::SetMeasurementBits(bits),
                format!("Measurement precision: {bits} bits"),
            );
        }
        RunnerUiOp::ToggleFileMenu => {
            state.file_menu_open = !state.file_menu_open;
            state.command_palette_open = false;
            state.solver_menu_open = false;
        }
        RunnerUiOp::CloseFileMenu => state.file_menu_open = false,
        RunnerUiOp::ToggleSettings => {
            state.settings_open = !state.settings_open;
            if state.settings_open {
                state.last_2d_click = None;
                state.command_palette_open = false;
                state.solver_menu_open = false;
            }
        }
        RunnerUiOp::CloseSettings => state.settings_open = false,
        RunnerUiOp::ToggleBodySettings => state.body_settings_open = !state.body_settings_open,
        RunnerUiOp::ToggleBodyFill => state.show_body_fill = !state.show_body_fill,
        RunnerUiOp::ToggleBodyBorder => state.show_body_border = !state.show_body_border,
        RunnerUiOp::ToggleBodyDetails => state.show_body_details = !state.show_body_details,
        RunnerUiOp::Adjust2dZoomSpeed(delta) => {
            if delta.is_finite() {
                state.board_2d_zoom_speed =
                    (state.board_2d_zoom_speed + delta).clamp(MIN_2D_ZOOM_SPEED, MAX_2D_ZOOM_SPEED);
            }
        }
        RunnerUiOp::Reset2dZoomSpeed => state.board_2d_zoom_speed = DEFAULT_2D_ZOOM_SPEED,
        RunnerUiOp::SetCornerMode(radius) => {
            state.corner_mode_radius = radius;
            state.corner_preview_active = true;
            state.status_message = if radius {
                "Corner mode: Radius (circular fillet)".into()
            } else {
                format!("Corner mode: Shape (tension {:.2})", state.corner_tension)
            };
        }
        RunnerUiOp::SetCornerRule(rule) => {
            state.corner_rule = rule;
            state.corner_preview_active = true;
            state.status_message = format!("Continuity rule: {:?}", rule);
        }
        RunnerUiOp::ToggleMirrorDartBases => {
            if has_single_dart_point(state) {
                state.mirror_dart_bases = !state.mirror_dart_bases;
            }
        }
        RunnerUiOp::ToggleSlideOnEdge => {
            if has_single_slide_point(state) {
                state.slide_on_edge = !state.slide_on_edge;
            }
        }
        RunnerUiOp::ToggleMirrorPiece => {
            if let Some(panel) = state
                .project
                .template
                .panels
                .get(state.selected_piece_index)
                && panel.polygon.is_some()
                && !state.mirrored_pieces.remove(&panel.id)
            {
                state.mirrored_pieces.insert(panel.id.clone());
            }
        }
        RunnerUiOp::SetShadingMode(mode) => {
            if state.shading != mode {
                state.shading = mode;
                state.sync_usd_shading();
                state.status_message = format!("Viewport shading: {}", mode.label());
            }
        }
        RunnerUiOp::ToggleShading => {
            state.shading = match state.shading {
                clothcraft::usd_scene::ShadingMode::Smooth => {
                    clothcraft::usd_scene::ShadingMode::Flat
                }
                clothcraft::usd_scene::ShadingMode::Flat => {
                    clothcraft::usd_scene::ShadingMode::Smooth
                }
            };
            state.sync_usd_shading();
            state.status_message = format!("Viewport shading: {}", state.shading.label());
        }
        RunnerUiOp::ToggleWireframe => {
            state.wireframe = !state.wireframe;
            state.sync_usd_wireframe();
            state.status_message = format!(
                "Cloth wireframe: {}",
                if state.wireframe { "on" } else { "off" }
            );
        }
        RunnerUiOp::CycleWireframeColour => {
            state.wireframe_colour =
                (state.wireframe_colour + 1) % viewport_wireframe::COLOURS.len();
            state.sync_usd_wireframe();
            let (name, _) = viewport_wireframe::COLOURS[state.wireframe_colour];
            state.status_message = format!("Wireframe colour: {name}");
        }
        RunnerUiOp::AdjustWireframeWidth(delta) => {
            if delta.is_finite() {
                state.wireframe_width_px = (state.wireframe_width_px + delta).clamp(
                    viewport_wireframe::MIN_WIDTH_PX,
                    viewport_wireframe::MAX_WIDTH_PX,
                );
                state.sync_usd_wireframe();
                state.status_message =
                    format!("Wireframe width: {:.0} px", state.wireframe_width_px);
            }
        }
        RunnerUiOp::ResetWireframeStyle => {
            state.wireframe_colour = viewport_wireframe::DEFAULT_COLOUR;
            state.wireframe_width_px = viewport_wireframe::DEFAULT_WIDTH_PX;
            state.sync_usd_wireframe();
            state.status_message = "Wireframe style reset".into();
        }
        RunnerUiOp::AdjustCornerRadiusMm(delta) => {
            state.corner_radius_mm = (state.corner_radius_mm + delta).clamp(1.0, 250.0);
            state.corner_preview_active = true;
            state.status_message = format!("Corner radius: {:.1} mm", state.corner_radius_mm);
        }
        RunnerUiOp::AdjustCornerTension(delta) => {
            state.corner_tension = (state.corner_tension + delta).clamp(0.05, 1.5);
            state.corner_mode_radius = false;
            state.corner_preview_active = true;
            state.status_message = format!("Corner tension: {:.2}", state.corner_tension);
        }
        RunnerUiOp::ApplyCornerRoundSelected => {
            round_selected_corner(state);
        }
        RunnerUiOp::ToggleSelectedCurve(curved) => {
            toggle_selected_curve(state, curved);
        }
        RunnerUiOp::Undo2d => {
            undo_redo_2d(state, false);
        }
        RunnerUiOp::Redo2d => {
            undo_redo_2d(state, true);
        }
        RunnerUiOp::SelectPiece(idx) => {
            if let Some(p) = state.project.template.panels.get(idx) {
                let msg = format!("Selected piece: {} ({})", p.name, p.id);
                state.selected_piece_index = idx;
                state.clear_2d_subselection();
                state.piece_selected_explicitly = true;
                state.status_message = msg;
            }
        }
        RunnerUiOp::ImportChoose => {
            if let Some(kind) = state.import_dialog.as_ref().map(|dialog| dialog.kind) {
                state.open_import_dialog(kind);
            }
        }
        RunnerUiOp::ImportRefresh => state.refresh_import(),
        RunnerUiOp::ImportToggleOutline(index) => state.toggle_import_outline(index),
        RunnerUiOp::ImportToggleMesh(index) => state.toggle_import_mesh(index),
        RunnerUiOp::ImportSetFabric(fabric) => state.set_import_fabric(fabric),
        RunnerUiOp::ImportToggleAck => state.toggle_import_acknowledged(),
        RunnerUiOp::ImportApply => state.apply_import(),
        RunnerUiOp::ImportCancel => state.close_import_dialog(),
        RunnerUiOp::DxfExport(action) => super::dxf_export::handle(state, action),
        RunnerUiOp::ConstructionMark(action) => super::construction_marks::handle(state, action),
        RunnerUiOp::LoadPreset(kind) => {
            let subdivisions = state
                .project
                .template
                .panels
                .first()
                .and_then(|p| p.polygon.as_ref())
                .map_or(1, |poly| poly.subdivisions);
            let next_template = basic_garment(kind, subdivisions);
            match next_template.compile() {
                Ok(compiled) => {
                    let old = state.project.template.clone();
                    state.history.record(old);
                    state.preview_template = None;
                    state.drag_2d = None;
                    state.draft_2d = None;
                    state.hovered_2d = None;
                    state.selected_piece_index = 0;
                    state.clear_2d_subselection();

                    let next_garment = Arc::new(compiled);
                    let next_state = next_garment.initial_state.clone();
                    state.project.template = next_template;
                    state.files.modified = true;
                    state.mirrored_pieces.clear();
                    state.frame_all_2d();
                    state.project.state = None;
                    state.project.mesh_signature = None;
                    state.project.coarse_sewing = None;
                    state.generation = state.generation.wrapping_add(1);
                    state.worker_pending = false;
                    state.playing = false;
                    state.step_count = 0;
                    state.scene = FittingScene {
                        garment: Arc::clone(&next_garment),
                        collider: Arc::clone(&state.scene.collider),
                        state: next_state.clone(),
                        quasistatic: state.scene.quasistatic,
                        next_dt: state.scene.next_dt,
                        sewing: None,
                    };
                    state.initial_scene = FittingScene {
                        garment: next_garment,
                        collider: Arc::clone(&state.scene.collider),
                        state: next_state,
                        quasistatic: state.scene.quasistatic,
                        next_dt: state.scene.next_dt,
                        sewing: None,
                    };
                    state.camera = clothcraft::usd_scene::default_scene_camera(
                        &state.scene.state.x,
                        Some(&state.scene.collider.surface),
                    );
                    if let Some(ref usd) = state.usd_scene {
                        let _ = clothcraft::usd_scene::update_panel_viewport_mesh(
                            usd,
                            &state.scene.garment,
                            &state.scene.state,
                            state.shading,
                        );
                    }
                    state.sync_usd_camera();
                    state.sync_usd_wireframe();
                    state.send_control_state(false);
                    state.status_message = format!("Loaded {} preset", kind.name());
                }
                Err(err) => {
                    state.status_message = format!("Preset compile error: {err}");
                }
            }
        }
        RunnerUiOp::StatusNote(msg) => {
            state.status_message = msg;
        }
        RunnerUiOp::ConfirmSew { ease } => {
            confirm_pending_sew(state, ease);
        }
        RunnerUiOp::CancelSew => {
            if matches!(state.draft_2d, Some(ToolDraft2d::SewConfirm { .. })) {
                state.draft_2d = None;
                state.status_message = "Sewing cancelled; no seam was added".into();
            }
        }
    }
}
