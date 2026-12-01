//! TDD integration tests for visual layout authoring, undo/redo, and live validation.

use ourio_layout_editor::{
    FloatingPane, LayoutDocument, LayoutEditor, LayoutError, PaneDimension, PaneNode, PaneSize,
    PaneTemplate, SplitDirection, TabNode, TabTemplate, ValidationCode, ValidationLimits,
    validate_document, validate_document_with_limits,
};

#[test]
fn visual_editor_add_rename_focus_and_remove_tabs() {
    let mut editor = LayoutEditor::new(LayoutDocument::new());
    let first_tab = editor.add_tab("main");
    let second_tab = editor.add_tab("logs");

    assert_eq!(editor.document().tabs.len(), 2);
    assert_eq!(editor.document().tabs[0].id, first_tab);
    assert_eq!(editor.document().tabs[1].id, second_tab);

    editor.rename_tab(second_tab, "metrics").unwrap();
    assert_eq!(editor.document().tabs[1].name, "metrics");

    editor.focus_tab(second_tab).unwrap();
    assert!(!editor.document().tabs[0].focus);
    assert!(editor.document().tabs[1].focus);

    editor.remove_tab(first_tab).unwrap();
    assert_eq!(editor.document().tabs.len(), 1);
    assert_eq!(editor.document().tabs[0].name, "metrics");
}

#[test]
fn visual_editor_split_resize_and_remove_panes() {
    let mut editor = LayoutEditor::new(LayoutDocument::new());
    let tab_id = editor.add_tab("dev");
    let root_id = editor.document().tabs[0].root.id;

    let (left_id, right_id) = editor
        .split_pane(
            tab_id,
            root_id,
            SplitDirection::Vertical,
            PaneSize::Percent(60),
            PaneSize::Percent(40),
        )
        .unwrap();

    editor
        .set_pane_command(
            tab_id,
            left_id,
            Some("hx".to_owned()),
            vec![".".to_owned()],
            Some("/workspace/app".to_owned()),
        )
        .unwrap();

    editor
        .resize_pane(tab_id, right_id, Some(PaneSize::Fixed(42)))
        .unwrap();

    let (top_right, bottom_right) = editor
        .split_pane(
            tab_id,
            right_id,
            SplitDirection::Horizontal,
            PaneSize::Percent(50),
            PaneSize::Percent(50),
        )
        .unwrap();

    assert_ne!(top_right, bottom_right);
    let tab = &editor.document().tabs[0];
    assert_eq!(tab.root.split_direction, Some(SplitDirection::Vertical));
    assert_eq!(tab.root.children.len(), 2);
    assert_eq!(tab.root.children[0].command.as_deref(), Some("hx"));
    assert_eq!(tab.root.children[0].args, vec!["."]);
    assert_eq!(tab.root.children[0].cwd.as_deref(), Some("/workspace/app"));
    assert_eq!(tab.root.children[1].size, Some(PaneSize::Fixed(42)));
    assert_eq!(tab.root.children[1].children.len(), 2);

    editor.remove_pane(tab_id, bottom_right).unwrap();
    assert_eq!(editor.document().tabs[0].root.children[1].children.len(), 1);

    let report = validate_document(editor.document());
    assert!(report.is_valid(), "unexpected issues: {:?}", report.issues);
}

#[test]
fn visual_editor_add_resize_move_and_remove_floating_pane() {
    let mut editor = LayoutEditor::new(LayoutDocument::new());
    let tab_id = editor.add_tab("main");

    let fp_id = editor
        .add_floating_pane(
            tab_id,
            FloatingPane::new(
                PaneDimension::Percent(10),
                PaneDimension::Percent(15),
                PaneDimension::Percent(80),
                PaneDimension::Percent(70),
            )
            .with_name("monitor")
            .with_command("btop", vec![]),
        )
        .unwrap();

    editor
        .update_floating_pane_geometry(
            tab_id,
            fp_id,
            PaneDimension::Percent(5),
            PaneDimension::Percent(5),
            PaneDimension::Percent(90),
            PaneDimension::Percent(85),
        )
        .unwrap();

    let fp = &editor.document().tabs[0].floating_panes[0];
    assert_eq!(fp.x, PaneDimension::Percent(5));
    assert_eq!(fp.width, PaneDimension::Percent(90));
    assert_eq!(fp.command.as_deref(), Some("btop"));

    editor.remove_floating_pane(tab_id, fp_id).unwrap();
    assert!(editor.document().tabs[0].floating_panes.is_empty());
}

#[test]
fn visual_editor_undo_and_redo_history() {
    let mut editor = LayoutEditor::new(LayoutDocument::new());
    assert!(!editor.can_undo());
    assert!(!editor.can_redo());

    let tab_id = editor.add_tab("first");
    editor.rename_tab(tab_id, "renamed").unwrap();
    assert!(editor.can_undo());
    assert!(!editor.can_redo());

    assert!(editor.undo());
    assert_eq!(editor.document().tabs[0].name, "first");
    assert!(editor.can_redo());

    assert!(editor.undo());
    assert!(editor.document().tabs.is_empty());

    assert!(editor.redo());
    assert_eq!(editor.document().tabs.len(), 1);
    assert_eq!(editor.document().tabs[0].name, "first");

    // New mutation clears redo branch.
    editor.add_tab("second");
    assert!(!editor.can_redo());
    assert_eq!(editor.document().tabs.len(), 2);
}

#[test]
fn validator_catches_invalid_split_proportions_and_zero_fixed() {
    let mut doc = LayoutDocument::new();
    let mut tab = TabNode::new("bad_splits");
    tab.root.split_direction = Some(SplitDirection::Vertical);
    tab.root.children = vec![
        PaneNode::leaf().with_size(PaneSize::Percent(60)),
        PaneNode::leaf().with_size(PaneSize::Percent(50)),
        PaneNode::leaf().with_size(PaneSize::Percent(0)),
        PaneNode::leaf().with_size(PaneSize::Percent(105)),
        PaneNode::leaf().with_size(PaneSize::Fixed(0)),
    ];
    doc.tabs.push(tab);

    let report = validate_document(&doc);
    assert!(!report.is_valid());
    assert!(report.has_code(ValidationCode::InvalidSplitProportion));
    assert!(report.has_code(ValidationCode::SplitPercentOverflow));
}

#[test]
fn validator_catches_invalid_floating_pane_bounds() {
    let mut doc = LayoutDocument::new();
    let mut tab = TabNode::new("floats");
    tab.floating_panes.push(FloatingPane::new(
        PaneDimension::Percent(70),
        PaneDimension::Percent(10),
        PaneDimension::Percent(40),
        PaneDimension::Fixed(0),
    ));
    doc.tabs.push(tab);

    let report = validate_document(&doc);
    assert!(!report.is_valid());
    assert!(report.has_code(ValidationCode::InvalidFloatingGeometry));
}

#[test]
fn validator_catches_missing_tab_and_pane_template_references() {
    let mut doc = LayoutDocument::new();
    let mut tab = TabNode::new("work");
    tab.template = Some("missing_tab_tpl".to_owned());
    tab.root.template = Some("missing_pane_tpl".to_owned());
    doc.tabs.push(tab);

    let report = validate_document(&doc);
    assert!(report.has_code(ValidationCode::MissingTabTemplate));
    assert!(report.has_code(ValidationCode::MissingPaneTemplate));

    // Defining the templates resolves both issues.
    doc.tab_templates.push(TabTemplate::new("missing_tab_tpl"));
    doc.pane_templates
        .push(PaneTemplate::new("missing_pane_tpl"));
    let clean = validate_document(&doc);
    assert!(clean.is_valid(), "unexpected issues: {:?}", clean.issues);
}

#[test]
fn validator_catches_duplicate_tab_names() {
    let mut doc = LayoutDocument::new();
    doc.tabs.push(TabNode::new("editor"));
    doc.tabs.push(TabNode::new("editor"));

    let report = validate_document(&doc);
    assert!(report.has_code(ValidationCode::DuplicateTabName));
}

#[test]
fn validator_catches_control_chars_and_path_traversal() {
    let mut doc = LayoutDocument::new();
    doc.default_cwd = Some("/srv/dev/../../etc".to_owned());
    let mut tab = TabNode::new("bad\nname");
    tab.cwd = Some("/tmp/\x1b[31mred".to_owned());
    tab.root.name = Some("pane\0null".to_owned());
    tab.root.cwd = Some("../secret".to_owned());
    doc.tabs.push(tab);

    let report = validate_document(&doc);
    assert!(report.has_code(ValidationCode::UnsafeControlChar));
    assert!(report.has_code(ValidationCode::PathTraversal));
}

#[test]
fn validator_enforces_depth_and_node_count_bounds() {
    let mut doc = LayoutDocument::new();
    let mut tab = TabNode::new("deep");
    let mut current = PaneNode::leaf();
    for _ in 0..6 {
        let mut parent = PaneNode::leaf();
        parent.split_direction = Some(SplitDirection::Vertical);
        parent.children.push(current);
        current = parent;
    }
    tab.root = current;
    doc.tabs.push(tab);

    let tight_limits = ValidationLimits {
        max_depth: 3,
        max_nodes: 4,
        max_tabs: 8,
        max_floating_panes_per_tab: 4,
    };
    let report = validate_document_with_limits(&doc, &tight_limits);
    assert!(report.has_code(ValidationCode::DepthLimitExceeded));
    assert!(report.has_code(ValidationCode::NodeCountLimitExceeded));
}

#[test]
fn editor_returns_not_found_for_unknown_ids() {
    let mut editor = LayoutEditor::new(LayoutDocument::new());
    let tab_id = editor.add_tab("only");
    editor.remove_tab(tab_id).unwrap();

    let err = editor.rename_tab(tab_id, "ghost").unwrap_err();
    assert!(matches!(err, LayoutError::TabNotFound(_)));
}
