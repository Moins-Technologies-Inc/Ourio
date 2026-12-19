//! T3 measurement (plan `OUR-041`, section 1.5, item T3, and section 7):
//! what N idle watchers cost, next to N processes that only sleep.
//!
//! This is a measurement, not a check: both tests are ignored, nothing is
//! compared with a budget, and the figures mean something only on a machine
//! that is otherwise idle. Run it by name, with a release build:
//!
//! ```text
//! cargo test --release --locked --test t3_measure -- --ignored --nocapture \
//!     --exact t3_idle_watchers_against_sleep_only_processes
//! ```
//!
//! Settings (environment): `OURIO_HERMES_T3_WATCHERS` (default 20),
//! `OURIO_HERMES_T3_SECONDS` (default 60), `OURIO_HERMES_T3_TRACE` (`0`
//! runs the watchers without a log sink; the helper's own counter is then
//! not reported).
//!
//! Each watcher watches a real idle interactive bash on its own
//! pseudo-terminal, with a fake `zellij` and a Hermes home that has a root
//! and two profiles. A sleep-only process is this test binary running
//! [`t3_sleeper`]: one thread that sleeps one second in a loop. CPU time is
//! the run time of `/proc/<pid>/task/*/schedstat`, wake-ups are the
//! voluntary context switches of `/proc/<pid>/task/*/status`, both summed
//! over the threads of a process. The helper's own counter is read from its
//! trace log (`watcher_wake_ups`, fields `wake_ups` and `elapsed_ms`).

mod common;

use std::fs;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use common::{PtyShell, Sandbox};

/// Marks the child process that is a sleep-only process.
const SLEEPER_VAR: &str = "OURIO_HERMES_T3_SLEEPER";
/// Time the processes get to start before the first reading.
const SETTLE: Duration = Duration::from_secs(5);

fn setting(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

/// Kills and reaps its process when the measurement ends, also on a panic.
struct Killed(Child);

impl Drop for Killed {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// One pane: its fixture, its idle shell and its watcher.
struct Pane {
    sandbox: Sandbox,
    _shell: PtyShell,
    watcher: Killed,
}

/// Run time in nanoseconds and voluntary context switches of `pid`, summed
/// over its threads.
fn usage(pid: u32) -> Option<(u64, u64)> {
    let (mut run_ns, mut switches) = (0_u64, 0_u64);
    for task in fs::read_dir(format!("/proc/{pid}/task")).ok()? {
        let dir = task.ok()?.path();
        let sched = fs::read_to_string(dir.join("schedstat")).ok()?;
        run_ns += sched.split_ascii_whitespace().next()?.parse::<u64>().ok()?;
        let status = fs::read_to_string(dir.join("status")).ok()?;
        switches += status
            .lines()
            .find_map(|line| line.strip_prefix("voluntary_ctxt_switches:"))?
            .trim()
            .parse::<u64>()
            .ok()?;
    }
    Some((run_ns, switches))
}

fn total(pids: &[u32]) -> (u64, u64) {
    pids.iter().fold((0, 0), |(run_ns, switches), pid| {
        let (more_ns, more_switches) =
            usage(*pid).unwrap_or_else(|| panic!("process {pid} ended early"));
        (run_ns + more_ns, switches + more_switches)
    })
}

fn load_average() -> String {
    fs::read_to_string("/proc/loadavg")
        .map(|text| {
            text.split_ascii_whitespace()
                .take(3)
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_else(|_| "unknown".to_owned())
}

/// The last count the watcher wrote: `(wake_ups, elapsed_ms)`.
fn own_counter(sandbox: &Sandbox) -> Option<(u64, u64)> {
    let log = fs::read_to_string(sandbox.fake_file("watch.log")).ok()?;
    let line = log
        .lines()
        .rev()
        .find(|line| line.contains("watcher_wake_ups"))?;
    let field = |name: &str| {
        line.split_ascii_whitespace()
            .find_map(|word| word.strip_prefix(name))
            .and_then(|value| value.parse::<u64>().ok())
    };
    Some((field("wake_ups=")?, field("elapsed_ms=")?))
}

fn report(label: &str, count: u64, before: (u64, u64), after: (u64, u64), seconds: f64) {
    let cpu_ms = (after.0 - before.0) as f64 / 1e6;
    let share = (after.0 - before.0) as f64 / 1e9 / seconds * 100.0;
    let wake_ups = (after.1 - before.1) as f64 / count as f64 / seconds;
    println!(
        "{count} {label}: cpu {cpu_ms:.2} ms = {share:.4} % of one core; \
         {wake_ups:.2} wake-ups per process per second"
    );
}

/// A sleep-only process, when started by the measurement below; otherwise
/// nothing.
#[test]
#[ignore = "the sleep-only process of the T3 measurement"]
fn t3_sleeper() {
    if std::env::var_os(SLEEPER_VAR).is_none() {
        return;
    }
    loop {
        thread::sleep(Duration::from_secs(1));
    }
}

#[test]
#[ignore = "a measurement, not a check: run it by name on an idle machine"]
fn t3_idle_watchers_against_sleep_only_processes() {
    let count = setting("OURIO_HERMES_T3_WATCHERS", 20).max(1);
    let seconds = setting("OURIO_HERMES_T3_SECONDS", 60).max(1);
    let trace = std::env::var("OURIO_HERMES_T3_TRACE").as_deref() != Ok("0");

    let mut panes = Vec::new();
    for index in 0..count {
        let sandbox = Sandbox::new();
        for home in ["", "profiles/work", "profiles/lab"] {
            fs::create_dir_all(
                sandbox.hermes_home().join(home).join("terminal-sessions"),
            )
            .expect("a Hermes home");
        }
        let shell = PtyShell::start(&sandbox);
        let mut cmd = sandbox.helper();
        cmd.env("ZELLIJ_SESSION_NAME", "t3")
            .env("ZELLIJ_PANE_ID", index.to_string())
            .args(["watch", "--shell-pid", &shell.pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if trace {
            cmd.env("OURIO_HERMES_LOG", sandbox.fake_file("watch.log"))
                .env("OURIO_HERMES_LOG_LEVEL", "trace");
        }
        let watcher = Killed(cmd.spawn().expect("start a watcher"));
        panes.push(Pane {
            sandbox,
            _shell: shell,
            watcher,
        });
    }
    let this_binary = std::env::current_exe().expect("path of this test binary");
    let sleepers: Vec<Killed> = (0..count)
        .map(|_| {
            let child = Command::new(&this_binary)
                .args(["t3_sleeper", "--exact", "--ignored", "--test-threads=1"])
                .env(SLEEPER_VAR, "1")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("start a sleep-only process");
            Killed(child)
        })
        .collect();

    thread::sleep(SETTLE);
    for pane in &mut panes {
        let ended = pane.watcher.0.try_wait().expect("look at a watcher");
        assert!(ended.is_none(), "a watcher ended early: {ended:?}");
    }
    let watcher_pids: Vec<u32> = panes.iter().map(|pane| pane.watcher.0.id()).collect();
    let sleeper_pids: Vec<u32> = sleepers.iter().map(|sleeper| sleeper.0.id()).collect();

    let load_before = load_average();
    let (watchers_before, sleepers_before) = (total(&watcher_pids), total(&sleeper_pids));
    let started = Instant::now();
    thread::sleep(Duration::from_secs(seconds));
    let (watchers_after, sleepers_after) = (total(&watcher_pids), total(&sleeper_pids));
    let elapsed = started.elapsed().as_secs_f64();

    println!("T3 measurement over {elapsed:.1} s");
    println!(
        "load average before: {load_before}; after: {}",
        load_average()
    );
    report(
        if trace {
            "idle watchers (trace log on)"
        } else {
            "idle watchers (no log sink)"
        },
        count,
        watchers_before,
        watchers_after,
        elapsed,
    );
    report(
        "sleep-only processes",
        count,
        sleepers_before,
        sleepers_after,
        elapsed,
    );
    if trace {
        let rates: Vec<f64> = panes
            .iter()
            .filter_map(|pane| own_counter(&pane.sandbox))
            .filter(|(wake_ups, elapsed_ms)| *wake_ups > 1 && *elapsed_ms > 0)
            .map(|(wake_ups, elapsed_ms)| {
                (wake_ups - 1) as f64 * 1000.0 / elapsed_ms as f64
            })
            .collect();
        match rates.len() {
            0 => println!("the helper's own counter: no count was logged yet"),
            reporting => println!(
                "the helper's own counter: {:.2} wake-ups per watcher per second \
                 ({reporting} of {count} watchers reporting)",
                rates.iter().sum::<f64>() / reporting as f64
            ),
        }
    }
    println!("No verdict: the T3 budget is compared by the owner, on an idle machine.");
}
