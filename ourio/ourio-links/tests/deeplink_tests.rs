//! Integration tests for `ourio://` and opt-in `rio://` deep-link parsing and sanitization.

use ourio_links::{
    DeepLink, DeepLinkError, DeepLinkPolicy, DeepLinkRoute, DeepLinkScheme, MAX_SLUG_LEN,
    MAX_URI_BYTES, parse_deep_link,
};

#[test]
fn default_policy_enables_ourio_and_disables_rio_compat() {
    let policy = DeepLinkPolicy::default();
    assert!(policy.enable_ourio_scheme);
    assert!(!policy.enable_rio_compat_scheme);
    assert_eq!(policy.max_uri_bytes, MAX_URI_BYTES);
}

#[test]
fn parses_basic_ourio_workspace_link() {
    let link = parse_deep_link("ourio://workspace/dev-main_1.0", &DeepLinkPolicy::default())
        .expect("valid workspace link");
    assert_eq!(
        link,
        DeepLink {
            scheme: DeepLinkScheme::Ourio,
            route: DeepLinkRoute::Workspace {
                name: "dev-main_1.0".to_owned(),
                tab: None,
                focus: None,
            },
        }
    );
}

#[test]
fn parses_ourio_workspace_with_safe_tab_and_focus_query() {
    let link = parse_deep_link(
        "ourio://workspace/core?tab=build-log&focus=true",
        &DeepLinkPolicy::default(),
    )
    .expect("valid workspace link with tab and focus");
    assert_eq!(
        link,
        DeepLink {
            scheme: DeepLinkScheme::Ourio,
            route: DeepLinkRoute::Workspace {
                name: "core".to_owned(),
                tab: Some("build-log".to_owned()),
                focus: Some(true),
            },
        }
    );
}

#[test]
fn parses_ourio_workspace_with_focus_false() {
    let link = parse_deep_link(
        "ourio://workspace/core?focus=false",
        &DeepLinkPolicy::default(),
    )
    .expect("valid workspace link with focus=false");
    assert_eq!(
        link.route,
        DeepLinkRoute::Workspace {
            name: "core".to_owned(),
            tab: None,
            focus: Some(false),
        }
    );
}

#[test]
fn parses_ourio_session_link() {
    let link = parse_deep_link("ourio://session/sess-42", &DeepLinkPolicy::default())
        .expect("valid session link");
    assert_eq!(
        link,
        DeepLink {
            scheme: DeepLinkScheme::Ourio,
            route: DeepLinkRoute::Session {
                name: "sess-42".to_owned(),
                focus: None,
            },
        }
    );
}

#[test]
fn rejects_rio_compat_by_default() {
    let err = parse_deep_link("rio://workspace/dev", &DeepLinkPolicy::default())
        .expect_err("rio:// must be disabled by default");
    assert_eq!(err, DeepLinkError::CompatSchemeDisabled);
}

#[test]
fn accepts_rio_workspace_when_compat_explicitly_enabled() {
    let policy = DeepLinkPolicy {
        enable_rio_compat_scheme: true,
        ..DeepLinkPolicy::default()
    };
    let link = parse_deep_link("rio://workspace/dev?tab=editor", &policy)
        .expect("rio://workspace should succeed when enabled");
    assert_eq!(
        link,
        DeepLink {
            scheme: DeepLinkScheme::RioCompat,
            route: DeepLinkRoute::Workspace {
                name: "dev".to_owned(),
                tab: Some("editor".to_owned()),
                focus: None,
            },
        }
    );
}

#[test]
fn rejects_rio_session_even_when_compat_enabled() {
    let policy = DeepLinkPolicy {
        enable_rio_compat_scheme: true,
        ..DeepLinkPolicy::default()
    };
    let err = parse_deep_link("rio://session/s1", &policy)
        .expect_err("rio:// compat only allows workspace route");
    assert_eq!(
        err,
        DeepLinkError::UnknownRoute {
            route: "session".to_owned()
        }
    );
}

#[test]
fn rejects_ourio_scheme_when_disabled_in_policy() {
    let policy = DeepLinkPolicy {
        enable_ourio_scheme: false,
        ..DeepLinkPolicy::default()
    };
    let err =
        parse_deep_link("ourio://workspace/dev", &policy).expect_err("ourio:// disabled in policy");
    assert_eq!(
        err,
        DeepLinkError::SchemeDisabled {
            scheme: DeepLinkScheme::Ourio
        }
    );
}

#[test]
fn rejects_forbidden_command_execution_query_keys() {
    let policy = DeepLinkPolicy::default();
    for key in [
        "cmd", "exec", "command", "shell", "args", "cwd", "CMD", "Exec",
    ] {
        let uri = format!("ourio://workspace/dev?{key}=rm");
        let err = parse_deep_link(&uri, &policy)
            .expect_err(&format!("forbidden query key `{key}` must be rejected"));
        assert_eq!(
            err,
            DeepLinkError::ForbiddenQueryKey {
                key: key.to_ascii_lowercase()
            }
        );
    }
}

#[test]
fn rejects_unknown_and_duplicate_query_keys() {
    let policy = DeepLinkPolicy::default();
    assert_eq!(
        parse_deep_link("ourio://workspace/dev?foo=bar", &policy),
        Err(DeepLinkError::UnknownQueryKey {
            key: "foo".to_owned()
        })
    );
    assert_eq!(
        parse_deep_link("ourio://session/dev?tab=main", &policy),
        Err(DeepLinkError::UnknownQueryKey {
            key: "tab".to_owned()
        })
    );
    assert_eq!(
        parse_deep_link("ourio://workspace/dev?tab=a&tab=b", &policy),
        Err(DeepLinkError::DuplicateQueryKey {
            key: "tab".to_owned()
        })
    );
    assert_eq!(
        parse_deep_link("ourio://workspace/dev?focus=maybe", &policy),
        Err(DeepLinkError::InvalidQueryValue { key: "focus" })
    );
}

#[test]
fn rejects_path_traversal_and_percent_encoded_attacks() {
    let policy = DeepLinkPolicy::default();
    for uri in [
        "ourio://workspace/../etc",
        "ourio://workspace/..",
        "ourio://workspace/.",
        "ourio://workspace/a/b",
        "ourio://workspace/a\\b",
        "ourio://workspace/a%2fb",
        "ourio://workspace/a%2Fb",
        "ourio://workspace/a%5cb",
        "ourio://workspace/%2e%2e",
        "ourio://workspace/dev%00evil",
        "ourio://workspace/dev?tab=..%2fetc",
        "ourio://workspace/dev?tab=a%00b",
    ] {
        let err = parse_deep_link(uri, &policy)
            .expect_err(&format!("traversal/encoded payload `{uri}` must fail"));
        assert!(
            matches!(
                err,
                DeepLinkError::PathTraversal | DeepLinkError::InvalidCharacter { .. }
            ),
            "unexpected error for `{uri}`: {err:?}"
        );
    }
}

#[test]
fn rejects_userinfo_ports_fragments_and_unknown_schemes() {
    let policy = DeepLinkPolicy::default();
    assert_eq!(
        parse_deep_link("ourio://user@workspace/dev", &policy),
        Err(DeepLinkError::UserinfoNotAllowed)
    );
    assert_eq!(
        parse_deep_link("ourio://workspace:8080/dev", &policy),
        Err(DeepLinkError::PortNotAllowed)
    );
    assert_eq!(
        parse_deep_link("ourio://workspace/dev#section", &policy),
        Err(DeepLinkError::FragmentNotAllowed)
    );
    for uri in [
        "file:///etc/passwd",
        "javascript:alert(1)",
        "http://example.com/workspace/dev",
        "https://example.com/workspace/dev",
    ] {
        let err = parse_deep_link(uri, &policy)
            .expect_err(&format!("unsupported scheme `{uri}` must fail"));
        assert!(
            matches!(err, DeepLinkError::UnsupportedScheme { .. }),
            "unexpected error for `{uri}`: {err:?}"
        );
    }
}

#[test]
fn rejects_oversized_uri_and_control_or_bidi_characters() {
    let policy = DeepLinkPolicy::default();
    let long_name = "a".repeat(MAX_URI_BYTES);
    let long_uri = format!("ourio://workspace/{long_name}");
    assert!(matches!(
        parse_deep_link(&long_uri, &policy),
        Err(DeepLinkError::UriTooLong { .. })
    ));

    for bad_char in [
        '\0', '\n', '\r', '\x1b', '\x7f', '\u{0085}', '\u{202e}', '\u{2066}',
    ] {
        let uri = format!("ourio://workspace/dev{bad_char}x");
        assert_eq!(
            parse_deep_link(&uri, &policy),
            Err(DeepLinkError::InvalidCharacter {
                codepoint: u32::from(bad_char)
            })
        );
    }
}

#[test]
fn rejects_invalid_slugs() {
    let policy = DeepLinkPolicy::default();
    let too_long = "a".repeat(MAX_SLUG_LEN + 1);
    for bad in [
        "-leading-dash",
        ".leading-dot",
        "has space",
        "bad$char",
        &too_long,
    ] {
        let uri = format!("ourio://workspace/{bad}");
        assert_eq!(
            parse_deep_link(&uri, &policy),
            Err(DeepLinkError::InvalidSlug { field: "name" })
        );
    }
}

#[test]
fn accepts_uppercase_schemes_and_hosts() {
    let default_policy = DeepLinkPolicy::default();
    let ourio_link = parse_deep_link("OURIO://WORKSPACE/dev", &default_policy)
        .expect("uppercase OURIO://WORKSPACE should parse");
    assert_eq!(
        ourio_link,
        DeepLink {
            scheme: DeepLinkScheme::Ourio,
            route: DeepLinkRoute::Workspace {
                name: "dev".to_owned(),
                tab: None,
                focus: None,
            },
        }
    );

    let compat_policy = DeepLinkPolicy {
        enable_rio_compat_scheme: true,
        ..DeepLinkPolicy::default()
    };
    let rio_link = parse_deep_link("RIO://WORKSPACE/dev", &compat_policy)
        .expect("uppercase RIO://WORKSPACE should parse when compat enabled");
    assert_eq!(
        rio_link,
        DeepLink {
            scheme: DeepLinkScheme::RioCompat,
            route: DeepLinkRoute::Workspace {
                name: "dev".to_owned(),
                tab: None,
                focus: None,
            },
        }
    );
}

#[test]
fn rejects_double_encoding_trailing_slashes_duplicate_focus_and_empty_queries() {
    let policy = DeepLinkPolicy::default();

    assert_eq!(
        parse_deep_link("ourio://workspace/%252e%252e", &policy),
        Err(DeepLinkError::InvalidSlug { field: "name" })
    );
    assert_eq!(
        parse_deep_link("ourio://workspace/foo/", &policy),
        Err(DeepLinkError::PathTraversal)
    );
    assert_eq!(
        parse_deep_link("ourio://workspace/dev?focus=true&focus=false", &policy),
        Err(DeepLinkError::DuplicateQueryKey {
            key: "focus".to_owned()
        })
    );
    assert_eq!(
        parse_deep_link("ourio://workspace/dev?", &policy),
        Err(DeepLinkError::MalformedQuery)
    );
    assert_eq!(
        parse_deep_link("ourio://workspace/dev?&tab=a", &policy),
        Err(DeepLinkError::MalformedQuery)
    );
}
