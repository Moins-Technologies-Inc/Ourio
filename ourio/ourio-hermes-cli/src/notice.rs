//! The one line a user sees when a Hermes session cannot resume.

use std::io::Write;
use std::path::Path;

/// Builds the notice for a shell opened in `dir`. Control characters in the
/// directory name are shown as `?`, so the line stays one line and cannot
/// carry an escape sequence to the terminal.
pub(crate) fn notice_line(dir: &Path) -> String {
    let shown: String = dir
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .collect();
    format!("Hermes session could not resume; opened a shell in {shown}.")
}

/// Prints the notice to the pane (standard error). A failed write is
/// ignored: the shell must start anyway.
pub(crate) fn print_notice(dir: &Path) {
    let mut out = std::io::stderr().lock();
    let _ = writeln!(out, "{}", notice_line(dir));
    let _ = out.flush();
}
