//! Pattern-board placement of nonphysical buttons, buttonholes and drill marks.

use super::{
    actions::{RunnerUiOp, queue_ui_op},
    board::{
        geometry::{board_to_panel_pt, panel_to_board_pt},
        native::{BoardPath, circle, polyline},
    },
    editing::commit_authoring_command,
    state::CssRunnerState,
    ui::number::{NumberField, number_field},
};
use clothcraft::{
    authoring::Command,
    garment::{
        embedding::MaterialPath,
        trims::{Trim, TrimKind},
    },
};
use cssimpler::{
    core::{Color, Node},
    ui,
};
use glam::DVec2;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkType {
    Button,
    Buttonhole,
    DrillHole,
}

impl MarkType {
    fn label(self) -> &'static str {
        match self {
            Self::Button => "Button",
            Self::Buttonhole => "Buttonhole",
            Self::DrillHole => "Drill mark",
        }
    }

    fn points(self) -> usize {
        if self == Self::Buttonhole { 2 } else { 1 }
    }

    fn default_mm(self) -> f64 {
        match self {
            Self::Button => 12.,
            Self::Buttonhole => 3.,
            Self::DrillHole => 0.,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum MarkAction {
    New(MarkType),
    Edit(String),
    Place,
    Apply,
    Remove,
    Cancel,
}

pub(super) struct MarkDraft {
    panel: String,
    original: Option<Trim>,
    kind: MarkType,
    points_m: Vec<DVec2>,
    pub(super) size_mm: f64,
    picking: bool,
}

impl MarkDraft {
    fn geometry(&self) -> Option<TrimKind> {
        let size_m = self.size_mm / 1000.;
        match (self.kind, self.points_m.as_slice()) {
            (MarkType::Button, &[center_m]) => Some(TrimKind::Button {
                center_m,
                diameter_m: size_m,
            }),
            (MarkType::DrillHole, &[center_m]) => Some(TrimKind::DrillHole {
                center_m,
                diameter_m: (size_m != 0.).then_some(size_m),
            }),
            (MarkType::Buttonhole, &[start_m, end_m]) => Some(TrimKind::Buttonhole {
                start_m,
                end_m,
                width_m: size_m,
            }),
            _ => None,
        }
    }

    fn still_current(&self, marks: &[Trim]) -> bool {
        self.original
            .as_ref()
            .is_none_or(|original| marks.contains(original))
    }
}

fn editable(kind: &TrimKind) -> Option<(MarkType, Vec<DVec2>, f64)> {
    Some(match *kind {
        TrimKind::Button {
            center_m,
            diameter_m,
        } => (MarkType::Button, vec![center_m], diameter_m * 1000.),
        TrimKind::DrillHole {
            center_m,
            diameter_m,
        } => (
            MarkType::DrillHole,
            vec![center_m],
            diameter_m.unwrap_or(0.) * 1000.,
        ),
        TrimKind::Buttonhole {
            start_m,
            end_m,
            width_m,
        } => (MarkType::Buttonhole, vec![start_m, end_m], width_m * 1000.),
        _ => return None,
    })
}

pub(super) fn handle(state: &mut CssRunnerState, action: MarkAction) {
    match action {
        MarkAction::New(kind) => {
            if state.draft_2d.is_some() || state.drag_2d.is_some() {
                state.status_message = "Finish or cancel the current board edit first".into();
                return;
            }
            let Some(panel) = state
                .project
                .template
                .panels
                .get(state.selected_piece_index)
            else {
                return;
            };
            state.mark_draft = Some(MarkDraft {
                panel: panel.id.clone(),
                original: None,
                kind,
                points_m: Vec::new(),
                size_mm: kind.default_mm(),
                picking: true,
            });
            state.status_message = pick_prompt(kind).into();
        }
        MarkAction::Edit(id) => {
            let Some(trim) = state
                .project
                .template
                .trims
                .iter()
                .find(|trim| trim.id == id)
            else {
                return;
            };
            let Some((kind, points_m, size_mm)) = editable(&trim.kind) else {
                return;
            };
            state.mark_draft = Some(MarkDraft {
                panel: trim.panel_id.clone(),
                original: Some(trim.clone()),
                kind,
                points_m,
                size_mm,
                picking: false,
            });
        }
        MarkAction::Place => {
            if state.draft_2d.is_some() || state.drag_2d.is_some() {
                state.status_message = "Finish or cancel the current board edit first".into();
                return;
            }
            if let Some(draft) = &mut state.mark_draft {
                draft.points_m.clear();
                draft.picking = true;
                state.status_message = pick_prompt(draft.kind).into();
            }
        }
        MarkAction::Cancel => {
            cancel(state);
        }
        MarkAction::Apply => commit(state, false),
        MarkAction::Remove => commit(state, true),
    }
}

fn pick_prompt(kind: MarkType) -> &'static str {
    if kind == MarkType::Buttonhole {
        "Click the first buttonhole endpoint on the owning piece"
    } else {
        "Click the mark centre on the owning piece"
    }
}

pub(super) fn cancel(state: &mut CssRunnerState) -> bool {
    if state.mark_draft.take().is_none() {
        return false;
    }
    state.status_message = "Construction mark edit cancelled".into();
    true
}

pub(super) fn capture_point(state: &mut CssRunnerState, board_m: DVec2) -> bool {
    let Some(draft) = &mut state.mark_draft else {
        return false;
    };
    if !draft.picking {
        return false;
    }
    let template = &state.project.template;
    let Some(index) = template
        .panels
        .iter()
        .position(|panel| panel.id == draft.panel)
    else {
        cancel(state);
        return true;
    };
    let local = board_to_panel_pt(template, index, board_m);
    if state
        .scene
        .garment
        .embed_point(&draft.panel, local)
        .is_err()
    {
        state.status_message = "Pick a point inside the owning piece".into();
        return true;
    }
    draft.points_m.push(local);
    draft.picking = draft.points_m.len() < draft.kind.points();
    state.status_message = if draft.picking {
        "Click the other buttonhole endpoint".into()
    } else {
        format!("{} positioned. Apply to save it.", draft.kind.label())
    };
    true
}

fn commit(state: &mut CssRunnerState, remove: bool) {
    let Some(draft) = &state.mark_draft else {
        return;
    };
    let marks = &state.project.template.trims;
    if !draft.still_current(marks) {
        state.status_message = "Construction mark changed. Select it again before editing.".into();
        return;
    }
    let command = if remove {
        let Some(original) = &draft.original else {
            return;
        };
        Command::RemoveTrim {
            id: original.id.clone(),
        }
    } else {
        let Some(kind) = draft.geometry() else { return };
        let check = if draft.kind == MarkType::Buttonhole {
            state
                .scene
                .garment
                .embed_path_bounded(&MaterialPath {
                    panel: draft.panel.clone(),
                    points: draft.points_m.clone(),
                })
                .map(|_| ())
        } else {
            state
                .scene
                .garment
                .embed_point(&draft.panel, draft.points_m[0])
                .map(|_| ())
        };
        if let Err(error) = check {
            state.status_message = format!("Construction mark rejected: {error}");
            return;
        }
        let id = draft
            .original
            .as_ref()
            .map(|trim| trim.id.clone())
            .unwrap_or_else(|| {
                let taken: BTreeSet<_> = marks.iter().map(|trim| trim.id.as_str()).collect();
                (1..)
                    .map(|i| format!("trim_{i}"))
                    .find(|id| !taken.contains(id.as_str()))
                    .expect("a free trim ID")
            });
        Command::SetTrim {
            trim: Trim {
                id,
                panel_id: draft.panel.clone(),
                kind,
            },
        }
    };
    let verb = if remove { "Removed" } else { "Saved" };
    let label = draft.kind.label();
    if commit_authoring_command(state, command, format!("{verb} {label}")) {
        state.mark_draft = None;
    }
}

pub(in super::super) fn render_inspector(state: &CssRunnerState) -> Option<Node> {
    let panel = state
        .project
        .template
        .panels
        .get(state.selected_piece_index)?;
    let send = |action| queue_ui_op(&state.actions, RunnerUiOp::ConstructionMark(action));
    let rows: Vec<_> = state.project.template.trims.iter().filter(|trim| trim.panel_id == panel.id).filter_map(|trim| {
        let (kind, points, _) = editable(&trim.kind)?;
        let first = points[0] * 1000.;
        let label = format!("{} · {:.1}, {:.1} mm", kind.label(), first.x, first.y);
        Some(ui! {
            <button class="import-row" onclick_shared={send(MarkAction::Edit(trim.id.clone()))}>{label}</button>
        })
    }).collect();
    let draft = state.mark_draft.as_ref().map(|draft| {
        let owner = state.project.template.panels.iter().find(|panel| panel.id == draft.panel).map(|panel| panel.name.as_str()).unwrap_or(&draft.panel);
        let caption = format!("{} · {owner}", draft.kind.label());
        let size_label = match draft.kind {
            MarkType::Button => "Diameter (mm)",
            MarkType::Buttonhole => "Width (mm)",
            MarkType::DrillHole => "Diameter (mm, 0 = point)",
        };
        let apply = draft.geometry().is_some().then(|| ui! {
            <button id="mark-apply" class="btn-action btn-action-accent" onclick_shared={send(MarkAction::Apply)}>"Apply"</button>
        });
        let remove = draft.original.is_some().then(|| ui! {
            <button id="mark-remove" class="btn-action" onclick_shared={send(MarkAction::Remove)}>"Remove"</button>
        });
        ui! {
            <div class="import-section">
                <span class="prop-value">{caption}</span>
                <div class="prop-row">
                    <span class="prop-label">{size_label}</span>
                    {number_field(state, "mark-size", NumberField::MarkSize)}
                </div>
                <div class="quick-actions-row">
                    <button class="btn-action" onclick_shared={send(MarkAction::Place)}>"Place on 2D board"</button>
                    {apply}
                    {remove}
                    <button id="mark-cancel" class="btn-action" onclick_shared={send(MarkAction::Cancel)}>"Cancel"</button>
                </div>
            </div>
        }
    });
    Some(ui! {
        <div class="import-section">
            <span class="import-list-label">"Construction marks"</span>
            <div class="quick-actions-row">
                <button id="mark-new-button" class="btn-action" onclick_shared={send(MarkAction::New(MarkType::Button))}>"Button"</button>
                <button id="mark-new-buttonhole" class="btn-action" onclick_shared={send(MarkAction::New(MarkType::Buttonhole))}>"Buttonhole"</button>
                <button id="mark-new-drill" class="btn-action" onclick_shared={send(MarkAction::New(MarkType::DrillHole))}>"Drill mark"</button>
            </div>
            {(!rows.is_empty()).then(|| ui! { <div class="import-list">{rows}</div> })}
            {draft}
        </div>
    })
}

pub(super) fn append_board_paths(state: &CssRunnerState, paths: &mut Vec<BoardPath>, px: f64) {
    let template = state.active_template();
    let panels: BTreeMap<_, _> = template
        .panels
        .iter()
        .enumerate()
        .map(|(i, panel)| (panel.id.as_str(), i))
        .collect();
    let draft = state.mark_draft.as_ref();
    let existing = draft.and_then(|draft| draft.original.as_ref());
    let marks = template
        .trims
        .iter()
        .filter(|trim| existing != Some(*trim))
        .map(|trim| (trim.panel_id.as_str(), &trim.kind, false));
    let staged = draft.and_then(|draft| {
        let geometry = draft.geometry().or_else(|| {
            draft.points_m.first().map(|p| TrimKind::DrillHole {
                center_m: *p,
                diameter_m: None,
            })
        })?;
        Some((draft.panel.as_str(), geometry, true))
    });
    let preview = staged
        .as_ref()
        .map(|(panel, kind, preview)| (*panel, kind, *preview));
    for (panel, kind, preview) in marks.chain(preview) {
        let Some(&index) = panels.get(panel) else {
            continue;
        };
        let to_mm = |p| {
            let p = panel_to_board_pt(template, index, p) * 1000.;
            (p.x, p.y)
        };
        let (commands, class) = match *kind {
            TrimKind::Button {
                center_m,
                diameter_m,
            } => {
                let (x, y) = to_mm(center_m);
                (
                    circle(x, y, (diameter_m * 500.).max(2. * px)),
                    "construction-button",
                )
            }
            TrimKind::DrillHole {
                center_m,
                diameter_m,
            } => {
                let (x, y) = to_mm(center_m);
                let r = diameter_m.map_or(3. * px, |d| (d * 500.).max(2. * px));
                let mut shape = circle(x, y, r);
                shape.extend(polyline(&[(x - r, y), (x + r, y)], false));
                shape.extend(polyline(&[(x, y - r), (x, y + r)], false));
                (shape, "construction-drill")
            }
            TrimKind::Buttonhole {
                start_m,
                end_m,
                width_m,
            } => {
                let offset = (end_m - start_m).normalize_or_zero().perp() * (width_m / 2.);
                let outline = [
                    start_m - offset,
                    start_m + offset,
                    end_m + offset,
                    end_m - offset,
                ]
                .map(to_mm);
                (polyline(&outline, true), "construction-buttonhole")
            }
            _ => continue,
        };
        let color = if preview {
            Color::rgb(244, 181, 81)
        } else {
            Color::rgb(179, 118, 228)
        };
        paths.push(BoardPath::new(commands, None, Some(color), 1.4 * px, class));
    }
}
