//! Event routing and focus/resize handling.

use super::board::types::Drag2d;
use super::state::CssRunnerState;
use cssimpler::renderer::EngineEvent;

pub(super) mod buttons;
pub(super) mod cursor_wrap;
pub(super) mod keyboard;
pub(super) mod motion;
pub(super) mod number;
pub(super) mod scroll;

/// Route one engine event and coalesce pointer-driven repaints.
///
/// Raw pointer events are still applied in arrival order. Motion and wheel
/// handling only marks the runner dirty; the next displayed frame repaints the
/// latest state once. Press, release, keyboard, text and focus events stay
/// immediate.
pub fn handle_runner_event(state: &mut CssRunnerState, event: &EngineEvent) -> bool {
    match event {
        EngineEvent::PointerMoved { .. } => state.cube_pointer_present = true,
        EngineEvent::PointerLeft | EngineEvent::FocusChanged(false) | EngineEvent::Suspended => {
            state.cube_pointer_present = false;
        }
        _ => {}
    }
    state.frame_drag.feed(event);
    let handled = route_runner_event(state, event);
    if handled
        && matches!(
            event,
            EngineEvent::PointerMoved { .. } | EngineEvent::Scroll { .. }
        )
    {
        state.input_dirty = true;
        state.update_handle.request_update();
        false
    } else {
        handled
    }
}

fn route_runner_event(state: &mut CssRunnerState, event: &EngineEvent) -> bool {
    if state.dxf_export_dialog.is_some() && !matches!(event, EngineEvent::ViewportChanged(_)) {
        if matches!(event, EngineEvent::Key(key) if key.state == cssimpler::renderer::ButtonState::Pressed
            && key.logical_key == cssimpler::renderer::KeyIdentity::Named("Escape".into()))
        {
            state.dxf_export_dialog = None;
            return true;
        }
        // Let native inputs handle typing, focus and scrolling inside the modal.
        return false;
    }
    if state.sizing.is_some()
        && let EngineEvent::Key(key) = event
    {
        let dragging_number = state.number_drag.lock().unwrap().active.is_some();
        if dragging_number && number::handle_number_event(state, event) {
            return true;
        }
        if key.state == cssimpler::renderer::ButtonState::Pressed
            && key.logical_key == cssimpler::renderer::KeyIdentity::Named("Escape".into())
        {
            if state.settings_open {
                state.settings_open = false;
            } else {
                super::avatar_sizing::handle_action(
                    state,
                    super::avatar_sizing::SizingAction::Cancel,
                );
            }
            return true;
        }
        return false;
    }
    if state.file_menu_open && matches!(event, EngineEvent::Key(_)) {
        return keyboard::handle_keyboard(state, event);
    }
    if state.mesh_draft.editing_value.is_some() {
        match event {
            EngineEvent::Key(key) => {
                if key.state == cssimpler::renderer::ButtonState::Pressed
                    && key.logical_key == cssimpler::renderer::KeyIdentity::Named("Escape".into())
                {
                    state.mesh_draft.finish_value(false);
                    return true;
                }
                return false;
            }
            EngineEvent::PointerMoved { position, .. } => {
                state.last_pointer_pos = (position.x, position.y);
                return false;
            }
            EngineEvent::PointerButton { .. } | EngineEvent::Scroll { .. } => return false,
            _ => {}
        }
    }
    use std::sync::atomic::Ordering;
    let text_editing = state.numeric_input_active.load(Ordering::Relaxed);
    let pointer_pressed = matches!(
        event,
        EngineEvent::PointerButton {
            state: cssimpler::renderer::ButtonState::Pressed,
            ..
        }
    );
    let tab_pressed = matches!(event, EngineEvent::Key(k) if k.state == cssimpler::renderer::ButtonState::Pressed && k.logical_key == cssimpler::renderer::KeyIdentity::Named("Tab".into()));
    // A pointer press or Tab ends the pending Arrange edit. Queue the commit
    // behind waiting keystrokes so it applies the latest value and keeps any
    // selection change from the same event.
    if (pointer_pressed && (text_editing || state.placement_draft.is_some()))
        || (tab_pressed && text_editing)
    {
        state.actions.push(super::actions::RunnerAction::Ui(
            super::actions::RunnerUiOp::CommitPlacement,
        ));
        state.update_handle.request_update();
    }
    if number::handle_number_event(state, event)
        || super::shadow_controls::handle_event(state, event)
        || super::gizmo::handle_event(state, event)
    {
        return true;
    }
    // Tab enters the native input cycle; preserve keyboard ownership there.
    if tab_pressed {
        state.numeric_input_active.store(true, Ordering::Relaxed);
        return false;
    }
    if matches!(event, EngineEvent::Key(_)) && text_editing {
        // Enter applies a typed placement; the text field keeps focus. The
        // commit is queued behind the keystrokes it applies.
        if matches!(event, EngineEvent::Key(k) if k.state == cssimpler::renderer::ButtonState::Pressed && k.logical_key == cssimpler::renderer::KeyIdentity::Named("Enter".into()))
        {
            state.actions.push(super::actions::RunnerAction::Ui(
                super::actions::RunnerUiOp::CommitPlacement,
            ));
            state.update_handle.request_update();
        }
        return false;
    }
    match event {
        EngineEvent::FocusChanged(false) => {
            state.last_2d_click = None;
            if matches!(state.drag_2d, Some(Drag2d::Marquee { .. })) {
                state.pointer_down = false;
                state.drag_2d = None;
                return true;
            }
            false
        }
        EngineEvent::ViewportChanged(vp) => {
            let new_size = (vp.width.max(1) as f32, vp.height.max(1) as f32);
            if state.window_size != new_size {
                state.window_size = new_size;
                return true;
            }
            false
        }
        EngineEvent::Key(_) => keyboard::handle_keyboard(state, event),
        EngineEvent::PointerButton { .. } => buttons::handle_buttons(state, event),
        EngineEvent::PointerMoved { .. } => motion::handle_motion(state, event),
        EngineEvent::Scroll { .. } => scroll::handle_scroll(state, event),
        _ => false,
    }
}
