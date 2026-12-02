# Avatar sizing

Select **Size Avatar** above the 3D viewport. The editor pauses playback and
shows the source body for anchor placement. The bundled mannequin has anchors
for all measurements. Imported bodies start with empty anchor slots.

Select a measurement and an anchor, then select **Place / Move Anchor** and
click the source body. Orbit the view to reach the rear or side. For the
floor anchors, click the floor beneath the foot. For circumference, place
the points at the same height around the torso, starting at the front
centre and proceeding through avatar left, back and right. The default hips
ring is 22 cm below the natural waist. Back and front length share the waist
ring anchors, and arm length shares the shoulder tips.

Enter targets in centimetres or select a chart row under **Adult**,
**Children**, **Shoe** or **Cup** and select **Use size**. A blank field clears
that measurement's target. Shoe rows set heel-to-toe length. Cup rows add
the chart's bust-to-underbust difference to the current band measurement.
Choose the band through the Underbust target. Children's presets also set
stature, which scales the source around its floor before local adjustments.

**Apply** installs the fitted body as the visible avatar and cloth collider,
resets the drape, and checks panel placement against the new body. **Cancel**
discards the draft. The values describe horizontal tape polygons, straight
point distances, and shoulder–elbow–wrist paths in the source pose.

## Size charts

The **European starter** chart provides example adult EU 34–48, children
104–164 cm, shoe EU 25–48, and cup AA–G rows. These tables are starting
estimates. Choose the size chart for the intended garment or individual.

In **Settings → Avatar size chart**, select **Export…** for an editable
JSON example. Change its name and values and select **Load…** to add it
or replace a chart with the same name. Select the chart name to cycle loaded
charts. The editor stores charts and the current selection in preferences.
This accommodates regional, brand and custom charts. Measurement names and
size categories are listed in the exported starter file.

## Deformation and USD

The editor re-evaluates every fit from the source mesh. Active tape paths
set anchor displacements. A compact Wendland C2 radial basis interpolates
those displacements in the surrounding region. The solver rejects
overlapping controls and targets that produce severe compression or a
negative local volume at mesh vertices. The current model sizes a static
mesh in its existing pose. Sampled local checks can miss distant surface
intersections.

Save and Save As write the source mesh and its anchor positions to a
content-addressed USDA sidecar. The garment layer references the sidecar
under `/World/Avatar` and authors the fitted mesh points and fitted anchor
positions there. ClothCraft stores the editable targets and source
coordinates with the project so the fit can be reopened and refined.
