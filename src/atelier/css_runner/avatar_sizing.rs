//! Drafting state and viewport interaction for static avatar sizing.
use super::{
    actions::{RunnerAction, queue_action},
    board::geometry::viewport_3d_rect,
    state::CssRunnerState,
    ui::number::{NumberField, format_number, number_field},
};
use clothcraft::{
    avatar::SurfaceMesh,
    avatar_sizing::{
        AvatarSizing, Measure, SizedAvatar,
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
    Target(Measure, String),
    Category(Category),
    Size(i32),
    UseSize,
    BraPreset(usize),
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
    bra_band_target: String,
    preview: SizedAvatar,
    preview_pending: bool,
    category: Category,
    size: usize,
    previous_layout: ViewLayoutMode,
    previous_clean_view: bool,
    previous_drawer: bool,
    previous_camera: Camera,
}

impl SizingDraft {
    fn sync_target(&mut self) {
        let text = |measure| {
            self.fit
                .targets_m
                .get(&measure)
                .map_or_else(String::new, |m| format_number(m * 100.))
        };
        self.target = text(self.measurement);
        self.bra_band_target = text(Measure::Underbust);
    }

    fn commit_target(&mut self) -> Result<(), String> {
        if self.bust_is_linked() {
            return Ok(());
        }
        let value = parse_target(self.measurement, &self.target)?;
        if self.measurement == Measure::Cup {
            let band = parse_target(Measure::Underbust, &self.bra_band_target)?;
            set_target(&mut self.fit, Measure::Underbust, band);
        }
        set_target(&mut self.fit, self.measurement, value);
        Ok(())
    }

    pub(super) fn target_field(&self, measure: Measure) -> (f64, &str) {
        let text = if self.measurement == Measure::Cup && measure == Measure::Underbust {
            &self.bra_band_target
        } else {
            &self.target
        };
        let range = measure.target_range_cm();
        let start = text
            .trim()
            .replace(',', ".")
            .parse::<f64>()
            .ok()
            .filter(|value| range.contains(value))
            .or_else(|| self.preview.length(measure).map(|length| length * 100.))
            .unwrap_or(*range.start())
            .clamp(*range.start(), *range.end());
        (start, text)
    }

    fn bust_is_linked(&self) -> bool {
        self.measurement == Measure::Bust && self.fit.targets_m.contains_key(&Measure::Cup)
    }

    fn select_measurement(&mut self, measure: Measure) -> Result<bool, String> {
        if self.measurement == measure {
            return Ok(false);
        }
        self.commit_target()?;
        self.measurement = measure;
        self.anchor = 0;
        self.sync_target();
        Ok(std::mem::take(&mut self.picking))
    }
}

fn parse_target(measure: Measure, text: &str) -> Result<Option<f64>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let cm: f64 = text
        .replace(',', ".")
        .parse()
        .map_err(|_| "Enter a measurement in centimetres")?;
    let range = measure.target_range_cm();
    if !range.contains(&cm) {
        return Err(format!(
            "Enter a target between {} and {} cm",
            range.start(),
            range.end()
        ));
    }
    Ok(Some(cm * 0.01))
}

fn set_target(fit: &mut AvatarSizing, measure: Measure, value: Option<f64>) {
    if let Some(value) = value {
        fit.targets_m.insert(measure, value);
    } else {
        fit.targets_m.remove(&measure);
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

fn show_sizing_pose(state: &CssRunnerState) -> Result<(), String> {
    let (Some(draft), Some(usd)) = (&state.sizing, &state.usd_scene) else {
        return Ok(());
    };
    let surface = if draft.picking {
        &draft.source
    } else {
        &draft.preview.mesh
    };
    usd_scene::update_viewport_points(usd, "/Collider", &surface.vertices)?;
    usd_scene::update_viewport_surface_shading(usd, surface, state.shading)
}

/// Apply the final queued edit once per frame. An incomplete or rejected
/// target leaves the last successfully fitted pose on screen.
pub(super) fn refresh_preview(state: &mut CssRunnerState) -> bool {
    let Some(draft) = &mut state.sizing else {
        return false;
    };
    if !std::mem::take(&mut draft.preview_pending) {
        return false;
    }
    let was_picking = std::mem::take(&mut draft.picking);
    let result = match draft
        .commit_target()
        .and_then(|()| draft.fit.deform(&draft.source))
    {
        Ok(preview) => {
            draft.preview = preview;
            show_sizing_pose(state)
        }
        Err(error) => {
            if was_picking {
                let _ = show_sizing_pose(state);
            }
            Err(error)
        }
    };
    match result {
        Err(error) => state.status_message = format!("Avatar preview · {error}"),
        Ok(()) if state.status_message.starts_with("Avatar preview · ") => {
            state.status_message = "Avatar sizing".into();
        }
        Ok(()) => {}
    }
    true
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
    let mut fit = state
        .project
        .avatar_sizing
        .clone()
        .unwrap_or_else(|| AvatarSizing::for_source(&source));
    fit.prepare_for_edit();
    let (preview, preview_error) = match fit.deform(&source) {
        Ok(preview) => (preview, None),
        Err(error) => {
            let saved = state.project.avatar_sizing.as_ref().ok_or(&error)?;
            (saved.deform(&source)?, Some(error))
        }
    };
    sizing_view(state, Some(&preview.mesh))?;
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
        bra_band_target: String::new(),
        preview,
        preview_pending: false,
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
    state.status_message = preview_error.map_or_else(
        || "Avatar sizing".into(),
        |error| format!("Avatar preview · {error}"),
    );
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
    state.number_drag.lock().unwrap().active = None;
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
    project.coarse_sewing = None;
    project.prearrange = false;
    let mut scene = project.compile()?;
    let warnings =
        clothcraft::avatar_import::separate_initial_arrangement(&mut project, &mut scene);
    let mesh_changed = state.scene.is_coarse_sewing();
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
    if mesh_changed {
        state.sync_simulation_mesh();
    } else {
        state.sync_usd_points();
    }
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
            let stop_picking = draft.select_measurement(measure)?;
            if measure == Measure::Cup {
                draft.category = Category::Cup;
                draft.size = 0;
            }
            if stop_picking {
                show_sizing_pose(state)?;
            }
        }
        SizingAction::Anchor(delta) => {
            draft.anchor = (draft.anchor as i32 + delta)
                .rem_euclid(draft.measurement.sites().len() as i32)
                as usize;
        }
        SizingAction::Pick => {
            draft.picking = !draft.picking;
            show_sizing_pose(state)?;
        }
        SizingAction::Target(measure, text) => {
            let target = if draft.measurement == measure {
                &mut draft.target
            } else if draft.measurement == Measure::Cup && measure == Measure::Underbust {
                &mut draft.bra_band_target
            } else {
                return Ok(());
            };
            if *target != text {
                *target = text;
                draft.preview_pending = true;
            }
        }
        SizingAction::Category(category) => {
            let stop_picking =
                category == Category::Cup && draft.select_measurement(Measure::Cup)?;
            draft.category = category;
            draft.size = 0;
            if stop_picking {
                show_sizing_pose(state)?;
            }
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
                size.apply(&mut draft.fit)?;
                draft.sync_target();
                draft.preview_pending = true;
                state.status_message =
                    format!("Loaded {} {} targets", draft.category.label(), size.label);
            }
        }
        SizingAction::BraPreset(index) => {
            if draft.measurement == Measure::Cup
                && let Some(size) = state.size_charts[state.size_chart]
                    .sizes
                    .get(index)
                    .filter(|row| row.category == Category::Cup)
            {
                let keep_band = !size.targets_cm.contains_key(&Measure::Underbust);
                let band = if keep_band {
                    parse_target(Measure::Underbust, &draft.bra_band_target)?
                } else {
                    None
                };
                size.apply(&mut draft.fit)?;
                if keep_band {
                    set_target(&mut draft.fit, Measure::Underbust, band);
                }
                draft.sync_target();
                draft.preview_pending = true;
            }
        }
        SizingAction::ClearTargets => {
            draft.fit.clear_targets();
            draft.sync_target();
            draft.preview_pending = true;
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
        draft.preview_pending = true;
        state.status_message = format!("Placed {}", draft.measurement.site_label(draft.anchor));
        if let Err(error) = show_sizing_pose(state) {
            state.status_message = format!("Avatar preview · {error}");
        }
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

fn bra_fields(state: &CssRunnerState, draft: &SizingDraft) -> Node {
    let length = |measure| {
        let length = if draft.picking {
            draft.fit.length(measure)
        } else {
            draft.preview.length(measure)
        };
        length.map(|metres| metres * 100.)
    };
    let band = length(Measure::Underbust);
    let added = length(Measure::Cup);
    let bust = length(Measure::Bust);
    let sizes = state.size_charts[state.size_chart]
        .sizes
        .iter()
        .enumerate()
        .filter(|(_, row)| row.category == Category::Cup);
    let selected = band.zip(added).and_then(|(band, added)| {
        draft.fit.targets_m.get(&Measure::Cup)?;
        sizes
            .clone()
            .filter(|(_, row)| {
                row.bra_cup_cm()
                    .is_some_and(|cm| (cm - added).abs() < 0.005)
                    && row
                        .targets_cm
                        .get(&Measure::Underbust)
                        .is_none_or(|cm| (cm - band).abs() < 0.005)
            })
            .max_by_key(|(_, row)| row.targets_cm.contains_key(&Measure::Underbust))
    });
    let name = selected.zip(band).and_then(|((_, row), band)| {
        if row.targets_cm.contains_key(&Measure::Underbust) {
            return Some(row.label.clone());
        }
        let cup = row.label.split_whitespace().next()?;
        (cup.chars().all(|c| c.is_ascii_alphabetic()))
            .then(|| format!("{}{cup}", format_number(band)))
    });
    let totals = band.zip(bust).zip(added).map(|((band, bust), added)| {
        format!("Underbust {band:.1} cm · Total bust {bust:.1} cm · Added bust {added:+.1} cm")
    });
    ui! {
        <div class="avatar-bra-fields">
            {name.map(|name| ui! { <h3 id="sizing-bra-name">{name}</h3> })}
            <label for="sizing-bra-band">"Band (cm)"</label>
            {number_field(state, "sizing-bra-band", NumberField::AvatarTarget(Measure::Underbust))}
            <span>"Cup size"</span>
            <div class="avatar-sizing-grid">
                {sizes.map(|(index, row)| {
                    let active = selected.is_some_and(|(current, _)| current == index);
                    ui! {
                        <button id={format!("sizing-bra-preset-{index}")}
                            class={if active { "cad-2d-pill active" } else { "cad-2d-pill" }}
                            aria-pressed={active.to_string()}
                            onclick_shared={queue_action(&state.actions, RunnerAction::AvatarSizing(SizingAction::BraPreset(index)))}>{row.label.clone()}</button>
                    }
                }).collect::<Vec<_>>()}
            </div>
            <label for="sizing-target">"Added bust (cm)"</label>
            {number_field(state, "sizing-target", NumberField::AvatarTarget(Measure::Cup))}
            {totals.map(|text| ui! { <span id="sizing-bra-totals" class="settings-hint">{text}</span> })}
        </div>
    }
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
    let label = if draft.picking { "Source" } else { "Preview" };
    let measurement_length = |measure| {
        if draft.picking {
            draft.fit.length(measure)
        } else {
            draft.preview.length(measure)
        }
    };
    let length = measurement_length(measure).map_or_else(
        || format!("{placed}/{} anchors placed", sites.len()),
        |m| format!("{label} {:.1} cm", m * 100.),
    );
    let sizes = state.size_charts[state.size_chart]
        .sizes
        .iter()
        .filter(|s| s.category == draft.category);
    let size = sizes.clone().nth(draft.size);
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
                {(draft.category != Category::Cup).then(|| ui! {
                    <div class="settings-controls">
                        {button(state, "sizing-prev-size", "‹", SizingAction::Size(-1))}
                        <span>{size.map_or("No sizes", |s| s.label.as_str())}</span>
                        {button(state, "sizing-next-size", "›", SizingAction::Size(1))}
                        {size.map(|_| button(state, "sizing-use-size", "Use size", SizingAction::UseSize))}
                    </div>
                })}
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
                {if measure == Measure::Cup {
                    bra_fields(state, draft)
                } else if draft.bust_is_linked() {
                    ui! {
                        <div>
                            <span>{length}</span>
                            <p class="settings-hint">"Adjust the total in Bra, or clear Added bust to edit Bust / Chest directly."</p>
                        </div>
                    }
                } else {
                    ui! {
                        <div>
                            <label for="sizing-target">"Target (cm)"</label>
                            <div class="settings-controls">
                                {number_field(state, "sizing-target", NumberField::AvatarTarget(measure))}
                                <span>{length}</span>
                            </div>
                        </div>
                    }
                }}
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
    let anchors = if draft.picking {
        &draft.fit.anchors
    } else {
        &draft.preview.anchors
    };
    let nodes = draft.measurement.sites().iter().enumerate().filter_map(|(i, id)| {
        let p = anchors.get(id)?;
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
    use super::super::tests::support::{pointer_btn_ev, pointer_move_ev};
    use super::*;
    use crate::{
        atelier::{DocumentFiles, worker},
        fitting::FittingProject,
        garment::presets::GarmentKind,
    };
    use cssimpler::renderer::{
        ButtonState, EngineEvent, FrameInfo, KeyIdentity, KeyLocation, KeyboardEvent,
    };
    use std::{path::PathBuf, time::Duration};

    fn viewport_points(state: &CssRunnerState) -> Vec<openusd::gf::Vec3f> {
        state
            .usd_scene
            .as_ref()
            .unwrap()
            .stage()
            .attribute("/Collider.points")
            .unwrap()
            .get()
            .unwrap()
            .unwrap()
    }

    fn target_control(state: &CssRunnerState) -> cssimpler::core::ElementNode {
        let Node::Element(control) = number_field(
            state,
            "sizing-target",
            NumberField::AvatarTarget(state.sizing.as_ref().unwrap().measurement),
        ) else {
            panic!("expected numeric control");
        };
        control
    }

    #[test]
    fn sizing_mode_previews_typed_and_dragged_targets_before_applying() {
        let _guard = worker::WORKER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut project = FittingProject::basic(
            GarmentKind::Tshirt,
            0,
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/makehuman/mannequin.obj"),
        );
        project.template.panels[1].placement.translation.z = -0.40;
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
        let detailed_vertices = app.state().scene.state.x.len();
        let state = app.state_mut();
        state.toggle_coarse_sewing();
        assert!(state.scene.is_coarse_sewing());
        assert!(state.scene.state.x.len() < detailed_vertices);
        state.scene.save_sewing(&mut state.project);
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
        state.native_number_drag = false;
        let baseline = viewport_points(state);
        let Node::Element(input) = &target_control(state).children[0] else {
            panic!()
        };
        let type_target = input.handlers.input().unwrap();
        type_target("73,5");
        let delta = Duration::ZERO;
        app.frame(FrameInfo {
            delta,
            frame_index: 1,
        });
        let typed = viewport_points(app.state());
        assert_ne!(typed, baseline);
        assert!(std::sync::Arc::ptr_eq(
            &app.state().scene.collider.surface,
            &base
        ));
        assert!(app.state().project.avatar_sizing.is_none());
        assert!(
            app.find_element_bounds_by_id("#sizing-target-drag")
                .is_some()
        );

        type_target("7");
        app.frame(FrameInfo {
            delta,
            frame_index: 2,
        });
        assert_eq!(viewport_points(app.state()), typed);
        type_target("73,5");
        app.frame(FrameInfo {
            delta,
            frame_index: 3,
        });

        app.handle_engine_event(&pointer_move_ev(100., 100.));
        app.handle_engine_event(&pointer_btn_ev(true));
        let Node::Element(handle) = &target_control(app.state()).children[1] else {
            panic!()
        };
        handle.handlers.mousedown().unwrap()();
        app.handle_engine_event(&pointer_move_ev(100., 96.));
        app.frame(FrameInfo {
            delta,
            frame_index: 4,
        });
        assert_eq!(app.state().sizing.as_ref().unwrap().target, "74");
        assert_ne!(viewport_points(app.state()), typed);
        app.handle_engine_event(&EngineEvent::Key(KeyboardEvent {
            logical_key: KeyIdentity::Named("Escape".into()),
            physical_key: None,
            location: KeyLocation::Standard,
            state: ButtonState::Pressed,
            repeat: false,
            modifiers: Default::default(),
        }));
        app.frame(FrameInfo {
            delta,
            frame_index: 5,
        });
        assert_eq!(app.state().sizing.as_ref().unwrap().target, "73,5");
        assert_eq!(viewport_points(app.state()), typed);

        let state = app.state_mut();
        apply_action(state, SizingAction::Cancel).unwrap();
        assert_eq!(viewport_points(state), baseline);
        assert!(state.project.avatar_sizing.is_none());
        assert!(state.scene.is_coarse_sewing());
        apply_action(state, SizingAction::Open).unwrap();
        apply_action(state, SizingAction::Category(Category::Cup)).unwrap();
        assert_eq!(state.sizing.as_ref().unwrap().measurement, Measure::Cup);
        let Node::Element(band) = number_field(
            state,
            "sizing-bra-band",
            NumberField::AvatarTarget(Measure::Underbust),
        ) else {
            panic!()
        };
        let Node::Element(input) = &band.children[0] else {
            panic!()
        };
        input.handlers.input().unwrap()("80");
        let cup_a = state.size_charts[state.size_chart]
            .sizes
            .iter()
            .position(|row| row.category == Category::Cup && row.label == "A")
            .unwrap();
        state
            .actions
            .push(RunnerAction::AvatarSizing(SizingAction::BraPreset(cup_a)));
        app.frame(FrameInfo {
            delta,
            frame_index: 6,
        });
        for id in [
            "#sizing-bra-name",
            "#sizing-bra-band-drag",
            "#sizing-bra-totals",
        ] {
            assert!(app.find_element_bounds_by_id(id).is_some(), "{id}");
        }
        let state = app.state();
        let draft = state.sizing.as_ref().unwrap();
        assert!((draft.preview.length(Measure::Underbust).unwrap() - 0.80).abs() < 1e-10);
        assert!((draft.preview.length(Measure::Bust).unwrap() - 0.90).abs() < 1e-10);
        let Node::Element(fields) = bra_fields(state, draft) else {
            panic!()
        };
        assert!(fields.children.iter().any(|child| matches!(child,
            Node::Element(node) if node.id.as_deref() == Some("sizing-bra-name")
                && matches!(node.children.as_slice(), [Node::Text(label)] if label == "80A")
        )));

        let Node::Element(input) = &target_control(state).children[0] else {
            panic!()
        };
        input.handlers.input().unwrap()("18");
        app.frame(FrameInfo {
            delta,
            frame_index: 7,
        });
        let state = app.state_mut();
        let preview = &state.sizing.as_ref().unwrap().preview;
        assert!((preview.length(Measure::Cup).unwrap() - 0.18).abs() < 1e-10);
        assert!((preview.length(Measure::Underbust).unwrap() - 0.80).abs() < 1e-10);
        assert_ne!(viewport_points(state), baseline);

        apply_action(state, SizingAction::ClearTargets).unwrap();
        apply_action(state, SizingAction::Measurement(Measure::Waist)).unwrap();
        apply_action(state, SizingAction::Target(Measure::Waist, "73,5".into())).unwrap();
        apply_action(state, SizingAction::Apply).unwrap();
        assert!(state.sizing.is_none());
        assert!(state.files.modified);
        assert!(state.project.avatar_sizing.is_some());
        assert!(state.project.coarse_sewing.is_none());
        assert!(state.scene.sewing.is_none());
        assert_eq!(state.scene.state.x.len(), detailed_vertices);
        let stage = state.usd_scene.as_ref().unwrap().stage();
        let panel = &state.scene.garment.panels[0];
        let panel_path = usd_scene::viewport_panel_path(&panel.id);
        let rendered_faces = stage
            .attribute(format!("{panel_path}.faceVertexCounts"))
            .unwrap()
            .get::<Vec<i32>>()
            .unwrap()
            .unwrap();
        assert_eq!(rendered_faces.len(), panel.triangles.len());
        assert_ne!(state.scene.collider.surface.vertices, base.vertices);
        assert_eq!(state.scene.state.time, 0.);
    }
}
