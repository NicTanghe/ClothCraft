//! Drafting state and viewport interaction for static avatar sizing.
use super::{
    actions::{RunnerAction, queue_action},
    board::geometry::viewport_3d_rect,
    state::CssRunnerState,
};
use clothcraft::{
    avatar::SurfaceMesh,
    avatar_sizing::{
        AvatarSizing, Measure,
        charts::{Category, SizeChart},
    },
    css_ui::ViewLayoutMode,
    render::{Camera, ViewRect},
    usd_scene,
};
use cssimpler::{core::Node, ui};
use glam::{DVec3, Vec2};
use std::sync::atomic::Ordering;

#[derive(Clone, Debug, PartialEq)]
pub enum SizingAction {
    Open,
    Cancel,
    Apply,
    Measurement(Measure),
    Anchor(i32),
    Pick,
    Target(String),
    Category(Category),
    Size(i32),
    UseSize,
    ClearTargets,
    SelectChart(usize),
    ImportChart,
    ExportChart,
}

pub(super) struct SizingDraft {
    source: SurfaceMesh,
    fit: AvatarSizing,
    measurement: Measure,
    anchor: usize,
    picking: bool,
    target: String,
    category: Category,
    size: usize,
    previous_layout: ViewLayoutMode,
    previous_clean_view: bool,
    previous_drawer: bool,
    previous_camera: Camera,
}

impl SizingDraft {
    fn sync_target(&mut self) {
        self.target = self
            .fit
            .targets_m
            .get(&self.measurement)
            .map_or_else(String::new, |m| format!("{:.2}", m * 100.));
    }

    fn commit_target(&mut self) -> Result<(), String> {
        if self.target.trim().is_empty() {
            self.fit.targets_m.remove(&self.measurement);
        } else {
            let cm: f64 = self
                .target
                .trim()
                .replace(',', ".")
                .parse()
                .map_err(|_| "Enter a measurement in centimetres")?;
            if !(2.0..=300.0).contains(&cm) {
                return Err("Targets must be between 2 and 300 cm".into());
            }
            self.fit.targets_m.insert(self.measurement, cm * 0.01);
        }
        Ok(())
    }

    fn source_height(&self) -> f64 {
        let (lo, hi) = self
            .source
            .vertices
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
                (lo.min(p.y), hi.max(p.y))
            });
        hi - lo
    }
}

fn sizing_view(state: &CssRunnerState, source: Option<&SurfaceMesh>) -> Result<(), String> {
    let Some(usd) = &state.usd_scene else {
        return Ok(());
    };
    let surface = source.unwrap_or_else(|| state.avatar_display_surface());
    usd_scene::update_viewport_surface(usd, surface, state.shading)?;
    usd.stage()
        .create_attribute("/World/Garment.visibility", "token")
        .map_err(|e| e.to_string())?
        .set(openusd::sdf::Value::Token(
            if source.is_some() {
                "invisible"
            } else {
                "inherited"
            }
            .into(),
        ))
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn open(state: &mut CssRunnerState) -> Result<(), String> {
    if state.sizing.is_some() {
        return Ok(());
    }
    if state.placement_draft.is_some()
        || state.draft_2d.is_some()
        || state.preview_template.is_some()
    {
        return Err("Finish the current edit before sizing the avatar".into());
    }
    let source = state.project.source_avatar()?;
    let fit = state
        .project
        .avatar_sizing
        .clone()
        .unwrap_or_else(|| AvatarSizing::for_source(&source));
    sizing_view(state, Some(&source))?;
    state.playing = false;
    state.worker_pending = false;
    state.generation = state.generation.wrapping_add(1);
    state.send_control_state(false);
    state.pointer_down = false;
    state.dragging_3d = false;
    state.drag_2d = None;
    let previous_camera = state.camera.clone();
    state.camera = usd_scene::default_scene_camera(&[], Some(&source));
    let mut draft = SizingDraft {
        source,
        fit,
        measurement: Measure::Bust,
        anchor: 0,
        picking: false,
        target: String::new(),
        category: Category::Adult,
        size: 0,
        previous_layout: std::mem::replace(&mut state.layout_mode, ViewLayoutMode::ThreeDOnly),
        previous_clean_view: std::mem::replace(&mut state.clean_view, false),
        previous_drawer: std::mem::replace(&mut state.left_drawer_open, false),
        previous_camera,
    };
    draft.sync_target();
    state.sizing = Some(draft);
    state.sync_usd_camera();
    state.status_message = "Avatar sizing".into();
    Ok(())
}

fn close(state: &mut CssRunnerState) -> Result<(), String> {
    if let Some(draft) = state.sizing.take() {
        state.layout_mode = draft.previous_layout;
        state.clean_view = draft.previous_clean_view;
        state.left_drawer_open = draft.previous_drawer;
        state.camera = draft.previous_camera;
        state.sync_usd_camera();
    }
    state.numeric_input_active.store(false, Ordering::Relaxed);
    sizing_view(state, None)
}

fn apply(state: &mut CssRunnerState) -> Result<(), String> {
    let Some(draft) = state.sizing.as_mut() else {
        return Ok(());
    };
    draft.commit_target()?;
    let mut project = state.project.clone();
    project.avatar_sizing = Some(draft.fit.clone());
    project.state = None;
    project.mesh_signature = None;
    project.prearrange = false;
    let mut scene = project.compile()?;
    let warnings =
        clothcraft::avatar_import::separate_initial_arrangement(&mut project, &mut scene);
    state.project = project;
    state.scene = scene;
    state.initial_scene = state.scene.clone();
    state.avatar_display = None;
    state.body_outline =
        super::body_outline::build(&state.scene.collider.surface, &state.project.template);
    state.history = Default::default();
    state.files.modified = true;
    state.generation = state.generation.wrapping_add(1);
    state.step_count = 0;
    state.step_ms = 0.;
    state.last_metrics = None;
    state.send_control_state(false);
    close(state)?;
    state.sync_usd_points();
    state.status_message = if warnings.is_empty() {
        "Avatar sizing applied · cloth reset".into()
    } else {
        format!("Avatar sizing applied · {}", warnings.join(" · "))
    };
    Ok(())
}

fn size_chart_file(state: &mut CssRunnerState, export: bool) -> Result<(), String> {
    let dialog = rfd::FileDialog::new().add_filter("Size chart JSON", &["json"]);
    if export {
        if let Some(path) = dialog.set_file_name("size-chart.json").save_file() {
            let bytes = serde_json::to_vec_pretty(&state.size_charts[state.size_chart])
                .map_err(|e| e.to_string())?;
            clothcraft::document::atomic_write(&path, &bytes)?;
            state.status_message = format!("Exported {}", path.display());
        }
    } else if let Some(path) = dialog.pick_file() {
        if std::fs::metadata(&path).map_err(|e| e.to_string())?.len() > 262_144 {
            return Err("Size chart exceeds 256 KiB".into());
        }
        let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
        let chart: SizeChart = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        chart.validate()?;
        if let Some(i) = state
            .size_charts
            .iter()
            .position(|old| old.name == chart.name)
        {
            state.size_charts.edit()[i] = chart;
            state.size_chart = i;
        } else {
            if state.size_charts.len() >= super::preferences::MAX_SIZE_CHARTS {
                return Err("Use an existing chart name to replace a chart".into());
            }
            state.size_chart = state.size_charts.len();
            state.size_charts.edit().push(chart);
        }
        if let Some(draft) = &mut state.sizing {
            draft.size = 0;
        }
        state.status_message = "Loaded avatar size chart".into();
    }
    Ok(())
}

pub(super) fn handle_action(state: &mut CssRunnerState, action: SizingAction) {
    if let Err(error) = apply_action(state, action) {
        state.status_message = format!("Avatar sizing · {error}");
    }
}

fn apply_action(state: &mut CssRunnerState, action: SizingAction) -> Result<(), String> {
    match action {
        SizingAction::Open => return open(state),
        SizingAction::Cancel => {
            close(state)?;
            state.status_message = "Avatar sizing closed".into();
            return Ok(());
        }
        SizingAction::Apply => return apply(state),
        SizingAction::ImportChart => return size_chart_file(state, false),
        SizingAction::ExportChart => return size_chart_file(state, true),
        SizingAction::SelectChart(index) => {
            if index < state.size_charts.len() {
                state.size_chart = index;
                if let Some(draft) = &mut state.sizing {
                    draft.size = 0;
                }
            }
            return Ok(());
        }
        _ => {}
    }
    let Some(draft) = &mut state.sizing else {
        return Ok(());
    };
    match action {
        SizingAction::Measurement(measure) => {
            draft.commit_target()?;
            draft.measurement = measure;
            draft.anchor = 0;
            draft.picking = false;
            draft.sync_target();
        }
        SizingAction::Anchor(delta) => {
            draft.anchor = (draft.anchor as i32 + delta)
                .rem_euclid(draft.measurement.sites().len() as i32)
                as usize;
        }
        SizingAction::Pick => draft.picking = !draft.picking,
        SizingAction::Target(text) => draft.target = text,
        SizingAction::Category(category) => {
            draft.category = category;
            draft.size = 0;
        }
        SizingAction::Size(delta) => {
            let count = state.size_charts[state.size_chart]
                .sizes
                .iter()
                .filter(|s| s.category == draft.category)
                .count();
            if count > 0 {
                draft.size = (draft.size as i32 + delta).rem_euclid(count as i32) as usize;
            }
        }
        SizingAction::UseSize => {
            draft.commit_target()?;
            if let Some(size) = state.size_charts[state.size_chart]
                .sizes
                .iter()
                .filter(|s| s.category == draft.category)
                .nth(draft.size)
            {
                let height = draft.source_height();
                size.apply(&mut draft.fit, height)?;
                draft.sync_target();
                state.status_message =
                    format!("Loaded {} {} targets", draft.category.label(), size.label);
            }
        }
        SizingAction::ClearTargets => {
            draft.fit.targets_m.clear();
            draft.fit.stature_m = None;
            draft.sync_target();
        }
        _ => unreachable!("workspace sizing actions handled above"),
    }
    Ok(())
}

fn viewport(state: &CssRunnerState) -> ViewRect {
    let r = viewport_3d_rect(state);
    ViewRect::from_min_size(Vec2::new(r.x, r.y), Vec2::new(r.w, r.h))
}

pub(super) fn pick_anchor(state: &mut CssRunnerState, x: f32, y: f32) -> bool {
    let rect = viewport(state);
    let Some(draft) = &mut state.sizing else {
        return false;
    };
    if !draft.picking {
        return false;
    }
    let (origin, direction) = state.camera.ray(Vec2::new(x, y), rect);
    let point = if draft.anchor == 0
        && matches!(draft.measurement, Measure::WaistToFloor | Measure::Inseam)
    {
        let floor = draft
            .source
            .vertices
            .iter()
            .map(|p| p.y)
            .fold(f64::INFINITY, f64::min);
        clothcraft::picking::ray_plane(origin, direction, DVec3::new(0., floor, 0.), DVec3::Y)
    } else {
        draft
            .source
            .triangles
            .iter()
            .filter_map(|t| {
                clothcraft::picking::ray_triangle(
                    origin,
                    direction,
                    t.map(|i| draft.source.vertices[i]),
                )
            })
            .map(|hit| hit.0)
            .min_by(f64::total_cmp)
            .map(|distance| origin + direction * distance)
    };
    if let Some(point) = point {
        draft
            .fit
            .anchors
            .insert(draft.measurement.sites()[draft.anchor].clone(), point);
        draft.picking = false;
        state.status_message = format!("Placed {}", draft.measurement.site_label(draft.anchor));
    } else {
        state.status_message = "Click the avatar surface to place the anchor".into();
    }
    state.pointer_down = false;
    true
}

pub(super) fn chart_controls(state: &CssRunnerState) -> Node {
    ui! {
        <div class="settings-entry">
            <span class="settings-label">"Avatar size chart"</span>
            <div class="settings-controls">
                {button(state, "sizing-chart-import", "Load…", SizingAction::ImportChart)}
                {button(state, "sizing-chart-export", "Export…", SizingAction::ExportChart)}
            </div>
            <div class="avatar-sizing-grid">
                {state.size_charts.iter().enumerate().map(|(index, chart)| ui! {
                    <button id={format!("sizing-chart-{index}")}
                        class={if index == state.size_chart { "cad-2d-pill active" } else { "cad-2d-pill" }}
                        aria-pressed={(index == state.size_chart).to_string()}
                        onclick_shared={queue_action(&state.actions, RunnerAction::AvatarSizing(SizingAction::SelectChart(index)))}>{chart.name.clone()}</button>
                }).collect::<Vec<_>>()}
            </div>
            <span class="settings-hint">"Choose a bundled chart or load your own."</span>
        </div>
    }
}

fn button(state: &CssRunnerState, id: &str, label: &str, action: SizingAction) -> Node {
    ui! { <button id={id} class="cad-2d-pill" onclick_shared={queue_action(&state.actions, RunnerAction::AvatarSizing(action))}>{label}</button> }
}

pub(super) fn panel(state: &CssRunnerState) -> Option<Node> {
    let draft = state.sizing.as_ref()?;
    let measure = draft.measurement;
    let sites = measure.sites();
    let placed = sites
        .iter()
        .filter(|id| draft.fit.anchors.contains_key(*id))
        .count();
    let anchor_status = if draft.fit.anchors.contains_key(&sites[draft.anchor]) {
        "placed"
    } else {
        "unset"
    };
    let length = draft.fit.length(measure).map_or_else(
        || format!("{placed}/{} anchors placed", sites.len()),
        |m| format!("Source {:.1} cm", m * 100.),
    );
    let sizes = state.size_charts[state.size_chart]
        .sizes
        .iter()
        .filter(|s| s.category == draft.category);
    let size = sizes.clone().nth(draft.size);
    let actions = state.actions.clone();
    let active = state.numeric_input_active.clone();
    Some(ui! {
        <aside id="avatar-sizing-panel" class="right-dock avatar-sizing-panel">
            <h2>"Avatar sizing"</h2>
            <div class="avatar-sizing-group">
                <h3>{state.size_charts[state.size_chart].name.clone()}</h3>
                <div class="avatar-sizing-grid">
                    {Category::ALL.into_iter().map(|category| ui! {
                        <button class={if draft.category == category { "cad-2d-pill active" } else { "cad-2d-pill" }}
                            onclick_shared={queue_action(&state.actions, RunnerAction::AvatarSizing(SizingAction::Category(category)))}>{category.label()}</button>
                    }).collect::<Vec<_>>()}
                </div>
                <div class="settings-controls">
                    {button(state, "sizing-prev-size", "‹", SizingAction::Size(-1))}
                    <span>{size.map_or("No sizes", |s| s.label.as_str())}</span>
                    {button(state, "sizing-next-size", "›", SizingAction::Size(1))}
                    {size.map(|_| button(state, "sizing-use-size", "Use size", SizingAction::UseSize))}
                </div>
                {draft.fit.stature_m.map(|height| ui! { <span class="settings-hint">{format!("Stature {:.0} cm", height * 100.)}</span> })}
            </div>
            <div class="avatar-sizing-group">
                <h3>"Measurements"</h3>
                <div class="avatar-sizing-grid">
                    {Measure::ALL.into_iter().map(|m| ui! {
                        <button class={if measure == m { "cad-2d-pill active" } else { "cad-2d-pill" }}
                            onclick_shared={queue_action(&state.actions, RunnerAction::AvatarSizing(SizingAction::Measurement(m)))}>{m.label()}</button>
                    }).collect::<Vec<_>>()}
                </div>
                <p class="settings-hint">{measure.help()}</p>
                <label for="sizing-target">"Target (cm)"</label>
                <div class="settings-controls">
                    <input type="text" id="sizing-target" class="cad-number-input" value={draft.target.clone()}
                        onmousedown_shared={move || active.store(true, Ordering::Relaxed)}
                        oninput_shared={move |input: &str| actions.push(RunnerAction::AvatarSizing(SizingAction::Target(input.to_owned())))} />
                    <span>{length}</span>
                </div>
            </div>
            <div class="avatar-sizing-group">
                <h3>"Anchors"</h3>
                <div class="settings-controls">
                    {button(state, "sizing-anchor-prev", "‹", SizingAction::Anchor(-1))}
                    <span>{format!("{} · {anchor_status}", measure.site_label(draft.anchor))}</span>
                    {button(state, "sizing-anchor-next", "›", SizingAction::Anchor(1))}
                </div>
                {button(state, "sizing-pick-anchor", if draft.picking { "Click in 3D to place" } else { "Place / Move Anchor" }, SizingAction::Pick)}
            </div>
            <div class="settings-controls">
                {button(state, "sizing-apply", "Apply", SizingAction::Apply)}
                {button(state, "sizing-clear", "Clear targets", SizingAction::ClearTargets)}
                {button(state, "sizing-cancel", "Cancel", SizingAction::Cancel)}
            </div>
        </aside>
    })
}

pub(super) fn markers(state: &CssRunnerState) -> Option<Node> {
    let draft = state.sizing.as_ref()?;
    let rect = viewport(state);
    let nodes = draft.measurement.sites().iter().enumerate().filter_map(|(i, id)| {
        let p = draft.fit.anchors.get(id)?;
        let screen = state.camera.project(p.as_vec3(), rect)?;
        let point = screen - rect.min;
        if point.x < 0. || point.y < 0. || point.x > rect.width() || point.y > rect.height() {
            return None;
        }
        Some(ui! {
            <span class={if i == draft.anchor { "avatar-anchor selected" } else { "avatar-anchor" }}
                style={format!("left: {:.1}px; top: {:.1}px;", point.x - 4., point.y - 4.)} />
        })
    }).collect::<Vec<_>>();
    Some(ui! { <div class="avatar-anchor-overlay">{nodes}</div> })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        atelier::{DocumentFiles, worker},
        fitting::FittingProject,
        garment::presets::GarmentKind,
    };
    use cssimpler::renderer::FrameInfo;
    use std::{path::PathBuf, time::Duration};

    #[test]
    fn sizing_mode_places_an_anchor_and_installs_a_new_collider() {
        let _guard = worker::WORKER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let project = FittingProject::basic(
            GarmentKind::Tshirt,
            0,
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/makehuman/mannequin.obj"),
        );
        let scene = project.compile().unwrap();
        let base = scene.collider.surface.clone();
        let (tx, latest) = worker::start_cpu().unwrap();
        let state = CssRunnerState::new(
            project,
            scene,
            DocumentFiles {
                output: "output".into(),
                source: None,
                modified: false,
            },
            tx,
            latest,
        );
        let style = clothcraft::css_ui::load_studio_stylesheet().unwrap();
        let mut app = super::super::app::create_runner_app(state, &style);
        app.set_viewport(cssimpler::renderer::ViewportSize::new(1600, 980));
        apply_action(app.state_mut(), SizingAction::Open).unwrap();
        app.state_mut().camera.look_from(glam::Vec3::Z);
        app.state_mut().sync_usd_camera();
        app.frame(FrameInfo {
            delta: Duration::ZERO,
            frame_index: 0,
        });
        assert!(
            app.find_element_bounds_by_id("#avatar-sizing-panel")
                .is_some()
        );
        assert_eq!(app.state().layout_mode, ViewLayoutMode::ThreeDOnly);
        let state = app.state_mut();
        let source = &state.sizing.as_ref().unwrap().fit;
        let old = source.anchors["front_length_2"];

        apply_action(state, SizingAction::Measurement(Measure::FrontLength)).unwrap();
        apply_action(state, SizingAction::Anchor(1)).unwrap();
        apply_action(state, SizingAction::Pick).unwrap();
        let p = state
            .camera
            .project((old + 0.015 * DVec3::Y).as_vec3(), viewport(state))
            .unwrap();
        assert!(pick_anchor(state, p.x, p.y));
        assert!(state.sizing.as_ref().unwrap().fit.anchors["front_length_2"].distance(old) > 0.005);
        apply_action(state, SizingAction::Measurement(Measure::Waist)).unwrap();
        apply_action(state, SizingAction::Target("73".into())).unwrap();
        apply_action(state, SizingAction::Apply).unwrap();
        assert!(state.sizing.is_none());
        assert!(state.files.modified);
        assert!(state.project.avatar_sizing.is_some());
        assert_ne!(state.scene.collider.surface.vertices, base.vertices);
        assert_eq!(state.scene.state.time, 0.);
    }
}
