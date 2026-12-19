//! Running another program by argument list with a time limit.
//!
//! Standard input is the null device, standard error is discarded, standard
//! output is discarded or captured up to a cap. Nothing the program prints is
//! ever logged or passed on.
//!
//! At the time limit the program itself is killed and reaped before this
//! module returns. **Limit:** processes the program started on its own
//! (grandchildren) are not signalled. The standard library can signal only
//! a direct child; reaching a whole process group needs `kill(2)` with a
//! negative pid, which is `unsafe` code and forbidden in this crate. Such a
//! process is left to the system: it holds none of the helper's streams
//! (input is the null device, output is discarded, and a capture pipe is no
//! longer read), and it is adopted by the init process. Neither `zellij
//! action` nor `hermes sessions export` is known to leave one behind.

use std::io::{self, Read};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// Largest captured standard output; the rest is read and dropped.
const MAX_CAPTURE_BYTES: u64 = 4 * 1024 * 1024;
/// How often a running child is looked at.
const POLL: Duration = Duration::from_millis(10);

/// How a bounded run failed before the program gave an exit status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RunError {
    /// The program does not exist.
    NotFound,
    /// The program could not be started for another reason.
    Spawn,
    /// The time limit passed; the program was killed.
    TimedOut,
}

/// The result of a program that ended by itself.
#[derive(Debug)]
pub(crate) struct Finished {
    /// Exit status; `None` when a signal ended the program.
    pub(crate) code: Option<i32>,
    /// Captured standard output (empty unless capture was asked for).
    pub(crate) stdout: Vec<u8>,
}

/// Kills and reaps the child unless it was seen to end.
struct Reaper(Option<Child>);

impl Drop for Reaper {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Runs `command` to its end, for at most `limit`.
pub(crate) fn run_bounded(
    command: &mut Command,
    limit: Duration,
    capture: bool,
) -> Result<Finished, RunError> {
    command
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(if capture {
            Stdio::piped()
        } else {
            Stdio::null()
        });
    let mut child = command.spawn().map_err(|err| match err.kind() {
        io::ErrorKind::NotFound => RunError::NotFound,
        _ => RunError::Spawn,
    })?;
    let started = Instant::now();
    let reader = child.stdout.take().and_then(|mut stdout| {
        thread::Builder::new()
            .name("ourio-hermes-capture".to_owned())
            .spawn(move || {
                let mut kept = Vec::new();
                let _ = (&mut stdout).take(MAX_CAPTURE_BYTES).read_to_end(&mut kept);
                let _ = io::copy(&mut stdout, &mut io::sink());
                kept
            })
            .ok()
    });
    let mut reaper = Reaper(Some(child));
    loop {
        let status = match reaper.0.as_mut().map(Child::try_wait) {
            Some(Ok(status)) => status,
            Some(Err(_)) | None => return Err(RunError::Spawn),
        };
        if let Some(status) = status {
            reaper.0 = None;
            let stdout = reader
                .and_then(|handle| handle.join().ok())
                .unwrap_or_default();
            return Ok(Finished {
                code: status.code(),
                stdout,
            });
        }
        if started.elapsed() >= limit {
            // The reader thread is not joined: a grandchild may still hold
            // the pipe open. Dropping the handle detaches it.
            drop(reader);
            return Err(RunError::TimedOut);
        }
        thread::sleep(POLL);
    }
}
