//! OUR-037 review round 7: the two refusal causes and their texts (B2), a
//! mode change seen by the real directory watch (B3), and the writable
//! notice naming the file (B4).

use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::Path;
use std::time::{Duration, Instant};

use ourio_stack::{BinaryProbe, EffectiveStackMode, LaunchEnv};

use super::notice_tests::{started_host, WIDTH_300};
use super::pipeline_tests::FakeLoop;
use super::tests::ui;
use super::*;
use crate::ourio::settings_notice::NoticeState;
use crate::ourio::startup::{decide_startup, StartupDecision};
use crate::ourio::test_support::ScratchConfig;

const SYMLINK_OR_NON_REGULAR: &str =
    "Refusing symlinked or non-regular Ourio settings path.";
const OWNER_OR_MODE: &str =
    "Refusing Ourio settings path: wrong owner, or directory writable by others.";
const SETTINGS_WRITABLE: &str = "Ourio settings.toml is writable by other users.";
const STACK_WRITABLE: &str = "Ourio stack.toml is writable by other users.";
const BOTH_WRITABLE: &str =
    "Ourio settings.toml and stack.toml are writable by other users.";
const STACK_DEFAULT: &str = "[stack]\nmode = \"default\"\n";

struct AllBins;
impl BinaryProbe for AllBins {
    fn find_binary(&self, name: &str) -> Option<std::path::PathBuf> {
        Some(std::path::PathBuf::from(format!("/usr/bin/{name}")))
    }
}

fn decide(cfg: &ScratchConfig) -> StartupDecision {
    let env = LaunchEnv {
        xdg_config_home: Some(cfg.root().to_path_buf()),
        shell: Some("/bin/sh".to_owned()),
        ..LaunchEnv::default()
    };
    decide_startup(false, false, &env, &AllBins, &cfg.ourio_dir())
}

fn chmod(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("chmod");
}

fn text(host: &OurioFrontendHost) -> String {
    host.settings_notice().unwrap_or("<none>").to_owned()
}

/// Replaces `settings.toml` by something the guard refuses.
#[derive(Debug, Clone, Copy)]
enum Cause {
    Symlink,
    NonRegular,
    WritableDirectory,
}

impl Cause {
    fn apply(self, cfg: &ScratchConfig) {
        let file = cfg.ourio_dir().join("settings.toml");
        match self {
            Self::Symlink => {
                let outside = cfg.root().join("outside.toml");
                std::fs::write(&outside, WIDTH_300).expect("write target");
                let _ = std::fs::remove_file(&file);
                symlink(&outside, &file).expect("symlink");
            }
            Self::NonRegular => {
                let _ = std::fs::remove_file(&file);
                std::fs::create_dir(&file).expect("directory in place of the file");
            }
            Self::WritableDirectory => chmod(&cfg.ourio_dir(), 0o770),
        }
    }

    const fn code_and_text(self) -> (&'static str, &'static str) {
        match self {
            Self::Symlink | Self::NonRegular => {
                ("settings_path_unsafe", SYMLINK_OR_NON_REGULAR)
            }
            Self::WritableDirectory => ("settings_path_owner_or_mode", OWNER_OR_MODE),
        }
    }
}

const CAUSES: [Cause; 3] = [Cause::Symlink, Cause::NonRegular, Cause::WritableDirectory];

// B2 ------------------------------------------------------------------
// The fourth cause, a foreign owner, cannot be created without privileges:
// the guard's own tests cover it through the expected-owner seam, and
// `each_refusal_cause_has_its_own_code_and_text` pins its code and text.

#[test]
fn each_refusal_cause_fails_closed_at_start_up_with_its_own_code() {
    for cause in CAUSES {
        let cfg = ScratchConfig::new("b2-start");
        cfg.write("settings.toml", WIDTH_300);
        cause.apply(&cfg);
        let (code, line) = cause.code_and_text();

        let decision = decide(&cfg);
        assert_eq!(
            decision.plan.mode,
            EffectiveStackMode::PlainFallback,
            "{cause:?}"
        );
        assert!(decision.settings.is_none(), "{cause:?}");
        let rejection = decision.rejection.expect("refused");
        // This code is the `error_code` field of the start-up log line.
        assert_eq!(rejection.code, code, "{cause:?}");
        assert_eq!(rejection.key, None);
        assert_eq!(
            NoticeState::at_startup(Some(rejection), false, None)
                .text()
                .as_deref(),
            Some(line),
            "{cause:?}"
        );
    }
}

#[test]
fn each_refusal_cause_on_reload_keeps_the_settings_and_shows_its_own_text() {
    for cause in CAUSES {
        let cfg = ScratchConfig::new("b2-reload");
        cfg.write("settings.toml", WIDTH_300);
        let mut host = started_host(&cfg);
        assert_eq!(text(&host), "<none>");

        cause.apply(&cfg);
        assert!(host.reload_settings(), "{cause:?}");
        assert_eq!(text(&host), cause.code_and_text().1, "{cause:?}");
        assert_eq!(ui(&host).1, 300, "previous settings are kept: {cause:?}");
        assert_eq!(
            host.live_settings
                .as_ref()
                .and_then(|live| live.notices.rejection.as_ref())
                .map(|rejection| rejection.code.as_str()),
            Some(cause.code_and_text().0),
            "{cause:?}"
        );
    }
}

// B4 ------------------------------------------------------------------

#[test]
fn the_writable_notice_names_the_file_or_both() {
    let cfg = ScratchConfig::new("b4-names");
    let settings = cfg.write("settings.toml", WIDTH_300);
    let stack = cfg.write("stack.toml", STACK_DEFAULT);
    chmod(&stack, 0o664);
    let mut host = started_host(&cfg);
    assert_eq!(text(&host), STACK_WRITABLE, "at start-up");

    chmod(&settings, 0o646);
    assert!(host.reload_settings());
    assert_eq!(text(&host), BOTH_WRITABLE);

    chmod(&stack, 0o600);
    assert!(host.reload_settings());
    assert_eq!(text(&host), SETTINGS_WRITABLE);

    chmod(&settings, 0o600);
    assert!(host.reload_settings());
    assert_eq!(text(&host), "<none>");
}

// B3: under the real directory watch -------------------------------------

/// Lets the event loop run until the line reads `expected` (at most 10 s).
fn settle_until(event_loop: &mut FakeLoop, expected: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        event_loop.pump();
        let _ = event_loop.fire();
        if text(&event_loop.host) == expected {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the line never became {expected:?}; it reads {:?} after {} timer(s)",
            text(&event_loop.host),
            event_loop.timers_scheduled
        );
    }
}

#[test]
fn a_mode_change_on_settings_toml_is_seen_by_the_watch() {
    let cfg = ScratchConfig::new("b3-settings-chmod");
    let settings = cfg.write("settings.toml", WIDTH_300);
    let mut event_loop = FakeLoop::start(&cfg);
    settle_until(&mut event_loop, "<none>");

    chmod(&settings, 0o664);
    settle_until(&mut event_loop, SETTINGS_WRITABLE);
    chmod(&settings, 0o600);
    settle_until(&mut event_loop, "<none>");
    assert_eq!(ui(&event_loop.host).1, 300);
}

#[test]
fn a_mode_change_on_stack_toml_is_seen_by_the_watch() {
    let cfg = ScratchConfig::new("b3-stack-chmod");
    cfg.write("settings.toml", WIDTH_300);
    let stack = cfg.write("stack.toml", STACK_DEFAULT);
    let mut event_loop = FakeLoop::start(&cfg);
    settle_until(&mut event_loop, "<none>");

    chmod(&stack, 0o664);
    settle_until(&mut event_loop, STACK_WRITABLE);
    chmod(&stack, 0o600);
    settle_until(&mut event_loop, "<none>");
}

#[test]
fn a_mode_change_on_the_directory_is_seen_by_the_watch() {
    let cfg = ScratchConfig::new("b3-dir-chmod");
    cfg.write("settings.toml", WIDTH_300);
    let mut event_loop = FakeLoop::start(&cfg);
    settle_until(&mut event_loop, "<none>");

    chmod(&cfg.ourio_dir(), 0o770);
    settle_until(&mut event_loop, OWNER_OR_MODE);
    assert_eq!(ui(&event_loop.host).1, 300, "previous settings are kept");
    assert!(event_loop.host.has_settings_watcher(), "the watch goes on");

    chmod(&cfg.ourio_dir(), 0o700);
    settle_until(&mut event_loop, "<none>");
    assert_eq!(ui(&event_loop.host).1, 300);
}
