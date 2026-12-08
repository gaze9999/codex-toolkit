//! Stdio MCP server exposing status, validate and evaluate over the same core.
use crate::{evaluate, preview, status, Config, Https};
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
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::Mutex;

const INSTRUCTIONS: &str = "Optional bounded evaluation of authorized evidence. Main chooses tools and delegation; answers never authorize actions. No ChatGPT credential reuse or provider fallback.";

fn tools() -> Value {
    let local = json!({"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false});
    let remote = json!({"readOnlyHint":true,"destructiveHint":false,"idempotentHint":false,"openWorldHint":true});
    json!([
        {"name":"decisions_status","description":"Check selected credential variable presence, without network or secret output.",
            "annotations":local,"inputSchema":{"type":"object","additionalProperties":false,"properties":{}}},
        {"name":"decisions_validate","description":"Validate bounded request JSON locally; return byte size/hash, never echo evidence.",
            "annotations":local,"inputSchema":{"type":"object","additionalProperties":false,"required":["request"],
                "properties":{"request":{"type":"object"}}}},
        {"name":"decisions_evaluate","description":"Send evidence and rubric to OpenAI only with scoped user authorization. Predicate, choice, score and per-question refusals retain provider meaning. approved is an assertion of existing authority, not a permission grant.",
            "annotations":remote,"inputSchema":{"type":"object","additionalProperties":false,"required":["request"],
                "properties":{"request":{"type":"object"},"approved":{"type":"boolean","default":false}}}}
    ])
}

/// Tool result as structured JSON, or an argument error message.
pub fn call(config: &Config, name: &str, args: &Value) -> Result<Value, String> {
    let empty = serde_json::Map::new();
    let fields = match args {
        Value::Null => &empty,
        Value::Object(fields) => fields,
        _ => return Err("arguments must be an object".into()),
    };
    let allowed: &[&str] = match name {
        "decisions_status" => &[],
        "decisions_validate" => &["request"],
        "decisions_evaluate" => &["request", "approved"],
        _ => return Err("Unknown tool".into()),
    };
    if let Some(key) = fields.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(format!("Unknown argument {key}"));
    }
    if name == "decisions_status" {
        return Ok(status(config));
    }
    let request = fields
        .get("request")
        .filter(|value| value.is_object())
        .ok_or("request must be an object")?;
    let invalid = |problem: crate::Problem| json!({"status": "invalid_input", "reason": problem.0});
    if name == "decisions_validate" {
        return Ok(preview(request, config).unwrap_or_else(invalid));
    }
    let approved = match fields.get("approved") {
        None => false,
        Some(Value::Bool(value)) => *value,
        Some(_) => return Err("approved must be a boolean".into()),
    };
    Ok(evaluate(request, config, approved, &Https).unwrap_or_else(invalid))
}

fn definitions() -> Result<Vec<Tool>, ErrorData> {
    serde_json::from_value(tools()).map_err(|e| ErrorData::internal_error(e.to_string(), None))
}

struct Server {
    config: Config,
    // Calls run one at a time, in arrival order
    gate: Arc<Mutex<()>>,
}

impl Server {
    async fn invoke(
        &self,
        name: String,
        args: Value,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let turn = self.gate.clone().lock_owned().await;
        // A request cancelled while waiting must not send evidence
        if context.ct.is_cancelled() {
            return Err(ErrorData::internal_error("Cancelled before start", None));
        }
        let config = self.config.clone();
        // The blocking task owns the turn, so cancellation cannot overlap a sent request
        let outcome = tokio::task::spawn_blocking(move || {
            let _turn = turn;
            call(&config, &name, &args)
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
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("Decisions", crate::VERSION))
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
        definitions().ok()?.into_iter().find(|t| t.name == name)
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

async fn run(config: Config) -> Result<(), String> {
    let gate = Arc::new(Mutex::new(()));
    let server = Server {
        config,
        gate: gate.clone(),
    };
    let (reader, writer) = rmcp::transport::stdio();
    let io = Stdio::new(
        reader,
        writer,
        4 * 1024 * 1024,
        "Message too large",
        EndOfInput::Drain,
    );
    let result = io.serve(server).await;
    // A request already being sent finishes before the process exits
    drop(gate.lock().await);
    result
}

/// Serves MCP on standard input and output until input ends.
pub fn serve(config: &Config) -> Result<(), String> {
    stdio::run(run(config.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_and_gates_tools() {
        let config = Config {
            credential_env: "DECISIONS_TEST_KEY_MCP".into(),
            ..Config::default()
        };
        std::env::remove_var("DECISIONS_TEST_KEY_MCP");
        let listed = definitions().unwrap();
        let mut names: Vec<&str> = listed.iter().map(|t| t.name.as_ref()).collect();
        names.sort();
        assert_eq!(
            names,
            [
                "decisions_evaluate",
                "decisions_status",
                "decisions_validate"
            ]
        );
        let request = json!({"input": "public synthetic evidence", "questions": [{"type": "predicate", "name": "check", "instructions": "Is evidence present?"}]});
        assert_eq!(
            call(&config, "decisions_validate", &json!({"request": request})).unwrap()["status"],
            "validated"
        );
        assert_eq!(
            call(&config, "decisions_evaluate", &json!({"request": request})).unwrap()["status"],
            "approval_required"
        );
        assert_eq!(
            call(
                &config,
                "decisions_evaluate",
                &json!({"request": request, "approved": true})
            )
            .unwrap()["status"],
            "needs_credentials"
        );
        assert!(call(
            &config,
            "decisions_evaluate",
            &json!({"request": request, "approved": "true"})
        )
        .is_err());
        assert_eq!(
            call(&config, "decisions_status", &json!({})).unwrap()["status"],
            "needs_credentials"
        );
    }
}
