//! Scrollback export to PlainText, Markdown, and strictly escaped HTML with a
//! mandatory secret-redaction confirmation gate.

use std::path::Path;

use crate::error::SessionToolError;
use crate::persist::write_atomic_0600;
use crate::sanitize::{strip_unsafe_controls, strip_unsafe_controls_with_map};

const REDACTED_MARKER: &str = "[REDACTED]";

/// Target format for scrollback export.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    /// Plain text lines joined with `\n`.
    PlainText,
    /// Markdown fenced code block with dynamic fence length.
    Markdown,
    /// Complete standalone HTML5 document with strict escaping and no scripts.
    Html,
}

/// User confirmation state for detected secrets in scrollback content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RedactionDecision {
    /// Default: export refuses when potential secrets are detected.
    #[default]
    Unconfirmed,
    /// Replace every detected secret span with `[REDACTED]`.
    RedactDetected,
    /// User explicitly reviewed the content and confirmed unredacted export.
    ConfirmedReviewedByUser,
}

/// Category of detected secret pattern (never contains the secret value).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretKind {
    /// HTTP `Authorization: Bearer ...` credential.
    BearerToken,
    /// GitHub personal access or fine-grained token.
    GitHubToken,
    /// AWS access key identifier (`AKIA...` / `ASIA...`).
    AwsAccessKey,
    /// PEM private key block header/content.
    PrivateKey,
    /// Generic password, secret, or API key assignment.
    CredentialAssignment,
}

/// Location metadata for a detected secret span without storing the secret value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SecretFinding {
    /// 0-based line index within the scrollback slice.
    pub line_index: usize,
    /// Category of the detected secret.
    pub kind: SecretKind,
    /// Inclusive byte start offset within the line.
    pub byte_start: usize,
    /// Exclusive byte end offset within the line.
    pub byte_end: usize,
}

/// Request parameters for exporting terminal scrollback.
#[derive(Debug, Clone)]
pub struct ExportRequest<'a> {
    /// Scrollback lines to export.
    pub lines: &'a [String],
    /// Output format.
    pub format: ExportFormat,
    /// Optional document title (used in HTML `<title>`).
    pub title: Option<&'a str>,
    /// Explicit secret-redaction confirmation decision.
    pub redaction: RedactionDecision,
}

impl<'a> ExportRequest<'a> {
    /// Creates an export request with [`RedactionDecision::Unconfirmed`].
    #[must_use]
    pub fn new(lines: &'a [String], format: ExportFormat) -> Self {
        Self {
            lines,
            format,
            title: None,
            redaction: RedactionDecision::Unconfirmed,
        }
    }
}

/// Result of a successful scrollback export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportOutput {
    /// Rendered export document.
    pub content: String,
    /// Format used to render `content`.
    pub format: ExportFormat,
    /// Number of secret findings detected in the input.
    pub secret_findings_count: usize,
    /// Whether detected secrets were redacted in `content`.
    pub redacted: bool,
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'+' | b'/' | b'=')
}

fn is_unquoted_token_delimiter(b: u8) -> bool {
    b.is_ascii_whitespace()
        || matches!(
            b,
            b'"' | b'\'' | b',' | b';' | b'<' | b'>' | b')' | b'}' | b']' | b'&'
        )
}

fn starts_with_redacted_marker(slice: &str) -> bool {
    slice.strip_prefix(REDACTED_MARKER).is_some_and(|rest| {
        rest.as_bytes()
            .first()
            .is_none_or(|&b| is_unquoted_token_delimiter(b))
    })
}

fn scan_bearer_tokens(line_index: usize, line: &str, out: &mut Vec<SecretFinding>) {
    let lower = line.to_ascii_lowercase();
    let mut search_from = 0usize;
    while let Some(rel) = lower.get(search_from..).and_then(|s| s.find("bearer")) {
        let pos = search_from + rel;
        let after_kw = pos + "bearer".len();
        let before_ok = pos == 0
            || lower
                .as_bytes()
                .get(pos - 1)
                .is_none_or(|&b| !is_ident_byte(b));
        if before_ok && let Some(rest) = line.get(after_kw..) {
            let ws_len = rest
                .bytes()
                .take_while(|b| *b == b' ' || *b == b'\t')
                .count();
            if ws_len > 0
                && let Some(token_slice) = rest.get(ws_len..)
                && !starts_with_redacted_marker(token_slice)
            {
                let token_len = token_slice
                    .bytes()
                    .take_while(|&b| !is_unquoted_token_delimiter(b))
                    .count();
                let token_start = after_kw + ws_len;
                let token_end = token_start + token_len;
                if token_len >= 6
                    && line.get(token_start..token_end) != Some(REDACTED_MARKER)
                {
                    out.push(SecretFinding {
                        line_index,
                        kind: SecretKind::BearerToken,
                        byte_start: token_start,
                        byte_end: token_end,
                    });
                }
            }
        }
        search_from = after_kw;
    }
}

fn scan_github_tokens(line_index: usize, line: &str, out: &mut Vec<SecretFinding>) {
    const PREFIXES: &[&str] = &["ghp_", "gho_", "ghu_", "ghs_", "ghr_", "github_pat_"];
    for prefix in PREFIXES {
        let mut search_from = 0usize;
        while let Some(rel) = line.get(search_from..).and_then(|s| s.find(prefix)) {
            let start = search_from + rel;
            let after = start + prefix.len();
            let before_ok = start == 0
                || line
                    .as_bytes()
                    .get(start - 1)
                    .is_none_or(|&b| !is_ident_byte(b));
            if before_ok && let Some(rest) = line.get(after..) {
                let tail_len = rest.bytes().take_while(|&b| is_ident_byte(b)).count();
                if tail_len >= 10 {
                    out.push(SecretFinding {
                        line_index,
                        kind: SecretKind::GitHubToken,
                        byte_start: start,
                        byte_end: after + tail_len,
                    });
                }
            }
            search_from = after;
        }
    }
}

fn scan_aws_keys(line_index: usize, line: &str, out: &mut Vec<SecretFinding>) {
    for prefix in ["AKIA", "ASIA"] {
        let mut search_from = 0usize;
        while let Some(rel) = line.get(search_from..).and_then(|s| s.find(prefix)) {
            let start = search_from + rel;
            let end = start + 20;
            let before_ok = start == 0
                || line
                    .as_bytes()
                    .get(start - 1)
                    .is_none_or(|&b| !is_ident_byte(b));
            let after_ok = line.as_bytes().get(end).is_none_or(|&b| !is_ident_byte(b));
            if before_ok
                && after_ok
                && let Some(candidate) = line.get(start + 4..end)
                && candidate.len() == 16
                && candidate
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            {
                out.push(SecretFinding {
                    line_index,
                    kind: SecretKind::AwsAccessKey,
                    byte_start: start,
                    byte_end: end,
                });
            }
            search_from = start + 4;
        }
    }
}

fn scan_credential_assignments(
    line_index: usize,
    line: &str,
    out: &mut Vec<SecretFinding>,
) {
    const KEYS: &[&str] = &[
        "password",
        "passwd",
        "secret",
        "api_key",
        "apikey",
        "access_token",
        "auth_token",
        "client_secret",
        "token",
        "access_key",
        "secret_access_key",
    ];
    let lower = line.to_ascii_lowercase();
    for key in KEYS {
        let mut search_from = 0usize;
        while let Some(rel) = lower.get(search_from..).and_then(|s| s.find(key)) {
            let pos = search_from + rel;
            let after_key = pos + key.len();
            // Allow `_` before the key so prefixed env vars like OPENAI_API_KEY match.
            let before_ok = pos == 0
                || lower
                    .as_bytes()
                    .get(pos - 1)
                    .is_none_or(|&b| !b.is_ascii_alphanumeric());
            if before_ok && let Some(rest) = line.get(after_key..) {
                // Allow an optional closing quote between key and ':'/'=' (e.g. JSON `"password": "..."`).
                let key_quote_len = match rest.as_bytes().first().copied() {
                    Some(b'"' | b'\'') => 1usize,
                    _ => 0usize,
                };
                if let Some(after_key_quote) = rest.get(key_quote_len..) {
                    let ws1 = after_key_quote
                        .bytes()
                        .take_while(|b| *b == b' ' || *b == b'\t')
                        .count();
                    let sep_byte = after_key_quote.as_bytes().get(ws1).copied();
                    if matches!(sep_byte, Some(b'=' | b':'))
                        && let Some(after_sep) = after_key_quote.get(ws1 + 1..)
                    {
                        let ws2 = after_sep
                            .bytes()
                            .take_while(|b| *b == b' ' || *b == b'\t')
                            .count();
                        let quote_byte = after_sep.as_bytes().get(ws2).copied();
                        let (val_start, val_len) = if let Some(quote @ (b'"' | b'\'')) =
                            quote_byte
                        {
                            let start = after_key + key_quote_len + ws1 + 1 + ws2 + 1;
                            let len = line.get(start..).map_or(0, |val_slice| {
                                let mut escaped = false;
                                let mut n = 0usize;
                                for b in val_slice.bytes() {
                                    if escaped {
                                        escaped = false;
                                        n += 1;
                                    } else if b == b'\\' {
                                        escaped = true;
                                        n += 1;
                                    } else if b == quote {
                                        break;
                                    } else {
                                        n += 1;
                                    }
                                }
                                n
                            });
                            (start, len)
                        } else {
                            let start = after_key + key_quote_len + ws1 + 1 + ws2;
                            let is_redacted = line
                                .get(start..)
                                .is_some_and(starts_with_redacted_marker);
                            if is_redacted {
                                (start, 0)
                            } else {
                                let len = line.get(start..).map_or(0, |val_slice| {
                                    val_slice
                                        .bytes()
                                        .take_while(|&b| !is_unquoted_token_delimiter(b))
                                        .count()
                                });
                                (start, len)
                            }
                        };
                        let val_end = val_start + val_len;
                        if val_len > 0
                            && let Some(val_text) = line.get(val_start..val_end)
                            && val_text.bytes().any(is_token_byte)
                            && val_text != REDACTED_MARKER
                        {
                            out.push(SecretFinding {
                                line_index,
                                kind: SecretKind::CredentialAssignment,
                                byte_start: val_start,
                                byte_end: val_end,
                            });
                        }
                    }
                }
            }
            search_from = after_key;
        }
    }
}

/// Scans scrollback lines for built-in secret patterns without returning secret values.
///
/// # Examples
///
/// ```
/// use ourio_session_tools::scan_secrets;
///
/// let lines = vec!["password=example_secret_val".to_string()];
/// let findings = scan_secrets(&lines);
/// assert_eq!(findings.len(), 1);
/// ```
#[must_use]
pub fn scan_secrets(lines: &[String]) -> Vec<SecretFinding> {
    let mut findings = Vec::new();
    let mut in_pem_key = false;

    for (idx, line) in lines.iter().enumerate() {
        let mapped = strip_unsafe_controls_with_map(line);
        let clean = mapped.text.as_str();
        let is_pem_end =
            clean.contains("-----END ") && clean.contains("PRIVATE KEY-----");

        if let Some(begin_pos) = clean.find("-----BEGIN ")
            && clean
                .get(begin_pos..)
                .is_some_and(|s| s.contains("PRIVATE KEY-----"))
        {
            let after_begin_offset = begin_pos + "-----BEGIN ".len();
            let ends_on_same_line = clean
                .get(after_begin_offset..)
                .and_then(|after_begin| after_begin.find("-----END "))
                .is_some_and(|end_rel| {
                    clean
                        .get(after_begin_offset + end_rel..)
                        .is_some_and(|s| s.contains("PRIVATE KEY-----"))
                });
            in_pem_key = !ends_on_same_line;
            findings.push(SecretFinding {
                line_index: idx,
                kind: SecretKind::PrivateKey,
                byte_start: 0,
                byte_end: line.len(),
            });
            continue;
        }
        if in_pem_key {
            findings.push(SecretFinding {
                line_index: idx,
                kind: SecretKind::PrivateKey,
                byte_start: 0,
                byte_end: line.len(),
            });
            if is_pem_end {
                in_pem_key = false;
            }
            continue;
        }

        let mut line_findings = Vec::new();
        scan_bearer_tokens(idx, clean, &mut line_findings);
        scan_github_tokens(idx, clean, &mut line_findings);
        scan_aws_keys(idx, clean, &mut line_findings);
        scan_credential_assignments(idx, clean, &mut line_findings);

        for finding in line_findings {
            if let Some((byte_start, byte_end)) =
                mapped.map_span(finding.byte_start, finding.byte_end)
            {
                findings.push(SecretFinding {
                    line_index: finding.line_index,
                    kind: finding.kind,
                    byte_start,
                    byte_end,
                });
            }
        }
    }

    findings.sort_by_key(|f| (f.line_index, f.byte_start, f.byte_end));
    findings.dedup_by_key(|f| (f.line_index, f.byte_start, f.byte_end));
    findings
}

fn redact_line(line: &str, line_findings: &[&SecretFinding]) -> String {
    if line_findings.is_empty() {
        return line.to_string();
    }

    let mut merged: Vec<(usize, usize)> = Vec::new();
    for f in line_findings {
        let start = f.byte_start.min(line.len());
        let end = f.byte_end.min(line.len());
        if start > end || !line.is_char_boundary(start) || !line.is_char_boundary(end) {
            continue;
        }
        if let Some(last) = merged.last_mut()
            && start <= last.1
        {
            last.1 = last.1.max(end);
        } else {
            merged.push((start, end));
        }
    }

    let mut out = String::with_capacity(line.len());
    let mut cursor = 0usize;
    for (start, end) in merged {
        if let Some(prefix) = line.get(cursor..start) {
            out.push_str(prefix);
        }
        out.push_str(REDACTED_MARKER);
        cursor = end;
    }
    if let Some(suffix) = line.get(cursor..) {
        out.push_str(suffix);
    }
    out
}

fn longest_backtick_run(text: &str) -> usize {
    let mut max_run = 0usize;
    let mut current = 0usize;
    for ch in text.chars() {
        if ch == '`' {
            current += 1;
            if current > max_run {
                max_run = current;
            }
        } else {
            current = 0;
        }
    }
    max_run
}

fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            other => out.push(other),
        }
    }
    out
}

/// Exports terminal scrollback lines in the requested format, enforcing the secret gate.
///
/// Sanitizes VT/ANSI escape sequences, control characters, bidi controls, and zero-width
/// format characters in both `lines` and `title` before secret scanning and rendering.
/// Refuses with [`SessionToolError::SecretConfirmationRequired`] when secrets are detected
/// and `request.redaction` is [`RedactionDecision::Unconfirmed`].
///
/// # Errors
///
/// Returns [`SessionToolError::SecretConfirmationRequired`] if potential secrets are
/// detected while `request.redaction` is [`RedactionDecision::Unconfirmed`].
///
/// # Examples
///
/// ```
/// use ourio_session_tools::{ExportFormat, ExportRequest, export_scrollback};
///
/// let lines = vec!["hello world".to_string()];
/// let req = ExportRequest::new(&lines, ExportFormat::PlainText);
/// let out = export_scrollback(&req).unwrap();
/// assert_eq!(out.content, "hello world");
/// ```
pub fn export_scrollback(
    request: &ExportRequest<'_>,
) -> Result<ExportOutput, SessionToolError> {
    let sanitized_lines: Vec<String> = request
        .lines
        .iter()
        .map(|l| strip_unsafe_controls(l))
        .collect();
    let sanitized_title: Option<String> = request.title.map(strip_unsafe_controls);

    let line_findings = scan_secrets(&sanitized_lines);
    let title_findings = sanitized_title
        .as_ref()
        .map(|t| scan_secrets(std::slice::from_ref(t)))
        .unwrap_or_default();
    let secret_findings_count = line_findings.len() + title_findings.len();

    let (prepared_lines, prepared_title, redacted): (Vec<String>, Option<String>, bool) =
        if secret_findings_count > 0 {
            match request.redaction {
                RedactionDecision::Unconfirmed => {
                    tracing::warn!(
                        findings_count = secret_findings_count,
                        "scrollback export refused pending secret redaction confirmation"
                    );
                    return Err(SessionToolError::SecretConfirmationRequired {
                        findings_count: secret_findings_count,
                    });
                }
                RedactionDecision::RedactDetected => {
                    let mut out_lines = Vec::with_capacity(sanitized_lines.len());
                    for (idx, line) in sanitized_lines.iter().enumerate() {
                        let per_line: Vec<&SecretFinding> = line_findings
                            .iter()
                            .filter(|f| f.line_index == idx)
                            .collect();
                        out_lines.push(redact_line(line, &per_line));
                    }
                    let out_title = sanitized_title.as_deref().map(|t| {
                        let refs: Vec<&SecretFinding> = title_findings.iter().collect();
                        redact_line(t, &refs)
                    });
                    (out_lines, out_title, true)
                }
                RedactionDecision::ConfirmedReviewedByUser => {
                    (sanitized_lines, sanitized_title, false)
                }
            }
        } else {
            (sanitized_lines, sanitized_title, false)
        };

    let joined = prepared_lines.join("\n");

    let content = match request.format {
        ExportFormat::PlainText => joined,
        ExportFormat::Markdown => {
            let fence_len = longest_backtick_run(&joined).saturating_add(1).max(3);
            let fence = "`".repeat(fence_len);
            format!("{fence}text\n{joined}\n{fence}\n")
        }
        ExportFormat::Html => {
            let raw_title = prepared_title
                .as_deref()
                .unwrap_or("Ourio Scrollback Export");
            let safe_title = escape_html(raw_title);
            let safe_body = escape_html(&joined);
            format!(
                "<!DOCTYPE html>\n\
                 <html lang=\"en\">\n\
                 <head>\n\
                 <meta charset=\"utf-8\">\n\
                 <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
                 <title>{safe_title}</title>\n\
                 <style>body{{margin:1rem;font-family:monospace;background:#111;color:#eee}}pre{{white-space:pre-wrap;word-break:break-word}}</style>\n\
                 </head>\n\
                 <body>\n\
                 <pre>{safe_body}</pre>\n\
                 </body>\n\
                 </html>\n"
            )
        }
    };

    Ok(ExportOutput {
        content,
        format: request.format,
        secret_findings_count,
        redacted,
    })
}

/// Exports terminal scrollback and atomically persists it to `path` with `0600` permissions.
///
/// Enforces the secret-redaction gate before creating or modifying any file on disk,
/// rejects symlinks and non-regular targets, writes through a `0600` sibling temporary
/// file with `sync_all()` on both file and parent directory, and cleans up on error.
///
/// # Errors
///
/// Returns [`SessionToolError::SecretConfirmationRequired`] if secrets are detected while
/// `request.redaction` is [`RedactionDecision::Unconfirmed`], or [`SessionToolError::Io`]
/// if target validation or atomic persistence fails.
///
/// # Examples
///
/// ```
/// use ourio_session_tools::{
///     ExportFormat, ExportRequest, export_scrollback_to_file,
/// };
///
/// let dir = tempfile::tempdir().unwrap();
/// let dest = dir.path().join("scrollback.txt");
/// let lines = vec!["hello world".to_string()];
/// let req = ExportRequest::new(&lines, ExportFormat::PlainText);
/// let out = export_scrollback_to_file(&req, &dest).unwrap();
/// assert_eq!(std::fs::read_to_string(&dest).unwrap(), out.content);
/// ```
pub fn export_scrollback_to_file(
    request: &ExportRequest<'_>,
    path: &Path,
) -> Result<ExportOutput, SessionToolError> {
    let output = export_scrollback(request)?;
    write_atomic_0600(path, output.content.as_bytes())?;
    Ok(output)
}
