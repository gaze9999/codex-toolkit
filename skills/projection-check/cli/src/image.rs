//! OpenCV decoding, pixel masks, edge evidence and surface preprocessing.
use crate::geometry::{Edge, Polygon};
use opencv::{core::*, imgcodecs, imgproc, photo, prelude::*};
use serde_json::{json, Value};
use std::{borrow::Cow, fs, path::Path};

pub fn decode(path: &Path) -> Result<Mat, Box<dyn std::error::Error>> {
    let bytes = fs::read(path).map_err(|e| format!("Image could not be decoded: {e}"))?;
    decode_bytes(&bytes)
}

/// Decode to grayscale in display orientation (EXIF rotation applied).
pub fn decode_bytes(bytes: &[u8]) -> Result<Mat, Box<dyn std::error::Error>> {
    let gray = imgcodecs::imdecode(&Mat::from_slice(bytes)?, imgcodecs::IMREAD_GRAYSCALE)?;
    if gray.empty() {
        return Err("Image could not be decoded".into());
    }
    Ok(gray)
}

pub fn segments(gray: &Mat) -> opencv::Result<Vec<Edge>> {
    let mut lines = Mat::default();
    imgproc::create_line_segment_detector_def()?.detect_def(gray, &mut lines)?;
    if lines.empty() {
        return Ok(vec![]);
    }
    Ok(lines
        .data_typed::<Vec4f>()?
        .iter()
        .filter(|line| {
            let dx = line[2] - line[0];
            let dy = line[3] - line[1];
            (dx * dx + dy * dy).sqrt() >= 8.
        })
        .map(|line| {
            [
                [f64::from(line[0]), f64::from(line[1])],
                [f64::from(line[2]), f64::from(line[3])],
            ]
        })
        .collect())
}

pub fn raster(size: Size, polygons: &[Polygon]) -> opencv::Result<Mat> {
    let mut mask = Mat::new_size_with_default(size, CV_8UC1, Scalar::all(0.))?;
    for polygon in polygons {
        if polygon.len() < 3 {
            return Err(opencv::Error::new(StsBadArg, "Invalid point list"));
        }
        let mut contour = Vector::<Point>::new();
        for &[x, y] in polygon {
            if !(0. ..f64::from(size.width)).contains(&x)
                || !(0. ..f64::from(size.height)).contains(&y)
            {
                return Err(opencv::Error::new(
                    StsBadArg,
                    "Coordinates must be inside the image",
                ));
            }
            contour.push(Point::new(
                x.round_ties_even() as i32,
                y.round_ties_even() as i32,
            ));
        }
        // Fill each polygon independently so overlapping masks form a union.
        let contours = Vector::<Vector<Point>>::from_iter([contour]);
        imgproc::fill_poly_def(&mut mask, &contours, Scalar::all(1.))?;
    }
    Ok(mask)
}

fn dilate(src: &Mat, kernel: &Mat) -> opencv::Result<Mat> {
    let mut dst = Mat::default();
    imgproc::dilate_def(src, &mut dst, kernel)?;
    Ok(dst)
}

fn expanded(mask: &Mat, width: i32) -> opencv::Result<Mat> {
    let square =
        imgproc::get_structuring_element_def(imgproc::MORPH_RECT, Size::new(width, width))?;
    dilate(mask, &square)
}

pub fn edge_evidence(gray: &Mat, foreground: &Mat) -> opencv::Result<(Mat, Mat)> {
    let mut outlines = Mat::default();
    imgproc::canny_def(gray, &mut outlines, 40., 120.)?;
    let expanded = expanded(foreground, 3)?;
    let (mut gx, mut gy, mut magnitude_image) = (Mat::default(), Mat::default(), Mat::default());
    imgproc::sobel_def(gray, &mut gx, CV_32F, 1, 0)?;
    imgproc::sobel_def(gray, &mut gy, CV_32F, 0, 1)?;
    magnitude(&gx, &gy, &mut magnitude_image)?;

    let mut strength = Mat::new_size_with_default(gray.size()?, CV_8UC1, Scalar::all(0.))?;
    for (((value, &gradient), &edge), &masked) in strength
        .data_typed_mut::<u8>()?
        .iter_mut()
        .zip(magnitude_image.data_typed::<f32>()?)
        .zip(outlines.data_typed::<u8>()?)
        .zip(expanded.data_typed::<u8>()?)
    {
        if edge != 0 && masked == 0 {
            *value = gradient.min(255.) as u8;
        }
    }

    let disk: [[u8; 7]; 7] = std::array::from_fn(|r| {
        std::array::from_fn(|c| u8::from(r.abs_diff(3).pow(2) + c.abs_diff(3).pow(2) <= 9))
    });
    let kernel = Mat::from_slice_2d(&disk)?;
    let mut evidence = dilate(&strength, &kernel)?;
    evidence.set_to(&Scalar::all(0.), foreground)?;
    Ok((evidence, strength))
}

pub fn area(foreground: &Mat, silhouette: Polygon, boundary: i32) -> opencv::Result<Value> {
    let target = raster(foreground.size()?, &[silhouette])?;
    let total = count_non_zero(&target)?;
    if total == 0 {
        return Err(opencv::Error::new(
            StsBadArg,
            "Silhouette contains no raster pixels",
        ));
    }
    let overlap = |mask: &Mat| -> opencv::Result<i32> {
        let mut intersection = Mat::default();
        bitwise_and_def(mask, &target, &mut intersection)?;
        count_non_zero(&intersection)
    };
    let hidden = overlap(foreground)?;
    let fraction = |count| f64::from(count) / f64::from(total);
    let mut report = json!({
        "total_px2": total,
        "visible_px2": total-hidden,
        "hidden_px2": hidden,
        "hidden_fraction": fraction(hidden),
    });
    if boundary != 0 {
        let width = 2 * boundary + 1;
        let kernel =
            imgproc::get_structuring_element_def(imgproc::MORPH_ELLIPSE, Size::new(width, width))?;
        let mut inner = Mat::default();
        imgproc::erode(
            foreground,
            &mut inner,
            &kernel,
            Point::new(-1, -1),
            1,
            BORDER_CONSTANT,
            Scalar::all(0.),
        )?;
        let outer = dilate(foreground, &kernel)?;
        report["boundary_px"] = json!(boundary);
        report["hidden_fraction_range"] =
            json!([fraction(overlap(&inner)?), fraction(overlap(&outer)?)]);
    }
    Ok(report)
}

pub fn gaussian(src: &Mat, sigma: f64) -> opencv::Result<Mat> {
    let mut filtered = Mat::default();
    imgproc::gaussian_blur_def(src, &mut filtered, Size::new(0, 0), sigma)?;
    Ok(filtered)
}

fn noise_sigma(gray: &Mat, expanded: &Mat) -> opencv::Result<f64> {
    if gray.cols() < 3 || gray.rows() < 3 {
        return Ok(0.);
    }
    // The second difference suppresses smooth shading. For Gaussian noise,
    // median(abs(response)) is approximately 0.67449 times the kernel norm (6) times sigma.
    let kernel = Mat::from_slice_2d(&[[1_f32, -2., 1.], [-2., 4., -2.], [1., -2., 1.]])?;
    let mut response = Mat::default();
    imgproc::filter_2d_def(gray, &mut response, CV_32F, &kernel)?;
    let values = response.data_typed::<f32>()?;
    let mask = expanded.data_typed::<u8>()?;
    let width = gray.cols() as usize;
    let mut samples = vec![];
    for y in 1..gray.rows() as usize - 1 {
        let interior = (y * width + 1)..((y + 1) * width - 1);
        samples.extend(
            values[interior.clone()]
                .iter()
                .zip(&mask[interior])
                .filter(|(_, m)| **m == 0)
                .map(|(value, _)| value.abs()),
        );
    }
    if samples.is_empty() {
        return Ok(0.);
    }
    let count = samples.len();
    let (lower, middle, _) = samples.select_nth_unstable_by(count / 2, f32::total_cmp);
    let median = if count % 2 == 0 {
        (*middle + lower.iter().copied().fold(0., f32::max)) / 2.
    } else {
        *middle
    };
    Ok(f64::from(median) / 4.04694)
}

pub struct SurfaceImages<'a> {
    unfiltered: Cow<'a, Mat>,
    filtered: Option<Mat>,
    pub excluded: Cow<'a, Mat>,
    pub strong_noise: bool,
}

impl SurfaceImages<'_> {
    pub fn tracking(&self) -> &Mat {
        if self.strong_noise {
            self.direction()
        } else {
            &self.unfiltered
        }
    }

    pub fn direction(&self) -> &Mat {
        self.filtered.as_ref().unwrap_or(&self.unfiltered)
    }
}

pub fn surface_images<'a>(raw: &'a Mat, foreground: &'a Mat) -> opencv::Result<SurfaceImages<'a>> {
    let expanded_mask = expanded(foreground, 3)?;
    let mask = expanded_mask.data_typed::<u8>()?;
    let count = mask.iter().filter(|&&p| p == 0).count();
    let mut unfiltered = Cow::Borrowed(raw);
    if count > 0 {
        let mut local = Mat::default();
        imgproc::median_blur(raw, &mut local, 3)?;
        let samples = raw
            .data_typed::<u8>()?
            .iter()
            .zip(local.data_typed::<u8>()?)
            .zip(mask);
        let pepper = |p: u8, median: u8| p == 0 && median > 35;
        let salt = |p: u8, median: u8| p == 255 && median < 220;
        let (mut peppers, mut salts) = (0, 0);
        for ((&p, &median), &masked) in samples.clone() {
            if masked == 0 {
                peppers += usize::from(pepper(p, median));
                salts += usize::from(salt(p, median));
            }
        }
        if peppers.min(salts) as f64 >= 0.005 * count as f64 {
            let mut repaired = raw.try_clone()?;
            for (pixel, ((&p, &median), &masked)) in
                repaired.data_typed_mut::<u8>()?.iter_mut().zip(samples)
            {
                if masked == 0 && (pepper(p, median) || salt(p, median)) {
                    *pixel = median;
                }
            }
            unfiltered = Cow::Owned(repaired);
        }
    }
    let sigma = noise_sigma(&unfiltered, &expanded_mask)?;
    if sigma < 8. {
        return Ok(SurfaceImages {
            unfiltered,
            filtered: None,
            excluded: Cow::Borrowed(foreground),
            strong_noise: false,
        });
    }
    let mut direction = Mat::default();
    photo::fast_nl_means_denoising(
        &*unfiltered,
        &mut direction,
        (1.1 * sigma).min(55.) as f32,
        7,
        21,
    )?;
    let excluded = expanded(foreground, 27)?;
    // Retain unfiltered tracking pixels near masks, where a filter can see foreground.
    unfiltered.copy_to_masked(&mut direction, &excluded)?;
    Ok(SurfaceImages {
        unfiltered,
        filtered: Some(direction),
        excluded: Cow::Owned(excluded),
        strong_noise: sigma >= 35.,
    })
}
