//! Integration tests for `.desktop` MIME handler entry generation.

use ourio_links::{
    DeepLinkPolicy, DesktopEntryConfig, DesktopEntryError, render_desktop_entry,
    render_desktop_entry_with_config,
};

#[test]
fn default_desktop_entry_registers_only_ourio_scheme() {
    let entry = render_desktop_entry(&DeepLinkPolicy::default())
        .expect("default policy renders desktop entry");
    assert!(entry.contains("[Desktop Entry]\n"));
    assert!(entry.contains("Exec=ourio --open-uri %u\n"));
    assert!(entry.contains("MimeType=x-scheme-handler/ourio;\n"));
    assert!(!entry.contains("x-scheme-handler/rio;"));
}

#[test]
fn opt_in_rio_compat_adds_rio_mime_type() {
    let policy = DeepLinkPolicy {
        enable_rio_compat_scheme: true,
        ..DeepLinkPolicy::default()
    };
    let entry = render_desktop_entry(&policy).expect("compat policy renders desktop entry");
    assert!(entry.contains("MimeType=x-scheme-handler/ourio;x-scheme-handler/rio;\n"));
}

#[test]
fn fails_when_all_schemes_disabled() {
    let policy = DeepLinkPolicy {
        enable_ourio_scheme: false,
        enable_rio_compat_scheme: false,
        ..DeepLinkPolicy::default()
    };
    assert_eq!(
        render_desktop_entry(&policy),
        Err(DesktopEntryError::NoSchemesEnabled)
    );
}

#[test]
fn rejects_shell_metacharacters_and_newlines_in_desktop_config() {
    let policy = DeepLinkPolicy::default();

    let bad_exec = DesktopEntryConfig {
        exec_binary: "ourio; rm -rf /".to_owned(),
        ..DesktopEntryConfig::default()
    };
    assert_eq!(
        render_desktop_entry_with_config(&policy, &bad_exec),
        Err(DesktopEntryError::UnsafeFieldValue {
            field: "exec_binary"
        })
    );

    let bad_name = DesktopEntryConfig {
        app_name: "Ourio\nExec=evil".to_owned(),
        ..DesktopEntryConfig::default()
    };
    assert_eq!(
        render_desktop_entry_with_config(&policy, &bad_name),
        Err(DesktopEntryError::UnsafeFieldValue { field: "app_name" })
    );
}

#[test]
fn rejects_unsafe_exec_binary_paths_and_field_codes() {
    let policy = DeepLinkPolicy::default();
    for bad_exec in [
        "",
        "./ourio",
        "bin/ourio",
        ".",
        "..",
        "/",
        "/usr/bin/ourio/",
        "/usr//bin/ourio",
        "/usr/bin/../ourio",
        "/usr/bin/./ourio",
        "/usr/bin/-evil",
        "/usr/bin/.evil",
        "--evil",
        "ourio%u",
        "/usr/bin/ourio%f",
    ] {
        let cfg = DesktopEntryConfig {
            exec_binary: bad_exec.to_owned(),
            ..DesktopEntryConfig::default()
        };
        assert_eq!(
            render_desktop_entry_with_config(&policy, &cfg),
            Err(DesktopEntryError::UnsafeFieldValue {
                field: "exec_binary"
            }),
            "expected exec_binary `{bad_exec}` to be rejected"
        );
    }
}

#[test]
fn accepts_valid_bare_and_absolute_exec_binary() {
    let policy = DeepLinkPolicy::default();
    for good_exec in [
        "ourio",
        "ourio-bin_1.0+git",
        "/usr/bin/ourio",
        "/opt/ourio-1.0/bin/ourio+gpu",
    ] {
        let cfg = DesktopEntryConfig {
            exec_binary: good_exec.to_owned(),
            ..DesktopEntryConfig::default()
        };
        let entry = render_desktop_entry_with_config(&policy, &cfg).unwrap_or_else(|err| {
            panic!("expected exec_binary `{good_exec}` to be accepted: {err}")
        });
        assert!(entry.contains(&format!("Exec={good_exec} --open-uri %u\n")));
    }
}

#[test]
fn rejects_unsafe_icon_paths_and_relative_segments() {
    let policy = DeepLinkPolicy::default();
    for bad_icon in [
        "",
        "icons/ourio",
        "./ourio.png",
        ".",
        "..",
        "/",
        "/usr/share/icons/",
        "/usr//share/icons/ourio.png",
        "/usr/share/../ourio.png",
        "/usr/share/./ourio.png",
        "-leading-dash",
        "ourio+plus",
    ] {
        let cfg = DesktopEntryConfig {
            icon: bad_icon.to_owned(),
            ..DesktopEntryConfig::default()
        };
        assert_eq!(
            render_desktop_entry_with_config(&policy, &cfg),
            Err(DesktopEntryError::UnsafeFieldValue { field: "icon" }),
            "expected icon `{bad_icon}` to be rejected"
        );
    }
}

#[test]
fn accepts_valid_theme_and_absolute_icon() {
    let policy = DeepLinkPolicy::default();
    for good_icon in ["ourio", "org.ourio.Terminal", "/usr/share/icons/ourio.png"] {
        let cfg = DesktopEntryConfig {
            icon: good_icon.to_owned(),
            ..DesktopEntryConfig::default()
        };
        let entry = render_desktop_entry_with_config(&policy, &cfg)
            .unwrap_or_else(|err| panic!("expected icon `{good_icon}` to be accepted: {err}"));
        assert!(entry.contains(&format!("Icon={good_icon}\n")));
    }
}

#[test]
fn rejects_whitespace_padded_bidi_and_line_separator_text_fields() {
    let policy = DeepLinkPolicy::default();
    for bad_text in [
        "",
        "   ",
        " Ourio",
        "Ourio ",
        "Ourio\u{202e}evil",
        "Ourio\u{2028}Exec=evil",
        "Ourio\u{2029}Exec=evil",
        "Ourio\u{061c}bidi",
        "Ourio\u{200e}lrm",
        "Ourio\u{200f}rlm",
        "Ourio\u{202a}lre",
        "Ourio\u{2066}lri",
        "Ourio\u{2069}pdi",
    ] {
        let bad_name = DesktopEntryConfig {
            app_name: bad_text.to_owned(),
            ..DesktopEntryConfig::default()
        };
        assert_eq!(
            render_desktop_entry_with_config(&policy, &bad_name),
            Err(DesktopEntryError::UnsafeFieldValue { field: "app_name" }),
            "expected app_name `{bad_text:?}` to be rejected"
        );

        let bad_comment = DesktopEntryConfig {
            comment: bad_text.to_owned(),
            ..DesktopEntryConfig::default()
        };
        assert_eq!(
            render_desktop_entry_with_config(&policy, &bad_comment),
            Err(DesktopEntryError::UnsafeFieldValue { field: "comment" }),
            "expected comment `{bad_text:?}` to be rejected"
        );
    }
}
