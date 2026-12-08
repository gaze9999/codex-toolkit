use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use rmcp::{
    model::{CallToolRequestParams, CallToolResult},
    service::RunningService,
    RoleClient, ServiceExt,
};
use serde_json::{json, Value};
use zip::{write::SimpleFileOptions, ZipWriter};

const BINARY: &str = env!("CARGO_BIN_EXE_document-validator");
const PDF: &[u8] = b"%PDF-1.5\n/Type /Page\n%%EOF";

struct Fixture(PathBuf);

impl Fixture {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "document-validator-mcp-{name}-{}",
            std::process::id()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    /// DOCX whose styles part is `padding` 64 KiB blocks, never held in memory at once.
    fn docx(&self, name: &str, padding: usize) {
        let mut zip = ZipWriter::new(File::create(self.0.join(name)).unwrap());
        let options = SimpleFileOptions::default();
        for (part, xml) in [
            ("[Content_Types].xml", "<Types/>"),
            ("word/document.xml", "<document/>"),
            ("word/styles.xml", "<styles/>"),
        ] {
            zip.start_file(part, options).unwrap();
            zip.write_all(xml.as_bytes()).unwrap();
        }
        let block = [b' '; 64 * 1024];
        for _ in 0..padding {
            zip.write_all(&block).unwrap();
        }
        zip.finish().unwrap();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

type Client = RunningService<RoleClient, ()>;

async fn connect(root: &Path) -> (tokio::process::Child, Client) {
    let mut child = tokio::process::Command::new(BINARY)
        .args(["mcp", "--root"])
        .arg(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let transport = (child.stdout.take().unwrap(), child.stdin.take().unwrap());
    let client = ().serve(transport).await.unwrap();
    (child, client)
}

async fn call(client: &Client, format: &str, path: &str) -> CallToolResult {
    let arguments = json!({ "path": path }).as_object().unwrap().clone();
    let request =
        CallToolRequestParams::new(format!("document_validate_{format}")).with_arguments(arguments);
    tokio::time::timeout(Duration::from_secs(60), client.call_tool(request))
        .await
        .expect("tool call timed out")
        .unwrap()
}

fn verdict(result: &CallToolResult) -> &str {
    assert_ne!(result.is_error, Some(true), "{result:?}");
    result.structured_content.as_ref().unwrap()["verdict"]
        .as_str()
        .unwrap()
}

fn error(result: &CallToolResult) -> String {
    assert_eq!(result.is_error, Some(true), "{result:?}");
    assert!(result.structured_content.is_none());
    serde_json::to_string(&result.content).unwrap()
}

#[tokio::test]
async fn schema_and_success() {
    let fixture = Fixture::new("success");
    fs::write(fixture.0.join("a.pdf"), PDF).unwrap();
    fs::write(fixture.0.join("a.md"), "Blanc (2024)\n# References\n").unwrap();
    fs::write(fixture.0.join("bad.md"), b"\xff").unwrap();
    fixture.docx("a.docx", 1);
    let (_child, client) = connect(&fixture.0).await;

    let tools = serde_json::to_value(client.list_all_tools().await.unwrap()).unwrap();
    assert_eq!(tools.as_array().unwrap().len(), 3);
    for tool in tools.as_array().unwrap() {
        assert_eq!(tool["inputSchema"]["required"], json!(["path"]));
        assert_eq!(
            tool["inputSchema"]["additionalProperties"],
            Value::Bool(false)
        );
        assert!(tool["outputSchema"]["properties"]["verdict"].is_object());
        assert_eq!(tool["annotations"]["readOnlyHint"], Value::Bool(true));
    }

    // More calls than active slots: the extra ones wait and still complete.
    let (pdf, docx, apa7, again) = tokio::join!(
        call(&client, "pdf", "a.pdf"),
        call(&client, "docx", "a.docx"),
        call(&client, "apa7", "a.md"),
        call(&client, "pdf", "a.pdf"),
    );
    for result in [pdf, docx, apa7, again] {
        assert_eq!(verdict(&result), "passed");
    }
    // Readable but undecodable content stays a domain result.
    let bad = call(&client, "apa7", "bad.md").await;
    assert_eq!(verdict(&bad), "invalid_input");
}

#[tokio::test]
async fn access_and_budget_failures_are_tool_errors() {
    let fixture = Fixture::new("errors");
    // Sparse where supported; the test never builds these bytes in memory.
    let large = File::create(fixture.0.join("large.pdf")).unwrap();
    large.set_len(32 * 1024 * 1024 + 1).unwrap();
    drop(large);
    fixture.docx("bomb.docx", 257);
    let bomb = fs::read(fixture.0.join("bomb.docx")).unwrap();
    assert!(bomb.len() < 256 * 1024);
    let (_child, client) = connect(&fixture.0).await;

    let missing = call(&client, "pdf", "missing.pdf").await;
    assert!(error(&missing).contains("inside the approved root"));
    let result = call(&client, "pdf", "large.pdf").await;
    assert!(error(&result).contains("input budget exceeded: file"));
    let result = call(&client, "docx", "bomb.docx").await;
    assert!(error(&result).contains("input budget exceeded: word/styles.xml"));
    assert_eq!(fs::read(fixture.0.join("bomb.docx")).unwrap(), bomb);
    let size = fs::metadata(fixture.0.join("large.pdf")).unwrap().len();
    assert_eq!(size, 32 * 1024 * 1024 + 1);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let locked = fixture.0.join("locked.pdf");
        fs::write(&locked, PDF).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        // Privileged users can open it anyway.
        if File::open(&locked).is_err() {
            let result = call(&client, "pdf", "locked.pdf").await;
            assert!(error(&result).contains("cannot open file"));
        }
    }

    // The legacy CLI has no budget.
    let cli = Command::new(BINARY)
        .arg("docx")
        .arg(fixture.0.join("bomb.docx"))
        .output()
        .unwrap();
    assert_eq!(cli.status.code(), Some(0));
    assert!(String::from_utf8(cli.stdout)
        .unwrap()
        .contains("SUMMARY: failures=0"));
}

#[test]
fn cli_stdout_is_unchanged() {
    let fixture = Fixture::new("cli");
    fs::write(fixture.0.join("a.pdf"), PDF).unwrap();
    let cli = Command::new(BINARY)
        .arg("pdf")
        .arg(fixture.0.join("a.pdf"))
        .output()
        .unwrap();
    assert_eq!(cli.status.code(), Some(0));
    assert!(cli.stderr.is_empty());
    assert_eq!(
        String::from_utf8(cli.stdout).unwrap().replace("\r\n", "\n"),
        "PASS: signature - %PDF-1.5\n\
         PASS: eof - EOF marker detected near file end\n\
         PASS: pages - approximately 1 page objects detected\n\
         PASS: encryption - no encryption dictionary detected\n\
         PASS: size - 26 bytes\n\
         INFO: visual-qa - render every page when possible; this script does not validate layout, fonts, TOC pagination, or clipping\n\
         SUMMARY: failures=0 warnings=0\n"
    );
}
