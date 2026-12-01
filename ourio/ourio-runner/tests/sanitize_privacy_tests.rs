//! Regression tests for display sanitization, command payload sanitization, and privacy filters (F1, F2, F8).

use ourio_runner::{
    MAX_COMMAND_CHARS, RunnerPrivacyConfig, looks_like_secret_command, sanitize_command_payload,
    sanitize_display_text, sanitize_title,
};

#[test]
fn f1_sanitize_handles_ecma48_csi_with_embedded_esc_and_c1_sequences() {
    // Embedded ESC inside malformed CSI must break and parse the next CSI cleanly
    assert_eq!(sanitize_title("\x1b[1;\x1b[31mHello\x1b[0m"), "Hello");

    // 8-bit C1 CSI (\u{009B})
    assert_eq!(sanitize_title("\u{009B}31;1mAlert\u{009B}0m"), "Alert");

    // 7-bit & 8-bit OSC, DCS, SOS, PM, APC terminated by BEL, ESC \, ST (\u{009C}), CAN (\x18), SUB (\x1A)
    assert_eq!(sanitize_title("\x1bP1$rpayload\x1b\\AfterDCS"), "AfterDCS");
    assert_eq!(sanitize_title("\x1bXsecret\u{009C}AfterSOS"), "AfterSOS");
    assert_eq!(sanitize_title("\x1b^privmsg\x07AfterPM"), "AfterPM");
    assert_eq!(sanitize_title("\x1b_appcmd\x18AfterAPC"), "AfterAPC");
    assert_eq!(sanitize_title("\u{0090}dcs8\u{009C}Ok1"), "Ok1");
    assert_eq!(sanitize_title("\u{0098}sos8\x1aOk2"), "Ok2");
    assert_eq!(sanitize_title("\u{009D}0;title\x07Ok3"), "Ok3");
    assert_eq!(sanitize_title("\u{009E}pm8\x1b\\Ok4"), "Ok4");
    assert_eq!(sanitize_title("\u{009F}apc8\u{009C}Ok5"), "Ok5");

    // nF sequence: ESC + intermediate (0x20..=0x2F)+ + final (0x30..=0x7E)
    assert_eq!(sanitize_title("\x1b(B\x1b)0Normal\x1b#8Text"), "NormalText");
}

#[test]
fn f1_sanitize_strips_zero_width_invisible_and_tag_characters() {
    let input = concat!(
        "A\u{00AD}B\u{034F}C\u{180E}D",
        "\u{200B}\u{200C}\u{200D}\u{200E}\u{200F}",
        "E\u{202A}\u{202E}F",
        "\u{2060}\u{2061}\u{2062}\u{2063}\u{2064}\u{206F}",
        "G\u{FEFF}H\u{FFF9}\u{FFFA}\u{FFFB}I",
        "\u{E0001}\u{E0041}\u{E007F}J"
    );
    assert_eq!(sanitize_display_text(input, 64), "ABCDEFGHIJ");
}

#[test]
fn f2_privacy_blocks_tab_newline_ansi_and_zwsp_toctou_bypasses() {
    let privacy = RunnerPrivacyConfig {
        include_recent_commands: true,
        command_filter_patterns: vec!["vault *".to_owned()],
        redact_secret_commands: true,
        ..RunnerPrivacyConfig::default()
    };

    assert!(!privacy.is_command_permitted("vault\tread secret/x", None, None, false));
    assert!(!privacy.is_command_permitted("vault\nread secret/x", None, None, false));
    assert!(!privacy.is_command_permitted("\x1b[31mvault\x1b[0m read secret/x", None, None, false));
    assert!(!privacy.is_command_permitted("v\u{200B}ault read secret/x", None, None, false));
    assert!(!privacy.is_command_permitted("ssh\u{200B}pass -p demo ssh host", None, None, false));
}

#[test]
fn f2_secret_detector_handles_shell_separators_quoted_spaces_urls_flags_and_prefixes() {
    // Shell separators ; & | (
    assert!(looks_like_secret_command("echo ok;API_KEY=demo123"));
    assert!(looks_like_secret_command("true&&SECRET=demo123"));
    assert!(looks_like_secret_command("cat a|TOKEN=demo123"));
    assert!(looks_like_secret_command("(PASSWORD=demo123)"));

    // Quoted value with leading space spanning tokens
    assert!(looks_like_secret_command(
        "export API_KEY=\" secret value\""
    ));
    assert!(looks_like_secret_command("export API_KEY=' secret value'"));

    // URL with '@' in username and token-only https://<token>@host
    assert!(looks_like_secret_command(
        "curl https://alice@corp.example:demo@example.invalid/api"
    ));
    assert!(looks_like_secret_command(
        "git clone https://demo-pat-value@example.invalid/org/repo.git"
    ));

    // Additional CLI flags & headers & sshpass word boundary
    assert!(looks_like_secret_command("cli --token demo"));
    assert!(looks_like_secret_command("cli --access-token demo"));
    assert!(looks_like_secret_command("cli --auth-token demo"));
    assert!(looks_like_secret_command("cli --private-key demo"));
    assert!(looks_like_secret_command("cli --client-secret demo"));
    assert!(looks_like_secret_command(
        "curl -u alice:demo https://example.invalid"
    ));
    assert!(looks_like_secret_command(
        "curl --user alice:demo https://example.invalid"
    ));
    assert!(looks_like_secret_command(
        "curl -H 'Authorization: Token demo' https://example.invalid"
    ));
    assert!(looks_like_secret_command(
        "curl -H 'X-API-Key: demo' https://example.invalid"
    ));
    assert!(looks_like_secret_command("sshpass\t-p demo ssh host"));
    assert!(looks_like_secret_command("echo ok;sshpass -e ssh host"));

    // Token prefixes constructed via concat! so secretscan never flags synthetic fixtures
    let ghp = format!("echo {}", concat!("ghp", "_1234567890abcdef"));
    let github_pat = format!("echo {}", concat!("github_pat", "_11abcdef"));
    let glpat = format!("echo {}", concat!("glpat", "-abcdef123456"));
    let sk = format!("echo {}", concat!("sk", "-proj123456"));
    let xoxb = format!("echo {}", concat!("xoxb", "-123456-abcdef"));
    let akia = format!("echo {}", concat!("AKIA", "IOSFODNN7EXAMPLE"));
    let age = format!("echo {}", concat!("AGE-SECRET-KEY", "-1EXAMPLEKEY"));

    assert!(looks_like_secret_command(&ghp));
    assert!(looks_like_secret_command(&github_pat));
    assert!(looks_like_secret_command(&glpat));
    assert!(looks_like_secret_command(&sk));
    assert!(looks_like_secret_command(&xoxb));
    assert!(looks_like_secret_command(&akia));
    assert!(looks_like_secret_command(&age));

    // Benign commands must not false-positive
    assert!(!looks_like_secret_command("git push -u origin main"));
    assert!(!looks_like_secret_command("disk-usage --all"));
    assert!(!looks_like_secret_command("export API_KEY=\"\""));
}

#[test]
fn f8_privacy_trims_ids_and_matches_unicode_case_insensitively() {
    let privacy = RunnerPrivacyConfig {
        include_recent_commands: true,
        excluded_workspaces: vec![" ws-private ".to_owned()],
        incognito_panes: vec![" pane-incog ".to_owned()],
        command_filter_patterns: vec!["ÉCOLE *".to_owned()],
        redact_secret_commands: true,
    };

    assert!(privacy.is_workspace_excluded("ws-private"));
    assert!(privacy.is_workspace_excluded("  ws-private\t"));
    assert!(privacy.is_pane_incognito("pane-incog"));
    assert!(privacy.is_pane_incognito(" pane-incog "));
    assert!(privacy.matches_command_filter("école deploy"));
}

#[test]
fn r2_b1_unterminated_control_string_stops_at_embedded_esc_or_c1_and_blocks_empty_or_payload_bypass()
 {
    // Unterminated OSC/DCS followed by embedded 7-bit CSI or 8-bit C1 must not swallow visible text
    assert_eq!(
        sanitize_title("\x1b]0;unterminated\x1b[31mVisible\x1b[0m"),
        "Visible"
    );
    assert_eq!(
        sanitize_title("\x1bPunterminated\u{009B}31mVisible\u{009B}0m"),
        "Visible"
    );
    assert_eq!(
        sanitize_title("\x1b]0;unterminated\u{009D}0;inner\x07After"),
        "After"
    );

    let privacy = RunnerPrivacyConfig {
        include_recent_commands: true,
        command_filter_patterns: vec!["vault *".to_owned(), "secret  cmd*".to_owned()],
        redact_secret_commands: true,
        ..RunnerPrivacyConfig::default()
    };

    // Embedded CSI inside unterminated OSC must not hide filtered/secret commands
    assert!(!privacy.is_command_permitted(
        "\x1b]0;unterminated\x1b[31mvault read secret/x",
        None,
        None,
        false
    ));

    // Empty or control-only commands must not be permitted
    assert!(!privacy.is_command_permitted("   ", None, None, false));
    assert!(!privacy.is_command_permitted("\x1b[31m\x1b[0m", None, None, false));
    assert!(!privacy.is_command_permitted("\x1b]0;only-osc", None, None, false));

    // Payload-specific form (two tabs -> two spaces, unlike collapsed display text) must be checked
    assert!(!privacy.is_command_permitted("secret\t\tcmd arg", None, None, false));
}

#[test]
fn r2_b2_command_payload_trims_trailing_crlf_normalizes_tabs_and_rejects_multiline() {
    assert_eq!(
        sanitize_command_payload("cargo test\n"),
        Some("cargo test".to_owned())
    );
    assert_eq!(
        sanitize_command_payload("cargo test\r\n"),
        Some("cargo test".to_owned())
    );
    assert_eq!(
        sanitize_command_payload("vault\tread"),
        Some("vault read".to_owned())
    );
    assert_eq!(
        sanitize_command_payload("echo\t\thello"),
        Some("echo  hello".to_owned())
    );

    // Tabs count toward MAX_COMMAND_CHARS without collapsing
    let over_limit = format!("a{}", "\t".repeat(MAX_COMMAND_CHARS));
    assert_eq!(sanitize_command_payload(&over_limit), None);

    // Interior line separators must reject the command rather than fusing lines
    assert_eq!(sanitize_command_payload("echo a\necho b"), None);
    assert_eq!(sanitize_command_payload("echo a\recho b"), None);
    assert_eq!(sanitize_command_payload("echo a\u{0085}echo b"), None);
    assert_eq!(sanitize_command_payload("echo a\u{2028}echo b"), None);
    assert_eq!(sanitize_command_payload("echo a\u{2029}echo b"), None);
}

#[test]
fn r2_s1_quoted_assignment_with_leading_space_and_case_insensitive_user_flag() {
    assert!(looks_like_secret_command(
        "env \"API_KEY= spaced value\" cmd"
    ));
    assert!(looks_like_secret_command(
        "env 'SECRET_KEY= spaced value' cmd"
    ));
    assert!(!looks_like_secret_command("export API_KEY="));

    assert!(looks_like_secret_command(
        "curl --USER=alice:demo https://example.invalid"
    ));
    assert!(looks_like_secret_command(
        "curl --User=alice:demo https://example.invalid"
    ));
}
