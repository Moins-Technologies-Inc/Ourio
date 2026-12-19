//! The breadcrumb file is opened without following a symbolic link, also
//! when the link takes the place of a regular file after the check that
//! looks at the file first (`OUR-041`, review of Slice 1, mutant R3b).
//!
//! `lstat` before the open refuses a link that is already there. Only
//! `O_NOFOLLOW` on the open itself refuses one that appears in between. This
//! test swaps the breadcrumb between a regular file and a link in a tight
//! loop while it reads: with `O_NOFOLLOW` the link's target can never be
//! read, without it the target is read as soon as one swap falls between
//! the two system calls.

use std::fs;
use std::os::unix::fs::symlink;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use ourio_hermes::{HermesRecoveryError, ProfileName, TtyBreadcrumbResolver};
use tempfile::tempdir;

const DEVICE: &str = "/dev/pts/5";
const KEY: &str = "tty-dev-pts-5";
/// How long the reader races the swapper.
const RACE: Duration = Duration::from_secs(3);

fn crumb(session: &str) -> String {
    format!(r#"{{"session_id":"{session}","cwd":"/srv/test/w","ts":1}}"#)
}

#[test]
fn a_symbolic_link_swapped_in_after_the_check_is_never_followed() {
    let home = tempdir().expect("tempdir");
    let sessions = home.path().join("terminal-sessions");
    fs::create_dir_all(&sessions).expect("sessions dir");
    let outside = tempdir().expect("tempdir");
    let target = outside.path().join("elsewhere.json");
    fs::write(&target, crumb("ses_via_link")).expect("link target");
    let key = sessions.join(KEY);
    fs::write(&key, crumb("ses_direct")).expect("breadcrumb");

    let stop = Arc::new(AtomicBool::new(false));
    let swapper = {
        let stop = Arc::clone(&stop);
        let (sessions, key, target) = (sessions.clone(), key.clone(), target.clone());
        thread::spawn(move || {
            let regular = sessions.join(".swap-regular");
            let link = sessions.join(".swap-link");
            let mut swaps: u64 = 0;
            while !stop.load(Ordering::Relaxed) {
                fs::write(&regular, crumb("ses_direct")).expect("regular file");
                fs::rename(&regular, &key).expect("swap in the regular file");
                symlink(&target, &link).expect("link");
                fs::rename(&link, &key).expect("swap in the link");
                swaps += 1;
            }
            swaps
        })
    };

    let resolver = TtyBreadcrumbResolver::new(home.path(), DEVICE).expect("resolver");
    let default = ProfileName::default_profile();
    let (mut direct, mut refused, mut reads) = (0_u64, 0_u64, 0_u64);
    let mut followed = None;
    let end = Instant::now() + RACE;
    while Instant::now() < end && followed.is_none() {
        reads += 1;
        match resolver.read(&default) {
            Ok(Some(found)) if found.session_id.as_str() == "ses_direct" => direct += 1,
            Ok(Some(found)) => followed = Some(found.session_id.as_str().to_owned()),
            Err(HermesRecoveryError::SymlinkRejected { .. }) => refused += 1,
            // A half-written state is never visible (rename is atomic), but a
            // refusal for another reason would not be a followed link either.
            Ok(None) | Err(_) => {}
        }
    }
    stop.store(true, Ordering::Relaxed);
    let swaps = swapper.join().expect("swapper thread");

    assert_eq!(
        followed, None,
        "the link's target was read after {reads} reads and {swaps} swaps"
    );
    assert!(
        direct > 0 && refused > 0 && swaps > 100,
        "both states were read, so the race was really run: \
         {direct} direct, {refused} refused, {swaps} swaps"
    );
}
