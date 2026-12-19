//! The log sink is opened without following a symbolic link, never waits
//! for a FIFO, and is a private regular file of the user also when the file
//! exists already (review of Slice 1, minor 9).
//!
//! Not tested here: the owner check of `open_sink` (a file of another user
//! is no sink). A test needs a file owned by a second user that this user
//! may open for appending, and creating one takes a second account or
//! privileges, which a test run has not got. The check is covered by review
//! only.

mod common;

use std::fs;
use std::io::{ErrorKind, Read};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt, symlink};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use common::{Sandbox, run};

/// A run that hits a fallback, which is logged at warn level.
fn warned(sandbox: &Sandbox, sink: &Path) {
    let bash = sandbox.install_shell("bash");
    let mut cmd = sandbox.helper();
    cmd.env("SHELL", &bash).env("OURIO_HERMES_LOG", sink).args([
        "resume",
        "--session",
        "not a valid id",
        "--cwd",
        "/",
    ]);
    assert!(run(&mut cmd).status.success());
}

fn mode_of(path: &Path) -> u32 {
    fs::metadata(path).expect("metadata").permissions().mode() & 0o7777
}

#[test]
fn an_existing_sink_with_an_open_mode_is_made_private_and_appended_to() {
    let sandbox = Sandbox::new();
    let sink = sandbox.fake_file("existing.log");
    fs::write(&sink, "earlier line\n").expect("existing file");
    fs::set_permissions(&sink, fs::Permissions::from_mode(0o664)).expect("chmod");

    warned(&sandbox, &sink);

    assert_eq!(
        mode_of(&sink),
        0o600,
        "the mode is enforced on an existing file"
    );
    let text = fs::read_to_string(&sink).expect("log");
    assert!(
        text.starts_with("earlier line\n"),
        "appended, not truncated: {text}"
    );
    assert!(text.contains("resume_fallback"), "{text}");
}

#[test]
fn a_new_sink_is_created_private() {
    let sandbox = Sandbox::new();
    let sink = sandbox.fake_file("new.log");
    warned(&sandbox, &sink);
    assert_eq!(mode_of(&sink), 0o600);
    assert!(
        fs::read_to_string(&sink)
            .expect("log")
            .contains("resume_fallback")
    );
}

#[test]
fn a_symbolic_link_is_no_sink_whether_its_target_exists_or_not() {
    let sandbox = Sandbox::new();
    // A link to an existing file: nothing is written through it.
    let target = sandbox.fake_file("target.log");
    fs::write(&target, "").expect("target");
    fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).expect("chmod");
    let link = sandbox.fake_file("link.log");
    symlink(&target, &link).expect("symlink");
    warned(&sandbox, &link);
    assert_eq!(fs::read_to_string(&target).expect("target"), "");
    assert_eq!(mode_of(&target), 0o644, "the target is not touched at all");

    // A dangling link: the target is not created through it.
    let missing = sandbox.fake_file("not-there.log");
    let dangling = sandbox.fake_file("dangling.log");
    symlink(&missing, &dangling).expect("symlink");
    warned(&sandbox, &dangling);
    assert!(!missing.exists(), "no file is created through a link");
}

#[test]
fn a_fifo_a_directory_and_a_device_are_no_sinks_and_never_block() {
    let sandbox = Sandbox::new();
    let fifo = sandbox.fake_file("sink.fifo");
    let made = Command::new("mkfifo").arg(&fifo).status().expect("mkfifo");
    assert!(made.success());
    let directory = sandbox.fake_file("sink.dir");
    fs::create_dir_all(&directory).expect("directory");

    for sink in [fifo.as_path(), directory.as_path(), Path::new("/dev/null")] {
        let started = Instant::now();
        warned(&sandbox, sink);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{} must not make the helper wait",
            sink.display()
        );
    }
    assert!(
        fs::read_dir(&directory).expect("list").next().is_none(),
        "nothing is created in a directory given as the sink"
    );

    // A FIFO that has a reader opens at once; it is refused all the same,
    // so nothing is written into it.
    let mut reader = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&fifo)
        .expect("hold the fifo open");
    warned(&sandbox, &fifo);
    let mut buffer = [0_u8; 64];
    match reader.read(&mut buffer) {
        Err(error) if error.kind() == ErrorKind::WouldBlock => {}
        other => panic!("something was written into the FIFO: {other:?}"),
    }
}
