//! Shared fixtures for the helper's integration tests: a private directory
//! tree, a fake `zellij`, a fake `hermes`, fake shells and a real interactive
//! bash on its own pseudo-terminal. Nothing outside the temporary directory is
//! read or written.
//!
//! Isolation is structural. A fixture process gets an environment built from
//! nothing ([`Sandbox::envs`]): its home and the four XDG directories lie in
//! the sandbox, and its search path holds two sandbox directories only, the
//! fakes (`bin`) and symbolic links to the few system tools the fakes call
//! by name (`tools`, see [`TOOLS`]). No system directory is on that path, so
//! a real `hermes` or `zellij` cannot be reached by name whatever the machine
//! has installed. `tests/isolation.rs` fails if that ever changes.
#![allow(dead_code)]

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use tempfile::TempDir;

/// Path of the helper binary under test.
pub const HELPER: &str = env!("CARGO_BIN_EXE_ourio-hermes");

/// The helper's path as the helper itself sees it (symbolic links resolved).
pub fn helper_path() -> String {
    fs::canonicalize(HELPER)
        .expect("helper binary exists")
        .to_str()
        .expect("utf-8 path")
        .to_owned()
}

/// The one line the helper prints when a session cannot resume.
pub fn notice_for(dir: &Path) -> String {
    format!(
        "Hermes session could not resume; opened a shell in {}.",
        dir.display()
    )
}

const FAKE_ZELLIJ: &str = r#"#!/bin/sh
{ printf 'CALL'; for a in "$@"; do printf '\t%s' "$a"; done; printf '\n'; } >> "$FAKE_DIR/zellij.log"
if [ -f "$FAKE_DIR/zellij.fail" ]; then
  echo "ZELLIJ_STDERR_SENTINEL $*" >&2
  echo "ZELLIJ_STDOUT_SENTINEL $*"
  exit 1
fi
case " $* " in
  *" list-panes "*)
    n=$(cat "$FAKE_DIR/panes.count" 2>/dev/null || echo 0)
    n=$((n + 1))
    echo "$n" > "$FAKE_DIR/panes.count"
    if [ -f "$FAKE_DIR/panes.$n.json" ]; then cat "$FAKE_DIR/panes.$n.json"
    elif [ -f "$FAKE_DIR/panes.$n.fail" ]; then exit 1
    elif [ -f "$FAKE_DIR/panes.json" ]; then cat "$FAKE_DIR/panes.json"
    else exit 1
    fi ;;
esac
exit 0
"#;

/// Programs the fakes and the test shell call by name. They are the only
/// system programs on a fixture's search path, each as one symbolic link.
pub const TOOLS: [&str; 12] = [
    "sh", "bash", "cat", "env", "grep", "readlink", "sleep", "mv", "mkdir", "tty", "sed",
    "script",
];

/// Where the system keeps those tools.
const TOOL_DIRS: [&str; 2] = ["/usr/bin", "/bin"];

/// The session check records its pid and, with `hermes.hang`, never ends.
/// The resume call then records whether that process still exists (running
/// or as a zombie) and what its own standard input is.
const FAKE_HERMES: &str = r#"#!/bin/sh
{ printf 'CALL'; for a in "$@"; do printf '\t%s' "$a"; done; printf '\n'; } >> "$FAKE_DIR/hermes.log"
case " $* " in
  *" sessions export "*)
    echo "CONVERSATION_SENTINEL_STDOUT"
    echo "CONVERSATION_SENTINEL_STDERR" >&2
    printf 'stdin=%s\n' "$(readlink /proc/$$/fd/0)" >> "$FAKE_DIR/hermes.log"
    echo "$$" > "$FAKE_DIR/hermes.check.pid"
    if [ -f "$FAKE_DIR/hermes.hang" ]; then exec sleep 60; fi
    exit "$(cat "$FAKE_DIR/hermes.check" 2>/dev/null || echo 0)" ;;
esac
if [ -f "$FAKE_DIR/hermes.check.pid" ]; then
  if [ -e "/proc/$(cat "$FAKE_DIR/hermes.check.pid")" ]; then state=present; else state=gone; fi
  printf 'check_process=%s\n' "$state" >> "$FAKE_DIR/hermes.log"
fi
printf 'resume_stdin=%s\n' "$(readlink /proc/$$/fd/0)" >> "$FAKE_DIR/hermes.log"
printf 'pid=%s\n' "$$" >> "$FAKE_DIR/hermes.log"
printf 'cwd=%s\n' "$(pwd -P)" >> "$FAKE_DIR/hermes.log"
env | grep '^OURIO_HERMES_RESUME' >> "$FAKE_DIR/hermes.log"
exit 0
"#;

const FAKE_SHELL: &str = r#"#!/bin/sh
{
  printf 'argc=%s\n' "$#"
  i=0
  for a in "$@"; do i=$((i + 1)); printf 'arg%s=%s\n' "$i" "$a"; done
  printf 'pid=%s\n' "$$"
  printf 'cwd=%s\n' "$(pwd -P)"
  for v in OURIO_HERMES_RESUME_SESSION OURIO_HERMES_RESUME_CWD OURIO_HERMES_RESUME_PROFILE \
           OURIO_HERMES_RESUME_PID OURIO_HERMES_PANE_ROOT; do
    if eval "[ \"\${$v+set}\" = set ]"; then eval "printf '%s=%s\n' $v \"\$$v\""
    else printf '%s=<unset>\n' "$v"; fi
  done
} > "$FAKE_DIR/shell.log"
"#;

/// A stand-in for Hermes that runs as a foreground job of the test shell: it
/// writes this terminal's breadcrumb the way Hermes does (temporary file, then
/// rename), then obeys lines from the terminal: `q` quits, `id <new>` records
/// a new session id.
const FAKE_AGENT: &str = r#"#!/bin/sh
key="tty-$(tty | sed 's|^/||; s|[^A-Za-z0-9._-]|-|g')"
home="$HERMES_HOME"
if [ -n "${2:-}" ] && [ "$2" != default ]; then home="$HERMES_HOME/profiles/$2"; fi
mkdir -p "$home/terminal-sessions"
record() {
  printf '{"session_id":"%s","cwd":"%s","ts":1}' "$1" "$PWD" > "$home/terminal-sessions/.tmp.$$"
  mv "$home/terminal-sessions/.tmp.$$" "$home/terminal-sessions/$key"
}
record "$1"
while read -r line; do
  case "$line" in
    q) exit 0 ;;
    "id "*) record "${line#id }" ;;
  esac
done
"#;

/// A private directory tree with fakes on a private `PATH`.
pub struct Sandbox {
    dir: TempDir,
}

impl Sandbox {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        for sub in ["bin", "tools", "home", "hermes", "fake", "work"] {
            fs::create_dir_all(dir.path().join(sub)).expect("sandbox dir");
        }
        let sandbox = Self { dir };
        for tool in TOOLS {
            let real = TOOL_DIRS
                .iter()
                .map(|dir| Path::new(dir).join(tool))
                .find(|candidate| candidate.is_file())
                .unwrap_or_else(|| panic!("the system has no {tool}"));
            symlink(real, sandbox.tools().join(tool)).expect("link a tool");
        }
        fs::write(sandbox.helper_stdin(), "").expect("stdin file");
        sandbox.install("zellij", FAKE_ZELLIJ);
        sandbox.install("hermes-agent-fake", FAKE_AGENT);
        sandbox
    }

    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    /// The fakes: `zellij`, and `hermes` or a shell once installed.
    pub fn bin(&self) -> PathBuf {
        self.path().join("bin")
    }

    /// Symbolic links to the system tools of [`TOOLS`].
    pub fn tools(&self) -> PathBuf {
        self.path().join("tools")
    }

    /// The file every helper gets as standard input: not the null device,
    /// so a child that inherited it would show.
    pub fn helper_stdin(&self) -> PathBuf {
        self.fake_dir().join("helper.stdin")
    }

    pub fn home(&self) -> PathBuf {
        fs::canonicalize(self.path().join("home")).expect("canonical home")
    }

    pub fn hermes_home(&self) -> PathBuf {
        self.path().join("hermes")
    }

    pub fn fake_dir(&self) -> PathBuf {
        self.path().join("fake")
    }

    /// A working directory inside the sandbox, created on demand.
    pub fn work(&self, name: &str) -> PathBuf {
        let dir = self.path().join("work").join(name);
        fs::create_dir_all(&dir).expect("work dir");
        fs::canonicalize(&dir).expect("canonical work dir")
    }

    /// Writes an executable script into the private `bin` directory.
    pub fn install(&self, name: &str, script: &str) -> PathBuf {
        let path = self.bin().join(name);
        let tmp = self.bin().join(format!(".{name}.tmp"));
        fs::write(&tmp, script).expect("write fake");
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755)).expect("chmod");
        fs::rename(&tmp, &path).expect("rename fake");
        path
    }

    pub fn install_hermes(&self) -> PathBuf {
        self.install("hermes", FAKE_HERMES)
    }

    /// Installs a recording shell under `name` (`bash`, `fish`, `zsh`).
    pub fn install_shell(&self, name: &str) -> PathBuf {
        self.install(name, FAKE_SHELL)
    }

    /// The fakes first, then the linked tools; no system directory.
    pub fn search_path(&self) -> String {
        format!("{}:{}", self.bin().display(), self.tools().display())
    }

    /// The whole environment of a fixture process: nothing is inherited.
    pub fn envs(&self) -> Vec<(&'static str, OsString)> {
        let home = self.home();
        vec![
            ("PATH", OsString::from(self.search_path())),
            ("HOME", home.clone().into_os_string()),
            ("XDG_CACHE_HOME", home.join(".cache").into_os_string()),
            ("XDG_CONFIG_HOME", home.join(".config").into_os_string()),
            ("XDG_DATA_HOME", home.join(".local/share").into_os_string()),
            ("XDG_STATE_HOME", home.join(".local/state").into_os_string()),
            ("HERMES_HOME", self.hermes_home().into_os_string()),
            ("FAKE_DIR", self.fake_dir().into_os_string()),
        ]
    }

    /// A program started with the fixture environment and nothing else.
    pub fn command(&self, program: impl AsRef<Path>) -> Command {
        let mut cmd = Command::new(program.as_ref());
        cmd.env_clear().envs(self.envs()).current_dir(self.path());
        cmd
    }

    /// The helper with a clean environment that points only into the
    /// sandbox. Its standard input is a file, not the null device.
    pub fn helper(&self) -> Command {
        let mut cmd = self.command(HELPER);
        cmd.stdin(File::open(self.helper_stdin()).expect("stdin file"));
        cmd
    }

    /// The helper started the way the shell hook must start the watcher:
    /// with SIGHUP and SIGTERM at their default disposition, whatever the
    /// test runner itself inherited (`env` replaces itself with the helper,
    /// so the pid is the helper's).
    pub fn helper_with_signals(&self, option: &str, signals: &[&str]) -> Command {
        let mut cmd = self.command(self.tools().join("env"));
        for signal in signals {
            cmd.arg(format!("--{option}-signal={signal}"));
        }
        cmd.arg(HELPER)
            .stdin(File::open(self.helper_stdin()).expect("stdin file"));
        cmd
    }

    pub fn fake_file(&self, name: &str) -> PathBuf {
        self.fake_dir().join(name)
    }

    pub fn touch(&self, name: &str, body: &str) {
        fs::write(self.fake_file(name), body).expect("write fake file");
    }

    pub fn log(&self, name: &str) -> String {
        fs::read_to_string(self.fake_file(name)).unwrap_or_default()
    }

    /// The recorded calls of a fake, one argv per entry.
    pub fn calls(&self, name: &str) -> Vec<Vec<String>> {
        self.log(name)
            .lines()
            .filter_map(|line| line.strip_prefix("CALL"))
            .map(|rest| rest.split('\t').skip(1).map(str::to_owned).collect())
            .collect()
    }

    pub fn zellij_calls(&self) -> Vec<Vec<String>> {
        self.calls("zellij.log")
    }

    /// The value the fake shell recorded for `key`.
    pub fn shell_value(&self, key: &str) -> Option<String> {
        self.log("shell.log").lines().find_map(|line| {
            line.strip_prefix(key)
                .and_then(|rest| rest.strip_prefix('='))
                .map(str::to_owned)
        })
    }
}

/// Runs a helper command to its end with captured output.
pub fn run(cmd: &mut Command) -> Output {
    cmd.stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("run helper")
}

pub fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Polls `probe` until it returns `Some`, for at most `limit`.
pub fn wait_for<T>(limit: Duration, mut probe: impl FnMut() -> Option<T>) -> Option<T> {
    let end = Instant::now() + limit;
    loop {
        if let Some(found) = probe() {
            return Some(found);
        }
        if Instant::now() >= end {
            return None;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// Waits for a child for at most `limit`; kills it and returns `None` when it
/// is still running then.
pub fn wait_exit(child: &mut Child, limit: Duration) -> Option<std::process::ExitStatus> {
    let status = wait_for(limit, || child.try_wait().expect("try_wait"));
    if status.is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    status
}

pub fn send_signal(pid: u32, signal: &str) {
    let status = Command::new("kill")
        .arg(format!("-{signal}"))
        .arg(pid.to_string())
        .status()
        .expect("run kill");
    assert!(status.success(), "kill -{signal} {pid}");
}

/// A real interactive bash on its own pseudo-terminal (through `script`), so
/// that foreground process groups, Ctrl-Z and `fg` are the real thing.
pub struct PtyShell {
    script: Child,
    input: ChildStdin,
    pub pid: u32,
    pub tty: String,
}

impl PtyShell {
    pub fn start(sandbox: &Sandbox) -> Self {
        let state = sandbox.fake_dir();
        let mut script = Command::new("script")
            .args([
                "-q",
                "-f",
                "-e",
                "-c",
                "bash --norc --noprofile -i",
                "/dev/null",
            ])
            .env_clear()
            .envs(sandbox.envs())
            .env("TERM", "dumb")
            .env("PS1", "$ ")
            .current_dir(sandbox.work("start"))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("start script");
        let mut input = script.stdin.take().expect("script stdin");
        let line = format!(
            "tty > '{0}/shell.tty.tmp'; mv '{0}/shell.tty.tmp' '{0}/shell.tty'; \
             echo $$ > '{0}/shell.pid.tmp'; mv '{0}/shell.pid.tmp' '{0}/shell.pid'\n",
            state.display()
        );
        input.write_all(line.as_bytes()).expect("write to shell");
        input.flush().expect("flush");
        let read = |name: &str| {
            wait_for(Duration::from_secs(10), || {
                fs::read_to_string(state.join(name))
                    .ok()
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or_else(|| panic!("the test shell never wrote {name}"))
        };
        let tty = read("shell.tty");
        let pid = read("shell.pid").parse().expect("shell pid");
        Self {
            script,
            input,
            pid,
            tty,
        }
    }

    /// The breadcrumb file name Hermes would use on this terminal.
    pub fn key(&self) -> String {
        let body: String = self
            .tty
            .trim_matches('/')
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        format!("tty-{body}")
    }

    /// Types one line into the terminal.
    pub fn line(&mut self, text: &str) {
        self.input
            .write_all(format!("{text}\n").as_bytes())
            .expect("write to shell");
        self.input.flush().expect("flush");
    }

    /// Presses Ctrl-Z.
    pub fn suspend_key(&mut self) {
        self.input.write_all(b"\x1a").expect("write to shell");
        self.input.flush().expect("flush");
    }

    /// Kills the shell the way a shutdown does.
    pub fn kill(&mut self) {
        send_signal(self.pid, "KILL");
    }
}

impl Drop for PtyShell {
    fn drop(&mut self) {
        let _ = Command::new("kill")
            .arg("-KILL")
            .arg(self.pid.to_string())
            .stderr(Stdio::null())
            .status();
        let _ = self.script.kill();
        let _ = self.script.wait();
    }
}
