use anyhow::{Context, Result, bail, ensure};
use clap::{ArgGroup, Parser};
use image::{AnimationDecoder, DynamicImage, ImageFormat, ImageReader};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs::File,
    io::BufReader,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Parser)]
#[command(about="Inspect media or extract PNG frames for reverse image searches",
    group(ArgGroup::new("selection").args(["inspect","count","interval","at","all_frames"])))]
struct Args {
    media: PathBuf,
    /// Print media dimensions, frame count and timeline without writing files
    #[arg(long)]
    inspect: bool,
    /// Evenly spaced selections by frame index (default: 3)
    #[arg(long, value_parser=clap::value_parser!(u32).range(1..))]
    count: Option<u32>,
    /// Sample the frame displayed at each interval, in seconds
    #[arg(long)]
    interval: Option<f64>,
    /// Seconds on the playback timeline, separated by spaces
    #[arg(long, num_args=1..)]
    at: Vec<f64>,
    /// Export every frame including identical frames
    #[arg(long)]
    all_frames: bool,
    /// Existing directory for a new private frame folder
    #[arg(long)]
    output_parent: Option<PathBuf>,
}

type Reader = BufReader<File>;
fn reader(path: &Path) -> Result<Reader> {
    Ok(BufReader::new(File::open(path)?))
}

fn animation(path: &Path, format: ImageFormat) -> Result<Option<image::Frames<'static>>> {
    Ok(match format {
        ImageFormat::Gif => Some(image::codecs::gif::GifDecoder::new(reader(path)?)?.into_frames()),
        ImageFormat::WebP => {
            let d = image::codecs::webp::WebPDecoder::new(reader(path)?)?;
            d.has_animation().then(|| d.into_frames())
        }
        _ => None,
    })
}

struct Media {
    format: Option<ImageFormat>,
    width: u32,
    height: u32,
    // Presentation start in seconds, relative to the first frame.
    starts: Vec<f64>,
    end: f64,
}

fn number(value: &Value) -> Option<f64> {
    value.as_str()?.parse().ok()
}

fn probe_video(path: &Path) -> Result<Media> {
    let output = Command::new("ffprobe").args(["-v","error","-select_streams","v:0",
        "-show_entries","stream=width,height,duration:frame=best_effort_timestamp_time,pkt_duration_time,duration_time",
        "-of","json","-i"]).arg(path).output().context("Video inspection requires ffprobe on PATH")?;
    ensure!(
        output.status.success(),
        "ffprobe: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let data: Value = serde_json::from_slice(&output.stdout)?;
    let stream = &data["streams"][0];
    let frames = data["frames"].as_array().context("No video frames")?;
    let mut starts = Vec::new();
    for frame in frames {
        starts
            .push(number(&frame["best_effort_timestamp_time"]).context("Missing video timestamp")?);
    }
    let first = *starts.first().context("Empty video")?;
    for time in &mut starts {
        *time -= first;
    }
    ensure!(
        starts.windows(2).all(|w| w[0] <= w[1]),
        "Non-monotonic video timeline"
    );
    let last = frames.last().unwrap();
    let end = number(&last["duration_time"])
        .or_else(|| number(&last["pkt_duration_time"]))
        .filter(|d| *d > 0.0)
        .map(|d| starts.last().unwrap() + d)
        .or_else(|| number(&stream["duration"]))
        .context("Unknown final frame duration")?;
    Ok(Media {
        format: None,
        width: stream["width"].as_u64().context("Missing width")? as u32,
        height: stream["height"].as_u64().context("Missing height")? as u32,
        starts,
        end,
    })
}

fn inspect(path: &Path) -> Result<Media> {
    let r = ImageReader::new(reader(path)?).with_guessed_format()?;
    let Some(format) = r.format() else {
        return probe_video(path);
    };
    let (width, height) = r.into_dimensions()?;
    let mut starts = Vec::new();
    let mut end = 0.0;
    if let Some(frames) = animation(path, format)? {
        for frame in frames {
            let (n, d) = frame?.delay().numer_denom_ms();
            starts.push(end);
            end += n as f64 / (1000.0 * d as f64);
        }
    } else {
        starts.push(0.0);
    }
    ensure!(!starts.is_empty(), "Empty image");
    Ok(Media {
        format: Some(format),
        width,
        height,
        starts,
        end,
    })
}

fn select(media: &Media, args: &Args) -> Result<BTreeSet<usize>> {
    let n = media.starts.len();
    let mut selected = BTreeSet::new();
    if args.all_frames {
        selected.extend(0..n);
    } else if let Some(step) = args.interval {
        ensure!(
            step.is_finite() && step > 0.0,
            "Interval must be finite and positive"
        );
        selected.insert(0);
        for i in 1..n {
            let start = media.starts[i];
            let end = media.starts.get(i + 1).copied().unwrap_or(media.end);
            let tick = ((start / step - 1e-9).ceil().max(0.0)) * step;
            if tick < end - 1e-10 {
                selected.insert(i);
            }
        }
    } else if !args.at.is_empty() {
        for &time in &args.at {
            ensure!(
                time.is_finite() && time >= 0.0 && (time == 0.0 || time < media.end - 1e-10),
                "Timestamp {time} outside media timeline"
            );
            selected.insert(
                media
                    .starts
                    .partition_point(|&t| t <= time + 1e-10)
                    .saturating_sub(1),
            );
        }
    } else {
        let count = n.min(args.count.unwrap_or(3) as usize);
        for i in 0..count {
            selected.insert(i * n / count);
        }
    }
    Ok(selected)
}

fn save_image(frame: DynamicImage, path: &Path) -> Result<()> {
    let frame = if frame.width().max(frame.height()) > 1280 {
        frame.thumbnail(1280, 1280)
    } else {
        frame
    };
    frame.save(path)?;
    Ok(())
}

fn frame_path(dir: &Path, index: usize) -> PathBuf {
    dir.join(format!("frame-{index:06}.png"))
}

fn extract(path: &Path, media: &Media, selected: &BTreeSet<usize>, dir: &Path) -> Result<()> {
    if let Some(format) = media.format {
        if let Some(frames) = animation(path, format)? {
            for (i, frame) in frames.take(selected.last().unwrap() + 1).enumerate() {
                let frame = frame?;
                if selected.contains(&i) {
                    save_image(frame.into_buffer().into(), &frame_path(dir, i))?;
                }
            }
        } else {
            save_image(
                ImageReader::with_format(reader(path)?, format).decode()?,
                &frame_path(dir, 0),
            )?;
        }
    } else {
        // Read the selection from a file to avoid the OS argument length limit.
        let mut filter = tempfile::NamedTempFile::new()?;
        use std::io::Write;
        if selected.len() != media.starts.len() {
            let terms = selected
                .iter()
                .map(|i| format!("eq(n\\,{i})"))
                .collect::<Vec<_>>();
            write!(filter, "select={},", terms.join("+"))?;
        }
        write!(
            filter,
            "scale=w='min(1280,iw)':h='min(1280,ih)':force_original_aspect_ratio=decrease"
        )?;
        let output = Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-i"])
            .arg(path)
            .args(["-map", "0:v:0", "-filter_script:v"])
            .arg(filter.path())
            .args(["-vsync", "0", "-start_number", "0"])
            .arg(dir.join("sample-%09d.png"))
            .output()
            .context("Video extraction requires ffmpeg on PATH")?;
        ensure!(
            output.status.success(),
            "ffmpeg: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        for (order, &i) in selected.iter().enumerate() {
            std::fs::rename(
                dir.join(format!("sample-{order:09}.png")),
                frame_path(dir, i),
            )?;
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let args = Args::parse();
    let media = inspect(&args.media)?;
    let mut result = json!({"width":media.width,"height":media.height,"frames":media.starts.len(),
        "duration_seconds": (media.end*1e9).round()/1e9});
    if !args.inspect {
        let selected = select(&media, &args)?;
        if selected.is_empty() {
            bail!("No frames selected")
        }
        let mut builder = tempfile::Builder::new();
        builder.prefix("reverse-media-");
        let temp = if let Some(parent) = args.output_parent {
            builder.tempdir_in(parent)?
        } else {
            builder.tempdir()?
        };
        let dir = temp.path().canonicalize()?;
        extract(&args.media, &media, &selected, &dir)?;
        result["samples"] = json!(
            selected
                .iter()
                .map(|&i| json!({"index":i,
            "seconds":(media.starts[i]*1e9).round()/1e9,"file":frame_path(&dir,i)}))
                .collect::<Vec<_>>()
        );
        let _ = temp.keep();
    }
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}
