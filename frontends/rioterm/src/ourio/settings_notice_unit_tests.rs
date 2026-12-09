//! The banner truth table: every combination of conditions and its exact
//! text, the size budget, and the state transitions (OUR-037, round 4).

use ourio_host::ourio_settings_adapter::{schema, OurioSettings, SettingsError};

use super::*;

const STOPPED: &str = "Live settings reload stopped (config directory removed)";
const NO_WATCH: &str = "Live settings reload unavailable (directory watch failed)";
const WATCH_LIMIT: &str = "Live settings reload unavailable (watcher limit reached)";

fn rejection(key: Option<&str>, code: &str) -> Rejection {
    Rejection {
        key: key.map(str::to_owned),
        code: code.to_owned(),
    }
}

fn state(
    watch: Option<WatchCondition>,
    rejection: Option<Rejection>,
    defaults_in_force: bool,
    file_removed: bool,
    elevated_count: usize,
) -> NoticeState {
    NoticeState {
        watch,
        rejection,
        defaults_in_force,
        file_removed,
        elevated_count,
        ..NoticeState::default()
    }
}

fn text(state: &NoticeState) -> String {
    state.text().unwrap_or_else(|| "<none>".to_owned())
}

#[test]
fn nothing_true_shows_nothing() {
    assert_eq!(NoticeState::default().text(), None);
    // `defaults_in_force` alone is not a condition.
    assert_eq!(state(None, None, true, false, 0).text(), None);
}

#[test]
fn each_condition_alone_has_its_exact_text() {
    let parse = rejection(None, "settings_parse");
    let range = rejection(
        Some("terminal.ourio.ui.sidebar_width_px"),
        "ui_sidebar_width_out_of_range",
    );
    let unsafe_path = rejection(None, "settings_path_unsafe");
    let stopped = Some(WatchCondition::Stopped);
    let no_watch = Some(WatchCondition::Unavailable { watch_limit: false });
    let limit = Some(WatchCondition::Unavailable { watch_limit: true });

    for (case, expected) in [
        (state(stopped, None, false, false, 0), format!("{STOPPED}.")),
        (state(no_watch, None, false, false, 0), format!("{NO_WATCH}.")),
        (state(limit, None, false, false, 0), format!("{WATCH_LIMIT}.")),
        (
            state(None, Some(parse.clone()), false, false, 0),
            "Ourio settings reload rejected: settings_parse (kept previous settings).".to_owned(),
        ),
        (
            state(None, Some(parse), true, false, 0),
            "Ourio settings file rejected: settings_parse (using defaults).".to_owned(),
        ),
        (
            state(None, Some(range.clone()), false, false, 0),
            "Ourio settings reload rejected: terminal.ourio.ui.sidebar_width_px ui_sidebar_width_out_of_range (kept previous settings).".to_owned(),
        ),
        (
            state(None, Some(range), true, false, 0),
            "Ourio settings file rejected: terminal.ourio.ui.sidebar_width_px ui_sidebar_width_out_of_range (using defaults).".to_owned(),
        ),
        (
            state(None, Some(unsafe_path.clone()), false, false, 0),
            "Refusing symlinked or non-regular Ourio settings path.".to_owned(),
        ),
        (
            state(None, Some(unsafe_path), true, false, 0),
            "Refusing symlinked or non-regular Ourio settings path.".to_owned(),
        ),
        (
            state(None, None, false, true, 0),
            "Ourio settings file removed; using defaults.".to_owned(),
        ),
        (
            state(None, None, false, false, 1),
            "Ourio settings: 1 elevated key(s) off safe defaults (names in the log).".to_owned(),
        ),
        (
            state(None, None, false, false, 12),
            "Ourio settings: 12 elevated key(s) off safe defaults (names in the log).".to_owned(),
        ),
    ] {
        assert_eq!(text(&case), expected, "{case:?}");
    }
}

#[test]
fn the_primary_text_is_the_first_of_watch_rejection_removed_elevated() {
    let parse = rejection(None, "settings_parse");
    let stopped = Some(WatchCondition::Stopped);
    let all = state(stopped, Some(parse.clone()), false, true, 2);
    assert!(text(&all).starts_with(STOPPED));

    let no_watch = NoticeState {
        watch: None,
        ..all.clone()
    };
    assert!(text(&no_watch).starts_with("Ourio settings reload rejected: settings_parse"));

    let no_rejection = NoticeState {
        rejection: None,
        ..no_watch
    };
    assert!(
        text(&no_rejection).starts_with("Ourio settings file removed; using defaults")
    );

    let not_removed = NoticeState {
        file_removed: false,
        ..no_rejection
    };
    assert!(text(&not_removed).starts_with("Ourio settings: 2 elevated key(s)"));

    let nothing = NoticeState {
        elevated_count: 0,
        ..not_removed
    };
    assert_eq!(nothing.text(), None);
}

#[test]
fn combined_lines_append_the_rejection_and_the_elevated_count() {
    let parse = rejection(None, "settings_parse");
    let range = rejection(
        Some("terminal.ourio.ui.sidebar_width_px"),
        "ui_sidebar_width_out_of_range",
    );
    let unsafe_path = rejection(None, "settings_path_unsafe");
    let stopped = Some(WatchCondition::Stopped);
    let no_watch = Some(WatchCondition::Unavailable { watch_limit: false });

    for (case, expected) in [
        // watch + rejection: the rejection in short form, with no claim about
        // which settings are in force.
        (
            state(stopped, Some(parse.clone()), false, false, 0),
            format!("{STOPPED}; last file rejected: settings_parse."),
        ),
        (
            state(no_watch, Some(range.clone()), true, false, 0),
            format!("{NO_WATCH}; last file rejected: terminal.ourio.ui.sidebar_width_px ui_sidebar_width_out_of_range."),
        ),
        (
            state(stopped, Some(unsafe_path), false, false, 0),
            format!("{STOPPED}; last file rejected: settings_path_unsafe."),
        ),
        // watch + elevated.
        (
            state(stopped, None, false, false, 3),
            format!("{STOPPED}; 3 elevated key(s) off safe defaults."),
        ),
        // watch + rejection + elevated.
        (
            state(stopped, Some(parse.clone()), false, false, 1),
            format!("{STOPPED}; last file rejected: settings_parse; 1 elevated key(s) off safe defaults."),
        ),
        // rejection + elevated.
        (
            state(None, Some(parse.clone()), false, false, 2),
            "Ourio settings reload rejected: settings_parse (kept previous settings); 2 elevated key(s) off safe defaults.".to_owned(),
        ),
        (
            state(None, Some(range), true, false, 2),
            "Ourio settings file rejected: terminal.ourio.ui.sidebar_width_px ui_sidebar_width_out_of_range (using defaults); 2 elevated key(s) off safe defaults.".to_owned(),
        ),
        // removed + elevated (elevated keys stored for the next session).
        (
            state(None, None, false, true, 1),
            "Ourio settings file removed; using defaults; 1 elevated key(s) off safe defaults.".to_owned(),
        ),
        // A removed file is not appended to a watch or rejection primary.
        (
            state(stopped, None, false, true, 0),
            format!("{STOPPED}."),
        ),
        (
            state(None, Some(parse), false, true, 0),
            "Ourio settings reload rejected: settings_parse (kept previous settings).".to_owned(),
        ),
    ] {
        assert_eq!(text(&case), expected, "{case:?}");
    }
}

#[test]
fn using_defaults_follows_defaults_in_force_and_ends_at_the_first_load() {
    let err = SettingsError::FileParse { line: 1, column: 1 };
    let mut state = NoticeState::at_startup(Some(Rejection::of(&err)), true, None);
    assert!(state.defaults_in_force);
    assert_eq!(
        text(&state),
        "Ourio settings file rejected: settings_parse (using defaults)."
    );

    // Another failure, of any code: the defaults are still in force.
    state.reject(&SettingsError::TooLarge);
    assert_eq!(
        text(&state),
        "Ourio settings file rejected: settings_file_too_large (using defaults)."
    );
    state.reject(&SettingsError::UnsafePath);
    assert_eq!(
        text(&state),
        "Refusing symlinked or non-regular Ourio settings path."
    );
    assert!(state.defaults_in_force);

    state.loaded(true, true, 0);
    assert!(!state.defaults_in_force);
    assert_eq!(state.text(), None);

    state.reject(&SettingsError::TooLarge);
    assert_eq!(
        text(&state),
        "Ourio settings reload rejected: settings_file_too_large (kept previous settings)."
    );

    // A start-up without a rejection never claims defaults.
    let state = NoticeState::at_startup(None, true, None);
    assert!(!state.defaults_in_force);
    assert_eq!(state.text(), None);

    // No file at start-up: defaults are in force, which alone shows nothing,
    // until a load finds and accepts a file. A load that finds none keeps it.
    let mut state = NoticeState::at_startup(None, false, None);
    assert!(state.defaults_in_force);
    assert_eq!(state.text(), None);
    state.loaded(false, false, 0);
    assert!(state.defaults_in_force);
    state.loaded(false, true, 0);
    assert!(!state.defaults_in_force);
    state.loaded(true, false, 0);
    assert!(!state.defaults_in_force, "it never comes back");
}

#[test]
fn at_startup_counts_elevated_keys_of_the_settings_in_force() {
    let mut settings = OurioSettings::default();
    assert_eq!(
        NoticeState::at_startup(None, true, Some(&settings)).elevated_count,
        0
    );
    settings.terminal.ourio.zellij.osc52_read = true;
    settings.terminal.ourio.atuin.secrets_filter = false;
    settings.terminal.ourio.ui.sidebar_width_px = 300;
    let state = NoticeState::at_startup(None, true, Some(&settings));
    assert_eq!(state.elevated_count, 2);
    assert_eq!(
        text(&state),
        "Ourio settings: 2 elevated key(s) off safe defaults (names in the log)."
    );
}

#[test]
fn loaded_clears_the_rejection_and_tracks_removal_by_transition() {
    let mut state = NoticeState {
        rejection: Some(rejection(None, "settings_parse")),
        ..NoticeState::default()
    };
    state.loaded(false, false, 0);
    assert_eq!(state.text(), None, "absent before and after: nothing");

    state.loaded(true, false, 0);
    assert!(state.file_removed);
    state.loaded(false, false, 0);
    assert!(state.file_removed, "still absent");
    state.loaded(false, true, 3);
    assert!(!state.file_removed);
    assert_eq!(state.elevated_count, 3);
    state.loaded(true, true, 0);
    assert_eq!(state.text(), None);
}

#[test]
fn rejection_of_keeps_the_schema_key_and_the_code_only() {
    assert_eq!(
        Rejection::of(&SettingsError::UnsafePath),
        rejection(None, "settings_path_unsafe")
    );
    assert_eq!(
        Rejection::of(&SettingsError::InvalidUtf8),
        rejection(None, "settings_invalid_utf8")
    );
}

/// The longest line any state can produce: the longest schema key with the
/// longest error code, as a primary rejection and appended to a watch.
#[test]
fn the_longest_combination_fits_the_budget_and_keeps_what_matters() {
    let keys: Vec<String> = schema().settings.into_iter().map(|d| d.key).collect();
    let longest_key = keys.iter().max_by_key(|key| key.len()).expect("keys");
    assert!(longest_key.len() >= 51);
    // Longer than every code the adapter defines (the longest has 42).
    let long_code = "atuin_sync_address_unused_under_local_only";
    let worst = rejection(Some(longest_key), long_code);
    let elevated = keys.len();
    let tail = format!("; {elevated} elevated key(s) off safe defaults.");

    for defaults_in_force in [false, true] {
        let line = text(&state(
            None,
            Some(worst.clone()),
            defaults_in_force,
            false,
            elevated,
        ));
        assert!(
            line.chars().count() <= NOTICE_MAX_CHARS,
            "a primary rejection with the elevated count is never cut: {}",
            line.chars().count()
        );
        assert!(line.contains(&format!("{longest_key} {long_code} (")));
        assert!(line.ends_with(&tail));
        assert!(!line.contains('…'));
    }

    // Watch + rejection + elevated is the one line that can exceed the
    // budget: the short rejection is cut, the primary text and the count stay.
    let line = text(&state(
        Some(WatchCondition::Unavailable { watch_limit: false }),
        Some(worst),
        true,
        true,
        elevated,
    ));
    assert_eq!(line.chars().count(), NOTICE_MAX_CHARS);
    assert!(line.starts_with(&format!("{NO_WATCH}; last file rejected: {longest_key} ")));
    assert!(line.ends_with(&format!("…{tail}")));
}

#[test]
fn fit_notice_cuts_the_head_and_keeps_the_elevated_count() {
    assert_eq!(fit_notice("short.", 6), "short.");
    assert_eq!(fit_notice("short.", 200), "short.");
    assert_eq!(fit_notice("abcdefgh.", 5), "abcd…");
    assert_eq!(fit_notice("abc", 0), "…");

    let line = "Primary text here; last file rejected: some_code; 7 elevated key(s) off safe defaults.";
    let tail = "; 7 elevated key(s) off safe defaults.";
    assert_eq!(fit_notice(line, line.chars().count()), line);
    let fitted = fit_notice(line, 60);
    assert_eq!(fitted.chars().count(), 60);
    assert_eq!(fitted, format!("Primary text here; la…{tail}"));
    // Too small for anything but the count: the count still survives.
    assert_eq!(fit_notice(line, 10), format!("…{tail}"));

    // A "; " that does not introduce the elevated count is not special.
    let removed = "Ourio settings file removed; using defaults.";
    assert_eq!(fit_notice(removed, 20), "Ourio settings file…");
    // Multi-byte text is cut on character boundaries.
    assert_eq!(fit_notice("ééééé", 3), "éé…");
}

// Q1: a file writable by others -----------------------------------------

#[test]
fn writable_by_others_names_the_file_and_is_the_last_primary_text() {
    use ourio_host::ourio_settings_adapter::WritableByOthers;

    let flags = |settings, stack| WritableByOthers { settings, stack };
    let writable = |base: NoticeState, which| NoticeState {
        writable_by_others: which,
        ..base
    };
    for (which, expected) in [
        (
            flags(true, false),
            "Ourio settings.toml is writable by other users.",
        ),
        (
            flags(false, true),
            "Ourio stack.toml is writable by other users.",
        ),
        (
            flags(true, true),
            "Ourio settings.toml and stack.toml are writable by other users.",
        ),
    ] {
        assert_eq!(text(&writable(NoticeState::default(), which)), expected);
    }
    assert_eq!(
        writable(NoticeState::default(), flags(false, false)).text(),
        None
    );

    // Under every other condition the line is exactly what it is without it.
    let parse = rejection(None, "settings_parse");
    for base in [
        state(Some(WatchCondition::Stopped), None, false, false, 0),
        state(None, Some(parse.clone()), false, false, 0),
        state(None, Some(parse), true, false, 2),
        state(None, None, false, true, 0),
        state(None, None, false, false, 1),
        state(None, None, false, true, 3),
    ] {
        let line = text(&base);
        assert_ne!(line, "<none>");
        assert_eq!(text(&writable(base, flags(true, true))), line);
        assert!(!line.contains("writable"));
    }
}

// B2: the two refusal causes -----------------------------------------------

#[test]
fn each_refusal_cause_has_its_own_code_and_text() {
    const SYMLINK: &str = "Refusing symlinked or non-regular Ourio settings path.";
    const OWNER: &str =
        "Refusing Ourio settings path: wrong owner, or directory writable by others.";

    let unsafe_path = Rejection::of(&SettingsError::UnsafePath);
    let owner_or_mode = Rejection::of(&SettingsError::OwnerOrMode);
    assert_eq!(unsafe_path, rejection(None, "settings_path_unsafe"));
    assert_eq!(
        owner_or_mode,
        rejection(None, "settings_path_owner_or_mode")
    );

    // No "(using defaults)" or "(kept previous settings)" for either.
    for defaults_in_force in [false, true] {
        assert_eq!(
            text(&state(
                None,
                Some(unsafe_path.clone()),
                defaults_in_force,
                false,
                0
            )),
            SYMLINK
        );
        assert_eq!(
            text(&state(
                None,
                Some(owner_or_mode.clone()),
                defaults_in_force,
                false,
                0
            )),
            OWNER
        );
    }
    // Ranked as a rejection: after a watch text in short form, and with the
    // elevated count appended.
    assert_eq!(
        text(&state(
            Some(WatchCondition::Stopped),
            Some(owner_or_mode.clone()),
            false,
            false,
            0
        )),
        format!("{STOPPED}; last file rejected: settings_path_owner_or_mode.")
    );
    assert_eq!(
        text(&state(None, Some(owner_or_mode), false, false, 2)),
        "Refusing Ourio settings path: wrong owner, or directory writable by others; 2 elevated key(s) off safe defaults."
    );
}

// Q4: dismissal ------------------------------------------------------------

#[test]
fn dismiss_hides_the_current_text_and_leaves_the_conditions_alone() {
    let mut notices = state(None, None, false, false, 1);
    let line = notices.text();
    assert_eq!(notices.visible_text(), line);

    let before = notices.clone();
    assert!(notices.dismiss());
    assert_eq!(notices.visible_text(), None);
    assert_eq!(notices.visible_text(), None, "stays hidden");
    assert_eq!(notices.text(), line, "the full line is still derived");
    assert_eq!(
        NoticeState {
            dismissed: None,
            ..notices.clone()
        },
        before,
        "nothing but the dismissal changed"
    );
    assert!(!notices.dismiss(), "already hidden");
}

#[test]
fn a_changed_text_ends_the_dismissal() {
    let mut notices = state(None, None, false, false, 1);
    assert!(notices.dismiss());
    assert_eq!(notices.visible_text(), None);

    // A changed count.
    notices.elevated_count = 2;
    let two = notices.text();
    assert_eq!(notices.visible_text(), two);
    assert_eq!(notices.dismissed, None);

    // Back to the dismissed text after another one: shown again.
    notices.elevated_count = 1;
    assert!(notices.visible_text().is_some());

    // A new condition on top of a dismissed line.
    assert!(notices.dismiss());
    notices.file_removed = true;
    assert_eq!(
        notices.visible_text().as_deref(),
        Some("Ourio settings file removed; using defaults; 1 elevated key(s) off safe defaults.")
    );

    // Nothing true: nothing to dismiss, and the dismissal does not linger.
    assert!(notices.dismiss());
    notices.file_removed = false;
    notices.elevated_count = 0;
    assert_eq!(notices.visible_text(), None);
    assert_eq!(notices.dismissed, None);
    assert!(!notices.dismiss());
}

#[test]
fn a_refused_save_clears_dismissal_even_for_the_same_rejection() {
    let mut notices = NoticeState::default();
    let first_err = SettingsError::FileParse { line: 1, column: 1 };
    notices.reject(&first_err);
    let expected = notices.text();
    assert!(expected.is_some());
    assert_eq!(notices.visible_text(), expected);

    assert!(notices.dismiss());
    assert_eq!(notices.visible_text(), None);

    // A second refusal with the exact same error code and rendered text clears dismissal.
    let second_err = SettingsError::FileParse { line: 2, column: 1 };
    notices.reject(&second_err);
    assert_eq!(notices.dismissed, None);
    assert_eq!(notices.visible_text(), expected);
}
