//! Regression tests for source navigation path resolution security boundaries.

use std::fs;
use std::os::unix::fs::symlink;

use ourio_session_tools::{SessionToolError, parse_source_span, resolve_source_target};
use tempfile::tempdir;

#[test]
fn r3_f1_rejects_pre_root_parent_bounce_and_outside_symlink_into_root() {
    let outer = tempdir().unwrap();
    let canonical_outer = fs::canonicalize(outer.path()).unwrap();
    let allowed = canonical_outer.join("workspace");
    fs::create_dir(&allowed).unwrap();
    let main_rs = allowed.join("main.rs");
    fs::write(&main_rs, "fn main() {}\n").unwrap();

    let outside_dir = canonical_outer.join("outside_dir");
    fs::create_dir(&outside_dir).unwrap();
    let outside_file = canonical_outer.join("outside_file.txt");
    fs::write(&outside_file, "outside\n").unwrap();

    // Outside symlink pointing directly into allowed_root must be rejected before probing.
    let outside_jump = canonical_outer.join("jump_to_ws");
    symlink(&allowed, &outside_jump).unwrap();

    // Pre-root bounce via /etc/passwd/../../<allowed>/main.rs.
    let depth = allowed.components().count();
    let up_to_root = "../".repeat(depth + 2);
    let etc_bounce = format!(
        "/etc/passwd/{up_to_root}{}/main.rs:1:1",
        allowed.display().to_string().trim_start_matches('/')
    );
    let sibling_dir_bounce =
        format!("{}/../workspace/main.rs:1:1", outside_dir.display());
    let sibling_file_bounce =
        format!("{}/../workspace/main.rs:1:1", outside_file.display());
    let missing_sibling_bounce = format!(
        "{}/nonexistent/../workspace/main.rs:1:1",
        canonical_outer.display()
    );
    let jump_into_root = format!("{}/main.rs:1:1", outside_jump.display());

    for raw in [
        etc_bounce,
        sibling_dir_bounce,
        sibling_file_bounce,
        missing_sibling_bounce,
        jump_into_root,
    ] {
        let span = parse_source_span(&raw).unwrap();
        let err = resolve_source_target(&span, &allowed, &allowed).unwrap_err();
        assert!(
            matches!(err, SessionToolError::PathOutsideAllowedRoot),
            "expected PathOutsideAllowedRoot for {raw:?}, got {err:?}"
        );
    }
}

#[test]
fn r3_f1_rejects_missing_or_non_dir_parent_traversal_inside_root() {
    let dir = tempdir().unwrap();
    let canonical_root = fs::canonicalize(dir.path()).unwrap();
    let main_rs = canonical_root.join("main.rs");
    let other_rs = canonical_root.join("other.rs");
    let real_sub = canonical_root.join("sub");
    fs::write(&main_rs, "fn main() {}\n").unwrap();
    fs::write(&other_rs, "pub fn other() {}\n").unwrap();
    fs::create_dir(&real_sub).unwrap();

    let abs_missing =
        format!("{}/missing_subdir/../main.rs:1:1", canonical_root.display());
    let abs_file_parent = format!("{}/other.rs/../main.rs:1:1", canonical_root.display());
    let abs_file_child = format!("{}/other.rs/nested.rs:1:1", canonical_root.display());

    for raw in [
        "missing_subdir/../main.rs:1:1",
        "other.rs/../main.rs:1:1",
        "other.rs/nested.rs:1:1",
        abs_missing.as_str(),
        abs_file_parent.as_str(),
        abs_file_child.as_str(),
    ] {
        let span = parse_source_span(raw).unwrap();
        let err =
            resolve_source_target(&span, &canonical_root, &canonical_root).unwrap_err();
        assert!(
            matches!(err, SessionToolError::PathNotFound),
            "expected PathNotFound for {raw:?}, got {err:?}"
        );
    }

    // Valid existing directory traversal inside allowed_root still resolves.
    let valid_span = parse_source_span("sub/../main.rs:1:1").unwrap();
    let target =
        resolve_source_target(&valid_span, &canonical_root, &canonical_root).unwrap();
    assert_eq!(target.canonical_path, main_rs);
}
