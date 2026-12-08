//! MCP resources for the report files written by this server process. Content is captured right
//! after each report is written, so reading a resource never opens a path.
use rmcp::model::{ReadResourceResult, Resource};
use rmcp::ErrorData;
use serde_json::{json, Value};
use std::collections::hash_map::RandomState;
use std::collections::VecDeque;
use std::fs::File;
use std::hash::{BuildHasher, Hasher};
use std::io::Read;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

/// Largest report content one resource returns.
const SIZE_LIMIT: usize = 1024 * 1024;
/// Newest calls whose reports stay readable; the files themselves are never removed.
const CALL_LIMIT: usize = 16;

struct Report {
    uri: String,
    name: String,
    mime: &'static str,
    size: u64,
    /// `None` when the report is over the limit and cannot be returned in part.
    text: Option<String>,
}

impl Report {
    fn partial(&self) -> bool {
        self.size > SIZE_LIMIT as u64
    }

    /// Reads a file this process has just written. Markdown over the limit keeps its leading
    /// lines; a cut JSON document would be invalid, so it keeps no content.
    fn capture(path: &PathBuf, uri: String, call: u64) -> Option<Self> {
        let file = path.file_name()?.to_str()?;
        let markdown = file.ends_with(".md");
        let source = File::open(path).ok()?;
        let size = source.metadata().ok()?.len();
        let mut bytes = Vec::new();
        if markdown || size <= SIZE_LIMIT as u64 {
            source
                .take(SIZE_LIMIT as u64)
                .read_to_end(&mut bytes)
                .ok()?;
        }
        let text = if size <= SIZE_LIMIT as u64 {
            Some(String::from_utf8(bytes).ok()?)
        } else if markdown {
            let end = bytes
                .iter()
                .rposition(|byte| *byte == b'\n')
                .map_or(0, |newline| newline + 1);
            let mut text = String::from_utf8(bytes[..end].to_vec()).ok()?;
            text.push_str(&format!(
                "\n[partial: first {end} of {size} bytes; the complete report is the local file]\n"
            ));
            Some(text)
        } else {
            None
        };
        Some(Self {
            uri,
            name: format!("call-{call}-{file}"),
            mime: if markdown {
                "text/markdown"
            } else {
                "application/json"
            },
            size,
            text,
        })
    }
}

#[derive(Default)]
struct State {
    calls: u64,
    reports: VecDeque<(u64, Report)>,
}

pub struct Reports {
    scheme: &'static str,
    /// Distinguishes this process, so a URI from another session does not resolve.
    session: u64,
    state: Mutex<State>,
}

impl Reports {
    pub fn new(scheme: &'static str) -> Self {
        Self {
            scheme,
            session: RandomState::new().build_hasher().finish(),
            state: Mutex::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Records the report files of one call and returns their URIs by format.
    pub fn register(&self, files: &[PathBuf]) -> Value {
        let mut state = self.state();
        state.calls += 1;
        let call = state.calls;
        let mut uris = serde_json::Map::new();
        for path in files {
            let Some(format) = path.extension().and_then(|name| name.to_str()) else {
                continue;
            };
            let uri = format!(
                "{}://{:016x}/{call}/report.{format}",
                self.scheme, self.session
            );
            if let Some(report) = Report::capture(path, uri.clone(), call) {
                uris.insert(format.to_owned(), json!(uri));
                state.reports.push_back((call, report));
            }
        }
        state
            .reports
            .retain(|(older, _)| call - older < CALL_LIMIT as u64);
        Value::Object(uris)
    }

    pub fn list(&self) -> Result<Vec<Resource>, ErrorData> {
        self.state()
            .reports
            .iter()
            .map(|(_, report)| {
                let description = match (report.partial(), &report.text) {
                    (false, _) => "Complete report of a call in this session",
                    (true, Some(_)) => "Partial: reading returns only the first 1 MiB",
                    (true, None) => "Too large to read; use the local report file",
                };
                model(
                    json!({"uri":report.uri,"name":report.name,"mimeType":report.mime,
                    "size":report.size,"description":description}),
                )
            })
            .collect()
    }

    pub fn read(&self, uri: &str) -> Result<ReadResourceResult, ErrorData> {
        let state = self.state();
        let Some((_, report)) = state.reports.iter().find(|(_, report)| report.uri == uri) else {
            return Err(ErrorData::resource_not_found(
                "Resource is not a report of this session",
                None,
            ));
        };
        let Some(text) = &report.text else {
            return Err(ErrorData::invalid_params(
                "Resource is too large to read; use the local report file",
                Some(json!({"reason":"too_large","size":report.size,"limit":SIZE_LIMIT})),
            ));
        };
        let mut content = json!({"uri":report.uri,"mimeType":report.mime,"text":text});
        if report.partial() {
            content["_meta"] = json!({"partial":true,"size":report.size,"limit":SIZE_LIMIT});
        }
        model(json!({"contents":[content]}))
    }
}

fn model<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, ErrorData> {
    serde_json::from_value(value).map_err(|e| ErrorData::internal_error(e.to_string(), None))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn oversized_reports_are_partial_or_refused_and_old_calls_expire() {
        let folder = std::env::temp_dir().join(format!(
            "mcp-report-resources-{}-{:x}",
            std::process::id(),
            RandomState::new().build_hasher().finish()
        ));
        fs::create_dir(&folder).unwrap();
        let files = [folder.join("report.md"), folder.join("report.json")];
        let long = "報告內容\n".repeat(SIZE_LIMIT / 8);
        fs::write(&files[0], &long).unwrap();
        fs::write(&files[1], &long).unwrap();
        let reports = Reports::new("test-report");
        let uris = reports.register(&files);
        let md = uris["md"].as_str().unwrap();
        let read = serde_json::to_value(reports.read(md).unwrap()).unwrap();
        let content = &read["contents"][0];
        assert_eq!(content["_meta"]["partial"], true);
        assert_eq!(content["_meta"]["size"], long.len());
        let text = content["text"].as_str().unwrap();
        assert!(text.len() < SIZE_LIMIT + 200 && text.contains("\n[partial: first "));
        let refused = reports.read(uris["json"].as_str().unwrap()).unwrap_err();
        assert_eq!(refused.data.unwrap()["reason"], "too_large");
        assert_eq!(reports.list().unwrap().len(), 2);
        // Only URIs registered here resolve, and the files stay where they were written
        assert!(reports.read(&files[0].to_string_lossy()).is_err());
        assert!(Reports::new("test-report").read(md).is_err());
        fs::write(&files[0], "short\n").unwrap();
        for _ in 0..CALL_LIMIT {
            reports.register(&files[..1]);
        }
        assert!(reports.read(md).is_err());
        assert_eq!(reports.list().unwrap().len(), CALL_LIMIT);
        assert!(files.iter().all(|file| file.is_file()));
        fs::remove_dir_all(folder).unwrap();
    }
}
