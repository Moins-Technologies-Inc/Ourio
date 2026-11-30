//! Integration tests for canonical KeyChord parsing, Zellij KDL parsing, and conflict detection.

use ourio_a11y_keymap::kdl_parser::{KdlError, MAX_KDL_BYTES, parse_zellij_keybinds};
use ourio_a11y_keymap::keymap::{
    BindingScope, ConflictKind, ConflictSeverity, HintKind, KeyChord, KeyCode, KeyParseError,
    ModifierSet, OurioBinding, ZellijKeybinds, ZellijMode, detect_conflicts,
};
use std::error::Error;

#[test]
fn keychord_parses_ourio_and_zellij_syntax_with_modifier_order_invariance() {
    let a = KeyChord::parse_ourio("Ctrl+Shift+T").expect("parse Ctrl+Shift+T");
    let b = KeyChord::parse_ourio("shift+ctrl+t").expect("parse shift+ctrl+t");
    let c = KeyChord::parse_zellij("Ctrl Shift t").expect("parse Zellij Ctrl Shift t");
    let d = KeyChord::parse_zellij("Shift Ctrl T").expect("parse Zellij Shift Ctrl T");
    let e = KeyChord::parse_zellij("Ctrl T").expect("parse Zellij uppercase Ctrl T as Shift");

    assert_eq!(a, b);
    assert_eq!(b, c);
    assert_eq!(c, d);
    assert_eq!(d, e);
    assert_eq!(
        a,
        KeyChord {
            modifiers: ModifierSet {
                ctrl: true,
                alt: false,
                shift: true,
                super_key: false,
            },
            key: KeyCode::Char('t'),
        }
    );

    let super_one = KeyChord::parse_ourio("Super+1").expect("Super+1");
    assert!(super_one.modifiers.super_key);
    assert_eq!(super_one.key, KeyCode::Char('1'));

    let alt_left_ourio = KeyChord::parse_ourio("Alt+Left").expect("Alt+Left");
    let alt_left_zellij = KeyChord::parse_zellij("Alt Left").expect("Alt Left");
    assert_eq!(alt_left_ourio, alt_left_zellij);
    assert_eq!(alt_left_ourio.key, KeyCode::Left);
}

#[test]
fn kdl_parser_handles_modes_shared_except_shared_among_unbind_clear_defaults_and_comments() {
    let kdl = r#"
        // User Zellij config
        keybinds clear-defaults=true {
            /* Block comment with nested /* comment */ inside */
            normal {
                bind "Ctrl p" { SwitchToMode "Pane"; }
                bind "Ctrl t" { SwitchToMode "Tab"; }
            }
            shared_except "locked" {
                bind "Alt Left" { MoveFocusOrTab "Left"; }
                bind "Ctrl g" { SwitchToMode "Locked"; }
            }
            shared_among "pane" "tab" {
                bind "Ctrl x" { CloseFocus; }
            }
            locked {
                bind "Ctrl g" { SwitchToMode "Normal"; }
            }
            pane {
                unbind "Ctrl x"
            }
            renamesession {
                bind "Esc" { SwitchToMode "Normal"; }
            }
        }
    "#;

    let parsed = parse_zellij_keybinds(kdl).expect("valid Zellij KDL must parse");
    let ctrl_p = KeyChord::parse_zellij("Ctrl p").expect("Ctrl p");
    let alt_left = KeyChord::parse_zellij("Alt Left").expect("Alt Left");
    let ctrl_g = KeyChord::parse_zellij("Ctrl g").expect("Ctrl g");
    let ctrl_x = KeyChord::parse_zellij("Ctrl x").expect("Ctrl x");
    let ctrl_o = KeyChord::parse_zellij("Ctrl o").expect("Ctrl o");
    let esc = KeyChord::parse_zellij("Esc").expect("Esc");

    // clear-defaults=true removed default Ctrl+o Session binding
    assert_eq!(parsed.get(ZellijMode::Normal, ctrl_o), None);
    assert_eq!(
        parsed.get(ZellijMode::Normal, ctrl_p),
        Some("SwitchToMode \"Pane\"")
    );
    // shared_except "locked" applies to Normal and Pane, not Locked
    assert_eq!(
        parsed.get(ZellijMode::Normal, alt_left),
        Some("MoveFocusOrTab \"Left\"")
    );
    assert_eq!(parsed.get(ZellijMode::Locked, alt_left), None);
    assert_eq!(
        parsed.get(ZellijMode::Locked, ctrl_g),
        Some("SwitchToMode \"Normal\"")
    );
    // shared_among "pane" "tab" applied to Tab, then unbound in Pane
    assert_eq!(parsed.get(ZellijMode::Tab, ctrl_x), Some("CloseFocus"));
    assert_eq!(parsed.get(ZellijMode::Pane, ctrl_x), None);
    // RenameSession mode supported
    assert_eq!(
        parsed.get(ZellijMode::RenameSession, esc),
        Some("SwitchToMode \"Normal\"")
    );
}

#[test]
fn kdl_parser_rejects_malformed_and_oversized_inputs_without_panicking() {
    let huge = " ".repeat(MAX_KDL_BYTES + 1);
    assert!(matches!(
        parse_zellij_keybinds(&huge),
        Err(KdlError::InputTooLarge { .. })
    ));

    assert!(matches!(
        parse_zellij_keybinds(r#"keybinds { normal { bind "Ctrl p { SwitchToMode "Pane"; } } }"#),
        Err(KdlError::UnterminatedString { .. })
    ));

    assert!(matches!(
        parse_zellij_keybinds(r#"keybinds { /* unterminated comment"#),
        Err(KdlError::UnterminatedBlockComment { .. })
    ));

    assert!(matches!(
        parse_zellij_keybinds(r#"keybinds { normal { bind "Ctrl p" { SwitchToMode "Pane"; }"#),
        Err(KdlError::UnbalancedBraces { .. })
    ));

    let deep = "{".repeat(64) + &"}".repeat(64);
    assert!(matches!(
        parse_zellij_keybinds(&deep),
        Err(KdlError::NestingTooDeep { .. })
    ));
}

#[test]
fn conflict_detector_reports_exact_collisions_mode_prefix_shadows_and_atuin_ctrl_r() {
    let zellij = ZellijKeybinds::with_defaults();
    let ourio = vec![
        OurioBinding {
            chord: KeyChord::parse_ourio("Ctrl+P").expect("Ctrl+P"),
            action: "OpenCommandPalette".into(),
            scope: BindingScope::Global,
        },
        OurioBinding {
            chord: KeyChord::parse_ourio("Alt+Left").expect("Alt+Left"),
            action: "PreviousWorkspace".into(),
            scope: BindingScope::Global,
        },
        OurioBinding {
            chord: KeyChord::parse_ourio("Ctrl+R").expect("Ctrl+R"),
            action: "ReloadConfig".into(),
            scope: BindingScope::Global,
        },
        OurioBinding {
            chord: KeyChord::parse_ourio("Ctrl+Shift+F12").expect("Ctrl+Shift+F12"),
            action: "DumpDebugTree".into(),
            scope: BindingScope::Global,
        },
    ];

    let conflicts = detect_conflicts(&ourio, &zellij);

    // Ctrl+P shadows Zellij Normal mode Pane prefix
    let ctrl_p_conflict = conflicts
        .iter()
        .find(|c| {
            c.chord == KeyChord::parse_ourio("Ctrl+P").expect("Ctrl+P")
                && c.zellij_mode == ZellijMode::Normal
        })
        .expect("Ctrl+P conflict in Normal mode must be detected");
    assert_eq!(ctrl_p_conflict.severity, ConflictSeverity::High);
    assert_eq!(ctrl_p_conflict.kind, ConflictKind::ModePrefixShadow);
    // ModePrefixShadow suggests rebinding SwitchToMode to a free chord instead of bare unbind
    assert!(ctrl_p_conflict.resolution_hints.iter().any(|h| {
        h.kind == HintKind::RebindZellij
            && h.snippet.as_deref().is_some_and(|s| {
                s.contains("unbind") && s.contains("bind") && s.contains("SwitchToMode")
            })
    }));
    assert!(
        ctrl_p_conflict
            .resolution_hints
            .iter()
            .any(|h| h.kind == HintKind::RebindOurio)
    );
    assert!(
        !ctrl_p_conflict
            .resolution_hints
            .iter()
            .any(|h| h.kind == HintKind::UseZellijLockedMode),
        "Global pre-PTY binding must not suggest UseZellijLockedMode"
    );

    // Alt+Left collides with Zellij shared navigation (non-prefix -> UnbindInZellij)
    let alt_left = conflicts
        .iter()
        .find(|c| {
            c.chord == KeyChord::parse_ourio("Alt+Left").expect("Alt+Left")
                && c.zellij_mode == ZellijMode::Normal
        })
        .expect("Alt+Left collision must be detected");
    assert_eq!(alt_left.kind, ConflictKind::ExactCollision);
    assert!(
        alt_left
            .resolution_hints
            .iter()
            .any(|h| h.kind == HintKind::UnbindInZellij)
    );

    // Ctrl+R shadows Atuin history search
    let ctrl_r = conflicts
        .iter()
        .find(|c| c.kind == ConflictKind::AtuinHistoryShadow)
        .expect("Ctrl+R Atuin shadow must be detected");
    assert_eq!(ctrl_r.severity, ConflictSeverity::High);
    assert!(!ctrl_r.resolution_hints.is_empty());

    // Ctrl+Shift+F12 has no conflict
    assert!(!conflicts.iter().any(|c| c.ourio_action == "DumpDebugTree"));
}

#[test]
fn kdl_parser_handles_global_unbind_shared_and_invalid_modes_or_chords() {
    let kdl = r#"
        keybinds {
            unbind "Ctrl p"
            shared {
                bind "Super 9" { GoToTab "9"; }
            }
            tab clear-defaults=true {
                bind "Enter" { SwitchToMode "Normal"; }
            }
        }
    "#;
    let parsed = parse_zellij_keybinds(kdl).expect("valid KDL with global unbind and shared");
    let ctrl_p = KeyChord::parse_zellij("Ctrl p").expect("Ctrl p");
    let super_9 = KeyChord::parse_zellij("Super 9").expect("Super 9");
    let ctrl_t = KeyChord::parse_zellij("Ctrl t").expect("Ctrl t");

    // Global unbind removed Ctrl+p from all modes including Normal
    assert_eq!(parsed.get(ZellijMode::Normal, ctrl_p), None);
    // shared applies even to Locked
    assert_eq!(
        parsed.get(ZellijMode::Locked, super_9),
        Some("GoToTab \"9\"")
    );
    // tab clear-defaults=true cleared Ctrl+t in Tab mode while leaving Normal intact
    assert_eq!(parsed.get(ZellijMode::Tab, ctrl_t), None);
    assert_eq!(
        parsed.get(ZellijMode::Normal, ctrl_t),
        Some("SwitchToMode \"Tab\"")
    );

    assert!(matches!(
        parse_zellij_keybinds(r#"keybinds { bogus_mode { bind "Ctrl a" { Quit; } } }"#),
        Err(KdlError::UnknownMode { .. })
    ));

    let bad_chord = parse_zellij_keybinds(r#"keybinds { normal { bind "Ctrl" { Quit; } } }"#)
        .expect_err("modifier-only chord must fail");
    assert!(matches!(
        bad_chord,
        KdlError::InvalidKeyChord {
            source: KeyParseError::MissingKey,
            ..
        }
    ));
    assert!(
        bad_chord.source().is_some(),
        "KdlError::InvalidKeyChord must expose KeyParseError via Error::source"
    );
}

#[test]
fn keychord_error_paths_and_canonical_formatting() {
    assert_eq!(KeyChord::parse_ourio("   "), Err(KeyParseError::Empty));
    assert_eq!(
        KeyChord::parse_ourio("Ctrl+Shift"),
        Err(KeyParseError::MissingKey)
    );
    assert!(matches!(
        KeyChord::parse_ourio("Ctrl+A+B"),
        Err(KeyParseError::MultipleKeys(_))
    ));
    assert!(matches!(
        KeyChord::parse_ourio("Ctrl+F25"),
        Err(KeyParseError::InvalidFunctionKey(_))
    ));
    assert!(matches!(
        KeyChord::parse_zellij("Ctrl NonsenseKey"),
        Err(KeyParseError::UnknownToken(_))
    ));

    let chord = KeyChord::parse_ourio("shift+ctrl+t").expect("parse");
    assert_eq!(chord.to_string(), "Ctrl+Shift+T");
    assert_eq!(chord.to_zellij_string(), "Ctrl Shift t");
}

#[test]
fn keychord_supports_plus_key_and_zellij_space_and_rejects_trailing_plus() {
    let ctrl_plus = KeyChord::parse_ourio("Ctrl++").expect("Ctrl++ must parse");
    assert_eq!(ctrl_plus.key, KeyCode::Char('+'));
    assert!(ctrl_plus.modifiers.ctrl);
    assert_eq!(ctrl_plus.to_string(), "Ctrl++");

    let ctrl_plus_word = KeyChord::parse_ourio("Ctrl+Plus").expect("Ctrl+Plus must parse");
    assert_eq!(ctrl_plus, ctrl_plus_word);

    assert!(
        KeyChord::parse_ourio("Ctrl+").is_err(),
        "malformed trailing '+' must fail"
    );

    let space = KeyChord::parse_zellij(" ").expect("Zellij single space must parse as Space");
    assert_eq!(space.key, KeyCode::Space);
    assert!(space.modifiers.is_empty());
}

#[test]
fn zellij_defaults_match_stock_0461_and_do_not_shadow_pane_in_pane_mode() {
    let defaults = ZellijKeybinds::with_defaults();

    // Ctrl b -> SwitchToMode "Tmux" in Normal mode
    let ctrl_b = KeyChord::parse_zellij("Ctrl b").expect("Ctrl b");
    assert_eq!(
        defaults.get(ZellijMode::Normal, ctrl_b),
        Some("SwitchToMode \"Tmux\"")
    );

    // Alt h/j/k/l/f/i/o/=/+/-/[/]/p present in Normal mode
    for raw in [
        "Alt h", "Alt j", "Alt k", "Alt l", "Alt f", "Alt i", "Alt o", "Alt =", "Alt +", "Alt -",
        "Alt [", "Alt ]", "Alt p",
    ] {
        let chord = KeyChord::parse_zellij(raw).expect(raw);
        assert!(
            defaults.get(ZellijMode::Normal, chord).is_some(),
            "stock Zellij 0.46.1 default {raw} must be present in Normal mode"
        );
    }

    // Ctrl p inside Pane mode must NOT be SwitchToMode "Pane"
    let ctrl_p = KeyChord::parse_zellij("Ctrl p").expect("Ctrl p");
    assert_ne!(
        defaults.get(ZellijMode::Pane, ctrl_p),
        Some("SwitchToMode \"Pane\""),
        "Ctrl p inside Pane mode must not switch to Pane"
    );
    assert_eq!(
        defaults.get(ZellijMode::Pane, ctrl_p),
        Some("SwitchToMode \"Normal\"")
    );
}

#[test]
fn kdl_parser_supports_slashdash_raw_strings_line_continuations_quoted_props_and_presets() {
    let kdl = r##"
        keybinds clear-defaults="true" preset="default" {
            /- normal {
                bind "Ctrl z" { Quit; }
            }
            shared_except /-"normal" "locked" {
                bind r#"{primary} p"# { SwitchToMode "Pane"; }
                bind "{secondary} Left" \
                    { MoveFocusOrTab "Left"; }
            }
            locked {
                bind "{unlock}" { SwitchToMode "Normal"; }
            }
        }
    "##;

    let parsed = parse_zellij_keybinds(kdl).expect("advanced KDL syntax must parse");
    let ctrl_z = KeyChord::parse_zellij("Ctrl z").expect("Ctrl z");
    let ctrl_p = KeyChord::parse_zellij("Ctrl p").expect("Ctrl p");
    let alt_left = KeyChord::parse_zellij("Alt Left").expect("Alt Left");
    let ctrl_g = KeyChord::parse_zellij("Ctrl g").expect("Ctrl g");

    // /- normal block was commented out
    assert_eq!(parsed.get(ZellijMode::Normal, ctrl_z), None);
    // /-"normal" was commented out, so Normal IS included in shared_except
    assert_eq!(
        parsed.get(ZellijMode::Normal, ctrl_p),
        Some("SwitchToMode \"Pane\"")
    );
    assert_eq!(
        parsed.get(ZellijMode::Normal, alt_left),
        Some("MoveFocusOrTab \"Left\"")
    );
    assert_eq!(
        parsed.get(ZellijMode::Locked, ctrl_g),
        Some("SwitchToMode \"Normal\"")
    );

    // Custom leader props + preset="none"
    let custom = parse_zellij_keybinds(
        r#"keybinds preset="none" primary="Super" { normal { bind "{primary} k" { Quit; } } }"#,
    )
    .expect("custom preset must parse");
    let super_k = KeyChord::parse_zellij("Super k").expect("Super k");
    assert_eq!(custom.get(ZellijMode::Normal, super_k), Some("Quit"));
    assert_eq!(custom.get(ZellijMode::Normal, ctrl_p), None);
}

#[test]
fn conflict_hints_avoid_colliding_suggestions_and_gate_locked_mode() {
    let zellij = ZellijKeybinds::with_defaults();
    let ourio = vec![
        OurioBinding {
            chord: KeyChord::parse_ourio("Ctrl+P").expect("Ctrl+P"),
            action: "OpenPalette".into(),
            scope: BindingScope::Global,
        },
        OurioBinding {
            chord: KeyChord::parse_ourio("Ctrl+Shift+P").expect("Ctrl+Shift+P"),
            action: "AlreadyTaken".into(),
            scope: BindingScope::Global,
        },
    ];

    let conflicts = detect_conflicts(&ourio, &zellij);
    let ctrl_p = conflicts
        .iter()
        .find(|c| {
            c.chord == KeyChord::parse_ourio("Ctrl+P").expect("Ctrl+P")
                && c.zellij_mode == ZellijMode::Normal
        })
        .expect("Ctrl+P conflict");

    // Suggested Ourio rebind must NOT be Ctrl+Shift+P since it's already bound!
    let rebind_hint = ctrl_p
        .resolution_hints
        .iter()
        .find(|h| h.kind == HintKind::RebindOurio)
        .expect("rebind hint");
    assert_ne!(
        rebind_hint.snippet.as_deref(),
        Some("Ctrl+Shift+P"),
        "suggested alternative chord must not collide with active Ourio binding"
    );

    // Pre-PTY Global interception must NOT suggest UseZellijLockedMode
    assert!(
        !ctrl_p
            .resolution_hints
            .iter()
            .any(|h| h.kind == HintKind::UseZellijLockedMode),
        "Global pre-PTY interception must not suggest UseZellijLockedMode"
    );

    // HistoryPalette binding gets UseZellijLockedMode only when Ctrl+G is available in Zellij
    let palette_ourio = vec![OurioBinding {
        chord: KeyChord::parse_ourio("Alt+Left").expect("Alt+Left"),
        action: "PrevItem".into(),
        scope: BindingScope::HistoryPalette,
    }];
    let palette_conflicts = detect_conflicts(&palette_ourio, &zellij);
    let palette_normal = palette_conflicts
        .iter()
        .find(|c| c.zellij_mode == ZellijMode::Normal)
        .expect("palette conflict");
    assert!(
        palette_normal
            .resolution_hints
            .iter()
            .any(|h| h.kind == HintKind::UseZellijLockedMode)
    );

    // When Ctrl+G is unbound in Zellij, UseZellijLockedMode is omitted even for HistoryPalette
    let no_lock_zellij =
        parse_zellij_keybinds(r#"keybinds { unbind "Ctrl g" }"#).expect("valid KDL");
    let no_lock_conflicts = detect_conflicts(&palette_ourio, &no_lock_zellij);
    let no_lock_normal = no_lock_conflicts
        .iter()
        .find(|c| c.zellij_mode == ZellijMode::Normal)
        .expect("conflict");
    assert!(
        !no_lock_normal
            .resolution_hints
            .iter()
            .any(|h| h.kind == HintKind::UseZellijLockedMode),
        "UseZellijLockedMode must be omitted when Ctrl+G is unbound"
    );
}

#[test]
fn kdl_parser_parameterizes_presets_with_custom_leaders_and_falls_back_on_invalid_leaders() {
    // Custom primary/secondary leaders re-parameterize the default preset base
    let swapped = parse_zellij_keybinds(r#"keybinds primary="Alt" secondary="Ctrl" { }"#)
        .expect("swapped leaders must parse");
    let alt_p = KeyChord::parse_zellij("Alt p").expect("Alt p");
    let ctrl_p = KeyChord::parse_zellij("Ctrl p").expect("Ctrl p");
    let ctrl_f = KeyChord::parse_zellij("Ctrl f").expect("Ctrl f");
    let alt_g = KeyChord::parse_zellij("Alt g").expect("Alt g");
    assert_eq!(
        swapped.get(ZellijMode::Normal, alt_p),
        Some("SwitchToMode \"Pane\"")
    );
    assert_eq!(
        swapped.get(ZellijMode::Normal, ctrl_p),
        Some("TogglePaneInGroup")
    );
    assert_eq!(
        swapped.get(ZellijMode::Normal, ctrl_f),
        Some("ToggleFloatingPanes")
    );
    assert_eq!(
        swapped.get(ZellijMode::Normal, alt_g),
        Some("SwitchToMode \"Locked\"")
    );
    assert_eq!(
        swapped.get(ZellijMode::Locked, alt_g),
        Some("SwitchToMode \"Normal\"")
    );

    // unlock-first preset with custom unlock leader
    let unlock_first =
        parse_zellij_keybinds(r#"keybinds preset="unlock-first" unlock="Ctrl a" { }"#)
            .expect("unlock-first preset must parse");
    let ctrl_a = KeyChord::parse_zellij("Ctrl a").expect("Ctrl a");
    let key_p = KeyChord::parse_zellij("p").expect("p");
    let alt_shift_p = KeyChord::parse_zellij("Alt Shift p").expect("Alt Shift p");
    assert_eq!(
        unlock_first.get(ZellijMode::Locked, ctrl_a),
        Some("SwitchToMode \"Normal\"")
    );
    assert_eq!(
        unlock_first.get(ZellijMode::Normal, ctrl_a),
        Some("SwitchToMode \"Locked\"")
    );
    assert_eq!(
        unlock_first.get(ZellijMode::Normal, key_p),
        Some("SwitchToMode \"Pane\"")
    );
    assert_eq!(
        unlock_first.get(ZellijMode::Normal, alt_shift_p),
        Some("ToggleGroupMarking")
    );
    assert_eq!(
        unlock_first.get(ZellijMode::Locked, alt_shift_p),
        Some("ToggleGroupMarking")
    );

    // Empty or duplicate leaders fall back to stock defaults (Ctrl / Alt / Ctrl g)
    for bad_kdl in [
        r#"keybinds primary="" { }"#,
        r#"keybinds primary="Alt" secondary="Alt" { }"#,
        r#"keybinds primary="Ctrl" secondary="Ctrl" { }"#,
    ] {
        let fallback = parse_zellij_keybinds(bad_kdl).expect("invalid leader must fall back");
        assert_eq!(
            fallback.get(ZellijMode::Normal, ctrl_p),
            Some("SwitchToMode \"Pane\""),
            "fallback for {bad_kdl} must restore default Ctrl primary"
        );
    }
}

#[test]
fn zellij_presets_include_complete_0461_default_and_modal_bindings() {
    let defaults = ZellijKeybinds::with_defaults();

    // shared_except "locked" includes Alt Shift p -> ToggleGroupMarking
    let alt_shift_p = KeyChord::parse_zellij("Alt Shift p").expect("Alt Shift p");
    assert_eq!(
        defaults.get(ZellijMode::Normal, alt_shift_p),
        Some("ToggleGroupMarking")
    );
    assert_eq!(defaults.get(ZellijMode::Locked, alt_shift_p), None);

    // Modal Ctrl/Alt/single-key defaults from stock Zellij 0.46.1
    let ctrl_c = KeyChord::parse_zellij("Ctrl c").expect("Ctrl c");
    assert_eq!(
        defaults.get(ZellijMode::Scroll, ctrl_c),
        Some("ScrollToBottom; SwitchToMode \"Normal\"")
    );
    let ctrl_f = KeyChord::parse_zellij("Ctrl f").expect("Ctrl f");
    assert_eq!(
        defaults.get(ZellijMode::Scroll, ctrl_f),
        Some("PageScrollDown")
    );
    let ctrl_b = KeyChord::parse_zellij("Ctrl b").expect("Ctrl b");
    assert_eq!(
        defaults.get(ZellijMode::Scroll, ctrl_b),
        Some("PageScrollUp")
    );
    let enter = KeyChord::parse_zellij("Enter").expect("Enter");
    assert_eq!(
        defaults.get(ZellijMode::EnterSearch, enter),
        Some("SwitchToMode \"Search\"")
    );
    let esc = KeyChord::parse_zellij("Esc").expect("Esc");
    assert_eq!(
        defaults.get(ZellijMode::RenameTab, esc),
        Some("UndoRenameTab; SwitchToMode \"Tab\"")
    );
    let key_d = KeyChord::parse_zellij("d").expect("d");
    assert_eq!(defaults.get(ZellijMode::Session, key_d), Some("Detach"));
}

#[test]
fn detect_conflicts_deduplicates_rebind_suggestions_and_detects_dynamic_lock_chord() {
    // Two conflicting Ourio bindings whose first free candidate would collide on Ctrl+Shift+P:
    // - Ctrl+P wants Ctrl+Shift+P (shift toggle)
    // - Super+P (with Super+Shift+P already occupied) would also fall through to Ctrl+Shift+P
    let zellij = parse_zellij_keybinds(
        r#"keybinds clear-defaults=true {
            normal {
                bind "Ctrl p" { SwitchToMode "Pane"; }
                bind "Super p" { NewPane; }
                bind "Super Shift p" { CloseFocus; }
            }
        }"#,
    )
    .expect("valid KDL");

    let ourio = vec![
        OurioBinding {
            chord: KeyChord::parse_ourio("Ctrl+P").expect("Ctrl+P"),
            action: "OpenPalette".into(),
            scope: BindingScope::Global,
        },
        OurioBinding {
            chord: KeyChord::parse_ourio("Super+P").expect("Super+P"),
            action: "QuickSwitch".into(),
            scope: BindingScope::Global,
        },
    ];

    let conflicts = detect_conflicts(&ourio, &zellij);
    let palette_alt = conflicts
        .iter()
        .find(|c| c.ourio_action == "OpenPalette")
        .and_then(|c| {
            c.resolution_hints
                .iter()
                .find(|h| h.kind == HintKind::RebindOurio)
        })
        .and_then(|h| h.snippet.as_deref())
        .expect("OpenPalette must have RebindOurio snippet");
    let switch_alt = conflicts
        .iter()
        .find(|c| c.ourio_action == "QuickSwitch")
        .and_then(|c| {
            c.resolution_hints
                .iter()
                .find(|h| h.kind == HintKind::RebindOurio)
        })
        .and_then(|h| h.snippet.as_deref())
        .expect("QuickSwitch must have RebindOurio snippet");
    assert_ne!(
        palette_alt, switch_alt,
        "two conflicting Ourio bindings in one call must not receive the same RebindOurio chord"
    );

    // Dynamic lock chord detection with customized unlock="Ctrl a"
    let custom_unlock =
        parse_zellij_keybinds(r#"keybinds preset="unlock-first" unlock="Ctrl a" { }"#)
            .expect("unlock-first with custom unlock");
    let palette_ourio = vec![OurioBinding {
        chord: KeyChord::parse_ourio("Alt+Left").expect("Alt+Left"),
        action: "PrevItem".into(),
        scope: BindingScope::HistoryPalette,
    }];
    let unlock_conflicts = detect_conflicts(&palette_ourio, &custom_unlock);
    let normal_conflict = unlock_conflicts
        .iter()
        .find(|c| c.zellij_mode == ZellijMode::Normal)
        .expect("Normal mode conflict");
    let lock_hint = normal_conflict
        .resolution_hints
        .iter()
        .find(|h| h.kind == HintKind::UseZellijLockedMode)
        .expect("UseZellijLockedMode must be present for custom unlock chord");
    assert_eq!(lock_hint.snippet.as_deref(), Some("Ctrl+A"));
    assert!(
        lock_hint.description.contains("Ctrl+A"),
        "lock hint description must name the active lock chord Ctrl+A, got: {}",
        lock_hint.description
    );
}
