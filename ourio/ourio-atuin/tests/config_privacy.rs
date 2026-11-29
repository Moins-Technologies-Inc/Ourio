//! Integration tests for OD-5 Option A local-only Atuin privacy config builder and validator.

use std::os::unix::fs::PermissionsExt;

use ourio_atuin::config::{FISH_INIT_COMMAND, LocalOnlyConfig, validate_local_only_toml};
use ourio_atuin::error::AtuinError;
use tempfile::tempdir;

#[test]
fn local_only_defaults_match_od5_and_pass_atuin_client_validation() {
    let cfg = LocalOnlyConfig::local_only();
    assert!(!cfg.auto_sync);
    assert!(!cfg.update_check);
    assert!(cfg.secrets_filter);
    assert!(!cfg.output_enabled);
    assert!(!cfg.threads_enabled);
    assert!(cfg.sync_address.is_none());
    assert_eq!(
        LocalOnlyConfig::fish_init_command(),
        "atuin init fish --disable-up-arrow"
    );
    assert_eq!(FISH_INIT_COMMAND, "atuin init fish --disable-up-arrow");

    let rendered = cfg
        .render_toml()
        .expect("default local-only config must render");
    let validated = validate_local_only_toml(&rendered)
        .expect("rendered local-only TOML must validate cleanly");
    assert!(!validated.auto_sync());
    assert!(!validated.update_check());
    assert!(validated.secrets_filter());
    assert!(!validated.output_enabled());
    assert!(!validated.threads_enabled());
    assert_eq!(validated.raw_toml(), rendered);

    let unknown = atuin_client::settings::Settings::validate_str(&rendered)
        .expect("atuin-client must accept rendered local-only TOML");
    assert!(
        unknown.is_empty(),
        "rendered TOML must not contain unknown keys: {unknown:?}"
    );
}

#[test]
fn validator_rejects_auto_sync_enabled() {
    let toml = r#"
auto_sync = true
update_check = false
secrets_filter = true
[output]
enabled = false
[threads]
enabled = false
"#;
    let err = validate_local_only_toml(toml).expect_err("auto_sync = true must be rejected");
    assert!(matches!(err, AtuinError::PrivacyViolation { .. }));
}

#[test]
fn validator_rejects_update_check_enabled() {
    let toml = r#"
auto_sync = false
update_check = true
secrets_filter = true
[output]
enabled = false
[threads]
enabled = false
"#;
    let err = validate_local_only_toml(toml).expect_err("update_check = true must be rejected");
    assert!(matches!(err, AtuinError::PrivacyViolation { .. }));
}

#[test]
fn validator_rejects_secrets_filter_disabled() {
    let toml = r#"
auto_sync = false
update_check = false
secrets_filter = false
[output]
enabled = false
[threads]
enabled = false
"#;
    let err = validate_local_only_toml(toml).expect_err("secrets_filter = false must be rejected");
    assert!(matches!(err, AtuinError::PrivacyViolation { .. }));
}

#[test]
fn validator_rejects_output_and_threads_enabled() {
    let output_on = r#"
auto_sync = false
update_check = false
secrets_filter = true
[output]
enabled = true
[threads]
enabled = false
"#;
    assert!(matches!(
        validate_local_only_toml(output_on),
        Err(AtuinError::PrivacyViolation { .. })
    ));

    let threads_on = r#"
auto_sync = false
update_check = false
secrets_filter = true
[output]
enabled = false
[threads]
enabled = true
"#;
    assert!(matches!(
        validate_local_only_toml(threads_on),
        Err(AtuinError::PrivacyViolation { .. })
    ));
}

#[test]
fn validator_rejects_outbound_sync_address_when_local_only() {
    let outbound = r#"
auto_sync = false
update_check = false
secrets_filter = true
sync_address = "https://api.atuin.sh"
[output]
enabled = false
[threads]
enabled = false
"#;
    let err = validate_local_only_toml(outbound)
        .expect_err("outbound sync_address must be rejected in local-only mode");
    assert!(matches!(err, AtuinError::PrivacyViolation { .. }));
}

#[test]
fn write_atomic_enforces_0700_dir_and_0600_file_permissions() {
    let dir = tempdir().expect("tempdir");
    let config_dir = dir.path().join("ourio-atuin-cfg");
    let config_path = config_dir.join("config.toml");

    LocalOnlyConfig::local_only()
        .write_atomic(&config_path)
        .expect("atomic config write must succeed");

    let dir_mode = std::fs::metadata(&config_dir)
        .expect("dir metadata")
        .permissions()
        .mode()
        & 0o777;
    let file_mode = std::fs::metadata(&config_path)
        .expect("file metadata")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(dir_mode, 0o700);
    assert_eq!(file_mode, 0o600);

    let on_disk = std::fs::read_to_string(&config_path).expect("read config");
    validate_local_only_toml(&on_disk).expect("persisted config must validate");
}

#[test]
fn validator_rejects_legacy_and_unchecked_capture_and_network_bypasses() {
    let cases = [
        (
            "threads.capture legacy alias",
            "auto_sync = false\nupdate_check = false\nsecrets_filter = true\n[threads]\ncapture = true\n",
        ),
        (
            "ai.capture_sessions legacy key",
            "auto_sync = false\nupdate_check = false\nsecrets_filter = true\n[ai]\ncapture_sessions = true\n",
        ),
        (
            "ai.sessions.enabled legacy table",
            "auto_sync = false\nupdate_check = false\nsecrets_filter = true\n[ai.sessions]\nenabled = true\n",
        ),
        (
            "ai.endpoint unchecked key",
            "auto_sync = false\nupdate_check = false\nsecrets_filter = true\n[ai]\nendpoint = \"https://example.invalid\"\n",
        ),
        (
            "pty_proxy.enabled",
            "auto_sync = false\nupdate_check = false\nsecrets_filter = true\n[pty_proxy]\nenabled = true\n",
        ),
        (
            "pty_proxy.enable alias",
            "auto_sync = false\nupdate_check = false\nsecrets_filter = true\n[pty_proxy]\nenable = true\n",
        ),
        (
            "__debug__.hub_address",
            "auto_sync = false\nupdate_check = false\nsecrets_filter = true\n[__debug__]\nhub_address = \"http://127.0.0.1:50052\"\n",
        ),
        (
            "daemon.sync_frequency non-zero",
            "auto_sync = false\nupdate_check = false\nsecrets_filter = true\n[daemon]\nsync_frequency = 60\n",
        ),
    ];

    for (label, toml) in cases {
        let res = validate_local_only_toml(toml);
        assert!(
            matches!(res, Err(AtuinError::PrivacyViolation { .. })),
            "case '{label}' must fail with PrivacyViolation, got: {res:?}"
        );
    }
}

#[test]
fn write_atomic_rejects_symlinks_and_parent_dir() {
    use std::os::unix::fs::symlink;

    let dir = tempdir().expect("tempdir");
    let real_dir = dir.path().join("real");
    std::fs::create_dir(&real_dir).expect("create real dir");
    let target = real_dir.join("target.toml");
    std::fs::write(&target, "original").expect("write target");

    // 1. ParentDir (`..`)
    let with_parent = real_dir.join("..").join("real").join("config.toml");
    assert!(
        LocalOnlyConfig::local_only()
            .write_atomic(&with_parent)
            .is_err()
    );

    // 2. Leaf symlink
    let leaf_link = dir.path().join("leaf.toml");
    symlink(&target, &leaf_link).expect("leaf symlink");
    assert!(
        LocalOnlyConfig::local_only()
            .write_atomic(&leaf_link)
            .is_err()
    );
    assert_eq!(
        std::fs::read_to_string(&target).expect("read target"),
        "original"
    );

    // 3. Dangling symlink
    let dangling = dir.path().join("dangling.toml");
    symlink(dir.path().join("missing.toml"), &dangling).expect("dangling symlink");
    assert!(
        LocalOnlyConfig::local_only()
            .write_atomic(&dangling)
            .is_err()
    );

    // 4. Symlinked parent dir
    let linked_dir = dir.path().join("linked-dir");
    symlink(&real_dir, &linked_dir).expect("linked dir");
    assert!(
        LocalOnlyConfig::local_only()
            .write_atomic(&linked_dir.join("config.toml"))
            .is_err()
    );
}

#[test]
fn validator_rejects_toml_string_and_integer_bool_coercions_and_daemon_defaults() {
    let base = "auto_sync = false\nupdate_check = false\nsecrets_filter = true\n";
    let coercions = ["\"true\"", "\"1\"", "\"yes\"", "1"];

    let mut cases: Vec<(String, String)> = Vec::new();
    for raw in coercions {
        cases.push((
            format!("output.enabled = {raw}"),
            format!("{base}[output]\nenabled = {raw}\n"),
        ));
        cases.push((
            format!("output.sync = {raw}"),
            format!("{base}[output]\nsync = {raw}\n"),
        ));
        cases.push((
            format!("threads.enabled = {raw}"),
            format!("{base}[threads]\nenabled = {raw}\n"),
        ));
        cases.push((
            format!("pty_proxy.enabled = {raw}"),
            format!("{base}[pty_proxy]\nenabled = {raw}\n"),
        ));
        cases.push((
            format!("pty_proxy.enable = {raw}"),
            format!("{base}[pty_proxy]\nenable = {raw}\n"),
        ));
        cases.push((
            format!("sync.records = {raw}"),
            format!("{base}[sync]\nrecords = {raw}\n"),
        ));
        cases.push((
            format!("daemon.enabled = {raw}"),
            format!("{base}[daemon]\nenabled = {raw}\nsync_frequency = 0\n"),
        ));
        cases.push((
            format!("daemon.enable = {raw}"),
            format!("{base}[daemon]\nenable = {raw}\nsync_frequency = 0\n"),
        ));
        cases.push((
            format!("daemon.autostart = {raw}"),
            format!("{base}[daemon]\nautostart = {raw}\nsync_frequency = 0\n"),
        ));
    }

    // [sync] table must be rejected even with boolean true or empty table.
    cases.push(("sync empty table".to_owned(), format!("{base}[sync]\n")));
    cases.push((
        "sync.records = true".to_owned(),
        format!("{base}[sync]\nrecords = true\n"),
    ));

    // [daemon] without explicit sync_frequency = 0 must be rejected (prevents 300s default).
    cases.push((
        "daemon empty table without sync_frequency = 0".to_owned(),
        format!("{base}[daemon]\n"),
    ));
    cases.push((
        "daemon.enabled = false without sync_frequency = 0".to_owned(),
        format!("{base}[daemon]\nenabled = false\n"),
    ));
    cases.push((
        "daemon.sync_frequency = \"0\" string instead of integer 0".to_owned(),
        format!("{base}[daemon]\nsync_frequency = \"0\"\n"),
    ));

    for (label, toml) in cases {
        let res = validate_local_only_toml(&toml);
        assert!(
            matches!(res, Err(AtuinError::PrivacyViolation { .. })),
            "case '{label}' must fail with PrivacyViolation, got: {res:?}"
        );
    }
}

#[test]
fn validator_rejects_quoted_dotted_keys_and_headers() {
    let base = "auto_sync = false\nupdate_check = false\nsecrets_filter = true\n";
    let cases = [
        (
            "quoted output.enabled",
            format!("{base}\"output.enabled\" = true\n"),
        ),
        (
            "quoted output.sync",
            format!("{base}\"output.sync\" = true\n"),
        ),
        (
            "quoted threads.enabled",
            format!("{base}\"threads.enabled\" = true\n"),
        ),
        (
            "quoted threads.capture",
            format!("{base}\"threads.capture\" = true\n"),
        ),
        (
            "quoted ai.capture_sessions",
            format!("{base}\"ai.capture_sessions\" = true\n"),
        ),
        (
            "quoted __debug__.hub_address",
            format!("{base}\"__debug__.hub_address\" = \"http://127.0.0.1:50052\"\n"),
        ),
        (
            "quoted pty_proxy.enabled",
            format!("{base}\"pty_proxy.enabled\" = true\n"),
        ),
        (
            "quoted pty_proxy.enable",
            format!("{base}\"pty_proxy.enable\" = true\n"),
        ),
        (
            "quoted daemon.enabled",
            format!("{base}\"daemon.enabled\" = true\n"),
        ),
        (
            "quoted daemon.enable",
            format!("{base}\"daemon.enable\" = true\n"),
        ),
        (
            "quoted daemon.autostart",
            format!("{base}\"daemon.autostart\" = true\n"),
        ),
        (
            "quoted daemon.socket_path",
            format!("{base}\"daemon.socket_path\" = \"/tmp/atuin.sock\"\n"),
        ),
        (
            "quoted sync.records",
            format!("{base}\"sync.records\" = true\n"),
        ),
        (
            "quoted dotted table header [\"ai.sessions\"]",
            format!("{base}[\"ai.sessions\"]\nenabled = true\n"),
        ),
    ];

    for (label, toml) in cases {
        let res = validate_local_only_toml(&toml);
        assert!(
            matches!(res, Err(AtuinError::PrivacyViolation { .. })),
            "case '{label}' must fail with PrivacyViolation, got: {res:?}"
        );
    }
}

#[test]
fn validator_allows_dotted_leaf_keystroke_bindings_in_keymap_modes() {
    let toml = "\
auto_sync = false
update_check = false
secrets_filter = true

[output]
enabled = false
sync = false

[threads]
enabled = false

[pty_proxy]
enabled = false

[daemon]
sync_frequency = 0

[keymap.emacs]
\"alt-.\" = \"exit\"
";

    let validated = validate_local_only_toml(toml)
        .expect("[keymap.emacs] leaf keystroke binding with '.' must remain valid");
    assert!(!validated.auto_sync());
    assert!(!validated.update_check());
    assert!(validated.secrets_filter());
}
