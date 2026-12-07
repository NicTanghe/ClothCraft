# Avatar sizing

Select **Size Avatar** above the 3D viewport. The editor pauses playback and
opens a live fitting preview. The bundled mannequin has anchors
for all measurements. Imported bodies start with empty anchor slots.

Select a measurement and an anchor, then select **Place / Move Anchor** and
click the source body shown during placement. Orbit the view to reach the rear or side. For the
floor anchors, click the floor beneath the foot. For circumference, place
the points at the same height around the torso, starting at the front
centre and proceeding through avatar left, back and right. The default hips
ring is 22 cm below the natural waist. Back and front length share the waist
ring anchors, and arm length shares the shoulder tips.

On the bundled mannequin the bust markers pass through the fullest part
of the front bust. The underbust markers sit just below it, and the natural
waist markers sit at the waist crease. On an imported avatar, place those
three rings separately. For cup fitting, place the front bust anchors
above the band and keep both rings level.

Type a target in centimetres or drag the arrows beside it up or down. The
avatar updates as you edit. Shift makes the drag coarser, Ctrl makes it finer,
and Escape restores the value from before the drag. If a target is incomplete
or the fit fails, the preview keeps the last valid shape.

You can select a chart row under **Adult**, **Children** or **Shoe** and
select **Use size**. A blank field clears that measurement's target.
Shoe rows set heel-to-toe length. Open **Bra** to set the band and cup
together. Enter or drag **Band (cm)** to 80 and select **A** in the European
starter chart to get **80A**. Bands use measured centimetres. Cup choices
use the selected chart's labels. You can also edit **Added bust (cm)**
directly. The panel shows underbust, total bust and the added amount live.
The bundled starter charts use +7 cm for AA, +10 cm for A, and +14 cm for B.
Changing the band keeps the cup increment. Cup fitting adds front bust
depth and, from B upwards, some width within the front bust. The band, back
and shoulders stay in place during cup changes. Clear
**Added bust** to edit the full **Bust / Chest** target directly.
Children's presets also set stature, which scales the source around its
floor before local adjustments.

**Apply** installs the fitted body as the visible avatar and cloth collider,
resets the drape to the detailed mesh, clears coarse sewing checkpoints, and
checks panel placement against the new body. **Cancel** discards the draft.
The values describe horizontal tape polygons, straight
point distances, and shoulder–elbow–wrist paths in the source pose.

## Size charts

ClothCraft bundles ten charts. Europe, United Kingdom and Ireland,
North America, Latin America, Africa, Middle East, East Asia, South Asia,
Southeast Asia, and Oceania each include adult, children, shoe, and cup
rows for bra sizing. The charts share editable starter body dimensions. Where a region
uses several labelling conventions, choose a row by bust circumference,
child stature, foot length, or bust-to-underbust difference. The European
starter chart includes EU 34–48, children 104–164 cm, shoes EU 25–48, and
cups AA–G. The UK and North American charts also include example shoe
labels. Choose the size chart for the intended garment or individual.

The examples use the sizing labels shown in these reference charts. [ASOS dress conversions](https://www.asos.com/au/discover/size-charts/women/dresses/) · [adidas heel-to-toe shoe chart](https://www.adidas.com/us/help/size_charts/women-shoes) · [Wacoal cup labels](https://wacoal-america.com/pages/size-charts)

In **Settings → Avatar size chart**, select any bundled chart. Select
**Export…** for an editable JSON example. Change its name and values and
select **Load…** to add it or replace a chart with the same name. The editor
stores charts and the current selection in preferences. Measurement names
and size categories are listed in the exported starter file. Bra presets
use the existing `cup` category in chart JSON. A Bra row can also provide
an `underbust` target to set both parts of a size together.

## Deformation and USD

The editor re-evaluates every fit from the source mesh. Active tape paths
set anchor displacements. A compact Wendland C2 radial basis interpolates
those displacements in the surrounding region. The band and hips hold the
natural waist adjustment in place, and the waist anchors hold their position
during a band adjustment. Bra sizing wraps a taut horizontal tape around
the torso mesh at each ring's height. It measures the outside of the mesh
section across concavities. During cup changes, the mesh edges intersecting
the underbust tape are held in place. Cup shaping is fitted after the torso
and uses a smooth mask derived from the bust and band rings. The mask fades
to zero at the sides, back, band and upper chest. The height profile spreads
the projection above and below the tape line for a rounder side silhouette.
The solver rejects
overlapping controls and targets that produce severe compression or a
negative local volume at mesh vertices. The current model sizes a static
mesh in its existing pose. Sampled local checks can miss distant surface
intersections.

Save and Save As write the source mesh and its anchor positions to a
content-addressed USDA sidecar. The garment layer references the sidecar
under `/World/Avatar` and authors the fitted mesh points and fitted anchor
positions there. ClothCraft stores the editable targets and source
coordinates with the project so the fit can be reopened and refined.
Earlier sizing projects keep their saved fit until you apply a new sizing
draft. Opening a draft updates the bundled mannequin's original bust ring
when all of its markers still match the old defaults. Manually positioned
markers are preserved. Earlier projects with paired bust and underbust
targets carry their difference forward as the Cup target when it falls in
the supported range.
