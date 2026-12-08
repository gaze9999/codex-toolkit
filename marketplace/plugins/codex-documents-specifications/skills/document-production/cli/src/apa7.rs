use std::io::Read;

use regex::Regex;

use crate::{invalid, Fail, Info, Outcome, Pass, Report, Warn};

const FENCE: &str = r"^\s*(`{3,}|~{3,})";
const HEADING: &str =
    r"(?im)^\s*(?:#{1,6}\s*)?(references|reference|參考資料|參考文獻|引用文獻)\s*#*\s*$";
const PARENTHETICAL: &str = r"\([A-ZÀ-ÖØ-Ý][^()]{0,80}?,\s*(?:19|20)\d{2}[a-z]?\)";
const NARRATIVE: &str = r"\b[A-ZÀ-ÖØ-Ý][A-Za-zÀ-ÖØ-öø-ÿ'’-]+\s+\((?:19|20)\d{2}[a-z]?\)";
const DOI: &str = r"(?i)\b10\.\d{4,9}/[-._;()/:A-Z0-9İı]+\b";
const DOI_URL: &str = r"(?i)https://doi\.org/10\.\d{4,9}/\S+";
const OLD_DOI_PREFIX: &str = r"(?i)\bdoi:\s*10\.\d{4,9}/\S+";

pub(crate) fn validate(mut file: impl Read, require_doi: bool) -> Outcome {
    let mut text = String::new();
    if let Err(error) = file.read_to_string(&mut text) {
        return invalid("input", error);
    }
    let text = without_fenced_code(&text);
    let mut report = Report::default();

    if let Some(heading) = pattern(HEADING).captures(&text) {
        report.check(
            Pass,
            "reference-section",
            format_args!("detected heading/label: {}", &heading[1]),
        );
    } else {
        report.check(
            Fail,
            "reference-section",
            "no recognizable References/參考資料 section detected",
        );
    }
    let citations = count(PARENTHETICAL, &text) + count(NARRATIVE, &text);
    if citations > 0 {
        report.check(
            Pass,
            "in-text-citations",
            format_args!("detected at least {citations} author-year citation patterns"),
        );
    } else {
        report.check(
            Fail,
            "in-text-citations",
            "no author-year citation pattern detected",
        );
    }

    let doi_urls = count(DOI_URL, &text);
    if doi_urls > 0 {
        report.check(
            Pass,
            "doi-format",
            format_args!("found {doi_urls} https://doi.org/... DOI URLs"),
        );
    } else if pattern(DOI).is_match(&text) {
        report.check(
            Warn,
            "doi-format",
            "DOI detected but not normalized to https://doi.org/... form",
        );
    } else {
        report.check(
            if require_doi { Fail } else { Info },
            "doi-format",
            "no DOI detected; acceptable only when cited sources genuinely have no DOI",
        );
    }

    let legacy = count(OLD_DOI_PREFIX, &text);
    if legacy > 0 {
        report.check(
            Warn,
            "legacy-doi-prefix",
            format_args!("found {legacy} legacy 'doi:' forms; prefer https://doi.org/..."),
        );
    } else {
        report.check(Pass, "legacy-doi-prefix", "none detected");
    }

    report.check(
        Info,
        "scope",
        "this is a heuristic presence check; verify author names, dates, titles, journal metadata, italics, punctuation, and source support separately",
    );
    report.finish()
}

fn pattern(expression: &str) -> Regex {
    Regex::new(expression).expect("valid APA 7 pattern")
}

fn count(expression: &str, text: &str) -> usize {
    pattern(expression).find_iter(text).count()
}

fn without_fenced_code(text: &str) -> String {
    let fence_pattern = pattern(FENCE);
    let mut open_fence = None;
    let mut lines = Vec::new();
    let normalized = text.replace("\r\n", "\n");
    for line in normalized.split_terminator([
        '\n', '\r', '\x0b', '\x0c', '\x1c', '\x1d', '\x1e', '\u{85}', '\u{2028}', '\u{2029}',
    ]) {
        if let Some(captures) = fence_pattern.captures(line) {
            let token = captures.get(1).expect("fence capture");
            let marker = token.as_str().as_bytes()[0];
            let length = token.len();

            match open_fence {
                None => open_fence = Some((marker, length)),
                Some((open_marker, open_length))
                    if marker == open_marker
                        && length >= open_length
                        && line[token.end()..].trim().is_empty() =>
                {
                    open_fence = None;
                }
                _ => {}
            }
        } else if open_fence.is_none() {
            lines.push(line);
        }
    }
    lines.join("\n")
}
