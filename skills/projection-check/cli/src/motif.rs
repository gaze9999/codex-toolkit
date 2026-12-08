//! Compare unwrapped painted motifs and flag suspect intervals.
use crate::{
    geometry::Point,
    image::{gaussian, SurfaceImages},
    surface::{interpolate, Band, Gap, Report},
};
use opencv::{core::*, imgproc};
use serde::Serialize;

const SIDE: usize = 65;

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Consistent,
    Insufficient,
    Inconclusive,
    SuspectedMirror,
}

#[derive(Serialize)]
pub struct Check {
    member: usize,
    status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    direct_peers: Option<Vec<usize>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mirror_peers: Option<Vec<usize>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    method: Option<&'static str>,
}

impl Check {
    fn insufficient(member: usize) -> Self {
        Self {
            member,
            status: Status::Insufficient,
            direct_peers: None,
            mirror_peers: None,
            method: None,
        }
    }

    fn unresolved(&self) -> bool {
        matches!(self.status, Status::Insufficient | Status::Inconclusive)
    }

    fn mirror(&mut self, method: &'static str, peers: Vec<usize>) {
        self.status = Status::SuspectedMirror;
        self.method = Some(method);
        self.mirror_peers = Some(peers);
    }
}

struct Grid<'a> {
    band: &'a Band,
    center: f64,
    radius: f64,
}

enum Detail {
    Direction { smooth: bool },
    Shape,
}

fn samples(start: f64, end: f64) -> [f64; SIDE] {
    let step = (end - start) / (SIDE - 1) as f64;
    let mut values = std::array::from_fn(|i| start + i as f64 * step);
    values[SIDE - 1] = end;
    values
}

fn bandpass(source: &Mat, near: Option<f64>, far: f64) -> opencv::Result<Mat> {
    let mut result = Mat::default();
    let baseline = gaussian(source, far)?;
    if let Some(sigma) = near {
        let local = gaussian(source, sigma)?;
        subtract_def(&local, &baseline, &mut result)?;
    } else {
        subtract_def(source, &baseline, &mut result)?;
    }
    Ok(result)
}

impl Grid<'_> {
    fn angle(&self, x: f64) -> f64 {
        ((x - self.center) / self.radius).asin()
    }

    fn patch(
        &self,
        gray: &Mat,
        mask: &Mat,
        mark: Point,
        half_pitch: f64,
        detail: Detail,
    ) -> opencv::Result<Option<Mat>> {
        let half_height = self.band.motif_half_height_px.unwrap_or(half_pitch);
        if !(4. ..=256.).contains(&half_height) {
            return Err(opencv::Error::new(
                StsBadArg,
                "motif_half_height_px must be between 4 and 256",
            ));
        }
        let ys = samples(mark[1] - half_height, mark[1] + half_height);
        let contours = &self.band.contours;
        if ys[0] < 0.
            || ys[SIDE - 1] > f64::from(gray.rows() - 1)
            || ys[0] < contours[0][0] - half_height
            || ys[SIDE - 1] > contours[contours.len() - 1][0] + half_height
        {
            return Ok(None);
        }
        let center = self.angle(mark[0]);
        let theta = samples(-half_pitch, half_pitch).map(|offset| center + offset / self.radius);
        if theta.iter().any(|a| !a.is_finite() || a.abs() >= 1.50) {
            return Ok(None);
        }
        let sines = theta.map(f64::sin);
        let mut map_x = [[0_f32; SIDE]; SIDE];
        let mut map_y = [[0_f32; SIDE]; SIDE];
        for (row, y) in ys.into_iter().enumerate() {
            // End segments also interpolate the allowed extension past the supplied outline.
            let section = contours
                .partition_point(|p| p[0] < y)
                .clamp(1, contours.len() - 1);
            let (left, right) = interpolate(&contours[section - 1..=section], y);
            if right <= left {
                return Ok(None);
            }
            for (col, sine) in sines.iter().enumerate() {
                let x = ((left + right) + (right - left) * sine) * 0.5;
                if !(0. ..=f64::from(gray.cols() - 1)).contains(&x) {
                    return Ok(None);
                }
                map_x[row][col] = x as f32;
                map_y[row][col] = y as f32;
            }
        }
        let mx = Mat::from_slice_2d(&map_x)?;
        let my = Mat::from_slice_2d(&map_y)?;
        let mut exclusion = Mat::default();
        imgproc::remap_def(mask, &mut exclusion, &mx, &my, imgproc::INTER_NEAREST)?;
        if count_non_zero(&exclusion)? != 0 {
            return Ok(None);
        }
        let mut sampled = Mat::default();
        imgproc::remap_def(gray, &mut sampled, &mx, &my, imgproc::INTER_LINEAR)?;
        let mut tile = Mat::default();
        sampled.convert_to_def(&mut tile, CV_32F)?;

        match detail {
            Detail::Shape => {
                let shape = bandpass(&tile, Some(2.), 16.)?;
                let values = shape.data_typed::<f32>()?;
                let count = values.len() as f64;
                let mean = values.iter().map(|&v| f64::from(v)).sum::<f64>() / count;
                let variance = values
                    .iter()
                    .map(|&v| (f64::from(v) - mean).powi(2))
                    .sum::<f64>()
                    / count;
                Ok((variance >= 16.).then_some(shape))
            }
            Detail::Direction { smooth } => {
                let mut high = bandpass(&tile, None, 3.)?;
                if smooth {
                    high = gaussian(&high, 1.)?;
                }
                let values = high.data_typed_mut::<f32>()?;
                let norm = dot(values, values).sqrt();
                if norm <= (2 * SIDE) as f32 {
                    return Ok(None);
                }
                for v in values {
                    *v /= norm;
                }
                Ok(Some(high))
            }
        }
    }

    fn shape_patches(&self, gray: &Mat, mask: &Mat) -> opencv::Result<Vec<Option<Mat>>> {
        let angles: Vec<_> = self
            .band
            .marks
            .iter()
            .map(|mark| mark.map(|p| self.angle(p[0])))
            .collect();
        self.band
            .marks
            .iter()
            .enumerate()
            .map(|(i, mark)| {
                let (Some(mark), Some(angle)) = (mark, angles[i]) else {
                    return Ok(None);
                };
                let Some(pitch) = neighbours(&angles, i)
                    .map(|peer| (peer - angle).abs())
                    .min_by(f64::total_cmp)
                else {
                    return Ok(None);
                };
                let half_pitch = (pitch * self.radius * 0.46).clamp(6., 96.);
                self.patch(gray, mask, *mark, half_pitch, Detail::Shape)
            })
            .collect()
    }
}

fn neighbours<T>(values: &[Option<T>], i: usize) -> impl Iterator<Item = &T> {
    [i.checked_sub(1), i.checked_add(1)]
        .into_iter()
        .flatten()
        .filter_map(|j| values.get(j).and_then(Option::as_ref))
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b)
        .map(|(&x, &y)| f64::from(x * y))
        .sum::<f64>() as f32
}

fn flip_horizontal(src: &Mat) -> opencv::Result<Mat> {
    let mut mirrored = Mat::default();
    flip(src, &mut mirrored, 1)?;
    Ok(mirrored)
}

struct Direction {
    tile: Mat,
    mirrored: Mat,
    handed: Option<Mat>,
}

impl Direction {
    fn new(tile: Mat) -> opencv::Result<Self> {
        let mirrored = flip_horizontal(&tile)?;
        // Remove the common symmetric stem so that bends and endpoints determine handedness.
        let mut asym = Mat::default();
        subtract_def(&tile, &mirrored, &mut asym)?;
        let values = asym.data_typed_mut::<f32>()?;
        let norm = dot(values, values).sqrt();
        let handed = if norm >= 0.30 {
            for v in values {
                *v /= norm;
            }
            Some(asym)
        } else {
            None
        };
        Ok(Self {
            tile,
            mirrored,
            handed,
        })
    }
}

fn direction_checks(patches: &[Option<Direction>]) -> opencv::Result<Vec<Check>> {
    patches
        .iter()
        .enumerate()
        .map(|(i, patch)| {
            let Some(p) = patch else {
                return Ok(Check::insufficient(i));
            };
            let pixels = p.tile.data_typed::<f32>()?;
            let mirrored = p.mirrored.data_typed::<f32>()?;
            let mut peers = vec![];
            let mut direct_peers = vec![];
            for (j, q) in patches.iter().enumerate() {
                let Some(q) = q.as_ref().filter(|_| i != j) else {
                    continue;
                };
                let candidate = q.tile.data_typed::<f32>()?;
                let direct = dot(pixels, candidate);
                let flipped = dot(mirrored, candidate);
                if direct >= 0.75 && direct >= flipped {
                    direct_peers.push(j);
                }
                if flipped >= 0.80 && flipped - direct >= 0.12 {
                    if let (Some(a), Some(b)) = (&p.handed, &q.handed) {
                        if dot(a.data_typed::<f32>()?, b.data_typed::<f32>()?) <= -0.65 {
                            peers.push((j, candidate));
                        }
                    }
                }
            }
            let mirror_peers: Vec<_> = peers
                .iter()
                .filter(|&&(j, q)| peers.iter().any(|&(k, r)| j != k && dot(q, r) >= 0.75))
                .map(|&(j, _)| j)
                .collect();
            let status = if mirror_peers.len() >= 2 && mirror_peers.len() > direct_peers.len() {
                Status::SuspectedMirror
            } else if direct_peers.is_empty() {
                Status::Inconclusive
            } else {
                Status::Consistent
            };
            Ok(Check {
                member: i,
                status,
                direct_peers: Some(direct_peers),
                mirror_peers: Some(mirror_peers),
                method: None,
            })
        })
        .collect()
}

fn shape_scores(first: &Mat, second: &Mat, margin: i32) -> opencv::Result<(f32, f32)> {
    let width = SIDE as i32 - 2 * margin;
    let score = |tile: &Mat| -> opencv::Result<f32> {
        let template = tile.roi(Rect::new(margin, margin, width, width))?;
        let mut result = Mat::default();
        imgproc::match_template_def(second, &template, &mut result, imgproc::TM_CCOEFF_NORMED)?;
        Ok(result
            .data_typed::<f32>()?
            .iter()
            .copied()
            .fold(f32::NEG_INFINITY, f32::max))
    };
    Ok((score(first)?, score(&flip_horizontal(first)?)?))
}

fn shape_consensus(
    patches: &[Option<Mat>],
    supported: &[bool],
    i: usize,
    margin: i32,
) -> opencv::Result<Vec<usize>> {
    let Some(patch) = &patches[i] else {
        return Ok(vec![]);
    };
    let mut peers = vec![];
    let mut direct_votes = 0;
    for (j, peer) in patches
        .iter()
        .enumerate()
        .take(i + 4)
        .skip(i.saturating_sub(3))
    {
        let Some(peer) = peer.as_ref().filter(|_| i != j) else {
            continue;
        };
        let (direct, flipped) = shape_scores(patch, peer, margin)?;
        direct_votes += usize::from(direct >= 0.60 && direct > flipped);
        if flipped >= 0.60 && flipped - direct >= 0.15 {
            peers.push((j, peer));
        }
    }
    if peers.len() < 3
        || peers.len() <= direct_votes
        || peers[0].0 >= i
        || peers[peers.len() - 1].0 <= i
    {
        return Ok(vec![]);
    }
    // Two references must agree and two of these three landmarks must be supported independently.
    for (n, &(j, a)) in peers.iter().enumerate() {
        for &(k, b) in &peers[n + 1..] {
            if [i, j, k].iter().filter(|&&v| supported[v]).count() >= 2 {
                let (direct, flipped) = shape_scores(a, b, margin)?;
                if direct >= 0.65 && direct - flipped >= 0.12 {
                    return Ok(peers.into_iter().map(|(member, _)| member).collect());
                }
            }
        }
    }
    Ok(vec![])
}

fn split_view(raw: &Mat, parity: usize) -> opencv::Result<Mat> {
    let size = raw.size()?;
    let mut weight = Mat::new_size_with_default(size, CV_32F, Scalar::all(0.))?;
    let mut intensity = Mat::new_size_with_default(size, CV_32F, Scalar::all(0.))?;
    let width = size.width as usize;
    for (index, ((w, v), &sample)) in weight
        .data_typed_mut::<f32>()?
        .iter_mut()
        .zip(intensity.data_typed_mut::<f32>()?)
        .zip(raw.data_typed::<u8>()?)
        .enumerate()
    {
        if (index / width + index % width) % 2 == parity {
            *w = 1.;
            *v = f32::from(sample);
        }
    }
    let density = gaussian(&weight, 1.6)?;
    let mut image = gaussian(&intensity, 1.6)?;
    for (pixel, &weight) in image
        .data_typed_mut::<f32>()?
        .iter_mut()
        .zip(density.data_typed::<f32>()?)
    {
        *pixel /= weight;
    }
    Ok(image)
}

fn split_review(
    raw: &Mat,
    mask: &Mat,
    grid: &Grid,
    traced: &[bool],
    checks: &mut [Check],
) -> opencv::Result<()> {
    // Reconstruct independent images so a coarse shape must persist across distinct samples.
    let a = grid.shape_patches(&split_view(raw, 1)?, mask)?;
    let b = grid.shape_patches(&split_view(raw, 0)?, mask)?;
    let mut supported = traced.to_vec();
    for (i, (a, b)) in a.iter().zip(&b).enumerate() {
        if let (Some(a), Some(b)) = (a, b) {
            let a = a.data_typed::<f32>()?;
            let b = b.data_typed::<f32>()?;
            let norm = dot(a, a).sqrt() * dot(b, b).sqrt();
            supported[i] |= norm > 0. && dot(a, b) / norm >= 0.65;
        }
    }
    let patches = grid.shape_patches(&gaussian(raw, 1.6)?, mask)?;
    for check in checks
        .iter_mut()
        .filter(|c| c.unresolved() && supported[c.member])
    {
        let i = check.member;
        let Some(mark) = grid.band.marks[i] else {
            continue;
        };
        let pitch = neighbours(&grid.band.marks, i)
            .map(|p| (p[0] - mark[0]).abs())
            .min_by(f64::total_cmp)
            .unwrap_or(1.);
        let margin = (160. / pitch.max(1.)).round_ties_even().clamp(5., 8.) as i32;
        let peers = shape_consensus(&patches, &supported, i, margin)?;
        if !peers.is_empty() {
            check.mirror("split_sample_shape", peers);
        }
    }
    Ok(())
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    if values.len().is_multiple_of(2) {
        (values[middle - 1] + values[middle]) * 0.5
    } else {
        values[middle]
    }
}

fn flag_gaps(gaps: &mut [Gap], checks: &[Check]) -> Vec<[usize; 2]> {
    let mut eligible = vec![];
    for (i, gap) in gaps.iter_mut().enumerate() {
        if gap
            .members
            .iter()
            .any(|&j| matches!(checks[j].status, Status::SuspectedMirror))
        {
            gap.flags.push("suspected_mirror");
        } else {
            eligible.push((i, gap.arc_deg));
        }
    }
    for &(i, angle) in &eligible {
        let other: Vec<_> = eligible
            .iter()
            .filter(|&&(j, _)| j != i)
            .map(|&(_, angle)| angle)
            .collect();
        if other.len() < 2 {
            continue;
        }
        let center = median(other.clone());
        let peers: Vec<_> = other
            .iter()
            .copied()
            .filter(|&a| (a / center - 1.).abs() <= 0.15)
            .collect();
        if peers.len() < 2 || 2 * peers.len() <= other.len() {
            continue;
        }
        let reference = median(peers);
        let ratio = angle / reference;
        gaps[i].reference_arc_deg = Some(reference);
        gaps[i].pitch_ratio = Some(ratio);
        if (1.75..=2.25).contains(&ratio) {
            gaps[i].flags.push("suspected_missing_repeat");
        }
    }
    gaps.iter()
        .filter(|g| g.flags.is_empty())
        .map(|g| g.members)
        .collect()
}

pub fn review(
    raw: &Mat,
    images: &SurfaceImages,
    spec: &Band,
    report: &mut Report,
) -> opencv::Result<()> {
    let grid = Grid {
        band: spec,
        center: report.center_x,
        radius: report.radius_px,
    };
    let gray = images.direction();
    let mask = &images.excluded;
    let mut checks = if report.intervals.len() >= 2 {
        let pitch = median(
            report
                .intervals
                .iter()
                .map(|g| g.arc_px_equivalent)
                .collect(),
        );
        let half_pitch = (pitch * 0.48).clamp(6., 96.);
        let mut patches = vec![];
        for track in &report.tracks {
            let direction = if let Some(track) = track {
                grid.patch(
                    gray,
                    mask,
                    track.anchor,
                    half_pitch,
                    Detail::Direction {
                        smooth: images.strong_noise,
                    },
                )?
                .map(Direction::new)
                .transpose()?
            } else {
                None
            };
            patches.push(direction);
        }
        direction_checks(&patches)?
    } else {
        (0..report.tracks.len()).map(Check::insufficient).collect()
    };
    let traced: Vec<_> = report.tracks.iter().map(Option::is_some).collect();
    if checks.iter().any(Check::unresolved) && traced.iter().filter(|&&t| t).count() >= 2 {
        let patches = grid.shape_patches(gray, mask)?;
        for check in checks.iter_mut().filter(|c| c.unresolved()) {
            let peers = shape_consensus(&patches, &traced, check.member, 5)?;
            if !peers.is_empty() {
                check.mirror("registered_shape", peers);
            }
        }
    }
    if images.strong_noise && checks.iter().any(Check::unresolved) {
        split_review(raw, mask, &grid, &traced, &mut checks)?;
    }
    report.regular_intervals = flag_gaps(&mut report.intervals, &checks);
    report.motif_checks = checks;
    Ok(())
}
