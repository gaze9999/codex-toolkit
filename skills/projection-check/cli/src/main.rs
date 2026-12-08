mod fit;
mod geometry;
mod image;
mod mcp;
mod motif;
mod spacing;
mod surface;
mod tracks;
use clap::{Parser, ValueEnum};
use geometry::{Edge, Point, Polygon};
use opencv::prelude::*;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{fs, path::PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Mode {
    Detect,
    Isometric,
    Perspective,
    Surface,
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Self::Detect => "detect",
            Self::Isometric => "isometric",
            Self::Perspective => "perspective",
            Self::Surface => "surface",
        }
    }
}

#[derive(Parser)]
#[command(
    version,
    about = "Measure annotated projected edges and foreground occlusion in image pixels",
    after_help = "Run `projection-check mcp --root ABSOLUTE_DIR` to serve MCP over stdio"
)]
struct Args {
    #[arg(value_enum)]
    mode: Mode,
    image: PathBuf,
    /// Target edges and foreground polygons (JSON)
    #[arg(long)]
    scene: Option<PathBuf>,
    /// Angular tolerance in degrees
    #[arg(long, default_value_t = 3., allow_negative_numbers = true)]
    tolerance: f64,
    /// Foreground boundary uncertainty radius for area (0 to 32 px)
    #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(i32).range(0..=32))]
    boundary_px: i32,
    /// Fit edge directions to local contrast across all exposed spans
    #[arg(long)]
    refine: bool,
}

#[derive(Deserialize)]
struct Scene {
    #[serde(default)]
    occluders: Vec<Polygon>,
    #[serde(default)]
    families: Vec<Family>,
    #[serde(default)]
    spacing: Vec<spacing::Row>,
    #[serde(default)]
    surface_bands: Vec<surface::Band>,
    #[serde(default, deserialize_with = "present")]
    silhouette: Option<Polygon>,
    scale_tolerance_pct: Option<f64>,
    ground_axes_deg: Option<[f64; 2]>,
}

// Some fields may be omitted but require a value when present.
fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

#[derive(Deserialize)]
struct Family {
    name: String,
    kind: Option<String>,
    edges: Vec<Edge>,
    reference: Option<Reference>,
}

#[derive(Deserialize)]
struct Reference {
    edge: usize,
    length: f64,
}

/// Match all three observed image-coordinate orientations to distinct expected axes.
fn axis_error(mut observed: [f64; 3], ground: [f64; 2]) -> f64 {
    observed.sort_by(f64::total_cmp);
    let expected = [
        (-ground[0]).rem_euclid(180.),
        (-ground[1]).rem_euclid(180.),
        90.,
    ];
    (0..3)
        .map(|shift| {
            let mut sorted = expected;
            sorted.sort_by(f64::total_cmp);
            (0..3)
                .map(|i| {
                    let d = (observed[i] - sorted[(i + shift) % 3]).abs();
                    d.min(180. - d)
                })
                .fold(0., f64::max)
        })
        .fold(f64::INFINITY, f64::min)
}

fn run(args: Args) -> Result<Value, Box<dyn std::error::Error>> {
    let gray = image::decode(&args.image)?;
    if args.mode == Mode::Detect {
        return Ok(detect(&gray)?);
    }
    let scene_path = args
        .scene
        .as_ref()
        .filter(|_| valid_tolerance(args.tolerance))
        .ok_or("Supply --scene and a tolerance between 0 and 30 degrees")?;
    let scene = serde_json::from_str(&fs::read_to_string(scene_path)?)?;
    measure(&args, &gray, scene)
}

fn detect(gray: &Mat) -> opencv::Result<Value> {
    let size = [gray.cols(), gray.rows()];
    let candidates = image::segments(gray)?;
    Ok(json!({"mode":Mode::Detect.name(),"size":size,"candidates":candidates}))
}

fn valid_tolerance(degrees: f64) -> bool {
    (0. < degrees) && (degrees < 30.)
}

fn measure(args: &Args, gray: &Mat, scene: Scene) -> Result<Value, Box<dyn std::error::Error>> {
    let mut report = analyze(args, gray, scene)?;
    report["mode"] = json!(args.mode.name());
    report["size"] = json!([gray.cols(), gray.rows()]);
    Ok(report)
}

fn analyze(args: &Args, gray: &Mat, scene: Scene) -> Result<Value, Box<dyn std::error::Error>> {
    let mode = args.mode.name();
    let tolerance = args.tolerance;
    let [w, h] = [gray.cols() as usize, gray.rows() as usize];
    if args.mode == Mode::Surface
        && (scene.surface_bands.is_empty()
            || !scene.families.is_empty()
            || !scene.spacing.is_empty())
    {
        return Err("surface mode requires surface bands only".into());
    }
    let valid = |p: &Point| (0.0..w as f64).contains(&p[0]) && (0.0..h as f64).contains(&p[1]);
    let foreground = image::raster(gray.size()?, &scene.occluders)?;
    let (evidence, strength) = image::edge_evidence(gray, &foreground)?;
    let evidence = evidence.data_typed::<u8>()?;
    let gradients = if args.refine {
        strength.data_typed::<u8>()?
    } else {
        &[]
    };
    if let Some(limit) = scene.scale_tolerance_pct {
        if mode != "isometric" || limit < 0. {
            return Err("invalid scale tolerance".into());
        }
    }
    if let Some(ground) = scene.ground_axes_deg {
        let diff = |a: f64, b: f64| {
            let d = (a - b).abs();
            d.min(180. - d)
        };
        if mode != "isometric"
            || ground
                .iter()
                .any(|v| !(0. ..180.).contains(v) || diff(*v, 90.) <= tolerance)
            || diff(ground[0], ground[1]) <= tolerance
        {
            return Err(
                "expected two distinct ground axes in [0,180), separated from vertical".into(),
            );
        }
    }
    let mut scales = vec![];
    let mut families = vec![];
    let mut axes = vec![];
    let mut vps: Vec<Point> = vec![];
    let mut insufficient = false;
    let mut inconsistent = false;
    let mut has_finite = false;
    let mut report = json!({});
    for g in scene.families {
        let kind = if mode == "isometric" {
            "parallel"
        } else {
            g.kind.as_deref().unwrap_or("")
        };
        if !matches!(kind, "parallel" | "finite") {
            return Err("expected parallel or finite".into());
        }
        has_finite |= kind == "finite";
        if let Some(r) = &g.reference {
            if mode != "isometric" || r.length <= 0. || r.edge >= g.edges.len() {
                return Err("invalid isometric reference".into());
            }
        }
        let mut edges = vec![];
        let mut samples = vec![];
        for (index, e) in g.edges.into_iter().enumerate() {
            if !e.iter().all(valid) {
                return Err("invalid endpoint".into());
            }
            let (edge, sample) =
                geometry::measure(e, &scene.occluders, w, evidence, gradients, index)?;
            if let Some(r) = g
                .reference
                .as_ref()
                .filter(|r| r.edge == index && sample.is_some())
            {
                let scale = geometry::length(geometry::sub(e[1], e[0])) / r.length;
                if !scale.is_finite() || scale <= 0. {
                    return Err("reference scale outside numeric range".into());
                }
                scales.push(json!({"name":g.name,"edge":index,"px_per_unit":scale}));
            }
            edges.push(edge);
            samples.extend(sample);
        }
        let mut family = fit::fit(&samples, kind == "finite", tolerance);
        insufficient |= family["status"] == "insufficient";
        inconsistent |= family["status"] == "inconsistent";
        if let Some(axis) = family["axis_deg"].as_f64() {
            axes.push(axis);
        }
        if let Some(v) = family.get("vanishing_point") {
            let p: Point = serde_json::from_value(v.clone())?;
            if vps
                .iter()
                .any(|old| geometry::length(geometry::sub(*old, p)) <= 1.)
            {
                inconsistent = true;
                report["warning"] = json!("Distinct direction families share a vanishing point");
            }
            vps.push(p);
        }
        family["name"] = json!(g.name);
        family["kind"] = json!(kind);
        family["edges"] = json!(edges);
        families.push(family);
    }
    if mode == "isometric" {
        insufficient |= families.len() != 3;
        if !scales.is_empty() || scene.scale_tolerance_pct.is_some() {
            report["scale_references"] = json!(scales);
            if scales.len() == 3 && families.len() == 3 {
                let mut values: Vec<_> = scales
                    .iter()
                    .filter_map(|s| s["px_per_unit"].as_f64())
                    .collect();
                values.sort_by(f64::total_cmp);
                let spread = 100. * (values[2] - values[0]) / values[0];
                if !spread.is_finite() {
                    return Err("scale spread outside numeric range".into());
                }
                report["scale_spread_pct"] = json!(spread);
                inconsistent |= scene
                    .scale_tolerance_pct
                    .is_some_and(|limit| spread > limit + 1e-9);
            } else if scene.scale_tolerance_pct.is_some() {
                insufficient = true;
            }
        }
        if families.len() == 3 && axes.len() == 3 {
            axes.sort_by(f64::total_cmp);
            let gaps = [
                axes[1] - axes[0],
                axes[2] - axes[1],
                axes[0] + 180. - axes[2],
            ];
            if let Some(ground) = scene.ground_axes_deg {
                let error = axis_error([axes[0], axes[1], axes[2]], ground);
                inconsistent |= error > tolerance;
                report["ground_axes_deg"] = json!(ground);
                report["max_axis_error_deg"] = json!(error);
            } else {
                inconsistent |= gaps.iter().any(|g| (g - 60.).abs() > tolerance);
            }
            report["axis_gaps_deg"] = json!(gaps);
        }
    } else {
        insufficient |= !has_finite;
    }
    if !scene.spacing.is_empty() {
        let segments = image::segments(gray)?;
        let rows: Result<Vec<_>, _> = scene
            .spacing
            .iter()
            .map(|r| r.measure(mode, [w, h], evidence, &scene.occluders, &segments))
            .collect();
        report["spacing"] = json!(rows?);
    }
    if !scene.surface_bands.is_empty() {
        let images = image::surface_images(gray, &foreground)?;
        let tracking = images.tracking().data_typed::<u8>()?;
        let mut bands = Vec::with_capacity(scene.surface_bands.len());
        for spec in &scene.surface_bands {
            let mut band = spec.measure([w, h], tracking, &scene.occluders)?;
            motif::review(gray, &images, spec, &mut band)?;
            bands.push(band);
        }
        report["surface_bands"] = json!(bands);
    }
    if let Some(silhouette) = scene.silhouette {
        report["area"] = image::area(&foreground, silhouette, args.boundary_px)?;
    }
    report["families"] = json!(families);
    report["status"] = json!(if inconsistent {
        "inconsistent"
    } else if insufficient {
        "insufficient"
    } else {
        "consistent"
    });
    if mode == "surface" {
        let measured = report["surface_bands"].as_array().is_some_and(|bands| {
            bands
                .iter()
                .any(|band| band["intervals"].as_array().is_some_and(|v| !v.is_empty()))
        });
        report["status"] = json!(if measured { "measured" } else { "insufficient" });
    }
    Ok(report)
}
fn main() {
    // The server has its own options. Measurement arguments keep their original grammar.
    let mut arguments = std::env::args_os().skip(1);
    if arguments.next().is_some_and(|first| first == "mcp") {
        mcp::main(arguments);
        return;
    }
    match run(Args::parse()) {
        Ok(report) => println!("{report}"),
        Err(e) => {
            eprintln!("Projection check failed: {e}");
            std::process::exit(2)
        }
    }
}

#[cfg(test)]
mod measured_axes_tests {
    use super::axis_error;
    #[test]
    fn matches_orientation_and_rejects_drift() {
        assert!(axis_error([126., 18.6, 90.], [54., 161.4]) < 0.001);
        assert!(axis_error([123., 18.6, 90.], [54., 161.4]) > 2.9);
    }
}
