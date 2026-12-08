use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "document-validator-{}-{}-{sequence}",
            std::process::id(),
            now.as_nanos()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn write(&self, filename: &str, contents: &[u8]) -> PathBuf {
        let path = self.0.join(filename);
        fs::write(&path, contents).unwrap();
        path
    }

    fn archive(&self, filename: &str, parts: &[(&str, &[u8])]) -> PathBuf {
        let path = self.0.join(filename);
        let mut zip = ZipWriter::new(File::create(&path).unwrap());
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for &(part, contents) in parts {
            zip.start_file(part, options).unwrap();
            zip.write_all(contents).unwrap();
        }
        zip.finish().unwrap();
        path
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run(format: &str, file: &Path, options: &[&str], status: i32) -> String {
    let result = Command::new(env!("CARGO_BIN_EXE_document-validator"))
        .arg(format)
        .arg(file)
        .args(options)
        .output()
        .unwrap();
    let stdout = String::from_utf8(result.stdout).unwrap();
    assert_eq!(result.status.code(), Some(status), "{stdout}");
    assert!(result.stderr.is_empty());
    stdout
}

#[test]
fn pdf_byte_checks() {
    let fixture = Fixture::new();
    let pdf = fixture.write(
        "input.PDF",
        b"%PDF-1.5\n/Type/Pages /Type\x0b/Page /Type/PageLabels /Encrypt\n%%EOF",
    );
    let report = run("pdf", &pdf, &[], 0);
    assert!(report.contains("approximately 1 page objects detected"));
    assert!(report.contains("WARN: encryption"));
    assert!(report.contains("SUMMARY: failures=0 warnings=1"));

    let invalid = fixture.write("invalid.pdf", b"");
    let report = run("pdf", &invalid, &[], 1);
    assert!(report.contains("FAIL: signature"));
    assert!(report.contains("FAIL: eof"));
    assert!(report.contains("FAIL: size"));
    assert!(report.contains("SUMMARY: failures=3 warnings=1"));
    assert!(run("pdf", &fixture.0.join("missing.pdf"), &[], 2).contains("FAIL: file"));
}

#[test]
fn docx_fields_styles_and_repeat_headers() {
    const WORD: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    let fixture = Fixture::new();
    let document = format!(
        r#"<m:document xmlns:m="{WORD}">
          <m:p><m:pPr><m:pStyle m:val="Heading1"/></m:pPr>
            <m:instrText> TOC </m:instrText><m:instrText> PAGE </m:instrText>
            <m:instrText>NUMPAGES</m:instrText>
          </m:p>
          <m:tbl><m:tr><m:trPr><m:tblHeader/></m:trPr></m:tr></m:tbl>
          <m:tbl><m:tr/><m:tr><m:trPr><m:tblHeader/></m:trPr></m:tr></m:tbl>
        </m:document>"#
    );
    let document = [0xfe, 0xff]
        .into_iter()
        .chain(document.encode_utf16().flat_map(u16::to_be_bytes))
        .collect::<Vec<_>>();
    let styles = format!(
        r#"<w:styles xmlns:w="{WORD}"><w:style w:styleId="Normal"/>
          <w:style w:styleId="Heading1"/><w:style w:styleId="Normal"/></w:styles>"#
    );
    let settings =
        format!(r#"<w:settings xmlns:w="{WORD}"><w:updateFields w:val="off"/></w:settings>"#);
    let docx = fixture.archive(
        "input.docx",
        &[
            ("[Content_Types].xml", b"<Types/>"),
            ("word/document.xml", &document),
            ("word/styles.xml", styles.as_bytes()),
            ("word/settings.xml", settings.as_bytes()),
        ],
    );
    let report = run("docx", &docx, &[], 0);
    for line in [
        "PASS: headings - found 1 Heading-style paragraphs",
        "PASS: toc-field - native TOC field detected",
        "PASS: page-fields - PAGE=True, NUMPAGES=True",
        "WARN: update-fields - updateFields exists but is disabled",
        "WARN: table-headers - 1/2 tables have repeat-header on first row",
        "PASS: styles - parsed 2 styles",
        "SUMMARY: failures=0 warnings=2",
    ] {
        assert!(report.contains(line), "{report}");
    }

    let malformed = fixture.archive("malformed.docx", &[("word/document.xml", b"<invalid")]);
    let report = run("docx", &malformed, &[], 1);
    assert!(report.contains("FAIL: required-parts - [Content_Types].xml, word/styles.xml"));
    assert!(report.contains("FAIL: document-xml"));
    let bad_zip = fixture.write("bad.docx", b"not a zip");
    assert!(run("docx", &bad_zip, &[], 2).contains("FAIL: package"));
}

#[test]
fn apa7_fences_and_doi_levels() {
    let fixture = Fixture::new();
    let text = "# 參考文獻\r\nÉric (2024) and (Smith, 2023)\n        ~~~~md\n(Bogus, 2022)\n~~~\nhttps://doi.org/10.9999/hidden\n~~~~\n";
    let no_doi = fixture.write("no-doi.markdown", text.as_bytes());
    let report = run("apa7", &no_doi, &["--require-doi"], 1);
    assert!(report.contains("detected heading/label: 參考文獻"));
    assert!(report.contains("detected at least 2 author-year citation patterns"));
    assert!(report.contains("FAIL: doi-format"));

    let legacy = fixture.write("legacy.txt", format!("{text}doi:10.1234/abc").as_bytes());
    let report = run("apa7", &legacy, &["--require-doi"], 0);
    assert!(report.contains("WARN: doi-format"));
    assert!(report.contains("WARN: legacy-doi-prefix"));
    assert!(report.contains("SUMMARY: failures=0 warnings=2"));

    let normalized = fixture.write(
        "normalized.md",
        format!("{text}https://doi.org/10.1234/abc").as_bytes(),
    );
    let report = run("apa7", &normalized, &["--require-doi"], 0);
    assert!(report.contains("PASS: doi-format - found 1 https://doi.org/... DOI URLs"));

    let undecodable = fixture.write("non-utf8.md", b"\xff");
    assert!(run("apa7", &undecodable, &[], 2).contains("FAIL: input"));
}

#[test]
fn legacy_docx_encoding_and_doi_case_folding() {
    let fixture = Fixture::new();
    let docx = fixture.archive(
        "legacy.docx",
        &[
            ("[Content_Types].xml", b"<Types/>"),
            ("word/styles.xml", b"<styles/>"),
            (
                "word/document.xml",
                b"<?xml version='1.0' encoding='windows-1252'?><document>\x93quoted\x94</document>",
            ),
        ],
    );
    assert!(!run("docx", &docx, &[], 0).contains("FAIL: document-xml"));
    for suffix in ["ı", "İ"] {
        let text = format!("Blanc (2024)\n# References\ndoi:10.1234/{suffix}");
        let path = fixture.write("citation.md", text.as_bytes());
        assert!(run("apa7", &path, &["--require-doi"], 0).contains("WARN: doi-format"));
    }
}
