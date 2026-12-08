//! Read-only stdio MCP surface over the shared validators.

use std::{
    env::ArgsOs,
    error::Error,
    fs::{self, File},
    io::{self, Cursor, Read},
    path::{Path, PathBuf},
    process::ExitCode,
    sync::Arc,
};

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
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use crate::{docx, invalid_extension, validate, Check, Fail, Format, Outcome, Warn};

const USAGE: &str = "Usage: document-validator mcp --root <absolute directory>";
const REJECTED: &str = "path must name an existing file inside the approved root";
const STOPPED: &str = "validation stopped unexpectedly";
const CANCELLED: &str = "validation cancelled";
// MCP input budgets. The CLI is unlimited.
const MAX_FILE_BYTES: usize = 32 * 1024 * 1024;
const MAX_XML_PART_BYTES: usize = 16 * 1024 * 1024;
const MAX_ACTIVE_VALIDATIONS: usize = 2;
const MAX_RESULT_BYTES: usize = 16 * 1024;
const TOOLS: [(&str, Format, &str); 3] = [
    (
        "document_validate_pdf",
        Format::Pdf,
        "Check basic PDF structure. Read-only.",
    ),
    (
        "document_validate_docx",
        Format::Docx,
        "Check DOCX structure. Read-only.",
    ),
    (
        "document_validate_apa7",
        Format::Apa7,
        "Check APA 7 signals in Markdown or text. Read-only.",
    ),
];

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Input {
    /// Relative to the approved root, or absolute inside it.
    path: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Apa7Input {
    /// Relative to the approved root, or absolute inside it.
    path: String,
    #[serde(default)]
    require_doi: bool,
}

#[derive(Serialize, JsonSchema)]
struct Validation {
    /// passed, failed or invalid_input
    verdict: String,
    exit_code: u8,
    failures: usize,
    warnings: usize,
    checks: Vec<Check>,
}

impl From<Outcome> for Validation {
    fn from(outcome: Outcome) -> Self {
        Self {
            verdict: match outcome.exit_code {
                0 => "passed",
                1 => "failed",
                _ => "invalid_input",
            }
            .into(),
            exit_code: outcome.exit_code,
            failures: outcome.count(Fail),
            warnings: outcome.count(Warn),
            checks: outcome.checks,
        }
    }
}

struct Root {
    path: PathBuf,
    #[cfg(any(unix, windows))]
    directory: File,
}

impl Root {
    fn new(path: &Path) -> io::Result<Self> {
        if !path.is_absolute() || !path.is_dir() {
            return Err(io::Error::other(
                "--root must be an existing absolute directory",
            ));
        }
        let path = fs::canonicalize(path)?;
        #[cfg(windows)]
        let directory = {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS;

            fs::OpenOptions::new()
                .access_mode(0)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
                .open(&path)?
        };
        Ok(Self {
            #[cfg(windows)]
            directory,
            #[cfg(unix)]
            directory: File::open(&path)?,
            path,
        })
    }

    /// Symlink-free relative path of a regular file inside the root.
    fn resolve(&self, input: &str) -> Option<PathBuf> {
        let path = fs::canonicalize(self.path.join(input)).ok()?;
        let relative = path.strip_prefix(&self.path).ok()?;
        path.is_file().then(|| relative.to_path_buf())
    }

    /// Open without following symlinks, so a swapped path cannot leave the root.
    #[cfg(unix)]
    fn open(&self, relative: &Path) -> io::Result<File> {
        use rustix::fs::{openat, Mode, OFlags};

        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
        let mut current = self.directory.try_clone()?;
        let mut components = relative.components().peekable();
        while let Some(component) = components.next() {
            let flags = if components.peek().is_some() {
                flags | OFlags::DIRECTORY
            } else {
                flags
            };
            let next = openat(&current, component.as_os_str(), flags, Mode::empty())?;
            current = File::from(next);
        }
        if !current.metadata()?.is_file() {
            return Err(io::Error::other("not a regular file"));
        }
        Ok(current)
    }

    #[cfg(windows)]
    fn open(&self, relative: &Path) -> io::Result<File> {
        let file = File::open(self.path.join(relative))?;
        // Check the opened handle before reading, including across reparse-point swaps.
        let approved = final_path(&self.directory)?;
        let actual = final_path(&file)?;
        if !file.metadata()?.is_file()
            || !actual
                .strip_prefix(&approved)
                .is_ok_and(|path| !path.as_os_str().is_empty())
        {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, REJECTED));
        }
        Ok(file)
    }

    #[cfg(not(any(unix, windows)))]
    fn open(&self, _relative: &Path) -> io::Result<File> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "root-verified file access is unavailable",
        ))
    }
}

#[cfg(windows)]
fn final_path(file: &File) -> io::Result<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::{ffi::OsStringExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        GetFinalPathNameByHandleW, FILE_NAME_NORMALIZED, VOLUME_NAME_DOS,
    };

    let mut buffer = vec![0u16; 256];
    loop {
        // The handle is borrowed and the buffer is writable for its advertised capacity.
        let len = unsafe {
            GetFinalPathNameByHandleW(
                file.as_raw_handle(),
                buffer.as_mut_ptr(),
                buffer.len() as u32,
                FILE_NAME_NORMALIZED | VOLUME_NAME_DOS,
            )
        } as usize;
        match len {
            0 => return Err(io::Error::last_os_error()),
            len if len < buffer.len() => return Ok(OsString::from_wide(&buffer[..len]).into()),
            len if len <= 32_768 => buffer.resize(len + 1, 0),
            _ => {
                return Err(io::Error::other(
                    "final path exceeds the Windows path limit",
                ))
            }
        }
    }
}

#[derive(Debug)]
enum ReadError {
    Io(io::Error),
    Limit,
    Cancelled,
}

fn cancellation(token: &CancellationToken) -> Result<(), String> {
    if token.is_cancelled() {
        Err(CANCELLED.into())
    } else {
        Ok(())
    }
}

fn read_bounded(
    mut file: impl Read,
    limit: usize,
    token: &CancellationToken,
) -> Result<Vec<u8>, ReadError> {
    let mut buffer = [0; 16 * 1024];
    let mut data = Vec::new();
    loop {
        if token.is_cancelled() {
            return Err(ReadError::Cancelled);
        }
        let remaining = limit - data.len();
        let length = buffer.len().min(remaining + 1);
        let count = match file.read(&mut buffer[..length]) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            result => result.map_err(ReadError::Io)?,
        };
        if count == 0 {
            return Ok(data);
        }
        if count > remaining {
            return Err(ReadError::Limit);
        }
        data.extend_from_slice(&buffer[..count]);
    }
}

fn load(root: &Root, input: &str, token: &CancellationToken) -> Result<Vec<u8>, String> {
    cancellation(token)?;
    let relative = root.resolve(input).ok_or_else(|| REJECTED.to_string())?;
    cancellation(token)?;
    let file = root
        .open(&relative)
        .map_err(|error| format!("cannot open file: {error}"))?;
    read_bounded(file, MAX_FILE_BYTES, token).map_err(|error| match error {
        ReadError::Limit => format!("input budget exceeded: file is over {MAX_FILE_BYTES} bytes"),
        ReadError::Io(error) => format!("cannot read file: {error}"),
        ReadError::Cancelled => CANCELLED.into(),
    })
}

fn read_xml(
    file: &mut dyn Read,
    part: &str,
    token: &CancellationToken,
) -> Result<Option<Vec<u8>>, String> {
    match read_bounded(file, MAX_XML_PART_BYTES, token) {
        Ok(data) => Ok(Some(data)),
        Err(ReadError::Io(_)) => Ok(None),
        Err(ReadError::Cancelled) => Err(CANCELLED.into()),
        Err(ReadError::Limit) => Err(format!(
            "input budget exceeded: {part} is over {MAX_XML_PART_BYTES} decompressed bytes"
        )),
    }
}

async fn with_slot<T: Send + 'static>(
    slots: Arc<Semaphore>,
    token: CancellationToken,
    work: impl FnOnce(&CancellationToken) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let slot = tokio::select! {
        biased;
        _ = token.cancelled() => return Err(CANCELLED.into()),
        slot = slots.acquire_owned() => slot.map_err(|_| STOPPED.to_string())?,
    };
    let worker_token = token.clone();
    let mut worker = tokio::task::spawn_blocking(move || {
        // Keep the permit until the worker exits, even if the caller cancels.
        let _slot = slot;
        cancellation(&worker_token)?;
        work(&worker_token)
    });
    tokio::select! {
        biased;
        _ = token.cancelled() => {
            worker.abort();
            Err(CANCELLED.into())
        },
        result = &mut worker => result.map_err(|_| STOPPED.to_string())?,
    }
}

struct Server {
    root: Arc<Root>,
    slots: Arc<Semaphore>,
}

impl Server {
    async fn validate(
        &self,
        format: Format,
        arguments: JsonObject,
        token: CancellationToken,
    ) -> Result<Validation, String> {
        let (input, require_doi) = if matches!(format, Format::Apa7) {
            let input: Apa7Input = parse(arguments)?;
            (input.path, input.require_doi)
        } else {
            (parse::<Input>(arguments)?.path, false)
        };
        let root = Arc::clone(&self.root);
        with_slot(Arc::clone(&self.slots), token, move |token| {
            let data = load(&root, &input, token)?;
            cancellation(token)?;
            let path = Path::new(&input);
            let outcome = if let Some(outcome) = invalid_extension(format, path) {
                outcome
            } else if matches!(format, Format::Docx) {
                docx::validate_parts(Cursor::new(data), |source, part| {
                    read_xml(source, part, token)
                })?
            } else {
                validate(format, path, require_doi, || Ok(Cursor::new(data)))
            };
            cancellation(token)?;
            Ok(outcome.into())
        })
        .await
    }
}

fn parse<T: DeserializeOwned>(arguments: JsonObject) -> Result<T, String> {
    serde_json::from_value(arguments.into())
        .map_err(|error| format!("Invalid tool arguments: {error}"))
}

fn definition((name, format, description): (&'static str, Format, &'static str)) -> Tool {
    let schema = if matches!(format, Format::Apa7) {
        schema_for_type::<Apa7Input>()
    } else {
        schema_for_type::<Input>()
    };
    Tool::new(name, description, schema)
        .with_raw_output_schema(schema_for_output::<Validation>())
        .with_annotations(ToolAnnotations::from_raw(
            None,
            Some(true),
            Some(false),
            Some(true),
            Some(false),
        ))
}

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build()).with_server_info(
            Implementation::new(env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION")),
        )
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(
            TOOLS.into_iter().map(definition).collect(),
        ))
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        TOOLS
            .into_iter()
            .find(|tool| tool.0 == name)
            .map(definition)
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let Some((_, format, _)) = TOOLS.into_iter().find(|tool| tool.0 == request.name) else {
            return Err(ErrorData::invalid_params("unknown tool", None));
        };
        let result = match self
            .validate(format, request.arguments.unwrap_or_default(), context.ct)
            .await
        {
            Ok(validation) => CallToolResult::structured(
                serde_json::to_value(validation)
                    .map_err(|error| ErrorData::internal_error(error.to_string(), None))?,
            ),
            Err(message) if message.len() <= MAX_RESULT_BYTES => {
                CallToolResult::error(vec![ContentBlock::text(message)])
            }
            Err(_) => result_over_budget(),
        };
        Ok(bounded_result(result)?.into())
    }
}

fn bounded_result(result: CallToolResult) -> Result<CallToolResult, ErrorData> {
    let payload = serde_json::to_vec(&result)
        .map_err(|error| ErrorData::internal_error(error.to_string(), None))?;
    if payload.len() > MAX_RESULT_BYTES {
        return Ok(result_over_budget());
    }
    Ok(result)
}

fn result_over_budget() -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(
        "validation result exceeded the output budget",
    )])
}

async fn serve(server: Server) -> Result<(), Box<dyn Error>> {
    server
        .serve(rmcp::transport::stdio())
        .await?
        .waiting()
        .await?;
    Ok(())
}

pub(crate) fn run(mut args: std::iter::Skip<ArgsOs>) -> ExitCode {
    let first = args.next();
    let root = match first.as_ref().and_then(|flag| flag.to_str()) {
        Some("-h" | "--help") => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Some("--root") => args.next().filter(|_| args.next().is_none()),
        _ => None,
    };
    let Some(root) = root else {
        eprintln!("{USAGE}");
        return 2.into();
    };
    let root = match Root::new(Path::new(&root)) {
        Ok(root) => Arc::new(root),
        Err(error) => {
            eprintln!("{error}\n{USAGE}");
            return 2.into();
        }
    };
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(Into::into)
        .and_then(|runtime| {
            let slots = Arc::new(Semaphore::new(MAX_ACTIVE_VALIDATIONS));
            runtime.block_on(serve(Server { root, slots }))
        });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_budget_stops_an_endlessly_growing_input() {
        let token = CancellationToken::new();
        assert!(matches!(
            read_bounded(io::repeat(0), 16, &token),
            Err(ReadError::Limit)
        ));
        assert_eq!(read_bounded(&[0; 16][..], 16, &token).unwrap().len(), 16);
        token.cancel();
        assert!(matches!(
            read_bounded(io::repeat(0), 16, &token),
            Err(ReadError::Cancelled)
        ));
    }

    #[tokio::test]
    async fn cancelled_waiter_never_runs_and_active_worker_keeps_its_slot() {
        use std::sync::mpsc;
        use std::time::Duration;
        use tokio::sync::oneshot;
        use tokio::time::timeout;

        let slots = Arc::new(Semaphore::new(1));
        let active_token = CancellationToken::new();
        let (started, start) = oneshot::channel();
        let (release, released) = mpsc::channel();
        let active = tokio::spawn(with_slot(
            Arc::clone(&slots),
            active_token.clone(),
            move |_| {
                started.send(()).unwrap();
                released.recv_timeout(Duration::from_secs(5)).unwrap();
                Ok(())
            },
        ));
        timeout(Duration::from_secs(5), start)
            .await
            .unwrap()
            .unwrap();

        let queued_token = CancellationToken::new();
        let queued = with_slot(Arc::clone(&slots), queued_token.clone(), |_| {
            panic!("cancelled queued work started");
        });
        tokio::pin!(queued);
        assert!(timeout(Duration::from_millis(10), &mut queued)
            .await
            .is_err());

        queued_token.cancel();
        assert_eq!(queued.await, Err::<(), _>(CANCELLED.into()));
        active_token.cancel();
        assert_eq!(active.await.unwrap(), Err(CANCELLED.into()));
        assert_eq!(slots.available_permits(), 0);

        release.send(()).unwrap();
        let permit = timeout(Duration::from_secs(5), slots.acquire())
            .await
            .unwrap()
            .unwrap();
        drop(permit);
        assert_eq!(slots.available_permits(), 1);
    }

    #[test]
    fn results_over_budget_return_a_tool_error() {
        let validation = Validation {
            verdict: "passed".into(),
            exit_code: 0,
            failures: 0,
            warnings: 0,
            checks: vec![Check {
                severity: crate::Info,
                check: "fixture".into(),
                detail: "x".repeat(MAX_RESULT_BYTES),
            }],
        };
        let original = CallToolResult::structured(serde_json::to_value(validation).unwrap());
        let result = bounded_result(original).unwrap();
        assert_eq!(result.is_error, Some(true));
        assert!(result.structured_content.is_none());
    }
}
