use crate::geometry::{cross, dot, inside, length, sub, Edge, Point, Polygon};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
pub struct Row {
    name: String,
    baseline: Edge,
    // One landmark or two facing boundaries, ordered along the baseline.
    members: Vec<Option<Vec<Point>>>,
    vanishing_point: Option<Point>,
    #[serde(default)]
    parallel: bool,
    tolerance_pct: Option<f64>,
    reference: Option<Reference>,
    #[serde(default)]
    landmark_role: crate::tracks::Role,
}
#[derive(Deserialize)]
struct Reference {
    member_pair: [usize; 2],
    length: f64,
    unit: String,
}
struct Member {
    lo: f64,
    hi: f64,
    center: f64,
    bounded: bool,
}
struct Gap {
    pair: [usize; 2],
    pitch: f64,
    clear: Option<f64>,
    px: f64,
    clear_px: Option<f64>,
}

fn summary(values: &[f64], tol: Option<f64>) -> Value {
    if values.len() < 2 {
        return json!({"count":values.len(),"status":"insufficient"});
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let mid = sorted.len() / 2;
    let median = (sorted[mid] + sorted[(sorted.len() - 1) / 2]) / 2.;
    let errors: Vec<_> = values
        .iter()
        .map(|v| 100. * (v - median) / median)
        .collect();
    let max = errors.iter().copied().map(f64::abs).fold(0., f64::max);
    let status = match tol {
        None => "measured",
        Some(t) if max <= t + 1e-9 => "consistent",
        _ => "inconsistent",
    };
    json!({"count":values.len(),"status":status,"median":median,"deviation_pct":errors,"max_abs_deviation_pct":max})
}

impl Row {
    pub fn measure(
        &self,
        mode: &str,
        size: [usize; 2],
        evidence: &[u8],
        masks: &[Polygon],
        segments: &[Edge],
    ) -> Result<Value, String> {
        let [a, b] = self.baseline;
        let [w, h] = size;
        let valid = |p: Point| (0.0..w as f64).contains(&p[0]) && (0.0..h as f64).contains(&p[1]);
        let delta = sub(b, a);
        let len = length(delta);
        if !valid(a) || !valid(b) || len < 1. || self.tolerance_pct.is_some_and(|t| t < 0.) {
            return Err("invalid spacing baseline or tolerance".into());
        }
        let dir = [delta[0] / len, delta[1] / len];
        let along = |p| dot(sub(p, a), dir);
        let offset = |p| cross(sub(p, a), dir).abs();
        let mut metric = mode == "isometric" || self.parallel;
        let mut vp = None;
        if let Some(p) = self.vanishing_point {
            if mode != "perspective" || self.parallel || offset(p) > 2. {
                return Err("spacing vanishing point must lie on its receding baseline".into());
            }
            let v = along(p);
            if v >= -1. && v <= len + 1. {
                return Err("spacing baseline crosses or approaches its vanishing point".into());
            }
            vp = Some(v);
            metric = true;
        }
        // Inverse 1D perspective, scaled to unit derivative at the baseline origin.
        let rectify = |s: f64| vp.map_or(s, |v| s / (1. - s / v));
        let mut members = Vec::new();
        let scan = crate::tracks::Scan::new(a, dir, segments, masks);
        let centers: Vec<Option<f64>> = self
            .members
            .iter()
            .map(|m| {
                m.as_ref()
                    .and_then(|pts| Some((along(*pts.first()?) + along(*pts.last()?)) / 2.))
            })
            .collect();
        let mut profiles = vec![];

        let mut last = None;
        for (index, entry) in self.members.iter().enumerate() {
            let Some(points) = entry else {
                members.push(None);
                profiles.push(vec![]);
                continue;
            };
            if !(1..=2).contains(&points.len()) {
                return Err("provide one landmark or two boundaries per member".into());
            }
            let mut seen = true;
            for &p in points {
                if !valid(p) || offset(p) > 2. || along(p) < -1e-7 || along(p) > len + 1e-7 {
                    return Err("spacing landmark outside its baseline".into());
                }
                let x = (p[0].round() as usize).min(w - 1);
                let y = (p[1].round() as usize).min(h - 1);
                seen &= !masks.iter().any(|m| inside(p, m));
                if points.len() == 2 || !matches!(self.landmark_role, crate::tracks::Role::Center) {
                    seen &= evidence[y * w + x] > 0;
                }
            }
            let lo = along(points[0]);
            let hi = along(*points.last().unwrap());
            if (points.len() == 2 && hi <= lo) || last.is_some_and(|t| lo <= t) {
                return Err("spacing members must be distinct and ordered on baseline".into());
            }
            last = Some(hi);
            let center = (lo + hi) * 0.5;
            let limit = [index.checked_sub(1), index.checked_add(1)]
                .into_iter()
                .flatten()
                .filter_map(|i| centers.get(i).copied().flatten())
                .map(|v| (v - center).abs() * 0.85)
                .fold(48., f64::min);
            profiles.push(if seen {
                scan.profile(lo, hi, self.landmark_role, limit)
            } else {
                vec![]
            });
            members.push(seen.then_some(Member {
                lo,
                hi,
                center: (rectify(lo) + rectify(hi)) / 2.,
                bounded: points.len() == 2,
            }));
        }
        let template = crate::tracks::consensus(&profiles);
        let mut tracking = vec![];
        let mut unavailable = vec![];
        for (i, group) in profiles.iter().enumerate() {
            let profile = template.and_then(|t| group.iter().find(|p| p.agrees(t)));
            let accepted = profile.is_some();
            let reason = if accepted {
                "matched"
            } else if group.is_empty() {
                "no_supported_pair"
            } else {
                "row_profile_mismatch"
            };
            tracking.push(json!({"member":i,"accepted":accepted,"reason":reason,"profile":profile.map(|p|p.evidence())}));
            if !accepted {
                members[i] = None;
                unavailable.push(i);
            }
        }
        let mut scale = 1.;
        let mut unit = if vp.is_some() {
            "rectified_relative"
        } else {
            "px"
        };
        let mut calibration_missing = false;
        if let Some(r) = &self.reference {
            if !metric || r.length <= 0. || r.unit.is_empty() {
                return Err("invalid spacing reference".into());
            }
            let [i, j] = r.member_pair;
            if i >= j || j >= members.len() {
                return Err("invalid reference member pair".into());
            }
            if let (Some(first), Some(last)) = (&members[i], &members[j]) {
                scale = r.length / (last.center - first.center);
                if !scale.is_finite() || scale <= 0. || !(scale * rectify(len)).is_finite() {
                    return Err("spacing scale outside numeric range".into());
                }
                unit = &r.unit;
            } else {
                calibration_missing = true;
            }
        }
        let covered: Vec<_> = crate::geometry::intervals(a, delta, masks)
            .into_iter()
            .filter(|part| part.2)
            .map(|(start, end, _)| (start * len, end * len))
            .collect();
        let mut gaps = vec![];
        let mut obscured = vec![];
        for (i, pair) in members.windows(2).enumerate() {
            if let [Some(left), Some(right)] = pair {
                if covered
                    .iter()
                    .any(|&(start, end)| end > left.hi && start < right.lo)
                {
                    obscured.push([i, i + 1]);
                    continue;
                }
                let bounded = left.bounded && right.bounded;
                gaps.push(Gap {
                    pair: [i, i + 1],
                    pitch: (right.center - left.center) * scale,
                    clear: bounded.then(|| (rectify(right.lo) - rectify(left.hi)) * scale),
                    px: (right.lo + right.hi - left.lo - left.hi) / 2.,
                    clear_px: bounded.then_some(right.lo - left.hi),
                });
            }
        }
        let intervals: Vec<_> = gaps
            .iter()
            .map(|g| {
                json!({"members":g.pair,"center_px":g.px,
            "clear_px":g.clear_px,"center":g.pitch,"clear":g.clear})
            })
            .collect();
        let mut report = json!({"name":self.name,"intervals":intervals,"unit":unit,"unavailable_members":unavailable,"obscured_pairs":obscured});
        report["member_tracking"] = json!(tracking);
        if calibration_missing {
            report["calibration"] = json!("reference unavailable");
        }
        if metric {
            report["center_spacing"] = summary(
                &gaps.iter().map(|g| g.pitch).collect::<Vec<_>>(),
                self.tolerance_pct,
            );
            report["clear_spacing"] = summary(
                &gaps.iter().filter_map(|g| g.clear).collect::<Vec<_>>(),
                self.tolerance_pct,
            );
        } else {
            report["status"] = json!("projected_only");
        }
        Ok(report)
    }
}
