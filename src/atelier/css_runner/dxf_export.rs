//! Native apparel DXF export settings and file picker.

use super::{
    actions::{RunnerAction, RunnerUiOp, queue_ui_op},
    board::selection::effective_selected_points,
    state::CssRunnerState,
};
use clothcraft::garment::{
    GarmentTemplate,
    dxf_aama::{self, Dialect, Quantity, Units, WriteOptions, template},
};
use cssimpler::{core::Node, ui};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(Clone, Debug, PartialEq)]
pub enum DxfExportAction {
    Dialect(Dialect),
    Units(Units),
    Size(String),
    SelectedOnly(bool),
    Quantity {
        panel: String,
        mirrored: bool,
        text: String,
    },
    Save,
    Cancel,
}

#[derive(Default)]
pub(super) struct DxfExportDialog {
    dialect: Dialect,
    units: Units,
    size: String,
    selected_only: bool,
    selected: BTreeSet<String>,
    quantities: BTreeMap<String, [String; 2]>,
    error: Option<String>,
}

impl DxfExportDialog {
    fn file_name(&self, document: &GarmentTemplate) -> String {
        let dialect = match self.dialect {
            Dialect::Aama => "aama",
            Dialect::Astm => "astm",
        };
        format!("{}-{dialect}.dxf", template::file_stem(&document.name))
    }

    fn includes(&self, id: &str) -> bool {
        !self.selected_only || self.selected.contains(id)
    }

    pub(super) fn save(&self, document: &GarmentTemplate, path: &Path) -> Result<usize, String> {
        let mut quantities = BTreeMap::new();
        for panel in document
            .panels
            .iter()
            .filter(|panel| self.includes(&panel.id))
        {
            let Some([right, left]) = self.quantities.get(&panel.id) else {
                continue;
            };
            let count = |text: &str| text.trim().parse::<u32>().ok().filter(|n| *n <= 99);
            let (Some(right), Some(left)) = (count(right), count(left)) else {
                return Err(format!(
                    "{} needs whole cutting quantities from 0 to 99",
                    panel.name
                ));
            };
            if right == 0 && left == 0 {
                return Err(format!("{} needs at least one cut copy", panel.name));
            }
            quantities.insert(panel.id.clone(), Quantity { right, left });
        }
        let size = self.size.trim();
        let pieces = template::pieces(
            document,
            &template::PieceOptions {
                size: size.into(),
                quantities,
                panels: self.selected_only.then(|| self.selected.clone()),
            },
        )?;
        let bytes = dxf_aama::write(
            &pieces,
            &WriteOptions {
                dialect: self.dialect,
                units: self.units,
                style: document.name.clone(),
                sample_size: size.into(),
                author: template::author(),
                created: Some(template::now_utc()),
            },
        )?;
        clothcraft::document::atomic_write(path, &bytes)?;
        Ok(pieces.len())
    }
}

pub(super) fn open(state: &mut CssRunnerState) {
    let mut selected: BTreeSet<_> = effective_selected_points(state)
        .into_iter()
        .map(|(panel, _)| panel)
        .collect();
    if let Some((panel, _)) = &state.selected_2d_edge {
        selected.insert(panel.clone());
    }
    if state.piece_selected_explicitly
        && let Some(panel) = state
            .project
            .template
            .panels
            .get(state.selected_piece_index)
    {
        selected.insert(panel.id.clone());
    }
    state.command_palette_open = false;
    state.solver_menu_open = false;
    state.dxf_export_dialog = Some(DxfExportDialog {
        selected,
        ..Default::default()
    });
}

pub(super) fn handle(state: &mut CssRunnerState, action: DxfExportAction) {
    let Some(dialog) = &mut state.dxf_export_dialog else {
        return;
    };
    dialog.error = None;
    match action {
        DxfExportAction::Dialect(dialect) => dialog.dialect = dialect,
        DxfExportAction::Units(units) => dialog.units = units,
        DxfExportAction::Size(size) => dialog.size = size.chars().take(80).collect(),
        DxfExportAction::SelectedOnly(selected) => {
            dialog.selected_only = selected && !dialog.selected.is_empty()
        }
        DxfExportAction::Quantity {
            panel,
            mirrored,
            text,
        } => {
            let fields = dialog
                .quantities
                .entry(panel)
                .or_insert_with(|| ["1".into(), "0".into()]);
            fields[usize::from(mirrored)] = text.chars().take(16).collect();
        }
        DxfExportAction::Cancel => {
            state.dxf_export_dialog = None;
        }
        DxfExportAction::Save => {
            let document = &state.project.template;
            let Some(path) = rfd::FileDialog::new()
                .set_title("Export pattern DXF")
                .set_file_name(dialog.file_name(document))
                .add_filter("DXF", &["dxf"])
                .save_file()
            else {
                return;
            };
            let result = dialog.save(document, &path);
            match result {
                Ok(count) => {
                    state.dxf_export_dialog = None;
                    state.status_message =
                        format!("Exported {count} DXF piece(s) to {}", path.display());
                }
                Err(error) => dialog.error = Some(error),
            }
        }
    }
}

pub(super) fn render(state: &CssRunnerState) -> Option<Node> {
    let dialog = state.dxf_export_dialog.as_ref()?;
    let controls = |action| queue_ui_op(&state.actions, RunnerUiOp::DxfExport(action));
    let dialects: Vec<_> = Dialect::ALL.into_iter().map(|dialect| ui! {
            <button id={if dialect == Dialect::Aama { "dxf-export-aama" } else { "dxf-export-astm" }}
                class={choice_class(dialog.dialect == dialect)}
            aria-pressed={(dialog.dialect == dialect).to_string()}
            onclick_shared={controls(DxfExportAction::Dialect(dialect))}>{dialect.label()}</button>
    }).collect();
    let units: Vec<_> = Units::ALL.into_iter().map(|units| ui! {
            <button id={if units == Units::Millimetres { "dxf-export-mm" } else { "dxf-export-inches" }}
                class={choice_class(dialog.units == units)}
            aria-pressed={(dialog.units == units).to_string()}
            onclick_shared={controls(DxfExportAction::Units(units))}>{units.label()}</button>
    }).collect();
    let rows: Vec<_> = state.project.template.panels.iter().filter(|panel| dialog.includes(&panel.id)).enumerate().map(|(index, panel)| {
        let values = dialog.quantities.get(&panel.id);
        let count = |mirrored: bool, default: &str, description: &str| {
            let actions = state.actions.clone();
            let panel_id = panel.id.clone();
            let label = format!("{} · {description}", panel.name);
            let id = format!("dxf-quantity-{index}-{}", usize::from(mirrored));
            let value = values.map_or_else(|| default.to_owned(), |v| v[usize::from(mirrored)].clone());
            ui! {
                    <input type="text" id={id} class="cad-number-input dxf-quantity-cell" aria-label={label} value={value}
                    oninput_shared={move |text: &str| {
                        actions.push(RunnerAction::Ui(RunnerUiOp::DxfExport(DxfExportAction::Quantity {
                            panel: panel_id.clone(), mirrored, text: text.into(),
                        })));
                    }} />
            }
        };
        ui! {
            <div class="dxf-quantity-row">
                    <span class="import-row-label dxf-quantity-name">{panel.name.clone()}</span>
                {count(false, "1", "As drawn")}
                {count(true, "0", "Mirrored")}
            </div>
        }
    }).collect();
    let selected_only = if dialog.selected.is_empty() {
        ui! { <button id="dxf-export-selected" class="cad-2d-pill" disabled="disabled">"Selected pieces"</button> }
    } else {
        ui! {
            <button id="dxf-export-selected" class={choice_class(dialog.selected_only)}
                onclick_shared={controls(DxfExportAction::SelectedOnly(true))}>"Selected pieces"</button>
        }
    };
    let actions = state.actions.clone();
    let error = dialog.error.as_ref().map(|e| {
        ui! {
            <div class="import-error">{e.clone()}</div>
        }
    });
    Some(ui! {
        <div id="dxf-export-layer" class="import-layer">
            <div class="import-backdrop" onclick_shared={controls(DxfExportAction::Cancel)} />
            <div id="dxf-export-dialog" class="import-panel" onclick_shared={|| {}}>
                <div class="import-header">
                    <span class="import-title">"Export pattern DXF"</span>
                </div>
                <div class="import-body">
                    <div class="import-section">
                        <span class="import-list-label">"Dialect"</span>
                        <div class="import-source-row">{dialects}</div>
                    </div>
                    <div class="import-section">
                        <span class="import-list-label">"Units"</span>
                        <div class="import-source-row">{units}</div>
                    </div>
                    <div class="import-section">
                        <label class="import-list-label" for="dxf-export-size">"Garment size"</label>
                        <input type="text" id="dxf-export-size" class="cad-number-input dxf-export-size"
                            value={dialog.size.clone()}
                            oninput_shared={move |text: &str| {
                                actions.push(RunnerAction::Ui(RunnerUiOp::DxfExport(DxfExportAction::Size(text.into()))));
                            }} />
                    </div>
                    <div class="import-section">
                        <span class="import-list-label">"Pieces"</span>
                        <div class="import-source-row">
                            <button class={choice_class(!dialog.selected_only)}
                                onclick_shared={controls(DxfExportAction::SelectedOnly(false))}>"All pieces"</button>
                            {selected_only}
                        </div>
                    </div>
                    <div class="dxf-quantity-row import-list-label">
                        <span class="dxf-quantity-name">"Cut quantities"</span>
                        <span class="dxf-quantity-cell">"As drawn"</span>
                        <span class="dxf-quantity-cell">"Mirrored"</span>
                    </div>
                    <div class="import-list">{rows}</div>
                    {error}
                    <div class="import-footer">
                        <button class="cad-2d-pill" onclick_shared={controls(DxfExportAction::Cancel)}>"Cancel"</button>
                        <button id="dxf-export-save" class="btn-action btn-action-accent"
                            onclick_shared={controls(DxfExportAction::Save)}>"Save DXF…"</button>
                    </div>
                </div>
            </div>
        </div>
    })
}

fn choice_class(active: bool) -> &'static str {
    if active {
        "cad-2d-pill active"
    } else {
        "cad-2d-pill"
    }
}
