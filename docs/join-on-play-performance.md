# Join on Play performance

[Read the PDF report](reports/join-on-play-performance.pdf) · [Edit the Typst source](reports/join-on-play-performance.typ)

The report covers direct edge motion, local velocity smoothing in the
surrounding cloth, the T-shirt validation, and the saved-project startup
comparison on software Vulkan.
The join stride is set by [`GUIDE_STRIDE_M`](../src/fitting/seam_placement.rs#L16).
The default of `0.0075` permits up to 7.5 mm of proposed travel per simulation
step. Contact can shorten each movement.

Build the report with Typst 0.15.1 from the repository root.

```sh
typst compile docs/reports/join-on-play-performance.typ
```
