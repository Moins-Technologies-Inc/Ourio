//! Unit and integration tests for workspace model, validation, CRUD, ordering, and isolation.

use std::path::PathBuf;

use ourio_workspace::{
    Workspace, WorkspaceAppearance, WorkspaceError, WorkspaceId, WorkspaceLayout,
    WorkspaceRegistry,
};

fn make_workspace(id: &str, name: &str) -> Workspace {
    let ws_id = WorkspaceId::new(id).expect("valid workspace id");
    Workspace::new(ws_id, name).expect("valid workspace")
}

#[test]
fn workspace_id_accepts_valid_slugs() {
    let id = WorkspaceId::new("work-main_01").expect("valid slug");
    assert_eq!(id.as_str(), "work-main_01");
    assert_eq!(id.to_string(), "work-main_01");
}

#[test]
fn workspace_id_rejects_empty_whitespace_control_and_separators() {
    for bad in [
        "",
        "   ",
        " lead",
        "trail ",
        "has space",
        "bad/slash",
        "bad\\slash",
        "ctrl\nchar",
        "ctrl\0nul",
        "ctrl\ttab",
        &"a".repeat(65),
    ] {
        let err = WorkspaceId::new(bad).expect_err("should reject invalid id");
        assert!(
            matches!(err, WorkspaceError::InvalidId { .. }),
            "expected InvalidId for {bad:?}, got {err:?}"
        );
    }
}

#[test]
fn workspace_name_rejects_empty_surrounding_whitespace_and_control_chars() {
    let id = WorkspaceId::new("w1").expect("valid id");
    for bad in [
        "",
        "   ",
        " leading",
        "trailing ",
        "line\nbreak",
        "null\0byte",
        "tab\tchar",
        &"x".repeat(129),
    ] {
        let err =
            Workspace::new(id.clone(), bad).expect_err("should reject invalid name");
        assert!(
            matches!(err, WorkspaceError::InvalidName { .. }),
            "expected InvalidName for {bad:?}, got {err:?}"
        );
    }
}

#[test]
fn workspace_appearance_validates_accent_color_and_fields() {
    let ws = make_workspace("design", "Design");
    let valid = WorkspaceAppearance {
        icon: Some("palette".to_owned()),
        accent_color: Some("#3b82f6".to_owned()),
        theme: Some("ouro-dark".to_owned()),
    };
    let updated = ws
        .clone()
        .with_appearance(valid.clone())
        .expect("valid appearance");
    assert_eq!(updated.appearance(), &valid);

    let valid_alpha = WorkspaceAppearance {
        accent_color: Some("#3B82F6CC".to_owned()),
        ..WorkspaceAppearance::default()
    };
    assert!(ws.clone().with_appearance(valid_alpha).is_ok());

    for bad_color in ["3b82f6", "#fff", "#zzzzzz", "#1234567", "#123456\n", ""] {
        let bad = WorkspaceAppearance {
            accent_color: Some(bad_color.to_owned()),
            ..WorkspaceAppearance::default()
        };
        let err = ws
            .clone()
            .with_appearance(bad)
            .expect_err("should reject bad accent color");
        assert!(
            matches!(
                err,
                WorkspaceError::InvalidField {
                    field: "accent_color",
                    ..
                }
            ),
            "expected InvalidField(accent_color) for {bad_color:?}, got {err:?}"
        );
    }

    let bad_theme = WorkspaceAppearance {
        theme: Some("bad\ntheme".to_owned()),
        ..WorkspaceAppearance::default()
    };
    assert!(matches!(
        ws.clone().with_appearance(bad_theme),
        Err(WorkspaceError::InvalidField { field: "theme", .. })
    ));

    let bad_icon = WorkspaceAppearance {
        icon: Some("   ".to_owned()),
        ..WorkspaceAppearance::default()
    };
    assert!(matches!(
        ws.with_appearance(bad_icon),
        Err(WorkspaceError::InvalidField { field: "icon", .. })
    ));
}

#[test]
fn workspace_layout_validates_session_and_paths() {
    let ws = make_workspace("code", "Code");
    let valid = WorkspaceLayout {
        zellij_session: Some("code-session".to_owned()),
        layout_file: Some(PathBuf::from("/opt/ourio/layouts/dev.kdl")),
        layout_preset: Some("dev-grid".to_owned()),
        default_cwd: Some(PathBuf::from("/srv/projects/ourio")),
    };
    let updated = ws.clone().with_layout(valid.clone()).expect("valid layout");
    assert_eq!(updated.layout(), &valid);

    let bad_relative_cwd = WorkspaceLayout {
        default_cwd: Some(PathBuf::from("relative/dir")),
        ..WorkspaceLayout::default()
    };
    assert!(matches!(
        ws.clone().with_layout(bad_relative_cwd),
        Err(WorkspaceError::InvalidPath {
            field: "default_cwd",
            ..
        })
    ));

    let bad_ctrl_cwd = WorkspaceLayout {
        default_cwd: Some(PathBuf::from("/tmp/bad\npath")),
        ..WorkspaceLayout::default()
    };
    assert!(matches!(
        ws.clone().with_layout(bad_ctrl_cwd),
        Err(WorkspaceError::InvalidPath {
            field: "default_cwd",
            ..
        })
    ));

    let bad_relative_layout = WorkspaceLayout {
        layout_file: Some(PathBuf::from("layouts/dev.kdl")),
        ..WorkspaceLayout::default()
    };
    assert!(matches!(
        ws.clone().with_layout(bad_relative_layout),
        Err(WorkspaceError::InvalidPath {
            field: "layout_file",
            ..
        })
    ));

    let bad_session = WorkspaceLayout {
        zellij_session: Some("bad/session".to_owned()),
        ..WorkspaceLayout::default()
    };
    assert!(matches!(
        ws.clone().with_layout(bad_session),
        Err(WorkspaceError::InvalidField {
            field: "zellij_session",
            ..
        })
    ));

    let bad_preset = WorkspaceLayout {
        layout_preset: Some("bad\0preset".to_owned()),
        ..WorkspaceLayout::default()
    };
    assert!(matches!(
        ws.with_layout(bad_preset),
        Err(WorkspaceError::InvalidField {
            field: "layout_preset",
            ..
        })
    ));
}

#[test]
fn validate_path_rejects_parent_dir_cur_dir_and_non_utf8() {
    let ws = make_workspace("paths", "Paths");

    for bad_path in [
        PathBuf::from("/srv/work/../etc"),
        PathBuf::from("/srv/./work"),
        PathBuf::from("/srv/work/.."),
    ] {
        let bad_cwd = WorkspaceLayout {
            default_cwd: Some(bad_path.clone()),
            ..WorkspaceLayout::default()
        };
        assert!(
            matches!(
                ws.clone().with_layout(bad_cwd),
                Err(WorkspaceError::InvalidPath {
                    field: "default_cwd",
                    ..
                })
            ),
            "expected InvalidPath for default_cwd {bad_path:?}"
        );

        let bad_layout_file = WorkspaceLayout {
            layout_file: Some(bad_path.clone()),
            ..WorkspaceLayout::default()
        };
        assert!(
            matches!(
                ws.clone().with_layout(bad_layout_file),
                Err(WorkspaceError::InvalidPath {
                    field: "layout_file",
                    ..
                })
            ),
            "expected InvalidPath for layout_file {bad_path:?}"
        );
    }

    #[cfg(unix)]
    {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;

        let non_utf8 =
            PathBuf::from(OsString::from_vec(vec![b'/', b't', b'm', b'p', b'/', 0xff]));
        let bad_utf8 = WorkspaceLayout {
            default_cwd: Some(non_utf8),
            ..WorkspaceLayout::default()
        };
        assert!(matches!(
            ws.with_layout(bad_utf8),
            Err(WorkspaceError::InvalidPath {
                field: "default_cwd",
                ..
            })
        ));
    }
}

#[test]
fn validate_identifier_like_rejects_dot_and_double_dot() {
    let ws = make_workspace("ident", "Ident");

    for bad in [".", "..", "foo..bar", "..lead", "trail.."] {
        let bad_session = WorkspaceLayout {
            zellij_session: Some(bad.to_owned()),
            ..WorkspaceLayout::default()
        };
        assert!(
            matches!(
                ws.clone().with_layout(bad_session),
                Err(WorkspaceError::InvalidField {
                    field: "zellij_session",
                    ..
                })
            ),
            "expected InvalidField for zellij_session {bad:?}"
        );

        let bad_preset = WorkspaceLayout {
            layout_preset: Some(bad.to_owned()),
            ..WorkspaceLayout::default()
        };
        assert!(
            matches!(
                ws.clone().with_layout(bad_preset),
                Err(WorkspaceError::InvalidField {
                    field: "layout_preset",
                    ..
                })
            ),
            "expected InvalidField for layout_preset {bad:?}"
        );
    }
}

#[test]
fn serde_deserialize_rejects_unvalidated_workspace_id_and_workspace() {
    #[derive(serde::Deserialize)]
    struct IdWrap {
        #[allow(dead_code)]
        id: WorkspaceId,
    }

    for bad_id in ["", "bad/id", "has space", "ctrl\nid"] {
        let raw = format!("id = {bad_id:?}\n");
        assert!(
            toml::from_str::<IdWrap>(&raw).is_err(),
            "WorkspaceId must reject unvalidated deserialization of {bad_id:?}"
        );
    }

    let invalid_workspaces = [
        "id = \"bad/id\"\nname = \"Valid\"\n",
        "id = \"good\"\nname = \"   \"\n",
        "id = \"good\"\nname = \"Valid\"\n[appearance]\naccent_color = \"not-hex\"\n",
        "id = \"good\"\nname = \"Valid\"\n[layout]\ndefault_cwd = \"/srv/../etc\"\n",
    ];
    for raw in invalid_workspaces {
        assert!(
            toml::from_str::<Workspace>(raw).is_err(),
            "Workspace must reject unvalidated deserialization of:\n{raw}"
        );
    }

    let valid_toml = "id = \"ok-1\"\nname = \"Okay\"\n";
    let parsed: Workspace =
        toml::from_str(valid_toml).expect("valid workspace deserializes");
    assert_eq!(parsed.id().as_str(), "ok-1");
    assert_eq!(parsed.name(), "Okay");
}

#[test]
fn registry_crud_and_lookup_preserve_order() {
    let mut reg = WorkspaceRegistry::new();
    assert!(reg.is_empty());

    reg.create(make_workspace("alpha", "Alpha"))
        .expect("create alpha");
    reg.create(make_workspace("beta", "Beta"))
        .expect("create beta");
    reg.create(make_workspace("gamma", "Gamma"))
        .expect("create gamma");

    assert_eq!(reg.len(), 3);
    let ids: Vec<&str> = reg.list().iter().map(|w| w.id().as_str()).collect();
    assert_eq!(ids, vec!["alpha", "beta", "gamma"]);

    let beta_id = WorkspaceId::new("beta").expect("id");
    assert_eq!(reg.get(&beta_id).expect("beta exists").name(), "Beta");
    assert_eq!(
        reg.get_by_name("BETA")
            .expect("case-insensitive lookup")
            .id(),
        &beta_id
    );

    reg.rename(&beta_id, "Beta Renamed").expect("rename beta");
    assert_eq!(reg.get(&beta_id).expect("beta").name(), "Beta Renamed");

    // Same-workspace case-only rename is allowed.
    reg.rename(&beta_id, "beta renamed")
        .expect("self case rename");
    assert_eq!(reg.get(&beta_id).expect("beta").name(), "beta renamed");

    let deleted = reg.delete(&beta_id).expect("delete beta");
    assert_eq!(deleted.id(), &beta_id);
    assert!(reg.get(&beta_id).is_none());
    let ids_after: Vec<&str> = reg.list().iter().map(|w| w.id().as_str()).collect();
    assert_eq!(ids_after, vec!["alpha", "gamma"]);
}

#[test]
fn registry_rejects_duplicate_ids_and_name_collisions() {
    let mut reg = WorkspaceRegistry::new();
    reg.create(make_workspace("alpha", "Alpha"))
        .expect("create alpha");
    reg.create(make_workspace("beta", "Beta"))
        .expect("create beta");

    let dup_id = reg.create(make_workspace("alpha", "Different"));
    assert!(matches!(dup_id, Err(WorkspaceError::DuplicateId { .. })));

    let dup_name = reg.create(make_workspace("gamma", "alpha"));
    assert!(matches!(
        dup_name,
        Err(WorkspaceError::DuplicateName { .. })
    ));

    let beta_id = WorkspaceId::new("beta").expect("id");
    let rename_collision = reg.rename(&beta_id, "ALPHA");
    assert!(matches!(
        rename_collision,
        Err(WorkspaceError::DuplicateName { .. })
    ));

    let from_dup = WorkspaceRegistry::from_workspaces(vec![
        make_workspace("w1", "One"),
        make_workspace("w1", "Two"),
    ]);
    assert!(matches!(from_dup, Err(WorkspaceError::DuplicateId { .. })));

    let from_dup_name = WorkspaceRegistry::from_workspaces(vec![
        make_workspace("w1", "Same"),
        make_workspace("w2", "same"),
    ]);
    assert!(matches!(
        from_dup_name,
        Err(WorkspaceError::DuplicateName { .. })
    ));
}

#[test]
fn registry_reordering_move_to_and_swap() {
    let mut reg = WorkspaceRegistry::new();
    reg.create(make_workspace("a", "A")).expect("a");
    reg.create(make_workspace("b", "B")).expect("b");
    reg.create(make_workspace("c", "C")).expect("c");
    reg.create(make_workspace("d", "D")).expect("d");

    let a = WorkspaceId::new("a").expect("a");
    let c = WorkspaceId::new("c").expect("c");
    let d = WorkspaceId::new("d").expect("d");

    reg.move_to(&d, 1).expect("move d to 1");
    let order: Vec<&str> = reg.list().iter().map(|w| w.id().as_str()).collect();
    assert_eq!(order, vec!["a", "d", "b", "c"]);

    reg.move_to(&a, 3).expect("move a to 3");
    let order: Vec<&str> = reg.list().iter().map(|w| w.id().as_str()).collect();
    assert_eq!(order, vec!["d", "b", "c", "a"]);

    reg.swap(&d, &c).expect("swap d and c");
    let order: Vec<&str> = reg.list().iter().map(|w| w.id().as_str()).collect();
    assert_eq!(order, vec!["c", "b", "d", "a"]);

    reg.swap_indices(0, 3).expect("swap 0 and 3");
    let order: Vec<&str> = reg.list().iter().map(|w| w.id().as_str()).collect();
    assert_eq!(order, vec!["a", "b", "d", "c"]);

    assert!(matches!(
        reg.move_to(&a, 4),
        Err(WorkspaceError::IndexOutOfBounds { index: 4, len: 4 })
    ));
    assert!(matches!(
        reg.swap_indices(0, 4),
        Err(WorkspaceError::IndexOutOfBounds { index: 4, len: 4 })
    ));
}

#[test]
fn registry_isolates_per_workspace_session_and_theme_metadata() {
    let mut reg = WorkspaceRegistry::new();
    let work_id = WorkspaceId::new("work").expect("work");
    let personal_id = WorkspaceId::new("personal").expect("personal");

    reg.create(make_workspace("work", "Work")).expect("work");
    reg.create(make_workspace("personal", "Personal"))
        .expect("personal");

    reg.update_appearance(
        &work_id,
        WorkspaceAppearance {
            icon: Some("briefcase".to_owned()),
            accent_color: Some("#2563eb".to_owned()),
            theme: Some("work-dark".to_owned()),
        },
    )
    .expect("update work appearance");

    reg.update_layout(
        &work_id,
        WorkspaceLayout {
            zellij_session: Some("work-zellij".to_owned()),
            layout_file: Some(PathBuf::from("/etc/ourio/work.kdl")),
            layout_preset: Some("ide".to_owned()),
            default_cwd: Some(PathBuf::from("/srv/work")),
        },
    )
    .expect("update work layout");

    reg.set_default_cwd(&personal_id, Some(PathBuf::from("/srv/personal")))
        .expect("set personal cwd");

    let work = reg.get(&work_id).expect("work");
    let personal = reg.get(&personal_id).expect("personal");

    assert_eq!(work.appearance().theme.as_deref(), Some("work-dark"));
    assert_eq!(work.layout().zellij_session.as_deref(), Some("work-zellij"));
    assert_eq!(
        work.layout().default_cwd.as_deref(),
        Some(PathBuf::from("/srv/work").as_path())
    );

    assert_eq!(personal.appearance().theme, None);
    assert_eq!(personal.appearance().accent_color, None);
    assert_eq!(personal.layout().zellij_session, None);
    assert_eq!(
        personal.layout().default_cwd.as_deref(),
        Some(PathBuf::from("/srv/personal").as_path())
    );
}
