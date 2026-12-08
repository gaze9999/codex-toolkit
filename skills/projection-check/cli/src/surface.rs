//! Follow annotated motifs on the visible half of a locally circular surface.
use crate::geometry::{inside, intervals, sub, Point, Polygon};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Deserialize)]
pub struct Band {
    name: String,
    pub contours: Vec<[f64; 3]>, // y, left, right
    pub marks: Vec<Option<Point>>,
    y: usize,
    #[serde(default = "default_width")]
    profile_half_width: f64,
    #[serde(default, deserialize_with = "crate::present")]
    pub motif_half_height_px: Option<f64>,
    ridge: Ridge,
}
fn default_width() -> f64 {
    8.
}
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Ridge {
    Bright,
    Dark,
    Rising,
    Falling,
}

struct Slice<'a> {
    size: [usize; 2],
    gray: &'a [u8],
    masks: &'a [Polygon],
}
#[derive(Serialize)]
pub struct Trace {
    path: Vec<Point>,
    pub anchor: Point,
    #[serde(skip)]
    signature: Vec<f64>,
    contrast: f64,
}

#[derive(Serialize)]
pub struct Gap {
    pub members: [usize; 2],
    image_px: f64,
    pub arc_deg: f64,
    pub arc_px_equivalent: f64,
    pub flags: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference_arc_deg: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pitch_ratio: Option<f64>,
}

#[derive(Serialize)]
pub struct Report<'a> {
    name: &'a str,
    model: &'static str,
    pub center_x: f64,
    pub radius_px: f64,
    pub intervals: Vec<Gap>,
    pair_checks: Vec<Value>,
    pub tracks: Vec<Option<Trace>>,
    pub motif_checks: Vec<crate::motif::Check>,
    pub regular_intervals: Vec<[usize; 2]>,
}

fn normalize(values: &mut [f64]) -> Option<()> {
    let avg = values.iter().sum::<f64>() / values.len() as f64;
    for v in values.iter_mut() {
        *v -= avg;
    }
    let norm = values.iter().map(|v| v * v).sum::<f64>().sqrt();
    if norm < 1e-8 {
        return None;
    }
    for v in values {
        *v /= norm;
    }
    Some(())
}
fn similarity(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(v, w)| v * w).sum()
}

pub fn interpolate(pair: &[[f64; 3]], y: f64) -> (f64, f64) {
    let t = (y - pair[0][0]) / (pair[1][0] - pair[0][0]);
    let at = |i: usize| pair[0][i] + t * (pair[1][i] - pair[0][i]);
    (at(1), at(2))
}

impl Band {
    fn section(&self, y: usize) -> Option<(f64, f64)> {
        let y = y as f64;
        let pair = self
            .contours
            .windows(2)
            .find(|p| p[0][0] <= y && y <= p[1][0])?;
        let (l, r) = interpolate(pair, y);
        Some(((r + l) * 0.5, (r - l) * 0.5))
    }
    fn profile(
        &self,
        img: &Slice,
        y: usize,
        theta: f64,
        radius: f64,
    ) -> Option<(Vec<f64>, f64, Point)> {
        let (c, r) = self.section(y)?;
        let mut values = Vec::with_capacity(17);
        for offset in -8..=8 {
            let a = theta + f64::from(offset) * self.profile_half_width / (8. * radius);
            // Near the silhouette interpolation cannot recover independent surface samples.
            if a.abs() > 1.32 {
                return None;
            }
            let x = c + r * a.sin();
            if x < 0. || x >= (img.size[0] - 1) as f64 {
                return None;
            }
            if img.masks.iter().any(|m| inside([x, y as f64], m)) {
                return None;
            }
            let i = y * img.size[0] + x.floor() as usize;
            values.push(
                f64::from(img.gray[i]) * (1. - x.fract()) + f64::from(img.gray[i + 1]) * x.fract(),
            );
        }
        // Signed ridge contrast requires support on both flanks of the landmark.
        let middle = (values[7] + 2. * values[8] + values[9]) / 4.;
        let flank = |s: &[f64]| middle - s.iter().sum::<f64>() / s.len() as f64;
        let (a, b) = (flank(&values[1..5]), flank(&values[12..16]));
        let contrast = if a * b > 0. {
            a.signum() * a.abs().min(b.abs())
        } else {
            0.
        };
        let contrast = match self.ridge {
            Ridge::Rising | Ridge::Falling => {
                let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
                let near = mean(&values[9..12]) - mean(&values[5..8]);
                let far = mean(&values[11..14]) - mean(&values[3..6]);
                if near * far > 0. {
                    near.signum() * near.abs().min(far.abs())
                } else {
                    0.
                }
            }
            _ => contrast,
        };
        normalize(&mut values)?;
        Some((values, contrast, [c + r * theta.sin(), y as f64]))
    }
    fn trace(&self, img: &Slice, mark: Point, c: f64, r: f64) -> Option<Trace> {
        if img.masks.iter().any(|m| inside(mark, m)) {
            return None;
        }
        let theta = ((mark[0] - c) / r).asin();
        let mut seed = None;
        let mut best = 0.;
        for i in -6..=6 {
            let x = mark[0] + f64::from(i) * 0.5;
            if (x - c).abs() >= r {
                continue;
            }
            let t = ((x - c) / r).asin();
            if let Some((sig, contrast, p)) = self.profile(img, self.y, t, r) {
                let score = contrast.abs() - 0.5 * (t - theta).abs() * r;
                let correct_sign = match self.ridge {
                    Ridge::Bright | Ridge::Rising => contrast > 0.,
                    Ridge::Dark | Ridge::Falling => contrast < 0.,
                };
                if correct_sign && contrast.abs() >= 6. && score > best {
                    best = score;
                    seed = Some((sig, contrast, p, t));
                }
            }
        }
        let (sig, contrast, anchor, start) = seed?;
        let mut path = vec![anchor];
        let mut side_lengths = [0; 2];
        let mut signature = sig.clone();
        for (side, dy) in [-1isize, 1].into_iter().enumerate() {
            let mut t = start;
            for step in 1..=16 {
                let Some(y) = self.y.checked_add_signed(dy * step) else {
                    break;
                };
                let mut best = None;
                let mut merit = 0.;
                for shift in -2..=2 {
                    let next = t + f64::from(shift) * 0.5 / r;
                    if let Some((s, v, p)) = self.profile(img, y, next, r) {
                        let corr = similarity(&s, &sig);
                        let score = corr - 0.025 * f64::from(shift).abs();
                        if corr >= 0.65 && v * contrast.signum() >= 4. && score > merit {
                            best = Some((next, p, s));
                            merit = score;
                        }
                    }
                }
                let Some((next, p, s)) = best else { break };
                for (sum, v) in signature.iter_mut().zip(s) {
                    *sum += v;
                }
                path.push(p);
                side_lengths[side] += 1;
                t = next;
            }
        }
        if side_lengths.iter().any(|&n| n < 3) || path.len() < 13 {
            return None;
        }
        normalize(&mut signature)?;
        path.sort_by(|a, b| a[1].total_cmp(&b[1]));
        Some(Trace {
            path,
            anchor,
            signature,
            contrast,
        })
    }
    pub fn measure(
        &self,
        size: [usize; 2],
        gray: &[u8],
        masks: &[Polygon],
    ) -> Result<Report<'_>, String> {
        if !(3.0..=32.).contains(&self.profile_half_width)
            || self.contours.len() < 2
            || self.contours.iter().any(|&[y, l, r]| {
                y < 0. || y >= size[1] as f64 || l < 0. || r >= size[0] as f64 || r - l < 8.
            })
            || self.contours.windows(2).any(|v| v[0][0] >= v[1][0])
        {
            return Err("invalid surface contours".into());
        }
        let (center, radius) = self
            .section(self.y)
            .ok_or("surface row outside contour span")?;
        let img = Slice { size, gray, masks };
        let mut traces = vec![];
        let mut last = f64::NEG_INFINITY;
        for mark in &self.marks {
            if let Some(p) = mark {
                if p[1] != self.y as f64 || p[0] <= last || (p[0] - center).abs() >= radius {
                    return Err("invalid or unordered surface mark".into());
                }
                last = p[0];
                traces.push(self.trace(&img, *p, center, radius));
            } else {
                traces.push(None);
            }
        }
        let mut gaps = vec![];
        let mut diagnostics = vec![];
        for (i, pair) in traces.windows(2).enumerate() {
            let mut reason = "unsupported_mark";
            let mut corr = None;
            if let [Some(a), Some(b)] = pair {
                let score = similarity(&a.signature, &b.signature);
                corr = Some(score);
                let d = sub(b.anchor, a.anchor);
                if d[0] <= 0. {
                    reason = "overlapping_tracks";
                } else if intervals(a.anchor, d, masks).iter().any(|p| p.2) {
                    reason = "occluded";
                } else if a.contrast * b.contrast <= 0. || score < 0.72 {
                    reason = "profile_mismatch";
                } else {
                    let angle = |x: f64| ((x - center) / radius).asin();
                    let dt = angle(b.anchor[0]) - angle(a.anchor[0]);
                    gaps.push(Gap {
                        members: [i, i + 1],
                        image_px: d[0],
                        arc_deg: dt.to_degrees(),
                        arc_px_equivalent: radius * dt,
                        flags: vec![],
                        reference_arc_deg: None,
                        pitch_ratio: None,
                    });
                    reason = "matched";
                }
            }
            diagnostics.push(json!({"members":[i,i+1],"reason":reason,"similarity":corr}));
        }
        Ok(Report {
            name: &self.name,
            model: "circular_orthographic",
            center_x: center,
            radius_px: radius,
            intervals: gaps,
            pair_checks: diagnostics,
            tracks: traces,
            motif_checks: vec![],
            regular_intervals: vec![],
        })
    }
}
