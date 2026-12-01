//! Deterministic Zellij KDL exporter preserving top-level comments.

use std::fmt::Write as _;

use crate::error::{LayoutError, ValidationCode, ValidationReport};
use crate::kdl::DEFAULT_COMMAND_COMMENT_PREFIX;
use crate::model::{
    FloatingPane, LayoutDocument, PaneDimension, PaneNode, PaneSize, PaneTemplate, TabNode,
    TemplateElement,
};
use crate::validation::{is_valid_template_identifier, validate_kdl_comment};

/// Exports a [`LayoutDocument`] into deterministic Zellij KDL, preserving top-level comments.
///
/// Fails closed if any template identifier is invalid/reserved or if any preserved top-level
/// comment does not start with `//` or contains newlines or control characters.
///
/// # Errors
///
/// Returns [`LayoutError::ValidationFailed`] when template identifiers or top-level comments
/// fail safety checks before serialization.
///
/// # Examples
///
/// ```
/// use ourio_layout_editor::{LayoutDocument, TabNode, export_kdl};
///
/// let mut doc = LayoutDocument::new();
/// doc.tabs.push(TabNode::new("main"));
/// let kdl = export_kdl(&doc)?;
/// assert!(kdl.contains("tab name=\"main\""));
/// # Ok::<(), ourio_layout_editor::LayoutError>(())
/// ```
pub fn export_kdl(doc: &LayoutDocument) -> Result<String, LayoutError> {
    validate_export_safety(doc)?;

    let mut out = String::new();
    for comment in &doc.leading_comments {
        out.push_str(comment);
        out.push('\n');
    }
    if let Some(cmd) = &doc.default_command {
        out.push_str(DEFAULT_COMMAND_COMMENT_PREFIX);
        out.push_str(&quote_kdl(cmd));
        for arg in &doc.default_args {
            out.push(' ');
            out.push_str(&quote_kdl(arg));
        }
        out.push('\n');
    }

    out.push_str("layout {\n");
    if let Some(cwd) = &doc.default_cwd {
        let _ = writeln!(out, "    cwd {}", quote_kdl(cwd));
    }
    if let Some(default_tpl) = &doc.default_tab_template {
        out.push_str("    default_tab_template {\n");
        write_template_elements(&default_tpl.elements, 2, &mut out);
        out.push_str("    }\n");
    }
    for tpl in &doc.tab_templates {
        let _ = writeln!(out, "    tab_template name={} {{", quote_kdl(&tpl.name));
        write_template_elements(&tpl.elements, 2, &mut out);
        out.push_str("    }\n");
    }
    for tpl in &doc.pane_templates {
        write_pane_template(tpl, &mut out);
    }
    for tab in &doc.tabs {
        write_tab(tab, &mut out);
    }
    out.push_str("}\n");

    for comment in &doc.trailing_comments {
        out.push_str(comment);
        out.push('\n');
    }
    Ok(out)
}

fn validate_export_safety(doc: &LayoutDocument) -> Result<(), LayoutError> {
    let mut report = ValidationReport::default();

    for (idx, comment) in doc.leading_comments.iter().enumerate() {
        validate_kdl_comment(comment, &format!("leading_comments[{idx}]"), &mut report);
    }
    for (idx, comment) in doc.trailing_comments.iter().enumerate() {
        validate_kdl_comment(comment, &format!("trailing_comments[{idx}]"), &mut report);
    }

    for (idx, tpl) in doc.tab_templates.iter().enumerate() {
        check_export_identifier(
            &tpl.name,
            &format!("tab_templates[{idx}].name"),
            &mut report,
        );
        validate_template_elements_identifiers(
            &tpl.elements,
            &format!("tab_templates[{idx}]"),
            &mut report,
        );
    }
    if let Some(default_tpl) = &doc.default_tab_template {
        validate_template_elements_identifiers(
            &default_tpl.elements,
            "default_tab_template",
            &mut report,
        );
    }
    for (idx, tpl) in doc.pane_templates.iter().enumerate() {
        check_export_identifier(
            &tpl.name,
            &format!("pane_templates[{idx}].name"),
            &mut report,
        );
    }

    for (idx, tab) in doc.tabs.iter().enumerate() {
        let loc = format!("tabs[{idx}]");
        if let Some(tpl_name) = &tab.template {
            check_export_identifier(tpl_name, &format!("{loc}.template"), &mut report);
        }
        validate_pane_identifiers(&tab.root, &format!("{loc}.root"), &mut report);
        for (fidx, fp) in tab.floating_panes.iter().enumerate() {
            if let Some(tpl_name) = &fp.template {
                check_export_identifier(
                    tpl_name,
                    &format!("{loc}.floating_panes[{fidx}].template"),
                    &mut report,
                );
            }
        }
    }

    if report.is_valid() {
        Ok(())
    } else {
        Err(LayoutError::ValidationFailed(report))
    }
}

fn check_export_identifier(name: &str, location: &str, report: &mut ValidationReport) {
    if !is_valid_template_identifier(name) {
        report.push(
            ValidationCode::InvalidIdentifier,
            location,
            format!("template identifier {name:?} is not a valid non-reserved KDL identifier"),
        );
    }
}

fn validate_template_elements_identifiers(
    elements: &[TemplateElement],
    prefix: &str,
    report: &mut ValidationReport,
) {
    for (idx, elem) in elements.iter().enumerate() {
        if let TemplateElement::Pane(pane) = elem {
            validate_pane_identifiers(pane, &format!("{prefix}.elements[{idx}]"), report);
        }
    }
}

fn validate_pane_identifiers(pane: &PaneNode, location: &str, report: &mut ValidationReport) {
    if let Some(tpl_name) = &pane.template {
        check_export_identifier(tpl_name, &format!("{location}.template"), report);
    }
    for (idx, child) in pane.children.iter().enumerate() {
        validate_pane_identifiers(child, &format!("{location}.children[{idx}]"), report);
    }
}

fn write_template_elements(elements: &[TemplateElement], indent: usize, out: &mut String) {
    for elem in elements {
        match elem {
            TemplateElement::Children => {
                push_indent(indent, out);
                out.push_str("children\n");
            }
            TemplateElement::Pane(pane) => write_pane(pane, indent, out),
        }
    }
}

fn write_pane_template(tpl: &PaneTemplate, out: &mut String) {
    let _ = writeln!(out, "    pane_template name={} {{", quote_kdl(&tpl.name));
    if let Some(cmd) = &tpl.command {
        let _ = writeln!(out, "        command {}", quote_kdl(cmd));
    }
    if !tpl.args.is_empty() {
        out.push_str("        args");
        for arg in &tpl.args {
            out.push(' ');
            out.push_str(&quote_kdl(arg));
        }
        out.push('\n');
    }
    if let Some(cwd) = &tpl.cwd {
        let _ = writeln!(out, "        cwd {}", quote_kdl(cwd));
    }
    if let Some(size) = tpl.size {
        let _ = writeln!(out, "        size {}", format_pane_size(size));
    }
    if tpl.borderless {
        out.push_str("        borderless true\n");
    }
    if tpl.start_suspended {
        out.push_str("        start_suspended true\n");
    }
    out.push_str("    }\n");
}

fn write_tab(tab: &TabNode, out: &mut String) {
    push_indent(1, out);
    let node_name = tab.template.as_deref().unwrap_or("tab");
    out.push_str(node_name);
    if !tab.name.is_empty() {
        let _ = write!(out, " name={}", quote_kdl(&tab.name));
    }
    if tab.focus {
        out.push_str(" focus=true");
    }
    if let Some(cwd) = &tab.cwd {
        let _ = write!(out, " cwd={}", quote_kdl(cwd));
    }
    if let Some(dir) = tab.split_direction {
        let _ = write!(out, " split_direction={}", quote_kdl(dir.as_kdl_str()));
    }
    if tab.hide_floating_panes {
        out.push_str(" hide_floating_panes=true");
    }
    out.push_str(" {\n");

    if is_implicit_direct_children_root(&tab.root) {
        for child in &tab.root.children {
            write_pane(child, 2, out);
        }
    } else {
        write_pane(&tab.root, 2, out);
    }

    if !tab.floating_panes.is_empty() {
        push_indent(2, out);
        out.push_str("floating_panes {\n");
        for fp in &tab.floating_panes {
            write_floating_pane(fp, 3, out);
        }
        push_indent(2, out);
        out.push_str("}\n");
    }

    push_indent(1, out);
    out.push_str("}\n");
}

fn is_implicit_direct_children_root(root: &PaneNode) -> bool {
    !root.children.is_empty()
        && root.split_direction.is_none()
        && root.name.is_none()
        && root.template.is_none()
        && root.size.is_none()
        && root.command.is_none()
        && root.args.is_empty()
        && root.cwd.is_none()
        && !root.borderless
        && !root.focus
        && !root.start_suspended
}

fn write_pane(pane: &PaneNode, indent: usize, out: &mut String) {
    push_indent(indent, out);
    let node_name = pane.template.as_deref().unwrap_or("pane");
    out.push_str(node_name);

    if let Some(name) = &pane.name {
        let _ = write!(out, " name={}", quote_kdl(name));
    }
    if let Some(size) = pane.size {
        let _ = write!(out, " size={}", format_pane_size(size));
    }
    if let Some(dir) = pane.split_direction {
        let _ = write!(out, " split_direction={}", quote_kdl(dir.as_kdl_str()));
    }
    if let Some(cmd) = &pane.command {
        let _ = write!(out, " command={}", quote_kdl(cmd));
    }
    if let Some(cwd) = &pane.cwd {
        let _ = write!(out, " cwd={}", quote_kdl(cwd));
    }
    if pane.borderless {
        out.push_str(" borderless=true");
    }
    if pane.focus {
        out.push_str(" focus=true");
    }
    if pane.start_suspended {
        out.push_str(" start_suspended=true");
    }

    let has_block = !pane.args.is_empty() || !pane.children.is_empty();
    if has_block {
        out.push_str(" {\n");
        if !pane.args.is_empty() {
            push_indent(indent.saturating_add(1), out);
            out.push_str("args");
            for arg in &pane.args {
                out.push(' ');
                out.push_str(&quote_kdl(arg));
            }
            out.push('\n');
        }
        for child in &pane.children {
            write_pane(child, indent.saturating_add(1), out);
        }
        push_indent(indent, out);
        out.push_str("}\n");
    } else {
        out.push('\n');
    }
}

fn write_floating_pane(fp: &FloatingPane, indent: usize, out: &mut String) {
    push_indent(indent, out);
    let node_name = fp.template.as_deref().unwrap_or("pane");
    out.push_str(node_name);

    if let Some(name) = &fp.name {
        let _ = write!(out, " name={}", quote_kdl(name));
    }
    let _ = write!(
        out,
        " x={} y={} width={} height={}",
        format_pane_dim(fp.x),
        format_pane_dim(fp.y),
        format_pane_dim(fp.width),
        format_pane_dim(fp.height),
    );
    if let Some(cmd) = &fp.command {
        let _ = write!(out, " command={}", quote_kdl(cmd));
    }
    if let Some(cwd) = &fp.cwd {
        let _ = write!(out, " cwd={}", quote_kdl(cwd));
    }
    if fp.borderless {
        out.push_str(" borderless=true");
    }
    if fp.start_suspended {
        out.push_str(" start_suspended=true");
    }

    if fp.args.is_empty() {
        out.push('\n');
    } else {
        out.push_str(" {\n");
        push_indent(indent.saturating_add(1), out);
        out.push_str("args");
        for arg in &fp.args {
            out.push(' ');
            out.push_str(&quote_kdl(arg));
        }
        out.push('\n');
        push_indent(indent, out);
        out.push_str("}\n");
    }
}

fn push_indent(level: usize, out: &mut String) {
    for _ in 0..level {
        out.push_str("    ");
    }
}

fn format_pane_size(size: PaneSize) -> String {
    match size {
        PaneSize::Percent(pct) => format!("\"{pct}%\""),
        PaneSize::Fixed(val) => val.to_string(),
    }
}

fn format_pane_dim(dim: PaneDimension) -> String {
    match dim {
        PaneDimension::Percent(pct) => format!("\"{pct}%\""),
        PaneDimension::Fixed(val) => val.to_string(),
    }
}

fn quote_kdl(value: &str) -> String {
    let mut out = String::with_capacity(value.len().saturating_add(2));
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}
