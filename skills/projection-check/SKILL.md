---
name: projection-check
description: Check isometric axes, perspective vanishing points and foreground occlusion in an image. Measure projected edge lengths and silhouette coverage using visible structural edges and annotated foreground polygons.
metadata:
  short-description: Measure projection geometry and occlusion
  version: "0.1.1"
  author: "gaze9999"
  repository: "https://github.com/gaze9999/codex-toolkit"
---

# Projection check

Use Python 3 with [requirements.txt](requirements.txt) in a compatible environment. Run the bundled [measurement helper](scripts/projection.py) from this Skill directory. Keep source images unchanged.

1. Inspect the displayed image. Use one target object and one depth ordering per scene. Select the requested projection. When unspecified, check both plausible hypotheses and retain ambiguity. Run `python scripts/projection.py detect IMAGE` for candidates and display-oriented pixel dimensions. The origin is top left. Match candidates to distinct physical edges on the image. Ignore decorative lines and both borders of the same stroke.
2. Build a temporary scene JSON using the format below. Group edges that represent one physical direction in 3D. Mark only foreground contours known to cover this target. Split scenes where depth order changes. For an edge crossing a mask, extend its endpoints only as far as the full extent is supported by visible continuation, a reference or known geometry. Check every retained visible portion against the image. Exclude an inferred-only direction from the fit. If an endpoint or depth order is ambiguous, measure alternative supported extents separately or report it as unknown.
3. Run `python scripts/projection.py isometric IMAGE --scene SCENE.json` or replace `isometric` with `perspective`. Default angular tolerance is 3 degrees. Use `--tolerance DEG` for an explicitly chosen tolerance. Report evidence per family and localized exceptions. The JSON status applies to the annotated edges.
4. Report visible and occluded projected lengths separately, with the assumed extent and mask source. A silhouette is the full projected target outline, including inferred portions. Supply it only when supportable. Area uses inclusive raster pixels and the union of foreground masks. Describe geometric uncertainty separately from numerical precision. Absolute 3D depth or physical dimensions require calibration.

Scene example for a perspective family receding toward (100, 20), on an image at least 181 by 151 pixels:

```json
{
  "families": [{"name":"depth","kind":"finite","edges":[[[20,140],[60,80]],[[100,140],[100,80]],[[180,140],[140,80]]]}],
  "occluders": [[[80,90],[120,90],[120,110],[80,110]]],
  "silhouette": [[20,80],[180,80],[180,150],[20,150]]
}
```

Use simple non-self-intersecting polygons. Occluders and the optional silhouette apply to this target only. Omit silhouette when only edges are known. An empty mask list means the selected target has no annotated foreground coverage. Diagnostic edge intervals are normalized from endpoint 0 to endpoint 1, with a boolean marking occlusion. The longest exposed span of each edge must be at least 8 px and have at least 65% of sampled points within 3 px of a Canny edge to support a direction. Soft or low-contrast boundaries can leave insufficient evidence. Length and area measurements remain conditional on the supplied contours.

For isometric geometry, provide three distinct parallel families and at least two separated visible lines per family. The three undirected axes should be 60 degrees apart, including after rotation. Direction checks cannot establish equal foreshortening without known equal real-world lengths. For perspective, mark each family as finite (converging) or parallel (vanishing point at infinity). Supply at least three independent lines per finite family. Check one, two or three converging families as the composition requires. Distinct physical directions should have distinct vanishing points. Nearly parallel observations leave a finite point unresolved. Inspect the fitted points, angular residuals and unmeasured directions before describing the scene as a whole.

Line candidate extraction uses the OpenCV detector illustrated in its [upstream sample](https://github.com/opencv/opencv/blob/4.x/samples/cpp/lsd_lines.cpp).
