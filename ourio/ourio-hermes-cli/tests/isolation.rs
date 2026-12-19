//! The fixtures of these tests cannot reach a real `hermes` or `zellij`, and
//! every fixture process has a private home (review of Slice 1, item 1).
//!
//! The machines these tests run on have both programs installed. A fixture
//! that had a system directory on its search path would start the real one
//! as soon as a test removed or forgot its fake, and the real `zellij`
//! writes into the user's cache. So the search path of a fixture holds
//! sandbox directories only, and this file fails when that changes.

mod common;

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use common::{PtyShell, Sandbox, text, wait_for};

/// The two programs no fixture may ever start for real.
const REAL_PROGRAMS: [&str; 2] = ["hermes", "zellij"];

/// The variables that decide where a program keeps its files.
const HOME_VARIABLES: [&str; 6] = [
    "HOME",
    "XDG_CACHE_HOME",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_STATE_HOME",
    "HERMES_HOME",
];

/// Every directory of `search_path` lies inside the sandbox, and a `hermes`
/// or `zellij` in one of them is a plain file in the fakes' directory.
fn assert_private_search_path(sandbox: &Sandbox, search_path: &str) {
    let root = fs::canonicalize(sandbox.path()).expect("sandbox root");
    let fakes = fs::canonicalize(sandbox.bin()).expect("fakes directory");
    assert!(!search_path.is_empty(), "a fixture has a search path");
    for dir in search_path.split(':') {
        let dir = Path::new(dir);
        assert!(dir.is_absolute(), "{} is absolute", dir.display());
        let real = fs::canonicalize(dir).expect("a search path directory exists");
        assert!(
            real.starts_with(&root),
            "{} is outside the sandbox: a real program could be found there",
            dir.display()
        );
        for program in REAL_PROGRAMS {
            let Ok(meta) = fs::symlink_metadata(dir.join(program)) else {
                continue;
            };
            assert!(
                meta.file_type().is_file() && real == fakes,
                "{} in {} must be the sandbox's own fake, not a link or a real program",
                program,
                dir.display()
            );
        }
    }
}

/// Whether `path` lies inside the sandbox (by either spelling of its root).
fn inside(sandbox: &Sandbox, path: &str) -> bool {
    let root = fs::canonicalize(sandbox.path()).expect("sandbox root");
    let path = Path::new(path);
    path.starts_with(sandbox.path()) || path.starts_with(root)
}

/// The value the helper fixture sets for `name`.
fn fixture_value(cmd: &Command, name: &str) -> Option<String> {
    cmd.get_envs()
        .find(|(key, _)| *key == name)
        .and_then(|(_, value)| value)
        .and_then(|value| value.to_str())
        .map(str::to_owned)
}

/// A shell with exactly the environment of the helper fixture.
fn shell_like(fixture: &Command, script: &str) -> String {
    let mut shell = Command::new("/bin/sh");
    shell.env_clear();
    for (key, value) in fixture.get_envs() {
        if let Some(value) = value {
            shell.env(key, value);
        }
    }
    let out = shell
        .args(["-c", script])
        .stdin(Stdio::null())
        .output()
        .expect("run a shell in the fixture environment");
    text(&out.stdout)
}

#[test]
fn the_helper_fixture_cannot_reach_a_real_hermes_or_zellij() {
    let sandbox = Sandbox::new();
    let fixture = sandbox.helper();
    let search_path = fixture_value(&fixture, "PATH").expect("the fixture sets PATH");
    assert_private_search_path(&sandbox, &search_path);

    // Without a fake `hermes` there is none at all, whatever is installed.
    let found = shell_like(&fixture, "command -v hermes; command -v zellij; exit 0");
    let fakes = sandbox.bin();
    assert_eq!(
        found.lines().collect::<Vec<_>>(),
        [fakes.join("zellij").display().to_string()],
        "only the fake zellij is found by name"
    );

    // With the fake installed, that one is found.
    sandbox.install_hermes();
    let found = shell_like(&fixture, "command -v hermes; exit 0");
    assert_eq!(found.trim(), fakes.join("hermes").display().to_string());
    assert_private_search_path(&sandbox, &search_path);
}

#[test]
fn every_fixture_process_has_a_private_home() {
    let sandbox = Sandbox::new();
    let fixture = sandbox.helper();
    for name in HOME_VARIABLES {
        let value = fixture_value(&fixture, name)
            .unwrap_or_else(|| panic!("the fixture sets {name}"));
        assert!(
            inside(&sandbox, &value),
            "{name} points into the sandbox, not at {value}"
        );
    }
    // Nothing is inherited from the test runner.
    let seen = shell_like(&fixture, "env");
    for line in seen.lines() {
        let name = line.split('=').next().unwrap_or_default();
        let known = fixture.get_envs().any(|(key, _)| key == name);
        // The shell itself adds these three.
        assert!(
            known || matches!(name, "PWD" | "SHLVL" | "_" | "OLDPWD"),
            "{name} leaked into the fixture environment"
        );
    }
}

#[test]
fn the_test_shell_cannot_reach_a_real_hermes_or_zellij() {
    let sandbox = Sandbox::new();
    let mut shell = PtyShell::start(&sandbox);
    let report = sandbox.fake_file("shell.env");
    shell.line(&format!(
        "{{ printf 'PATH=%s\\n' \"$PATH\"; printf 'HOME=%s\\n' \"$HOME\"; \
         printf 'CACHE=%s\\n' \"$XDG_CACHE_HOME\"; command -v hermes; command -v zellij; \
         echo done; }} > '{0}.tmp'; mv '{0}.tmp' '{0}'",
        report.display()
    ));
    let seen = wait_for(Duration::from_secs(10), || fs::read_to_string(&report).ok())
        .expect("the test shell reported its environment");
    let value = |key: &str| {
        seen.lines()
            .find_map(|line| line.strip_prefix(key))
            .unwrap_or_else(|| panic!("{key} in {seen}"))
            .to_owned()
    };
    assert_private_search_path(&sandbox, &value("PATH="));
    for key in ["HOME=", "CACHE="] {
        assert!(
            inside(&sandbox, &value(key)),
            "{key} points into the sandbox: {seen}"
        );
    }
    let found: Vec<&str> = seen.lines().filter(|line| line.starts_with('/')).collect();
    assert_eq!(
        found,
        [sandbox.bin().join("zellij").display().to_string()],
        "only the fake zellij is found by name: {seen}"
    );
}
