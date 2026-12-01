//! Zellij KDL parser and round-trip exporter with top-level comment preservation.

mod export;
mod lexer;
mod validate_props;

use std::collections::HashSet;

use tracing::debug;

use crate::error::{LayoutError, ValidationLimits};
use crate::model::{
    FloatingPane, LayoutDocument, PaneDimension, PaneNode, PaneTemplate, TabNode, TabTemplate,
    TemplateElement,
};

pub use export::export_kdl;

use lexer::{KdlNode, Parser, TokenKind, tokenize};
use validate_props::{
    collect_string_args, parse_child_bool, parse_child_pane_dim, parse_child_pane_size,
    parse_pane_dim, parse_pane_size, parse_split_dir, require_first_arg_str,
    validate_children_node, validate_default_tab_template_node, validate_floating_pane_node,
    validate_floating_panes_node, validate_layout_node, validate_pane_template_node,
    validate_tab_node, validate_tab_template_node, validate_tiled_pane_node,
};

/// Structured top-level KDL comment prefix used to round-trip `default_command`/`default_args`.
pub(crate) const DEFAULT_COMMAND_COMMENT_PREFIX: &str = "// ourio:default_command ";

/// Parses a Zellij KDL layout string into a [`LayoutDocument`] using default [`ValidationLimits`].
///
/// Preserves untouched top-level comments appearing before and after the `layout { ... }` block.
///
/// # Errors
///
/// Returns [`LayoutError::KdlParse`] on syntax errors, missing `layout` block, or exceeded depth
/// and node-count bounds.
///
/// # Examples
///
/// ```
/// use ourio_layout_editor::{export_kdl, parse_kdl};
///
/// let input = "layout {\n    tab name=\"main\" {\n        pane\n    }\n}\n";
/// let doc = parse_kdl(input)?;
/// assert_eq!(doc.tabs.len(), 1);
/// assert_eq!(export_kdl(&doc)?, input);
/// # Ok::<(), ourio_layout_editor::LayoutError>(())
/// ```
pub fn parse_kdl(input: &str) -> Result<LayoutDocument, LayoutError> {
    parse_kdl_with_limits(input, &ValidationLimits::default())
}

/// Parses a Zellij KDL layout string while enforcing custom structural `limits`.
///
/// # Errors
///
/// Returns [`LayoutError::KdlParse`] on syntax errors or when structural bounds are exceeded.
pub fn parse_kdl_with_limits(
    input: &str,
    limits: &ValidationLimits,
) -> Result<LayoutDocument, LayoutError> {
    let max_tokens = limits
        .max_nodes
        .saturating_add(limits.max_tabs)
        .saturating_add(16)
        .saturating_mul(64)
        .clamp(1024, 262_144);
    let tokens = tokenize(input, max_tokens)?;
    let parser_max_depth = limits.max_depth.saturating_add(3).max(5);
    let parser_max_nodes = limits
        .max_nodes
        .saturating_mul(8)
        .saturating_add(limits.max_tabs.saturating_mul(4))
        .saturating_add(32);
    let mut parser = Parser::new(tokens, parser_max_depth, parser_max_nodes);

    let mut leading_comments = Vec::new();
    let mut trailing_comments = Vec::new();
    let mut default_command: Option<String> = None;
    let mut default_args: Vec<String> = Vec::new();
    let mut layout_node: Option<KdlNode> = None;

    while let Some(tok) = parser.peek() {
        match &tok.kind {
            TokenKind::Newline | TokenKind::Semicolon => {
                parser.advance();
            }
            TokenKind::Comment(text) => {
                let comment = text.clone();
                let line = tok.line;
                let column = tok.column;
                parser.advance();
                if layout_node.is_none() {
                    if let Some(rest) = comment.strip_prefix(DEFAULT_COMMAND_COMMENT_PREFIX) {
                        let (cmd, args) = parse_default_command_comment(rest, line, column)?;
                        default_command = Some(cmd);
                        default_args = args;
                    } else {
                        leading_comments.push(comment);
                    }
                } else {
                    trailing_comments.push(comment);
                }
            }
            TokenKind::Ident(_) | TokenKind::StringLit(_) => {
                let node = parser.parse_node(1)?;
                if node.name == "layout" {
                    if layout_node.is_some() {
                        return Err(LayoutError::KdlParse {
                            line: node.line,
                            column: node.column,
                            message: "multiple top-level `layout` blocks are not supported"
                                .to_owned(),
                        });
                    }
                    layout_node = Some(node);
                } else {
                    return Err(LayoutError::KdlParse {
                        line: node.line,
                        column: node.column,
                        message: format!(
                            "unexpected top-level node {:?}; expected `layout`",
                            node.name
                        ),
                    });
                }
            }
            _ => {
                return Err(LayoutError::KdlParse {
                    line: tok.line,
                    column: tok.column,
                    message: "unexpected token at top level".to_owned(),
                });
            }
        }
    }

    let layout = layout_node.ok_or_else(|| LayoutError::KdlParse {
        line: 1,
        column: 1,
        message: "missing top-level `layout { ... }` block".to_owned(),
    })?;

    let mut doc = build_document(&layout, limits)?;
    doc.leading_comments = leading_comments;
    doc.trailing_comments = trailing_comments;
    doc.default_command = default_command;
    doc.default_args = default_args;
    debug!(tabs = doc.tabs.len(), "parsed Zellij KDL layout");
    Ok(doc)
}

fn parse_default_command_comment(
    rest: &str,
    line: usize,
    column: usize,
) -> Result<(String, Vec<String>), LayoutError> {
    let tokens = tokenize(rest, 256)?;
    let mut parts = Vec::new();
    for tok in tokens {
        match tok.kind {
            TokenKind::StringLit(s) => parts.push(s),
            TokenKind::Newline => {}
            _ => {
                return Err(LayoutError::KdlParse {
                    line,
                    column,
                    message: "malformed `ourio:default_command` metadata comment".to_owned(),
                });
            }
        }
    }
    let mut iter = parts.into_iter();
    let Some(cmd) = iter.next() else {
        return Err(LayoutError::KdlParse {
            line,
            column,
            message: "`ourio:default_command` metadata comment requires a command string"
                .to_owned(),
        });
    };
    Ok((cmd, iter.collect()))
}

fn build_document(
    layout: &KdlNode,
    limits: &ValidationLimits,
) -> Result<LayoutDocument, LayoutError> {
    validate_layout_node(layout)?;
    let mut doc = LayoutDocument::new();
    let mut total_nodes: usize = 0;

    let mut tab_tpl_names = HashSet::new();
    let mut pane_tpl_names = HashSet::new();
    for child in &layout.children {
        if child.name == "tab_template"
            && let Some(name) = child.prop_str("name")
        {
            tab_tpl_names.insert(name.to_owned());
        } else if child.name == "pane_template"
            && let Some(name) = child.prop_str("name")
        {
            pane_tpl_names.insert(name.to_owned());
        }
    }

    for child in &layout.children {
        match child.name.as_str() {
            "cwd" => {
                if doc.default_cwd.is_some() {
                    return Err(LayoutError::KdlParse {
                        line: child.line,
                        column: child.column,
                        message: "duplicate `cwd` node inside `layout`".to_owned(),
                    });
                }
                doc.default_cwd = Some(require_first_arg_str(child, "cwd")?.to_owned());
            }
            "default_tab_template" => {
                if doc.default_tab_template.is_some() {
                    return Err(LayoutError::KdlParse {
                        line: child.line,
                        column: child.column,
                        message: "duplicate `default_tab_template` node inside `layout`".to_owned(),
                    });
                }
                validate_default_tab_template_node(child)?;
                doc.default_tab_template = Some(parse_tab_template(
                    child,
                    "",
                    &pane_tpl_names,
                    limits,
                    &mut total_nodes,
                )?);
            }
            "tab_template" => {
                validate_tab_template_node(child)?;
                let name = child
                    .prop_str("name")
                    .ok_or_else(|| LayoutError::KdlParse {
                        line: child.line,
                        column: child.column,
                        message: "`tab_template` requires a `name=\"...\"` property".to_owned(),
                    })?;
                doc.tab_templates.push(parse_tab_template(
                    child,
                    name,
                    &pane_tpl_names,
                    limits,
                    &mut total_nodes,
                )?);
            }
            "pane_template" => {
                doc.pane_templates.push(parse_pane_template(child)?);
            }
            "tab" => {
                ensure_tab_limit(doc.tabs.len(), limits, child.line, child.column)?;
                doc.tabs.push(parse_tab(
                    child,
                    None,
                    &pane_tpl_names,
                    limits,
                    &mut total_nodes,
                )?);
            }
            other if tab_tpl_names.contains(other) => {
                ensure_tab_limit(doc.tabs.len(), limits, child.line, child.column)?;
                doc.tabs.push(parse_tab(
                    child,
                    Some(other.to_owned()),
                    &pane_tpl_names,
                    limits,
                    &mut total_nodes,
                )?);
            }
            other => {
                return Err(LayoutError::KdlParse {
                    line: child.line,
                    column: child.column,
                    message: format!("unsupported node {other:?} inside `layout`"),
                });
            }
        }
    }
    Ok(doc)
}

fn ensure_tab_limit(
    current_tabs: usize,
    limits: &ValidationLimits,
    line: usize,
    column: usize,
) -> Result<(), LayoutError> {
    if current_tabs >= limits.max_tabs {
        return Err(LayoutError::KdlParse {
            line,
            column,
            message: format!("tab count exceeds maximum {}", limits.max_tabs),
        });
    }
    Ok(())
}

fn count_node(
    total_nodes: &mut usize,
    limits: &ValidationLimits,
    line: usize,
    column: usize,
) -> Result<(), LayoutError> {
    *total_nodes = total_nodes.saturating_add(1);
    if *total_nodes > limits.max_nodes {
        return Err(LayoutError::KdlParse {
            line,
            column,
            message: format!("pane node count exceeds maximum {}", limits.max_nodes),
        });
    }
    Ok(())
}

fn check_depth(
    depth: usize,
    limits: &ValidationLimits,
    line: usize,
    column: usize,
) -> Result<(), LayoutError> {
    if depth > limits.max_depth {
        return Err(LayoutError::KdlParse {
            line,
            column,
            message: format!(
                "pane tree depth {depth} exceeds maximum {}",
                limits.max_depth
            ),
        });
    }
    Ok(())
}

fn parse_tab_template(
    node: &KdlNode,
    name: &str,
    pane_tpl_names: &HashSet<String>,
    limits: &ValidationLimits,
    total_nodes: &mut usize,
) -> Result<TabTemplate, LayoutError> {
    let mut elements = Vec::new();
    for child in &node.children {
        if child.name == "children" {
            validate_children_node(child)?;
            elements.push(TemplateElement::Children);
        } else {
            elements.push(TemplateElement::Pane(parse_pane(
                child,
                pane_tpl_names,
                1,
                limits,
                total_nodes,
            )?));
        }
    }
    Ok(TabTemplate {
        name: name.to_owned(),
        elements,
    })
}

fn parse_pane_template(node: &KdlNode) -> Result<PaneTemplate, LayoutError> {
    validate_pane_template_node(node)?;
    let name = node.prop_str("name").ok_or_else(|| LayoutError::KdlParse {
        line: node.line,
        column: node.column,
        message: "`pane_template` requires a `name=\"...\"` property".to_owned(),
    })?;
    let mut tpl = PaneTemplate::new(name);
    if let Some(cmd) = node.prop_str("command") {
        tpl.command = Some(cmd.to_owned());
    }
    if let Some(cwd) = node.prop_str("cwd") {
        tpl.cwd = Some(cwd.to_owned());
    }
    if let Some(val) = node.prop("size") {
        tpl.size = Some(parse_pane_size(val, node.line, node.column)?);
    }
    tpl.borderless = node.prop_bool("borderless").unwrap_or(false);
    tpl.start_suspended = node.prop_bool("start_suspended").unwrap_or(false);

    for child in &node.children {
        match child.name.as_str() {
            "command" => {
                tpl.command = Some(require_first_arg_str(child, "command")?.to_owned());
            }
            "args" => {
                tpl.args = collect_string_args(child)?;
            }
            "cwd" => {
                tpl.cwd = Some(require_first_arg_str(child, "cwd")?.to_owned());
            }
            "size" => {
                tpl.size = Some(parse_child_pane_size(child)?);
            }
            "borderless" => {
                tpl.borderless = parse_child_bool(child, "borderless")?;
            }
            "start_suspended" => {
                tpl.start_suspended = parse_child_bool(child, "start_suspended")?;
            }
            other => {
                return Err(LayoutError::KdlParse {
                    line: child.line,
                    column: child.column,
                    message: format!("unknown child node {other:?} inside `pane_template`"),
                });
            }
        }
    }
    Ok(tpl)
}

fn parse_tab(
    node: &KdlNode,
    template: Option<String>,
    pane_tpl_names: &HashSet<String>,
    limits: &ValidationLimits,
    total_nodes: &mut usize,
) -> Result<TabNode, LayoutError> {
    validate_tab_node(node)?;
    let mut tab = TabNode::new(node.prop_str("name").unwrap_or(""));
    tab.template = template;
    tab.focus = node.prop_bool("focus").unwrap_or(false);
    tab.cwd = node.prop_str("cwd").map(ToOwned::to_owned);
    tab.hide_floating_panes = node.prop_bool("hide_floating_panes").unwrap_or(false);
    if let Some(dir_str) = node.prop_str("split_direction") {
        tab.split_direction = Some(parse_split_dir(dir_str, node.line, node.column)?);
    }

    let direct_pane_count = node
        .children
        .iter()
        .filter(|child| child.name != "floating_panes")
        .count();
    let pane_start_depth = if direct_pane_count > 1 {
        check_depth(1, limits, node.line, node.column)?;
        count_node(total_nodes, limits, node.line, node.column)?;
        2
    } else {
        1
    };

    let mut panes = Vec::new();
    for child in &node.children {
        if child.name == "floating_panes" {
            validate_floating_panes_node(child)?;
            for fp_node in &child.children {
                if tab.floating_panes.len() >= limits.max_floating_panes_per_tab {
                    return Err(LayoutError::KdlParse {
                        line: fp_node.line,
                        column: fp_node.column,
                        message: format!(
                            "floating pane count exceeds maximum {}",
                            limits.max_floating_panes_per_tab
                        ),
                    });
                }
                count_node(total_nodes, limits, fp_node.line, fp_node.column)?;
                tab.floating_panes
                    .push(parse_floating_pane(fp_node, pane_tpl_names)?);
            }
        } else {
            panes.push(parse_pane(
                child,
                pane_tpl_names,
                pane_start_depth,
                limits,
                total_nodes,
            )?);
        }
    }

    if panes.is_empty() {
        check_depth(1, limits, node.line, node.column)?;
        count_node(total_nodes, limits, node.line, node.column)?;
    } else if panes.len() == 1 {
        if let Some(root) = panes.into_iter().next() {
            tab.root = root;
        }
    } else {
        tab.root.children = panes;
    }
    Ok(tab)
}

fn parse_pane(
    node: &KdlNode,
    pane_tpl_names: &HashSet<String>,
    depth: usize,
    limits: &ValidationLimits,
    total_nodes: &mut usize,
) -> Result<PaneNode, LayoutError> {
    check_depth(depth, limits, node.line, node.column)?;
    count_node(total_nodes, limits, node.line, node.column)?;

    let mut pane = PaneNode::leaf();
    if node.name != "pane" {
        if pane_tpl_names.contains(&node.name) {
            pane.template = Some(node.name.clone());
        } else {
            return Err(LayoutError::KdlParse {
                line: node.line,
                column: node.column,
                message: format!("unknown pane node {:?}", node.name),
            });
        }
    }
    validate_tiled_pane_node(node)?;

    pane.name = node.prop_str("name").map(ToOwned::to_owned);
    if let Some(size_val) = node.prop("size") {
        pane.size = Some(parse_pane_size(size_val, node.line, node.column)?);
    }
    if let Some(dir_str) = node.prop_str("split_direction") {
        pane.split_direction = Some(parse_split_dir(dir_str, node.line, node.column)?);
    }
    pane.command = node.prop_str("command").map(ToOwned::to_owned);
    pane.cwd = node.prop_str("cwd").map(ToOwned::to_owned);
    pane.borderless = node.prop_bool("borderless").unwrap_or(false);
    pane.focus = node.prop_bool("focus").unwrap_or(false);
    pane.start_suspended = node.prop_bool("start_suspended").unwrap_or(false);

    for child in &node.children {
        match child.name.as_str() {
            "args" => {
                pane.args = collect_string_args(child)?;
            }
            "command" => {
                pane.command = Some(require_first_arg_str(child, "command")?.to_owned());
            }
            "cwd" => {
                pane.cwd = Some(require_first_arg_str(child, "cwd")?.to_owned());
            }
            "size" => {
                pane.size = Some(parse_child_pane_size(child)?);
            }
            "split_direction" => {
                let dir_str = require_first_arg_str(child, "split_direction")?;
                pane.split_direction = Some(parse_split_dir(dir_str, child.line, child.column)?);
            }
            "borderless" => {
                pane.borderless = parse_child_bool(child, "borderless")?;
            }
            "focus" => {
                pane.focus = parse_child_bool(child, "focus")?;
            }
            "start_suspended" => {
                pane.start_suspended = parse_child_bool(child, "start_suspended")?;
            }
            "pane" => {
                pane.children.push(parse_pane(
                    child,
                    pane_tpl_names,
                    depth.saturating_add(1),
                    limits,
                    total_nodes,
                )?);
            }
            other if pane_tpl_names.contains(other) => {
                pane.children.push(parse_pane(
                    child,
                    pane_tpl_names,
                    depth.saturating_add(1),
                    limits,
                    total_nodes,
                )?);
            }
            other => {
                return Err(LayoutError::KdlParse {
                    line: child.line,
                    column: child.column,
                    message: format!("unknown child node {other:?} inside `pane`"),
                });
            }
        }
    }
    Ok(pane)
}

fn parse_floating_pane(
    node: &KdlNode,
    pane_tpl_names: &HashSet<String>,
) -> Result<FloatingPane, LayoutError> {
    if node.name != "pane" && !pane_tpl_names.contains(&node.name) {
        return Err(LayoutError::KdlParse {
            line: node.line,
            column: node.column,
            message: format!("unknown floating pane node {:?}", node.name),
        });
    }
    validate_floating_pane_node(node)?;

    let x = node
        .prop("x")
        .map(|v| parse_pane_dim(v, node.line, node.column))
        .transpose()?
        .unwrap_or(PaneDimension::Percent(10));
    let y = node
        .prop("y")
        .map(|v| parse_pane_dim(v, node.line, node.column))
        .transpose()?
        .unwrap_or(PaneDimension::Percent(10));
    let width = node
        .prop("width")
        .map(|v| parse_pane_dim(v, node.line, node.column))
        .transpose()?
        .unwrap_or(PaneDimension::Percent(80));
    let height = node
        .prop("height")
        .map(|v| parse_pane_dim(v, node.line, node.column))
        .transpose()?
        .unwrap_or(PaneDimension::Percent(80));

    let mut fp = FloatingPane::new(x, y, width, height);
    if node.name != "pane" {
        if pane_tpl_names.contains(&node.name) {
            fp.template = Some(node.name.clone());
        } else {
            return Err(LayoutError::KdlParse {
                line: node.line,
                column: node.column,
                message: format!("unknown floating pane node {:?}", node.name),
            });
        }
    }
    fp.name = node.prop_str("name").map(ToOwned::to_owned);
    fp.command = node.prop_str("command").map(ToOwned::to_owned);
    fp.cwd = node.prop_str("cwd").map(ToOwned::to_owned);
    fp.borderless = node.prop_bool("borderless").unwrap_or(false);
    fp.start_suspended = node.prop_bool("start_suspended").unwrap_or(false);

    for child in &node.children {
        match child.name.as_str() {
            "args" => {
                fp.args = collect_string_args(child)?;
            }
            "command" => {
                fp.command = Some(require_first_arg_str(child, "command")?.to_owned());
            }
            "cwd" => {
                fp.cwd = Some(require_first_arg_str(child, "cwd")?.to_owned());
            }
            "x" => {
                fp.x = parse_child_pane_dim(child, "x")?;
            }
            "y" => {
                fp.y = parse_child_pane_dim(child, "y")?;
            }
            "width" => {
                fp.width = parse_child_pane_dim(child, "width")?;
            }
            "height" => {
                fp.height = parse_child_pane_dim(child, "height")?;
            }
            "borderless" => {
                fp.borderless = parse_child_bool(child, "borderless")?;
            }
            "start_suspended" => {
                fp.start_suspended = parse_child_bool(child, "start_suspended")?;
            }
            other => {
                return Err(LayoutError::KdlParse {
                    line: child.line,
                    column: child.column,
                    message: format!("unknown child node {other:?} inside floating `pane`"),
                });
            }
        }
    }
    Ok(fp)
}
