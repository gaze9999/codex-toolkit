//! Stdio protocol checks. Every mutation is confined to a new synthetic fixture.

use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

struct Fixture(PathBuf);

impl Fixture {
    fn new(name: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("audit-mcp-{name}-{nanos}"));
        fs::create_dir(&dir).unwrap();
        Self(fs::canonicalize(dir).unwrap())
    }

    /// Sends every line, closes input and returns the parsed output lines.
    fn exchange(&self, lines: &[String]) -> Vec<Value> {
        let mut child = Command::new(env!("CARGO_BIN_EXE_agent-artifact-audit"))
            .arg("mcp")
            .env("HOME", &self.0)
            .env("USERPROFILE", &self.0)
            .env("LOCALAPPDATA", self.0.join("state"))
            .env("CODEX_HOME", self.0.join("codex"))
            .env("CLAUDE_CONFIG_DIR", self.0.join("claude"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        for line in lines {
            writeln!(input, "{line}").unwrap();
        }
        drop(input);
        let output = child.wait_with_output().unwrap();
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

    /// Initialized session; returns the results in request order, starting at ID 1.
    fn session(&self, requests: &[(&str, Value)]) -> Vec<Value> {
        let mut lines = handshake();
        for (index, (method, params)) in requests.iter().enumerate() {
            lines.push(request(index + 1, method, params.clone()));
        }
        let replies = self.exchange(&lines);
        (1..=requests.len())
            .map(|id| {
                replies
                    .iter()
                    .find(|reply| reply["id"] == id)
                    .unwrap_or_else(|| panic!("no reply {id}: {replies:?}"))
                    .clone()
            })
            .collect()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn request(id: usize, method: &str, params: Value) -> String {
    json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}).to_string()
}

fn handshake() -> Vec<String> {
    vec![
        request(
            0,
            "initialize",
            json!({"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"fixture","version":"0"}}),
        ),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}).to_string(),
    ]
}

fn call(name: &str, arguments: Value) -> (&'static str, Value) {
    ("tools/call", json!({"name":name,"arguments":arguments}))
}

/// Successful tool result whose text and structured forms agree.
fn success(reply: &Value) -> Value {
    let result = &reply["result"];
    assert_eq!(result["isError"], false, "{reply}");
    let text: Value = serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(text, result["structuredContent"]);
    text
}

fn failure(reply: &Value) -> &str {
    assert_eq!(reply["result"]["isError"], true, "{reply}");
    reply["result"]["content"][0]["text"].as_str().unwrap()
}

#[test]
fn discovery_keeps_schemas_and_annotations() {
    let fixture = Fixture::new("list");
    let replies = fixture.session(&[
        ("tools/list", json!({})),
        call("missing_tool", json!({})),
        call("report_artifacts", json!({})),
        ("unknown/method", json!({})),
        ("ping", json!({})),
    ]);
    let tools = replies[0]["result"]["tools"].as_array().unwrap();
    let string = json!({"type":"string","minLength":1});
    let expected = [
        (
            "scan_artifacts",
            false,
            vec!["workspace", "out"],
            json!({"workspace":{"type":"array","items":string,"minItems":1},"out":string,"codex_home":string,"claude_home":string}),
        ),
        (
            "apply_artifacts",
            true,
            vec!["report", "selection", "out"],
            json!({"report":string,"selection":string,"out":string}),
        ),
        (
            "report_artifacts",
            false,
            vec!["run"],
            json!({"run":string}),
        ),
    ];
    assert_eq!(tools.len(), expected.len());
    for (tool, (name, destructive, required, properties)) in tools.iter().zip(expected) {
        assert_eq!(tool["name"], name);
        assert_eq!(
            tool["annotations"],
            json!({"destructiveHint":destructive,"openWorldHint":false})
        );
        assert_eq!(
            tool["inputSchema"],
            json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
        );
    }
    assert_eq!(failure(&replies[1]), "Unknown tool");
    assert_eq!(failure(&replies[2]), "Missing string: run");
    assert_eq!(replies[3]["error"]["code"], -32601);
    assert_eq!(replies[4]["result"], json!({}));
}

#[test]
fn transport_errors_and_early_end_of_input() {
    let fixture = Fixture::new("transport");
    assert!(fixture.exchange(&[]).is_empty());
    let mut lines = vec!["not json".to_owned()];
    lines.extend(handshake());
    lines.extend(["{\"torn\"".to_owned(), request(1, "ping", json!({}))]);
    let replies = fixture.exchange(&lines);
    let parse_errors = replies
        .iter()
        .filter(|reply| reply["error"]["code"] == -32700 && reply["id"].is_null())
        .count();
    assert_eq!(parse_errors, 2, "{replies:?}");
    assert!(replies.iter().any(|reply| reply["id"] == 1));
}

/// A call still running well after end of input must deliver its result.
#[cfg(unix)]
#[test]
fn slow_call_is_answered_after_end_of_input() {
    let fixture = Fixture::new("slow");
    let fifo = fixture.0.join("plan.json");
    let path = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    fs::write(fixture.0.join("events.jsonl"), b"").unwrap();
    let writer = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(12));
        fs::write(fifo, br#"{"batch":"1","source":"2","items":[]}"#).unwrap();
    });
    let replies = fixture.session(&[
        call("report_artifacts", json!({"run":fixture.0})),
        call("report_artifacts", json!({})),
    ]);
    writer.join().unwrap();
    assert_eq!(success(&replies[0])["partial"], true);
    assert_eq!(failure(&replies[1]), "Missing string: run");
}

#[cfg(any(target_os = "macos", windows))]
#[test]
fn applies_exact_selection_once_and_recovers_uncertain_results() {
    let fixture = Fixture::new("apply");
    let base = &fixture.0;
    let codex = base.join("codex");
    let backups: Vec<PathBuf> = ["20261001", "20261002", "20261003"]
        .iter()
        .map(|day| codex.join(format!("backups/codex-setup/{day}T010101000000Z/AGENTS.md")))
        .collect();
    for backup in &backups {
        fs::create_dir_all(backup.parent().unwrap()).unwrap();
        fs::write(backup, b"synthetic backup").unwrap();
    }
    fs::write(codex.join("AGENTS.md"), b"active").unwrap();
    fs::create_dir(base.join("claude")).unwrap();
    let workspace = base.join("workspace");
    fs::create_dir(&workspace).unwrap();
    let reports = base.join("reports");

    let scanned = success(
        &fixture.session(&[call(
            "scan_artifacts",
            json!({"workspace":[workspace],"out":reports}),
        )])[0],
    );
    let report: Value =
        serde_json::from_slice(&fs::read(scanned["json"].as_str().unwrap()).unwrap()).unwrap();
    let selected = report["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| Path::new(row["path"].as_str().unwrap()) == backups[0])
        .unwrap();
    assert_eq!(selected["selectable"], true, "{selected}");
    let selection = base.join("selection.json");
    let chosen = json!({"batch":scanned["batch"],"ids":[selected["id"]]});
    fs::write(&selection, chosen.to_string()).unwrap();
    let apply = call(
        "apply_artifacts",
        json!({"report":scanned["json"],"selection":selection,"out":reports}),
    );

    // Both calls are pending at end of input: one applies, the replay is refused
    let replies = fixture.session(&[apply.clone(), apply]);
    let applied = success(&replies[0]);
    assert_eq!(applied["counts"], json!({"deleted":1}));
    assert_eq!(applied["partial"], false);
    assert!(failure(&replies[1]).contains("prior run"));
    assert!(!backups[0].exists());
    assert!(backups[1].exists() && backups[2].exists());

    // An interrupted journal stays unknown
    let run = PathBuf::from(applied["run"].as_str().unwrap());
    let interrupted = base.join("interrupted");
    fs::create_dir(&interrupted).unwrap();
    fs::copy(run.join("plan.json"), interrupted.join("plan.json")).unwrap();
    let journal = fs::read_to_string(run.join("events.jsonl")).unwrap();
    let started = journal.lines().next().unwrap();
    fs::write(
        interrupted.join("events.jsonl"),
        format!("{started}\n{{\"torn\""),
    )
    .unwrap();
    let recovered =
        success(&fixture.session(&[call("report_artifacts", json!({"run":interrupted}))])[0]);
    assert_eq!(recovered["counts"], json!({"unknown":1}));
    assert_eq!(recovered["partial"], true);
}
