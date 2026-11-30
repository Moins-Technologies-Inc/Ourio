//! Keymap conflict detection and collision-free resolution hints.

use super::{KeyChord, KeyCode, ModifierSet, ZellijKeybinds, ZellijMode};
use std::collections::BTreeSet;

/// Scope in which an Ourio keybinding is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BindingScope {
    /// Intercepted globally by Ourio before reaching the PTY.
    Global,
    /// Active when a terminal pane is focused (intercepted before reaching the PTY).
    Terminal,
    /// Active only inside the history palette overlay.
    HistoryPalette,
}

/// Single Ourio keyboard shortcut binding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OurioBinding {
    /// Normalized shortcut chord.
    pub chord: KeyChord,
    /// Ourio action name.
    pub action: String,
    /// Scope where Ourio intercepts the chord.
    pub scope: BindingScope,
}

/// Classification of a detected keymap conflict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ConflictKind {
    /// Both Ourio and Zellij bind the exact same chord in the given mode.
    ExactCollision,
    /// Ourio global shortcut shadows a Zellij mode-switch prefix.
    ModePrefixShadow,
    /// Ourio shortcut shadows Atuin shell history search (`Ctrl+R`).
    AtuinHistoryShadow,
}

/// Severity of a detected keymap conflict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ConflictSeverity {
    /// High-impact conflict in Normal/Locked mode or shadowing a critical mode prefix / Atuin.
    High,
    /// Medium-impact conflict in a secondary Zellij modal mode.
    Medium,
    /// Low-impact or scoped conflict.
    Low,
}

/// Category of actionable resolution hint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HintKind {
    /// Unbind the chord in Zellij's KDL configuration.
    UnbindInZellij,
    /// Rebind Zellij's `SwitchToMode` prefix to a free chord instead of bare unbind.
    RebindZellij,
    /// Rebind the Ourio shortcut to a collision-free chord.
    RebindOurio,
    /// Pass the chord through while Zellij is in `locked` mode (only when applicable).
    UseZellijLockedMode,
}

/// Concrete, actionable suggestion for resolving a keymap conflict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolutionHint {
    /// Category of resolution.
    pub kind: HintKind,
    /// Human-readable explanation.
    pub description: String,
    /// Optional copy-pasteable config snippet (KDL or Ourio chord).
    pub snippet: Option<String>,
}

/// Detected shortcut collision or shadowing conflict between Ourio and Zellij.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeymapConflict {
    /// Conflicting canonical key chord.
    pub chord: KeyChord,
    /// Ourio action name.
    pub ourio_action: String,
    /// Affected Zellij mode.
    pub zellij_mode: ZellijMode,
    /// Affected Zellij (or Atuin) action name.
    pub zellij_action: String,
    /// Conflict classification.
    pub kind: ConflictKind,
    /// Impact severity.
    pub severity: ConflictSeverity,
    /// Actionable resolution suggestions.
    pub resolution_hints: Vec<ResolutionHint>,
}

const ATUIN_HISTORY_CHORD: KeyChord = KeyChord {
    modifiers: ModifierSet {
        ctrl: true,
        alt: false,
        shift: false,
        super_key: false,
    },
    key: KeyCode::Char('r'),
};

fn switches_to_mode(action: &str, target_mode: &str) -> bool {
    action.split(';').any(|part| {
        let trimmed = part.trim();
        let Some(rest) = trimmed.strip_prefix("SwitchToMode") else {
            return false;
        };
        rest.trim()
            .trim_matches('"')
            .eq_ignore_ascii_case(target_mode)
    })
}

fn find_active_lock_chord(
    zellij_config: &ZellijKeybinds,
    ourio_chords: &BTreeSet<KeyChord>,
) -> Option<KeyChord> {
    for (&(mode, chord), action) in &zellij_config.bindings {
        if mode != ZellijMode::Normal || ourio_chords.contains(&chord) {
            continue;
        }
        if switches_to_mode(action, "locked")
            && zellij_config
                .get(ZellijMode::Locked, chord)
                .is_some_and(|locked_action| switches_to_mode(locked_action, "normal"))
        {
            return Some(chord);
        }
    }
    None
}

/// Detect exact collisions and shadowing conflicts between Ourio bindings and resolved Zellij keybinds.
#[must_use]
pub fn detect_conflicts(
    ourio_bindings: &[OurioBinding],
    zellij_config: &ZellijKeybinds,
) -> Vec<KeymapConflict> {
    let mut occupied: BTreeSet<KeyChord> = BTreeSet::new();
    let mut ourio_chords: BTreeSet<KeyChord> = BTreeSet::new();
    occupied.insert(ATUIN_HISTORY_CHORD);

    for binding in ourio_bindings {
        occupied.insert(binding.chord);
        ourio_chords.insert(binding.chord);
    }
    for &(_, chord) in zellij_config.bindings.keys() {
        occupied.insert(chord);
    }

    let active_lock_chord = find_active_lock_chord(zellij_config, &ourio_chords);

    let mut conflicts = Vec::new();

    for binding in ourio_bindings {
        let mut chosen_ourio_alt: Option<Option<KeyChord>> = None;

        for (&(mode, zellij_chord), zellij_action) in &zellij_config.bindings {
            if zellij_chord != binding.chord {
                continue;
            }

            let is_prefix = zellij_action.starts_with("SwitchToMode");
            let kind = if binding.scope == BindingScope::Global && is_prefix {
                ConflictKind::ModePrefixShadow
            } else {
                ConflictKind::ExactCollision
            };

            let severity = match binding.scope {
                BindingScope::HistoryPalette => ConflictSeverity::Low,
                BindingScope::Global => {
                    if matches!(mode, ZellijMode::Normal | ZellijMode::Locked) || is_prefix {
                        ConflictSeverity::High
                    } else {
                        ConflictSeverity::Medium
                    }
                }
                BindingScope::Terminal => {
                    if mode == ZellijMode::Normal {
                        ConflictSeverity::Medium
                    } else {
                        ConflictSeverity::Low
                    }
                }
            };

            let rebind_ourio = *chosen_ourio_alt.get_or_insert_with(|| {
                let alt = suggest_alternative_chord(binding.chord, &occupied);
                if let Some(ch) = alt {
                    occupied.insert(ch);
                }
                alt
            });

            let resolution_hints = build_zellij_hints(
                binding,
                mode,
                zellij_action,
                kind,
                &occupied,
                rebind_ourio,
                active_lock_chord,
            );
            conflicts.push(KeymapConflict {
                chord: binding.chord,
                ourio_action: binding.action.clone(),
                zellij_mode: mode,
                zellij_action: zellij_action.clone(),
                kind,
                severity,
                resolution_hints,
            });
        }

        if binding.chord == ATUIN_HISTORY_CHORD && binding.scope != BindingScope::HistoryPalette {
            let suggested = *chosen_ourio_alt.get_or_insert_with(|| {
                let alt = suggest_alternative_chord(binding.chord, &occupied);
                if let Some(ch) = alt {
                    occupied.insert(ch);
                }
                alt
            });
            conflicts.push(KeymapConflict {
                chord: binding.chord,
                ourio_action: binding.action.clone(),
                zellij_mode: ZellijMode::Normal,
                zellij_action: "AtuinHistorySearch".into(),
                kind: ConflictKind::AtuinHistoryShadow,
                severity: ConflictSeverity::High,
                resolution_hints: vec![ResolutionHint {
                    kind: HintKind::RebindOurio,
                    description: match suggested {
                        Some(alt) => format!(
                            "Rebind Ourio '{}' to '{alt}' so Atuin shell history search stays reachable",
                            binding.action
                        ),
                        None => format!(
                            "Rebind Ourio '{}' away from Ctrl+R so Atuin shell history search stays reachable",
                            binding.action
                        ),
                    },
                    snippet: suggested.map(|alt| alt.to_string()),
                }],
            });
        }
    }

    conflicts.sort_by(|a, b| {
        a.severity
            .cmp(&b.severity)
            .then_with(|| a.chord.cmp(&b.chord))
            .then_with(|| a.zellij_mode.cmp(&b.zellij_mode))
            .then_with(|| a.ourio_action.cmp(&b.ourio_action))
    });

    tracing::debug!(
        ourio_count = ourio_bindings.len(),
        zellij_count = zellij_config.bindings.len(),
        conflict_count = conflicts.len(),
        "completed keymap conflict detection"
    );

    conflicts
}

/// Suggest a deterministic, collision-free alternative chord not present in `occupied`.
fn suggest_alternative_chord(chord: KeyChord, occupied: &BTreeSet<KeyChord>) -> Option<KeyChord> {
    let base = chord.modifiers;
    let candidates = [
        ModifierSet {
            shift: !base.shift,
            ..base
        },
        ModifierSet {
            super_key: !base.super_key,
            ..base
        },
        ModifierSet {
            ctrl: true,
            alt: false,
            shift: true,
            super_key: false,
        },
        ModifierSet {
            ctrl: false,
            alt: false,
            shift: false,
            super_key: true,
        },
        ModifierSet {
            ctrl: false,
            alt: false,
            shift: true,
            super_key: true,
        },
        ModifierSet {
            ctrl: true,
            alt: true,
            shift: true,
            super_key: false,
        },
        ModifierSet {
            ctrl: true,
            alt: false,
            shift: false,
            super_key: true,
        },
        ModifierSet {
            ctrl: true,
            alt: false,
            shift: true,
            super_key: true,
        },
        ModifierSet {
            ctrl: false,
            alt: true,
            shift: true,
            super_key: false,
        },
        ModifierSet {
            ctrl: false,
            alt: true,
            shift: false,
            super_key: true,
        },
        ModifierSet {
            ctrl: true,
            alt: true,
            shift: true,
            super_key: true,
        },
    ];

    for modifiers in candidates {
        if modifiers.is_empty() {
            continue;
        }
        let candidate = KeyChord {
            modifiers,
            key: chord.key,
        };
        if candidate != chord && !occupied.contains(&candidate) {
            return Some(candidate);
        }
    }

    None
}

fn build_zellij_hints(
    binding: &OurioBinding,
    mode: ZellijMode,
    zellij_action: &str,
    kind: ConflictKind,
    occupied: &BTreeSet<KeyChord>,
    rebind_ourio: Option<KeyChord>,
    active_lock_chord: Option<KeyChord>,
) -> Vec<ResolutionHint> {
    let zellij_chord = binding.chord.to_zellij_string();

    let mut hints = Vec::new();

    if kind == ConflictKind::ModePrefixShadow {
        let rebind_zellij = suggest_alternative_chord(binding.chord, occupied).or(rebind_ourio);
        let (description, snippet) = match rebind_zellij {
            Some(free_chord) => {
                let free_zellij = free_chord.to_zellij_string();
                (
                    format!(
                        "Rebind Zellij's '{zellij_action}' in '{}' mode from \"{zellij_chord}\" to \"{free_zellij}\" so the mode stays reachable",
                        mode.as_kdl_name()
                    ),
                    Some(format!(
                        "{} {{ unbind \"{zellij_chord}\"; bind \"{free_zellij}\" {{ {zellij_action}; }}; }}",
                        mode.as_kdl_name()
                    )),
                )
            }
            None => (
                format!(
                    "Rebind Zellij's '{zellij_action}' in '{}' mode away from \"{zellij_chord}\" to a free chord",
                    mode.as_kdl_name()
                ),
                None,
            ),
        };
        hints.push(ResolutionHint {
            kind: HintKind::RebindZellij,
            description,
            snippet,
        });
    } else {
        hints.push(ResolutionHint {
            kind: HintKind::UnbindInZellij,
            description: format!(
                "Unbind \"{zellij_chord}\" in Zellij '{}' mode so Ourio handles '{}'",
                mode.as_kdl_name(),
                binding.action
            ),
            snippet: Some(format!(
                "{} {{ unbind \"{zellij_chord}\"; }}",
                mode.as_kdl_name()
            )),
        });
    }

    hints.push(ResolutionHint {
        kind: HintKind::RebindOurio,
        description: match rebind_ourio {
            Some(alt) => format!(
                "Move Ourio '{}' to '{alt}' to keep Zellij's '{}' binding intact",
                binding.action,
                mode.as_kdl_name()
            ),
            None => format!(
                "Move Ourio '{}' to a free chord to keep Zellij's '{}' binding intact",
                binding.action,
                mode.as_kdl_name()
            ),
        },
        snippet: rebind_ourio.map(|alt| alt.to_string()),
    });

    // Only suggest Zellij locked mode when the binding is NOT intercepted pre-PTY
    // (Global/Terminal intercept before the PTY sees the key) and an active Normal<->Locked chord exists.
    if binding.scope == BindingScope::HistoryPalette
        && mode != ZellijMode::Locked
        && let Some(lock_chord) = active_lock_chord
    {
        hints.push(ResolutionHint {
            kind: HintKind::UseZellijLockedMode,
            description: format!(
                "Toggle Zellij locked mode ({lock_chord}) when you want terminal shortcuts passed through"
            ),
            snippet: Some(lock_chord.to_string()),
        });
    }

    hints
}
