//! RED->GREEN regression tests for round-1 review findings F1-F8.

use std::fs;
use std::process::Command;

use tempfile::TempDir;

use ourio_layout_editor::{
    FloatingPane, LayoutDocument, LayoutEditor, LayoutError, OverwritePolicy, PaneDimension,
    PaneNode, PaneSize, PaneTemplate, SplitDirection, TabNode, TabTemplate, TemplateElement,
    ValidationLimits, export_kdl, parse_kdl, parse_kdl_with_limits, preview_save,
    save_layout_atomic, validate_document,
};

#[test]
fn f1_rejects_invalid_and_reserved_template_names_in_validator_and_export() {
    for bad_name in [
        "123bad",
        "bad name",
        "bad;inject",
        "bad{brace}",
        "layout",
        "tab",
        "pane",
        "cwd",
        "args",
        "command",
        "size",
        "borderless",
        "focus",
        "start_suspended",
        "floating_panes",
        "children",
        "tab_template",
        "default_tab_template",
        "pane_template",
        "true",
        "false",
        "null",
    ] {
        let mut doc = LayoutDocument::new();
        doc.tab_templates.push(TabTemplate::new(bad_name));
        let report = validate_document(&doc);
        assert!(
            !report.is_valid(),
            "tab_template name {bad_name:?} must be rejected by validator"
        );
        assert!(
            export_kdl(&doc).is_err(),
            "tab_template name {bad_name:?} must fail closed in export_kdl"
        );

        let mut pdoc = LayoutDocument::new();
        pdoc.pane_templates.push(PaneTemplate::new(bad_name));
        let preport = validate_document(&pdoc);
        assert!(
            !preport.is_valid(),
            "pane_template name {bad_name:?} must be rejected by validator"
        );
        assert!(
            export_kdl(&pdoc).is_err(),
            "pane_template name {bad_name:?} must fail closed in export_kdl"
        );
    }

    // Valid bare KDL identifier with underscores/hyphens/digits is accepted.
    let mut ok_doc = LayoutDocument::new();
    ok_doc.tab_templates.push(TabTemplate::new("dev_tab-1"));
    ok_doc.pane_templates.push(PaneTemplate::new("_pane_2"));
    assert!(validate_document(&ok_doc).is_valid());
    assert!(export_kdl(&ok_doc).is_ok());
}

#[test]
fn f2_rejects_malformed_or_multiline_comments_in_validator_and_export() {
    for bad_comment in [
        "not a comment",
        "layout { tab { pane } }",
        "// line1\nlayout {}",
        "// line1\rline2",
        "// ansi \x1b[31mred",
        "// nul \0 byte",
        "",
    ] {
        let mut lead_doc = LayoutDocument::new();
        lead_doc.leading_comments.push(bad_comment.to_owned());
        assert!(
            !validate_document(&lead_doc).is_valid(),
            "leading comment {bad_comment:?} must be rejected by validator"
        );
        assert!(
            export_kdl(&lead_doc).is_err(),
            "leading comment {bad_comment:?} must fail closed in export_kdl"
        );

        let mut trail_doc = LayoutDocument::new();
        trail_doc.trailing_comments.push(bad_comment.to_owned());
        assert!(
            !validate_document(&trail_doc).is_valid(),
            "trailing comment {bad_comment:?} must be rejected by validator"
        );
        assert!(
            export_kdl(&trail_doc).is_err(),
            "trailing comment {bad_comment:?} must fail closed in export_kdl"
        );
    }

    let mut good_doc = LayoutDocument::new();
    good_doc
        .leading_comments
        .push("  // indented header".to_owned());
    good_doc.trailing_comments.push("// footer".to_owned());
    assert!(validate_document(&good_doc).is_valid());
    assert!(export_kdl(&good_doc).is_ok());
}

#[test]
fn f3_split_pane_moves_leaf_payload_to_first_child_and_rejects_already_split() {
    let mut editor = LayoutEditor::new(LayoutDocument::new());
    let tab_id = editor.add_tab("dev");
    let root_id = editor.document().tabs[0].root.id;

    editor
        .set_pane_command(
            tab_id,
            root_id,
            Some("hx".to_owned()),
            vec!["src/lib.rs".to_owned()],
            Some("/workspace/app".to_owned()),
        )
        .unwrap();

    let (first_id, second_id) = editor
        .split_pane(
            tab_id,
            root_id,
            SplitDirection::Vertical,
            PaneSize::Percent(60),
            PaneSize::Percent(40),
        )
        .unwrap();

    assert_ne!(first_id, second_id);
    let root = &editor.document().tabs[0].root;
    assert!(root.command.is_none(), "container must not retain command");
    assert!(root.args.is_empty(), "container must not retain args");
    assert!(root.cwd.is_none(), "container must not retain cwd");
    assert_eq!(root.children.len(), 2);
    assert_eq!(root.children[0].id, first_id);
    assert_eq!(root.children[0].command.as_deref(), Some("hx"));
    assert_eq!(root.children[0].args, vec!["src/lib.rs"]);
    assert_eq!(root.children[0].cwd.as_deref(), Some("/workspace/app"));
    assert_eq!(root.children[0].size, Some(PaneSize::Percent(60)));
    assert_eq!(root.children[1].size, Some(PaneSize::Percent(40)));
    assert!(validate_document(editor.document()).is_valid());

    // Re-splitting an already-split container pane must be rejected with a typed error.
    let err = editor
        .split_pane(
            tab_id,
            root_id,
            SplitDirection::Horizontal,
            PaneSize::Percent(50),
            PaneSize::Percent(50),
        )
        .unwrap_err();
    assert!(!matches!(
        err,
        LayoutError::TabNotFound(_) | LayoutError::PaneNotFound(_)
    ));

    // Validator must also reject a container pane that sets command/args/template.
    let mut bad_doc = LayoutDocument::new();
    let mut tab = TabNode::new("bad_container");
    tab.root.split_direction = Some(SplitDirection::Vertical);
    tab.root.command = Some("bash".to_owned());
    tab.root.children.push(PaneNode::leaf());
    tab.root.children.push(PaneNode::leaf());
    bad_doc.tabs.push(tab);
    assert!(!validate_document(&bad_doc).is_valid());
}

#[test]
fn f4_child_node_properties_unknown_child_rejection_and_direct_tab_children() {
    // 1. Floating pane with child-node properties.
    let floating_kdl = "\
layout {
    tab name=\"main\" {
        pane
        floating_panes {
            pane {
                command \"htop\"
                args \"-d\" \"10\"
                cwd \"/tmp\"
                x \"5%\"
                y \"10%\"
                width \"80%\"
                height \"70%\"
                borderless true
                start_suspended true
            }
        }
    }
}
";
    let doc = parse_kdl(floating_kdl).expect("floating pane child-node properties should parse");
    let fp = &doc.tabs[0].floating_panes[0];
    assert_eq!(fp.command.as_deref(), Some("htop"));
    assert_eq!(fp.args, vec!["-d", "10"]);
    assert_eq!(fp.cwd.as_deref(), Some("/tmp"));
    assert_eq!(fp.x, PaneDimension::Percent(5));
    assert_eq!(fp.y, PaneDimension::Percent(10));
    assert_eq!(fp.width, PaneDimension::Percent(80));
    assert_eq!(fp.height, PaneDimension::Percent(70));
    assert!(fp.borderless);
    assert!(fp.start_suspended);

    // 2. Unknown child node inside floating pane or pane_template must error.
    let bad_fp_kdl = "\
layout {
    tab name=\"main\" {
        pane
        floating_panes {
            pane {
                unknown_prop \"oops\"
            }
        }
    }
}
";
    assert!(matches!(
        parse_kdl(bad_fp_kdl),
        Err(LayoutError::KdlParse { .. })
    ));

    let bad_tpl_kdl = "\
layout {
    pane_template name=\"tpl\" {
        bogus_child \"nope\"
    }
    tab name=\"main\" {
        pane
    }
}
";
    assert!(matches!(
        parse_kdl(bad_tpl_kdl),
        Err(LayoutError::KdlParse { .. })
    ));

    // 3. Direct multi-pane tab children with tab.split_direction must round-trip without extra wrapper.
    let direct_kdl = "\
layout {
    tab name=\"split\" split_direction=\"vertical\" {
        pane size=\"50%\"
        pane size=\"50%\"
    }
}
";
    let direct_doc = parse_kdl(direct_kdl).expect("direct multi-pane tab should parse");
    let exported = export_kdl(&direct_doc).expect("export direct multi-pane tab");
    assert_eq!(exported, direct_kdl);
}

#[test]
fn f5_parse_kdl_with_limits_enforces_exact_bounds_and_lexer_limits() {
    let tight = ValidationLimits {
        max_depth: 2,
        max_nodes: 3,
        max_tabs: 1,
        max_floating_panes_per_tab: 1,
    };

    // Exceeds max_tabs (2 > 1).
    let two_tabs = "layout {\n    tab name=\"a\" {\n        pane\n    }\n    tab name=\"b\" {\n        pane\n    }\n}\n";
    assert!(matches!(
        parse_kdl_with_limits(two_tabs, &tight),
        Err(LayoutError::KdlParse { .. })
    ));

    // Exceeds max_floating_panes_per_tab (2 > 1).
    let two_floats = "\
layout {
    tab name=\"a\" {
        pane
        floating_panes {
            pane x=\"5%\" y=\"5%\" width=\"40%\" height=\"40%\"
            pane x=\"50%\" y=\"5%\" width=\"40%\" height=\"40%\"
        }
    }
}
";
    assert!(matches!(
        parse_kdl_with_limits(two_floats, &tight),
        Err(LayoutError::KdlParse { .. })
    ));

    // Exceeds max_depth (3 > 2).
    let depth_three = "\
layout {
    tab name=\"a\" {
        pane split_direction=\"vertical\" {
            pane split_direction=\"horizontal\" {
                pane
            }
        }
    }
}
";
    assert!(matches!(
        parse_kdl_with_limits(depth_three, &tight),
        Err(LayoutError::KdlParse { .. })
    ));

    // Exceeds max_nodes (4 > 3).
    let four_nodes = "\
layout {
    tab name=\"a\" {
        pane split_direction=\"vertical\" {
            pane
            pane
            pane
        }
    }
}
";
    assert!(matches!(
        parse_kdl_with_limits(four_nodes, &tight),
        Err(LayoutError::KdlParse { .. })
    ));
}

#[test]
fn f6_orphan_args_cross_template_uniqueness_and_children_placeholder() {
    // 1. Orphan args on pane, floating pane, and pane_template.
    let mut doc_pane = LayoutDocument::new();
    let mut tab = TabNode::new("main");
    tab.root.args = vec!["--flag".to_owned()];
    doc_pane.tabs.push(tab);
    assert!(!validate_document(&doc_pane).is_valid());

    let mut doc_fp = LayoutDocument::new();
    let mut tab_fp = TabNode::new("main");
    let mut fp = FloatingPane::new(
        PaneDimension::Percent(10),
        PaneDimension::Percent(10),
        PaneDimension::Percent(50),
        PaneDimension::Percent(50),
    );
    fp.args = vec!["--orphan".to_owned()];
    tab_fp.floating_panes.push(fp);
    doc_fp.tabs.push(tab_fp);
    assert!(!validate_document(&doc_fp).is_valid());

    let mut doc_tpl = LayoutDocument::new();
    let mut ptpl = PaneTemplate::new("shell_tpl");
    ptpl.args = vec!["-l".to_owned()];
    doc_tpl.pane_templates.push(ptpl);
    assert!(!validate_document(&doc_tpl).is_valid());

    // 2. Duplicate template name across tab_templates and pane_templates.
    let mut doc_dup = LayoutDocument::new();
    doc_dup.tab_templates.push(TabTemplate::new("shared_name"));
    doc_dup
        .pane_templates
        .push(PaneTemplate::new("shared_name"));
    assert!(!validate_document(&doc_dup).is_valid());

    // 3. TabTemplate::elements must have exactly one TemplateElement::Children.
    let mut doc_zero_children = LayoutDocument::new();
    doc_zero_children.tab_templates.push(TabTemplate {
        name: "no_children".to_owned(),
        elements: vec![TemplateElement::Pane(PaneNode::leaf())],
    });
    assert!(!validate_document(&doc_zero_children).is_valid());

    let mut doc_two_children = LayoutDocument::new();
    doc_two_children.default_tab_template = Some(TabTemplate {
        name: String::new(),
        elements: vec![TemplateElement::Children, TemplateElement::Children],
    });
    assert!(!validate_document(&doc_two_children).is_valid());
}

#[test]
fn f8_preview_rejects_bare_relative_path_and_non_regular_target() {
    let mut doc = LayoutDocument::new();
    doc.tabs.push(TabNode::new("main"));

    // Bare relative path must be rejected in preview_save just like save_layout_atomic.
    let err = preview_save(&doc, std::path::Path::new("bare.kdl")).unwrap_err();
    assert!(matches!(err, LayoutError::UnsafePath(_)));

    // Non-regular target (FIFO) must be rejected.
    let dir = TempDir::new().expect("tempdir");
    let fifo = dir.path().join("pipe.kdl");
    let status = Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .expect("run mkfifo");
    assert!(status.success(), "mkfifo failed");

    let err_fifo = preview_save(&doc, &fifo).unwrap_err();
    assert!(matches!(err_fifo, LayoutError::UnsafePath(_)));

    // Ensure regular file save still works cleanly.
    let ok_path = dir.path().join("ok.kdl");
    let preview = preview_save(&doc, &ok_path).expect("preview regular path");
    assert_eq!(preview.target_path(), ok_path.as_path());
    assert!(!preview.would_overwrite());
    assert!(preview.rendered_kdl().contains("tab name=\"main\""));
    let outcome = save_layout_atomic(&preview, OverwritePolicy::RefuseExisting).expect("save");
    assert!(
        fs::symlink_metadata(&ok_path)
            .expect("meta")
            .file_type()
            .is_file()
    );
    assert!(outcome.bytes_written > 0);
}

#[test]
fn f7_default_command_and_floating_pane_mutators_round_trip_and_zellij_check() {
    let mut editor = LayoutEditor::new(LayoutDocument::new());
    editor.set_default_command(Some("zsh".to_owned()), vec!["-l".to_owned()]);

    let tab_id = editor.add_tab("dev");
    let root_id = editor.document().tabs[0].root.id;
    assert_eq!(
        editor.document().tabs[0].root.command.as_deref(),
        Some("zsh")
    );
    assert_eq!(editor.document().tabs[0].root.args, vec!["-l"]);

    let (first_id, second_id) = editor
        .split_pane(
            tab_id,
            root_id,
            SplitDirection::Vertical,
            PaneSize::Percent(60),
            PaneSize::Percent(40),
        )
        .unwrap();
    assert_ne!(first_id, second_id);
    assert_eq!(
        editor.document().tabs[0].root.children[0]
            .command
            .as_deref(),
        Some("zsh")
    );
    assert_eq!(
        editor.document().tabs[0].root.children[1]
            .command
            .as_deref(),
        Some("zsh")
    );
    assert_eq!(editor.document().tabs[0].root.children[1].args, vec!["-l"]);

    let fp_id = editor
        .add_floating_pane(
            tab_id,
            FloatingPane::new(
                PaneDimension::Percent(10),
                PaneDimension::Percent(10),
                PaneDimension::Percent(80),
                PaneDimension::Percent(80),
            ),
        )
        .unwrap();
    editor
        .set_floating_pane_name(tab_id, fp_id, Some("logs".to_owned()))
        .unwrap();
    editor
        .set_floating_pane_cwd(tab_id, fp_id, Some("/var/log".to_owned()))
        .unwrap();
    editor
        .set_floating_pane_command(
            tab_id,
            fp_id,
            Some("tail".to_owned()),
            vec!["-f".to_owned(), "app.log".to_owned()],
        )
        .unwrap();

    let fp = &editor.document().tabs[0].floating_panes[0];
    assert_eq!(fp.name.as_deref(), Some("logs"));
    assert_eq!(fp.cwd.as_deref(), Some("/var/log"));
    assert_eq!(fp.command.as_deref(), Some("tail"));
    assert_eq!(fp.args, vec!["-f", "app.log"]);

    let kdl = export_kdl(editor.document()).expect("export");
    let reparsed = parse_kdl(&kdl).expect("reparse");
    assert_eq!(reparsed.default_command.as_deref(), Some("zsh"));
    assert_eq!(reparsed.default_args, vec!["-l"]);
    assert_eq!(export_kdl(&reparsed).expect("re-export"), kdl);

    // Cross-check exported KDL with live zellij --layout ... setup --check when available.
    if let Ok(ver) = Command::new("zellij").arg("--version").output()
        && ver.status.success()
    {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("f7.kdl");
        fs::write(&path, &kdl).expect("write f7.kdl");
        let check = Command::new("zellij")
            .arg("--layout")
            .arg(&path)
            .arg("setup")
            .arg("--check")
            .output()
            .expect("run zellij setup --check");
        assert!(
            check.status.success(),
            "zellij --layout setup --check failed:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&check.stdout),
            String::from_utf8_lossy(&check.stderr)
        );
    }
}

#[test]
fn f5_lexer_rejects_oversized_input_and_token_flood() {
    let tight = ValidationLimits {
        max_depth: 2,
        max_nodes: 2,
        max_tabs: 1,
        max_floating_panes_per_tab: 1,
    };

    // Token flood exceeding lexer token bound for tight limits.
    let mut flood = String::from("layout {\n");
    for _ in 0..2000 {
        flood.push_str("// c\n");
    }
    flood.push_str("    tab name=\"a\" { pane }\n}\n");
    assert!(matches!(
        parse_kdl_with_limits(&flood, &tight),
        Err(LayoutError::KdlParse { .. })
    ));

    // Input exceeding 1 MiB byte bound.
    let huge = " ".repeat(1024 * 1024 + 16);
    assert!(matches!(
        parse_kdl_with_limits(&huge, &tight),
        Err(LayoutError::KdlParse { .. })
    ));
}

#[test]
fn f4_pane_child_node_properties_and_zellij_check_on_direct_tab_children() {
    let kdl = "\
layout {
    tab name=\"split\" split_direction=\"vertical\" {
        pane {
            command \"bash\"
            args \"-l\"
            cwd \"/tmp\"
            size \"60%\"
            borderless true
            focus true
            start_suspended true
        }
        pane size=\"40%\"
    }
}
";
    let doc = parse_kdl(kdl).expect("pane child-node properties should parse");
    let first = &doc.tabs[0].root.children[0];
    assert_eq!(first.command.as_deref(), Some("bash"));
    assert_eq!(first.args, vec!["-l"]);
    assert_eq!(first.cwd.as_deref(), Some("/tmp"));
    assert_eq!(first.size, Some(PaneSize::Percent(60)));
    assert!(first.borderless);
    assert!(first.focus);
    assert!(first.start_suspended);

    let exported = export_kdl(&doc).expect("export");
    assert_eq!(
        export_kdl(&parse_kdl(&exported).expect("reparse")).expect("re-export"),
        exported
    );

    if let Ok(ver) = Command::new("zellij").arg("--version").output()
        && ver.status.success()
    {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("direct.kdl");
        fs::write(&path, &exported).expect("write direct.kdl");
        let check = Command::new("zellij")
            .arg("--layout")
            .arg(&path)
            .arg("setup")
            .arg("--check")
            .output()
            .expect("run zellij setup --check");
        assert!(
            check.status.success(),
            "zellij --layout setup --check failed:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&check.stdout),
            String::from_utf8_lossy(&check.stderr)
        );
    }
}
