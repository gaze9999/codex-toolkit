use super::*;
use mcp_support::{
    malformed_tool_call,
    stdio::{self, EndOfInput, Stdio},
};
use rmcp::{
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, CustomRequest,
        CustomResult, Implementation, ListToolsResult, PaginatedRequestParams, ServerCapabilities,
        ServerConfig, Tool,
    },
    service::RequestContext,
    ErrorData, RoleServer, ServerHandler,
};
use std::sync::Arc;
use tokio::sync::Mutex;

fn tools() -> Vec<Value> {
    let string = json!({"type":"string","minLength":1});
    [("scan_artifacts","Inventory explicit local workspaces and write offline reports",json!({"workspace":{"type":"array","items":string,"minItems":1},"out":string,"codex_home":string,"claude_home":string}),vec!["workspace","out"]),
 ("apply_artifacts","Permanently delete only explicitly selected items after a user requests execution. Never retry an uncertain operation.",json!({"report":string,"selection":string,"out":string}),vec!["report","selection","out"]),
 ("report_artifacts","Rebuild a change report from its existing local journal",json!({"run":string}),vec!["run"])]
 .into_iter().map(|(n,d,p,r)|json!({"name":n,"description":d,"inputSchema":{"type":"object","properties":p,"required":r,"additionalProperties":false},"annotations":{"destructiveHint":n=="apply_artifacts","openWorldHint":false}})).collect()
}

fn definitions() -> std::result::Result<Vec<Tool>, ErrorData> {
    serde_json::from_value(Value::Array(tools()))
        .map_err(|e| ErrorData::internal_error(e.to_string(), None))
}

#[derive(Default)]
struct Server {
    // Operations run one at a time, in arrival order
    gate: Arc<Mutex<()>>,
}

impl Server {
    async fn invoke(
        &self,
        name: String,
        args: Value,
        context: RequestContext<RoleServer>,
    ) -> std::result::Result<CallToolResult, ErrorData> {
        let command = match name.as_str() {
            "scan_artifacts" => "scan",
            "apply_artifacts" => "apply",
            "report_artifacts" => "report",
            _ => {
                return Ok(CallToolResult::error(vec![ContentBlock::text(
                    "Unknown tool",
                )]))
            }
        };
        let turn = self.gate.clone().lock_owned().await;
        // A request cancelled while waiting must not start
        if context.ct.is_cancelled() {
            return Err(ErrorData::internal_error("Cancelled before start", None));
        }
        // The blocking task owns the turn, so cancellation cannot overlap a running operation
        let outcome = tokio::task::spawn_blocking(move || {
            let _turn = turn;
            dispatch(command, &args).map_err(|e| e.to_string())
        })
        .await
        .map_err(|_| ErrorData::internal_error("Operation outcome is unknown", None))?;
        Ok(match outcome {
            Ok(value) => CallToolResult::structured(value),
            Err(message) => CallToolResult::error(vec![ContentBlock::text(message)]),
        })
    }
}

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build()).with_server_info(
            Implementation::new("agent-artifact-audit", env!("CARGO_PKG_VERSION")),
        )
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> std::result::Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(definitions()?))
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        definitions().ok()?.into_iter().find(|t| t.name == name)
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> std::result::Result<CallToolResponse, ErrorData> {
        let args = request.arguments.map_or(Value::Null, Value::Object);
        self.invoke(request.name.into_owned(), args, context)
            .await
            .map(Into::into)
    }

    async fn on_custom_request(
        &self,
        request: CustomRequest,
        context: RequestContext<RoleServer>,
    ) -> std::result::Result<CustomResult, ErrorData> {
        malformed_tool_call(
            request,
            context.protocol_version(),
            "Unknown tool",
            |name, args| self.invoke(name, args, context),
        )
        .await
    }
}

async fn run() -> std::result::Result<(), String> {
    let server = Server::default();
    let gate = server.gate.clone();
    let (reader, writer) = rmcp::transport::stdio();
    let io = Stdio::new(
        reader,
        writer,
        8 * 1024 * 1024,
        "Message exceeds 8 MiB",
        EndOfInput::Drain,
    );
    let result = io.serve(server).await;
    // A running operation finishes its journal before the process exits
    drop(gate.lock().await);
    result
}

pub fn serve() -> Result<()> {
    stdio::run(run()).map_err(Into::into)
}
