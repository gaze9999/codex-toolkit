use std::io::Read;

use regex::bytes::Regex;

use crate::{invalid, Fail, Info, Outcome, Pass, Report, Warn};

pub(crate) fn validate(mut file: impl Read) -> Outcome {
    let mut data = Vec::new();
    if let Err(error) = file.read_to_end(&mut data) {
        return invalid("input", error);
    }
    let mut report = Report::default();
    if data.len() >= 8 && data.starts_with(b"%PDF-") {
        let version: String = data[..8]
            .iter()
            .map(|&byte| {
                if byte.is_ascii() {
                    char::from(byte)
                } else {
                    '�'
                }
            })
            .collect();
        report.check(Pass, "signature", version.trim());
    } else {
        report.check(Fail, "signature", "missing PDF header");
    }

    let tail = &data[data.len().saturating_sub(2048)..];
    if tail.windows(5).any(|window| window == b"%%EOF") {
        report.check(Pass, "eof", "EOF marker detected near file end");
    } else {
        report.check(Fail, "eof", "EOF marker not detected near file end");
    }

    let pages = Regex::new(r"(?-u:/Type\s*/Page\b)")
        .expect("valid PDF page pattern")
        .find_iter(&data)
        .count();
    if pages > 0 {
        report.check(
            Pass,
            "pages",
            format_args!("approximately {pages} page objects detected"),
        );
    } else {
        report.check(Warn, "pages", "could not identify page objects reliably");
    }
    if data.windows(8).any(|window| window == b"/Encrypt") {
        report.check(
            Warn,
            "encryption",
            "PDF appears encrypted; downstream inspection may be limited",
        );
    } else {
        report.check(Pass, "encryption", "no encryption dictionary detected");
    }

    if data.is_empty() {
        report.check(Fail, "size", "empty file");
    } else {
        report.check(Pass, "size", format_args!("{} bytes", data.len()));
    }
    report.check(
        Info,
        "visual-qa",
        "render every page when possible; this script does not validate layout, fonts, TOC pagination, or clipping",
    );
    report.finish()
}
