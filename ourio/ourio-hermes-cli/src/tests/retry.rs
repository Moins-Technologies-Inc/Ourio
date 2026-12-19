//! The retry setting (review of Slice 1, minor 8), the wake-up counter (plan
//! section 7) and where the Hermes home comes from.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use crate::env::{Env, RetryPolicy, retry_policy};
use crate::watch::machine::Settings;
use crate::watch::{HermesHome, hermes_home};

use super::machine::{Call, FakeHost, Run, resume, settings};

fn env(pairs: &[(&str, &str)]) -> Env {
    Env::from_map(
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect::<HashMap<_, _>>(),
    )
}

fn policy(retries: u32, pause_ms: u64) -> RetryPolicy {
    RetryPolicy {
        retries,
        pause: Duration::from_millis(pause_ms),
    }
}

#[test]
fn the_retry_policy_comes_from_the_environment_within_its_bounds() {
    // The defaults are the values the helper had before the setting existed.
    assert_eq!(RetryPolicy::default(), policy(2, 200));
    assert_eq!(retry_policy(&env(&[])), policy(2, 200));

    let count = |value: &str| retry_policy(&env(&[("OURIO_HERMES_RETRY_COUNT", value)]));
    assert_eq!(count("0"), policy(0, 200));
    assert_eq!(count("5"), policy(5, 200));
    for outside in ["6", "99", "-1", "", " 1", "1 ", "+1", "two", "1.5", "0x2"] {
        assert_eq!(count(outside), policy(2, 200), "{outside:?}");
    }

    let pause =
        |value: &str| retry_policy(&env(&[("OURIO_HERMES_RETRY_PAUSE_MS", value)]));
    assert_eq!(pause("0"), policy(2, 0));
    assert_eq!(pause("2000"), policy(2, 2000));
    for outside in ["2001", "100000", "-5", "", "fast", "1e3"] {
        assert_eq!(pause(outside), policy(2, 200), "{outside:?}");
    }

    assert_eq!(
        retry_policy(&env(&[
            ("OURIO_HERMES_RETRY_COUNT", "4"),
            ("OURIO_HERMES_RETRY_PAUSE_MS", "50"),
        ])),
        policy(4, 50)
    );
}

fn with_policy(retry: RetryPolicy) -> Settings {
    Settings {
        retry,
        ..settings(false)
    }
}

#[test]
fn a_failing_registration_is_tried_once_plus_the_configured_repetitions() {
    for retries in [0_u32, 1, 5] {
        let mut run = Run::with(
            FakeHost::at_prompt(),
            with_policy(policy(retries, 70)),
            None,
        );
        run.host().foreground(200);
        run.host().fail(100);
        run.host().write("default", "ses_a", Some("/srv/a"));
        run.ticks(3);
        let attempts = usize::try_from(retries).expect("small") + 1;
        let mut expected = vec![Call::Save];
        expected.extend(vec![resume("ses_a", "/srv/a", "default"); attempts]);
        assert_eq!(run.calls(), expected, "{retries} repetitions");
        assert_eq!(
            run.host().pauses,
            vec![Duration::from_millis(70); attempts - 1],
            "the configured pause before each repetition"
        );
    }
}

#[test]
fn the_clear_and_the_save_are_repeated_under_the_same_policy() {
    // A failing save at the start: one attempt plus three repetitions.
    let mut host = FakeHost::at_prompt();
    host.fail(100);
    let mut run = Run::with(host, with_policy(policy(3, 10)), None);
    assert_eq!(run.calls(), vec![Call::Save; 4]);
    assert_eq!(run.host().pauses.len(), 3);

    // A failing clear after a deliberate quit: the same.
    let mut run = Run::with(FakeHost::at_prompt(), with_policy(policy(3, 10)), None);
    run.host().foreground(200);
    run.host().write("default", "ses_a", Some("/srv/a"));
    run.ticks(1);
    run.host().job_ends(200);
    run.host().fail(100);
    run.ticks(5);
    let clears = run
        .calls()
        .iter()
        .filter(|call| **call == Call::Clear)
        .count();
    assert_eq!(clears, 4, "tried once, repeated three times, then given up");
}

#[test]
fn every_tick_counts_as_one_wake_up() {
    let mut run = Run::start(FakeHost::at_prompt(), false, None);
    assert_eq!(run.machine.wake_ups(), 0);
    run.ticks(25);
    assert_eq!(run.machine.wake_ups(), 25);
    // Also the ticks of a job and of the grace period.
    run.host().foreground(200);
    run.ticks(3);
    run.host().job_ends(200);
    run.ticks(2);
    assert_eq!(run.machine.wake_ups(), 30);
}

#[test]
fn the_hermes_home_is_the_configured_one_or_the_default_under_home() {
    let configured = |value: &str| {
        hermes_home(&env(&[("HERMES_HOME", value), ("HOME", "/srv/test/user")]))
    };
    assert_eq!(
        configured("/srv/test/hermes"),
        Some(HermesHome::Configured(PathBuf::from("/srv/test/hermes")))
    );
    assert_eq!(
        configured("  /srv/test/profiles/work \t"),
        Some(HermesHome::Configured(PathBuf::from(
            "/srv/test/profiles/work"
        ))),
        "surrounding white space is removed, as Hermes does"
    );
    // Empty or blank means not set: the default under HOME, which is a root
    // whatever its path looks like.
    for unset in ["", "   "] {
        assert_eq!(
            configured(unset),
            Some(HermesHome::Default(PathBuf::from("/srv/test/user/.hermes"))),
            "{unset:?}"
        );
    }
    assert_eq!(
        hermes_home(&env(&[("HOME", "/srv/test/profiles")])),
        Some(HermesHome::Default(PathBuf::from(
            "/srv/test/profiles/.hermes"
        )))
    );
    assert_eq!(hermes_home(&env(&[])), None);
    assert_eq!(hermes_home(&env(&[("HOME", "")])), None);
}
