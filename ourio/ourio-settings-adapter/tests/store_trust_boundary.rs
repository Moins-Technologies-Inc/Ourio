//! OUR-037 Slice A: adversarial tests of the settings file trust boundary
//! (E601 symlinks and non-regular files, the size cap, invalid UTF-8, and the
//! E615 rejection of a file that contains `atuin.sync_token`).

mod common;

use std::os::unix::fs::symlink;
use std::os::unix::net::UnixListener;
use std::process::Command;

use common::{FAKE_TOKEN, ScratchConfig, assert_no_token};
use ourio_settings_adapter::{
    MAX_SETTINGS_FILE_BYTES, OurioSettings, SettingsError, SettingsStore,
    sanitize_parse_error,
};

const VALID: &[u8] = b"[terminal.ourio.ui]\nsidebar_width_px = 300\n";

fn assert_unsafe(result: Result<impl std::fmt::Debug, SettingsError>, what: &str) {
    match result {
        Err(SettingsError::UnsafePath) => {}
        other => panic!("{what}: expected UnsafePath, got {other:?}"),
    }
}

#[test]
fn symlinked_settings_file_is_refused_even_when_the_target_is_valid() {
    let cfg = ScratchConfig::new("symfile");
    let dir = cfg.create_ourio_dir();
    let outside = cfg.root().join("outside.toml");
    std::fs::write(&outside, VALID).expect("write target");
    symlink(&outside, dir.join("settings.toml")).expect("symlink");

    let store = SettingsStore::new(&dir);
    assert_unsafe(store.load(), "load");
    assert_unsafe(store.load_layers(None), "load_layers");
    assert_unsafe(store.reload(&OurioSettings::default()), "reload");
    assert_eq!(
        SettingsError::UnsafePath.to_string(),
        "refusing symlinked or non-regular Ourio settings path"
    );
    assert_eq!(SettingsError::UnsafePath.code(), "settings_path_unsafe");
}

#[test]
fn dangling_symlink_is_refused_rather_than_treated_as_missing() {
    let cfg = ScratchConfig::new("dangling");
    let dir = cfg.create_ourio_dir();
    symlink(cfg.root().join("nowhere.toml"), dir.join("settings.toml")).expect("symlink");
    assert_unsafe(SettingsStore::new(&dir).load(), "dangling symlink");
}

#[test]
fn symlinked_config_directory_is_refused() {
    let cfg = ScratchConfig::new("symdir");
    let real = cfg.root().join("real-ourio");
    std::fs::create_dir(&real).expect("real dir");
    std::fs::write(real.join("settings.toml"), VALID).expect("write");
    symlink(&real, cfg.ourio_dir()).expect("symlink dir");

    let store = SettingsStore::new(cfg.ourio_dir());
    assert_unsafe(store.load(), "symlinked ourio dir");
    assert_unsafe(
        store.stack_fallback_layer(),
        "stack fallback under symlinked dir",
    );
}

#[test]
fn regular_file_in_place_of_the_config_directory_is_refused() {
    let cfg = ScratchConfig::new("filedir");
    std::fs::write(cfg.ourio_dir(), b"not a directory").expect("write");
    assert_unsafe(SettingsStore::new(cfg.ourio_dir()).load(), "file as dir");
}

#[test]
fn symlinked_stack_toml_is_refused_even_when_settings_toml_sets_the_mode() {
    let cfg = ScratchConfig::new("symstack");
    let dir = cfg.create_ourio_dir();
    let outside = cfg.root().join("outside-stack.toml");
    std::fs::write(&outside, b"[stack]\nmode = \"default\"\n").expect("write target");
    symlink(&outside, dir.join("stack.toml")).expect("symlink");
    let store = SettingsStore::new(&dir);
    assert_unsafe(store.load(), "symlinked stack.toml, no settings.toml");

    cfg.write(
        "settings.toml",
        b"[terminal.ourio.stack]\nmode = \"default\"\n",
    );
    assert_unsafe(store.load(), "symlinked stack.toml with explicit mode");
    assert_unsafe(store.stack_fallback_layer(), "stack_fallback_layer");
}

#[test]
fn directory_in_place_of_the_settings_file_is_refused() {
    let cfg = ScratchConfig::new("dirfile");
    let dir = cfg.create_ourio_dir();
    std::fs::create_dir(dir.join("settings.toml")).expect("mkdir");
    assert_unsafe(
        SettingsStore::new(&dir).load(),
        "directory as settings.toml",
    );

    let cfg = ScratchConfig::new("dirstack");
    let dir = cfg.create_ourio_dir();
    std::fs::create_dir(dir.join("stack.toml")).expect("mkdir");
    assert_unsafe(SettingsStore::new(&dir).load(), "directory as stack.toml");
}

#[test]
fn fifo_in_place_of_the_settings_file_is_refused_without_blocking() {
    let cfg = ScratchConfig::new("fifo");
    let dir = cfg.create_ourio_dir();
    let fifo = dir.join("settings.toml");
    // No writer ever opens the FIFO: a blocking open would hang this test.
    let status = Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .expect("mkfifo (coreutils) must be available on the build host");
    assert!(status.success(), "mkfifo failed");
    assert_unsafe(SettingsStore::new(&dir).load(), "FIFO as settings.toml");
}

#[test]
fn unix_socket_in_place_of_the_settings_file_is_refused() {
    let cfg = ScratchConfig::new("sock");
    let dir = cfg.create_ourio_dir();
    let _listener = UnixListener::bind(dir.join("settings.toml")).expect("bind socket");
    assert_unsafe(SettingsStore::new(&dir).load(), "socket as settings.toml");
}

#[test]
fn file_swapped_for_a_symlink_after_a_good_load_is_refused_on_reload() {
    let cfg = ScratchConfig::new("swap");
    let path = cfg.write("settings.toml", VALID);
    let store = SettingsStore::new(cfg.ourio_dir());
    let first = store.load().expect("regular file loads");
    assert_eq!(first.settings.terminal.ourio.ui.sidebar_width_px, 300);

    let outside = cfg.root().join("attacker.toml");
    std::fs::write(&outside, b"[terminal.ourio.zellij]\nosc52_read = true\n")
        .expect("write attacker file");
    std::fs::remove_file(&path).expect("remove");
    symlink(&outside, &path).expect("swap in symlink");
    assert_unsafe(store.reload(&first.settings), "swapped symlink");
}

#[test]
fn oversized_file_is_rejected_at_the_limit_plus_one() {
    let cfg = ScratchConfig::new("big");
    let store = SettingsStore::new(cfg.ourio_dir());
    assert_eq!(MAX_SETTINGS_FILE_BYTES, 256 * 1024);

    let limit = usize::try_from(MAX_SETTINGS_FILE_BYTES).expect("fits");
    let mut body = VALID.to_vec();
    body.resize(limit, b'\n');
    cfg.write("settings.toml", &body);
    let loaded = store.load().expect("exactly the limit is accepted");
    assert_eq!(loaded.settings.terminal.ourio.ui.sidebar_width_px, 300);

    body.push(b'\n');
    cfg.write("settings.toml", &body);
    let err = store.load().expect_err("limit + 1 is rejected");
    assert!(matches!(err, SettingsError::TooLarge), "{err:?}");
    assert_eq!(err.code(), "settings_file_too_large");
    assert_eq!(err.to_string(), "Ourio settings file exceeds size limit");
}

#[test]
fn invalid_utf8_is_rejected_without_echoing_bytes() {
    let cfg = ScratchConfig::new("utf8");
    cfg.write(
        "settings.toml",
        b"[terminal.ourio.stack]\nshell = \"\xff\xfeCANARY\"\n",
    );
    let err = SettingsStore::new(cfg.ourio_dir())
        .load()
        .expect_err("invalid UTF-8");
    assert!(matches!(err, SettingsError::InvalidUtf8), "{err:?}");
    assert_eq!(err.code(), "settings_invalid_utf8");
    assert_no_token(&err);
}

fn assert_token_file_forbidden(body: &str) {
    let cfg = ScratchConfig::new("token");
    cfg.write("settings.toml", body.as_bytes());
    let store = SettingsStore::new(cfg.ourio_dir());
    for err in [
        store.load().expect_err("load must reject the whole file"),
        store
            .reload(&OurioSettings::default())
            .expect_err("reload must reject the whole file"),
        store
            .load_layers(None)
            .expect_err("layers must reject the whole file"),
    ] {
        assert_eq!(
            err.code(),
            "atuin_sync_token_file_forbidden",
            "body: {body:?}"
        );
        match &err {
            SettingsError::Validation(diags) => {
                assert_eq!(diags.len(), 1);
                assert_eq!(diags[0].key, "terminal.ourio.atuin.sync_token");
            }
            other => panic!("expected Validation, got {other:?}"),
        }
        assert_no_token(&err);
        let sanitized = sanitize_parse_error(&err);
        assert!(sanitized.contains("atuin_sync_token_file_forbidden"));
        assert!(!sanitized.contains("CANARY"));
    }
}

#[test]
fn sync_token_in_a_table_rejects_the_whole_file() {
    assert_token_file_forbidden(&format!(
        "[terminal.ourio.ui]\nsidebar_width_px = 300\n\n[terminal.ourio.atuin]\nsync_token = \"{FAKE_TOKEN}\"\n"
    ));
}

#[test]
fn sync_token_as_a_dotted_key_rejects_the_whole_file() {
    assert_token_file_forbidden(&format!(
        "terminal.ourio.atuin.sync_token = \"{FAKE_TOKEN}\"\n"
    ));
    assert_token_file_forbidden(&format!(
        "[terminal]\nourio.atuin.sync_token = '{FAKE_TOKEN}'\n"
    ));
    assert_token_file_forbidden(&format!(
        "[terminal.ourio]\n\"atuin\".\"sync_token\" = \"\"\"{FAKE_TOKEN}\"\"\"\n"
    ));
}

#[test]
fn sync_token_in_an_inline_table_rejects_the_whole_file() {
    assert_token_file_forbidden(&format!(
        "[terminal.ourio]\natuin = {{ sync_token = \"{FAKE_TOKEN}\", enabled = true }}\n"
    ));
    assert_token_file_forbidden(&format!(
        "terminal = {{ ourio = {{ atuin = {{ sync_token = \"{FAKE_TOKEN}\" }} }} }}\n"
    ));
}

#[test]
fn sync_token_of_any_type_or_the_clear_form_still_rejects_the_file() {
    assert_token_file_forbidden("[terminal.ourio.atuin]\nsync_token = 12345\n");
    assert_token_file_forbidden(
        "[terminal.ourio.atuin]\nsync_token = { clear = true }\n",
    );
    assert_token_file_forbidden(&format!(
        "[terminal.ourio.atuin]\nsync_token = [\"{FAKE_TOKEN}\"]\n"
    ));
    // The token rule wins over an unrelated schema error in the same file.
    assert_token_file_forbidden(&format!(
        "[terminal.ourio.atuin]\nsync_token = \"{FAKE_TOKEN}\"\nno_such_key = 1\n"
    ));
}

#[test]
fn syntax_error_next_to_a_token_never_echoes_the_source_line() {
    let cfg = ScratchConfig::new("tokensyntax");
    cfg.write(
        "settings.toml",
        format!(
            "[terminal.ourio.atuin]\nsync_token = \"{FAKE_TOKEN}\" trailing garbage\n"
        )
        .as_bytes(),
    );
    let err = SettingsStore::new(cfg.ourio_dir())
        .load()
        .expect_err("syntax error");
    assert!(
        matches!(err, SettingsError::FileParse { line: 2, .. }),
        "{err:?}"
    );
    assert_no_token(&err);
    assert!(!sanitize_parse_error(&err).contains("CANARY"));
}

#[test]
fn type_error_on_another_key_never_echoes_the_offending_value() {
    let cfg = ScratchConfig::new("typeerr");
    cfg.write(
        "settings.toml",
        format!("[terminal.ourio.ui]\nsidebar_width_px = \"{FAKE_TOKEN}\"\n").as_bytes(),
    );
    let err = SettingsStore::new(cfg.ourio_dir())
        .load()
        .expect_err("type error");
    assert!(matches!(err, SettingsError::FileParse { .. }), "{err:?}");
    assert_no_token(&err);
}

#[test]
fn sanitize_parse_error_strips_snippets_from_raw_toml_errors() {
    let raw = ourio_settings_adapter::parse_patch_toml(&format!(
        "[terminal.ourio.ui]\nsidebar_width_px = \"{FAKE_TOKEN}\"\n"
    ))
    .expect_err("type error");
    assert!(
        raw.to_string().contains("CANARY"),
        "the raw error does echo input"
    );
    let sanitized = sanitize_parse_error(&raw);
    assert!(!sanitized.contains("CANARY"));
    assert_eq!(sanitized, "failed to parse settings TOML");
}

#[test]
fn trailing_slash_or_dot_cannot_read_through_a_symlinked_config_directory() {
    let cfg = ScratchConfig::new("symdirslash");
    let real = cfg.root().join("real-ourio");
    std::fs::create_dir(&real).expect("real dir");
    std::fs::write(real.join("settings.toml"), VALID).expect("write");
    std::fs::write(real.join("stack.toml"), b"[stack]\nmode = \"plain\"\n")
        .expect("write");
    symlink(&real, cfg.ourio_dir()).expect("symlink dir");

    for suffix in ["/", "/.", "//", "/./", "/./."] {
        let dir =
            std::path::PathBuf::from(format!("{}{suffix}", cfg.ourio_dir().display()));
        let store = SettingsStore::new(&dir);
        assert_unsafe(store.load(), suffix);
        assert_unsafe(store.stack_fallback_layer(), suffix);
    }
}

#[test]
fn trailing_slash_on_a_real_config_directory_still_loads() {
    let cfg = ScratchConfig::new("realslash");
    cfg.write("settings.toml", VALID);
    for suffix in ["/", "/."] {
        let dir =
            std::path::PathBuf::from(format!("{}{suffix}", cfg.ourio_dir().display()));
        let loaded = SettingsStore::new(&dir).load().expect("real directory");
        assert_eq!(
            loaded.settings.terminal.ourio.ui.sidebar_width_px, 300,
            "{suffix}"
        );
    }
}

#[test]
fn a_config_directory_path_without_a_final_name_is_refused() {
    let cfg = ScratchConfig::new("noname");
    cfg.write("settings.toml", VALID);
    assert_unsafe(
        SettingsStore::new(cfg.ourio_dir().join("..")).load(),
        "dir/..",
    );
    assert_unsafe(SettingsStore::new("/").load(), "root");
    assert_unsafe(SettingsStore::new("..").load(), "..");
}
