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
//!
//! The race ends on an amount of work, not on a time: a fixed number of
//! swaps and of reads of each state. A loaded host only makes it take
//! longer. The deadline is there to end a race that cannot be run at all.

use std::fs;
use std::os::unix::fs::symlink;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use ourio_hermes::{HermesRecoveryError, ProfileName, TtyBreadcrumbResolver};
use tempfile::tempdir;

const DEVICE: &str = "/dev/pts/5";
const KEY: &str = "tty-dev-pts-5";
/// Swaps (one regular file and one link each) the race runs at least. With
/// `O_NOFOLLOW` taken out of the open, the link was followed after 4 to 737
/// swaps in ten runs on a loaded host.
const SWAPS: u64 = 10_000;
/// Reads of each state (the regular file read, the link refused) the race
/// sees at least.
const READS_PER_STATE: u64 = 2_000;
/// The race is given up after this time, whatever was seen. It takes a
/// second or two, also on a loaded host.
const DEADLINE: Duration = Duration::from_secs(60);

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
    let swaps = Arc::new(AtomicU64::new(0));
    let swapper = {
        let (stop, swaps) = (Arc::clone(&stop), Arc::clone(&swaps));
        let (sessions, key, target) = (sessions.clone(), key.clone(), target.clone());
        thread::spawn(move || {
            let regular = sessions.join(".swap-regular");
            let link = sessions.join(".swap-link");
            while !stop.load(Ordering::Relaxed) {
                fs::write(&regular, crumb("ses_direct")).expect("regular file");
                fs::rename(&regular, &key).expect("swap in the regular file");
                symlink(&target, &link).expect("link");
                fs::rename(&link, &key).expect("swap in the link");
                swaps.fetch_add(1, Ordering::Relaxed);
            }
        })
    };

    let resolver = TtyBreadcrumbResolver::new(home.path(), DEVICE).expect("resolver");
    let default = ProfileName::default_profile();
    let (mut direct, mut refused, mut reads) = (0_u64, 0_u64, 0_u64);
    let mut followed = None;
    let started = Instant::now();
    let raced = |direct: u64, refused: u64| {
        direct >= READS_PER_STATE
            && refused >= READS_PER_STATE
            && swaps.load(Ordering::Relaxed) >= SWAPS
    };
    while followed.is_none() && !raced(direct, refused) && started.elapsed() < DEADLINE {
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
    swapper.join().expect("swapper thread");
    let swaps = swaps.load(Ordering::Relaxed);
    let elapsed = started.elapsed();

    assert_eq!(
        followed, None,
        "the link's target was read after {reads} reads and {swaps} swaps"
    );
    assert!(
        raced(direct, refused),
        "the race was not run to its end within {DEADLINE:?} ({elapsed:?}): \
         {direct} direct and {refused} refused of {READS_PER_STATE} each, \
         {swaps} swaps of {SWAPS}"
    );
    // Shown with `--nocapture`: how much work the race was on this host.
    eprintln!(
        "raced {elapsed:?}: {reads} reads, {direct} direct, {refused} refused, \
         {swaps} swaps"
    );
}
