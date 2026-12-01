//! Live validator for [`crate::LayoutDocument`] instances.

use std::collections::HashSet;
use std::path::{Component, Path};

use crate::error::{ValidationCode, ValidationLimits, ValidationReport};
use crate::model::{
    FloatingPane, LayoutDocument, PaneDimension, PaneNode, PaneSize, TemplateElement,
};

/// Zellij reserved keywords that cannot be used as bare template node identifiers.
const RESERVED_KDL_KEYWORDS: &[&str] = &[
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
    "split_direction",
    "hide_floating_panes",
    "name",
    "plugin",
    "edit",
    "close_on_exit",
    "swap_tiled_layout",
    "swap_floating_layout",
    "new_tab_template",
    "true",
    "false",
    "null",
];

/// Returns `true` when `name` matches `[A-Za-z_][A-Za-z0-9_-]*` and is not a Zellij reserved keyword.
#[must_use]
pub(crate) fn is_valid_template_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    if !chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-') {
        return false;
    }
    !RESERVED_KDL_KEYWORDS.contains(&name)
}

/// Validates a preserved top-level KDL comment entry.
pub(crate) fn validate_kdl_comment(comment: &str, location: &str, report: &mut ValidationReport) {
    if comment
        .chars()
        .any(|ch| ch == '\n' || ch == '\r' || (ch.is_control() && ch != '\t'))
    {
        report.push(
            ValidationCode::UnsafeControlChar,
            location,
            "comment must not contain newlines or control characters",
        );
    }
    let trimmed = comment.trim_start_matches([' ', '\t']);
    if !trimmed.starts_with("//") {
        report.push(
            ValidationCode::InvalidComment,
            location,
            "top-level comment must start with `//`",
        );
    } else if trimmed.starts_with("// ourio:default_command") {
        report.push(
            ValidationCode::InvalidComment,
            location,
            "comment must not use reserved `// ourio:default_command` metadata prefix",
        );
    }
}

/// Validates `doc` using the default [`ValidationLimits`].
///
/// # Examples
///
/// ```
/// use ourio_layout_editor::{LayoutDocument, TabNode, validate_document};
///
/// let mut doc = LayoutDocument::new();
/// doc.tabs.push(TabNode::new("main"));
/// let report = validate_document(&doc);
/// assert!(report.is_valid());
/// ```
#[must_use]
pub fn validate_document(doc: &LayoutDocument) -> ValidationReport {
    validate_document_with_limits(doc, &ValidationLimits::default())
}

/// Validates `doc` against explicit structural `limits`.
#[must_use]
pub fn validate_document_with_limits(
    doc: &LayoutDocument,
    limits: &ValidationLimits,
) -> ValidationReport {
    let mut report = ValidationReport::default();

    for (idx, comment) in doc.leading_comments.iter().enumerate() {
        validate_kdl_comment(comment, &format!("leading_comments[{idx}]"), &mut report);
    }
    for (idx, comment) in doc.trailing_comments.iter().enumerate() {
        validate_kdl_comment(comment, &format!("trailing_comments[{idx}]"), &mut report);
    }

    if let Some(cwd) = &doc.default_cwd {
        validate_cwd(cwd, "default_cwd", &mut report);
    }
    if let Some(cmd) = &doc.default_command {
        validate_safe_text(cmd, "default_command", &mut report);
    } else if !doc.default_args.is_empty() {
        report.push(
            ValidationCode::ArgsWithoutCommand,
            "default_args",
            "`default_args` requires `default_command` to be set",
        );
    }
    for (idx, arg) in doc.default_args.iter().enumerate() {
        validate_safe_text(arg, &format!("default_args[{idx}]"), &mut report);
    }

    let mut all_template_names = HashSet::new();
    let mut tab_template_names = HashSet::new();
    for (idx, tpl) in doc.tab_templates.iter().enumerate() {
        let loc = format!("tab_templates[{idx}]");
        if tpl.name.trim().is_empty() {
            report.push(
                ValidationCode::EmptyIdentifier,
                &loc,
                "tab template name must not be empty",
            );
        } else {
            validate_safe_text(&tpl.name, &format!("{loc}.name"), &mut report);
            if !is_valid_template_identifier(&tpl.name) {
                report.push(
                    ValidationCode::InvalidIdentifier,
                    format!("{loc}.name"),
                    format!(
                        "tab template name {:?} is not a valid non-reserved KDL identifier",
                        tpl.name
                    ),
                );
            }
            if !all_template_names.insert(tpl.name.as_str()) {
                report.push(
                    ValidationCode::DuplicateTemplateName,
                    &loc,
                    format!("duplicate template name {:?}", tpl.name),
                );
            }
            tab_template_names.insert(tpl.name.as_str());
        }
    }

    let mut pane_template_names = HashSet::new();
    let mut pane_templates_with_cmd = HashSet::new();
    for (idx, tpl) in doc.pane_templates.iter().enumerate() {
        let loc = format!("pane_templates[{idx}]");
        if tpl.name.trim().is_empty() {
            report.push(
                ValidationCode::EmptyIdentifier,
                &loc,
                "pane template name must not be empty",
            );
        } else {
            validate_safe_text(&tpl.name, &format!("{loc}.name"), &mut report);
            if !is_valid_template_identifier(&tpl.name) {
                report.push(
                    ValidationCode::InvalidIdentifier,
                    format!("{loc}.name"),
                    format!(
                        "pane template name {:?} is not a valid non-reserved KDL identifier",
                        tpl.name
                    ),
                );
            }
            if !all_template_names.insert(tpl.name.as_str()) {
                report.push(
                    ValidationCode::DuplicateTemplateName,
                    &loc,
                    format!("duplicate template name {:?}", tpl.name),
                );
            }
            pane_template_names.insert(tpl.name.as_str());
            if tpl.command.is_some() {
                pane_templates_with_cmd.insert(tpl.name.as_str());
            }
        }
        if let Some(size) = tpl.size {
            validate_pane_size(size, &format!("{loc}.size"), &mut report);
        }
        if let Some(cmd) = &tpl.command {
            validate_safe_text(cmd, &format!("{loc}.command"), &mut report);
        } else {
            if !tpl.args.is_empty() {
                report.push(
                    ValidationCode::ArgsWithoutCommand,
                    format!("{loc}.args"),
                    "pane template `args` requires `command` to be set",
                );
            }
            if tpl.start_suspended {
                report.push(
                    ValidationCode::ArgsWithoutCommand,
                    format!("{loc}.start_suspended"),
                    "pane template `start_suspended` requires `command` to be set",
                );
            }
        }
        for (aidx, arg) in tpl.args.iter().enumerate() {
            validate_safe_text(arg, &format!("{loc}.args[{aidx}]"), &mut report);
        }
        if let Some(cwd) = &tpl.cwd {
            validate_cwd(cwd, &format!("{loc}.cwd"), &mut report);
        }
    }

    let mut total_nodes: usize = 0;

    if let Some(default_tpl) = &doc.default_tab_template {
        validate_template_elements(
            &default_tpl.elements,
            "default_tab_template",
            &pane_template_names,
            &pane_templates_with_cmd,
            limits,
            &mut total_nodes,
            &mut report,
        );
    }

    for (idx, tpl) in doc.tab_templates.iter().enumerate() {
        validate_template_elements(
            &tpl.elements,
            &format!("tab_templates[{idx}]"),
            &pane_template_names,
            &pane_templates_with_cmd,
            limits,
            &mut total_nodes,
            &mut report,
        );
    }

    if doc.tabs.len() > limits.max_tabs {
        report.push(
            ValidationCode::TabCountLimitExceeded,
            "tabs",
            format!(
                "document has {} tabs, exceeding maximum {}",
                doc.tabs.len(),
                limits.max_tabs
            ),
        );
    }

    let mut seen_tab_names = HashSet::new();
    for (idx, tab) in doc.tabs.iter().enumerate() {
        let loc = format!("tabs[{idx}]");
        validate_safe_text(&tab.name, &format!("{loc}.name"), &mut report);
        if !tab.name.is_empty() && !seen_tab_names.insert(tab.name.as_str()) {
            report.push(
                ValidationCode::DuplicateTabName,
                format!("{loc}.name"),
                format!("duplicate tab name {:?}", tab.name),
            );
        }
        if let Some(tpl_name) = &tab.template {
            validate_safe_text(tpl_name, &format!("{loc}.template"), &mut report);
            if !is_valid_template_identifier(tpl_name) {
                report.push(
                    ValidationCode::InvalidIdentifier,
                    format!("{loc}.template"),
                    format!(
                        "tab template reference {:?} is not a valid non-reserved KDL identifier",
                        tpl_name
                    ),
                );
            }
            if !tab_template_names.contains(tpl_name.as_str()) {
                report.push(
                    ValidationCode::MissingTabTemplate,
                    format!("{loc}.template"),
                    format!("referenced tab template {:?} is not defined", tpl_name),
                );
            }
        }
        if let Some(cwd) = &tab.cwd {
            validate_cwd(cwd, &format!("{loc}.cwd"), &mut report);
        }

        validate_pane_tree(
            &tab.root,
            &format!("{loc}.root"),
            1,
            &pane_template_names,
            &pane_templates_with_cmd,
            limits,
            &mut total_nodes,
            &mut report,
        );

        if tab.floating_panes.len() > limits.max_floating_panes_per_tab {
            report.push(
                ValidationCode::FloatingPaneLimitExceeded,
                format!("{loc}.floating_panes"),
                format!(
                    "tab has {} floating panes, exceeding maximum {}",
                    tab.floating_panes.len(),
                    limits.max_floating_panes_per_tab
                ),
            );
        }

        for (fidx, fp) in tab.floating_panes.iter().enumerate() {
            total_nodes = total_nodes.saturating_add(1);
            validate_floating_pane(
                fp,
                &format!("{loc}.floating_panes[{fidx}]"),
                &pane_template_names,
                &pane_templates_with_cmd,
                &mut report,
            );
        }
    }

    if total_nodes > limits.max_nodes {
        report.push(
            ValidationCode::NodeCountLimitExceeded,
            "document",
            format!(
                "document contains {total_nodes} nodes, exceeding maximum {}",
                limits.max_nodes
            ),
        );
    }

    report
}

fn validate_template_elements(
    elements: &[TemplateElement],
    prefix: &str,
    pane_templates: &HashSet<&str>,
    pane_templates_with_cmd: &HashSet<&str>,
    limits: &ValidationLimits,
    total_nodes: &mut usize,
    report: &mut ValidationReport,
) {
    let children_count = elements
        .iter()
        .filter(|elem| matches!(elem, TemplateElement::Children))
        .count();
    if children_count != 1 {
        report.push(
            ValidationCode::InvalidTabTemplate,
            format!("{prefix}.elements"),
            format!(
                "tab template must contain exactly one `children` placeholder (found {children_count})"
            ),
        );
    }

    for (idx, elem) in elements.iter().enumerate() {
        if let TemplateElement::Pane(pane) = elem {
            validate_pane_tree(
                pane,
                &format!("{prefix}.elements[{idx}]"),
                1,
                pane_templates,
                pane_templates_with_cmd,
                limits,
                total_nodes,
                report,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn validate_pane_tree(
    pane: &PaneNode,
    location: &str,
    depth: usize,
    pane_templates: &HashSet<&str>,
    pane_templates_with_cmd: &HashSet<&str>,
    limits: &ValidationLimits,
    total_nodes: &mut usize,
    report: &mut ValidationReport,
) {
    *total_nodes = total_nodes.saturating_add(1);
    if depth > limits.max_depth {
        report.push(
            ValidationCode::DepthLimitExceeded,
            location,
            format!(
                "pane tree depth {depth} exceeds maximum {}",
                limits.max_depth
            ),
        );
        // Iteratively count remaining descendants so node-count bounds are still enforced.
        let mut stack: Vec<&PaneNode> = pane.children.iter().collect();
        while let Some(node) = stack.pop() {
            *total_nodes = total_nodes.saturating_add(1);
            if *total_nodes > limits.max_nodes {
                break;
            }
            stack.extend(node.children.iter());
        }
        return;
    }

    if let Some(name) = &pane.name {
        validate_safe_text(name, &format!("{location}.name"), report);
    }
    if let Some(tpl_name) = &pane.template {
        validate_safe_text(tpl_name, &format!("{location}.template"), report);
        if !is_valid_template_identifier(tpl_name) {
            report.push(
                ValidationCode::InvalidIdentifier,
                format!("{location}.template"),
                format!(
                    "pane template reference {:?} is not a valid non-reserved KDL identifier",
                    tpl_name
                ),
            );
        }
        if !pane_templates.contains(tpl_name.as_str()) {
            report.push(
                ValidationCode::MissingPaneTemplate,
                format!("{location}.template"),
                format!("referenced pane template {:?} is not defined", tpl_name),
            );
        }
    }
    if let Some(size) = pane.size {
        validate_pane_size(size, &format!("{location}.size"), report);
    }
    if !pane.children.is_empty()
        && (pane.command.is_some()
            || !pane.args.is_empty()
            || pane.template.is_some()
            || pane.cwd.is_some()
            || pane.borderless
            || pane.start_suspended)
    {
        report.push(
            ValidationCode::InvalidContainerPane,
            location,
            "container pane with children must not set `command`, `args`, `template`, `cwd`, `borderless`, or `start_suspended`",
        );
    }
    if let Some(cmd) = &pane.command {
        validate_safe_text(cmd, &format!("{location}.command"), report);
    }
    let has_effective_command = pane.command.is_some()
        || pane
            .template
            .as_deref()
            .is_some_and(|name| pane_templates_with_cmd.contains(name));
    if !pane.args.is_empty() && !has_effective_command {
        report.push(
            ValidationCode::ArgsWithoutCommand,
            format!("{location}.args"),
            "pane `args` requires `command` or a pane template with `command`",
        );
    }
    if pane.start_suspended && !has_effective_command {
        report.push(
            ValidationCode::ArgsWithoutCommand,
            format!("{location}.start_suspended"),
            "pane `start_suspended` requires `command` or a pane template with `command`",
        );
    }
    for (idx, arg) in pane.args.iter().enumerate() {
        validate_safe_text(arg, &format!("{location}.args[{idx}]"), report);
    }
    if let Some(cwd) = &pane.cwd {
        validate_cwd(cwd, &format!("{location}.cwd"), report);
    }

    let mut percent_sum: u32 = 0;
    for (idx, child) in pane.children.iter().enumerate() {
        if let Some(PaneSize::Percent(pct)) = child.size {
            percent_sum = percent_sum.saturating_add(u32::from(pct));
        }
        validate_pane_tree(
            child,
            &format!("{location}.children[{idx}]"),
            depth.saturating_add(1),
            pane_templates,
            pane_templates_with_cmd,
            limits,
            total_nodes,
            report,
        );
    }
    if percent_sum > 100 {
        report.push(
            ValidationCode::SplitPercentOverflow,
            location,
            format!("child pane percentages sum to {percent_sum}%, exceeding 100%"),
        );
    }
}

fn validate_pane_size(size: PaneSize, location: &str, report: &mut ValidationReport) {
    match size {
        PaneSize::Percent(0) => report.push(
            ValidationCode::InvalidSplitProportion,
            location,
            "percentage size must be between 1% and 100% (got 0%)",
        ),
        PaneSize::Percent(pct) if pct > 100 => report.push(
            ValidationCode::InvalidSplitProportion,
            location,
            format!("percentage size must be between 1% and 100% (got {pct}%)"),
        ),
        PaneSize::Fixed(0) => report.push(
            ValidationCode::InvalidSplitProportion,
            location,
            "fixed pane size must be greater than 0",
        ),
        PaneSize::Percent(_) | PaneSize::Fixed(_) => {}
    }
}

fn validate_floating_pane(
    fp: &FloatingPane,
    location: &str,
    pane_templates: &HashSet<&str>,
    pane_templates_with_cmd: &HashSet<&str>,
    report: &mut ValidationReport,
) {
    if let Some(name) = &fp.name {
        validate_safe_text(name, &format!("{location}.name"), report);
    }
    if let Some(tpl_name) = &fp.template {
        validate_safe_text(tpl_name, &format!("{location}.template"), report);
        if !is_valid_template_identifier(tpl_name) {
            report.push(
                ValidationCode::InvalidIdentifier,
                format!("{location}.template"),
                format!(
                    "floating pane template reference {:?} is not a valid non-reserved KDL identifier",
                    tpl_name
                ),
            );
        }
        if !pane_templates.contains(tpl_name.as_str()) {
            report.push(
                ValidationCode::MissingPaneTemplate,
                format!("{location}.template"),
                format!("referenced pane template {:?} is not defined", tpl_name),
            );
        }
    }
    if let Some(cmd) = &fp.command {
        validate_safe_text(cmd, &format!("{location}.command"), report);
    }
    let has_effective_command = fp.command.is_some()
        || fp
            .template
            .as_deref()
            .is_some_and(|name| pane_templates_with_cmd.contains(name));
    if !fp.args.is_empty() && !has_effective_command {
        report.push(
            ValidationCode::ArgsWithoutCommand,
            format!("{location}.args"),
            "floating pane `args` requires `command` or a pane template with `command`",
        );
    }
    if fp.start_suspended && !has_effective_command {
        report.push(
            ValidationCode::ArgsWithoutCommand,
            format!("{location}.start_suspended"),
            "floating pane `start_suspended` requires `command` or a pane template with `command`",
        );
    }
    for (idx, arg) in fp.args.iter().enumerate() {
        validate_safe_text(arg, &format!("{location}.args[{idx}]"), report);
    }
    if let Some(cwd) = &fp.cwd {
        validate_cwd(cwd, &format!("{location}.cwd"), report);
    }

    validate_floating_offset(fp.x, &format!("{location}.x"), report);
    validate_floating_offset(fp.y, &format!("{location}.y"), report);
    validate_floating_extent(fp.width, &format!("{location}.width"), report);
    validate_floating_extent(fp.height, &format!("{location}.height"), report);

    if let (PaneDimension::Percent(x), PaneDimension::Percent(w)) = (fp.x, fp.width)
        && u16::from(x) + u16::from(w) > 100
    {
        report.push(
            ValidationCode::InvalidFloatingGeometry,
            location,
            format!("floating pane horizontal span x({x}%) + width({w}%) exceeds 100%"),
        );
    }
    if let (PaneDimension::Percent(y), PaneDimension::Percent(h)) = (fp.y, fp.height)
        && u16::from(y) + u16::from(h) > 100
    {
        report.push(
            ValidationCode::InvalidFloatingGeometry,
            location,
            format!("floating pane vertical span y({y}%) + height({h}%) exceeds 100%"),
        );
    }
}

fn validate_floating_offset(dim: PaneDimension, location: &str, report: &mut ValidationReport) {
    if let PaneDimension::Percent(pct) = dim
        && pct > 100
    {
        report.push(
            ValidationCode::InvalidFloatingGeometry,
            location,
            format!("floating pane offset {pct}% exceeds 100%"),
        );
    }
}

fn validate_floating_extent(dim: PaneDimension, location: &str, report: &mut ValidationReport) {
    match dim {
        PaneDimension::Percent(0) => report.push(
            ValidationCode::InvalidFloatingGeometry,
            location,
            "floating pane percentage extent must be between 1% and 100% (got 0%)",
        ),
        PaneDimension::Percent(pct) if pct > 100 => report.push(
            ValidationCode::InvalidFloatingGeometry,
            location,
            format!("floating pane percentage extent {pct}% exceeds 100%"),
        ),
        PaneDimension::Fixed(0) => report.push(
            ValidationCode::InvalidFloatingGeometry,
            location,
            "floating pane fixed extent must be greater than 0",
        ),
        PaneDimension::Percent(_) | PaneDimension::Fixed(_) => {}
    }
}

fn validate_safe_text(value: &str, location: &str, report: &mut ValidationReport) {
    if value.chars().any(char::is_control) {
        report.push(
            ValidationCode::UnsafeControlChar,
            location,
            "value contains unsafe ASCII/Unicode control characters",
        );
    }
}

fn validate_cwd(cwd: &str, location: &str, report: &mut ValidationReport) {
    validate_safe_text(cwd, location, report);
    if Path::new(cwd)
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        report.push(
            ValidationCode::PathTraversal,
            location,
            format!("working directory {cwd:?} contains parent-directory traversal (`..`)"),
        );
    }
}
