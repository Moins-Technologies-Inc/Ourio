//! The watcher's real outside world: `/proc`, the Hermes home (read-only)
//! and Zellij.

use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use ourio_hermes::{
    BreadcrumbSnapshot, ProfileName, TtyBreadcrumb, TtyBreadcrumbResolver,
};

use crate::logging::Reason;
use crate::procfs::{ShellProbe, cwd_of, group_has_members};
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

    fn group_has_members(&mut self, group: i32) -> bool {
        group_has_members(&self.proc_root, group)
    }

    fn shell_cwd(&mut self) -> Option<PathBuf> {
        cwd_of(&self.proc_root, self.shell_pid)
    }

    fn snapshot(&mut self) -> Option<BreadcrumbSnapshot> {
        self.resolver.snapshot().ok()
    }

    fn read(&mut self, profile: &ProfileName) -> Result<Option<TtyBreadcrumb>, Reason> {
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
