//! Match directed line segments to both sides of a repeated profile.
use crate::geometry::{cross, dot, intervals, length, sub, Edge, Point, Polygon};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    #[default]
    Center,
    Leading,
    Trailing,
}

struct Side {
    position: f64,
    dir: Point,
    polarity: bool,
    range: [f64; 2],
    edge: Edge,
}
pub struct Profile {
    left: Edge,
    right: Edge,
    dir: Point,
    polarity: bool,
    width: f64,
    span: f64,
    offset: f64,
    paired: bool,
}

impl Profile {
    pub fn agrees(&self, other: &Self) -> bool {
        self.polarity == other.polarity
            && dot(self.dir, other.dir) > 20f64.to_radians().cos()
            && (self.paired && other.paired
                || self.width.max(other.width) <= 2.5 * self.width.min(other.width))
    }
    pub fn evidence(&self) -> Value {
        json!({"sides":[self.left,self.right],"width_px":self.width,
               "common_span_px":self.span,"anchor_error_px":self.offset,"leading_polarity":self.polarity})
    }
}

pub struct Scan {
    sides: Vec<Side>,
}
impl Scan {
    pub fn new(a: Point, axis: Point, segments: &[Edge], masks: &[Polygon]) -> Self {
        let mut sides = vec![];
        for &[p, q] in segments {
            let delta = sub(q, p);
            let l = length(delta);
            if l < 10. {
                continue;
            }
            let trans = cross(axis, delta);
            if trans.abs() < 0.4 * l {
                continue;
            }
            let t = cross(sub(a, p), axis) / cross(delta, axis);
            if !(0.0..=1.).contains(&t) {
                continue;
            }
            // Keep only the continuous visible piece containing the crossing.
            let Some((lo, hi, _)) = intervals(p, delta, masks)
                .into_iter()
                .find(|&(lo, hi, hidden)| !hidden && lo <= t && t <= hi)
            else {
                continue;
            };
            let at = |v: f64| [p[0] + v * delta[0], p[1] + v * delta[1]];
            let mut range = [(lo - t) * trans, (hi - t) * trans];
            range.sort_by(f64::total_cmp);
            let sign = trans.signum();
            sides.push(Side {
                position: dot(sub(at(t), a), axis),
                dir: [delta[0] * sign / l, delta[1] * sign / l],
                polarity: trans > 0.,
                range,
                edge: [at(lo), at(hi)],
            });
        }
        sides.sort_by(|a, b| a.position.total_cmp(&b.position));
        Self { sides }
    }

    pub fn profile(&self, lo: f64, hi: f64, role: Role, limit: f64) -> Vec<Profile> {
        let paired = hi > lo;
        let (start, end) = if paired {
            (lo - 2.5, hi + 2.5)
        } else {
            (lo - limit, lo + limit)
        };
        let first = self.sides.partition_point(|s| s.position < start);
        let last = self.sides.partition_point(|s| s.position <= end);
        let mut best = [None, None];
        let mut best_score = [f64::INFINITY; 2];
        for (i, left) in self.sides[first..last].iter().enumerate() {
            for (j, right) in self.sides[first + i + 1..last].iter().enumerate() {
                let width = right.position - left.position;
                if width < 1.
                    || left.polarity == right.polarity
                    || dot(left.dir, right.dir) < 12f64.to_radians().cos()
                {
                    continue;
                }
                let begin = left.range[0].max(right.range[0]);
                let finish = left.range[1].min(right.range[1]);
                let span = finish - begin;
                if begin > -2. || finish < 2. || span < 10. {
                    continue;
                }
                let center = (left.position + right.position) * 0.5;
                let offset = if paired {
                    (left.position - lo).abs().max((right.position - hi).abs())
                } else {
                    let anchor = match role {
                        Role::Center => center,
                        Role::Leading => left.position,
                        Role::Trailing => right.position,
                    };
                    (anchor - lo).abs()
                };
                let tolerance = if paired {
                    2.5
                } else {
                    1.5_f64.min(width * 0.45)
                };
                if offset > tolerance || (!paired && width > limit) {
                    continue;
                }
                if !paired
                    && self.sides[first + i + 1..first + i + 1 + j]
                        .iter()
                        .any(|s| {
                            dot(s.dir, left.dir) > 12f64.to_radians().cos()
                                && s.range[0] < -2.
                                && s.range[1] > 2.
                        })
                {
                    continue;
                }
                let sign = usize::from(left.polarity);
                let score = offset + 1. / span;
                if score < best_score[sign] {
                    best_score[sign] = score;
                    best[sign] = Some(Profile {
                        left: left.edge,
                        right: right.edge,
                        dir: left.dir,
                        polarity: left.polarity,
                        width,
                        span,
                        offset,
                        paired,
                    });
                }
            }
        }
        best.into_iter().flatten().collect()
    }
}

/// Use the best-supported row profile without using the pitch regularity as evidence.
pub fn consensus(profiles: &[Vec<Profile>]) -> Option<&Profile> {
    let mut best = None;
    let mut votes = 0;
    let mut cost = f64::INFINITY;
    for p in profiles.iter().flatten() {
        let matches: Vec<_> = profiles
            .iter()
            .filter_map(|group| group.iter().find(|q| p.agrees(q)))
            .collect();
        let error = matches.iter().map(|q| q.offset).sum();
        if matches.len() > votes || matches.len() == votes && error < cost {
            votes = matches.len();
            cost = error;
            best = Some(p);
        }
    }
    best.filter(|_| votes >= 2 && votes * 2 > profiles.iter().filter(|g| !g.is_empty()).count())
}
