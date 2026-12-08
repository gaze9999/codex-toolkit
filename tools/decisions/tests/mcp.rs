//! Stdio protocol checks. The child has no credential, so nothing can be sent.

use serde_json::{json, Value};
use std::{
    io::Write,
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

/// Sends every line, closes input and returns the parsed output lines.
fn exchange(lines: &[String]) -> Vec<Value> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let settings = std::env::temp_dir().join(format!("decisions-mcp-{nanos}.json"));
    std::fs::write(
        &settings,
        r#"{"credential_env":"DECISIONS_TEST_KEY_ABSENT"}"#,
    )
    .unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_decisions"))
        .env_clear()
        .arg("--config")
        .arg(&settings)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let wire: String = lines.iter().map(|line| format!("{line}\n")).collect();
    let writer = std::thread::spawn(move || input.write_all(wire.as_bytes()).unwrap());
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap();
    std::fs::remove_file(settings).unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn request(id: u32, method: &str, params: Value) -> String {
    json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}).to_string()
}

fn call(id: u32, name: &str, arguments: Value) -> String {
    request(id, "tools/call", json!({"name":name,"arguments":arguments}))
}

fn handshake(version: &str) -> Vec<String> {
    vec![
        request(
            0,
            "initialize",
            json!({"protocolVersion":version,"capabilities":{},"clientInfo":{"name":"fixture","version":"0"}}),
        ),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}).to_string(),
    ]
}

fn reply(replies: &[Value], id: u32) -> &Value {
    replies
        .iter()
        .find(|reply| reply["id"] == id)
        .unwrap_or_else(|| panic!("no reply {id}: {replies:?}"))
}

#[test]
fn initialized_session_keeps_schemas_gates_and_result_forms() {
    let evidence = json!({"input":"synthetic evidence","questions":[{"type":"predicate","name":"check","instructions":"Is evidence present?"}]});
    let mut lines = handshake("2025-11-25");
    lines.extend([
        request(1, "tools/list", json!({})),
        call(2, "decisions_validate", json!({"request":evidence})),
        call(3, "decisions_evaluate", json!({"request":evidence})),
        call(
            4,
            "decisions_evaluate",
            json!({"request":evidence,"approved":true}),
        ),
        call(
            5,
            "decisions_evaluate",
            json!({"request":evidence,"approved":"true"}),
        ),
        call(6, "decisions_validate", json!({"request":{}})),
        call(7, "missing_tool", json!({})),
        request(8, "unknown/method", json!({})),
    ]);
    let replies = exchange(&lines);
    let info = &reply(&replies, 0)["result"];
    assert_eq!(info["protocolVersion"], "2025-11-25");
    assert_eq!(info["serverInfo"]["name"], "Decisions");
    assert_eq!(info["serverInfo"]["version"], env!("CARGO_PKG_VERSION"));
    assert!(info["instructions"].is_string());

    let tools = reply(&replies, 1)["result"]["tools"].as_array().unwrap();
    let local = json!({"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false});
    let remote = json!({"readOnlyHint":true,"destructiveHint":false,"idempotentHint":false,"openWorldHint":true});
    let expected = [
        (
            "decisions_status",
            &local,
            json!({"type":"object","additionalProperties":false,"properties":{}}),
        ),
        (
            "decisions_validate",
            &local,
            json!({"type":"object","additionalProperties":false,"required":["request"],"properties":{"request":{"type":"object"}}}),
        ),
        (
            "decisions_evaluate",
            &remote,
            json!({"type":"object","additionalProperties":false,"required":["request"],"properties":{"request":{"type":"object"},"approved":{"type":"boolean","default":false}}}),
        ),
    ];
    assert_eq!(tools.len(), expected.len());
    for (tool, (name, annotations, schema)) in tools.iter().zip(expected) {
        assert_eq!(tool["name"], name);
        assert_eq!(&tool["annotations"], annotations);
        assert_eq!(tool["inputSchema"], schema);
    }

    for (id, status) in [
        (2, "validated"),
        (3, "approval_required"),
        (4, "needs_credentials"),
        (6, "invalid_input"),
    ] {
        let result = &reply(&replies, id)["result"];
        assert_eq!(result["isError"], false);
        assert_eq!(result["structuredContent"]["status"], status);
        let text: Value =
            serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(text, result["structuredContent"]);
    }
    for (id, message) in [(5, "approved must be a boolean"), (7, "Unknown tool")] {
        let result = &reply(&replies, id)["result"];
        assert_eq!(result["isError"], true);
        assert_eq!(result["content"][0]["text"], message);
    }
    assert_eq!(reply(&replies, 8)["error"]["code"], -32601);
}

#[test]
fn older_clients_and_transport_errors() {
    assert!(exchange(&[]).is_empty());
    let mut lines = handshake("2024-11-05");
    lines.extend([
        "not json".to_owned(),
        "x".repeat(4 * 1024 * 1024 + 10),
        request(1, "ping", json!({})),
    ]);
    let replies = exchange(&lines);
    assert_eq!(
        reply(&replies, 0)["result"]["protocolVersion"],
        "2024-11-05"
    );
    for (code, message) in [(-32700, "Parse error"), (-32600, "Message too large")] {
        assert!(
            replies.iter().any(|reply| reply["id"].is_null()
                && reply["error"] == json!({"code":code,"message":message})),
            "{replies:?}"
        );
    }
    assert_eq!(reply(&replies, 1)["result"], json!({}));
}
