//! The watcher's real outside world: `/proc`, the Hermes home (read-only)
//! and Zellij.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use ourio_hermes::{
    BreadcrumbSnapshot, ProfileName, TtyBreadcrumb, TtyBreadcrumbResolver,
};

use crate::logging::Reason;
use crate::procfs::{ShellProbe, cwd_of, live_groups};
use crate::zellij::Zellij;

use super::machine::{Host, ShellView};

/// Reads the shell through `/proc`, the breadcrumbs through the hardened
/// resolver, and writes only through `zellij action`.
pub(crate) struct ProcessHost {
    probe: ShellProbe,
    proc_root: PathBuf,
    shell_pid: u32,
    resolver: TtyBreadcrumbResolver,
    zellij: Zellij,
    pane: String,
    /// What the last record could not look at: `(homes, profile list)`.
    /// An event is logged when this changes, not at every tick.
    unreadable: (usize, bool),
}

impl ProcessHost {
    /// Binds a host to one shell, one terminal and one pane.
    pub(crate) fn new(
        probe: ShellProbe,
        proc_root: PathBuf,
        shell_pid: u32,
        resolver: TtyBreadcrumbResolver,
        zellij: Zellij,
        pane: String,
    ) -> Self {
        Self {
            probe,
            proc_root,
            shell_pid,
            resolver,
            zellij,
            pane,
            unreadable: (0, false),
        }
    }

    /// Says once that homes cannot be looked at, and once that all can be
    /// again: a count and a reason word, never a path or a profile name.
    fn report_unreadable(&mut self, snapshot: &BreadcrumbSnapshot) {
        let unlisted = snapshot.profiles_unlisted();
        let now = (snapshot.unreadable_count(), unlisted);
        if now == self.unreadable {
            return;
        }
        self.unreadable = now;
        if snapshot.is_complete() {
            tracing::info!(pane_id = %self.pane, "snapshot_complete");
        } else {
            let reason = if unlisted {
                Reason::ProfilesUnlisted
            } else {
                Reason::HomeUnreadable
            };
            tracing::warn!(
                pane_id = %self.pane,
                reason = reason.as_str(),
                count = now.0,
                "snapshot_incomplete"
            );
        }
    }
}

impl Host for ProcessHost {
    fn shell(&mut self) -> Option<ShellView> {
        self.probe.read().map(|stat| ShellView {
            group: stat.group,
            foreground: stat.foreground,
            parent: stat.parent,
        })
    }

    fn live_groups(&mut self) -> Option<BTreeSet<i32>> {
        live_groups(&self.proc_root)
    }

    fn shell_cwd(&mut self) -> Option<PathBuf> {
        cwd_of(&self.proc_root, self.shell_pid)
    }

    fn snapshot(&mut self) -> BreadcrumbSnapshot {
        // One unreadable home must not hide the others: it is marked in the
        // record, and the watcher accepts nothing from it until it was seen.
        let snapshot = self.resolver.snapshot_readable();
        self.report_unreadable(&snapshot);
        snapshot
    }

    fn read(&mut self, profile: &ProfileName) -> Result<Option<TtyBreadcrumb>, Reason> {
        // Only the reason word leaves this function. The library's error
        // text names the breadcrumb file (malformed JSON, a symbolic link,
        // a file that is not regular or too large) and is dropped here,
        // never logged.
        self.resolver.read(profile).map_err(|err| Reason::of(&err))
    }

    fn register(&mut self, cwd: &Path, argv: &[String]) -> Result<(), Reason> {
        self.zellij
            .run(&self.zellij.set_command_args(&self.pane, cwd, argv))
    }

    fn clear(&mut self) -> Result<(), Reason> {
        self.zellij.run(&self.zellij.clear_args(&self.pane))
    }

    fn save(&mut self) -> Result<(), Reason> {
        self.zellij.run(&self.zellij.save_args())
    }

    fn pause(&mut self, wait: Duration) {
        thread::sleep(wait);
    }
}
