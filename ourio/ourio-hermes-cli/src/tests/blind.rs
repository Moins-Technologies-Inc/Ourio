//! The watcher when a record of the breadcrumbs cannot be taken (review of
//! Slice 1, major 2): nothing is accepted from a home until one record of it
//! exists, so a stale breadcrumb is never registered, whatever fails.

use ourio_hermes::ProfileName;

use super::machine::{Call, FakeHost, Run, resume, spec};

fn work() -> ProfileName {
    ProfileName::new("work").expect("valid profile name")
}

#[test]
fn a_failed_start_record_does_not_let_a_stale_breadcrumb_be_registered() {
    // A breadcrumb from an earlier use of this terminal number lies in the
    // home. The start record cannot be taken, and a job follows at once
    // (a restored pane: the resume job starts with the shell).
    let mut host = FakeHost::at_prompt();
    host.write("default", "ses_stale", Some("/srv/old"));
    host.blind_records = 1;
    host.foreground(200);
    let mut run = Run::start(host, false, None);
    run.ticks(5);
    assert_eq!(run.calls(), [Call::Save], "the stale breadcrumb stays out");

    // Hermes writes its own breadcrumb later in the same job: a change
    // after a real record, so it is registered.
    run.host().write("default", "ses_fresh", Some("/srv/new"));
    run.ticks(1);
    assert_eq!(
        run.calls(),
        [
            Call::Save,
            resume("ses_fresh", "/srv/new", "default"),
            Call::Save
        ]
    );
}

#[test]
fn the_seed_of_a_restored_pane_is_registered_also_without_a_start_record() {
    // The seed comes from the pane's own saved command, not from a
    // breadcrumb: a start record that could not be taken says nothing
    // about it. Skipping it would drop the registration of a restored pane
    // at the first save.
    let mut host = FakeHost::at_prompt();
    host.write("default", "ses_stale", Some("/srv/old"));
    host.blind_records = 1;
    let seed = spec("ses_seed", "/srv/seed", "work");
    let mut run = Run::start(host, true, Some(seed));
    let expected = [resume("ses_seed", "/srv/seed", "work"), Call::Save];
    assert_eq!(run.calls(), expected, "the seed is registered, then saved");

    // The stale breadcrumb stays out all the same, at the prompt and in a job.
    run.ticks(2);
    run.host().foreground(200);
    run.ticks(3);
    assert_eq!(run.calls(), expected);
}

#[test]
fn with_a_start_record_the_same_stale_breadcrumb_is_not_registered_either() {
    // The control of the test above: nothing fails.
    let mut host = FakeHost::at_prompt();
    host.write("default", "ses_stale", Some("/srv/old"));
    host.foreground(200);
    let mut run = Run::start(host, false, None);
    run.ticks(5);
    assert_eq!(run.calls(), [Call::Save]);
}

#[test]
fn several_failed_records_in_a_row_register_nothing() {
    let mut host = FakeHost::at_prompt();
    host.write("default", "ses_stale", Some("/srv/old"));
    host.blind_records = 4; // the start record and three ticks
    host.foreground(200);
    let mut run = Run::start(host, false, None);
    run.ticks(8);
    assert_eq!(run.calls(), [Call::Save]);
}

#[test]
fn a_failed_idle_record_does_not_keep_an_older_record_alive() {
    let mut run = Run::start(FakeHost::at_prompt(), false, None);
    run.ticks(2);
    // A job shorter than a tick writes a breadcrumb and is gone. The idle
    // record of the next tick cannot be taken.
    run.host().write("default", "ses_missed", Some("/srv/old"));
    run.host().blind_records = 1;
    run.ticks(1);
    // The next job is not Hermes. Against the older record the breadcrumb
    // would look new; it must not be registered.
    run.host().foreground(300);
    run.ticks(4);
    assert_eq!(run.calls(), [Call::Save]);
}

#[test]
fn an_unreadable_profile_does_not_stop_the_other_homes() {
    // The home of `work` cannot be looked at, from the start on.
    let mut host = FakeHost::at_prompt();
    host.write("work", "ses_work_stale", Some("/srv/w"));
    host.unreadable.insert(work());
    let mut run = Run::start(host, false, None);
    run.ticks(2);

    // Hermes in the default profile is registered as always.
    run.host().foreground(200);
    run.host().write("default", "ses_root", Some("/srv/r"));
    run.ticks(1);
    let mut expected = vec![
        Call::Save,
        resume("ses_root", "/srv/r", "default"),
        Call::Save,
    ];
    assert_eq!(run.calls(), expected);

    // The home of `work` becomes readable while the job runs: what lies
    // there is old, although no record ever held it.
    run.host().unreadable.clear();
    run.ticks(3);
    assert_eq!(
        run.calls(),
        expected,
        "the stale breadcrumb of work stays out"
    );

    // A write into it after that is a real change.
    run.host().write("work", "ses_work_new", Some("/srv/w"));
    run.ticks(1);
    expected.extend([resume("ses_work_new", "/srv/w", "work"), Call::Save]);
    assert_eq!(run.calls(), expected);
}

#[test]
fn a_home_that_turns_unreadable_while_idle_is_unknown_for_the_next_job() {
    let mut host = FakeHost::at_prompt();
    host.write("work", "ses_a", Some("/srv/w"));
    let mut run = Run::start(host, false, None);
    run.ticks(2);
    // Idle ticks without a look at `work`; meanwhile a missed job rewrites it.
    run.host().unreadable.insert(work());
    run.ticks(2);
    run.host().write("work", "ses_missed", Some("/srv/w"));
    run.ticks(1);
    run.host().unreadable.clear();
    run.host().foreground(300);
    run.ticks(4);
    assert_eq!(
        run.calls(),
        [Call::Save],
        "nothing tells it from a stale one"
    );
}
