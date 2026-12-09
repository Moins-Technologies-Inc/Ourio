//! OUR-037 Slice A: no log line emitted while loading a settings file carries
//! file content (E615: never the token; plan section 6: never a value or a
//! parse snippet). Events and spans are captured with an in-test subscriber.

mod common;

use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use common::{FAKE_TOKEN, ScratchConfig};
use ourio_settings_adapter::{OurioSettings, SettingsStore};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

/// `with_default` is per thread, but the callsite interest cache is global:
/// captures must not overlap.
static SERIAL: Mutex<()> = Mutex::new(());

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<String>>);

struct FieldText<'a>(&'a mut String);

impl Visit for FieldText<'_> {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        let _ = write!(self.0, " {}={value:?}", field.name());
    }
}

impl Capture {
    fn push(&self, metadata: &Metadata<'_>, record: impl FnOnce(&mut FieldText<'_>)) {
        let mut line = format!("[{} {}]", metadata.level(), metadata.name());
        record(&mut FieldText(&mut line));
        let mut text = self.0.lock().expect("capture lock");
        text.push_str(&line);
        text.push('\n');
    }
}

impl Subscriber for Capture {
    fn enabled(&self, _metadata: &Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, span: &Attributes<'_>) -> Id {
        self.push(span.metadata(), |visitor| span.record(visitor));
        Id::from_u64(1)
    }
    fn record(&self, _span: &Id, _values: &Record<'_>) {}
    fn record_follows_from(&self, _span: &Id, _follows: &Id) {}
    fn event(&self, event: &Event<'_>) {
        self.push(event.metadata(), |visitor| event.record(visitor));
    }
    fn enter(&self, _span: &Id) {}
    fn exit(&self, _span: &Id) {}
}

fn captured(run: impl FnOnce()) -> String {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let capture = Capture::default();
    tracing::subscriber::with_default(capture.clone(), run);
    capture.0.lock().expect("capture lock").clone()
}

fn load_and_reload(body: &[u8]) -> String {
    let cfg = ScratchConfig::new("logs");
    cfg.write("settings.toml", body);
    cfg.write("stack.toml", b"[stack]\nmode = \"default\"\n");
    let store = SettingsStore::new(cfg.ourio_dir());
    captured(|| {
        let _ = store.load();
        let _ = store.reload(&OurioSettings::default());
        let _ = store.load_layers(None);
        let _ = store.stack_fallback_layer();
    })
}

#[test]
fn the_capture_sees_the_store_events_at_every_level() {
    let logs = load_and_reload(b"[terminal.ourio.ui]\nsidebar_width_px = 300\n");
    assert!(logs.contains("ourio_settings_load_and_validate"), "{logs}");
    assert!(logs.contains("ourio_settings_resolved"), "{logs}");
    assert!(logs.contains("changed_count=1"), "{logs}");
}

#[test]
fn no_log_line_carries_the_token_or_any_file_content() {
    let token_table = format!(
        "[terminal.ourio.atuin]\nsync_token = \"{FAKE_TOKEN}\"\nsync_address = \"https://CANARY.invalid\"\n"
    );
    let token_dotted = format!("terminal.ourio.atuin.sync_token = \"{FAKE_TOKEN}\"\n");
    let token_inline =
        format!("[terminal.ourio]\natuin = {{ sync_token = \"{FAKE_TOKEN}\" }}\n");
    let token_syntax =
        format!("[terminal.ourio.atuin]\nsync_token = \"{FAKE_TOKEN}\" garbage\n");
    let value_type =
        format!("[terminal.ourio.ui]\nsidebar_width_px = \"{FAKE_TOKEN}\"\n");
    let unknown_key = format!("[terminal.ourio.ui]\n\"{FAKE_TOKEN}\" = 1\n");
    let shell_value = "[terminal.ourio.stack]\nshell = \"CANARY; rm -rf\"\n".to_owned();
    let valid_address =
        "[terminal.ourio.atuin]\nsync_address = \"https://CANARY.invalid\"\n".to_owned();
    let mut invalid_utf8 = b"[terminal.ourio.stack]\nshell = \"CANARY\xff\"\n".to_vec();
    invalid_utf8.push(b'\n');

    let token_array_terminal =
        format!("terminal = [ {{ atuin = {{ sync_token = \"{FAKE_TOKEN}\" }} }} ]\n");
    let token_array_ourio = format!(
        "[terminal]\nourio = [ {{}}, {{}}, {{}}, {{ sync_token = \"{FAKE_TOKEN}\" }} ]\n"
    );
    let token_nested_arrays = format!(
        "terminal = [ [ {{}}, {{}}, {{}}, {{ sync_token = \"{FAKE_TOKEN}\" }} ] ]\n"
    );
    let token_positional = format!(
        "[terminal.ourio]\natuin = [true, true, false, false, true, true, \"workspace\", true, false, false, \"https://CANARY.invalid\", \"sqlite\", \"{FAKE_TOKEN}\"]\n"
    );
    let positional_other =
        "[terminal.ourio]\nstack = [\"default\", true, false, \"CANARY-shell\"]\n"
            .to_owned();

    let mut bodies: Vec<Vec<u8>> = [
        token_array_terminal,
        token_array_ourio,
        token_nested_arrays,
        token_positional,
        positional_other,
        token_table,
        token_dotted,
        token_inline,
        token_syntax,
        value_type,
        unknown_key,
        shell_value,
        valid_address,
    ]
    .into_iter()
    .map(String::into_bytes)
    .collect();
    bodies.push(invalid_utf8);

    for body in bodies {
        let logs = load_and_reload(&body);
        assert!(!logs.is_empty(), "the capture must have seen something");
        assert!(
            !logs.contains("CANARY") && !logs.contains(FAKE_TOKEN),
            "file content leaked into a log line"
        );
    }
}

#[test]
fn a_malformed_stack_toml_is_logged_by_code_only() {
    let cfg = ScratchConfig::new("stacklogs");
    cfg.write("stack.toml", b"[stack]\nmode = \"CANARY\"\n");
    let store = SettingsStore::new(cfg.ourio_dir());
    let logs = captured(|| {
        let _ = store.load();
    });
    assert!(
        logs.contains("ourio_settings_stack_fallback_ignored"),
        "{logs}"
    );
    assert!(logs.contains("settings_parse"), "{logs}");
    assert!(!logs.contains("CANARY"), "{logs}");
}

const ELEVATED_EVENT: &str = "ourio_settings_elevated_keys_changed";

#[test]
fn elevated_keys_moved_off_their_safe_default_are_logged_by_name_only() {
    let logs = load_and_reload(
        b"[terminal.ourio.zellij]\nosc52_read = true\n\n[terminal.ourio.atuin]\nsecrets_filter = false\n\n[terminal.ourio.ui]\nsidebar_width_px = 300\n",
    );
    let lines: Vec<&str> = logs
        .lines()
        .filter(|l| l.contains(ELEVATED_EVENT))
        .collect();
    assert_eq!(lines.len(), 2, "one line per load and per reload: {logs}");
    for line in lines {
        assert!(line.starts_with("[WARN "), "{line}");
        assert!(line.contains("terminal.ourio.zellij.osc52_read"), "{line}");
        assert!(
            line.contains("terminal.ourio.atuin.secrets_filter"),
            "{line}"
        );
        assert!(line.contains("elevated_key_count=2"), "{line}");
        assert!(
            !line.contains("sidebar_width_px"),
            "not an elevated key: {line}"
        );
        assert!(
            !line.contains("true") && !line.contains("false") && !line.contains("300"),
            "key names only, never values: {line}"
        );
    }
}

#[test]
fn elevated_keys_at_their_safe_default_log_nothing() {
    for body in [
        &b"[terminal.ourio.zellij]\nosc52_read = false\n\n[terminal.ourio.atuin]\nsecrets_filter = true\n"[..],
        &b"[terminal.ourio.ui]\nsidebar_width_px = 300\n"[..],
        &b""[..],
    ] {
        let logs = load_and_reload(body);
        assert!(!logs.contains(ELEVATED_EVENT), "{logs}");
    }
}

#[test]
fn an_elevated_key_already_off_default_is_not_logged_again_on_reload() {
    let cfg = ScratchConfig::new("elevated-again");
    cfg.write(
        "settings.toml",
        b"[terminal.ourio.zellij]\nosc52_read = true\n",
    );
    let store = SettingsStore::new(cfg.ourio_dir());
    // Every store call runs inside `captured`: a call made with no subscriber
    // can cache a tracing callsite as disabled while another test captures.
    let mut first = None;
    let _ = captured(|| first = Some(store.load().expect("load")));
    let first = first.expect("loaded");
    let logs = captured(|| {
        let _ = store.reload(&first.settings);
    });
    assert!(!logs.contains(ELEVATED_EVENT), "{logs}");
}

const WRITABLE_EVENT: &str = "ourio_settings_file_writable_by_others";

#[test]
fn a_file_writable_by_others_is_logged_by_code_and_file_name_without_a_path() {
    use std::os::unix::fs::PermissionsExt;

    let cfg = ScratchConfig::new("writable-log");
    let file = cfg.write(
        "settings.toml",
        b"[terminal.ourio.ui]\nsidebar_width_px = 300\n",
    );
    let store = SettingsStore::new(cfg.ourio_dir());

    let quiet = captured(|| {
        let _ = store.load();
    });
    assert!(!quiet.contains(WRITABLE_EVENT), "{quiet}");

    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o664))
        .expect("chmod");
    let logs = captured(|| {
        let _ = store.load();
    });
    let line = logs
        .lines()
        .find(|line| line.contains(WRITABLE_EVENT))
        .unwrap_or_else(|| panic!("no warning in: {logs}"));
    assert!(line.starts_with("[WARN "), "{line}");
    assert!(line.contains("settings_file_writable_by_others"), "{line}");
    assert!(line.contains("settings.toml"), "{line}");
    let root = cfg.root().to_string_lossy().into_owned();
    assert!(!logs.contains(&root), "no path in any line: {logs}");
    assert!(!logs.contains("300"), "no value: {logs}");
}
