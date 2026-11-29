#let teal = rgb("#15635B")
#let ink = rgb("#20313A")
#let muted = rgb("#52646B")
#let pale = rgb("#EAF4F1")
#let rule = rgb("#C8D9D5")

#set document(
  title: "Join on Play in ClothCraft",
  description: "Direct edge movement, local cloth smoothing, and validation",
)
#set page(
  paper: "a4",
  margin: (x: 21mm, top: 24mm, bottom: 22mm),
  header: [
    #set text(size: 8pt, fill: muted)
    #text(fill: teal, weight: "bold")[CLOTHCRAFT]
    #h(1fr)
    SEWING AND SIMULATION
    #v(2mm)
    #line(length: 100%, stroke: 0.55pt + rule)
  ],
  footer: [
    #line(length: 100%, stroke: 0.55pt + rule)
    #v(1.5mm)
    #set text(size: 8pt, fill: muted)
    Join on Play · 29 November 2026
    #h(1fr)
    #context counter(page).display("1")
  ],
)
#set text(font: ("Noto Sans", "DejaVu Sans"), size: 10.1pt, fill: ink, lang: "en")
#set par(leading: 0.62em, spacing: 0.8em)
#show heading: set text(fill: teal, size: 12pt)
#show heading: set block(above: 1.05em, below: 0.55em)
#show link: set text(fill: teal)

#text(font: "Libertinus Serif", size: 32pt, weight: "bold")[Join on Play]
#v(0.5mm)
#text(size: 11pt, fill: muted)[Direct edge movement and local cloth smoothing]
#v(3mm)

Both sides of a guided seam travel toward their common midpoint curve while
the surrounding cloth keeps simulating. Seams with separate vertices can
start together. The T-shirt fixture enables this mode on both side seams.

= How the edges move

An earlier version spread the guide motion over a timed easing curve and
ran the configured cloth solve between guide updates. A guided step on the
user’s desktop was reported at approximately 1,200 ms. The worker step time
covers the guide checks and the surrounding cloth solve.

The guides propose direct position changes of up to 7.5 mm per step.
Contact checks around the driven vertices bound each seam’s advance. Both
edges share that advance. A sideways waypoint can route the edge motion
around the avatar. The selected solver runs up to two sweeps during the
join. The configured sweep count resumes at handoff to the stitch forces.

= Smoothing near the seam

During guided steps, each free cloth vertex within two mesh edges of a guide
blends its incoming velocity with nearby free neighbors on the same mesh.
The blend enters the solver’s inertial prediction, so contact, stretch,
bending, and other active stitches still act through the normal solver.
The guides apply their prescribed positions and authored pins hold their
positions. Cloth outside the two-ring neighborhood keeps its input velocity.

The weights use the smaller mass for each pair and split that exchange by
the larger of the two vertex degrees in the smoothing region. Pair
contributions are equal and opposite in momentum, and each vertex’s total
blend weight is at most 35%. An isolated velocity spike spreads across
nearby free vertices and loses kinetic energy. The GPU uses the same
weights through a resident table read by the wgpu prediction shader. The
blend ends at handoff.

= Tuning the join speed

Edit `GUIDE_STRIDE_M` in `src/fitting/seam_placement.rs` and rebuild.
The default `0.0075` means a proposed maximum of 7.5 mm per simulation step.
For a gentler approach, `0.004` proposes up to 4 mm. Actual movement can
be shorter where contact limits the path. At a fixed timestep, changing
the stride changes how far the edge can travel on each step.
#link("https://github.com/NicTanghe/ClothCraft/blob/codex/seam-preparation/src/fitting/seam_placement.rs#L16")[Join stride in source]

#pagebreak()

= Test setup and results

The headless editor used the bundled subdivision-2 T-shirt with 2,454 cloth
vertices and the MakeHuman mannequin with 26,756 triangles. The side seams
started 530 mm apart. wgpu ran through Mesa llvmpipe software Vulkan.
The editor was configured for 16 ordinary solver sweeps. The table shows the repeat run with the shader cache warmed and the earlier 25 mm stride.

#table(
  columns: (2.8fr, 1fr),
  align: (left, right),
  inset: (x: 8pt, y: 5pt),
  stroke: 0.45pt + rule,
  fill: (_, row) => if row == 0 { pale },
  table.header([Direct movement and smoothing], [Software Vulkan]),
  [Guided steps to contact on both sides], [18],
  [Simulated time to full contact], [0.075 s],
  [Wall time to full contact], [4.3 s],
  [Guide preparation and contact checks, mean per step], [10.82 ms],
  [wgpu cloth step and snapshot, mean per step], [188.31 ms],
)

Every vertex on the four guided edges moved on the first accepted step.
The surrounding cloth gained velocity, both side seams reached full-length
contact, and the first ordinary step used the configured 16 sweeps.
The local smoothing test verifies propagation to nearby free vertices,
lower kinetic energy for an isolated velocity spike, and conservation of
linear momentum. The same test checks the guided vertex and the separate
panel retain their incoming velocities. The desktop library suite passed
228 tests.

An earlier direct-movement run before this smoothing update reached
contact in 18 steps and 4.6 seconds of wall time on software Vulkan.
Guide preparation and contact checks averaged 9.86 ms per step, and the
surrounding cloth solve averaged 208.96 ms. The first ordinary step took
1,644.52 ms including GPU buffer setup. The first run after changing the shader
took 14.7 seconds to reach contact. These are separate software runs.
Hardware performance remains to be verified.

= Reproduction

Run the opt-in test from the repository root.

```sh
cargo test --locked --features desktop --lib -j 2 \
  tshirt_gpu_play_joins_both_side_seams_on_the_mannequin \
  -- --ignored --test-threads=1 --nocapture
```

Set
`CLOTHCRAFT_TEST_SOFTWARE_WGPU=1` when using an available software Vulkan
adapter. Leave the optional mesh and sweep overrides unset to use the
bundled fixture’s mesh and sweep settings. The historical times above also used the earlier stride.

#link("https://github.com/NicTanghe/ClothCraft/pull/96")[ClothCraft PR 96]

#pagebreak()

= Startup lift and stretching in the saved project

The follow-up opened the supplied T-shirt USD in the desktop editor with
its matching MakeHuman avatar. The saved setup drives both shoulders and
both side seams with Join on Play. The four sleeve seams use Solver Pull
and start 530 mm apart. The comparison runs used the saved 60 Hz timestep,
the current 7.5 mm guide stride, and Mesa llvmpipe software Vulkan.

Easing in the sleeve stitches over ten accepted steps reduced the largest
upward displacement at step ten from 7.1 to 6.4 mm. It increased the longest
triangle edge relative to its initial length from 11.4 to 12.4 times at the
same step. The trial was discarded.

The guides can advance 7.5 mm per step. The GPU free-cloth solver can
propose at most 0.75 mm per sweep in this save, with two sweeps per guided
step. Widening that proposal radius reduced early edge stretch, but the
largest upward displacement grew to 23.1 mm by step ten. The left shoulder
still had a 107 mm gap after one simulated second. The solver later
rejected a step at its collision clearance. That trial was discarded.

An upward-only cap eased off over the first ten accepted guided steps.
It reduced the largest upward displacement at step four from 3.4 mm to
0.5 mm. At 0.583 seconds the capped run had risen 31.0 mm, compared with
19.2 mm in the baseline. The largest rise among neckline boundary vertices was 18.1 mm
under the cap and 2.3 mm in the baseline. The cap delayed
the lift and introduced more movement later in the join.

Four guided GPU sweeps reduced the maximum edge-length ratio at 0.583 s
from 40.3 to 29.7. At the same time, the maximum neckline rise increased
from 2.3 to 5.0 mm and the left shoulder gap increased from 5.0 to 39.9 mm.
The baseline shoulder was closed at 0.600 s. The four-sweep trial still
had a 17.6 mm gap at 0.650 s. At 1.850 s, the neckline rise reached
47.5 mm and the guided batch was still active.

The tests record the largest upward displacement from the saved start
pose and the largest triangle edge length divided by that edge's start
length. The neckline measurement uses vertices on the pattern's neck
boundaries. These measurements describe sampled editor snapshots.
The startup trials were kept out of the solver.


#pagebreak()

= Interleaved guide motion and the handoff to GPU playback

The next comparison used the same saved project, guides, and mannequin.
The baseline finished all four guide joins at 0.750 s. The maximum
sideways neckline displacement from its starting pose was 12.3 mm at
handoff and 37.1 mm after three ordinary steps, at 0.800 s. The solver
went from two guided sweeps to sixteen ordinary sweeps in that interval.

Dividing each frame into two collision-checked guide moves with a cloth
solve after each move reduced the worst edge-length ratio at 0.600 s
from 40.5 to 31.7. All four seams met sooner, at 0.683 s. At 0.800 s,
neckline rise reached 26.0 mm and sideways displacement reached 57.6 mm,
compared with 6.7 mm and 37.1 mm in the baseline.

A separate test restored the full GPU sweep budget gradually after the
guides released. Playback started with two sweeps and added one per
accepted step until it reached sixteen. At 0.800 s that reduced maximum
sideways movement from 37.1 to 14.0 mm. At 1.050 s, neckline rise was still
lower at 25.8 mm versus 38.1 mm, but sideways displacement grew to
106.1 mm versus 68.1 mm. The sweep ramp delayed the sideways movement.

A third test capped the initial Solver Pull force for each stitch sample.
The GPU used the smaller of the actual three-dimensional gap and a
3 mm gap to compute the force at the start of each step. It then held
that effective stiffness through the step, including the line search.
This left completed guided stitches at full strength.

Applying the cap throughout the guided approach and ordinary playback
closed the four guided seams at 0.600 s. At 0.300 s after the handoff,
maximum neckline rise dropped from 38.1 to 26.6 mm and sideways movement
dropped from 68.1 to 40.5 mm. The largest upward movement anywhere on the
garment increased from 69.0 to 103.5 mm.


The fix applies that cap only after the guides release. All four seams still
met at 0.750 s. At 1.050 s, maximum neckline rise fell from 38.1 to
31.8 mm and sideways movement fell from 68.1 to 55.8 mm. The largest upward
movement on the garment fell from 69.0 to 62.0 mm. At 1.250 s, neckline
rise was 39.9 mm versus 45.8 mm and sideways movement was 54.9 mm versus
64.3 mm. The tracked left shoulder and both side seams stayed closed,
and the editor continued without a solver error through 1.250 s.
Some folds remained. These measurements cover the startup transient on
software Vulkan.
