//! Stdio MCP server around process-owned previews and per-call project roots.
//! The rmcp SDK owns the handshake, transport, discovery and dispatch.
use crate::{Previews, Workspace};
use mcp_support::{
    malformed_tool_call,
    stdio::{self, EndOfInput, Stdio},
};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, CustomRequest,
    CustomResult, Implementation, ListToolsResult, PaginatedRequestParams,
    ProgressNotificationParam, ProgressToken, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler};
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

const INSTRUCTIONS: &str = "Provide an authorized project root for each inspection, artifact or preview-start call. Preview jobs keep their own file snapshots and are controlled by job_id. No shell execution, framework migration or engine installation. Preview HTML runs in the browser; approve its source and network behavior. Main selects the project toolchain.";

fn tools() -> Value {
    let read = json!({"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false});
    let write = json!({"readOnlyHint":false,"destructiveHint":false,"idempotentHint":false,"openWorldHint":false});
    let strings = json!({"type":"array","items":{"type":"string"}});
    json!([
        {"name":"visual_inspect","description":"Read framework/dependency declarations in this call's authorized project root; never run scripts.",
            "annotations":read,"inputSchema":{"type":"object","additionalProperties":false,"required":["root"],"properties":{"root":{"type":"string"}}}},
        {"name":"visual_artifacts","description":"Hash explicit files relative to this call's authorized root; no file contents returned.",
            "annotations":read,"inputSchema":{"type":"object","additionalProperties":false,"required":["root","paths"],
                "properties":{"root":{"type":"string"},"paths":strings}}},
        {"name":"visual_preview_start","description":"Snapshot explicit files within this call's authorized root into an owned loopback preview. Select only authorized public browser assets, never secrets. No directory listing or arbitrary commands.",
            "annotations":write,"inputSchema":{"type":"object","additionalProperties":false,"required":["root","entry","files"],
                "properties":{"root":{"type":"string"},"entry":{"type":"string"},"files":strings}}},
        {"name":"visual_preview_status","description":"Inspect a preview owned by this MCP process.",
            "annotations":read,"inputSchema":{"type":"object","additionalProperties":false,"required":["job_id"],"properties":{"job_id":{"type":"string"}}}},
        {"name":"visual_preview_stop","description":"Stop only this process's preview job and release its listener.",
            "annotations":write,"inputSchema":{"type":"object","additionalProperties":false,"required":["job_id"],"properties":{"job_id":{"type":"string"}}}}
    ])
}

fn definitions() -> Result<Vec<Tool>, ErrorData> {
    serde_json::from_value(tools())
        .map_err(|error| ErrorData::internal_error(error.to_string(), None))
}

/// A call whose arguments have the declared names and types.
enum Operation {
    Inspect(String),
    Artifacts(String, Vec<String>),
    Start(String, String, Vec<String>),
    Status(String),
    Stop(String),
}

fn parse(name: &str, args: &Value) -> Result<Operation, String> {
    let empty = serde_json::Map::new();
    let fields = match args {
        Value::Null => &empty,
        Value::Object(fields) => fields,
        _ => return Err("arguments must be an object".into()),
    };
    let allowed: &[&str] = match name {
        "visual_inspect" => &["root"],
        "visual_artifacts" => &["root", "paths"],
        "visual_preview_start" => &["root", "entry", "files"],
        "visual_preview_status" | "visual_preview_stop" => &["job_id"],
        _ => return Err("Unknown tool".into()),
    };
    if let Some(key) = fields.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(format!("Unknown argument {key}"));
    }
    if let Some(key) = allowed.iter().find(|key| !fields.contains_key(**key)) {
        return Err(format!("{key} is required"));
    }
    let text = |key: &str| {
        fields[key]
            .as_str()
            .map(str::to_string)
            .ok_or(format!("{key} must be a string"))
    };
    let list = |key: &str| -> Result<Vec<String>, String> {
        fields[key]
            .as_array()
            .ok_or(format!("{key} must be a list of strings"))?
            .iter()
            .map(|item| {
                item.as_str()
                    .map(str::to_string)
                    .ok_or(format!("{key} must be a list of strings"))
            })
            .collect()
    };
    Ok(match name {
        "visual_inspect" => Operation::Inspect(text("root")?),
        "visual_artifacts" => Operation::Artifacts(text("root")?, list("paths")?),
        "visual_preview_start" => Operation::Start(text("root")?, text("entry")?, list("files")?),
        "visual_preview_status" => Operation::Status(text("job_id")?),
        _ => Operation::Stop(text("job_id")?),
    })
}

fn run(previews: &Previews, operation: Operation, cancelled: &dyn Fn() -> bool) -> Value {
    let outcome = match operation {
        Operation::Status(id) => return previews.status(&id),
        Operation::Stop(id) => return previews.stop(&id),
        Operation::Inspect(root) => Workspace::new(&root).and_then(|workspace| workspace.inspect()),
        Operation::Artifacts(root, paths) => {
            Workspace::new(&root).and_then(|workspace| workspace.artifacts(&paths))
        }
        Operation::Start(root, entry, files) => Workspace::new(&root)
            .and_then(|workspace| previews.start_unless(&workspace, &entry, &files, cancelled)),
    };
    outcome.unwrap_or_else(|_| json!({"status": "local_error"}))
}

/// Tool result, or an argument error for malformed calls.
pub fn call(previews: &Previews, name: &str, args: &Value) -> Result<Value, String> {
    parse(name, args).map(|operation| run(previews, operation, &|| false))
}

/// Sends one step of an opted-in preview start; a closed peer is handled by the session.
async fn progress(
    context: &RequestContext<RoleServer>,
    token: Option<&ProgressToken>,
    step: u8,
    message: &str,
) {
    if let Some(token) = token {
        let update = ProgressNotificationParam::new(token.clone(), f64::from(step))
            .with_total(2.0)
            .with_message(message);
        let _ = context.peer.notify_progress(update).await;
    }
}

struct Server {
    previews: Arc<Previews>,
    /// Blocking tool work, awaited before the session releases its previews.
    work: TaskTracker,
    /// Set once the client can no longer send or receive.
    disconnected: CancellationToken,
}

impl Server {
    async fn execute(
        &self,
        operation: Operation,
        context: &RequestContext<RoleServer>,
    ) -> Result<Value, ErrorData> {
        let starting = matches!(operation, Operation::Start(..));
        let token = context.meta.get_progress_token().filter(|_| starting);
        progress(context, token.as_ref(), 1, "Preview start accepted").await;

        let previews = self.previews.clone();
        let (request, disconnected) = (context.ct.clone(), self.disconnected.clone());
        let result = self
            .work
            .spawn_blocking(move || {
                run(&previews, operation, &|| {
                    request.is_cancelled() || disconnected.is_cancelled()
                })
            })
            .await
            .map_err(|error| ErrorData::internal_error(error.to_string(), None))?;

        if starting && result["status"] == "ready" {
            progress(context, token.as_ref(), 2, "Preview ready").await;
            // A cancelled request never delivers its job ID, so nobody could stop this job.
            if context.ct.is_cancelled() {
                if let Some(id) = result["job_id"].as_str() {
                    self.previews.stop(id);
                }
            }
        }
        Ok(result)
    }

    async fn invoke(
        &self,
        name: String,
        args: Value,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let response = match parse(&name, &args) {
            Ok(operation) => CallToolResult::structured(self.execute(operation, &context).await?),
            Err(message) => CallToolResult::error(vec![ContentBlock::text(message)]),
        };
        Ok(response)
    }
}

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("Visual Runtime", crate::VERSION))
            .with_instructions(INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(definitions()?))
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        definitions()
            .ok()?
            .into_iter()
            .find(|tool| tool.name == name)
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let args = request.arguments.map_or(Value::Null, Value::Object);
        self.invoke(request.name.into_owned(), args, context)
            .await
            .map(Into::into)
    }

    async fn on_custom_request(
        &self,
        request: CustomRequest,
        context: RequestContext<RoleServer>,
    ) -> Result<CustomResult, ErrorData> {
        malformed_tool_call(
            request,
            context.protocol_version(),
            "Tool name is required",
            |name, args| self.invoke(name, args, context),
        )
        .await
    }
}

// Longest accepted message, including its newline.
const MESSAGE_LIMIT: u64 = 1024 * 1024;

/// Runs one MCP session, then closes every preview it still owns.
async fn session<R, W>(previews: Arc<Previews>, reader: R, writer: W) -> Result<(), String>
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let io = Stdio::new(
        reader,
        writer,
        MESSAGE_LIMIT,
        "Message too large",
        EndOfInput::Disconnect,
    );
    let disconnected = io.disconnected();
    let work = TaskTracker::new();
    let server = Server {
        previews: previews.clone(),
        work: work.clone(),
        disconnected: disconnected.clone(),
    };
    let result = io.serve(server).await;
    disconnected.cancel();
    work.close();
    work.wait().await;
    previews.close();
    result
}

/// Serves MCP over stdio until the client disconnects.
pub fn serve() -> Result<(), String> {
    stdio::run(async {
        let (reader, writer) = rmcp::transport::stdio();
        session(Arc::new(Previews::default()), reader, writer).await
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_take_roots_per_call() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("index.html"), "<h1>x</h1>").unwrap();
        let previews = Previews::default();
        let root = dir.path().to_string_lossy().to_string();
        assert_eq!(definitions().unwrap().len(), 5);
        // The SDK model must not drop or rewrite any declared field.
        assert_eq!(
            serde_json::to_value(definitions().unwrap()).unwrap(),
            tools()
        );
        assert_eq!(
            call(&previews, "visual_inspect", &json!({"root": root})).unwrap()["status"],
            "ok"
        );
        assert_eq!(
            call(&previews, "visual_inspect", &json!({"root": "  "})).unwrap()["status"],
            "local_error"
        );
        assert!(call(&previews, "visual_inspect", &json!({})).is_err());
        let job = call(
            &previews,
            "visual_preview_start",
            &json!({"root": root, "entry": "index.html", "files": ["index.html"]}),
        )
        .unwrap();
        assert_eq!(job["status"], "ready");
        let id = job["job_id"].clone();
        assert_eq!(
            call(&previews, "visual_preview_status", &json!({"job_id": id})).unwrap()["status"],
            "ready"
        );
        assert_eq!(
            call(&previews, "visual_preview_stop", &json!({"job_id": id})).unwrap()["status"],
            "stopped"
        );
    }

    use std::time::Duration;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream};
    use tokio::io::{Lines, ReadHalf, WriteHalf};
    use tokio::task::JoinHandle;

    /// A raw client on an in-memory transport, so that tests can observe the session's jobs.
    struct Client {
        input: WriteHalf<DuplexStream>,
        output: Lines<BufReader<ReadHalf<DuplexStream>>>,
        session: JoinHandle<Result<(), String>>,
    }

    impl Client {
        async fn connect(previews: Arc<Previews>) -> Self {
            let (client, server) = tokio::io::duplex(64 * 1024);
            let (reader, writer) = tokio::io::split(server);
            let session = tokio::spawn(session(previews, reader, writer));
            let (output, input) = tokio::io::split(client);
            let mut client = Self {
                input,
                output: BufReader::new(output).lines(),
                session,
            };
            client
                .send(
                    json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{
                    "protocolVersion":"2025-11-25","capabilities":{},
                    "clientInfo":{"name":"test","version":"1"}}}),
                )
                .await;
            assert_eq!(client.receive().await["id"], 0);
            client
                .send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
                .await;
            client
        }

        async fn send(&mut self, message: Value) {
            let line = format!("{message}\n");
            self.input.write_all(line.as_bytes()).await.unwrap();
        }

        async fn receive(&mut self) -> Value {
            let line = tokio::time::timeout(Duration::from_secs(10), self.output.next_line())
                .await
                .expect("server reply in time")
                .unwrap()
                .expect("open server output");
            serde_json::from_str(&line).unwrap()
        }

        async fn start(&mut self, id: u32, root: &std::path::Path) {
            self.send(
                json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{
                "name":"visual_preview_start","_meta":{"progressToken":"start"},
                "arguments":{"root":root,"entry":"index.html","files":["index.html"]}}}),
            )
            .await;
            assert_eq!(
                self.receive().await["params"]["progress"].as_f64(),
                Some(1.0)
            );
        }

        async fn cancel(&mut self, id: u32) {
            self.send(json!({"jsonrpc":"2.0","method":"notifications/cancelled",
                "params":{"requestId":id}}))
                .await;
        }

        /// The next message must be this pong: nothing else was queued, and earlier
        /// notifications have been handled.
        async fn ping(&mut self, id: u32) {
            self.send(json!({"jsonrpc":"2.0","id":id,"method":"ping"}))
                .await;
            assert_eq!(self.receive().await["id"], id);
        }

        async fn disconnect(self) -> JoinHandle<Result<(), String>> {
            let mut input = self.input;
            input.shutdown().await.unwrap();
            drop((input, self.output));
            self.session
        }
    }

    fn fixture() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("index.html"), "<h1>x</h1>").unwrap();
        dir
    }

    async fn finished(session: JoinHandle<Result<(), String>>) {
        tokio::time::timeout(Duration::from_secs(10), session)
            .await
            .expect("session ends in time")
            .unwrap()
            .unwrap();
    }

    /// Holding the job table keeps a start pending right before it would bind a listener.
    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    async fn cancelling_a_pending_start_creates_no_job() {
        let dir = fixture();
        let previews = Arc::new(Previews::default());
        let mut client = Client::connect(previews.clone()).await;
        client.ping(1).await;
        let idle = Arc::strong_count(&previews);
        let jobs = previews.jobs.lock().unwrap();
        client.start(2, dir.path()).await;
        client.cancel(2).await;
        client.ping(3).await;
        drop(jobs);
        tokio::time::timeout(Duration::from_secs(10), async {
            // The blocking start holds its own handle until it returns.
            while Arc::strong_count(&previews) > idle {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        assert!(previews.jobs.lock().unwrap().is_empty());
        // Neither a ready notification nor a result follows a cancelled start.
        client.ping(4).await;
        finished(client.disconnect().await).await;
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    async fn disconnecting_abandons_a_pending_start() {
        let dir = fixture();
        let previews = Arc::new(Previews::default());
        let mut client = Client::connect(previews.clone()).await;
        let jobs = previews.jobs.lock().unwrap();
        client.start(1, dir.path()).await;
        let session = client.disconnect().await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!session.is_finished(), "session must await pending work");
        drop(jobs);
        finished(session).await;
        assert!(previews.jobs.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn completed_jobs_end_only_by_stop_or_session_close() {
        let dir = fixture();
        let previews = Arc::new(Previews::default());
        let mut client = Client::connect(previews.clone()).await;
        client.start(1, dir.path()).await;
        assert_eq!(
            client.receive().await["params"]["progress"].as_f64(),
            Some(2.0)
        );
        let job = client.receive().await["result"]["structuredContent"].clone();
        client.cancel(1).await;
        client.ping(2).await;
        let id = job["job_id"].as_str().unwrap();
        assert_eq!(previews.status(id)["status"], "ready");
        let url = job["url"].as_str().unwrap();
        let address = url["http://".len()..].split('/').next().unwrap();
        std::net::TcpStream::connect(address).unwrap();
        finished(client.disconnect().await).await;
        assert!(std::net::TcpStream::connect(address).is_err());
        assert_eq!(previews.status(id)["status"], "unknown_job");
    }
}
