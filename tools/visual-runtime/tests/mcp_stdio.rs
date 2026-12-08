//! The built binary over real stdio, with ephemeral fixtures and loopback requests.
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

struct Server {
    child: Child,
    input: Option<ChildStdin>,
    output: Receiver<String>,
}

impl Server {
    fn spawn() -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_visual-runtime"))
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (sender, output) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        Self {
            input: child.stdin.take(),
            child,
            output,
        }
    }

    fn initialized(version: &str) -> Self {
        let mut server = Self::spawn();
        server.send(json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{
            "protocolVersion":version,"capabilities":{},"clientInfo":{"name":"test","version":"1"}}}));
        let result = server.receive()["result"].clone();
        assert_eq!(result["protocolVersion"], version);
        assert_eq!(
            result["serverInfo"],
            json!({"name":"Visual Runtime","version":env!("CARGO_PKG_VERSION")})
        );
        server.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
        server
    }

    fn send(&mut self, message: Value) {
        writeln!(self.input.as_mut().unwrap(), "{message}").unwrap();
    }

    fn receive(&mut self) -> Value {
        let line = self
            .output
            .recv_timeout(Duration::from_secs(10))
            .expect("server reply in time");
        serde_json::from_str(&line).unwrap()
    }

    /// Result of one call, preceded by exactly the progress messages it produced.
    fn call(&mut self, name: &str, arguments: Value, token: Option<u32>) -> (Vec<Value>, Value) {
        let mut params = json!({"name":name,"arguments":arguments});
        if let Some(token) = token {
            params["_meta"] = json!({"progressToken":token});
        }
        self.send(json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":params}));
        let mut progress = Vec::new();
        loop {
            let message = self.receive();
            if message["method"] == "notifications/progress" {
                progress.push(message["params"].clone());
                continue;
            }
            assert_eq!(message["id"], 7);
            return (progress, message["result"].clone());
        }
    }

    fn close(&mut self) {
        self.input.take();
        self.exited();
    }

    fn exited(&mut self) {
        for _ in 0..500 {
            if let Some(status) = self.child.try_wait().unwrap() {
                assert!(status.success());
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("server did not exit after disconnect");
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn fixture(body: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("index.html"), body).unwrap();
    dir
}

fn start_arguments(root: &Path) -> Value {
    json!({"root":root,"entry":"index.html","files":["index.html"]})
}

fn address(url: &str) -> &str {
    url["http://".len()..].split('/').next().unwrap()
}

fn fetch(url: &str) -> String {
    let address = address(url);
    let path = &url["http://".len() + address.len()..];
    let mut stream = TcpStream::connect(address).unwrap();
    write!(stream, "GET {path} HTTP/1.1\r\nHost: {address}\r\n\r\n").unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    response.split_once("\r\n\r\n").unwrap().1.to_string()
}

#[test]
fn discovery_keeps_names_and_input_schemas() {
    let mut server = Server::initialized("2025-06-18");
    server.send(json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}));
    let tools = server.receive()["result"]["tools"].clone();
    let schema = |required: &[&str], lists: &[&str]| {
        let properties: serde_json::Map<String, Value> = required
            .iter()
            .map(|name| {
                let kind = if lists.contains(name) {
                    json!({"type":"array","items":{"type":"string"}})
                } else {
                    json!({"type":"string"})
                };
                (name.to_string(), kind)
            })
            .collect();
        json!({"type":"object","additionalProperties":false,"required":required,"properties":properties})
    };
    let listed: Vec<(Value, Value)> = tools
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| (tool["name"].clone(), tool["inputSchema"].clone()))
        .collect();
    assert_eq!(
        listed,
        [
            ("visual_inspect".into(), schema(&["root"], &[])),
            (
                "visual_artifacts".into(),
                schema(&["root", "paths"], &["paths"])
            ),
            (
                "visual_preview_start".into(),
                schema(&["root", "entry", "files"], &["files"])
            ),
            ("visual_preview_status".into(), schema(&["job_id"], &[])),
            ("visual_preview_stop".into(), schema(&["job_id"], &[])),
        ]
    );
    server.close();
}

#[test]
fn jobs_are_isolated_and_progress_is_opt_in() {
    let (first_root, second_root) = (fixture("<h1>first</h1>"), fixture("<h1>second</h1>"));
    let mut server = Server::initialized("2025-11-25");

    let (progress, first) = server.call(
        "visual_preview_start",
        start_arguments(first_root.path()),
        Some(41),
    );
    assert_eq!(
        progress,
        [
            json!({"progressToken":41,"progress":1.0,"total":2.0,"message":"Preview start accepted"}),
            json!({"progressToken":41,"progress":2.0,"total":2.0,"message":"Preview ready"}),
        ]
    );
    assert_eq!(first["isError"], false);
    let first = first["structuredContent"].clone();
    let (progress, second) = server.call(
        "visual_preview_start",
        start_arguments(second_root.path()),
        None,
    );
    assert!(progress.is_empty());
    assert_eq!(
        serde_json::from_str::<Value>(second["content"][0]["text"].as_str().unwrap()).unwrap(),
        second["structuredContent"]
    );
    let second = second["structuredContent"].clone();

    assert_ne!(first["job_id"], second["job_id"]);
    let first_url = first["url"].as_str().unwrap();
    let second_url = second["url"].as_str().unwrap();
    assert_eq!(fetch(first_url), "<h1>first</h1>");
    assert_eq!(fetch(second_url), "<h1>second</h1>");

    let id = json!({"job_id":first["job_id"]});
    let (progress, status) = server.call("visual_preview_status", id.clone(), Some(42));
    assert!(progress.is_empty());
    assert_eq!(status["structuredContent"], first);
    // Another session owns none of these jobs.
    let mut other = Server::initialized("2025-11-25");
    let (_, foreign) = other.call("visual_preview_stop", id.clone(), None);
    assert_eq!(foreign["structuredContent"]["status"], "unknown_job");
    other.close();

    let (_, stopped) = server.call("visual_preview_stop", id, None);
    assert_eq!(stopped["structuredContent"]["status"], "stopped");
    assert!(TcpStream::connect(address(first_url)).is_err());
    assert_eq!(fetch(second_url), "<h1>second</h1>");

    // A failed start reports no ready step.
    let (progress, failed) = server.call(
        "visual_preview_start",
        json!({"root":first_root.path(),"entry":"missing.html","files":["missing.html"]}),
        Some(43),
    );
    assert_eq!(progress.len(), 1);
    assert_eq!(failed["structuredContent"], json!({"status":"local_error"}));
    let (progress, invalid) = server.call("visual_preview_start", json!({}), Some(44));
    assert!(progress.is_empty());
    assert_eq!(
        invalid,
        json!({"content":[{"type":"text","text":"root is required"}],"isError":true})
    );

    server.close();
    assert!(TcpStream::connect(address(second_url)).is_err());
}

#[test]
fn oversized_messages_are_rejected_without_ending_the_session() {
    let mut server = Server::initialized("2025-11-25");
    // Valid JSON followed by padding must not run once the line is too long.
    let padded = format!(
        "{}{}",
        json!({"jsonrpc":"2.0","id":1,"method":"ping"}),
        " ".repeat(1024 * 1024)
    );
    writeln!(server.input.as_mut().unwrap(), "{padded}").unwrap();
    assert_eq!(server.receive()["error"]["code"], -32600);
    server.send(json!({"jsonrpc":"2.0","id":2,"method":"ping"}));
    assert_eq!(server.receive()["id"], 2);
    server.close();
}

#[test]
fn broken_output_ends_the_session_while_input_stays_open() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_visual-runtime"))
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    writeln!(
        input,
        "{}",
        json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{
            "protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"test","version":"1"}}})
    )
    .unwrap();
    output.read_line(&mut String::new()).unwrap();
    writeln!(
        input,
        "{}",
        json!({"jsonrpc":"2.0","method":"notifications/initialized"})
    )
    .unwrap();
    drop(output);
    writeln!(input, "{}", json!({"jsonrpc":"2.0","id":1,"method":"ping"})).unwrap();
    let mut server = Server {
        child,
        input: Some(input),
        output: channel().1,
    };
    server.exited();
}

#[test]
fn sessionless_discovery_and_early_disconnect_work() {
    let mut server = Server::spawn();
    server.send(
        json!({"jsonrpc":"2.0","id":1,"method":"server/discover","params":{"_meta":{
        "io.modelcontextprotocol/protocolVersion":"2026-07-28",
        "io.modelcontextprotocol/clientInfo":{"name":"test","version":"1"},
        "io.modelcontextprotocol/clientCapabilities":{}}}}),
    );
    let versions = server.receive()["result"]["supportedVersions"].clone();
    assert!(versions.as_array().unwrap().contains(&"2026-07-28".into()));
    server.close();
    Server::spawn().close();
}
