mod apa7;
mod docx;
mod mcp;
mod pdf;

use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::ExitCode;
use std::{
    env,
    fs::File,
    io::{self, Read, Seek},
};

use Status::{Fail, Info, Pass, Warn};

const USAGE: &str = "Usage: document-validator <pdf|docx|apa7> <file> [--require-doi]";
const COMMAND_HELP: &str = "  pdf   Check basic PDF structure.
  docx  Check deterministic DOCX structure.
  apa7  Check basic APA 7 citation signals in Markdown or plain text.
        --require-doi  Fail when no DOI is detected; unnormalized DOIs still warn.";

#[derive(Clone, Copy)]
enum Format {
    Pdf,
    Docx,
    Apa7,
}

impl Format {
    fn parse(value: &OsStr) -> Option<Self> {
        match value.to_str()? {
            "pdf" => Some(Self::Pdf),
            "docx" => Some(Self::Docx),
            "apa7" => Some(Self::Apa7),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, schemars::JsonSchema)]
#[serde(rename_all = "UPPERCASE")]
enum Status {
    Pass,
    Warn,
    Fail,
    Info,
}

#[derive(Debug, serde::Serialize, schemars::JsonSchema)]
struct Check {
    severity: Status,
    check: String,
    detail: String,
}

/// Collected result of one validation, shared by the CLI and MCP surfaces.
struct Outcome {
    checks: Vec<Check>,
    exit_code: u8,
    summary: bool,
}

impl Outcome {
    fn count(&self, status: Status) -> usize {
        self.checks.iter().filter(|c| c.severity == status).count()
    }

    fn print(&self) {
        for c in &self.checks {
            let label = match c.severity {
                Pass => "PASS",
                Warn => "WARN",
                Fail => "FAIL",
                Info => "INFO",
            };
            println!("{label}: {} - {}", c.check, c.detail);
        }
        if self.summary {
            println!(
                "SUMMARY: failures={} warnings={}",
                self.count(Fail),
                self.count(Warn)
            );
        }
    }
}

fn invalid(check: &str, detail: impl std::fmt::Display) -> Outcome {
    let mut report = Report::default();
    report.check(Fail, check, detail);
    report.stop(2)
}

#[derive(Default)]
struct Report {
    checks: Vec<Check>,
}

impl Report {
    fn check(&mut self, status: Status, name: &str, detail: impl std::fmt::Display) {
        self.checks.push(Check {
            severity: status,
            check: name.to_owned(),
            detail: detail.to_string(),
        });
    }

    fn stop(self, exit_code: u8) -> Outcome {
        Outcome {
            checks: self.checks,
            exit_code,
            summary: false,
        }
    }

    fn finish(self) -> Outcome {
        let mut outcome = self.stop(0);
        outcome.exit_code = u8::from(outcome.count(Fail) != 0);
        outcome.summary = true;
        outcome
    }
}

fn invalid_extension(format: Format, path: &Path) -> Option<Outcome> {
    let extension = path
        .extension()
        .and_then(OsStr::to_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    match format {
        Format::Pdf if extension != "pdf" => Some(invalid("extension", "expected .pdf")),
        Format::Docx if extension != "docx" => Some(invalid("extension", "expected .docx")),
        Format::Apa7 if !matches!(extension.as_str(), "md" | "markdown" | "txt") => Some(invalid(
            "input",
            "This validator currently accepts Markdown or plain-text canonical content.",
        )),
        _ => None,
    }
}

fn validate<R: Read + Seek>(
    format: Format,
    path: &Path,
    require_doi: bool,
    open: impl FnOnce() -> io::Result<R>,
) -> Outcome {
    if let Some(outcome) = invalid_extension(format, path) {
        return outcome;
    }
    let file = match open() {
        Ok(file) => file,
        Err(error) => return invalid("input", error),
    };
    match format {
        Format::Pdf => pdf::validate(file),
        Format::Docx => docx::validate(file),
        Format::Apa7 => apa7::validate(file, require_doi),
    }
}

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let Some(command) = args.next() else {
        return usage_error("a validator command is required");
    };
    if matches!(command.to_str(), Some("-h" | "--help")) {
        print_help();
        return ExitCode::SUCCESS;
    }
    if matches!(command.to_str(), Some("-V" | "--version")) {
        println!("document-validator {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    if command == "mcp" {
        return mcp::run(args);
    }
    let Some(format) = Format::parse(&command) else {
        return usage_error("expected pdf, docx, or apa7");
    };

    let mut file: Option<OsString> = None;
    let mut require_doi = false;
    let mut options = true;
    for arg in args {
        if options {
            match arg.to_str() {
                Some("--") => {
                    options = false;
                    continue;
                }
                Some("-h" | "--help") => {
                    print_help();
                    return ExitCode::SUCCESS;
                }
                Some("--require-doi") if matches!(format, Format::Apa7) => {
                    require_doi = true;
                    continue;
                }
                _ if arg.as_encoded_bytes().starts_with(b"-") && arg != "-" => {
                    return usage_error(format_args!(
                        "unrecognized argument: {}",
                        arg.to_string_lossy()
                    ));
                }
                _ => {}
            }
        }
        if file.is_some() {
            return usage_error("exactly one input file is required");
        }
        file = Some(arg);
    }
    let Some(file) = file else {
        return usage_error("an input file is required");
    };
    let path = Path::new(&file);
    let outcome = if path.is_file() {
        validate(format, path, require_doi, || File::open(path))
    } else {
        invalid("file", "file does not exist")
    };
    outcome.print();
    outcome.exit_code.into()
}

fn print_help() {
    println!("{USAGE}\n\n{COMMAND_HELP}");
}

fn usage_error(detail: impl std::fmt::Display) -> ExitCode {
    eprintln!("{USAGE}\nerror: {detail}");
    2.into()
}
