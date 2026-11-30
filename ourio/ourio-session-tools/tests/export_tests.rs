//! Integration tests for scrollback export (PlainText, Markdown, HTML) and secret-redaction gate.

use ourio_session_tools::{
    ExportFormat, ExportRequest, RedactionDecision, SessionToolError, export_scrollback,
    scan_secrets,
};

fn lines(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

fn gh_token(suffix: &str) -> String {
    ["gh", "p_", suffix].concat()
}

fn aws_access_key(suffix: &str) -> String {
    ["AK", "IA", suffix].concat()
}

fn sk_test_key(suffix: &str) -> String {
    ["sk_", "test_", suffix].concat()
}

fn pem_marker(kind: &str, label: &str) -> String {
    ["-----", kind, " ", label, "-----"].concat()
}

#[test]
fn export_plain_text_clean_scrollback() {
    let data = lines(&["$ cargo test", "test result: ok. 5 passed"]);
    let req = ExportRequest::new(&data, ExportFormat::PlainText);
    let out = export_scrollback(&req).unwrap();
    assert_eq!(out.format, ExportFormat::PlainText);
    assert_eq!(out.secret_findings_count, 0);
    assert!(!out.redacted);
    assert_eq!(out.content, "$ cargo test\ntest result: ok. 5 passed");
}

#[test]
fn export_markdown_uses_dynamic_fence_longer_than_content_backticks() {
    let data = lines(&[
        "normal line",
        "```rust",
        "fn tricky() {}",
        "`````",
        "after five backticks",
    ]);
    let req = ExportRequest::new(&data, ExportFormat::Markdown);
    let out = export_scrollback(&req).unwrap();
    assert!(out.content.starts_with("``````text\n"));
    assert!(out.content.ends_with("\n``````\n"));
    assert!(out.content.contains("`````"));
}

#[test]
fn export_html_strictly_escapes_and_strips_controls_without_scripts() {
    let data = lines(&[
        "<script>alert('xss')</script>",
        "a & b \"quoted\" 'single' > <",
        "bidi\u{202E}attack\x07bell\x1b[31mred",
    ]);
    let mut req = ExportRequest::new(&data, ExportFormat::Html);
    req.title = Some("<title>&\"'xss");
    let out = export_scrollback(&req).unwrap();

    assert!(out.content.starts_with("<!DOCTYPE html>"));
    assert!(!out.content.contains("<script>"));
    assert!(
        out.content
            .contains("&lt;script&gt;alert(&#x27;xss&#x27;)&lt;/script&gt;")
    );
    assert!(
        out.content
            .contains("a &amp; b &quot;quoted&quot; &#x27;single&#x27; &gt; &lt;")
    );
    assert!(
        out.content
            .contains("<title>&lt;title&gt;&amp;&quot;&#x27;xss</title>")
    );
    assert!(!out.content.contains('\u{202E}'));
    assert!(!out.content.contains('\x07'));
    assert!(!out.content.contains('\x1b'));
}

#[test]
fn secret_gate_refuses_unconfirmed_export_without_leaking_secret_values() {
    let bearer_val = "SuperSecretBearerToken987654";
    let gh_val = gh_token("1234567890abcdefABCDEF1234567890");
    let aws_val = aws_access_key("IOSFODNN7EXAMPLE");
    let pw_val = "hunter2_super_secret";
    let pem_begin = pem_marker("BEGIN", "RSA PRIVATE KEY");
    let pem_end = pem_marker("END", "RSA PRIVATE KEY");
    let data = lines(&[
        &format!("Authorization: Bearer {bearer_val}"),
        &format!("token_line {gh_val}"),
        &format!("aws={aws_val}"),
        &pem_begin,
        "MIIEowIBAAKCAQEA...",
        &pem_end,
        &format!("password={pw_val}"),
    ]);

    let findings = scan_secrets(&data);
    assert!(findings.len() >= 5);

    let req = ExportRequest::new(&data, ExportFormat::PlainText);
    let err = export_scrollback(&req).unwrap_err();
    match &err {
        SessionToolError::SecretConfirmationRequired { findings_count } => {
            assert!(*findings_count >= 5);
        }
        other => panic!("expected SecretConfirmationRequired, got {other:?}"),
    }

    let rendered_err = format!("{err} {err:?}");
    for secret in [bearer_val, gh_val.as_str(), aws_val.as_str(), pw_val] {
        assert!(
            !rendered_err.contains(secret),
            "error leaked secret substring"
        );
    }
}

#[test]
fn secret_gate_redacts_when_requested_and_allows_explicit_user_confirmation() {
    let bearer_val = "TopSecretTokenAbcdef12345";
    let gh_val = gh_token("abcdef0123456789ABCDEF0123456789");
    let aws_val = aws_access_key("1234567890ABCDEF");
    let pw_val = "MyPassWord99!";
    let pem_begin = pem_marker("BEGIN", "OPENSSH PRIVATE KEY");
    let pem_end = pem_marker("END", "OPENSSH PRIVATE KEY");
    let data = lines(&[
        &format!("Authorization: Bearer {bearer_val}"),
        &format!("gh={gh_val}"),
        &format!("aws_id={aws_val}"),
        &format!("password={pw_val}"),
        &pem_begin,
        "secret-key-body-line",
        &pem_end,
    ]);

    let mut redact_req = ExportRequest::new(&data, ExportFormat::Markdown);
    redact_req.redaction = RedactionDecision::RedactDetected;
    let redacted = export_scrollback(&redact_req).unwrap();
    assert!(redacted.redacted);
    assert!(redacted.secret_findings_count >= 5);
    assert!(redacted.content.contains("[REDACTED]"));
    for secret in [
        bearer_val,
        gh_val.as_str(),
        aws_val.as_str(),
        pw_val,
        "secret-key-body-line",
    ] {
        assert!(
            !redacted.content.contains(secret),
            "redacted export leaked {secret}"
        );
    }

    let mut confirmed_req = ExportRequest::new(&data, ExportFormat::PlainText);
    confirmed_req.redaction = RedactionDecision::ConfirmedReviewedByUser;
    let confirmed = export_scrollback(&confirmed_req).unwrap();
    assert!(!confirmed.redacted);
    assert!(confirmed.secret_findings_count >= 5);
    assert!(confirmed.content.contains(bearer_val));
}

#[test]
fn credential_scanner_catches_prefixed_env_json_quoted_multiword_and_multi_per_line() {
    let sk_val = sk_test_key("value_12345");
    let data = lines(&[
        &format!("OPENAI_API_KEY={sk_val}"),
        "DB_PASSWORD=super_db_pass_99",
        "OAUTH_CLIENT_SECRET=oauth_sec_777",
        "AWS_SECRET_ACCESS_KEY=aws_sec_key_888",
        "SERVICE_TOKEN=tok_val_456",
        "{\"password\": \"multi word json secret\"}",
        "DB_PASSWORD=\"escaped \\\"quote\\\" secret value\" API_KEY='single quoted multi word'",
    ]);

    let findings = scan_secrets(&data);
    assert!(
        findings.len() >= 8,
        "expected >= 8 findings, got {}: {findings:?}",
        findings.len()
    );

    let mut req = ExportRequest::new(&data, ExportFormat::PlainText);
    req.redaction = RedactionDecision::RedactDetected;
    let out = export_scrollback(&req).unwrap();
    for leaked in [
        sk_val.as_str(),
        "super_db_pass_99",
        "oauth_sec_777",
        "aws_sec_key_888",
        "tok_val_456",
        "multi word json secret",
        "multi",
        "escaped",
        "secret value",
        "single quoted multi word",
    ] {
        assert!(
            !out.content.contains(leaked),
            "redacted output leaked {leaked:?} in:\n{}",
            out.content
        );
    }
}

#[test]
fn export_sanitizes_before_scanning_and_gates_secrets_in_title() {
    let split_gh = format!("{}{}", ["gh", "p_\x07"].concat(), "1234567890abcdef1234");
    let data = vec![split_gh];

    let unconfirmed = ExportRequest::new(&data, ExportFormat::PlainText);
    assert!(matches!(
        export_scrollback(&unconfirmed),
        Err(SessionToolError::SecretConfirmationRequired { findings_count }) if findings_count >= 1
    ));

    let mut redacted_req = ExportRequest::new(&data, ExportFormat::PlainText);
    redacted_req.redaction = RedactionDecision::RedactDetected;
    let out = export_scrollback(&redacted_req).unwrap();
    assert!(out.redacted);
    assert_eq!(out.content, "[REDACTED]");

    let clean_lines = lines(&["hello world"]);
    let secret_title = "Session password=title_secret_val";
    let mut title_unconfirmed = ExportRequest::new(&clean_lines, ExportFormat::Html);
    title_unconfirmed.title = Some(secret_title);
    assert!(matches!(
        export_scrollback(&title_unconfirmed),
        Err(SessionToolError::SecretConfirmationRequired { findings_count }) if findings_count >= 1
    ));

    let mut title_redacted = ExportRequest::new(&clean_lines, ExportFormat::Html);
    title_redacted.title = Some(secret_title);
    title_redacted.redaction = RedactionDecision::RedactDetected;
    let title_out = export_scrollback(&title_redacted).unwrap();
    assert!(title_out.redacted);
    assert!(!title_out.content.contains("title_secret_val"));
    assert!(
        title_out
            .content
            .contains("<title>Session password=[REDACTED]</title>")
    );
}

#[test]
fn single_line_pem_does_not_redact_subsequent_lines() {
    let single_line_pem = format!(
        "{}MIIEvQIBADANBg{}",
        pem_marker("BEGIN", "PRIVATE KEY"),
        pem_marker("END", "PRIVATE KEY"),
    );
    let data = lines(&[&single_line_pem, "normal subsequent output line"]);
    let mut req = ExportRequest::new(&data, ExportFormat::PlainText);
    req.redaction = RedactionDecision::RedactDetected;
    let out = export_scrollback(&req).unwrap();
    assert_eq!(out.content, "[REDACTED]\nnormal subsequent output line");
}

#[test]
fn f1_strips_vt_ansi_osc_dcs_and_zero_width_before_secret_scan_and_render() {
    let sgr_gh = format!(
        "\x1b[31m{}\x1b[0m\x1b[1m1234567890abcdef1234\x1b[0m",
        ["gh", "p_"].concat()
    );
    let sgr_aws = format!("\u{9b}32m{}\x1b[0mIOSFODNN7EXAMPLE", ["AK", "IA"].concat());
    let sgr_bearer =
        "Authorization: \x1b[33mBearer\x1b[0m \x1b[36mSecretBearerVal999\x1b[0m";
    let zw_pw = "pass\u{200B}word\u{FEFF}=\u{2060}ZeroWidthSecret42";
    let sgr_pem = format!(
        "\x1b[35m{}\x1b[0mBODY\x1b[35m{}\x1b[0m",
        pem_marker("BEGIN", "RSA PRIVATE KEY"),
        pem_marker("END", "RSA PRIVATE KEY"),
    );
    let osc_line = "\x1b]8;;https://evil.example\x07visible\x1b]8;;\x07\x1b]52;c;c2VjcmV0\x1b\\\x1bPignored_dcs\x1b\\\x1b_ignored_apc\x1b\\ok";

    let data = lines(&[&sgr_gh, &sgr_aws, sgr_bearer, zw_pw, &sgr_pem, osc_line]);

    let unconfirmed = ExportRequest::new(&data, ExportFormat::PlainText);
    let err = export_scrollback(&unconfirmed).unwrap_err();
    match err {
        SessionToolError::SecretConfirmationRequired { findings_count } => {
            assert!(
                findings_count >= 5,
                "expected >= 5 secret findings after VT/zero-width stripping, got {findings_count}"
            );
        }
        other => panic!("expected SecretConfirmationRequired, got {other:?}"),
    }

    let mut req = ExportRequest::new(&data, ExportFormat::PlainText);
    req.redaction = RedactionDecision::RedactDetected;
    let out = export_scrollback(&req).unwrap();
    assert!(out.redacted);
    for leaked in [
        "1234567890abcdef1234",
        "IOSFODNN7EXAMPLE",
        "SecretBearerVal999",
        "ZeroWidthSecret42",
        "evil.example",
        "c2VjcmV0",
        "ignored_dcs",
        "ignored_apc",
        "[31m",
        "[0m",
        "\u{200B}",
        "\u{FEFF}",
        "\u{2060}",
    ] {
        assert!(
            !out.content.contains(leaked),
            "output leaked {leaked:?} in:\n{}",
            out.content
        );
    }
    assert!(
        out.content.ends_with("visibleok"),
        "expected OSC/DCS/APC stripped to 'visibleok', got:\n{}",
        out.content
    );
}

#[test]
fn f5_redacted_export_is_idempotent_under_scan_secrets() {
    let gh_val = gh_token("abcdef0123456789ABCDEF0123456789");
    let aws_val = aws_access_key("1234567890ABCDEF");
    let data = lines(&[
        concat!("Authorization: Bearer ", "TopSec", "retBearerToken12345"),
        &format!("gh={gh_val}"),
        &format!("aws_id={aws_val}"),
        "password=unquoted_secret_val",
        "{\"password\": \"quoted json secret\"}",
        "API_KEY=another_unquoted_key, token=third_secret",
    ]);

    let mut req = ExportRequest::new(&data, ExportFormat::PlainText);
    req.redaction = RedactionDecision::RedactDetected;
    let out = export_scrollback(&req).unwrap();
    let redacted_lines: Vec<String> = out.content.lines().map(String::from).collect();
    let second_scan = scan_secrets(&redacted_lines);
    assert!(
        second_scan.is_empty(),
        "expected 0 findings on redacted output, got {second_scan:?} for:\n{}",
        out.content
    );
}

#[test]
fn f3_export_scrollback_to_file_enforces_0600_secret_gate_and_symlink_dir_refusal() {
    use ourio_session_tools::export_scrollback_to_file;
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use tempfile::tempdir;

    let dir = tempdir().unwrap();

    // Unconfirmed secret export must refuse before creating any file.
    let secret_data = lines(&["password=super_secret_pw"]);
    let unconfirmed = ExportRequest::new(&secret_data, ExportFormat::PlainText);
    let secret_dest = dir.path().join("blocked.txt");
    assert!(matches!(
        export_scrollback_to_file(&unconfirmed, &secret_dest),
        Err(SessionToolError::SecretConfirmationRequired { .. })
    ));
    assert!(!secret_dest.exists());

    // Clean export writes atomically with 0o600 permissions.
    let clean_data = lines(&["safe output"]);
    let clean_req = ExportRequest::new(&clean_data, ExportFormat::PlainText);
    let dest = dir.path().join("export.txt");
    let out = export_scrollback_to_file(&clean_req, &dest).unwrap();
    assert_eq!(fs::read_to_string(&dest).unwrap(), out.content);
    let meta = fs::symlink_metadata(&dest).unwrap();
    assert_eq!(meta.permissions().mode() & 0o777, 0o600);

    // Symlink target must be refused without mutating victim.
    let victim = dir.path().join("victim.txt");
    fs::write(&victim, "untouched").unwrap();
    let link = dir.path().join("link.txt");
    symlink(&victim, &link).unwrap();
    assert!(export_scrollback_to_file(&clean_req, &link).is_err());
    assert_eq!(fs::read_to_string(&victim).unwrap(), "untouched");

    // Directory target must be refused.
    let subdir = dir.path().join("subdir");
    fs::create_dir(&subdir).unwrap();
    assert!(export_scrollback_to_file(&clean_req, &subdir).is_err());

    // No leftover temp files.
    let entries: Vec<String> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        entries.iter().all(|name| !name.starts_with(".ourio-tmp-")),
        "unexpected leftover temp files: {entries:?}"
    );
}

#[test]
fn r2_f1_scan_secrets_direct_strips_vt_and_zero_width_with_valid_offsets() {
    let sgr_gh = format!(
        "\x1b[31m{}\x1b[0m1234567890abcdef1234\x1b[0m",
        ["gh", "p_"].concat()
    );
    let zw_pw = "pass\u{200B}word\u{FEFF}=\u{2060}ZeroWidthSecret42";
    let sgr_bearer =
        "Authorization: \x1b[33mBearer\x1b[0m \x1b[36mSecretBearerVal999\x1b[0m";
    let sgr_pem = format!(
        "\x1b[35m{}\x1b[0mBODY\x1b[35m{}\x1b[0m",
        pem_marker("BEGIN", "RSA PRIVATE KEY"),
        pem_marker("END", "RSA PRIVATE KEY"),
    );

    let data = lines(&[&sgr_gh, zw_pw, sgr_bearer, &sgr_pem]);
    let findings = scan_secrets(&data);
    assert!(
        findings.len() >= 4,
        "expected >= 4 findings from direct scan_secrets on VT/zero-width-split secrets, got {findings:?}"
    );

    for f in &findings {
        let line = &data[f.line_index];
        assert!(
            f.byte_start < f.byte_end && f.byte_end <= line.len(),
            "invalid span {f:?} for line len {}",
            line.len()
        );
        assert!(
            line.is_char_boundary(f.byte_start) && line.is_char_boundary(f.byte_end),
            "non-char-boundary span {f:?} in {line:?}"
        );
    }

    let gh_finding = findings.iter().find(|f| f.line_index == 0).unwrap();
    assert!(
        data[0][gh_finding.byte_start..gh_finding.byte_end]
            .contains("1234567890abcdef1234")
    );
    let pw_finding = findings.iter().find(|f| f.line_index == 1).unwrap();
    assert_eq!(
        &data[1][pw_finding.byte_start..pw_finding.byte_end],
        "ZeroWidthSecret42"
    );
    let bearer_finding = findings.iter().find(|f| f.line_index == 2).unwrap();
    assert_eq!(
        &data[2][bearer_finding.byte_start..bearer_finding.byte_end],
        "SecretBearerVal999"
    );
}

#[test]
fn r2_f2_redacted_export_is_idempotent_across_plaintext_markdown_and_html() {
    let data = lines(&[
        concat!("(Authorization: Bearer ", "TopSec", "retBearer987654)"),
        "password=unquoted_secret_val",
        "token=tok_val_123&other=1",
        "{\"password\": \"quoted json secret\"}",
    ]);

    for format in [
        ExportFormat::PlainText,
        ExportFormat::Markdown,
        ExportFormat::Html,
    ] {
        let mut req = ExportRequest::new(&data, format);
        req.title = Some("Session password=title_secret_val");
        req.redaction = RedactionDecision::RedactDetected;
        let out = export_scrollback(&req).unwrap();
        assert!(out.redacted);

        let redacted_lines: Vec<String> = out.content.lines().map(String::from).collect();
        let second_scan = scan_secrets(&redacted_lines);
        assert!(
            second_scan.is_empty(),
            "expected 0 findings on redacted {format:?} output, got {second_scan:?} for:\n{}",
            out.content
        );

        let re_export = ExportRequest::new(&redacted_lines, format);
        assert!(
            export_scrollback(&re_export).is_ok(),
            "expected Unconfirmed re-export of redacted {format:?} output to succeed"
        );
    }
}

#[test]
fn r3_f2_csi_consumes_non_c1_unicode_and_final_byte_before_secret_scan() {
    let param_unicode = "gh\x1b[31\u{200B}mp_1234567890abcdef1234";
    let intermediate_unicode = "gh\x1b[31 \u{200B}\u{200C}mp_1234567890abcdef1234";
    let c1_osc_inside_csi = "\x1b[31\u{9d}52;c;c2VjcmV0\x07visible";

    let secret_data = lines(&[param_unicode, intermediate_unicode]);
    let findings = scan_secrets(&secret_data);
    assert_eq!(
        findings.len(),
        2,
        "expected both non-C1-Unicode-split CSI secrets to be detected, got {findings:?}"
    );

    let unconfirmed = ExportRequest::new(&secret_data, ExportFormat::PlainText);
    assert!(matches!(
        export_scrollback(&unconfirmed),
        Err(SessionToolError::SecretConfirmationRequired { findings_count: 2 })
    ));

    let mut redact_req = ExportRequest::new(&secret_data, ExportFormat::PlainText);
    redact_req.redaction = RedactionDecision::RedactDetected;
    let redacted = export_scrollback(&redact_req).unwrap();
    assert!(redacted.redacted);
    assert_eq!(redacted.content, "[REDACTED]\n[REDACTED]");

    // C1 controls (\u{80}..\u{9f}) must still break out of CSI so outer C1 dispatch runs.
    let c1_data = lines(&[c1_osc_inside_csi]);
    let c1_req = ExportRequest::new(&c1_data, ExportFormat::PlainText);
    let c1_out = export_scrollback(&c1_req).unwrap();
    assert_eq!(c1_out.content, "visible");
}
