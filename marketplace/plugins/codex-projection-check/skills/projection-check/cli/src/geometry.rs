use serde_json::{json, Value};

pub type Point = [f64; 2];
pub type Edge = [Point; 2];
pub type Polygon = Vec<Point>;
pub fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}
pub fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
pub fn cross(a: Point, b: Point) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
pub fn length(a: Point) -> f64 {
    a[0].hypot(a[1])
}
fn along(p: Point, d: Point, t: f64) -> Point {
    [p[0] + t * d[0], p[1] + t * d[1]]
}
fn sides(p: &Polygon) -> impl Iterator<Item = (Point, Point)> + '_ {
    p.iter().copied().zip(p.iter().copied().cycle().skip(1))
}

pub fn inside(p: Point, polygon: &Polygon) -> bool {
    let mut inside = false;
    for (a, b) in sides(polygon) {
        let v = sub(b, a);
        if cross(v, sub(p, a)).abs() < 1e-8 && dot(sub(p, a), sub(p, b)) <= 0. {
            return true;
        }
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < a[0] + v[0] * (p[1] - a[1]) / v[1] {
            inside = !inside;
        }
    }
    inside
}

pub fn intervals(p: Point, d: Point, masks: &[Polygon]) -> Vec<(f64, f64, bool)> {
    let mut cuts = vec![0., 1.];
    for poly in masks {
        for (a, b) in sides(poly) {
            let side = sub(b, a);
            let offset = sub(a, p);
            let det = cross(d, side);
            if det.abs() < 1e-9 {
                if cross(offset, d).abs() < 1e-8 {
                    for vertex in [a, b] {
                        cuts.push((dot(sub(vertex, p), d) / dot(d, d)).clamp(0., 1.));
                    }
                }
            } else {
                let t = cross(offset, side) / det;
                let u = cross(offset, d) / det;
                if (0.0..=1.).contains(&u) && (0.0..=1.).contains(&t) {
                    cuts.push(t);
                }
            }
        }
    }
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-12);
    let mut result: Vec<(f64, f64, bool)> = vec![];
    for pair in cuts.windows(2) {
        let mid = along(p, d, (pair[0] + pair[1]) / 2.);
        let hidden = masks.iter().any(|m| inside(mid, m));
        if let Some(last) = result.last_mut() {
            if last.2 == hidden {
                last.1 = pair[1];
                continue;
            }
        }
        result.push((pair[0], pair[1], hidden));
    }
    result
}

pub struct Sample {
    pub center: Point,
    pub dir: Point,
    pub weight: f64,
    pub index: usize,
}
pub fn measure(
    edge: Edge,
    masks: &[Polygon],
    width: usize,
    evidence: &[u8],
    gradients: &[u8],
    index: usize,
) -> Result<(Value, Option<Sample>), String> {
    let [p, q] = edge;
    let d = sub(q, p);
    let len = length(d);
    if len == 0. {
        return Err("zero length edge".into());
    }
    let parts = intervals(p, d, masks);
    let mut spans = vec![];
    let (mut visible, mut supported, mut weight, mut moment) = (0., 0., 0., 0.);
    let normal = [-d[1] / len, d[0] / len];
    let mut offsets = OffsetFit::default();
    for &(a, b, hidden) in &parts {
        if hidden {
            continue;
        }
        let extent = (b - a) * len;
        let count = extent.ceil().max(1.) as usize;
        let mut hits = 0;
        let mut strength = 0.;
        for i in 0..count {
            let t = a + (b - a) * (i as f64 + 0.5) / count as f64;
            let pos = along(p, d, t);
            let height = evidence.len() / width;
            let x = (pos[0].round_ties_even() as usize).min(width - 1);
            let y = (pos[1].round_ties_even() as usize).min(height - 1);
            let pixel = y * width + x;
            let value = evidence[pixel];
            if value > 0 {
                hits += 1;
                let w = extent / count as f64 * f64::from(value) / 255.;
                strength += w;
                moment += w * t;
                if !gradients.is_empty() {
                    if let Some(offset) = local_offset(pos, normal, width, gradients) {
                        offsets.add(t * len, offset, w);
                    }
                }
            }
        }
        let fraction = hits as f64 / count as f64;
        spans.push(
            json!({"interval":[a,b],"length_px":extent,"support":fraction,"weight_px":strength}),
        );
        visible += extent;
        supported += extent * fraction;
        weight += strength;
    }
    let fraction = if visible > 0. {
        supported / visible
    } else {
        0.
    };
    let mut sample = (supported >= 8. && fraction >= 0.65).then(|| Sample {
        center: along(p, d, moment / weight),
        dir: [d[0] / len, d[1] / len],
        weight,
        index,
    });
    let hidden = (len - visible).clamp(0., len);
    let mut report = json!({"endpoints":edge,"intervals":parts,"hidden_px":hidden,"visible_px":visible,
        "hidden_fraction":hidden/len,"visible_spans":spans,"supported_px":supported});
    if visible > 0. {
        report["visible_span_support"] = json!(fraction);
    }
    if !gradients.is_empty() {
        match (sample.as_mut(), offsets.fit()) {
            (Some(line), Some((at, offset, slope, scatter))) => {
                line.center = along(along(p, line.dir, at), normal, offset);
                let v = along(line.dir, normal, slope);
                line.dir = [v[0] / length(v), v[1] / length(v)];
                report["refinement"] = json!({"angle_adjustment_deg":slope.atan().to_degrees(),
                                            "normal_rms_px":scatter});
            }
            _ => sample = None,
        }
    }
    Ok((report, sample))
}

/// Fit transverse offsets in the annotated line's coordinate system.
#[derive(Default)]
struct OffsetFit {
    weight: f64,
    x: f64,
    y: f64,
    xx: f64,
    xy: f64,
    yy: f64,
}
impl OffsetFit {
    fn add(&mut self, x: f64, y: f64, w: f64) {
        self.weight += w;
        self.x += w * x;
        self.y += w * y;
        self.xx += w * x * x;
        self.xy += w * x * y;
        self.yy += w * y * y;
    }
    fn fit(&self) -> Option<(f64, f64, f64, f64)> {
        if self.weight <= 0. {
            return None;
        }
        let x = self.x / self.weight;
        let y = self.y / self.weight;
        let spread = self.xx - self.x * x;
        if spread <= 1e-8 {
            return None;
        }
        let slope = (self.xy - self.x * y) / spread;
        let variance = (self.yy - self.y * y - slope * slope * spread) / self.weight;
        Some((x, y, slope, variance.max(0.).sqrt()))
    }
}

fn local_offset(p: Point, normal: Point, width: usize, gradient: &[u8]) -> Option<f64> {
    let height = gradient.len() / width;
    let mut sum = 0.;
    let mut moment = 0.;
    // Interpolate the gradient profile across the annotated edge.
    for step in -6..=6 {
        let offset = f64::from(step) * 0.5;
        let [x, y] = along(p, normal, offset);
        if x < 0. || y < 0. || x >= (width - 1) as f64 || y >= (height - 1) as f64 {
            continue;
        }
        let i = y.floor() as usize * width + x.floor() as usize;
        let blend = |a: u8, b: u8| f64::from(a) * (1. - x.fract()) + f64::from(b) * x.fract();
        let v = blend(gradient[i], gradient[i + 1]) * (1. - y.fract())
            + blend(gradient[i + width], gradient[i + width + 1]) * y.fract();
        sum += v;
        moment += v * offset;
    }
    (sum > 0.).then(|| moment / sum)
}
