"""Measure annotated projected edges and foreground occlusion in image pixels."""
import argparse
import json
import os
import subprocess
from pathlib import Path


def points(value, count, size):
    array = np.asarray(value, dtype=float)
    if array.ndim != 2 or array.shape[1] != 2 or len(array) < count:
        raise ValueError("Invalid point list")
    if not np.isfinite(array).all() or (array < 0).any() or (array >= size).any():
        raise ValueError("Coordinates must be inside the image")
    return array


def raster(polygons, size):
    mask = np.zeros(tuple(size[::-1]), np.uint8)
    for polygon in polygons:
        contour = points(polygon, 3, size)
        cv2.fillPoly(mask, [np.rint(contour).astype(np.int32)], 1)
    return mask


def segments(gray):
    lines = cv2.createLineSegmentDetector().detect(gray)[0]
    if lines is None:
        return []
    edges = lines.reshape(-1, 2, 2)
    return edges[np.linalg.norm(edges[:, 1] - edges[:, 0], axis=1) >= 8].tolist()


def motif_patch(gray, foreground, spec, band, mark, half_pitch, smooth=False, shape=False):
    """Unwrap one repeat, including the area beyond the short landmark trace."""
    height, width = gray.shape
    half_height = spec.get("motif_half_height_px", half_pitch)
    if not isinstance(half_height, (int, float)) or not 4 <= half_height <= 256:
        raise ValueError("motif_half_height_px must be between 4 and 256")
    ys = np.linspace(mark[1] - half_height, mark[1] + half_height, 65)
    if ys[0] < 0 or ys[-1] > height - 1:
        return None
    levels, left, right = np.asarray(spec["contours"], dtype=float).T
    # Extend the end slope only a short distance beyond the supplied contour samples.
    if ys[0] < levels[0] - half_height or ys[-1] > levels[-1] + half_height:
        return None
    def boundary(xs):
        interp = np.interp(ys, levels, xs)
        for i, j, selected in [(0, 1, ys < levels[0]), (-1, -2, ys > levels[-1])]:
            interp[selected] = xs[i] + (ys[selected] - levels[i]) * (xs[j]-xs[i])/(levels[j]-levels[i])
        return interp
    lo, hi = boundary(left), boundary(right)
    if np.any(hi <= lo):
        return None
    radius = band["radius_px"]
    theta = np.arcsin((mark[0]-band["center_x"])/radius)
    angles = theta + np.linspace(-half_pitch, half_pitch, 65)/radius
    if np.max(np.abs(angles)) >= 1.50:
        return None
    x = ((lo+hi)[:,None] + (hi-lo)[:,None]*np.sin(angles))/2
    if x.min() < 0 or x.max() > width-1:
        return None
    mx = x.astype("float32")
    my = np.broadcast_to(ys[:,None], x.shape).astype("float32")
    if np.any(cv2.remap(foreground, mx, my, cv2.INTER_NEAREST)):
        return None
    tile = cv2.remap(gray, mx, my, cv2.INTER_LINEAR).astype("float32")
    if shape:
        return cv2.GaussianBlur(tile, (0, 0), 2) - cv2.GaussianBlur(tile, (0, 0), 16)
    high = tile - cv2.GaussianBlur(tile, (0, 0), 3)
    if smooth:
        high = cv2.GaussianBlur(high, (0, 0), 1)
    norm = np.linalg.norm(high)
    return high/norm if norm > 65*2 else None


def noise_sigma(gray, foreground):
    # This second difference suppresses smooth shading. For Gaussian noise
    # median(abs(response)) is 0.67449 times the kernel norm (6) times sigma.
    kernel = np.array([[1, -2, 1], [-2, 4, -2], [1, -2, 1]], np.float32)
    response = cv2.filter2D(gray, cv2.CV_32F, kernel)
    valid = cv2.dilate(foreground, np.ones((3, 3), np.uint8))[1:-1, 1:-1] == 0
    samples = response[1:-1, 1:-1][valid]
    return float(np.median(np.abs(samples))) / 4.04694 if samples.size else 0


def gaussian_filter(gray, foreground, sigma):
    filtered = cv2.fastNlMeansDenoising(gray, None, min(1.1*sigma, 55), 7, 21)
    excluded = cv2.dilate(foreground, np.ones((27, 27), np.uint8))
    # Keep raw pixels near an occluder so its contents cannot feed a visible track.
    np.copyto(filtered, gray, where=excluded != 0)
    return filtered, excluded


def surface_images(gray, foreground):
    valid = cv2.dilate(foreground, np.ones((3, 3), np.uint8)) == 0
    count = np.count_nonzero(valid)
    if not count:
        return gray, gray, foreground, False
    median = cv2.medianBlur(gray, 3)
    pepper = valid & (gray == 0) & (median > 35)
    salt = valid & (gray == 255) & (median < 220)
    if min(np.count_nonzero(salt), np.count_nonzero(pepper)) >= 0.005 * count:
        # Repair isolated extreme pixels, retaining edges and all other samples.
        gray = np.where(salt | pepper, median, gray)
    sigma = noise_sigma(gray, foreground)
    if sigma < 8:
        return gray, gray, foreground, False
    direction, excluded = gaussian_filter(gray, foreground, sigma)
    strong_noise = sigma >= 35
    return (direction if strong_noise else gray), direction, excluded, strong_noise


def shape_scores(first, second, margin=5):
    # Smooth surface texture and register small offsets caused by hand painting.
    def score(template):
        return float(cv2.matchTemplate(second, template[margin:-margin, margin:-margin],
                                       cv2.TM_CCOEFF_NORMED).max())
    return score(first), score(np.ascontiguousarray(first[:, ::-1]))


def shape_patches(gray, foreground, spec, band):
    marks = spec["marks"]
    radius = band["radius_px"]
    angles = [None if p is None else np.arcsin((p[0]-band["center_x"])/radius) for p in marks]
    patches = []
    for i, a in enumerate(angles):
        neighbours = [angles[j] for j in (i-1, i+1) if 0 <= j < len(angles) and angles[j] is not None]
        patch = None
        if a is not None and neighbours:
            # Use each cell's local scale. The annotated center remains available
            # even when reflection interrupts the signed one-dimensional trace.
            half = float(np.clip(min(abs(a-v) for v in neighbours)*radius*0.46, 6, 96))
            patch = motif_patch(gray, foreground, spec, band, marks[i], half, shape=True)
            if patch is not None:
                if np.std(patch) < 4:
                    patch = None
        patches.append(patch)
    return patches

def shape_consensus(patches, supported, i, margin=5):
    p = patches[i]
    if p is None:
        return []
    peers = []
    direct_votes = 0
    for j in range(max(0, i-3), min(len(patches), i+4)):
        if j == i or patches[j] is None:
            continue
        direct, flipped = shape_scores(p, patches[j], margin)
        if direct >= 0.60 and direct > flipped:
            direct_votes += 1
        if flipped >= 0.60 and flipped-direct >= 0.15:
            peers.append(j)
    if len(peers) < 3 or len(peers) <= direct_votes or not min(peers) < i < max(peers):
        return []
    # Require agreement between references and independent trace support at
    # two of the three landmarks (candidate and two reference cells).
    for n, j in enumerate(peers):
        for k in peers[n+1:]:
            if sum(bool(supported[v]) for v in (i, j, k)) < 2:
                continue
            direct, flipped = shape_scores(patches[j], patches[k], margin)
            if direct >= 0.65 and direct-flipped >= 0.12:
                return peers
    return []


def split_shape_review(raw, excluded, spec, band, candidates):
    # Reconstruct two views from disjoint pixels. A painted feature should
    # persist in both; uncorrelated sensor noise should not.
    parity = (np.arange(raw.shape[0])[:, None] % 2 != np.arange(raw.shape[1]) % 2)
    views = []
    for selected in (parity, ~parity):
        weight = selected.astype(np.float32)
        intensity = cv2.GaussianBlur(raw * weight, (0, 0), 1.6)
        density = cv2.GaussianBlur(weight, (0, 0), 1.6)
        views.append(shape_patches(intensity / density, excluded, spec, band))

    supported = []
    for index, (a, b) in enumerate(zip(*views)):
        reliable = False
        if a is not None and b is not None:
            norm = np.linalg.norm(a) * np.linalg.norm(b)
            reliable = norm > 0 and np.sum(a*b)/norm >= 0.65
        supported.append(reliable or band["tracks"][index] is not None)
    shape_image = cv2.GaussianBlur(raw, (0, 0), 1.6)
    patches = shape_patches(shape_image, excluded, spec, band)
    for i in candidates:
        if not supported[i]:
            continue
        # Cap the search at a few source pixels on wider painted repeats.
        mark = spec["marks"][i]
        neighbours = [m for m in spec["marks"][max(0,i-1):i+2] if m is not None and m != mark]
        pitch = min((abs(m[0]-mark[0]) for m in neighbours), default=1)
        margin = int(np.clip(round(160/max(pitch,1)), 5, 8))
        peers = shape_consensus(patches, supported, i, margin=margin)
        if peers:
            yield i, peers


def review_motifs(gray, foreground, spec, band, smooth=False, raw=None):
    gaps = band["intervals"]
    spans = [g["arc_px_equivalent"] for g in gaps]
    mirrors = set()
    checks = []
    if len(spans) >= 2:
        half_pitch = float(np.clip(np.median(spans)*0.48, 6, 96))
        patches = [motif_patch(gray, foreground, spec, band, t["anchor"], half_pitch, smooth)
                   if t else None for t in band["tracks"]]
        # Removing the shared symmetric stem gives handed bends and endpoints a vote.
        handed = []
        for patch in patches:
            asym = None if patch is None else patch - patch[:, ::-1]
            norm = 0 if asym is None else np.linalg.norm(asym)
            handed.append(asym/norm if norm >= 0.30 else None)
        for i, p in enumerate(patches):
            if p is None:
                checks.append(dict(member=i, status="insufficient"))
                continue
            peers = []
            direct_peers = []
            for j, q in enumerate(patches):
                if j == i or q is None:
                    continue
                direct = float(np.sum(p*q))
                flipped = float(np.sum(p[:, ::-1]*q))
                orientation = (float(np.sum(handed[i]*handed[j]))
                               if handed[i] is not None and handed[j] is not None else None)
                if direct >= 0.75 and direct >= flipped:
                    direct_peers.append(j)
                if orientation is not None and orientation <= -0.65 and flipped >= 0.80 and flipped-direct >= 0.12:
                    peers.append(j)
            # Two independent normal repeats must corroborate each other's shape.
            agreeing = {a for a in peers for b in peers
                        if a != b and np.sum(patches[a]*patches[b]) >= 0.75}
            if len(agreeing) >= 2 and len(agreeing) > len(direct_peers):
                mirrors.add(i)
            checks.append(dict(member=i, status="suspected_mirror" if i in mirrors else
                               "consistent" if direct_peers else "inconclusive",
                               direct_peers=direct_peers, mirror_peers=sorted(agreeing)))
    else:
        checks = [dict(member=i,status="insufficient") for i in range(len(band["tracks"]))]
    unresolved = [i for i, c in enumerate(checks) if c["status"] in ("insufficient", "inconclusive")]
    if unresolved and sum(t is not None for t in band["tracks"]) >= 2:
        patches = shape_patches(gray, foreground, spec, band)
        for i in unresolved:
            check = checks[i]
            peers = shape_consensus(patches, band["tracks"], i)
            if peers:
                mirrors.add(i)
                check.update(status="suspected_mirror", method="registered_shape",
                             mirror_peers=peers)
    pending = [i for i in unresolved if i not in mirrors]
    if smooth and pending and raw is not None:
        for i, peers in split_shape_review(raw, foreground, spec, band, pending):
            mirrors.add(i)
            checks[i].update(status="suspected_mirror", method="split_sample_shape",
                             mirror_peers=peers)
    band["motif_checks"] = checks
    for g in gaps:
        g["flags"] = ["suspected_mirror"] if mirrors.intersection(g["members"]) else []
    eligible = [g for g in gaps if not g["flags"]]
    for g in eligible:
        others = [p["arc_deg"] for p in eligible if p is not g]
        if len(others) < 2:
            continue
        median = float(np.median(others))
        peers = [s for s in others if abs(s/median-1) <= 0.15]
        if len(peers) < 2 or 2*len(peers) <= len(others):
            continue
        reference = float(np.median(peers))
        ratio = g["arc_deg"]/reference
        g.update(reference_arc_deg=reference, pitch_ratio=ratio)
        if 1.75 <= ratio <= 2.25:
            g["flags"].append("suspected_missing_repeat")
    band["regular_intervals"] = [g["members"] for g in gaps if not g["flags"]]


def analyze(scene, gray, mode, tolerance, boundary, refine):
    size = np.array(gray.shape[::-1])
    foreground = raster(scene.get("occluders", []), size)
    outlines = cv2.Canny(gray, 40, 120)
    # Drop boundaries introduced by the foreground itself before scoring nearby pixels.
    outlines[cv2.dilate(foreground, np.ones((3, 3), np.uint8)) != 0] = 0
    gx = cv2.Sobel(gray, cv2.CV_32F, 1, 0)
    gy = cv2.Sobel(gray, cv2.CV_32F, 0, 1)
    strength = np.minimum(cv2.magnitude(gx, gy), 255).astype(np.uint8)
    strength[outlines == 0] = 0
    yy, xx = np.ogrid[-3:4, -3:4]
    evidence = cv2.dilate(strength, (xx*xx + yy*yy <= 9).astype(np.uint8))
    evidence[foreground != 0] = 0
    request = dict(scene=scene, mode=mode, tolerance=tolerance, size=size.tolist())
    manifest = Path(__file__).resolve().parents[1] / "cli" / "Cargo.toml"
    request["refine"] = refine
    if scene.get("spacing"):
        request["segments"] = segments(gray)
    cache = Path(os.environ.get("XDG_CACHE_HOME", Path.home() / ".cache"))
    target = os.environ.get("CARGO_TARGET_DIR", str(cache / "projection-check" / "cargo"))
    command = ["cargo", "run", "--quiet", "--locked", "--release", "--manifest-path",
               str(manifest), "--target-dir", target]
    payload = json.dumps(request).encode() + b"\n" + evidence.tobytes()
    if refine:
        payload += strength.tobytes()
    if scene.get("surface_bands"):
        tracking, direction, excluded, smooth = surface_images(gray, foreground)
        payload += tracking.tobytes()
    result = subprocess.run(command, input=payload, stdout=subprocess.PIPE, check=True)
    report = json.loads(result.stdout)
    bands = report.get("surface_bands", [])
    for spec, band in zip(scene.get("surface_bands", []), bands):
        review_motifs(direction, excluded, spec, band, smooth, raw=gray)
    if "silhouette" in scene:
        target = raster([scene["silhouette"]], size)
        total = int(target.sum())
        hidden = int((foreground & target).sum())
        area = dict(total_px2=total, visible_px2=total-hidden, hidden_px2=hidden,
                    hidden_fraction=hidden/total)
        if boundary:
            kernel = cv2.getStructuringElement(cv2.MORPH_ELLIPSE, (2*boundary+1,)*2)
            inner = cv2.erode(foreground, kernel, borderType=cv2.BORDER_CONSTANT, borderValue=0)
            outer = cv2.dilate(foreground, kernel)
            area["boundary_px"] = boundary
            area["hidden_fraction_range"] = [int((target & m).sum())/total for m in (inner, outer)]
        report["area"] = area
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=["detect", "isometric", "perspective", "surface"])
    parser.add_argument("image", type=Path)
    parser.add_argument("--scene", type=Path, help="Target edges and foreground polygons (JSON)")
    parser.add_argument("--tolerance", type=float, default=3, help="Angular tolerance in degrees")
    parser.add_argument("--boundary-px", type=int, default=0,
                        help="Foreground boundary uncertainty radius for area (0 to 32 px)")
    parser.add_argument("--refine", action="store_true",
                        help="Fit edge directions to local contrast positions across all exposed spans")
    args = parser.parse_args()
    if not 0 <= args.boundary_px <= 32:
        parser.error("--boundary-px must be between 0 and 32")
    global cv2, np
    import cv2
    import numpy as np
    try:
        gray = cv2.imread(str(args.image), cv2.IMREAD_GRAYSCALE)
        if gray is None:
            raise ValueError("Image could not be decoded")
        size = np.array(gray.shape[::-1])
        if args.mode == "detect":
            result = dict(candidates=segments(gray))
        else:
            if args.scene is None or not 0 < args.tolerance < 30:
                raise ValueError("Supply --scene and a tolerance between 0 and 30 degrees")
            scene = json.loads(args.scene.read_text(encoding="utf-8"))
            result = analyze(scene, gray, args.mode, args.tolerance, args.boundary_px, args.refine)
        print(json.dumps(dict(mode=args.mode, size=size.tolist(), **result), allow_nan=False))
    except (ValueError, KeyError, TypeError, OSError, subprocess.CalledProcessError, cv2.error) as exc:
        parser.exit(2, f"Projection check failed: {exc}\n")


if __name__ == "__main__":
    main()
