use std::collections::HashSet;
use std::convert::Infallible;
use std::io::{Read, Seek};

use regex::bytes::Regex;
use roxmltree::{Document, Node};
use zip::ZipArchive;

use crate::{invalid, Fail, Info, Outcome, Pass, Report, Warn};

const WORD_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const DOCUMENT: &str = "word/document.xml";
const STYLES: &str = "word/styles.xml";
const SETTINGS: &str = "word/settings.xml";
const REQUIRED: [&str; 3] = ["[Content_Types].xml", DOCUMENT, STYLES];

pub(crate) fn validate(file: impl Read + Seek) -> Outcome {
    validate_parts(file, |source, _| {
        let mut data = Vec::new();
        Ok::<_, Infallible>(source.read_to_end(&mut data).ok().map(|_| data))
    })
    .unwrap()
}

pub(crate) fn validate_parts<E>(
    file: impl Read + Seek,
    mut read: impl FnMut(&mut dyn Read, &'static str) -> Result<Option<Vec<u8>>, E>,
) -> Result<Outcome, E> {
    let mut archive = match ZipArchive::new(file) {
        Ok(archive) => archive,
        Err(_) => return Ok(invalid("package", "not a valid ZIP/OOXML package")),
    };
    let mut report = Report::default();

    let missing: Vec<_> = REQUIRED
        .into_iter()
        .filter(|needed| !archive.file_names().any(|name| name == *needed))
        .collect();
    if missing.is_empty() {
        report.check(Pass, "required-parts", "core OOXML parts present");
    } else {
        report.check(Fail, "required-parts", missing.join(", "));
    }

    let document = read_part(&mut archive, DOCUMENT, &mut read)?;
    let Some(document) = document
        .as_deref()
        .and_then(|xml| Document::parse(xml).ok())
    else {
        report.check(Fail, "document-xml", "cannot parse word/document.xml");
        return Ok(report.stop(1));
    };
    let root = document.root_element();
    check_headings(root, &mut report);
    check_fields(root, &mut report);

    let settings = read_part(&mut archive, SETTINGS, &mut read)?;
    let settings = settings
        .as_deref()
        .and_then(|xml| Document::parse(xml).ok());
    check_settings(settings.as_ref(), &mut report);

    check_tables(root, &mut report);

    let styles = read_part(&mut archive, STYLES, &mut read)?;
    let styles = styles.as_deref().and_then(|xml| Document::parse(xml).ok());
    check_styles(styles.as_ref(), &mut report);

    report.check(
        Info,
        "visual-qa",
        "render/pagination QA is still required when available",
    );
    Ok(report.finish())
}

fn read_part<E>(
    archive: &mut ZipArchive<impl Read + Seek>,
    name: &'static str,
    read: &mut impl FnMut(&mut dyn Read, &'static str) -> Result<Option<Vec<u8>>, E>,
) -> Result<Option<String>, E> {
    match archive.by_name(name) {
        Ok(mut source) => Ok(read(&mut source, name)?.and_then(decode_xml)),
        Err(_) => Ok(None),
    }
}

fn decode_xml(mut data: Vec<u8>) -> Option<String> {
    type ReadUnit = fn([u8; 2]) -> u16;
    let (utf16, skip): (Option<ReadUnit>, _) = match data.as_slice() {
        [0xff, 0xfe, ..] => (Some(u16::from_le_bytes), 2),
        [0xfe, 0xff, ..] => (Some(u16::from_be_bytes), 2),
        [b'<', 0, b'?', 0, ..] => (Some(u16::from_le_bytes), 0),
        [0, b'<', 0, b'?', ..] => (Some(u16::from_be_bytes), 0),
        _ => (None, 0),
    };
    if let Some(decode) = utf16 {
        let (pairs, remainder) = data[skip..].as_chunks::<2>();
        if !remainder.is_empty() {
            return None;
        }
        let text: Vec<_> = pairs.iter().copied().map(decode).collect();
        return String::from_utf16(&text).ok();
    }

    if data.starts_with(b"\xef\xbb\xbf") {
        data.drain(..3);
    }
    let declaration = Regex::new(r#"(?i-u)^<\?xml[^>]*\bencoding\s*=\s*["']([^"']+)["']"#)
        .expect("valid XML encoding pattern");
    if let Some(label) = declaration.captures(&data).and_then(|fields| fields.get(1)) {
        let label = label.as_bytes();
        if label.eq_ignore_ascii_case(b"iso-8859-1") || label.eq_ignore_ascii_case(b"latin-1") {
            return Some(data.into_iter().map(char::from).collect());
        }
        if label.eq_ignore_ascii_case(b"us-ascii") || label.eq_ignore_ascii_case(b"ascii") {
            return data.is_ascii().then(|| String::from_utf8(data).unwrap());
        }
        let encoding = encoding_rs::Encoding::for_label(label)?;
        return encoding
            .decode_without_bom_handling_and_without_replacement(&data)
            .map(|value| value.into_owned());
    }
    String::from_utf8(data).ok()
}

fn named<'a, 'input>(
    root: Node<'a, 'input>,
    name: &'static str,
) -> impl Iterator<Item = Node<'a, 'input>> {
    root.descendants()
        .skip(1)
        .filter(move |node| node.has_tag_name((WORD_NS, name)))
}

fn child_path<'a, 'input>(
    root: Node<'a, 'input>,
    parent: &str,
    child: &str,
) -> Option<Node<'a, 'input>> {
    root.children()
        .filter(|node| node.has_tag_name((WORD_NS, parent)))
        .flat_map(|node| node.children())
        .find(|node| node.has_tag_name((WORD_NS, child)))
}

fn check_headings(root: Node<'_, '_>, report: &mut Report) {
    let headings = named(root, "p")
        .filter_map(|paragraph| child_path(paragraph, "pPr", "pStyle"))
        .filter_map(|style| style.attribute((WORD_NS, "val")))
        .filter(|value| value.to_lowercase().starts_with("heading"))
        .count();
    if headings > 0 {
        report.check(
            Pass,
            "headings",
            format_args!("found {headings} Heading-style paragraphs"),
        );
    } else {
        report.check(Warn, "headings", "no Heading-style paragraphs found");
    }
}

fn check_fields(root: Node<'_, '_>, report: &mut Report) {
    let instructions = named(root, "instrText")
        .map(|node| node.text().unwrap_or_default())
        .collect::<Vec<_>>()
        .join(" ")
        .to_uppercase();
    if instructions.contains("TOC") {
        report.check(Pass, "toc-field", "native TOC field detected");
    } else {
        report.check(Warn, "toc-field", "no native TOC field detected");
    }

    let page = format!(" {instructions} ").contains(" PAGE ")
        || instructions.trim_start().starts_with("PAGE");
    let num_pages = instructions.contains("NUMPAGES");
    if page || num_pages {
        report.check(
            Pass,
            "page-fields",
            format_args!("PAGE={}, NUMPAGES={}", flag(page), flag(num_pages)),
        );
    } else {
        report.check(Warn, "page-fields", "PAGE/NUMPAGES fields not detected");
    }
}

fn flag(value: bool) -> &'static str {
    if value {
        "True"
    } else {
        "False"
    }
}

fn check_settings(settings: Option<&Document<'_>>, report: &mut Report) {
    let Some(update) = settings.and_then(|xml| named(xml.root_element(), "updateFields").next())
    else {
        report.check(Warn, "update-fields", "updateFieldsOnOpen not detected");
        return;
    };
    let value = update.attribute((WORD_NS, "val")).unwrap_or("true");
    match value.to_lowercase().as_str() {
        "false" | "0" | "off" => {
            report.check(Warn, "update-fields", "updateFields exists but is disabled")
        }
        _ => report.check(Pass, "update-fields", "updateFieldsOnOpen is enabled"),
    }
}

fn check_tables(root: Node<'_, '_>, report: &mut Report) {
    let mut total = 0;
    let mut headers = 0;
    for table in named(root, "tbl") {
        total += 1;
        let first_row = table
            .children()
            .find(|node| node.has_tag_name((WORD_NS, "tr")));
        if first_row
            .and_then(|row| child_path(row, "trPr", "tblHeader"))
            .is_some()
        {
            headers += 1;
        }
    }
    if total == 0 {
        report.check(Pass, "table-headers", "no tables present");
    } else {
        report.check(
            if headers == total { Pass } else { Warn },
            "table-headers",
            format_args!("{headers}/{total} tables have repeat-header on first row"),
        );
    }
}

fn check_styles(styles: Option<&Document<'_>>, report: &mut Report) {
    let ids = styles
        .map(|xml| {
            named(xml.root_element(), "style")
                .filter_map(|style| style.attribute((WORD_NS, "styleId")))
                .filter(|id| !id.is_empty())
                .collect::<HashSet<_>>()
                .len()
        })
        .unwrap_or_default();
    if ids > 0 {
        report.check(Pass, "styles", format_args!("parsed {ids} styles"));
    } else {
        report.check(Warn, "styles", "styles.xml contained no readable style IDs");
    }
}
