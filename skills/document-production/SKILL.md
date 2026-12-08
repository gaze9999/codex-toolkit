---
name: document-production
description: Create requested downloadable PDF, DOCX or Markdown artifacts from supplied content and sources. Use for finished document delivery, not chat-only drafts, source extraction or repository README/license maintenance.
metadata:
  short-description: Default-PDF document production pipeline with DOCX and Markdown support
  version: "0.6.2"
  author: "gaze9999"
  repository: "https://github.com/gaze9999/codex-toolkit"
---

# Document Production

Write AI-facing guides, briefs, indexes and handoffs in concise English. Human-facing authored Chinese uses concise Taiwan Traditional Chinese and Taiwan wording, never Simplified characters. Use the selected punctuation profile, otherwise preserve the document's style or use normal conventions for new prose. Preserve requested languages, source quotations, contractual copy, code, URLs and versions. These defaults apply even when Global is unavailable. Read relevant sections/symbols first and retain checked source/version pointers. Expand only when confidence is insufficient or the specification is unclear/conflicting; do not require whole-file/document reads by default. Preserve source-defined copy and validation/error behavior; an evidence gap is not permission to invent it.

Turn user content, sources, and constraints into deliverable documents rather than drafts or generation prompts. Default to PDF; honor explicit DOCX, Markdown, or multi-format requests.
Activate only when the user explicitly requests a finished downloadable artifact. For chat-only drafting, summaries, translation, or planning, use the corresponding workflow instead.

## Core workflow

- Derive the goal, audience, existing material, required sources, and constraints from the request before building the information architecture; ask only for gaps that materially affect the artifact.
- When external information is required, use reliable sources that directly support the claim and verify time-sensitive facts first.
- Create an actual openable artifact at the requested or authorized destination. Inspect an existing target before replacing it and preserve independent changes. Preserve user-supplied facts, figures, terminology, and citations; do not invent unsupported information.
- Choose available document, spreadsheet, chart or conversion capabilities by the requested format, editability, layout and data boundary. Follow the selected capability's own instructions, verify its actual output and formula-calculation support, and use local processing when data cannot leave the approved environment. Use relevant format guidance only when needed. For standalone LaTeX, prefer an available built-in editor and compiler, retain the same source for follow-up edits, and distinguish compilation from visual QA.
- Read [Document Production Guidelines](references/document-production-guidelines.md) when format-specific or layout guidance is needed.

## Format and quality

Write the supported action or conclusion directly. Include a limitation only when it changes the reader's decision or operation, with its concrete impact and handling beside that step. Keep pending acceptance in the existing work record and relevant handoff; omit repeated disclaimers from reusable instructions and finished prose. Preserve authoritative quotations and required legal notices.

- PDF: preserve selectable text and correct Traditional Chinese or Japanese rendering; inspect contents, headings, tables, and whitespace when rendering is available.
- DOCX: use native Heading, TOC, and page-number fields; render when needed to confirm pagination and contents.
- Markdown: keep a continuous heading hierarchy and do not simulate pagination or fixed paper layout.
- Across formats, keep facts, sections, and citations consistent while allowing format-specific layout differences.
- Before delivery, check every authored or changed passage with the available textlint MCP (`lintText` / `lintFile`) or local textlint CLI using the maintained language profile, whatever wrote the file: editor tools, shell commands, scripts or generators. Lifecycle hooks may cover only some of these writes and are not a substitute. Check PDF/DOCX/HTML source prose before rendering. Resolve style findings such as filler prefaces and boilerplate disclaimers by stating the concrete condition or removing the phrase, then review meaning and Taiwan terminology manually. Preserve source quotes, legal text, code, identifiers and English/Japanese conventions. Report unavailable, failed or unchecked coverage. Sensitive content may skip tool processing and temporary files; review it manually and report the exception.

For scientific, medical, health, pharmaceutical, or psychological content, use APA 7 in-text citations and references. All other factual claims also require traceable sources that directly support them.

For teaching order, purpose-specific outline references, examples/images and explanation-first wording, read [document presentation](references/presentation.md) only when that aspect is in scope. Preserve an effective existing structure during maintenance, patch the affected content/references and avoid broad rewrites or document moves without authorized need. Keep authoritative wording, legal notices, side effects, data boundaries and material verification limits.

## On-demand verification

Run the bundled [document validator](cli/Cargo.toml) from this Skill directory. Use an existing compatible `document-validator` build or use Cargo with Rust 1.89 or newer. The existing `scripts/validate_pdf.py`, `scripts/validate_docx.py` and `scripts/validate_apa7.py` commands also forward to the Rust CLI. In the examples, replace the build cache and input paths with your own.

```sh
cargo run --locked --manifest-path cli/Cargo.toml --target-dir "/path/to/build-cache" -- pdf "document.pdf"
cargo run --locked --manifest-path cli/Cargo.toml --target-dir "/path/to/build-cache" -- docx "document.docx"
cargo run --locked --manifest-path cli/Cargo.toml --target-dir "/path/to/build-cache" -- apa7 "canonical.md"
```

The PDF command checks basic structure. The DOCX command inspects heading styles, fields and repeat-header flags inside the OOXML package. The APA 7 command checks citation signals in Markdown or plain text. Add `--require-doi` to fail when no DOI is detected. The commands return 0 for a completed check without failures, 1 for a failed check, and 2 for an invocation or input error. Warnings alone do not fail a check. Inspect the rendered PDF or DOCX when available.

For Markdown structure, run `markdown-checks validate <file>` when available. Use equivalent available inspection when a validator is unavailable, and report which checks ran and what remains unverified. Install optional tooling only with user authorization.

In the final response, list only deliverable links, formats, completed checks, and unverified items.

### MCP (stdio)

Build once, then configure the client to start the binary with one approved absolute directory:

```sh
cargo build --release --locked --manifest-path cli/Cargo.toml --target-dir "/path/to/build-cache"
```

```json
{"command": "/path/to/build-cache/release/document-validator", "args": ["mcp", "--root", "/absolute/approved/directory"]}
```

Tools: `document_validate_pdf`, `document_validate_docx`, `document_validate_apa7`. Each takes `path` (relative to the root, or absolute inside it); APA 7 also takes `require_doi`. Results contain `verdict`, `exit_code`, `failures`, `warnings` and `checks` (`severity`, `check`, `detail`). A failed or invalid document is a normal result. Rejected arguments, inaccessible paths and budget overruns set `isError`. Each MCP call reads up to 32 MiB of file data and 16 MiB per decompressed DOCX XML part, with a 16 KiB result budget. The server reads files inside the approved root and performs up to two validations concurrently.
