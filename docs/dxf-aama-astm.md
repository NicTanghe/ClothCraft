# DXF-AAMA and DXF-ASTM pattern exchange

## Import

Choose **File → Import DXF…** or **Assets & Pieces → Import → DXF**. The importer
recognizes apparel blocks with outline geometry on layer 1. The review shows the
detected dialect, physical scale, piece names and dimensions, cutting quantities,
material labels, and conversion notes. Plain drawings use the [generic outline
importer](pattern-import.md) in the same picker.

Select the pieces, a ClothCraft fabric, and a mesh spacing. Acknowledge the
listed conversions and click **Add panels**. The file's `Units:` text or
`$INSUNITS` supplies the scale. When the scale is missing, enter millimetres per
DXF unit and update the preview. Changing either the scale or the chord tolerance
requires reviewing the preview again. The imported block geometry respects
position, rotation, scaling, and mirroring before being normalized into panel
coordinates. Apply appends one unsewn panel per selected block in one undo step.

## Export

Choose **File → Export as DXF…**. The options dialog offers the dialect (AAMA or
ASTM), units (millimetres or inches), a garment size label, all or selected pieces,
and each piece's as-drawn and mirrored cutting quantities. The quantities go into
`Quantity: R,L` metadata. The export writes one block per panel and uses the
editable rest geometry. **Save DXF…** opens the destination picker.

Both output dialects use text DXF R12 (`AC1009`). ASTM writes the D6673 version
marker and declares the ASTM notch layers. ClothCraft's slit and V notches use
layer 4 in either dialect. Curves are sampled using the 0.25 mm export tolerance.

| Layer | Contents |
| --- | --- |
| 1 | Cut contour and piece-system text. The cut contour uses stored seam allowances when present. |
| 2, 3 | Turn and curve points. |
| 4 | Slit and V notch marks. |
| 7, 8 | Grain axis and internal lines. Buttonholes appear as open internal lines along the slit. |
| 13 | Drill points and button centres. |
| 11, 14 | Cutouts and separate sew outlines. |

## Conversion limits

- Import uses the sew outline when provided and recovers per-boundary allowances
  from the cut outline. It reports irregular allowances or marks it cannot map.
  If no sew outline is present, the cut line becomes the editable outline.
- ASTM T, castle, check, and U notches import as slits. Notches on an internal
  cutout rim, closed internal lines, and fold lines are reported when they
  cannot be represented. Cutout rims on layer 11 are retained as holes.
- Layer 13 points import as editable drill marks. A layer 13 circle also supplies
  its diameter. Buttons and buttonholes use the same workshop geometry as
  FashionCraft. ClothCraft adds optional DXF extended data to preserve their
  identity and size through its own round trip, including sized drill marks.
  Readers that discard extended data still receive drill points and slit lines.
  On reimport, ordinary layer 8 paths stay internal lines and untagged layer 13
  points stay drill marks. Marks remain drafting annotations.
- Source size, cutting quantity, material labels, and annotations are available
  for review. Garment grading, rule files, and assembly seams require separate
  handling. Repeated insertions of a block are reported and imported once.
- Import accepts text DXF with UTF-8 or Windows-1252 encoding. Binary DXF and
  UTF-16 are rejected. Text written by the exporter is 7-bit ASCII. AAMA/ASTM
  compatibility covers the layers and entities above. Vendor-specific extensions
  may produce conversion notes.

The reader, writer, and handmade test drawings are adapted from
[FashionCraft `52be71ab`](https://github.com/opopina/fashioncraft/commit/52be71ab403de352a88f642a49a7a746f28b014a)
under the MIT license. The pinned source's format notes document the public
references for its AAMA and D6673 conventions. ClothCraft uses its native
cssimpler review, exporter, and history integration.

The layer 13 button centre and layer 8 buttonhole conventions also follow
[FashionCraft `c887aff`](https://github.com/opopina/fashioncraft/tree/c887aff0a2c466b3915298526c13c6a0b0a9ab26/docs/dxf-aama-astm.md).
