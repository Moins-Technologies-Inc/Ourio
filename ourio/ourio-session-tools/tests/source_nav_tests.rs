//! Integration tests for modifier-click source navigation and safe editor launch specs.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use ourio_session_tools::{
    EditorTemplate, LocationArgStyle, SessionToolError, SourceSpan, build_editor_launch,
    parse_source_span, resolve_source_target,
};
use tempfile::tempdir;

fn make_executable(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, "#!/bin/true\n").unwrap();
    let mut perms = fs::metadata(&path).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&path, perms).unwrap();
    path
}

#[test]
fn parse_plain_path() {
    let span = parse_source_span("src/main.rs").unwrap();
    assert_eq!(
        span,
        SourceSpan {
            path: "src/main.rs".to_string(),
            line: None,
            column: None,
        }
    );
}

#[test]
fn parse_path_with_line_and_col() {
    let span = parse_source_span("src/lib.rs:42:7").unwrap();
    assert_eq!(
        span,
        SourceSpan {
            path: "src/lib.rs".to_string(),
            line: Some(42),
            column: Some(7),
        }
    );
}

#[test]
fn parse_path_with_line_only() {
    let span = parse_source_span("crates/app/src/mod.rs:128").unwrap();
    assert_eq!(
        span,
        SourceSpan {
            path: "crates/app/src/mod.rs".to_string(),
            line: Some(128),
            column: None,
        }
    );
}

#[test]
fn parse_rust_diagnostic_arrow_prefix() {
    let span = parse_source_span("  --> src/source_nav.rs:19:5 ").unwrap();
    assert_eq!(
        span,
        SourceSpan {
            path: "src/source_nav.rs".to_string(),
            line: Some(19),
            column: Some(5),
        }
    );
}

#[test]
fn parse_parenthesized_line_and_col() {
    let span = parse_source_span("src/parser.rs(88,12)").unwrap();
    assert_eq!(
        span,
        SourceSpan {
            path: "src/parser.rs".to_string(),
            line: Some(88),
            column: Some(12),
        }
    );

    let line_only = parse_source_span("src/parser.rs(88)").unwrap();
    assert_eq!(
        line_only,
        SourceSpan {
            path: "src/parser.rs".to_string(),
            line: Some(88),
            column: None,
        }
    );
}

#[test]
fn reject_empty_and_control_and_bidi_spans() {
    for bad in [
        "",
        "   ",
        "src/lib.rs\0:1:1",
        "src/\x1b[31mlib.rs:1:1",
        "src/\u{202E}lib.rs:1:1",
        "src/\u{2066}lib.rs:1:1",
        "src/lib.rs:0:1",
        "src/lib.rs:1:0",
    ] {
        let err = parse_source_span(bad).unwrap_err();
        assert!(
            matches!(err, SessionToolError::InvalidSourceSpan { .. }),
            "expected InvalidSourceSpan for {bad:?}, got {err:?}"
        );
    }
}

#[test]
fn reject_leading_dash_flag_injection() {
    for bad in ["-rf", "--help", "-o:10:2", "--> --eval=1:2:3"] {
        let err = parse_source_span(bad).unwrap_err();
        assert!(
            matches!(err, SessionToolError::InvalidSourceSpan { .. }),
            "expected InvalidSourceSpan for {bad:?}, got {err:?}"
        );
    }
}

#[test]
fn resolve_relative_path_within_allowed_root() {
    let root = tempdir().unwrap();
    let canonical_root = fs::canonicalize(root.path()).unwrap();
    let sub = canonical_root.join("src");
    fs::create_dir_all(&sub).unwrap();
    let file = sub.join("lib.rs");
    fs::write(&file, "pub fn ok() {}\n").unwrap();

    let span = parse_source_span("lib.rs:1:5").unwrap();
    let resolved = resolve_source_target(&span, &sub, &canonical_root).unwrap();
    assert_eq!(resolved.canonical_path, fs::canonicalize(&file).unwrap());
    assert_eq!(resolved.line, Some(1));
    assert_eq!(resolved.column, Some(5));
}

#[test]
fn reject_parent_traversal_escaping_allowed_root() {
    let outer = tempdir().unwrap();
    let canonical_outer = fs::canonicalize(outer.path()).unwrap();
    let secret_file = canonical_outer.join("outside.txt");
    fs::write(&secret_file, "outside").unwrap();

    let allowed = canonical_outer.join("project");
    let sub = allowed.join("src");
    fs::create_dir_all(&sub).unwrap();

    let span = parse_source_span("../../outside.txt:1:1").unwrap();
    let err = resolve_source_target(&span, &sub, &allowed).unwrap_err();
    assert!(matches!(err, SessionToolError::PathOutsideAllowedRoot));
}

#[test]
fn reject_symlink_file_escaping_allowed_root() {
    let outer = tempdir().unwrap();
    let canonical_outer = fs::canonicalize(outer.path()).unwrap();
    let outside = canonical_outer.join("outside.rs");
    fs::write(&outside, "fn nope() {}\n").unwrap();

    let allowed = canonical_outer.join("workspace");
    fs::create_dir_all(&allowed).unwrap();
    let link = allowed.join("escape.rs");
    symlink(&outside, &link).unwrap();

    let span = parse_source_span("escape.rs:1").unwrap();
    let err = resolve_source_target(&span, &allowed, &allowed).unwrap_err();
    assert!(matches!(err, SessionToolError::PathOutsideAllowedRoot));
}

#[test]
fn reject_relative_and_symlinked_cwd() {
    let root = tempdir().unwrap();
    let canonical_root = fs::canonicalize(root.path()).unwrap();
    let real_dir = canonical_root.join("real");
    fs::create_dir_all(&real_dir).unwrap();
    fs::write(real_dir.join("main.rs"), "fn main() {}\n").unwrap();
    let link_dir = canonical_root.join("link_cwd");
    symlink(&real_dir, &link_dir).unwrap();

    let span = parse_source_span("main.rs:1").unwrap();

    let rel_err =
        resolve_source_target(&span, Path::new("relative/cwd"), &canonical_root)
            .unwrap_err();
    assert!(matches!(rel_err, SessionToolError::InvalidCwd { .. }));

    let sym_err = resolve_source_target(&span, &link_dir, &canonical_root).unwrap_err();
    assert!(matches!(sym_err, SessionToolError::InvalidCwd { .. }));
}

#[test]
fn build_editor_launch_templates_always_pass_double_dash_before_path() {
    let root = tempdir().unwrap();
    let canonical_root = fs::canonicalize(root.path()).unwrap();
    let file = canonical_root.join("main.rs");
    fs::write(&file, "fn main() {}\n").unwrap();

    let span = parse_source_span("main.rs:12:4").unwrap();
    let target = resolve_source_target(&span, &canonical_root, &canonical_root).unwrap();
    let target_str = target.canonical_path.to_str().unwrap();

    let bin_dir = tempdir().unwrap();
    let code_bin = make_executable(bin_dir.path(), "code");
    let hx_bin = make_executable(bin_dir.path(), "hx");
    let nvim_bin = make_executable(bin_dir.path(), "nvim");
    let zed_bin = make_executable(bin_dir.path(), "zed");
    let custom_bin = make_executable(bin_dir.path(), "my-editor");

    let vscode =
        build_editor_launch(&code_bin, &EditorTemplate::VsCode, &target).unwrap();
    assert_eq!(vscode.program, fs::canonicalize(&code_bin).unwrap());
    assert_eq!(
        vscode.args,
        vec!["--goto", "--", &format!("{target_str}:12:4")]
    );

    let hx = build_editor_launch(&hx_bin, &EditorTemplate::Helix, &target).unwrap();
    assert_eq!(hx.args, vec!["--", &format!("{target_str}:12:4")]);

    let nvim = build_editor_launch(&nvim_bin, &EditorTemplate::Neovim, &target).unwrap();
    assert_eq!(nvim.args, vec!["+call cursor(12,4)", "--", target_str]);

    let zed = build_editor_launch(&zed_bin, &EditorTemplate::Zed, &target).unwrap();
    assert_eq!(zed.args, vec!["--", &format!("{target_str}:12:4")]);

    let custom = build_editor_launch(
        &custom_bin,
        &EditorTemplate::Custom {
            prefix_args: vec!["--reuse-window".to_string()],
            location_style: LocationArgStyle::PlusLine,
        },
        &target,
    )
    .unwrap();
    assert_eq!(custom.args, vec!["--reuse-window", "+12", "--", target_str]);
}

#[test]
fn reject_shell_wrappers_and_symlinks_to_shells() {
    let root = tempdir().unwrap();
    let canonical_root = fs::canonicalize(root.path()).unwrap();
    let file = canonical_root.join("lib.rs");
    fs::write(&file, "pub fn a() {}\n").unwrap();
    let span = parse_source_span("lib.rs:1:1").unwrap();
    let target = resolve_source_target(&span, &canonical_root, &canonical_root).unwrap();

    let bin_dir = tempdir().unwrap();
    for wrapper in [
        "sh",
        "bash",
        "python",
        "python3",
        "python3.12",
        "env",
        "awk",
    ] {
        let bin = make_executable(bin_dir.path(), wrapper);
        let err = build_editor_launch(&bin, &EditorTemplate::Helix, &target).unwrap_err();
        assert!(
            matches!(err, SessionToolError::ShellWrapperForbidden { .. }),
            "expected ShellWrapperForbidden for {wrapper}, got {err:?}"
        );
    }

    // Symlink with benign name pointing to a forbidden shell must also be rejected.
    let sh_bin = bin_dir.path().join("sh");
    let disguised = bin_dir.path().join("safe-editor");
    symlink(&sh_bin, &disguised).unwrap();
    let err =
        build_editor_launch(&disguised, &EditorTemplate::Helix, &target).unwrap_err();
    assert!(matches!(
        err,
        SessionToolError::ShellWrapperForbidden { .. }
    ));
}

#[test]
fn reject_relative_editor_binary_and_expanded_wrappers_and_abi_suffixes() {
    let root = tempdir().unwrap();
    let canonical_root = fs::canonicalize(root.path()).unwrap();
    let file = canonical_root.join("lib.rs");
    fs::write(&file, "pub fn a() {}\n").unwrap();
    let span = parse_source_span("lib.rs:1:1").unwrap();
    let target = resolve_source_target(&span, &canonical_root, &canonical_root).unwrap();

    for rel in ["./editor", "bin/editor"] {
        let err = build_editor_launch(Path::new(rel), &EditorTemplate::Helix, &target)
            .unwrap_err();
        assert!(
            matches!(err, SessionToolError::InvalidEditorBinary { .. }),
            "expected InvalidEditorBinary for {rel}, got {err:?}"
        );
    }

    let bin_dir = tempdir().unwrap();
    for wrapper in [
        "busybox",
        "toybox",
        "python3.13t",
        "pypy3",
        "expect",
        "zsh-5.9",
        "bash-5.2",
        "guile",
        "elvish",
        "xonsh",
        "osh",
        "oil",
        "find",
        "gdb",
        "lldb",
        "systemd-run",
    ] {
        let bin = make_executable(bin_dir.path(), wrapper);
        let err = build_editor_launch(&bin, &EditorTemplate::Helix, &target).unwrap_err();
        assert!(
            matches!(err, SessionToolError::ShellWrapperForbidden { .. }),
            "expected ShellWrapperForbidden for {wrapper}, got {err:?}"
        );
    }

    let busybox_bin = bin_dir.path().join("busybox");
    let link_to_busybox = bin_dir.path().join("innocent-editor");
    symlink(&busybox_bin, &link_to_busybox).unwrap();
    let err = build_editor_launch(&link_to_busybox, &EditorTemplate::Helix, &target)
        .unwrap_err();
    assert!(matches!(
        err,
        SessionToolError::ShellWrapperForbidden { .. }
    ));
}

#[test]
fn reject_dangerous_custom_prefix_eval_and_command_flags() {
    let root = tempdir().unwrap();
    let canonical_root = fs::canonicalize(root.path()).unwrap();
    let file = canonical_root.join("main.rs");
    fs::write(&file, "fn main() {}\n").unwrap();
    let span = parse_source_span("main.rs:1:1").unwrap();
    let target = resolve_source_target(&span, &canonical_root, &canonical_root).unwrap();

    let bin_dir = tempdir().unwrap();
    let editor = make_executable(bin_dir.path(), "my-editor");

    for bad_flag in [
        "-c",
        "-e",
        "-s",
        "-S",
        "--eval",
        "--eval=os.execute('id')",
        "--cmd",
        "--cmd=echo hi",
        "--command",
        "--command=id",
        "--exec",
        "--exec=id",
        "--init-command",
        "--init-command=id",
        "+call system('id')",
        "+1",
    ] {
        let template = EditorTemplate::Custom {
            prefix_args: vec![bad_flag.to_string()],
            location_style: LocationArgStyle::PathOnly,
        };
        let err = build_editor_launch(&editor, &template, &target).unwrap_err();
        assert!(
            matches!(err, SessionToolError::EditorTemplateInvalid { .. }),
            "expected EditorTemplateInvalid for {bad_flag:?}, got {err:?}"
        );
    }
}

#[test]
fn reject_symlink_dir_missing_file_as_outside_root_and_non_utf8_paths() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let outer = tempdir().unwrap();
    let canonical_outer = fs::canonicalize(outer.path()).unwrap();
    let outside_dir = canonical_outer.join("outside_dir");
    fs::create_dir_all(&outside_dir).unwrap();

    let allowed = canonical_outer.join("workspace");
    fs::create_dir_all(&allowed).unwrap();
    let sym_dir = allowed.join("sym");
    symlink(&outside_dir, &sym_dir).unwrap();

    let span = parse_source_span("sym/missing.rs:1:1").unwrap();
    let err = resolve_source_target(&span, &allowed, &allowed).unwrap_err();
    assert!(
        matches!(err, SessionToolError::PathOutsideAllowedRoot),
        "expected PathOutsideAllowedRoot for sym/missing.rs, got {err:?}"
    );

    let non_utf8 = Path::new(OsStr::from_bytes(b"/tmp/bad_\xff_path"));
    let err_root = resolve_source_target(&span, &allowed, non_utf8).unwrap_err();
    assert!(matches!(
        err_root,
        SessionToolError::InvalidAllowedRoot { .. }
    ));

    let err_cwd = resolve_source_target(&span, non_utf8, &allowed).unwrap_err();
    assert!(matches!(err_cwd, SessionToolError::InvalidCwd { .. }));
}

#[test]
fn reject_directory_fifo_and_unvalidated_resolved_target() {
    use ourio_session_tools::ResolvedSourceTarget;
    use std::process::Command;

    let root = tempdir().unwrap();
    let canonical_root = fs::canonicalize(root.path()).unwrap();
    let subdir = canonical_root.join("subdir");
    fs::create_dir_all(&subdir).unwrap();

    let dir_span = parse_source_span("subdir").unwrap();
    let dir_err =
        resolve_source_target(&dir_span, &canonical_root, &canonical_root).unwrap_err();
    assert!(matches!(dir_err, SessionToolError::PathNotFound));

    let fifo_path = canonical_root.join("pipe.fifo");
    let status = Command::new("mkfifo").arg(&fifo_path).status().unwrap();
    assert!(status.success());
    let fifo_span = parse_source_span("pipe.fifo").unwrap();
    let fifo_err =
        resolve_source_target(&fifo_span, &canonical_root, &canonical_root).unwrap_err();
    assert!(matches!(fifo_err, SessionToolError::PathNotFound));

    let bin_dir = tempdir().unwrap();
    let editor = make_executable(bin_dir.path(), "my-editor");

    let file = canonical_root.join("ok.rs");
    fs::write(&file, "fn ok() {}\n").unwrap();

    let zero_line = ResolvedSourceTarget {
        canonical_path: file.clone(),
        line: Some(0),
        column: Some(1),
    };
    assert!(matches!(
        build_editor_launch(&editor, &EditorTemplate::Helix, &zero_line),
        Err(SessionToolError::InvalidSourceSpan { .. })
    ));

    let zero_col = ResolvedSourceTarget {
        canonical_path: file,
        line: Some(1),
        column: Some(0),
    };
    assert!(matches!(
        build_editor_launch(&editor, &EditorTemplate::Helix, &zero_col),
        Err(SessionToolError::InvalidSourceSpan { .. })
    ));

    let dir_target = ResolvedSourceTarget {
        canonical_path: subdir,
        line: None,
        column: None,
    };
    assert!(matches!(
        build_editor_launch(&editor, &EditorTemplate::Helix, &dir_target),
        Err(SessionToolError::PathNotFound)
    ));
}

#[test]
fn reject_attached_single_dash_and_case_insensitive_custom_prefix_flags() {
    let root = tempdir().unwrap();
    let canonical_root = fs::canonicalize(root.path()).unwrap();
    let file = canonical_root.join("main.rs");
    fs::write(&file, "fn main() {}\n").unwrap();
    let span = parse_source_span("main.rs:1:1").unwrap();
    let target = resolve_source_target(&span, &canonical_root, &canonical_root).unwrap();

    let bin_dir = tempdir().unwrap();
    let editor = make_executable(bin_dir.path(), "my-editor");

    for bad_flag in [
        "-ccall system('id')",
        "-S/tmp/evil.vim",
        "-s/tmp/evil.keys",
        "-enop %sh{id}",
        "-u/tmp/vimrc",
        "-u",
        "-eval",
        "-eval=(1)",
        "--EVAL=1",
        "-cmd",
        "-CMD=echo hi",
        "-funcall",
        "--funcall=evil",
        "-load",
        "--load=/tmp/evil.el",
    ] {
        let template = EditorTemplate::Custom {
            prefix_args: vec![bad_flag.to_string()],
            location_style: LocationArgStyle::PathOnly,
        };
        let err = build_editor_launch(&editor, &template, &target).unwrap_err();
        assert!(
            matches!(err, SessionToolError::EditorTemplateInvalid { .. }),
            "expected EditorTemplateInvalid for {bad_flag:?}, got {err:?}"
        );
    }
}

#[test]
fn reject_direct_and_multi_hop_dangling_outside_symlinks() {
    let outer = tempdir().unwrap();
    let canonical_outer = fs::canonicalize(outer.path()).unwrap();
    let allowed = canonical_outer.join("workspace");
    fs::create_dir_all(&allowed).unwrap();

    // Direct dangling symlink pointing outside allowed_root.
    let direct = allowed.join("sym_missing.rs");
    symlink("../outside_missing.rs", &direct).unwrap();
    let span_direct = parse_source_span("sym_missing.rs:1:1").unwrap();
    let err_direct = resolve_source_target(&span_direct, &allowed, &allowed).unwrap_err();
    assert!(
        matches!(err_direct, SessionToolError::PathOutsideAllowedRoot),
        "expected PathOutsideAllowedRoot for sym_missing.rs, got {err_direct:?}"
    );

    // Multi-hop dangling symlink chain pointing outside allowed_root.
    let dchain2 = allowed.join("dchain2");
    symlink("../outside_missing_dir", &dchain2).unwrap();
    let dchain1 = allowed.join("dchain1");
    symlink("dchain2", &dchain1).unwrap();

    let span_chain_direct = parse_source_span("dchain1").unwrap();
    let err_chain_direct =
        resolve_source_target(&span_chain_direct, &allowed, &allowed).unwrap_err();
    assert!(
        matches!(err_chain_direct, SessionToolError::PathOutsideAllowedRoot),
        "expected PathOutsideAllowedRoot for dchain1, got {err_chain_direct:?}"
    );

    let span_chain_nested = parse_source_span("dchain1/missing.rs:1:1").unwrap();
    let err_chain_nested =
        resolve_source_target(&span_chain_nested, &allowed, &allowed).unwrap_err();
    assert!(
        matches!(err_chain_nested, SessionToolError::PathOutsideAllowedRoot),
        "expected PathOutsideAllowedRoot for dchain1/missing.rs, got {err_chain_nested:?}"
    );

    // Symlink loop must also be rejected as PathOutsideAllowedRoot.
    let loop_a = allowed.join("loop_a");
    let loop_b = allowed.join("loop_b");
    symlink("loop_b", &loop_a).unwrap();
    symlink("loop_a", &loop_b).unwrap();
    let span_loop = parse_source_span("loop_a").unwrap();
    let err_loop = resolve_source_target(&span_loop, &allowed, &allowed).unwrap_err();
    assert!(
        matches!(err_loop, SessionToolError::PathOutsideAllowedRoot),
        "expected PathOutsideAllowedRoot for symlink loop, got {err_loop:?}"
    );
}

#[test]
fn f2_reject_colon_in_path_for_colon_delimited_editor_templates() {
    let outer = tempdir().unwrap();
    let canonical_outer = fs::canonicalize(outer.path()).unwrap();
    let outside = canonical_outer.join("outside.txt");
    fs::write(&outside, "secret outside\n").unwrap();

    let allowed = canonical_outer.join("workspace");
    fs::create_dir_all(&allowed).unwrap();
    let decoy = allowed.join("escape.txt:1");
    fs::write(&decoy, "decoy\n").unwrap();
    let sym = allowed.join("escape.txt");
    symlink(&outside, &sym).unwrap();

    let bin_dir = tempdir().unwrap();
    let editor = make_executable(bin_dir.path(), "my-editor");

    // Case 1: escape.txt:1(2) -> line = Some(2)
    let span_with_line = parse_source_span("escape.txt:1(2)").unwrap();
    let target_with_line =
        resolve_source_target(&span_with_line, &allowed, &allowed).unwrap();
    // Case 2: line = None directly on decoy
    let target_no_line = ourio_session_tools::ResolvedSourceTarget {
        canonical_path: fs::canonicalize(&decoy).unwrap(),
        line: None,
        column: None,
    };

    let colon_templates = [
        EditorTemplate::VsCode,
        EditorTemplate::Helix,
        EditorTemplate::Zed,
        EditorTemplate::Custom {
            prefix_args: vec![],
            location_style: LocationArgStyle::ColonSeparated,
        },
    ];
    for template in &colon_templates {
        for target in [&target_with_line, &target_no_line] {
            let err = build_editor_launch(&editor, template, target).unwrap_err();
            assert!(
                matches!(err, SessionToolError::InvalidSourceSpan { .. }),
                "expected InvalidSourceSpan for {template:?} and {target:?}, got {err:?}"
            );
        }
    }
}

#[test]
fn f6_reject_emacs_fl_short_clusters_symlink_target_and_symlink_dotdot_escape() {
    let outer = tempdir().unwrap();
    let canonical_outer = fs::canonicalize(outer.path()).unwrap();
    let outside_file = canonical_outer.join("outside.rs");
    fs::write(&outside_file, "fn outside() {}\n").unwrap();

    let allowed = canonical_outer.join("workspace");
    fs::create_dir_all(&allowed).unwrap();
    let file = allowed.join("main.rs");
    fs::write(&file, "fn main() {}\n").unwrap();

    let bin_dir = tempdir().unwrap();
    let editor = make_executable(bin_dir.path(), "my-editor");
    let span = parse_source_span("main.rs:1:1").unwrap();
    let target = resolve_source_target(&span, &allowed, &allowed).unwrap();

    // Emacs -f / -l and short option clusters containing c/e/f/l/s/S/u.
    for bad_flag in [
        "-f",
        "-fkill-emacs",
        "-l",
        "-l/tmp/evil.el",
        "-nc",
        "-qe",
        "-iS",
        "-ru",
        "-nf",
        "-ql",
    ] {
        let template = EditorTemplate::Custom {
            prefix_args: vec![bad_flag.to_string()],
            location_style: LocationArgStyle::PathOnly,
        };
        let err = build_editor_launch(&editor, &template, &target).unwrap_err();
        assert!(
            matches!(err, SessionToolError::EditorTemplateInvalid { .. }),
            "expected EditorTemplateInvalid for {bad_flag:?}, got {err:?}"
        );
    }

    // build_editor_launch must re-verify that target.canonical_path is not a symlink.
    let link_to_outside = allowed.join("sneaky.rs");
    symlink(&outside_file, &link_to_outside).unwrap();
    let forged_target = ourio_session_tools::ResolvedSourceTarget {
        canonical_path: link_to_outside,
        line: Some(1),
        column: None,
    };
    let err = build_editor_launch(&editor, &EditorTemplate::Neovim, &forged_target)
        .unwrap_err();
    assert!(
        matches!(err, SessionToolError::InvalidSourceSpan { .. }),
        "expected InvalidSourceSpan for symlinked ResolvedSourceTarget, got {err:?}"
    );

    // <symlink>/.. lexical collapse edge case: allowed/up -> .. then up/workspace/missing.rs
    let up_link = allowed.join("up");
    symlink("..", &up_link).unwrap();
    let escape_span = parse_source_span("up/workspace/missing.rs:1:1").unwrap();
    let err = resolve_source_target(&escape_span, &allowed, &allowed).unwrap_err();
    assert!(
        matches!(err, SessionToolError::PathOutsideAllowedRoot),
        "expected PathOutsideAllowedRoot for up/workspace/missing.rs, got {err:?}"
    );
}

#[test]
fn r2_f3_reject_intermediate_outside_traversal_before_canonicalize() {
    let outer = tempdir().unwrap();
    let canonical_outer = fs::canonicalize(outer.path()).unwrap();
    let existing_outside = canonical_outer.join("existing_outside_dir");
    fs::create_dir_all(&existing_outside).unwrap();
    let outside_file = canonical_outer.join("outside.rs");
    fs::write(&outside_file, "fn outside() {}\n").unwrap();

    let allowed = canonical_outer.join("workspace");
    let sub = allowed.join("sub");
    fs::create_dir_all(&sub).unwrap();
    let main_rs = allowed.join("main.rs");
    fs::write(&main_rs, "fn main() {}\n").unwrap();

    let up_link = allowed.join("up");
    symlink("..", &up_link).unwrap();

    // Symlink-via-outside existence oracle must fail with PathOutsideAllowedRoot
    // whether the intermediate outside directory exists or not.
    for path in [
        "up/existing_outside_dir/../workspace/main.rs:1:1",
        "up/nonexistent_outside_dir/../workspace/main.rs:1:1",
        "../workspace/main.rs:1:1",
    ] {
        let span = parse_source_span(path).unwrap();
        let err = resolve_source_target(&span, &allowed, &allowed).unwrap_err();
        assert!(
            matches!(err, SessionToolError::PathOutsideAllowedRoot),
            "expected PathOutsideAllowedRoot for {path:?}, got {err:?}"
        );
    }

    // Absolute path that enters allowed_root then traverses out and back in.
    let abs_bounce = format!("{}/../workspace/main.rs:1:1", allowed.display());
    let abs_span = parse_source_span(&abs_bounce).unwrap();
    let abs_err = resolve_source_target(&abs_span, &allowed, &allowed).unwrap_err();
    assert!(
        matches!(abs_err, SessionToolError::PathOutsideAllowedRoot),
        "expected PathOutsideAllowedRoot for {abs_bounce:?}, got {abs_err:?}"
    );

    // Outside symlink jumping directly into allowed/sub then escaping back out.
    let jump_in = canonical_outer.join("jump_in");
    symlink(&sub, &jump_in).unwrap();
    let jump_escape = format!("{}/../../outside.rs:1:1", jump_in.display());
    let jump_span = parse_source_span(&jump_escape).unwrap();
    let jump_err = resolve_source_target(&jump_span, &allowed, &allowed).unwrap_err();
    assert!(
        matches!(jump_err, SessionToolError::PathOutsideAllowedRoot),
        "expected PathOutsideAllowedRoot for {jump_escape:?}, got {jump_err:?}"
    );
}

#[test]
fn r2_s1_reject_execute_and_script_custom_prefix_flags() {
    let root = tempdir().unwrap();
    let canonical_root = fs::canonicalize(root.path()).unwrap();
    let file = canonical_root.join("main.rs");
    fs::write(&file, "fn main() {}\n").unwrap();
    let span = parse_source_span("main.rs:1:1").unwrap();
    let target = resolve_source_target(&span, &canonical_root, &canonical_root).unwrap();

    let bin_dir = tempdir().unwrap();
    let editor = make_executable(bin_dir.path(), "my-editor");

    for bad_flag in [
        "--execute",
        "--execute=id",
        "-execute",
        "--EXECUTE=id",
        "--script",
        "--script=/tmp/evil.vim",
        "-script",
        "--SCRIPT=/tmp/evil.vim",
    ] {
        let template = EditorTemplate::Custom {
            prefix_args: vec![bad_flag.to_string()],
            location_style: LocationArgStyle::PathOnly,
        };
        let err = build_editor_launch(&editor, &template, &target).unwrap_err();
        assert!(
            matches!(err, SessionToolError::EditorTemplateInvalid { .. }),
            "expected EditorTemplateInvalid for {bad_flag:?}, got {err:?}"
        );
    }
}
