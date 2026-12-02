"""Measure annotated projected edges and foreground occlusion in image pixels."""
import argparse
import json
import math
from pathlib import Path


def points(value, count, size):
    array = np.asarray(value, dtype=float)
    if array.ndim != 2 or array.shape[1] != 2 or len(array) < count:
        raise ValueError("Invalid point list")
    if not np.isfinite(array).all() or (array < 0).any() or (array >= size).any():
        raise ValueError("Coordinates must be inside the image")
    return array


def cross(a, b):
    return a[0] * b[1] - a[1] * b[0]


def split_edge(start, end, masks):
    delta = end - start
    cuts = {0., 1.}
    for mask in masks:
        for a, b in zip(mask, np.roll(mask, -1, axis=0)):
            side = b - a
            det = cross(delta, side)
            if abs(det) < 1e-9:
                if abs(cross(a - start, delta)) < 1e-8:
                    for vertex in (a, b):
                        t = float((vertex - start) @ delta / (delta @ delta))
                        if 0 < t < 1:
                            cuts.add(t)
                continue
            t = cross(a - start, side) / det
            u = cross(a - start, delta) / det
            if 0 < t < 1 and 0 <= u <= 1:
                cuts.add(float(t))
    intervals = []
    ordered = sorted(cuts)
    for lo, hi in zip(ordered, ordered[1:]):
        mid = tuple(map(float, start + delta * ((lo + hi) / 2)))
        hidden = any(cv2.pointPolygonTest(m, mid, False) >= 0 for m in masks)
        if intervals and intervals[-1][2] == hidden:
            intervals[-1][1] = hi
        else:
            intervals.append([lo, hi, hidden])
    return intervals


def measure(edge, masks, size, distance):
    ends = points(edge, 2, size)
    if len(ends) != 2:
        raise ValueError("An edge needs two endpoints")
    start, end = ends
    delta = end - start
    length = float(np.linalg.norm(delta))
    if length == 0:
        raise ValueError("Zero length edge")
    intervals = split_edge(start, end, masks)
    visible = [(b-a, a, b) for a, b, hidden in intervals if not hidden]
    seen = sum(span for span, _, _ in visible)
    result = dict(endpoints=ends.tolist(), visible_px=seen * length,
                  hidden_px=(1-seen) * length, hidden_fraction=1-seen,
                  intervals=intervals)
    sample = None
    if visible:
        span, a, b = max(visible)
        count = max(2, math.ceil(span * length))
        positions = start + np.linspace(a, b, count)[:, None] * delta
        pixels = np.rint(positions).astype(int).clip(0, size-1)
        support = float((distance[pixels[:, 1], pixels[:, 0]] <= 3).mean())
        result["visible_span_support"] = support
        if span * length >= 8 and support >= 0.65:
            sample = (start + delta * ((a+b)/2), delta/length)
    return result, sample


def angles(directions):
    return np.degrees(np.arctan2(directions[:, 1], directions[:, 0])) % 180


def error(angle, target):
    return abs((angle - target + 90) % 180 - 90)


def fit(samples, mode, tolerance):
    required = 3 if mode == "finite" else 2
    if len(samples) < required:
        return dict(status="insufficient", usable=len(samples))
    centers, directions = map(np.asarray, zip(*samples))
    bearings = angles(directions)
    mean = np.exp(2j * np.radians(bearings)).mean()
    axis = float(np.degrees(np.angle(mean)) / 2 % 180)
    normals = np.column_stack((-directions[:, 1], directions[:, 0]))
    offsets = (normals * centers).sum(axis=1)
    result = dict(axis_deg=axis, usable=len(samples))
    if mode == "finite":
        if max(error(bearings, axis)) <= tolerance:
            return dict(**result, status="insufficient", reason="nearly parallel")
        vp = np.linalg.lstsq(normals, offsets, rcond=None)[0]
        rays = vp - centers
        if np.any(np.linalg.norm(rays, axis=1) < 1):
            return dict(**result, status="insufficient", reason="unstable sightline")
        residual = error(bearings, angles(rays))
        result["vanishing_point"] = vp.tolist()
    else:
        residual = error(bearings, axis)
    maximum = float(max(residual))
    return dict(**result, max_error_deg=maximum,
                status="consistent" if maximum <= tolerance else "inconsistent")


def analyze(scene, gray, mode, tolerance):
    size = np.array(gray.shape[::-1])
    outlines = cv2.Canny(gray, 40, 120)
    distance = cv2.distanceTransform(255 - outlines, cv2.DIST_L2, 3)
    masks = [points(poly, 3, size).astype(np.float32) for poly in scene.get("occluders", [])]
    report = {}
    if "silhouette" in scene:
        shape = (int(size[1]), int(size[0]))
        target = np.zeros(shape, np.uint8)
        front = np.zeros_like(target)
        outline = points(scene["silhouette"], 3, size)
        cv2.fillPoly(target, [np.rint(outline).astype(np.int32)], 1)
        for mask in masks:
            cv2.fillPoly(front, [np.rint(mask).astype(np.int32)], 1)
        total, hidden = int(target.sum()), int((target & front).sum())
        report["area"] = dict(total_px2=total, hidden_px2=hidden,
                              visible_px2=total-hidden, hidden_fraction=hidden/total)
    families = []
    for group in scene["families"]:
        kind = "parallel" if mode == "isometric" else group["kind"]
        if kind not in ("parallel", "finite"):
            raise ValueError("Expected parallel or finite")
        edges, samples = [], []
        for edge in group["edges"]:
            result, sample = measure(edge, masks, size, distance)
            edges.append(result)
            if sample is not None:
                center, direction = sample
                # Separate fragments or opposite borders of one stroke give one constraint.
                repeated = any(abs(cross(direction, old_dir)) < math.sin(math.radians(1))
                               and abs(cross(center - old_center, old_dir)) < 3
                               for old_center, old_dir in samples)
                if not repeated:
                    samples.append(sample)
        families.append(dict(name=group["name"], kind=kind, edges=edges,
                             **fit(samples, kind, tolerance)))
    states = [f["status"] for f in families]
    if mode == "isometric":
        if len(families) != 3:
            states.append("insufficient")
        elif all("axis_deg" in f for f in families):
            axes = sorted(f["axis_deg"] for f in families)
            gaps = np.diff([*axes, axes[0]+180])
            report["axis_gaps_deg"] = gaps.tolist()
            if max(abs(gaps-60)) > tolerance:
                states.append("inconsistent")
    elif not any(f["kind"] == "finite" for f in families):
        states.append("insufficient")
    else:
        finite = [f["vanishing_point"] for f in families if "vanishing_point" in f]
        for index, point in enumerate(finite):
            if any(math.dist(point, other) <= 1 for other in finite[:index]):
                report["warning"] = "Distinct direction families share a vanishing point"
                states.append("inconsistent")
                break
    report["families"] = families
    report["status"] = ("inconsistent" if "inconsistent" in states else
                        "insufficient" if "insufficient" in states else "consistent")
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=["detect", "isometric", "perspective"])
    parser.add_argument("image", type=Path)
    parser.add_argument("--scene", type=Path, help="Target edges and foreground polygons (JSON)")
    parser.add_argument("--tolerance", type=float, default=3, help="Angular tolerance in degrees")
    args = parser.parse_args()
    global cv2, np
    import cv2
    import numpy as np
    try:
        gray = cv2.imread(str(args.image), cv2.IMREAD_GRAYSCALE)
        if gray is None:
            raise ValueError("Image could not be decoded")
        size = np.array(gray.shape[::-1])
        if args.mode == "detect":
            lines = cv2.createLineSegmentDetector().detect(gray)[0]
            segments = [] if lines is None else lines.reshape(-1, 2, 2)
            candidates = [s.tolist() for s in segments if np.linalg.norm(s[1]-s[0]) >= 8]
            result = dict(candidates=candidates)
        else:
            if args.scene is None or not 0 < args.tolerance < 30:
                raise ValueError("Supply --scene and a tolerance between 0 and 30 degrees")
            scene = json.loads(args.scene.read_text(encoding="utf-8"))
            result = analyze(scene, gray, args.mode, args.tolerance)
        print(json.dumps(dict(mode=args.mode, size=size.tolist(), **result), allow_nan=False))
    except (ValueError, KeyError, TypeError, OSError, cv2.error) as exc:
        parser.exit(2, f"Projection check failed: {exc}\n")


if __name__ == "__main__":
    main()
