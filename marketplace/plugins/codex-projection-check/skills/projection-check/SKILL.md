---
name: projection-check
description: Measure repeated patterns on round vessels and spacing in railings, windows and grids, isometric axes, perspective vanishing points and foreground occlusion in an image. Measure projected edge lengths and silhouette coverage using visible structural edges and annotated foreground polygons.
metadata:
  short-description: Measure projection geometry and occlusion
  version: "0.9.1"
  author: "gaze9999"
  repository: "https://github.com/gaze9999/codex-toolkit"
---

# Projection check

Run the bundled [Rust CLI](cli/Cargo.toml) from this Skill directory with `cargo run --quiet --locked --release --manifest-path cli/Cargo.toml -- MODE IMAGE [OPTIONS]`. Source builds require Rust/Cargo 1.89 or later, a C++ compiler, Clang with libclang, and native OpenCV 4 or 5 with `imgcodecs`, `imgproc` and `photo`. Make OpenCV discoverable through pkg-config or another supported method in the [OpenCV Rust setup guide](https://github.com/twistedfall/opencv-rust/blob/v0.102.0/INSTALL.md). Set `CARGO_TARGET_DIR` to a writable build cache for a read-only Skill directory. Run an existing `projection-check` binary directly with the same arguments when available. Keep source images unchanged.

Existing automation may continue to call `python scripts/projection.py MODE IMAGE [OPTIONS]`. That compatibility command forwards arguments to the locked Rust CLI and uses only the Python standard library.

1. Inspect the displayed image. Use one target object and one depth ordering per scene. Select the requested projection. When unspecified, check both plausible hypotheses and retain ambiguity. Run `detect IMAGE` for candidates and display-oriented pixel dimensions. The origin is top left. Match candidates to distinct physical edges on the image. Ignore decorative lines and both borders of the same stroke.
2. Build a temporary scene JSON using the format below. Group edges that represent one physical direction in 3D. Mark only foreground contours known to cover this target. Split scenes where depth order changes. For an edge crossing a mask, extend its endpoints only as far as the full extent is supported by visible continuation, a reference or known geometry. Check every retained visible portion against the image. Exclude an inferred-only direction from the fit. If an endpoint or depth order is ambiguous, measure alternative supported extents separately or report it as unknown.
3. Run `isometric IMAGE --scene SCENE.json` or replace `isometric` with `perspective`. Default angular tolerance is 3 degrees. Use `--tolerance DEG` for an explicitly chosen tolerance. Report evidence per family and localized exceptions. The JSON status applies to the annotated edges.
4. Report visible and occluded projected lengths separately, with the assumed extent and mask source. A silhouette is the full projected target outline, including inferred portions. Supply it only when supportable. Area uses inclusive raster pixels and the union of foreground masks. Describe geometric uncertainty separately from numerical precision. Absolute 3D depth or physical dimensions require calibration.

Scene example for a perspective family receding toward (100, 20), on an image at least 181 by 151 pixels:

```json
{
  "families": [{"name":"depth","kind":"finite","edges":[[[20,140],[60,80]],[[100,140],[100,80]],[[180,140],[140,80]]]}],
  "occluders": [[[80,90],[120,90],[120,110],[80,110]]],
  "silhouette": [[20,80],[180,80],[180,150],[20,150]]
}
```

Use simple non-self-intersecting polygons. Occluders and the optional silhouette apply to this target only. Omit silhouette when only edges are known. An empty mask list means the selected target has no annotated foreground coverage. Diagnostic edge intervals are normalized from endpoint 0 to endpoint 1, with a boolean marking occlusion. All exposed spans contribute to one physical edge. The supported length must total at least 8 px and cover at least 65% of its visible length within 3 px of Canny evidence. Foreground contours are suppressed. Read visible_spans for individual support, supported_px for combined evidence, and weight_px for the contrast-weighted contribution. Soft or low-contrast boundaries can leave insufficient evidence. Length and area measurements remain conditional on the supplied contours.

For isometric geometry, provide three distinct parallel families and at least two separated visible lines per family. The three undirected axes should be 60 degrees apart, including after rotation. Direction checks cannot establish equal foreshortening without known equal real-world lengths. For perspective, mark each family as finite (converging) or parallel (vanishing point at infinity). Supply at least three independent lines per finite family. Check one, two or three converging families as the composition requires. Distinct physical directions should have distinct vanishing points. Nearly parallel observations leave a finite point unresolved. Inspect the fitted points, angular residuals and unmeasured directions before describing the scene as a whole.

Line candidate extraction uses the OpenCV detector illustrated in its [upstream sample](https://github.com/opencv/opencv/blob/4.x/samples/cpp/lsd_lines.cpp).

For a parallel scene with measured ground axes, add optional `"ground_axes_deg":[54.05,161.43]` to an isometric scene. Supply angles counter-clockwise from horizontal in display coordinates. The core matches all three observed families to these two axes and vertical within the requested tolerance. Omit this field for the original 60-degree gap test.

## MCP tools

`projection-check mcp --root ABSOLUTE_DIR` serves the same analysis over MCP stdio. From source, run `cargo run --quiet --locked --release --manifest-path cli/Cargo.toml -- mcp --root ABSOLUTE_DIR`. Prefer a prebuilt binary in client configuration, since a first source build can outlast a client's startup timeout. The root is the only directory tools read from. Select a project or image directory; the filesystem root and home directory are refused.

| Tool | Arguments | Structured result |
| --- | --- | --- |
| `projection_detect` | `image` | CLI `detect` JSON: `mode`, `size`, `candidates` |
| `projection_measure` | `image`, `mode` (`isometric`, `perspective` or `surface`), exactly one of `scene` (inline object) or `scene_file` (JSON path), optional `tolerance` (default 3, between 0 and 30 exclusive), `boundary_px` (0–32), `refine` | CLI JSON for that mode |

```json
{"image":"photo.png","mode":"perspective","scene":{"families":[{"name":"depth","kind":"finite","edges":[[[20,140],[60,80]],[[100,140],[100,80]],[[180,140],[140,80]]]}]}}
```

Paths are relative to the root or absolute inside it. Symlinks and `..` are resolved before the containment check. The server reads regular files through the opened file handle. On Unix it pins the root directory and opens each resolved component without following symlinks. On Windows it verifies the final path of the opened file before reading. Coordinates, scene format and measurement rules match the CLI sections here. Tools additionally reject unknown arguments and unknown scene fields, which the CLI ignores in scene files.

Each call accepts an image file up to 32 MiB. The MCP process loads OpenCV with a 40 million pixel limit checked before allocation of the decoded raster. The scene allows up to 256 KiB, 4096 numbers, 256 entries per array, 16 `families`, 32 `spacing` rows and 16 `surface_bands`. Results are limited to 2 MiB. One protocol message is limited to 1 MiB, and exceeding it ends the session. Calls are analyzed one at a time. Cancelling a call that is already running does not interrupt its analysis. Input and analysis failures return `isError: true` with a text reason. For an oversized `detect` result, use a smaller or cropped copy and keep its coordinates distinct from the original's.

## Detailed analysis

- Enable `--refine` to locate a fractional-pixel contrast centroid across the annotated line at each usable sample and fit a direction through the exposed fragments. Inspect the signed angular adjustment and transverse RMS residual in pixels. Strong neighboring contours can pull the fit. Compare the overlay geometry against the image when interpreting small errors.
- For each isometric family, optionally provide `"reference":{"edge":0,"length":2.0}` identifying one edge and its known 3D length in common units. The report compares full annotated projected lengths per unit across the three supported references. Set top-level `scale_tolerance_pct` only when an acceptance tolerance is known. Spread is the largest scale minus the smallest, expressed as a percentage of the smallest.
- For finite perspective families with four or more lines, the core compares leave-one-out consensus fits. Inspect each edge index, angular error and inlier flag. An outlier still fails the overall consistency check. Sensitivity summarizes how far the fitted vanishing point moves when one inlier is removed, with counts of finite refits. This measures dependence on the selected lines. It does not estimate a statistical confidence interval.
- With a known silhouette, use `--boundary-px N` (1–32) for uncertainty in the foreground contour. The reported area range shrinks and expands the union of foreground masks by N pixels while holding the target silhouette fixed. Report N and both bounds. For uncertainty in the target silhouette, measure each supported outline separately.

## Spacing of repeated features

Trace a straight baseline across the same row of posts, windows, tiles or other repeated features. Use the same height or physical cross-section throughout. For a grid, measure rows and columns separately. Add a scene-level `spacing` array. A spacing-only scene may omit `families`. Read the row results under `spacing`; top-level status describes projection families.

```json
{"spacing":[{"name":"window bays","baseline":[[10,90],[240,90]],"members":[[[20,90],[40,90]],[[70,90],[90,90]],[[120,90],[140,90]],[[170,90],[190,90]]],"tolerance_pct":3}]}
```

- Order members from the baseline start. Give both boundaries to measure center pitch and clear opening between the facing edges. For one-point entries set row-level `landmark_role` to `center` (default), `leading`, or `trailing`. Leading and trailing follow the baseline direction. Use the same role throughout. For a flat post mark its center or explicitly mark both boundaries. Report one-sided landmark pitch by its actual role. The two-boundary form always matches both annotated boundaries.

The helper traces both signed sides through the baseline using visible line segments. They must be nearly parallel, have opposite contrast transitions and overlap along at least 10 transverse pixels, including at least 2 on either side of the crossing. Matching row members share approximate direction and contrast order; for single marks their inferred widths must also be comparable. Inspect `member_tracking` for accepted side endpoints and rejected members. Measurements retain the supplied landmark positions. A profile match corroborates local geometry; use the image to identify the actual object class. Curved, very short, interrupted or weak edges may leave a valid member unmeasured.
- Put `null` at a missing or hidden member. Unsupported landmarks break adjacency. The helper also withholds intervals crossed by a foreground mask because another member could be hidden there. Inspect `unavailable_members` and `obscured_pairs`; only a separate visible baseline can establish those intervals.
- Isometric rows use image-plane scale. For a receding perspective row, supply its independently supported `vanishing_point` on the extended baseline (for example from the matching finite family in an earlier run). Rectification is one-dimensional and applies only to this collinear row. For a direction known to remain parallel in the image, supply `"parallel":true`. Otherwise report projected pixels only.
- The interval fields `center_px` and `clear_px` are image-plane measurements. The corresponding `center` and `clear` use the reported unit. For bounded members in perspective, the corrected center is the midpoint of the two rectified boundaries. To calibrate along this row, add e.g. `"reference":{"member_pair":[0,2],"length":1.5,"unit":"m"}` for the known distance between those member centers or matching landmarks.
- Uniformity needs at least two measured intervals. Pitch and clear gap have separate medians and signed deviations. Review each interval's zero-based member indices. When supplied, `tolerance_pct` bounds the largest absolute deviation from the median. Report the denominator and excluded pairs alongside any verdict.

## Repeated decoration on a round vessel

Run `surface IMAGE --scene SCENE.json` for an upright vessel with an approximately circular cross-section viewed nearly level under weak perspective. Select one visible horizontal band and mark the same local feature in successive motifs. Use a separate band at each height. Enter the actual left and right silhouette at two or more heights spanning the band, in increasing y order. Keep at least 16 image rows above and below the marks when possible. Document any uncertainty about the outline, section shape or camera angle.

```json
{"surface_bands":[{"name":"painted band","y":100,"contours":[[80,38,242],[120,42,238]],"ridge":"bright","profile_half_width":8,"marks":[[85,100],[115,100],[145,100],null,[205,100]]}]}
```

Choose a reproducible landmark. Use `bright` or `dark` for the center of a stroke. Use `falling` or `rising` for a darkening or brightening transition from left to right. Select one polarity and profile half-width for the whole band. Half-width is 3–32 equivalent surface pixels, default 8. It should reach the neighboring material on each side of a stroke. Put null at an absent or unknown repeat. Supply foreground masks as scene-level occluders.

The Rust core linearly interpolates the local silhouette, searches up to 3 image pixels around each mark, and follows its normalized transverse intensity profile vertically on an angular grid. A track needs evidence on both sides of the selected row and at least 13 samples. Adjacent tracks must have matching signed profiles; masked or unsupported gaps remain unresolved. Inspect the returned paths and pair_checks on the image to verify that the tracked features belong to corresponding motifs. This checks local features, not whole-object identity.

For a section with image center c and radius R, each refined landmark has angle asin((x-c)/R). Report image_px, arc_deg and arc_px_equivalent (R times the angular difference in radians). Surface pixel equivalents use the center's image scale. Physical arc length needs an independently known section radius. Significant tilt, asymmetric profiles, strong perspective and features near the silhouette limit this model. Surface status measured means at least one accepted interval. Inspect each band's interval count before assessing repetition.

For mirror review the image helper unwraps a two-dimensional tile around each traced member. By default it samples 48% of the median measured surface pitch on each side of the landmark and above and below it. Supply band-level `motif_half_height_px` (4–256 image pixels) to enclose taller motifs, with contour samples covering the height. Inspect that the chosen tile includes the turns and ends. Directional detail is compared both directly and after horizontal reflection. A suspected mirror requires two agreeing reference motifs and stronger evidence for reflection than for direct agreement. An isolated, symmetric, cropped or occluded feature may not yield an orientation decision. Read `motif_checks` before interpreting an unflagged interval.

Each measured interval keeps its raw angle and a `flags` list. A suspected missing repeat requires a pitch ratio of 1.75–2.25 against a majority cluster of at least two other unflagged-by-mirror intervals within 15% of their median. An intentional double-width interval can raise the same warning. Use `regular_intervals` for measured pairs with neither warning; this alone does not confirm motif identity. A known null or occluded mark continues to interrupt the measurement.

Surface tracking estimates noise on unmasked pixels. When both isolated black and white impulses occupy at least 0.5% each, they are replaced by local medians before tracking. For estimated Gaussian noise of 35 or higher on the 8-bit scale, tracking uses a non-local means image and direction review smooths the unwrapped high-frequency patch by one sample. At moderate noise (8 to below 35), Gaussian filtering applies only to direction review. Filter neighborhoods that reach an occluder retain raw tracking pixels and are excluded from Gaussian-filtered direction review. Arc geometry, missing-repeat ratios and the two-peer mirror criteria retain their existing definitions. A measurable pitch alone cannot establish orientation.

For unresolved handedness on hand-painted repeats, the helper compares the coarse shape of registered, locally scaled tiles around supplied marks. At least three nearby cells must favor reflection, spanning both sides of the mark. Two references must also agree directly, with trace support at two of the three landmarks (candidate and reference pair). A `registered_shape` warning can identify a reflected motif even when the center trace itself is interrupted. Its tile does not supply a new distance measurement. Inspect the marked cell and its reference motifs before reporting a defect.

For unresolved shapes under strong Gaussian noise, the final direction check samples the original grayscale data before non-local denoising. Interleaved pixel subsets are reconstructed separately and compared at the same landmark. A repeatable coarse shape can support orientation where no continuous trace survives. Registration is bounded by local image pitch; bilateral peer coverage and direct agreement between reference cells remain required. Inspect a `split_sample_shape` warning at the supplied mark, even if no adjacent interval was measured. This path supplies no inferred measurements.
