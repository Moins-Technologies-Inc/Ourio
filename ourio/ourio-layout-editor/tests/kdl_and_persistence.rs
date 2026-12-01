//! TDD integration tests for Zellij KDL round-trip codec and preview-first safe persistence.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::process::Command;

use tempfile::TempDir;

use ourio_layout_editor::{
    FloatingPane, LayoutDocument, LayoutError, OverwritePolicy, PaneDimension, PaneNode, PaneSize,
    PaneTemplate, SplitDirection, TabNode, TabTemplate, export_kdl, parse_kdl, preview_save,
    save_layout_atomic,
};

const GOLDEN_KDL: &str = "\
// Ourio workspace layout
// Preserved top-level header comment
layout {
    cwd \"/workspace/project\"
    default_tab_template {
        children
    }
    tab_template name=\"dev_tab\" {
        pane size=1 borderless=true
        children
    }
    pane_template name=\"editor_pane\" {
        command \"hx\"
        args \".\"
    }
    tab name=\"main\" focus=true {
        pane split_direction=\"vertical\" {
            pane name=\"code\" size=\"60%\" command=\"bash\" {
                args \"-l\" \"-c\" \"echo hi\"
            }
            pane size=\"40%\" split_direction=\"horizontal\" {
                pane size=\"50%\" cwd=\"/workspace/project/src\"
                pane size=\"50%\"
            }
        }
        floating_panes {
            pane name=\"monitor\" x=\"10%\" y=\"10%\" width=\"80%\" height=\"80%\" command=\"htop\"
        }
    }
    dev_tab name=\"secondary\" {
        editor_pane
    }
}
// Preserved trailing comment
";

#[test]
fn kdl_golden_round_trip_preserves_structure_and_comments() {
    let parsed = parse_kdl(GOLDEN_KDL).expect("golden KDL should parse");
    assert_eq!(parsed.default_cwd.as_deref(), Some("/workspace/project"));
    assert_eq!(parsed.leading_comments.len(), 2);
    assert_eq!(parsed.trailing_comments.len(), 1);
    assert!(parsed.default_tab_template.is_some());
    assert_eq!(parsed.tab_templates.len(), 1);
    assert_eq!(parsed.pane_templates.len(), 1);
    assert_eq!(parsed.tabs.len(), 2);
    assert_eq!(parsed.tabs[0].name, "main");
    assert!(parsed.tabs[0].focus);
    assert_eq!(parsed.tabs[0].floating_panes.len(), 1);
    assert_eq!(parsed.tabs[1].template.as_deref(), Some("dev_tab"));
    assert_eq!(parsed.tabs[1].root.template.as_deref(), Some("editor_pane"));

    let exported = export_kdl(&parsed).expect("export should succeed");
    assert_eq!(exported, GOLDEN_KDL);

    // Re-parse exported KDL and verify structural equality.
    let reparsed = parse_kdl(&exported).expect("re-exported KDL should parse");
    let re_exported = export_kdl(&reparsed).expect("second export should succeed");
    assert_eq!(re_exported, GOLDEN_KDL);

    // If zellij is installed on the test host, validate the exported KDL directly with zellij.
    if let Ok(status) = Command::new("zellij").arg("--version").output()
        && status.status.success()
    {
        let dir = TempDir::new().expect("tempdir");
        let kdl_path = dir.path().join("golden.kdl");
        fs::write(&kdl_path, &exported).expect("write golden kdl");
        let check = Command::new("zellij")
            .arg("--layout")
            .arg(&kdl_path)
            .arg("setup")
            .arg("--check")
            .output()
            .expect("invoke zellij setup --check");
        assert!(
            check.status.success(),
            "zellij --layout setup --check failed:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&check.stdout),
            String::from_utf8_lossy(&check.stderr)
        );
    }
}

#[test]
fn kdl_export_from_programmatic_model_round_trips() {
    let mut doc = LayoutDocument::new();
    doc.leading_comments.push("// generated".to_owned());
    doc.default_cwd = Some("/tmp".to_owned());
    doc.tab_templates.push(TabTemplate::new("minimal"));
    doc.pane_templates
        .push(PaneTemplate::new("shell").with_command("zsh", vec!["-l".to_owned()]));

    let mut tab = TabNode::new("work");
    tab.focus = true;
    tab.root.split_direction = Some(SplitDirection::Vertical);
    tab.root.children = vec![
        PaneNode::leaf().with_size(PaneSize::Percent(70)),
        PaneNode::leaf().with_size(PaneSize::Percent(30)),
    ];
    tab.floating_panes.push(FloatingPane::new(
        PaneDimension::Fixed(4),
        PaneDimension::Fixed(2),
        PaneDimension::Fixed(80),
        PaneDimension::Fixed(24),
    ));
    doc.tabs.push(tab);

    let kdl = export_kdl(&doc).expect("export");
    let parsed = parse_kdl(&kdl).expect("parse");
    let kdl2 = export_kdl(&parsed).expect("re-export");
    assert_eq!(kdl, kdl2);
}

#[test]
fn kdl_parser_rejects_malformed_and_overly_deep_input() {
    assert!(matches!(
        parse_kdl("not_a_layout { }"),
        Err(LayoutError::KdlParse { .. })
    ));
    assert!(matches!(
        parse_kdl("layout { tab name=\"unterminated }"),
        Err(LayoutError::KdlParse { .. })
    ));

    // Construct excessively nested panes (> default depth limit).
    let mut deep = String::from("layout {\n    tab name=\"deep\" {\n");
    for _ in 0..80 {
        deep.push_str("pane {\n");
    }
    for _ in 0..80 {
        deep.push_str("}\n");
    }
    deep.push_str("    }\n}\n");
    assert!(matches!(
        parse_kdl(&deep),
        Err(LayoutError::KdlParse { .. })
    ));
}

#[test]
fn preview_and_safe_save_creates_0600_file_and_refuses_overwrite_without_confirmation() {
    let dir = TempDir::new().expect("tempdir");
    let target = dir.path().join("workspace.kdl");

    let doc = parse_kdl(GOLDEN_KDL).expect("parse golden");
    let preview = preview_save(&doc, &target).expect("preview new file");
    assert!(!preview.would_overwrite());
    assert_eq!(preview.rendered_kdl(), GOLDEN_KDL);

    let outcome =
        save_layout_atomic(&preview, OverwritePolicy::RefuseExisting).expect("initial save");
    assert!(!outcome.overwrote_existing);

    let meta = fs::symlink_metadata(&target).expect("metadata");
    assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    assert_eq!(fs::read_to_string(&target).expect("read"), GOLDEN_KDL);

    // Attempt to save a modified layout without OverwritePolicy::Confirmed.
    let mut updated = doc;
    updated.tabs[0].name = "renamed".to_owned();
    let preview2 = preview_save(&updated, &target).expect("preview existing file");
    assert!(preview2.would_overwrite());

    let err = save_layout_atomic(&preview2, OverwritePolicy::RefuseExisting).unwrap_err();
    assert!(matches!(err, LayoutError::AlreadyExists(_)));
    // Existing file must be untouched.
    assert_eq!(fs::read_to_string(&target).expect("read"), GOLDEN_KDL);

    // Explicit OverwritePolicy::Confirmed replaces atomically and preserves 0600.
    let outcome2 =
        save_layout_atomic(&preview2, OverwritePolicy::Confirmed).expect("confirmed overwrite");
    assert!(outcome2.overwrote_existing);
    let meta2 = fs::symlink_metadata(&target).expect("metadata2");
    assert_eq!(meta2.permissions().mode() & 0o777, 0o600);
    assert!(
        fs::read_to_string(&target)
            .expect("read2")
            .contains("tab name=\"renamed\"")
    );
}

#[test]
fn safe_save_refuses_symlinks_and_parent_traversal() {
    let dir = TempDir::new().expect("tempdir");
    let victim = dir.path().join("victim.kdl");
    fs::write(&victim, "original-secret").expect("write victim");
    let link = dir.path().join("link.kdl");
    symlink(&victim, &link).expect("create symlink");

    let doc = parse_kdl(GOLDEN_KDL).expect("parse");

    // Target symlink refused at preview and save.
    let err = preview_save(&doc, &link).unwrap_err();
    assert!(matches!(err, LayoutError::SymlinkRefused(_)));
    assert_eq!(
        fs::read_to_string(&victim).expect("read"),
        "original-secret"
    );

    // Symlinked parent directory refused.
    let real_sub = dir.path().join("real_sub");
    fs::create_dir(&real_sub).expect("create real_sub");
    let sym_sub = dir.path().join("sym_sub");
    symlink(&real_sub, &sym_sub).expect("create dir symlink");
    let under_sym = sym_sub.join("layout.kdl");
    let err_dir = preview_save(&doc, &under_sym).unwrap_err();
    assert!(matches!(err_dir, LayoutError::SymlinkRefused(_)));

    // Parent traversal (`..`) refused.
    let traversal = dir.path().join("sub").join("..").join("escape.kdl");
    let err_trav = preview_save(&doc, &traversal).unwrap_err();
    assert!(matches!(err_trav, LayoutError::UnsafePath(_)));
}

#[test]
fn preview_save_refuses_invalid_document() {
    let dir = TempDir::new().expect("tempdir");
    let target = dir.path().join("invalid.kdl");

    let mut doc = LayoutDocument::new();
    doc.tabs.push(TabNode::new("dup"));
    doc.tabs.push(TabNode::new("dup"));

    let err = preview_save(&doc, &target).unwrap_err();
    assert!(matches!(err, LayoutError::ValidationFailed(_)));
    assert!(!target.exists());
}
