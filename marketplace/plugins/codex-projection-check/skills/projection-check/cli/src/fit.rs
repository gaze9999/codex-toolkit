use crate::geometry::{cross, dot, length, sub, Point, Sample};
use serde_json::{json, Value};

fn angle(p: Point) -> f64 {
    p[1].atan2(p[0]).to_degrees().rem_euclid(180.)
}
fn error(a: f64, b: f64) -> f64 {
    ((a - b + 90.).rem_euclid(180.) - 90.).abs()
}
fn residual(s: &Sample, vp: Point) -> f64 {
    error(angle(s.dir), angle(sub(vp, s.center)))
}
fn solve(lines: &[&Sample]) -> Option<Point> {
    let (mut a, mut b, mut c, mut x, mut y) = (0., 0., 0., 0., 0.);
    for s in lines {
        let [nx, ny] = [-s.dir[1], s.dir[0]];
        let offset = dot([nx, ny], s.center);
        a += s.weight * nx * nx;
        b += s.weight * nx * ny;
        c += s.weight * ny * ny;
        x += s.weight * nx * offset;
        y += s.weight * ny * offset;
    }
    let det = a * c - b * b;
    (det > (a + c).powi(2) * 1e-12).then(|| [(c * x - b * y) / det, (a * y - b * x) / det])
}

pub fn fit(samples: &[Sample], finite: bool, tol: f64) -> Value {
    let mut lines: Vec<&Sample> = vec![];
    // Keep the strongest observation when multiple annotations trace the same line.
    let mut ranked: Vec<_> = samples.iter().collect();
    ranked.sort_by(|a, b| b.weight.total_cmp(&a.weight));
    for s in ranked {
        if !lines.iter().any(|p| {
            cross(p.dir, s.dir).abs() < 1f64.to_radians().sin()
                && cross(sub(s.center, p.center), p.dir).abs() < 3.
        }) {
            lines.push(s);
        }
    }
    let n = lines.len();
    let mut report = json!({"usable":n,"status":"insufficient"});
    if n < if finite { 3 } else { 2 } {
        return report;
    }
    let (mut x, mut y) = (0., 0.);
    for s in &lines {
        let a = 2. * angle(s.dir).to_radians();
        x += s.weight * a.cos();
        y += s.weight * a.sin();
    }
    let axis = (y.atan2(x).to_degrees() / 2.).rem_euclid(180.);
    report["axis_deg"] = json!(axis);
    let mut vp = None;
    if finite {
        if lines.iter().all(|s| error(angle(s.dir), axis) <= tol) {
            report["reason"] = json!("nearly parallel");
            return report;
        }
        vp = solve(&lines);
        // Compare consensus candidates from leave-one-out fits. Every observation
        // still contributes to the verdict, including rejected outliers.
        if n >= 4 {
            let mut best = (0, f64::INFINITY);
            for omit in 0..=n {
                let subset: Vec<_> = lines
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != omit)
                    .map(|(_, s)| *s)
                    .collect();
                if let Some(p) = solve(&subset) {
                    let inliers: Vec<_> = lines
                        .iter()
                        .copied()
                        .filter(|s| residual(s, p) <= tol)
                        .collect();
                    let loss: f64 = inliers.iter().map(|s| residual(s, p).powi(2)).sum();
                    if inliers.len() >= 3
                        && (inliers.len() > best.0 || inliers.len() == best.0 && loss < best.1)
                    {
                        if let Some(refined) = solve(&inliers) {
                            vp = Some(refined);
                            best = (inliers.len(), loss);
                        }
                    }
                }
            }
        }
        let Some(p) = vp else {
            report["reason"] = json!("unstable fit");
            return report;
        };
        if lines.iter().any(|s| length(sub(p, s.center)) < 1.) {
            report["reason"] = json!("unstable sightline");
            return report;
        }
        report["vanishing_point"] = json!(p);
        let inliers: Vec<_> = lines
            .iter()
            .copied()
            .filter(|s| residual(s, p) <= tol)
            .collect();
        if inliers.len() >= 3 {
            let mut shifts = vec![];
            for omit in 0..inliers.len() {
                let subset: Vec<_> = inliers
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != omit)
                    .map(|(_, s)| *s)
                    .collect();
                if let Some(other) = solve(&subset) {
                    shifts.push(length(sub(other, p)));
                }
            }
            report["sensitivity"] = json!({"finite_refits":shifts.len(),"total_refits":inliers.len(),
                                         "max_shift_px":shifts.into_iter().reduce(f64::max)});
        }
    }
    let mut max: f64 = 0.;
    let mut details = vec![];
    for s in &lines {
        let e = vp.map_or_else(|| error(angle(s.dir), axis), |p| residual(s, p));
        max = max.max(e);
        details.push(json!({"edge":s.index,"error_deg":e,"inlier":e<=tol,"weight_px":s.weight}));
    }
    report["residuals"] = json!(details);
    report["max_error_deg"] = json!(max);
    report["status"] = json!(if max <= tol {
        "consistent"
    } else {
        "inconsistent"
    });
    report
}
