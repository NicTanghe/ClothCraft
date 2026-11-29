# Join on Play performance report

## Reported behavior

The T-shirt used **Join on Play** on `side-right` and `side-left`. Both front
and back edges should move together toward the meeting curves while the rest
of the garment keeps simulating. Ordinary stitch forces should engage once the
full edges meet. The reported guided step took about 1,200 ms on the desktop.

## What changed

The previous implementation already assigned guide positions directly. It
spread the movement over a time-based easing curve and ran the configured
cloth solver sweeps between every pair of guide updates. The worker's step
time included both the contact check and the surrounding cloth solve.
Increasing the number of those steps increased the time spent assembling and
solving for the surrounding cloth.

The guides now take a direct stride toward the midpoint curve as soon as
playback starts. Each step proposes up to 25 mm of travel along the seam's
path, with an avatar waypoint when one is available and needed. The contact
check covers vertex–face pairs in both directions and edge–edge pairs that
involve a driven vertex. It builds conservative movement bounds directly
from feature distances and separating planes. Each seam advances within
its own bounds, with both edges sharing that advance.

The wgpu backend applies the accepted positions to the guided vertices before
the cloth step. Gravity, material forces, active stitches, and contact still
act on the surrounding cloth, with up to two solver sweeps per guided step.
The user's configured sweep count resumes when the group hands off to
ordinary stitches. A blocked seam can stop at the contact limit and reports
the reason in the Sew tab.

## Test run

The headless editor used the bundled subdivision-2 T-shirt with 2,454 cloth
vertices and the bundled mannequin with 26,756 triangles. The two side seams
started 530 mm apart. Playback used the wgpu Vulkan backend through Mesa
llvmpipe. Ordinary playback was configured for 16 solver sweeps.

| Observation | Result |
| --- | ---: |
| Guided steps to full contact on both sides | 18 |
| Simulated time to full contact | 0.075 s |
| Wall time from starting the join to full contact | 4.6 s |
| Mean guide preparation and contact check | 9.86 ms per step |
| Mean wgpu cloth step, including synchronization and readback | 208.96 ms per step |
| Mean complete guided worker step | 218.82 ms |
| First ordinary step after handoff, including GPU buffer setup | 1,644.52 ms |

Every vertex on all four guided edges moved on the first accepted step. Free
cloth gained velocity under simulation. Both seams met along their full
length to within 10 nm, and ordinary playback advanced with 16 sweeps. The
desktop library suite passed 227 tests, including the wall obstruction and
stock dress detour cases. The separate opt-in T-shirt wgpu test passed.

The timings describe software Vulkan. The workspace exposes no physical GPU.
The reported 1,200 ms step came from the user's machine. Performance on that
hardware remains to be verified.

## Reproduction

Run the opt-in T-shirt test from the repository root. It prints first-step
motion, contact at handoff, and worker phase timings.

```sh
cargo test --locked --features desktop --lib -j 2 tshirt_gpu_play_joins_both_side_seams_on_the_mannequin -- --ignored --test-threads=1 --nocapture
```

Set `CLOTHCRAFT_TEST_SOFTWARE_WGPU=1` to run that same fixture with an available
software Vulkan adapter. Leave the optional mesh and sweep overrides unset
to reproduce the settings above.
