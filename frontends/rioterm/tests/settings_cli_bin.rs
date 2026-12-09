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

    let _ = std::fs::remove_dir_all(&root);
}
