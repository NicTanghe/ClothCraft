#set document(title: "ClothCraft regression-test audit", author: "Codex")
#set page(paper: "a4", margin: (top: 18mm, bottom: 17mm, x: 17mm),
  footer: context [
    #set text(size: 8pt, fill: rgb("#50616e"))
    ClothCraft · Issue \#104 #h(1fr) #counter(page).display("1")
  ])
#set text(font: "DejaVu Sans", size: 9.5pt, fill: rgb("#202c34"))
#set par(justify: false, leading: .65em, spacing: .85em)
#set heading(numbering: none)
#show heading.where(level: 1): set text(size: 16pt, fill: rgb("#163a49"))
#show heading.where(level: 2): set text(size: 11pt, fill: rgb("#163a49"))
#let base = "https://github.com/NicTanghe/ClothCraft"
#let revision = "86eafa39859f1fddf00b9d470de2aadb81916b34"
#let src(path, line) = link(base + "/blob/" + revision + "/" + path + "#L" + str(line))[#raw(path + ":" + str(line))]
#let issue(n) = link(base + "/issues/" + str(n))[\##n]
#let job(run, id, label) = link(base + "/actions/runs/" + str(run) + "/job/" + str(id))[#label]
#let colheads(..labels) = table.header(repeat: true, ..labels.pos().map(x => table.cell(fill: rgb("#e3edf0"))[#strong(x)]))
#let wrap(s) = s.replace("_", "_\u{200b}").replace("::", "::\u{200b}").replace("/", "/\u{200b}")
#let catalog(rows, heading) = {
  set text(size: 8pt)
  table(
    columns: (29%, 19%, 11%, 41%),
    inset: (x: 4pt, y: 4pt),
    stroke: (x: none, y: .35pt + rgb("#cfdbdf")),
    colheads([Source], [Decision], heading, [Contract and rationale]),
    ..rows.map(row => (
      text(font: "DejaVu Sans Mono", size: 7.3pt, wrap(row.at(0))),
      row.at(1), row.at(2), row.at(3),
    )).flatten()
  )
}

#text(size: 10pt, weight: "bold", fill: rgb("#247187"))[CLOTHCRAFT / ENGINEERING AUDIT]
#v(2mm)
#text(size: 27pt, weight: "bold", fill: rgb("#163a49"))[Regression-test audit]
#v(1mm)
6 December 2026 · #issue(104) · #link(base + "/commit/" + revision)[`86eafa3` on main]

*The issue is worth doing as a maintenance cleanup. A 15% CPU-job reduction needs a build change.* On the latest run, the CPU tests executed in 16.8 seconds inside an 8 minute 43 second job. A 15% reduction would require about 78 seconds. All test execution together accounted for 3.2% of the job. Reducing the number of integration test binaries could affect build time, but the available logs do not establish how much.

This read-only audit covers 95 top-level Rust integration targets and the main unit and native runner modules. It evaluates each candidate by the behavior and failure modes it protects.

= Measured baseline

The current main run and one previous successful main run used the workflow’s two Cargo jobs and two test threads. Durations are elapsed time from the GitHub job logs. Build ends at Cargo’s “Finished test profile” line. Execution is measured from that line to the last test summary, including harness startup. The full-job duration runs from the first to last log timestamp.

#table(
  columns: (22%, 18%, 15%, 15%, 16%, 14%),
  inset: 5pt,
  stroke: (x: none, y: .35pt + rgb("#cfdbdf")),
  colheads([Revision / job], [Passed / ignored], [Cargo test], [Build], [Execution], [Whole job]),
  [86eafa3 #job(47662758733,146123792486,[CPU])], [737 / 1], [321.9 s], [305.1 s], [16.8 s], [522.8 s],
  [86eafa3 #job(47662758733,146123792699,[Desktop])], [908 / 28], [776.7 s], [749.4 s], [27.2 s], [1,143.3 s],
  [20abd8e #job(46531502060,142246321654,[CPU])], [735 / 1], [297.8 s], [282.4 s], [15.4 s], [495.9 s],
  [20abd8e #job(46531502060,142246321895,[Desktop])], [905 / 28], [786.8 s], [755.0 s], [31.8 s], [1,117.0 s],
)

The 724 passed and 96 files quoted in the issue are filing figures. Current main has 95 checked-in `tests/*.rs` files, verified against the Git tree and collected targets for both feature modes. The full desktop run passed all 12 native import tests. Wall time for that subgroup was not isolated from the parallel library harness. The baseline uses published CI, with no separate local timed rerun. #src(".github/workflows/cpu.yml", 13)

On current main, CPU Clippy took about 83 seconds and the first example-validation command rebuilt its development binary and dependencies in about 94 seconds. The desktop job’s preceding `cargo check` took 296 seconds, with Clippy taking another 14 seconds. The build jobs keep separate package/link checks and the portable Windows job runs its native smoke. Keep those signals in the audit’s protected set. #src(".github/workflows/build.yml", 65) · #src(".github/workflows/release-windows.yml", 103)

= The safest cleanup candidates

== Desktop assertions with little behavioral signal

- Remove `piece_selection_actions_are_distinct`, `solver_selection_actions_are_distinct_from_editor_actions` and `board_2d_actions_are_distinct`. They compare enum values, so they cannot detect wrong event wiring. Keep the runner’s rendering and click/layout checks and the native board tool journey. #src("tests/test_accordions_and_scrollbars.rs", 175) · #src("src/atelier/css_runner/tests/shell.rs", 468) · #src("src/atelier/css_runner/tests/board.rs", 919)
- Remove literal CSS color, duration and selector checks. Preserve stylesheet parsing, both-theme paint behavior and live controls. For an accordion collapse contract, assert computed hidden content and reopening if the surviving runner tests do not already cover it. Keep the three-crater/five-shape check only if that specific icon animation is still a design contract. #src("tests/test_accordions_and_scrollbars.rs", 28) · #src("tests/test_accordions_and_scrollbars.rs", 208) · #src("src/atelier/css_ui/mod.rs", 487) · #src("tests/test_2d_pattern_board_proportions.rs", 117)
- Move or keep the FIFO/duplicate-action contract until there is either an upstream cssimpler test at the pinned revision or a runner test that observes repeated actions on application state. The low-signal assertions do not prove this queue behavior. #src("tests/test_accordions_and_scrollbars.rs", 6)

== Real duplication with retaining tests

- The integration and component radial-menu tests exercise the same renderer at a pointer position. Keep the component case and consolidate the duplicate. For the rail and palette suites, preserve the integration test’s unique guarded-command and dispatch assertions while keeping one structural rendering assertion per component. #src("tests/css_ui_rails_and_palette.rs", 90) · #src("tests/css_ui_rails_and_palette.rs", 125) · #src("tests/css_ui_rails_and_palette.rs", 264) · #src("src/atelier/css_ui/rails.rs", 1118) · #src("src/atelier/css_ui/palette.rs", 423)
- Both invalid embedding tests compile the same panel and use the same four triangle ranges. One named table can compile once and still assert rejection by bounded path, exhaustive path and point projection. Preserve the valid control and diagnostics. #src("tests/embedding.rs", 524)
- Group the missing-file, malformed RON and unknown-version default cases under named inputs. Keep missing-field compatibility, out-of-range cleanup and platform paths. Keep the native restart test because it verifies the application uses the stored preferences. #src("src/atelier/css_runner/preferences.rs", 302) · #src("src/atelier/css_runner/preferences.rs", 334) · #src("src/atelier/css_runner/tests/settings.rs", 298)
- Drop the 12-character minimum for registry messages. Keep the reason, gate and user-visible presence where they matter. The old CLI flags should still exit unsuccessfully, identify the requested flag and leave no output behind. Exact incidental wording is expendable. #src("tests/command_registry.rs", 147) · #src("tests/cli_smoke_flags.rs", 6)
- Keep `pattern_markings` as the home for repeated slit/V-notch geometry and clearance. Transfer any unique endpoint or refusal cases from the CAD suite into named cases. Keep paired-edit atomicity, rollback, physical SVG and curved-boundary migration. #src("tests/cad_darts_and_markings.rs", 785) · #src("tests/cad_darts_and_markings.rs", 842) · #src("tests/pattern_markings.rs", 1075)

== Research and worker boundaries

The three-landmark matcher in `garment/curves.rs` is compiled only for tests. The 12 cases record research evidence, so it is an archive candidate. Preserve the experiment and reproduction instructions if it leaves the default suite. Keep the production material-coordinate and POM migration tests. #src("src/garment/curves.rs", 64) · #src("tests/persistent_pattern_measurements.rs", 1) · #src("tests/persistent_pom_references.rs", 1)

Worker timing tests can move toward observable control and deadline effects. Keep tests that verify generation replacement, stale diagnostic suppression and repaint wakeup. OGC cache coverage is also behavioral. It checks that cached detection still finds entering contacts against a fresh query. #src("src/atelier/worker.rs", 472) · #src("src/atelier/worker.rs", 745) · #src("tests/ogc_cache.rs", 5)

= Coverage that should survive

- #issue(57) selects which avatar meshes collide and checks arrangement conflicts before installation. Preserve the real native apply flow as well as model-level selection and conflict detection. #src("src/atelier/css_runner/tests/imports.rs", 399) · #src("src/atelier/css_runner/tests/imports.rs", 614) · #src("src/atelier/css_runner/tests/imports.rs", 637)
- #issue(64) has a synthetic two-mesh GLB fixture with split positions. It checks area selection, weld behavior and bounds. A separate below-floor fixture tests ground alignment. Keep both underlying failures covered. #src("tests/avatar_formats.rs", 916) · #src("tests/avatar_formats.rs", 992) · #src("tests/avatar_formats.rs", 1038)
- #issue(66) checks skinned/animated glTF bind-pose import with discarded-animation warnings. Preserve its geometry and warning category. Also keep ASCII and binary FBX, USD text and binary encodings, and the independent DXF fixtures. Their different parsing paths justify their cases. #src("tests/gltf_avatar.rs", 215) · #src("tests/avatar_formats.rs", 386) · #src("tests/avatar_formats.rs", 533) · #src("tests/dxf_import.rs", 197)
- The slowest CPU file was `reference_mesh_preparation` at 7.33 seconds for five tests. One scenario explicitly runs 25 solver steps and requires observed contact, finite positions, nonincreasing objective and unchanged vertex count. Its prepared Project v1 mesh differs from the uniform sphere regression. A smaller fixture is acceptable after showing the same guardrails and contact activation. Suite timing alone cannot assign 7.33 seconds to that scenario. #src("tests/reference_mesh_preparation.rs", 132) · #src("tests/numerics.rs", 1)
- Keep the physically scaled SVG/DXF journeys, undo and save/reopen, GPU opt-in physical checks and real packaged-binary validation. Keeping different reader/writer layers prevents a shared defect from making a roundtrip pass. #src("tests/pattern_print_svg.rs", 1) · #src("tests/dxf_import.rs", 1) · #src("src/atelier/css_runner/tests/documents.rs", 34) · #src(".github/workflows/build.yml", 94) · #src(".github/workflows/release-windows.yml", 114)

= How to assess a cleanup change

1. Land a small assertion and fixture cleanup with a specific retaining test for each removed behavior. Keep per-case failure names and run the focused CPU and desktop groups. Run the existing full validation afterward.
2. Measure build separately at the pinned toolchain and runner configuration. Run the same Cargo inputs with `--no-run --timings`, then repeat full tests against the populated target directory. Compare matched revisions and cache states. Include clean and warm builds in the comparison.
3. Investigate redundant target links, cache restoration and the separate dev compilation for example validation. If test binary consolidation is considered, first compare a small pair of inexpensive integration targets. Keep the feature matrix, checked behaviors and required jobs equivalent. Rank changes by measured job time and maintenance cost.
4. Report 15% as a build-performance hypothesis. The latest CPU trace puts 78 seconds far outside the test-execution budget. Accept correctness-preserving maintenance cleanup independently of any measured build improvement.

#pagebreak()
= Integration inventory

CPU and desktop columns give seconds for the entire target on the latest CI runs. A dash means zero tests ran in that lane, including feature-gated and opt-in-only targets. Values below the harness’s two-decimal reporting precision are shown as `<0.01`. Targets with multiple behaviors carry a selective recommendation.

#let integrations = (
  ("tests/appearance.rs", "Keep", "0.01 / 0.02", "Optical document compatibility, clipboard limits, mechanics isolation and cached drape."),
  ("tests/authoring.rs", "Keep", "0.01 / 0.01", "Transactional panel and seam changes, exact metric edits and undo/redo."),
  ("tests/avatar_diagnostics.rs", "Keep", "0.02 / 0.02", "Mesh topology diagnostics and read-only initialization contact."),
  ("tests/avatar_formats.rs", "Keep cases", "0.16 / 0.17", "Independent FBX and USD fixtures for encoding, units, transforms, scene selection and resource bounds."),
  ("tests/avatar_import.rs", "Keep", "0.04 / 0.04", "Avatar replacement validation, settings/state reset and atomic candidate application."),
  ("tests/avatar_measurements.rs", "Keep", "<0.01 / <0.01", "Analytic landmarks, metric distances, frame identity and strict data validation."),
  ("tests/bounded_least_squares.rs", "Keep", "0.02 / 0.01", "Independent BVLS oracle, rank deficiency and bounds."),
  ("tests/cad_darts_and_markings.rs", "Consolidate selected cases", "0.02 / 0.02", "Keep sewn dart behavior and transactional authoring. Fold repeated notch geometry into pattern_markings."),
  ("tests/cli_smoke_flags.rs", "Keep status; relax text", "<0.01 / 0.01", "Retired CLI flags fail before load or window launch. Preserve flag identity and exit behavior."),
  ("tests/command_registry.rs", "Consolidate selected cases", "<0.01 / —", "Keep dispatch, availability, stable IDs and shortcut contract. Consolidate adapter identity and presentation overlap with native tests."),
  ("tests/constrained_least_squares.rs", "Keep", "0.08 / 0.06", "KKT optima, active bounds, feasibility and coupled inequalities."),
  ("tests/constructions.rs", "Keep", "<0.01 / —", "Metric projection and construction invariance, explicit degeneracy handling."),
  ("tests/contact_newton.rs", "Keep", "<0.01 / <0.01", "Rank-deficiency and SVD oracle for nonsymmetric linear solves."),
  ("tests/contact_qp.rs", "Keep", "<0.01 / —", "Contact QP release, infeasibility, metric coupling and independent oracle."),
  ("tests/contact_residual.rs", "Keep", "<0.01 / <0.01", "Complementarity and force residuals, geometric versus dynamic gap."),
  ("tests/corner_tools.rs", "Keep", "0.04 / 0.05", "Connected corner geometry and mixed seam/mirror coupling across authoring operations."),
  ("tests/cosserat.rs", "Keep", "<0.01 / <0.01", "Rod mechanics, derivatives and short-range contact invariants."),
  ("tests/css_ui_rails_and_palette.rs", "Consolidate selected cases", "— / —", "Keep end-to-end dispatch, guarded commands and wired shortcuts. Deduplicate rail/radial component coverage in css_ui/rails.rs."),
  ("tests/deformation.rs", "Keep", "<0.01 / <0.01", "A material-space deformation diagnostic and rigid-motion invariance."),
  ("tests/deforming_contact.rs", "Keep", "<0.01 / <0.01", "Swept VF/EE tunnelling, separator bounds and objective gradients."),
  ("tests/dense_contact.rs", "Keep", "0.11 / 0.11", "Dense contact coupling, assembly, sparse fallback and geometry oracle."),
  ("tests/directional_zoo.rs", "Keep", "0.08 / 0.08", "Seeded geometric separation, reciprocal cases and directional fallbacks."),
  ("tests/discrete_contact.rs", "Keep", "<0.01 / <0.01", "Discrete work identity, force balance, objective sliding and limit cases."),
  ("tests/documents.rs", "Keep", "0.01 / 0.01", "Portable relocation, atomic saves, permission preservation and schema failures."),
  ("tests/drafting_integration.rs", "Keep", "0.05 / 0.06", "Interactions across holes, curves, internal sewing, target lengths and physical state."),
  ("tests/drafting_tools.rs", "Keep", "0.05 / 0.05", "Material domains, booleans, independent mirrors and legacy serialization."),
  ("tests/drawing_commands.rs", "Keep", "0.48 / 0.57", "Drawing and dimension operations with per-command transaction and history guarantees."),
  ("tests/dxf_import.rs", "Keep cases", "<0.01 / —", "Independent hand-coded and ezdxf dimensions, units, transforms, failure and curve geometry."),
  ("tests/edge_transition.rs", "Keep", "0.42 / 0.39", "Distinct endpoint and concave refresh regressions and physical derivative checks."),
  ("tests/editing_state.rs", "Keep", "<0.01 / 0.01", "State preservation across topology edits by panel and material identity."),
  ("tests/embedding.rs", "Consolidate selected cases", "0.15 / 0.25", "Combine shared invalid-range fixture but still invoke both indexed and exhaustive embedding entry points."),
  ("tests/energy_audit.rs", "Keep", "<0.01 / <0.01", "Energy accounting independent of solver and numerical dissipation."),
  ("tests/fabrics.rs", "Keep", "<0.01 / <0.01", "Mechanical calibration and fabric edits preserving state and binding."),
  ("tests/feature_hierarchy.rs", "Keep", "<0.01 / <0.01", "Oracle-checked hierarchy visibility, seam exclusions and support boundaries."),
  ("tests/feature_mollifier.rs", "Keep", "<0.01 / —", "Objective derivatives and negative force controls."),
  ("tests/fitting.rs", "Keep", "0.05 / <0.01", "OBJ semantics, ray/contact geometry, remeshing and cache rejection."),
  ("tests/freehand.rs", "Keep", "<0.01 / <0.01", "Stroke geometry, scale/rotation invariance, budgets and sharp corner handling."),
  ("tests/freehand_authoring.rs", "Keep", "0.01 / 0.01", "Editable freehand workflow, history, closure, failures and reload."),
  ("tests/garment.rs", "Keep", "0.64 / 0.68", "Seam ranges, material and mass, assembly, pins and independent disconnected solves."),
  ("tests/gltf_avatar.rs", "Keep cases", "<0.01 / <0.01", "GLB/glTF geometry, bind pose, scene selection, transforms and asset limits."),
  ("tests/gpu_avbd.rs", "Keep opt-in", "— / —", "AVBD/AL/IPC close-contact GPU regressions and cost probe."),
  ("tests/gpu_contact_filter.rs", "Keep opt-in", "— / —", "GPU candidate coverage and f64 collision bounds."),
  ("tests/gpu_directional.rs", "Keep opt-in", "— / —", "Directional contact and no-change control for ordinary motion."),
  ("tests/gpu_garment_quality.rs", "Keep opt-in", "— / —", "CPU/GPU garment behavior comparison over a long run."),
  ("tests/gpu_grab_brush.rs", "Keep opt-in", "— / —", "GPU forces and collision separation through drag/release."),
  ("tests/gpu_motion.rs", "Keep opt-in", "— / —", "GPU free fall, support, rebuild and translation invariance."),
  ("tests/gpu_precision.rs", "Keep opt-in", "— / —", "Micrometre contact and subgroup/portable parity."),
  ("tests/grab_brush.rs", "Keep", "0.04 / 0.03", "CPU connected brush force/energy, release and contact guards."),
  ("tests/graphic_placements.rs", "Keep", "0.01 / 0.02", "Material UV attachments, remesh/reload behavior and precision."),
  ("tests/group_placement.rs", "Keep", "0.01 / 0.01", "Board/world pivot semantics and atomic linked-group edits."),
  ("tests/issue_report.rs", "Keep", "0.01 / <0.01", "Portable capture and valid picked material coordinates."),
  ("tests/linked_mirror.rs", "Keep", "0.01 / 0.02", "Bidirectional links, undo, topology rejection and directed sewing."),
  ("tests/local_surface.rs", "Keep", "<0.01 / —", "Local surface objective/derivative checks and explicit negative controls."),
  ("tests/mesh_features.rs", "Keep", "0.02 / 0.03", "Feature-direction hints, metric bounds and topology constraints."),
  ("tests/mesh_preparation.rs", "Keep", "1.19 / 1.50", "Pattern-domain preparation, state, sizing, eased seams and full handoff."),
  ("tests/meshing.rs", "Keep", "0.05 / 0.05", "CDT quality, material sizing, deterministic output and budget limits."),
  ("tests/numerics.rs", "Keep", "0.15 / 0.15", "Reference physics derivatives, convergence and Project v1. Uniform sphere case complements prepared-mesh case."),
  ("tests/ogc.rs", "Keep", "<0.01 / <0.01", "Cumulative bounds, initial separation and dormant contact coverage."),
  ("tests/ogc_bvh.rs", "Keep", "0.01 / 0.02", "Exhaustive broad-phase oracle and large-deformation coverage."),
  ("tests/ogc_cache.rs", "Keep", "<0.01 / <0.01", "Candidate completeness through motion and query-radius changes. Tests observable safety, independent of cache representation."),
  ("tests/ogc_simd.rs", "Keep", "1.32 / 1.38", "Scalar/SIMD equality through motion and a sewn pull/hold/release trajectory."),
  ("tests/patch_contact.rs", "Keep", "0.02 / 0.02", "Primitive coverage, derivative correctness and no artificial tangential force."),
  ("tests/pattern_board.rs", "Keep", "0.26 / 0.06", "Material/board space separation, mirroring, Béziers, multiselection and undo."),
  ("tests/pattern_clipboard.rs", "Keep", "<0.01 / <0.01", "Cross- and same-document ownership, seam identity, limits and transactional reject."),
  ("tests/pattern_import.rs", "Keep; share fixtures", "0.06 / 0.01", "DXF parser output to editable metric geometry, stale and invalid review, undo."),
  ("tests/pattern_markings.rs", "Keep as canonical geometry", "0.04 / 0.04", "Markings, path, allowances, physical page containment and geometry-aware split and mirror migration."),
  ("tests/pattern_print_svg.rs", "Keep", "<0.01 / 0.01", "Physical page, scale ruler, curves and artifacts without side effects on failure."),
  ("tests/persistent_pattern_measurements.rs", "Keep", "0.33 / 0.01", "Persistent landmarks, exact readouts, roundtrip and geometric rebind."),
  ("tests/persistent_pom_references.rs", "Keep", "0.01 / 0.01", "Guarded migrations of material measurements and topology references during edits."),
  ("tests/pie_resolution.rs", "Keep", "0.44 / 0.42", "Resolution metric, conservative quality and area-preserving seeded meshing."),
  ("tests/pin_authoring.rs", "Keep", "0.10 / 0.10", "Pin and hold trajectory, grouping, rejection and physical state."),
  ("tests/primitive_contact.rs", "Keep", "0.41 / 0.46", "Geometric distance, derivatives, force activation and separation."),
  ("tests/production_metrics.rs", "Keep", "<0.01 / 0.01", "Physical area/mass report and fabric aggregation independent of mesh density."),
  ("tests/reference_mesh_preparation.rs", "Keep; profile fixture", "7.33 / 8.65", "Prepared Project v1 roundtrip and actual reference solver contact; measure an earlier contact fixture before considering replacement."),
  ("tests/seam_split.rs", "Keep", "0.06 / 0.06", "Topology, ranges, same and reversed sewing, and linked refusal."),
  ("tests/session_protocol.rs", "Keep", "0.02 / 0.02", "Session transaction, framing, history, exact limits and real CLI pipes."),
  ("tests/sewing_audit.rs", "Keep", "0.01 / 0.02", "Compiler agreement and emitted CLI schema/status, including dense conflict handling."),
  ("tests/sewing_chains.rs", "Keep", "<0.01 / <0.01", "Partial and M:N seam semantics, copy/reload/undo."),
  ("tests/shader.rs", "Keep", "<0.01 / <0.01", "CPU validation of actual viewport/environment shaders and uniform layout."),
  ("tests/smooth_forest.rs", "Keep", "<0.01 / <0.01", "Derivative and dense contact forest controls, including disconnected graph factorization."),
  ("tests/solver_lab.rs", "Keep", "0.61 / 0.69", "Analytic mechanics, separation, failure atomicity and force audit."),
  ("tests/svg_import.rs", "Keep cases; share fixtures", "<0.01 / 0.01", "True-scale SVG, transforms, chord tolerance, bounded inputs and editable conversion."),
  ("tests/synchronized_cutouts.rs", "Keep", "0.01 / 0.01", "Synchronized shapes, dimensions, and atomic cross-panel edits."),
  ("tests/template_catalog.rs", "Keep", "0.03 / 0.04", "Stable catalog and provenance, validation, prepare options and current project settings."),
  ("tests/test_2d_pattern_board_proportions.rs", "Keep", "— / 0.11", "Computed native layout, CPU paints, curve geometry and hit testing."),
  ("tests/test_accordions_and_scrollbars.rs", "Prune selected cases", "— / <0.01", "Remove enum inequality and stylesheet strings. Retain or relocate FIFO semantics if the product uses them without an upstream contract."),
  ("tests/trim_model.rs", "Keep", "0.09 / 0.10", "Trim geometry and rest attachments, repeat limits, serialization and atomicity."),
  ("tests/two_sided_contact.rs", "Keep", "0.01 / 0.01", "Support and objectivity, derivative contributions and face orientation."),
  ("tests/unilateral_newton.rs", "Keep", "<0.01 / <0.01", "Release/activation, merit branch and independent path constraints."),
  ("tests/usd_scene.rs", "Keep; soften text-only cases", "<0.01 / 0.01", "Real scene geometry, normals, precision, stable IDs and backdrop theme. Preserve stage compatibility for consumers."),
  ("tests/vbd.rs", "Keep", "0.13 / 0.11", "Backward Euler, resting contact and transactional material attachment."),
  ("tests/vbd_final_diagnostics.rs", "Keep", "0.01 / 0.01", "Finite differences, final residual and non-mutating diagnostic snapshots."),
  ("tests/vbd_shader.rs", "Keep both variants", "<0.01 / 0.01", "Separate assembled portable/subgroup shaders and BVH validation; share fixture code without replacing coverage."),
  ("tests/viewport_controller.rs", "Keep", "<0.01 / —", "Public headless navigation and per-viewport input ownership."),
  ("tests/wire_quadrature.rs", "Keep", "— / <0.01", "Independent quadrature oracle and negative cycle/force controls."),
)
#catalog(integrations, [CPU / desktop s])

#pagebreak()
= Unit and native runner inventory

Counts are observed in the latest CI logs and include ignored test entries where present. Library tests share one harness, so per-module timings cannot be inferred. Its total was 0.18 seconds in CPU and 7.34 seconds in desktop. The `tests/mod.rs` and `tests/support.rs` runner files register suites or provide fixtures. They do not define additional tests.

#let units = (
  ("atelier::core_state", "Keep", "0 / 4", "Editor generation/state semantics."),
  ("atelier::css_runner::body_outline", "Keep", "0 / 2", "Projected reference mask and holes."),
  ("atelier::css_runner::input::cursor_wrap", "Keep", "0 / 1", "Synthetic pointer events and restoration."),
  ("atelier::css_runner::mesh_preparation", "Keep", "0 / 4", "Native transaction, editable fields, scope and undo."),
  ("atelier::css_runner::preferences", "Consolidate", "0 / 9", "Table-drive absent/malformed/version fallback. Keep migration, sanitization and platform paths; compare roundtrip with runner settings."),
  ("atelier::css_runner::tests::board", "Keep", "0 / 11", "Real editing gestures, transforms, mirror, dart, state, undo and hit testing."),
  ("atelier::css_runner::tests::documents", "Keep", "0 / 5", "Native Open, Save, Save As, failure atomicity and real viewport sync."),
  ("atelier::css_runner::tests::imports", "Keep", "0 / 12", "File-to-review/selection-to-commit journeys, including avatar replace and DXF/SVG."),
  ("atelier::css_runner::tests::inspector", "Keep", "0 / 1", "Selection and material property wiring."),
  ("atelier::css_runner::tests::numbers", "Keep", "0 / 4", "Native typing, drag precision, limits and Escape."),
  ("atelier::css_runner::tests::outline", "Keep", "0 / 2", "Mask visibility options and repaint rendering."),
  ("atelier::css_runner::tests::placement", "Keep", "0 / 6", "USD mesh sync and queued input ownership/history."),
  ("atelier::css_runner::tests::settings", "Keep", "0 / 5", "Wheel ownership, viewport update, restart and per-document preference scope."),
  ("atelier::css_runner::tests::sewing", "Keep", "0 / 2", "Explicit ease, paired sewing and preview/undo."),
  ("atelier::css_runner::tests::shell", "Keep; consolidate markup", "0 / 7", "Native frame, button hit bounds, camera, wireframe, shading, shadow, arrangement."),
  ("atelier::css_runner::tests::simulation", "Keep", "0 / 4", "Native simulation cadence, USD publication and 3D navigation."),
  ("atelier::perf", "Keep scope", "0 / 1", "Instrumentation behavior; retain any opt-in timing lane."),
  ("atelier::placement_gizmo", "Keep", "0 / 2", "Geometric axes and drag interactions."),
  ("atelier::view_cube", "Keep", "0 / 3", "Camera orientation, picking and visual mapping."),
  ("atelier::viewport_wireframe", "Keep", "0 / 2", "Viewport wireframe structure and style pass."),
  ("atelier::worker", "Rewrite narrow timing checks", "0 / 7", "Retain complete latest-generation, accepted-state, error and repaint contracts. Avoid coupling real worker tests to exact sleep durations."),
  ("authoring::graphic_frame_tests", "Keep", "1 / 1", "Material artwork mapping across physical garment edits."),
  ("barrier_al", "Keep", "3 / 3", "Barrier AL solver and contact feasibility."),
  ("cosserat", "Keep", "1 / 1", "Rod broad-phase support."),
  ("css_ui::browsers", "Consolidate assertions", "0 / 2", "Keep browser intents and use runtime import journeys for replacement semantics."),
  ("css_ui::compositor", "Keep", "0 / 5", "Viewport layout and input routing."),
  ("css_ui::palette", "Consolidate assertions", "0 / 4", "Keep command keys, selection and dispatch behavior. Compare full palette integration for duplicated markup."),
  ("css_ui::properties_part1", "Rewrite narrow prose", "0 / 5", "Keep metric units, field values, button availability and draft states. Remove exact instructional words unless required by UX."),
  ("css_ui::properties_part2", "Rewrite narrow prose", "0 / 4", "Keep mechanics/appearance/diagnostic distinctions and enablement; test visible reason instead of copy."),
  ("css_ui::rails", "Consolidate", "0 / 5", "Canonical component tests for individual rails and radial positioning. Keep full app dispatch in runner."),
  ("css_ui::tests", "Consolidate assertions", "0 / 8", "Keep live application stylesheet/frame behavior; drop duplicated static selector and style literals."),
  ("energy_factors", "Keep", "1 / 1", "Derivative factorization correctness."),
  ("fbx_avatar", "Keep cases", "3 / 3", "Low-level parser defenses complement independent full geometry fixtures."),
  ("fitting::coarse_sewing", "Keep", "2 / 2", "Coarse/fine accepted transfer and contact checks from #101."),
  ("fitting::tests", "Keep", "1 / 1", "Fitting unit contract distinct from garment compile and edit transactions."),
  ("garment::curves::three_point_tracking_prototype", "Archive with provenance", "12 / 12", "12 tests exercise test-only code. Preserve research evidence in a reproducible home; real measurement tests protect shipped behavior."),
  ("garment::markings", "Consolidate assertions", "6 / 6", "Keep eligibility and actual markers; move duplicated geometry cases into one fixture matrix."),
  ("gltf_avatar", "Keep cases", "4 / 4", "Resource limits and decoded payload bounds before full mesh validation."),
  ("gpu_avbd", "Keep opt-in", "0 / 9", "GPU differentiators, with CPU runnable backend-independent assertions retained."),
  ("ipc", "Keep", "2 / 2", "Contact solver mathematics and stated invariants."),
  ("issue_report::shape_tests", "Keep", "1 / 1", "Shape and packaging of support capture."),
  ("motion", "Keep", "2 / 2", "Motion model and expected values."),
  ("ogc", "Keep", "6 / 6", "Canonical pairs, incidence, potential derivatives and SIMD accuracy."),
  ("render::appearance", "Keep", "0 / 2", "Texture layout and shading/appearance invariants."),
  ("render::tests", "Keep", "0 / 17", "Render geometry, viewport passes and deliberate headless or opt-in smoke coverage."),
  ("solver_lab", "Keep", "7 / 7", "Residual, merit, reaction and algorithm verification."),
  ("src/bin/cloth-fit.rs", "Keep", "0 / 1", "CLI flag wiring and run-mode behavior."),
  ("src/bin/cloth-session.rs", "Keep", "0 / 0", "Session application entry point."),
  ("src/bin/cloth-template.rs", "Keep", "0 / 0", "Template command entry point."),
  ("src/main.rs", "Keep", "0 / 4", "Shipped editor binary behavior and opt-in native smoke."),
  ("usd_avatar", "Keep cases", "3 / 3", "USD importer guard and parsing behavior distinct from authored whole-stage tests."),
  ("usd_document", "Keep", "8 / 8", "Strict portable document/roundtrip and compatibility."),
  ("vbd", "Keep", "12 / 13", "Coloring, local steps, prediction and seam-block invariants."),
)
#catalog(units, [CPU / desktop n])
