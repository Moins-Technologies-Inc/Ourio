//! Headless binary dispatch test for `ourio settings` (OUR-037 Slice B).

#![cfg(target_os = "linux")]

use std::os::unix::fs::DirBuilderExt;
use std::process::Command;

#[test]
fn headless_binary_dispatches_ourio_settings_without_display() {
    let root = std::env::temp_dir()
        .join(format!("ourio-rioterm-bin-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&root)
        .expect("create temp xdg");

    let bin = env!("CARGO_BIN_EXE_rio");

    let out = Command::new(bin)
        .args(["settings", "get", "terminal.ourio.ui.sidebar_width_px"])
        .env("XDG_CONFIG_HOME", &root)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .output()
        .expect("spawn headless rio settings");
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "220");

    let set_out = Command::new(bin)
        .args([
            "settings",
            "set",
            "terminal.ourio.ui.sidebar_width_px",
            "340",
        ])
        .env("XDG_CONFIG_HOME", &root)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .output()
        .expect("spawn headless rio settings set");
    assert_eq!(set_out.status.code(), Some(0));

    let get2 = Command::new(bin)
        .args(["settings", "get", "terminal.ourio.ui.sidebar_width_px"])
        .env("XDG_CONFIG_HOME", &root)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .output()
        .expect("spawn headless rio settings get2");
    assert_eq!(get2.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&get2.stdout).trim(), "340");

    let bad = Command::new(bin)
        .args([
            "--plain",
            "settings",
            "get",
            "terminal.ourio.ui.sidebar_width_px",
        ])
        .env("XDG_CONFIG_HOME", &root)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .output()
        .expect("spawn --plain settings");
    assert_eq!(bad.status.code(), Some(2));

    // `ourio settings tui` without a TTY must exit 2 with a clear error on stderr.
    let tui_non_tty = Command::new(bin)
        .args(["settings", "tui"])
        .env("XDG_CONFIG_HOME", &root)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .output()
        .expect("spawn rio settings tui non-tty");
    assert_eq!(tui_non_tty.status.code(), Some(2));
    let tui_stderr = String::from_utf8_lossy(&tui_non_tty.stderr);
    assert!(
        tui_stderr.contains("TTY") || tui_stderr.contains("terminal"),
        "expected TTY error on stderr, got: {tui_stderr}"
    );

    // Bare `ourio settings` without a TTY must print usage/help and exit 2.
    let bare_non_tty = Command::new(bin)
        .args(["settings"])
        .env("XDG_CONFIG_HOME", &root)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .output()
        .expect("spawn bare rio settings non-tty");
    assert_eq!(bare_non_tty.status.code(), Some(2));
    let bare_stderr = String::from_utf8_lossy(&bare_non_tty.stderr);
    assert!(
        bare_stderr.contains("Usage")
            || bare_stderr.contains("usage")
            || bare_stderr.contains("tui"),
        "expected usage/help on stderr, got: {bare_stderr}"
    );

    // `ourio --plain settings tui` must exit 2.
    let plain_tui = Command::new(bin)
        .args(["--plain", "settings", "tui"])
        .env("XDG_CONFIG_HOME", &root)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .output()
        .expect("spawn --plain settings tui");
    assert_eq!(plain_tui.status.code(), Some(2));

    let _ = std::fs::remove_dir_all(&root);
}
