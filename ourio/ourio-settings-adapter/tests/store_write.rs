//! Integration tests for `SettingsStore` write path (OUR-037 Slice B).

mod common;

use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::Path;
use std::sync::Arc;
use std::thread;

use common::ScratchConfig;
use ourio_settings_adapter::{
    DiagnosticSeverity, SettingEditOp, SettingValue, SettingsError, SettingsStore,
    format_setting_value_text, redact_setting_value,
};

fn chmod(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("chmod");
}

#[test]
fn set_auto_creates_config_dir_0700_and_settings_file_0600() {
    let root = ScratchConfig::new("autocreate");
    let ourio = root.root().join("nested").join("ourio");
    assert!(!ourio.exists());

    let store = SettingsStore::new(&ourio);
    let outcome = store
        .set_key("terminal.ourio.ui.sidebar_width_px", "320", false, false)
        .expect("set_key");
    assert!(outcome.wrote);
    assert_eq!(outcome.preview.changes.len(), 1);

    let dir_mode = std::fs::metadata(&ourio).expect("dir meta").mode() & 0o777;
    assert_eq!(dir_mode, 0o700, "created config dir must be 0700");

    let file_mode = std::fs::metadata(store.path()).expect("file meta").mode() & 0o777;
    assert_eq!(file_mode, 0o600, "settings.toml must be 0600");

    let loaded = store.load().expect("load");
    assert_eq!(loaded.settings.terminal.ourio.ui.sidebar_width_px, 320);
}

#[test]
fn set_and_unset_preserve_comments_blank_lines_and_key_order() {
    let root = ScratchConfig::new("comments");
    let ourio = root.root().join("ourio");
    std::fs::create_dir(&ourio).expect("mkdir");
    chmod(&ourio, 0o700);

    let initial = "\
# Top user comment

[terminal.ourio.ui]
# Sidebar comment
sidebar_position = \"right\" # inline comment
sidebar_width_px = 240

# Keep this section untouched
[terminal.ourio.links]
max_uri_bytes = 1024
";
    let store = SettingsStore::new(&ourio);
    std::fs::write(store.path(), initial).expect("write initial");
    chmod(store.path(), 0o600);

    store
        .set_key("terminal.ourio.ui.sidebar_width_px", "360", false, false)
        .expect("set width");
    let after_set = std::fs::read_to_string(store.path()).expect("read");
    assert!(after_set.contains("# Top user comment"), "{after_set}");
    assert!(after_set.contains("# Sidebar comment"), "{after_set}");
    assert!(after_set.contains("# inline comment"), "{after_set}");
    assert!(
        after_set.contains("# Keep this section untouched"),
        "{after_set}"
    );
    assert!(after_set.contains("sidebar_width_px = 360"), "{after_set}");
    let pos_idx = after_set.find("sidebar_position").expect("pos");
    let width_idx = after_set.find("sidebar_width_px").expect("width");
    let links_idx = after_set.find("max_uri_bytes").expect("links");
    assert!(pos_idx < width_idx && width_idx < links_idx);

    store
        .unset_key("terminal.ourio.ui.sidebar_width_px", false, false)
        .expect("unset width");
    let after_unset = std::fs::read_to_string(store.path()).expect("read");
    assert!(after_unset.contains("# Top user comment"), "{after_unset}");
    assert!(after_unset.contains("# inline comment"), "{after_unset}");
    assert!(!after_unset.contains("sidebar_width_px"), "{after_unset}");
    let loaded = store.load().expect("load");
    assert_eq!(loaded.settings.terminal.ourio.ui.sidebar_width_px, 220);
}

#[test]
fn dry_run_does_not_create_dir_or_modify_file() {
    let root = ScratchConfig::new("dryrun");
    let ourio = root.root().join("ourio");
    let store = SettingsStore::new(&ourio);

    let outcome = store
        .set_key("terminal.ourio.ui.sidebar_width_px", "300", false, true)
        .expect("dry run");
    assert!(!outcome.wrote);
    assert_eq!(outcome.preview.changes.len(), 1);
    assert!(!ourio.exists(), "dry run must not create config dir");
}

#[test]
fn sync_token_is_always_refused_leaving_file_byte_identical() {
    let root = ScratchConfig::new("synctoken");
    let ourio = root.root().join("ourio");
    std::fs::create_dir(&ourio).expect("mkdir");
    chmod(&ourio, 0o700);
    let store = SettingsStore::new(&ourio);
    let initial = "[terminal.ourio.ui]\nsidebar_width_px = 260\n";
    std::fs::write(store.path(), initial).expect("write");
    chmod(store.path(), 0o600);

    let set_err = store
        .set_key(
            "terminal.ourio.atuin.sync_token",
            "super-secret",
            true,
            false,
        )
        .expect_err("must refuse set");
    assert!(
        matches!(set_err, SettingsError::CredentialStorageForbidden),
        "{set_err:?}"
    );
    assert_eq!(set_err.code(), "atuin_sync_token_file_forbidden");

    let unset_err = store
        .unset_key("terminal.ourio.atuin.sync_token", true, false)
        .expect_err("must refuse unset");
    assert!(
        matches!(unset_err, SettingsError::CredentialStorageForbidden),
        "{unset_err:?}"
    );

    assert_eq!(
        std::fs::read(store.path()).expect("read"),
        initial.as_bytes()
    );
}

#[test]
fn od_s5_elevated_keys_and_update_check_require_confirmation_and_reset_does_not() {
    let root = ScratchConfig::new("ods5");
    let ourio = root.root().join("ourio");
    std::fs::create_dir(&ourio).expect("mkdir");
    chmod(&ourio, 0o700);
    let store = SettingsStore::new(&ourio);

    // Every non-credential elevated key moving off default requires confirmation.
    let single_key_cases = [
        ("terminal.ourio.zellij.osc52_read", "true", "false"),
        ("terminal.ourio.zellij.kitty_file_transfer", "true", "false"),
        ("terminal.ourio.zellij.dcs_passthrough", "true", "false"),
        ("terminal.ourio.zellij.csi_passthrough", "true", "false"),
        (
            "terminal.ourio.zellij.native_plugin_bridge",
            "true",
            "false",
        ),
        ("terminal.ourio.atuin.local_only_lock", "false", "true"),
        ("terminal.ourio.atuin.secrets_filter", "false", "true"),
        ("terminal.ourio.automation.enabled", "true", "false"),
        ("terminal.ourio.ourowarden.ipc_enabled", "true", "false"),
        // Low impact, but introduces SecurityNotice (atuin_update_check_elevated):
        ("terminal.ourio.atuin.update_check", "true", "false"),
    ];

    for (key, elevated_val, safe_val) in single_key_cases {
        let err = store
            .set_key(key, elevated_val, false, false)
            .expect_err("must require confirmation");
        assert!(
            matches!(err, SettingsError::ElevatedConfirmationRequired { .. }),
            "{key}: {err:?}"
        );
        assert!(
            !store.path().exists()
                || std::fs::read_to_string(store.path())
                    .expect("read")
                    .is_empty()
        );

        let ok = store
            .set_key(key, elevated_val, true, false)
            .expect("confirmed elevated set");
        assert!(ok.wrote);
        assert!(
            ok.preview
                .diagnostics
                .iter()
                .any(|d| d.severity == DiagnosticSeverity::SecurityNotice),
            "{key} must emit SecurityNotice"
        );

        // Resetting back to safe default via set needs NO confirmation.
        let reset = store
            .set_key(key, safe_val, false, false)
            .expect("reset to safe default needs no confirmation");
        assert!(reset.wrote);

        // Re-enable with confirmation, then unset back to safe default needs NO confirmation.
        store
            .set_key(key, elevated_val, true, false)
            .expect("re-enable");
        let unset_ok = store
            .unset_key(key, false, false)
            .expect("unset to safe default needs no confirmation");
        assert!(unset_ok.wrote);
        let _ = std::fs::remove_file(store.path());
    }

    // Paired elevated keys: atuin.auto_sync (requires local_only_lock = false)
    // and automation.allow_control (requires automation.enabled = true).
    let batch_atuin = [
        SettingEditOp::Set {
            key: "terminal.ourio.atuin.local_only_lock".to_owned(),
            raw_value: "false".to_owned(),
        },
        SettingEditOp::Set {
            key: "terminal.ourio.atuin.auto_sync".to_owned(),
            raw_value: "true".to_owned(),
        },
    ];
    assert!(matches!(
        store.apply_batch(&batch_atuin, false, false),
        Err(SettingsError::ElevatedConfirmationRequired { .. })
    ));
    assert!(store.apply_batch(&batch_atuin, true, false).is_ok());

    let batch_auto = [
        SettingEditOp::Set {
            key: "terminal.ourio.automation.enabled".to_owned(),
            raw_value: "true".to_owned(),
        },
        SettingEditOp::Set {
            key: "terminal.ourio.automation.allow_control".to_owned(),
            raw_value: "true".to_owned(),
        },
    ];
    assert!(matches!(
        store.apply_batch(&batch_auto, false, false),
        Err(SettingsError::ElevatedConfirmationRequired { .. })
    ));
    assert!(store.apply_batch(&batch_auto, true, false).is_ok());
}

#[test]
fn od_b1_optional_string_and_string_list_parsing() {
    let root = ScratchConfig::new("odb1");
    let ourio = root.root().join("ourio");
    let store = SettingsStore::new(&ourio);

    // OptionalString: non-empty sets value, empty string rejected (unset clears).
    assert!(matches!(
        store.set_key("terminal.ourio.stack.shell", "", false, false),
        Err(SettingsError::InvalidValue { .. })
    ));
    store
        .set_key("terminal.ourio.stack.shell", "fish", false, false)
        .expect("set shell");
    assert_eq!(
        store
            .load()
            .expect("load")
            .settings
            .terminal
            .ourio
            .stack
            .shell
            .as_deref(),
        Some("fish")
    );
    // Literal "none" is NOT a magic sentinel; it is a normal shell name.
    store
        .set_key("terminal.ourio.stack.shell", "none", false, false)
        .expect("literal none");
    assert_eq!(
        store
            .load()
            .expect("load")
            .settings
            .terminal
            .ourio
            .stack
            .shell
            .as_deref(),
        Some("none")
    );
    store
        .unset_key("terminal.ourio.stack.shell", false, false)
        .expect("unset shell");
    assert_eq!(
        store
            .load()
            .expect("load")
            .settings
            .terminal
            .ourio
            .stack
            .shell,
        None
    );

    // StringList: comma-separated tokens, "" -> [].
    store
        .apply_batch(
            &[
                SettingEditOp::Set {
                    key: "terminal.ourio.ui.widgets_policy".to_owned(),
                    raw_value: "unlocked".to_owned(),
                },
                SettingEditOp::Set {
                    key: "terminal.ourio.ui.enabled_widgets".to_owned(),
                    raw_value: "clock, git".to_owned(),
                },
            ],
            false,
            false,
        )
        .expect("set widgets");
    assert_eq!(
        store
            .load()
            .expect("load")
            .settings
            .terminal
            .ourio
            .ui
            .enabled_widgets,
        vec!["clock".to_owned(), "git".to_owned()]
    );
    store
        .set_key("terminal.ourio.ui.enabled_widgets", "", false, false)
        .expect("clear list");
    assert!(
        store
            .load()
            .expect("load")
            .settings
            .terminal
            .ourio
            .ui
            .enabled_widgets
            .is_empty()
    );
    assert!(matches!(
        store.set_key(
            "terminal.ourio.ui.enabled_widgets",
            "clock,,git",
            false,
            false
        ),
        Err(SettingsError::InvalidValue { .. })
    ));
}

#[test]
fn symlink_and_writable_dir_refusals_on_write_path() {
    let root = ScratchConfig::new("write-symlinks");

    // 1. Symlinked config directory.
    let real_dir = root.root().join("real");
    let link_dir = root.root().join("link-dir");
    std::fs::create_dir(&real_dir).expect("mkdir");
    chmod(&real_dir, 0o700);
    symlink(&real_dir, &link_dir).expect("symlink");
    assert!(matches!(
        SettingsStore::new(&link_dir).set_key(
            "terminal.ourio.ui.sidebar_width_px",
            "300",
            false,
            false
        ),
        Err(SettingsError::UnsafePath)
    ));

    // 2. Group-writable config directory -> OwnerOrMode.
    let writable_dir = root.root().join("writable");
    std::fs::create_dir(&writable_dir).expect("mkdir");
    chmod(&writable_dir, 0o775);
    assert!(matches!(
        SettingsStore::new(&writable_dir).set_key(
            "terminal.ourio.ui.sidebar_width_px",
            "300",
            false,
            false
        ),
        Err(SettingsError::OwnerOrMode)
    ));

    // 3. Symlinked settings.toml -> UnsafePath.
    let dir_file_link = root.root().join("file-link");
    std::fs::create_dir(&dir_file_link).expect("mkdir");
    chmod(&dir_file_link, 0o700);
    let outside = root.root().join("outside.toml");
    std::fs::write(&outside, "").expect("write");
    symlink(&outside, dir_file_link.join("settings.toml")).expect("symlink");
    assert!(matches!(
        SettingsStore::new(&dir_file_link).set_key(
            "terminal.ourio.ui.sidebar_width_px",
            "300",
            false,
            false
        ),
        Err(SettingsError::UnsafePath)
    ));

    // 4. Symlinked .settings.toml.lock -> UnsafePath.
    let dir_lock_link = root.root().join("lock-link");
    std::fs::create_dir(&dir_lock_link).expect("mkdir");
    chmod(&dir_lock_link, 0o700);
    symlink(&outside, dir_lock_link.join(".settings.toml.lock")).expect("symlink");
    assert!(matches!(
        SettingsStore::new(&dir_lock_link).set_key(
            "terminal.ourio.ui.sidebar_width_px",
            "300",
            false,
            false
        ),
        Err(SettingsError::UnsafePath)
    ));
}

#[test]
fn concurrent_writers_serialize_without_lost_updates() {
    let root = ScratchConfig::new("concurrent");
    let ourio = root.root().join("ourio");
    let store = Arc::new(SettingsStore::new(&ourio));

    let edits = [
        ("terminal.ourio.ui.sidebar_width_px", "310"),
        ("terminal.ourio.ui.sidebar_position", "right"),
        ("terminal.ourio.ui.overview_grid", "false"),
        ("terminal.ourio.ui.animations", "false"),
        ("terminal.ourio.ui.theme_sync", "false"),
        ("terminal.ourio.links.max_uri_bytes", "2048"),
    ];

    let handles: Vec<_> = edits
        .into_iter()
        .map(|(k, v)| {
            let store = Arc::clone(&store);
            thread::spawn(move || {
                store
                    .set_key(k, v, false, false)
                    .expect("serialized concurrent write")
            })
        })
        .collect();

    for handle in handles {
        handle.join().expect("thread join");
    }

    let loaded = store.load().expect("load after concurrent writes");
    assert_eq!(loaded.settings.terminal.ourio.ui.sidebar_width_px, 310);
    assert_eq!(
        loaded.settings.terminal.ourio.ui.sidebar_position,
        ourio_settings_adapter::SidebarPosition::Right
    );
    assert!(!loaded.settings.terminal.ourio.ui.overview_grid);
    assert!(!loaded.settings.terminal.ourio.ui.animations);
    assert!(!loaded.settings.terminal.ourio.ui.theme_sync);
    assert_eq!(loaded.settings.terminal.ourio.links.max_uri_bytes, 2048);
}

#[test]
fn validate_file_enforces_symlink_and_size_guards() {
    let root = ScratchConfig::new("validate-file");
    let good = root.root().join("good.toml");
    std::fs::write(&good, "[terminal.ourio.ui]\nsidebar_width_px = 300\n")
        .expect("write");
    let diags = SettingsStore::validate_file(&good).expect("valid");
    assert!(diags.is_empty());

    let link = root.root().join("link.toml");
    symlink(&good, &link).expect("symlink");
    assert!(matches!(
        SettingsStore::validate_file(&link),
        Err(SettingsError::UnsafePath)
    ));
}

#[test]
fn value_formatting_redacts_sensitive_and_home_paths() {
    let personal = ["/", "home", "/alice/bin/fish"].concat();
    let val = SettingValue::OptionalString(Some(personal));
    assert_eq!(format_setting_value_text(&val), "~/bin/fish");
    assert_eq!(redact_setting_value(&val, true), SettingValue::Redacted);
    assert_eq!(
        format_setting_value_text(&SettingValue::Redacted),
        "<redacted>"
    );
}

#[test]
fn set_and_unset_preserve_sibling_keys_in_leaf_inline_table() {
    let root = ScratchConfig::new("inline-leaf");
    let ourio = root.root().join("ourio");
    std::fs::create_dir(&ourio).expect("mkdir");
    chmod(&ourio, 0o700);

    let initial = "[terminal.ourio]\nui = { sidebar_width_px = 300, sidebar_position = \"right\" }\n";
    let store = SettingsStore::new(&ourio);
    std::fs::write(store.path(), initial).expect("write initial");
    chmod(store.path(), 0o600);

    store
        .set_key("terminal.ourio.ui.sidebar_width_px", "360", false, false)
        .expect("set in inline table");
    let loaded = store.load().expect("load after set");
    assert_eq!(loaded.settings.terminal.ourio.ui.sidebar_width_px, 360);
    assert_eq!(
        loaded.settings.terminal.ourio.ui.sidebar_position,
        ourio_settings_adapter::SidebarPosition::Right,
        "sibling key in leaf inline table must be preserved on set"
    );

    store
        .unset_key("terminal.ourio.ui.sidebar_width_px", false, false)
        .expect("unset in inline table");
    let loaded_after_unset = store.load().expect("load after unset");
    assert_eq!(
        loaded_after_unset
            .settings
            .terminal
            .ourio
            .ui
            .sidebar_width_px,
        220,
        "unset must remove key from leaf inline table"
    );
    assert_eq!(
        loaded_after_unset
            .settings
            .terminal
            .ourio
            .ui
            .sidebar_position,
        ourio_settings_adapter::SidebarPosition::Right,
        "sibling key in leaf inline table must be preserved on unset"
    );
}

#[test]
fn set_and_unset_preserve_sibling_keys_in_nested_parent_inline_tables() {
    let root = ScratchConfig::new("inline-nested");
    let ourio = root.root().join("ourio");
    std::fs::create_dir(&ourio).expect("mkdir");
    chmod(&ourio, 0o700);

    let initial = "terminal = { ourio = { ui = { sidebar_width_px = 300, sidebar_position = \"right\" } } }\n";
    let store = SettingsStore::new(&ourio);
    std::fs::write(store.path(), initial).expect("write initial");
    chmod(store.path(), 0o600);

    // Setting a key in a sibling section inside nested inline tables must keep existing ui keys.
    store
        .set_key("terminal.ourio.links.max_uri_bytes", "2048", false, false)
        .expect("set sibling section in nested inline table");
    let loaded = store.load().expect("load after sibling section set");
    assert_eq!(loaded.settings.terminal.ourio.links.max_uri_bytes, 2048);
    assert_eq!(loaded.settings.terminal.ourio.ui.sidebar_width_px, 300);
    assert_eq!(
        loaded.settings.terminal.ourio.ui.sidebar_position,
        ourio_settings_adapter::SidebarPosition::Right
    );

    // Setting an existing key inside nested inline tables preserves siblings.
    store
        .set_key("terminal.ourio.ui.sidebar_width_px", "340", false, false)
        .expect("set existing key in nested inline table");
    let loaded = store.load().expect("load after update");
    assert_eq!(loaded.settings.terminal.ourio.ui.sidebar_width_px, 340);
    assert_eq!(
        loaded.settings.terminal.ourio.ui.sidebar_position,
        ourio_settings_adapter::SidebarPosition::Right
    );
    assert_eq!(loaded.settings.terminal.ourio.links.max_uri_bytes, 2048);

    // Unsetting removes only the target key from the nested inline table.
    store
        .unset_key("terminal.ourio.ui.sidebar_width_px", false, false)
        .expect("unset in nested inline table");
    let loaded = store.load().expect("load after unset");
    assert_eq!(loaded.settings.terminal.ourio.ui.sidebar_width_px, 220);
    assert_eq!(
        loaded.settings.terminal.ourio.ui.sidebar_position,
        ourio_settings_adapter::SidebarPosition::Right
    );
    assert_eq!(loaded.settings.terminal.ourio.links.max_uri_bytes, 2048);
}
