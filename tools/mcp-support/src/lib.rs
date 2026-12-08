#[cfg(feature = "reports")]
pub mod reports;
pub mod stdio;

use rmcp::model::{
    CallToolResult, ContentBlock, CustomRequest, CustomResult, ErrorCode, ProtocolVersion,
    ServerResult,
};
use rmcp::ErrorData;
use serde_json::Value;
use std::future::Future;

/// The SDK routes calls it cannot deserialize to the custom handler. Preserve the
/// tool's argument errors on that path without invoking valid calls a second way.
pub async fn malformed_tool_call<F, Fut>(
    request: CustomRequest,
    protocol: Option<ProtocolVersion>,
    missing_name: &'static str,
    call: F,
) -> Result<CustomResult, ErrorData>
where
    F: FnOnce(String, Value) -> Fut,
    Fut: Future<Output = Result<CallToolResult, ErrorData>>,
{
    if request.method != "tools/call" {
        return Err(ErrorData::new(
            ErrorCode::METHOD_NOT_FOUND,
            request.method,
            None,
        ));
    }
    let params = request.params.unwrap_or_default();
    let result = match params["name"].as_str() {
        None => CallToolResult::error(vec![ContentBlock::text(missing_name)]),
        Some(name) if !matches!(params["arguments"], Value::Object(_) | Value::Null) => {
            call(name.to_owned(), params["arguments"].clone()).await?
        }
        Some(_) => {
            return Err(ErrorData::invalid_params(
                "Invalid tool call parameters",
                None,
            ))
        }
    };
    let mut result = ServerResult::CallToolResult(result);
    if protocol.is_some_and(|version| !version.has_initialize()) {
        result.fill_missing_cache_hints();
    } else {
        result.strip_result_type_for_legacy_peer();
    }
    serde_json::to_value(result)
        .map(CustomResult::new)
        .map_err(|error| ErrorData::internal_error(error.to_string(), None))
}
