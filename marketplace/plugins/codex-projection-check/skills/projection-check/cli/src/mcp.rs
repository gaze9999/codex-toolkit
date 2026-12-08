//! Serve the in-process analysis to MCP clients over stdio.
use crate::{image, Args, Mode, Scene};
use clap::Parser;
use opencv::prelude::*;
use rmcp::{
    handler::server::common::{schema_for_output, schema_for_type},
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
        JsonObject, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig,
        Tool, ToolAnnotations,
    },
    service::RequestContext,
    ErrorData, RoleServer, ServerHandler, ServiceExt,
};
use schemars::JsonSchema;
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    error::Error,
    ffi::OsString,
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
    pin::Pin,
    process::Command,
    sync::Arc,
    task::{ready, Context, Poll},
};
use tokio::{
    io::{AsyncRead, ReadBuf},
    sync::Semaphore,
};

const DETECT: &str = "projection_detect";
const MEASURE: &str = "projection_measure";

const MAX_MESSAGE_BYTES: usize = 1 << 20;
const MAX_IMAGE_BYTES: usize = 32 << 20;
const MAX_IMAGE_PIXELS: i64 = 40_000_000;
const PIXEL_LIMIT_ENV: &str = "OPENCV_IO_MAX_IMAGE_PIXELS";
const MAX_SCENE_BYTES: usize = 256 << 10;
const MAX_SCENE_ARRAY: usize = 256;
const MAX_SCENE_NUMBERS: usize = 4096;
const MAX_RESULT_BYTES: usize = 2 << 20;
const MAX_ERROR_CHARS: usize = 2048;

#[derive(Parser)]
#[command(
    name = "projection-check mcp",
    about = "Serve projection measurements over MCP stdio"
)]
struct Options {
    /// Absolute directory containing the images and scene files that tools may read
    #[arg(long, value_name = "ABSOLUTE_DIR")]
    root: PathBuf,
}

pub fn main(arguments: impl Iterator<Item = OsString>) {
    let name = OsString::from("projection-check mcp");
    let options = Options::parse_from(std::iter::once(name).chain(arguments));
    if let Err(e) = serve_bounded(&options.root) {
        eprintln!("Projection check failed: {e}");
        std::process::exit(2)
    }
}

fn serve_bounded(root: &Path) -> Result<(), Box<dyn Error>> {
    let limit = MAX_IMAGE_PIXELS.to_string();
    if std::env::var(PIXEL_LIMIT_ENV).as_deref() == Ok(limit.as_str()) {
        return serve(root);
    }
    // OpenCV reads this limit while loading the native library, before main.
    let mut command = Command::new(std::env::current_exe()?);
    command
        .args(["mcp", "--root"])
        .arg(root)
        .env(PIXEL_LIMIT_ENV, limit);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(command.exec().into())
    }
    #[cfg(not(unix))]
    {
        let status = command.status()?;
        std::process::exit(status.code().unwrap_or(2))
    }
}

fn serve(root: &Path) -> Result<(), Box<dyn Error>> {
    let server = Server {
        workspace: Workspace::new(root)?,
        busy: Arc::new(Semaphore::new(1)),
    };
    let busy = server.busy.clone();
    // The SDK uses timers while it drains outstanding responses.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()?;
    let result: Result<(), Box<dyn Error>> = runtime.block_on(async {
        let (reader, writer) = rmcp::transport::stdio();
        let reader = LineLimit { reader, length: 0 };
        server.serve((reader, writer)).await?.waiting().await?;
        Ok(())
    });
    // Let a running analysis leave OpenCV before the process tears down.
    let _idle = runtime.block_on(busy.acquire());
    // A terminal read may still be blocked if the service stopped before EOF.
    runtime.shutdown_background();
    result
}

/// Bound the size of one newline-delimited protocol message.
struct LineLimit<R> {
    reader: R,
    length: usize,
}

impl<R: AsyncRead + Unpin> AsyncRead for LineLimit<R> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let before = buffer.filled().len();
        ready!(Pin::new(&mut this.reader).poll_read(cx, buffer))?;
        for &byte in &buffer.filled()[before..] {
            this.length = if byte == b'\n' { 0 } else { this.length + 1 };
            if this.length > MAX_MESSAGE_BYTES {
                let message = "MCP message exceeds 1 MiB";
                eprintln!("Projection check failed: {message}");
                return Poll::Ready(Err(io::Error::new(io::ErrorKind::InvalidData, message)));
            }
        }
        Poll::Ready(Ok(()))
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct DetectInput {
    /// Image file inside the configured root, relative to it or absolute
    image: String,
}

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum MeasureMode {
    Isometric,
    Perspective,
    Surface,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct MeasureInput {
    /// Image file inside the configured root, relative to it or absolute
    image: String,
    mode: MeasureMode,
    /// Inline scene object. Supply exactly one of scene and scene_file.
    /// Fields: families, occluders, silhouette, spacing, surface_bands,
    /// scale_tolerance_pct, ground_axes_deg
    scene: Option<JsonObject>,
    /// Scene JSON file inside the configured root. Supply exactly one of scene and scene_file.
    scene_file: Option<String>,
    /// Angular tolerance in degrees
    #[serde(default = "default_tolerance")]
    #[schemars(extend("exclusiveMinimum" = 0, "exclusiveMaximum" = 30))]
    tolerance: f64,
    /// Foreground boundary uncertainty radius for area, in pixels
    #[serde(default)]
    #[schemars(range(min = 0, max = 32))]
    boundary_px: u8,
    /// Fit edge directions to local contrast across all exposed spans
    #[serde(default)]
    refine: bool,
}

fn default_tolerance() -> f64 {
    3.
}

fn parse<T: DeserializeOwned>(arguments: JsonObject) -> Result<T, String> {
    serde_json::from_value(Value::Object(arguments))
        .map_err(|e| format!("Invalid tool arguments: {e}"))
}

#[derive(Clone)]
struct Workspace {
    root: PathBuf,
    #[cfg(unix)]
    directory: Arc<File>,
}

impl Workspace {
    fn new(root: &Path) -> Result<Self, String> {
        if !root.is_absolute() {
            return Err("--root requires an absolute directory".into());
        }
        let root = root
            .canonicalize()
            .map_err(|e| format!("--root cannot be resolved: {e}"))?;
        let home = std::env::home_dir().and_then(|p| p.canonicalize().ok());
        if !root.is_dir() || root.parent().is_none() || home.as_ref() == Some(&root) {
            return Err("--root must be a project or image directory".into());
        }
        #[cfg(unix)]
        let directory = Arc::new(
            open_relative(
                &File::open("/").map_err(|e| e.to_string())?,
                root.strip_prefix("/").map_err(|e| e.to_string())?,
                true,
            )
            .map_err(|e| format!("--root could not be opened: {e}"))?,
        );
        Ok(Self {
            root,
            #[cfg(unix)]
            directory,
        })
    }

    #[cfg(unix)]
    fn open(&self, path: &Path) -> io::Result<File> {
        let relative = path.strip_prefix(&self.root).map_err(io::Error::other)?;
        open_relative(&self.directory, relative, false)
    }

    #[cfg(windows)]
    fn open(&self, path: &Path) -> io::Result<File> {
        let file = File::open(path)?;
        if !windows_final_path(&file)?.starts_with(&self.root) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "path is outside the configured root",
            ));
        }
        Ok(file)
    }

    #[cfg(not(any(unix, windows)))]
    fn open(&self, _path: &Path) -> io::Result<File> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "MCP file access requires Unix or Windows",
        ))
    }

    /// Resolve symlinks and parent components before checking containment.
    fn read(&self, value: &str, what: &str, limit: usize) -> Result<(PathBuf, Vec<u8>), String> {
        let path = self
            .root
            .join(value)
            .canonicalize()
            .map_err(|_| format!("{what} path cannot be resolved"))?;
        if !path.starts_with(&self.root) {
            return Err(format!("{what} path is outside the configured root"));
        }
        if !path.is_file() {
            return Err(format!("{what} is not a regular file"));
        }
        let mut bytes = vec![];
        let file = self
            .open(&path)
            .map_err(|e| format!("{what} could not be opened: {e}"))?;
        if !file
            .metadata()
            .map_err(|e| format!("{what} could not be inspected: {e}"))?
            .is_file()
        {
            return Err(format!("{what} is not a regular file"));
        }
        file.take(limit as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("{what} could not be read: {e}"))?;
        if bytes.len() > limit {
            return Err(format!("{what} exceeds {limit} bytes"));
        }
        Ok((path, bytes))
    }

    fn image(&self, value: &str) -> Result<(PathBuf, Mat), String> {
        let (path, bytes) = self.read(value, "Image", MAX_IMAGE_BYTES)?;
        let gray = image::decode_bytes(&bytes).map_err(|e| {
            let message = e.to_string();
            if message.contains("CV_IO_MAX_IMAGE_PIXELS") {
                format!("Image exceeds {MAX_IMAGE_PIXELS} pixels")
            } else {
                message
            }
        })?;
        if i64::from(gray.cols()) * i64::from(gray.rows()) > MAX_IMAGE_PIXELS {
            return Err(format!("Image exceeds {MAX_IMAGE_PIXELS} pixels"));
        }
        Ok((path, gray))
    }

    fn scene(&self, inline: Option<JsonObject>, file: Option<String>) -> Result<Scene, String> {
        let invalid = |e: serde_json::Error| format!("Invalid scene: {e}");
        match (inline, file) {
            (Some(object), None) => {
                let value = Value::Object(object);
                if value.to_string().len() > MAX_SCENE_BYTES {
                    return Err(format!("Scene exceeds {MAX_SCENE_BYTES} bytes"));
                }
                check_scene(&value)?;
                serde_json::from_value(value).map_err(invalid)
            }
            (None, Some(file)) => {
                let (_, bytes) = self.read(&file, "Scene file", MAX_SCENE_BYTES)?;
                check_scene(&serde_json::from_slice(&bytes).map_err(invalid)?)?;
                // Parse the text itself so duplicate fields fail as they do in the CLI.
                serde_json::from_slice(&bytes).map_err(invalid)
            }
            _ => Err("Supply exactly one of scene and scene_file".into()),
        }
    }

    fn detect(&self, input: DetectInput) -> Result<Value, String> {
        let (_, gray) = self.image(&input.image)?;
        crate::detect(&gray).map_err(|e| e.to_string())
    }

    fn measure(&self, input: MeasureInput) -> Result<Value, String> {
        if !crate::valid_tolerance(input.tolerance) {
            return Err("tolerance must be between 0 and 30 degrees".into());
        }
        if input.boundary_px > 32 {
            return Err("boundary_px must be between 0 and 32".into());
        }
        let scene = self.scene(input.scene, input.scene_file)?;
        let (path, gray) = self.image(&input.image)?;
        let args = Args {
            mode: match input.mode {
                MeasureMode::Isometric => Mode::Isometric,
                MeasureMode::Perspective => Mode::Perspective,
                MeasureMode::Surface => Mode::Surface,
            },
            image: path,
            scene: None,
            tolerance: input.tolerance,
            boundary_px: input.boundary_px.into(),
            refine: input.refine,
        };
        crate::measure(&args, &gray, scene).map_err(|e| e.to_string())
    }

    fn call(&self, tool: &str, arguments: JsonObject) -> Result<Value, String> {
        let report = if tool == DETECT {
            self.detect(parse(arguments)?)?
        } else {
            self.measure(parse(arguments)?)?
        };
        if report.to_string().len() > MAX_RESULT_BYTES {
            return Err(format!(
                "Result exceeds {MAX_RESULT_BYTES} bytes; select a smaller image or scene"
            ));
        }
        Ok(report)
    }
}

#[cfg(unix)]
fn open_relative(directory: &File, relative: &Path, terminal_directory: bool) -> io::Result<File> {
    use rustix::fs::{openat, Mode, OFlags};
    use std::path::Component;

    let base = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
    let mut current = directory.try_clone()?;
    let mut components = relative.components().peekable();
    while let Some(component) = components.next() {
        let Component::Normal(name) = component else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid relative path",
            ));
        };
        let flags = if terminal_directory || components.peek().is_some() {
            base | OFlags::DIRECTORY
        } else {
            base
        };
        current = File::from(openat(&current, name, flags, Mode::empty())?);
    }
    Ok(current)
}

#[cfg(windows)]
fn windows_final_path(file: &File) -> io::Result<PathBuf> {
    use std::{
        ffi::OsString,
        os::windows::{ffi::OsStringExt, io::AsRawHandle},
    };
    use windows_sys::Win32::Storage::FileSystem::GetFinalPathNameByHandleW;

    let mut path = vec![0u16; 260];
    loop {
        // The handle stays open and path is writable for the reported capacity.
        let length = unsafe {
            GetFinalPathNameByHandleW(
                file.as_raw_handle(),
                path.as_mut_ptr(),
                path.len() as u32,
                0,
            )
        } as usize;
        if length == 0 {
            return Err(io::Error::last_os_error());
        }
        if length < path.len() {
            return Ok(PathBuf::from(OsString::from_wide(&path[..length])));
        }
        path.resize(length + 1, 0);
    }
}

/// Reject misspelled fields and oversized collections before analysis. The CLI
/// ignores unknown scene fields, so these checks apply to tool input only.
/// Keep the field lists aligned with the scene types.
fn check_scene(scene: &Value) -> Result<(), String> {
    check_fields(
        scene,
        "scene",
        &[
            "occluders",
            "families",
            "spacing",
            "surface_bands",
            "silhouette",
            "scale_tolerance_pct",
            "ground_axes_deg",
        ],
    )?;
    for (section, limit, fields, reference) in [
        (
            "families",
            16,
            &["name", "kind", "edges", "reference"][..],
            &["edge", "length"][..],
        ),
        (
            "spacing",
            32,
            &[
                "name",
                "baseline",
                "members",
                "vanishing_point",
                "parallel",
                "tolerance_pct",
                "reference",
                "landmark_role",
            ],
            &["member_pair", "length", "unit"],
        ),
        (
            "surface_bands",
            16,
            &[
                "name",
                "contours",
                "marks",
                "y",
                "profile_half_width",
                "motif_half_height_px",
                "ridge",
            ],
            &[],
        ),
    ] {
        let Some(items) = scene.get(section).and_then(Value::as_array) else {
            continue;
        };
        if items.len() > limit {
            return Err(format!("scene {section} accepts at most {limit} entries"));
        }
        for item in items {
            check_fields(item, section, fields)?;
            if let Some(value) = item.get("reference").filter(|v| !v.is_null()) {
                check_fields(value, "reference", reference)?;
            }
        }
    }
    check_size(scene, &mut 0)
}

fn check_fields(value: &Value, at: &str, allowed: &[&str]) -> Result<(), String> {
    let object = value
        .as_object()
        .ok_or_else(|| format!("Invalid scene: {at} entries must be objects"))?;
    match object.keys().find(|key| !allowed.contains(&key.as_str())) {
        Some(key) => Err(format!("Invalid scene: unknown field `{key}` in {at}")),
        None => Ok(()),
    }
}

fn check_size(value: &Value, numbers: &mut usize) -> Result<(), String> {
    match value {
        Value::Number(_) => {
            *numbers += 1;
            if *numbers > MAX_SCENE_NUMBERS {
                return Err(format!(
                    "scene accepts at most {MAX_SCENE_NUMBERS} numbers; split the scene"
                ));
            }
        }
        Value::Array(items) => {
            if items.len() > MAX_SCENE_ARRAY {
                return Err(format!(
                    "scene arrays accept at most {MAX_SCENE_ARRAY} entries"
                ));
            }
            for item in items {
                check_size(item, numbers)?;
            }
        }
        Value::Object(fields) => {
            for item in fields.values() {
                check_size(item, numbers)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn definitions() -> [Tool; 2] {
    [
        (
            DETECT,
            "Detect candidate line segments. Returns display-oriented image size and pixel \
             coordinates with a top-left origin.",
            schema_for_type::<DetectInput>(),
        ),
        (
            MEASURE,
            "Measure an annotated scene in isometric, perspective or surface mode. Coordinates \
             are display-oriented pixels with a top-left origin.",
            schema_for_type::<MeasureInput>(),
        ),
    ]
    .map(|(name, description, schema)| {
        Tool::new(name, description, schema)
            .with_raw_output_schema(schema_for_output::<BTreeMap<String, Value>>())
            .with_annotations(ToolAnnotations::from_raw(
                None,
                Some(true),
                Some(false),
                Some(true),
                Some(false),
            ))
    })
}

struct Server {
    workspace: Workspace,
    // One analysis at a time bounds decoded images and OpenCV working memory.
    busy: Arc<Semaphore>,
}

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build()).with_server_info(
            Implementation::new("projection-check", env!("CARGO_PKG_VERSION")),
        )
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(definitions().into()))
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        definitions().into_iter().find(|tool| tool.name == name)
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        if self.get_tool(&request.name).is_none() {
            let message = format!("Unknown tool {}", request.name);
            return Err(ErrorData::invalid_params(message, None));
        }
        let permit = tokio::select! {
            biased;
            _ = context.ct.cancelled() => None,
            permit = self.busy.clone().acquire_owned() => permit.ok(),
        };
        let result = match permit {
            Some(permit) => {
                let workspace = self.workspace.clone();
                let arguments = request.arguments.unwrap_or_default();
                tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    workspace.call(&request.name, arguments)
                })
                .await
                .unwrap_or_else(|_| Err("Analysis stopped unexpectedly".into()))
            }
            None => Err("Request cancelled".into()),
        };
        let response = match result {
            Ok(report) => CallToolResult::structured(report),
            Err(message) => {
                let message: String = message.chars().take(MAX_ERROR_CHARS).collect();
                CallToolResult::error(vec![ContentBlock::text(message)])
            }
        };
        Ok(response.into())
    }
}
