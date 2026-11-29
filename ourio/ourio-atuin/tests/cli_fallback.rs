//! Integration tests for safe `argv`-only `atuin search --format` CLI fallback (F9).

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::RwLock;
use std::time::Duration;

use ourio_atuin::cli_fallback::{CliAtuinFallback, CliFallbackConfig, CliHistoryEntry};
use ourio_atuin::error::AtuinError;
use tempfile::tempdir;

static STUB_IO_LOCK: RwLock<()> = RwLock::new(());

fn write_stub(dir: &Path, name: &str, script: &str) -> std::path::PathBuf {
    let _guard = STUB_IO_LOCK.write().expect("stub write lock");
    let path = dir.join(name);
    std::fs::write(&path, script).expect("write stub script");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))
        .expect("chmod 0700 stub");
    path
}

fn search_locked(
    fallback: &CliAtuinFallback,
    query: Option<&str>,
    cwd: Option<&str>,
    limit: usize,
) -> Result<Vec<CliHistoryEntry>, AtuinError> {
    let _guard = STUB_IO_LOCK.read().expect("stub read lock");
    fallback.search(query, cwd, limit)
}

#[test]
fn cli_fallback_parses_delimited_records_including_multiline_and_flag_like_queries() {
    let dir = tempdir().expect("tempdir");
    let stub = write_stub(
        dir.path(),
        "fake-atuin",
        "#!/bin/sh\n\
         # Verify argv contains '--' before a flag-like query.\n\
         saw_sep=0\n\
         saw_query=0\n\
         for arg in \"$@\"; do\n\
           if [ \"$saw_sep\" = \"1\" ] && [ \"$arg\" = \"--dangerous-flag\" ]; then\n\
             saw_query=1\n\
           fi\n\
           if [ \"$arg\" = \"--\" ]; then\n\
             saw_sep=1\n\
           fi\n\
         done\n\
         if [ \"$saw_query\" != \"1\" ]; then\n\
           exit 42\n\
         fi\n\
         printf '2026-11-29 12:00:00\\03712ms\\0370\\037/tmp/work\\037echo line1\\nline2\\036'\n\
         printf '2026-11-29 12:01:00\\0375ms\\0371\\037/tmp/work\\037git status --short\\036'\n",
    );

    let fallback = CliAtuinFallback::new(CliFallbackConfig {
        binary: stub,
        timeout: Duration::from_secs(5),
        max_stdout_bytes: 64 * 1024,
    });

    let rows = search_locked(&fallback, Some("--dangerous-flag"), Some("/tmp/work"), 10)
        .expect("fallback search must succeed");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].time, "2026-11-29 12:00:00");
    assert_eq!(rows[0].duration, "12ms");
    assert_eq!(rows[0].exit, Some(0));
    assert_eq!(rows[0].directory, "/tmp/work");
    assert_eq!(rows[0].command, "echo line1\nline2");
    assert_eq!(rows[1].exit, Some(1));
    assert_eq!(rows[1].command, "git status --short");

    let dbg = format!("{:?}", rows[0]);
    assert!(!dbg.contains("echo line1"));
    assert!(dbg.contains("<redacted>"));
}

#[test]
fn cli_fallback_enforces_timeout_and_kills_child() {
    let dir = tempdir().expect("tempdir");
    let stub = write_stub(dir.path(), "slow-atuin", "#!/bin/sh\nexec sleep 10\n");

    let fallback = CliAtuinFallback::new(CliFallbackConfig {
        binary: stub,
        timeout: Duration::from_millis(150),
        max_stdout_bytes: 64 * 1024,
    });

    let err = search_locked(&fallback, None, None, 10).expect_err("slow child must time out");
    assert!(matches!(err, AtuinError::CliFallback { .. }));
}

#[test]
fn cli_fallback_enforces_stdout_byte_limit() {
    let dir = tempdir().expect("tempdir");
    let stub = write_stub(
        dir.path(),
        "flood-atuin",
        "#!/bin/sh\nhead -c 65536 /dev/zero | tr '\\0' 'A'\n",
    );

    let fallback = CliAtuinFallback::new(CliFallbackConfig {
        binary: stub,
        timeout: Duration::from_secs(5),
        max_stdout_bytes: 1024,
    });

    let err =
        search_locked(&fallback, None, None, 10).expect_err("oversized stdout must be rejected");
    assert!(matches!(err, AtuinError::CliFallback { .. }));
}

#[test]
fn cli_fallback_surfaces_nonzero_exit_status() {
    let dir = tempdir().expect("tempdir");
    let stub = write_stub(dir.path(), "fail-atuin", "#!/bin/sh\nexit 7\n");

    let fallback = CliAtuinFallback::new(CliFallbackConfig {
        binary: stub,
        timeout: Duration::from_secs(5),
        max_stdout_bytes: 64 * 1024,
    });

    let err =
        search_locked(&fallback, Some("cargo"), None, 10).expect_err("non-zero exit must fail");
    assert!(matches!(err, AtuinError::CliFallback { .. }));
}

#[test]
fn cli_fallback_handles_duration_max_timeout_and_hyphen_prefixed_cwd() {
    let dir = tempdir().expect("tempdir");
    let stub = write_stub(
        dir.path(),
        "cwd-and-timeout-atuin",
        "#!/bin/sh\n\
         saw_cwd=0\n\
         for arg in \"$@\"; do\n\
           if [ \"$arg\" = \"--cwd\" ]; then\n\
             exit 41\n\
           fi\n\
           if [ \"$arg\" = \"--cwd=-hyphen-dir\" ]; then\n\
             saw_cwd=1\n\
           fi\n\
         done\n\
         if [ \"$saw_cwd\" != \"1\" ]; then\n\
           exit 42\n\
         fi\n\
         printf '2026-11-29 12:00:00\\0371ms\\0370\\037-hyphen-dir\\037echo ok\\036'\n",
    );

    let fallback = CliAtuinFallback::new(CliFallbackConfig {
        binary: stub,
        timeout: Duration::MAX,
        max_stdout_bytes: 64 * 1024,
    });

    let rows = search_locked(&fallback, None, Some("-hyphen-dir"), 10)
        .expect("Duration::MAX and hyphen-prefixed cwd must succeed without panicking");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].directory, "-hyphen-dir");
    assert_eq!(rows[0].command, "echo ok");
}

#[test]
fn cli_fallback_retries_transient_executable_file_busy() {
    let dir = tempdir().expect("tempdir");
    let stub = write_stub(
        dir.path(),
        "busy-atuin",
        "#!/bin/sh\nprintf '2026-11-29 12:00:00\\0371ms\\0370\\037/tmp/work\\037echo ok\\036'\n",
    );

    // Hold the write lock while keeping a writable FD open so sibling tests never fork mid-test.
    let _guard = STUB_IO_LOCK.write().expect("stub write lock");

    // Hold a writable file descriptor open briefly so the first `execve` hits `ETXTBSY`.
    let writer = std::fs::OpenOptions::new()
        .write(true)
        .open(&stub)
        .expect("open stub for write to induce ETXTBSY");
    let releaser = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(25));
        drop(writer);
    });

    let fallback = CliAtuinFallback::new(CliFallbackConfig {
        binary: stub,
        timeout: Duration::from_secs(5),
        max_stdout_bytes: 64 * 1024,
    });

    let rows = fallback
        .search(None, None, 10)
        .expect("transient ETXTBSY must be retried until the writer closes");
    releaser.join().expect("releaser thread must finish");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].command, "echo ok");
}
