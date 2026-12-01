//! RED->GREEN regression tests for round-2 review findings R2-1..R2-6.

use ourio_layout_editor::{
    FloatingPane, LayoutDocument, LayoutError, PaneDimension, PaneNode, PaneTemplate,
    SplitDirection, TabNode, TabTemplate, ValidationCode, ValidationLimits, export_kdl, parse_kdl,
    parse_kdl_with_limits, validate_document, validate_document_with_limits,
};

#[test]
fn r2_1_rejects_additional_zellij_reserved_keywords_as_template_names() {
    for reserved in [
        "split_direction",
        "hide_floating_panes",
        "name",
        "plugin",
        "edit",
        "close_on_exit",
        "swap_tiled_layout",
        "swap_floating_layout",
        "new_tab_template",
    ] {
        let mut tdoc = LayoutDocument::new();
        tdoc.tab_templates.push(TabTemplate::new(reserved));
        let treport = validate_document(&tdoc);
        assert!(
            treport.has_code(ValidationCode::InvalidIdentifier),
            "tab_template name {reserved:?} must fail with InvalidIdentifier"
        );
        assert!(
            export_kdl(&tdoc).is_err(),
            "tab_template name {reserved:?} must fail closed in export_kdl"
        );

        let mut pdoc = LayoutDocument::new();
        pdoc.pane_templates.push(PaneTemplate::new(reserved));
        let preport = validate_document(&pdoc);
        assert!(
            preport.has_code(ValidationCode::InvalidIdentifier),
            "pane_template name {reserved:?} must fail with InvalidIdentifier"
        );
        assert!(
            export_kdl(&pdoc).is_err(),
            "pane_template name {reserved:?} must fail closed in export_kdl"
        );
    }
}

#[test]
fn r2_2_container_pane_rejects_cwd_borderless_and_start_suspended() {
    let make_container = || {
        let mut tab = TabNode::new("main");
        tab.root.split_direction = Some(SplitDirection::Vertical);
        tab.root.children.push(PaneNode::leaf());
        tab.root.children.push(PaneNode::leaf());
        tab
    };

    let mut doc_cwd = LayoutDocument::new();
    let mut tab_cwd = make_container();
    tab_cwd.root.cwd = Some("/tmp".to_owned());
    doc_cwd.tabs.push(tab_cwd);
    assert!(validate_document(&doc_cwd).has_code(ValidationCode::InvalidContainerPane));

    let mut doc_borderless = LayoutDocument::new();
    let mut tab_borderless = make_container();
    tab_borderless.root.borderless = true;
    doc_borderless.tabs.push(tab_borderless);
    assert!(validate_document(&doc_borderless).has_code(ValidationCode::InvalidContainerPane));

    let mut doc_suspended = LayoutDocument::new();
    let mut tab_suspended = make_container();
    tab_suspended.root.start_suspended = true;
    doc_suspended.tabs.push(tab_suspended);
    assert!(validate_document(&doc_suspended).has_code(ValidationCode::InvalidContainerPane));
}

#[test]
fn r2_2_args_and_start_suspended_require_effective_command() {
    // 1. PaneTemplate with start_suspended and no command must be rejected.
    let mut tpl_suspended = LayoutDocument::new();
    let mut bad_tpl = PaneTemplate::new("bad_tpl");
    bad_tpl.start_suspended = true;
    tpl_suspended.pane_templates.push(bad_tpl);
    assert!(validate_document(&tpl_suspended).has_code(ValidationCode::ArgsWithoutCommand));

    // PaneTemplate with command + start_suspended is valid.
    let mut tpl_ok = LayoutDocument::new();
    let mut good_tpl = PaneTemplate::new("good_tpl").with_command("bash", vec!["-l".to_owned()]);
    good_tpl.start_suspended = true;
    tpl_ok.pane_templates.push(good_tpl);
    assert!(validate_document(&tpl_ok).is_valid());

    // 2. PaneNode referencing a commandless template with args or start_suspended must fail.
    let make_doc_with_templates = || {
        let mut doc = LayoutDocument::new();
        doc.pane_templates.push(PaneTemplate::new("tpl_no_cmd"));
        doc.pane_templates
            .push(PaneTemplate::new("tpl_with_cmd").with_command("htop", vec![]));
        doc
    };

    let mut pane_tpl_args = make_doc_with_templates();
    let mut tab = TabNode::new("main");
    tab.root.template = Some("tpl_no_cmd".to_owned());
    tab.root.args = vec!["--flag".to_owned()];
    pane_tpl_args.tabs.push(tab);
    assert!(validate_document(&pane_tpl_args).has_code(ValidationCode::ArgsWithoutCommand));

    let mut pane_tpl_susp = make_doc_with_templates();
    let mut tab = TabNode::new("main");
    tab.root.template = Some("tpl_no_cmd".to_owned());
    tab.root.start_suspended = true;
    pane_tpl_susp.tabs.push(tab);
    assert!(validate_document(&pane_tpl_susp).has_code(ValidationCode::ArgsWithoutCommand));

    let mut pane_bare_susp = LayoutDocument::new();
    let mut tab = TabNode::new("main");
    tab.root.start_suspended = true;
    pane_bare_susp.tabs.push(tab);
    assert!(validate_document(&pane_bare_susp).has_code(ValidationCode::ArgsWithoutCommand));

    let mut pane_ok = make_doc_with_templates();
    let mut tab = TabNode::new("main");
    tab.root.template = Some("tpl_with_cmd".to_owned());
    tab.root.args = vec!["-d".to_owned(), "10".to_owned()];
    tab.root.start_suspended = true;
    pane_ok.tabs.push(tab);
    assert!(validate_document(&pane_ok).is_valid());

    // 3. FloatingPane referencing a commandless template with args or start_suspended must fail.
    let make_fp = || {
        FloatingPane::new(
            PaneDimension::Percent(10),
            PaneDimension::Percent(10),
            PaneDimension::Percent(50),
            PaneDimension::Percent(50),
        )
    };

    let mut fp_tpl_args = make_doc_with_templates();
    let mut tab = TabNode::new("main");
    let mut fp = make_fp();
    fp.template = Some("tpl_no_cmd".to_owned());
    fp.args = vec!["--flag".to_owned()];
    tab.floating_panes.push(fp);
    fp_tpl_args.tabs.push(tab);
    assert!(validate_document(&fp_tpl_args).has_code(ValidationCode::ArgsWithoutCommand));

    let mut fp_tpl_susp = make_doc_with_templates();
    let mut tab = TabNode::new("main");
    let mut fp = make_fp();
    fp.template = Some("tpl_no_cmd".to_owned());
    fp.start_suspended = true;
    tab.floating_panes.push(fp);
    fp_tpl_susp.tabs.push(tab);
    assert!(validate_document(&fp_tpl_susp).has_code(ValidationCode::ArgsWithoutCommand));

    let mut fp_bare_susp = LayoutDocument::new();
    let mut tab = TabNode::new("main");
    let mut fp = make_fp();
    fp.start_suspended = true;
    tab.floating_panes.push(fp);
    fp_bare_susp.tabs.push(tab);
    assert!(validate_document(&fp_bare_susp).has_code(ValidationCode::ArgsWithoutCommand));

    let mut fp_ok = make_doc_with_templates();
    let mut tab = TabNode::new("main");
    let mut fp = make_fp();
    fp.template = Some("tpl_with_cmd".to_owned());
    fp.args = vec!["-d".to_owned(), "10".to_owned()];
    fp.start_suspended = true;
    tab.floating_panes.push(fp);
    fp_ok.tabs.push(tab);
    assert!(validate_document(&fp_ok).is_valid());
}

#[test]
fn r2_3_max_depth_one_allows_floating_pane_with_args_while_enforcing_tiled_depth() {
    let limits = ValidationLimits {
        max_depth: 1,
        max_nodes: 8,
        max_tabs: 2,
        max_floating_panes_per_tab: 2,
    };

    let valid_kdl = "\
layout {
    tab name=\"main\" {
        pane
        floating_panes {
            pane x=\"10%\" y=\"10%\" width=\"80%\" height=\"80%\" command=\"htop\" {
                args \"-d\" \"10\"
            }
        }
    }
}
";
    let doc = parse_kdl_with_limits(valid_kdl, &limits)
        .expect("max_depth == 1 must allow floating pane with args");
    assert!(validate_document_with_limits(&doc, &limits).is_valid());
    let exported = export_kdl(&doc).expect("export valid depth-1 layout");
    assert_eq!(exported, valid_kdl);

    // Tiled pane tree of depth 2 must still be rejected when max_depth == 1.
    let too_deep_tiled = "\
layout {
    tab name=\"main\" {
        pane split_direction=\"vertical\" {
            pane
        }
    }
}
";
    assert!(matches!(
        parse_kdl_with_limits(too_deep_tiled, &limits),
        Err(LayoutError::KdlParse { .. })
    ));
}

#[test]
fn r2_4_rejects_unknown_or_mistyped_props_unexpected_args_and_duplicate_layout_nodes() {
    let invalid_cases = [
        // layout node: unknown prop / unexpected arg
        (
            "layout bogus=true { tab name=\"a\" { pane } }",
            "layout unknown prop",
        ),
        (
            "layout \"extra\" { tab name=\"a\" { pane } }",
            "layout positional arg",
        ),
        // cwd node: unknown prop / extra arg / duplicate cwd
        (
            "layout { cwd \"/tmp\" bogus=true\n tab name=\"a\" { pane } }",
            "cwd unknown prop",
        ),
        (
            "layout { cwd \"/tmp\" \"/var\"\n tab name=\"a\" { pane } }",
            "cwd extra arg",
        ),
        (
            "layout { cwd \"/tmp\"\n cwd \"/var\"\n tab name=\"a\" { pane } }",
            "duplicate cwd",
        ),
        // default_tab_template: unknown prop / positional arg / duplicate
        (
            "layout { default_tab_template bogus=1 { children }\n tab name=\"a\" { pane } }",
            "default_tab_template unknown prop",
        ),
        (
            "layout { default_tab_template \"extra\" { children }\n tab name=\"a\" { pane } }",
            "default_tab_template positional arg",
        ),
        (
            "layout { default_tab_template { children }\n default_tab_template { children }\n tab name=\"a\" { pane } }",
            "duplicate default_tab_template",
        ),
        // tab_template: unknown prop / mistyped name / positional arg
        (
            "layout { tab_template name=\"t\" bogus=true { children }\n tab name=\"a\" { pane } }",
            "tab_template unknown prop",
        ),
        (
            "layout { tab_template name=123 { children }\n tab name=\"a\" { pane } }",
            "tab_template mistyped name",
        ),
        (
            "layout { tab_template \"extra\" name=\"t\" { children }\n tab name=\"a\" { pane } }",
            "tab_template positional arg",
        ),
        // children placeholder: unknown prop / positional arg
        (
            "layout { default_tab_template { children bogus=true }\n tab name=\"a\" { pane } }",
            "children unknown prop",
        ),
        (
            "layout { default_tab_template { children \"extra\" }\n tab name=\"a\" { pane } }",
            "children positional arg",
        ),
        // pane_template: unknown prop / mistyped prop / positional arg
        (
            "layout { pane_template name=\"p\" bogus=true\n tab name=\"a\" { pane } }",
            "pane_template unknown prop",
        ),
        (
            "layout { pane_template name=\"p\" borderless=\"yes\"\n tab name=\"a\" { pane } }",
            "pane_template mistyped bool",
        ),
        (
            "layout { pane_template \"extra\" name=\"p\"\n tab name=\"a\" { pane } }",
            "pane_template positional arg",
        ),
        // tab: unknown prop / mistyped props / positional arg
        (
            "layout { tab name=\"a\" bogus=true { pane } }",
            "tab unknown prop",
        ),
        ("layout { tab name=123 { pane } }", "tab mistyped name"),
        (
            "layout { tab name=\"a\" focus=\"yes\" { pane } }",
            "tab mistyped focus",
        ),
        (
            "layout { tab name=\"a\" hide_floating_panes=1 { pane } }",
            "tab mistyped hide_floating_panes",
        ),
        (
            "layout { tab \"extra\" name=\"a\" { pane } }",
            "tab positional arg",
        ),
        // floating_panes: unknown prop / positional arg
        (
            "layout { tab name=\"a\" { pane\n floating_panes bogus=true { pane } } }",
            "floating_panes unknown prop",
        ),
        (
            "layout { tab name=\"a\" { pane\n floating_panes \"extra\" { pane } } }",
            "floating_panes positional arg",
        ),
        // tiled pane: unknown prop / mistyped prop / positional arg
        (
            "layout { tab name=\"a\" { pane bogus=true } }",
            "pane unknown prop",
        ),
        (
            "layout { tab name=\"a\" { pane focus=\"yes\" } }",
            "pane mistyped focus",
        ),
        (
            "layout { tab name=\"a\" { pane command=42 } }",
            "pane mistyped command",
        ),
        (
            "layout { tab name=\"a\" { pane \"extra\" } }",
            "pane positional arg",
        ),
        // floating pane: unknown prop / mistyped prop / positional arg
        (
            "layout { tab name=\"a\" { pane\n floating_panes { pane bogus=true } } }",
            "floating pane unknown prop",
        ),
        (
            "layout { tab name=\"a\" { pane\n floating_panes { pane borderless=\"yes\" } } }",
            "floating pane mistyped borderless",
        ),
        (
            "layout { tab name=\"a\" { pane\n floating_panes { pane \"extra\" } } }",
            "floating pane positional arg",
        ),
    ];

    for (input, label) in invalid_cases {
        let res = parse_kdl(input);
        assert!(
            matches!(res, Err(LayoutError::KdlParse { .. })),
            "case `{label}` must return Err(LayoutError::KdlParse), got {res:?}"
        );
    }
}

#[test]
fn r2_5_permits_horizontal_tab_in_kdl_comments() {
    let mut doc = LayoutDocument::new();
    doc.leading_comments.push("\t// tabbed\theader".to_owned());
    doc.trailing_comments
        .push("// footer\twith\ttabs".to_owned());
    doc.tabs.push(TabNode::new("main"));

    let report = validate_document(&doc);
    assert!(
        report.is_valid(),
        "comments with horizontal tabs should be valid, got {:?}",
        report.issues
    );
    let exported = export_kdl(&doc).expect("export comments with horizontal tabs");
    assert!(exported.contains("\t// tabbed\theader"));
    assert!(exported.contains("// footer\twith\ttabs"));
}

#[test]
fn r2_6_rejects_reserved_default_command_prefix_in_comments() {
    for spoof in [
        "// ourio:default_command \"bash\"",
        "  // ourio:default_command \"bash\"",
        "\t// ourio:default_command \"bash\"",
        "// ourio:default_command",
    ] {
        let mut lead = LayoutDocument::new();
        lead.leading_comments.push(spoof.to_owned());
        let lrep = validate_document(&lead);
        assert!(
            lrep.has_code(ValidationCode::InvalidComment),
            "leading comment {spoof:?} must be rejected with InvalidComment"
        );
        assert!(
            export_kdl(&lead).is_err(),
            "leading comment {spoof:?} must fail closed in export_kdl"
        );

        let mut trail = LayoutDocument::new();
        trail.trailing_comments.push(spoof.to_owned());
        let trep = validate_document(&trail);
        assert!(
            trep.has_code(ValidationCode::InvalidComment),
            "trailing comment {spoof:?} must be rejected with InvalidComment"
        );
        assert!(
            export_kdl(&trail).is_err(),
            "trailing comment {spoof:?} must fail closed in export_kdl"
        );
    }
}
