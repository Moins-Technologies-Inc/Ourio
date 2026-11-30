//! Persistence, atomic write, permission, symlink refusal, and recovery tests.

use std::ffi::OsStr;
use std::fs;
use std::path::PathBuf;

use ourio_workspace::{
    LoadOutcome, Workspace, WorkspaceAppearance, WorkspaceError, WorkspaceId,
    WorkspaceLayout, WorkspaceRegistry, WorkspaceStore, resolve_config_path,
};
use tempfile::TempDir;

#[test]
fn resolve_config_path_prefers_xdg_then_home() {
    let xdg_path = resolve_config_path(
        Some(OsStr::new("/var/xdg")),
        Some(OsStr::new("/srv/users/example")),
    )
    .expect("xdg path");
    assert_eq!(xdg_path, PathBuf::from("/var/xdg/ourio/workspaces.toml"));

    let fallback = resolve_config_path(None, Some(OsStr::new("/srv/users/example")))
        .expect("home fallback");
    assert_eq!(
        fallback,
        PathBuf::from("/srv/users/example/.config/ourio/workspaces.toml")
    );

    let empty_xdg =
        resolve_config_path(Some(OsStr::new("")), Some(OsStr::new("/srv/users/example")))
            .expect("empty xdg falls back to home");
    assert_eq!(
        empty_xdg,
        PathBuf::from("/srv/users/example/.config/ourio/workspaces.toml")
    );

    let missing = resolve_config_path(None, None);
    assert!(matches!(missing, Err(WorkspaceError::MissingConfigDir)));
}

#[test]
fn save_and_load_round_trip_preserves_order_and_all_fields() {
    let tmp = TempDir::new().expect("tempdir");
    let config_path = tmp.path().join("ourio").join("workspaces.toml");
    let store = WorkspaceStore::new(config_path);

    let mut reg = WorkspaceRegistry::new();
    let ws1 = Workspace::new(WorkspaceId::new("ops").expect("id"), "Operations")
        .expect("ws1")
        .with_appearance(WorkspaceAppearance {
            icon: Some("server".to_owned()),
            accent_color: Some("#10b981".to_owned()),
            theme: Some("emerald".to_owned()),
        })
        .expect("appearance")
        .with_layout(WorkspaceLayout {
            zellij_session: Some("ops-main".to_owned()),
            layout_file: Some(PathBuf::from("/opt/ourio/ops.kdl")),
            layout_preset: Some("monitor".to_owned()),
            default_cwd: Some(PathBuf::from("/srv/ops")),
        })
        .expect("layout");
    let ws2 =
        Workspace::new(WorkspaceId::new("dev").expect("id"), "Development").expect("ws2");

    reg.create(ws1).expect("create ops");
    reg.create(ws2).expect("create dev");

    store.save(&reg).expect("save");

    let strict = store.load_strict().expect("strict load");
    assert_eq!(strict, reg);

    let recovered = store.load_or_recover();
    assert_eq!(recovered, LoadOutcome::Loaded(reg));
}

#[cfg(unix)]
#[test]
fn save_enforces_0700_dir_and_0600_file_permissions() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = TempDir::new().expect("tempdir");
    let dir = tmp.path().join("ourio");
    let config_path = dir.join("workspaces.toml");
    let store = WorkspaceStore::new(config_path.clone());

    let mut reg = WorkspaceRegistry::new();
    reg.create(Workspace::new(WorkspaceId::new("a").expect("id"), "Alpha").expect("ws"))
        .expect("create");

    store.save(&reg).expect("save");

    let dir_mode = fs::metadata(&dir).expect("dir meta").permissions().mode() & 0o777;
    let file_mode = fs::metadata(&config_path)
        .expect("file meta")
        .permissions()
        .mode()
        & 0o777;

    assert_eq!(dir_mode, 0o700, "expected 0700 dir, got {dir_mode:o}");
    assert_eq!(file_mode, 0o600, "expected 0600 file, got {file_mode:o}");
}

#[test]
fn atomic_overwrite_leaves_no_temp_files_and_updates_content() {
    let tmp = TempDir::new().expect("tempdir");
    let dir = tmp.path().join("ourio");
    let config_path = dir.join("workspaces.toml");
    let store = WorkspaceStore::new(config_path);

    let mut reg1 = WorkspaceRegistry::new();
    reg1.create(
        Workspace::new(WorkspaceId::new("first").expect("id"), "First").expect("ws"),
    )
    .expect("create");
    store.save(&reg1).expect("save 1");

    let mut reg2 = WorkspaceRegistry::new();
    reg2.create(
        Workspace::new(WorkspaceId::new("second").expect("id"), "Second").expect("ws"),
    )
    .expect("create");
    store.save(&reg2).expect("save 2");

    let loaded = store.load_strict().expect("load 2");
    assert_eq!(loaded, reg2);

    let entries: Vec<String> = fs::read_dir(&dir)
        .expect("read_dir")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(entries, vec!["workspaces.toml".to_owned()]);
}

#[cfg(unix)]
#[test]
fn refuses_symlink_on_file_and_parent_dir() {
    use std::os::unix::fs::symlink;

    let tmp = TempDir::new().expect("tempdir");
    let target = tmp.path().join("target.toml");
    fs::write(&target, "original-sentinel").expect("write target");

    let dir = tmp.path().join("ourio");
    fs::create_dir_all(&dir).expect("create dir");
    let link_path = dir.join("workspaces.toml");
    symlink(&target, &link_path).expect("create file symlink");

    let store = WorkspaceStore::new(link_path);
    let reg = WorkspaceRegistry::new();

    assert!(matches!(
        store.save(&reg),
        Err(WorkspaceError::SymlinkRefused { .. })
    ));
    assert_eq!(
        fs::read_to_string(&target).expect("read target"),
        "original-sentinel",
        "symlink target must never be modified"
    );

    assert!(matches!(
        store.load_strict(),
        Err(WorkspaceError::SymlinkRefused { .. })
    ));

    match store.load_or_recover() {
        LoadOutcome::RecoveredEmpty {
            registry,
            diagnostic,
        } => {
            assert!(registry.is_empty());
            assert!(diagnostic.preserved_original);
        }
        other => panic!("expected RecoveredEmpty for symlink, got {other:?}"),
    }

    // Also refuse symlinked parent directory.
    let real_dir = tmp.path().join("real-dir");
    fs::create_dir_all(&real_dir).expect("real dir");
    let link_dir = tmp.path().join("link-dir");
    symlink(&real_dir, &link_dir).expect("dir symlink");

    let dir_store = WorkspaceStore::new(link_dir.join("workspaces.toml"));
    assert!(matches!(
        dir_store.save(&reg),
        Err(WorkspaceError::SymlinkRefused { .. })
    ));
}

#[test]
fn missing_file_initializes_empty_without_writing() {
    let tmp = TempDir::new().expect("tempdir");
    let config_path = tmp.path().join("ourio").join("workspaces.toml");
    let store = WorkspaceStore::new(config_path.clone());

    let outcome = store.load_or_recover();
    assert_eq!(
        outcome,
        LoadOutcome::InitializedEmpty(WorkspaceRegistry::new())
    );
    assert!(!config_path.exists());
}

#[test]
fn malformed_toml_recovers_safely_without_overwriting_user_file() {
    let tmp = TempDir::new().expect("tempdir");
    let dir = tmp.path().join("ourio");
    fs::create_dir_all(&dir).expect("create dir");
    let config_path = dir.join("workspaces.toml");
    let broken = "version = 1\n[[workspaces]\nid = \"unclosed\"\n";
    fs::write(&config_path, broken).expect("write broken");

    let store = WorkspaceStore::new(config_path.clone());
    let err = store.load_strict().expect_err("must fail strict parse");
    assert!(matches!(
        err,
        WorkspaceError::ParseConfig { line: Some(_), .. }
    ));

    match store.load_or_recover() {
        LoadOutcome::RecoveredEmpty {
            registry,
            diagnostic,
        } => {
            assert!(registry.is_empty());
            assert!(diagnostic.preserved_original);
            assert!(diagnostic.line.is_some());
            assert_eq!(diagnostic.path, config_path);
        }
        other => panic!("expected RecoveredEmpty, got {other:?}"),
    }

    assert_eq!(
        fs::read_to_string(&config_path).expect("read broken"),
        broken,
        "broken user config must not be overwritten"
    );
}

#[test]
fn duplicate_ids_in_toml_fail_with_diagnostics_and_preserve_file() {
    let tmp = TempDir::new().expect("tempdir");
    let dir = tmp.path().join("ourio");
    fs::create_dir_all(&dir).expect("create dir");
    let config_path = dir.join("workspaces.toml");
    let dup_toml = r#"version = 1

[[workspaces]]
id = "dup"
name = "First"

[[workspaces]]
id = "dup"
name = "Second"
"#;
    fs::write(&config_path, dup_toml).expect("write dup");

    let store = WorkspaceStore::new(config_path.clone());
    assert!(matches!(
        store.load_strict(),
        Err(WorkspaceError::DuplicateId { .. })
    ));

    match store.load_or_recover() {
        LoadOutcome::RecoveredEmpty {
            registry,
            diagnostic,
        } => {
            assert!(registry.is_empty());
            assert!(diagnostic.preserved_original);
            assert!(diagnostic.detail.contains("dup"));
        }
        other => panic!("expected RecoveredEmpty, got {other:?}"),
    }

    assert_eq!(
        fs::read_to_string(&config_path).expect("read dup"),
        dup_toml
    );
}

#[test]
fn unsupported_schema_version_recovers_safely() {
    let tmp = TempDir::new().expect("tempdir");
    let dir = tmp.path().join("ourio");
    fs::create_dir_all(&dir).expect("create dir");
    let config_path = dir.join("workspaces.toml");
    let future_toml = "version = 99\n";
    fs::write(&config_path, future_toml).expect("write future");

    let store = WorkspaceStore::new(config_path.clone());
    assert!(matches!(
        store.load_strict(),
        Err(WorkspaceError::ParseConfig { .. })
    ));

    match store.load_or_recover() {
        LoadOutcome::RecoveredEmpty {
            registry,
            diagnostic,
        } => {
            assert!(registry.is_empty());
            assert!(diagnostic.preserved_original);
        }
        other => panic!("expected RecoveredEmpty, got {other:?}"),
    }

    assert_eq!(
        fs::read_to_string(&config_path).expect("read future"),
        future_toml
    );
}

#[test]
fn resolve_config_path_ignores_relative_and_traversal_env_dirs() {
    let rel_xdg = resolve_config_path(
        Some(OsStr::new("relative/xdg")),
        Some(OsStr::new("/srv/users/example")),
    )
    .expect("relative xdg falls back to valid home");
    assert_eq!(
        rel_xdg,
        PathBuf::from("/srv/users/example/.config/ourio/workspaces.toml")
    );

    let traversal_xdg = resolve_config_path(
        Some(OsStr::new("/var/xdg/../etc")),
        Some(OsStr::new("/srv/users/example")),
    )
    .expect("traversal xdg falls back to valid home");
    assert_eq!(
        traversal_xdg,
        PathBuf::from("/srv/users/example/.config/ourio/workspaces.toml")
    );

    let both_bad = resolve_config_path(
        Some(OsStr::new("relative/xdg")),
        Some(OsStr::new("/srv/users/../root")),
    );
    assert!(matches!(both_bad, Err(WorkspaceError::MissingConfigDir)));

    let rel_home = resolve_config_path(None, Some(OsStr::new("relative/home")));
    assert!(matches!(rel_home, Err(WorkspaceError::MissingConfigDir)));
}

#[test]
fn refuses_relative_and_parent_traversal_store_paths() {
    let tmp = TempDir::new().expect("tempdir");
    let reg = WorkspaceRegistry::new();

    for bad_path in [
        PathBuf::from("ourio/workspaces.toml"),
        tmp.path()
            .join("sub")
            .join("..")
            .join("ourio")
            .join("workspaces.toml"),
    ] {
        let store = WorkspaceStore::new(bad_path.clone());
        assert!(
            matches!(
                store.save(&reg),
                Err(WorkspaceError::InvalidPath {
                    field: "config_path",
                    ..
                })
            ),
            "save must reject {bad_path:?}"
        );
        assert!(
            matches!(
                store.load_strict(),
                Err(WorkspaceError::InvalidPath {
                    field: "config_path",
                    ..
                })
            ),
            "load_strict must reject {bad_path:?}"
        );
        match store.load_or_recover() {
            LoadOutcome::RecoveredEmpty {
                registry,
                diagnostic,
            } => {
                assert!(registry.is_empty());
                assert!(diagnostic.preserved_original);
            }
            other => panic!("expected RecoveredEmpty for {bad_path:?}, got {other:?}"),
        }
    }
}

#[cfg(unix)]
#[test]
fn refuses_symlinked_ancestor_xdg_dir_and_leaves_victim_untouched() {
    use std::os::unix::fs::symlink;

    let tmp = TempDir::new().expect("tempdir");
    let victim = tmp.path().join("victim");
    fs::create_dir_all(&victim).expect("create victim");

    let xdg_link = tmp.path().join("xdg-config");
    symlink(&victim, &xdg_link).expect("create xdg symlink");

    let store = WorkspaceStore::new(xdg_link.join("ourio").join("workspaces.toml"));
    let reg = WorkspaceRegistry::new();

    assert!(matches!(
        store.save(&reg),
        Err(WorkspaceError::SymlinkRefused { .. })
    ));
    assert!(
        !victim.join("ourio").exists(),
        "victim directory must remain untouched on save"
    );

    assert!(matches!(
        store.load_strict(),
        Err(WorkspaceError::SymlinkRefused { .. })
    ));

    match store.load_or_recover() {
        LoadOutcome::RecoveredEmpty {
            registry,
            diagnostic,
        } => {
            assert!(registry.is_empty());
            assert!(diagnostic.preserved_original);
        }
        other => panic!("expected RecoveredEmpty for symlinked ancestor, got {other:?}"),
    }

    // Even when a file exists inside the victim directory, all operations must refuse the symlinked ancestor.
    let victim_ourio = victim.join("ourio");
    fs::create_dir_all(&victim_ourio).expect("create victim ourio");
    let victim_file = victim_ourio.join("workspaces.toml");
    fs::write(&victim_file, "version = 1\n").expect("write victim file");

    assert!(matches!(
        store.save(&reg),
        Err(WorkspaceError::SymlinkRefused { .. })
    ));
    assert!(matches!(
        store.load_strict(),
        Err(WorkspaceError::SymlinkRefused { .. })
    ));
    assert!(matches!(
        store.load_or_recover(),
        LoadOutcome::RecoveredEmpty { .. }
    ));
    assert_eq!(
        fs::read_to_string(&victim_file).expect("read victim file"),
        "version = 1\n",
        "victim file must remain untouched"
    );
}

#[test]
fn domain_invalid_toml_fields_return_typed_errors_and_preserve_file() {
    let tmp = TempDir::new().expect("tempdir");
    let dir = tmp.path().join("ourio");
    fs::create_dir_all(&dir).expect("create dir");
    let config_path = dir.join("workspaces.toml");
    let store = WorkspaceStore::new(config_path.clone());

    let bad_color = r#"version = 1

[[workspaces]]
id = "work"
name = "Work"

[workspaces.appearance]
accent_color = "not-a-hex"
"#;
    fs::write(&config_path, bad_color).expect("write bad color");
    assert!(matches!(
        store.load_strict(),
        Err(WorkspaceError::InvalidField {
            field: "accent_color",
            ..
        })
    ));
    assert!(matches!(
        store.load_or_recover(),
        LoadOutcome::RecoveredEmpty { .. }
    ));
    assert_eq!(
        fs::read_to_string(&config_path).expect("read bad color"),
        bad_color
    );

    let bad_id = r#"version = 1

[[workspaces]]
id = "bad/id"
name = "Work"
"#;
    fs::write(&config_path, bad_id).expect("write bad id");
    assert!(matches!(
        store.load_strict(),
        Err(WorkspaceError::InvalidId { .. })
    ));
    assert!(matches!(
        store.load_or_recover(),
        LoadOutcome::RecoveredEmpty { .. }
    ));
    assert_eq!(
        fs::read_to_string(&config_path).expect("read bad id"),
        bad_id
    );

    let bad_cwd = r#"version = 1

[[workspaces]]
id = "work"
name = "Work"

[workspaces.layout]
default_cwd = "/srv/../etc"
"#;
    fs::write(&config_path, bad_cwd).expect("write bad cwd");
    assert!(matches!(
        store.load_strict(),
        Err(WorkspaceError::InvalidPath {
            field: "default_cwd",
            ..
        })
    ));
    assert!(matches!(
        store.load_or_recover(),
        LoadOutcome::RecoveredEmpty { .. }
    ));
    assert_eq!(
        fs::read_to_string(&config_path).expect("read bad cwd"),
        bad_cwd
    );
}
