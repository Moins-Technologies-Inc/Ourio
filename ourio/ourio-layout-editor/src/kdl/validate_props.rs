//! Property and positional-argument schema validation for Zellij KDL nodes.

use crate::error::LayoutError;
use crate::kdl::lexer::{KdlNode, KdlValue};
use crate::model::{PaneDimension, PaneSize, SplitDirection};

#[derive(Debug, Clone, Copy)]
enum PropType {
    String,
    Bool,
    SizeOrDim,
}

impl PropType {
    const fn label(self) -> &'static str {
        match self {
            Self::String => "string",
            Self::Bool => "boolean",
            Self::SizeOrDim => "size/dimension (string or integer)",
        }
    }

    const fn matches(self, val: &KdlValue) -> bool {
        match self {
            Self::String => matches!(val, KdlValue::String(_)),
            Self::Bool => matches!(val, KdlValue::Bool(_)),
            Self::SizeOrDim => matches!(val, KdlValue::String(_) | KdlValue::Int(_)),
        }
    }
}

const TAB_TEMPLATE_PROPS: &[(&str, PropType)] = &[("name", PropType::String)];

const PANE_TEMPLATE_PROPS: &[(&str, PropType)] = &[
    ("name", PropType::String),
    ("command", PropType::String),
    ("cwd", PropType::String),
    ("size", PropType::SizeOrDim),
    ("borderless", PropType::Bool),
    ("start_suspended", PropType::Bool),
];

const TAB_PROPS: &[(&str, PropType)] = &[
    ("name", PropType::String),
    ("focus", PropType::Bool),
    ("cwd", PropType::String),
    ("split_direction", PropType::String),
    ("hide_floating_panes", PropType::Bool),
];

const TILED_PANE_PROPS: &[(&str, PropType)] = &[
    ("name", PropType::String),
    ("size", PropType::SizeOrDim),
    ("split_direction", PropType::String),
    ("command", PropType::String),
    ("cwd", PropType::String),
    ("borderless", PropType::Bool),
    ("focus", PropType::Bool),
    ("start_suspended", PropType::Bool),
];

const FLOATING_PANE_PROPS: &[(&str, PropType)] = &[
    ("name", PropType::String),
    ("x", PropType::SizeOrDim),
    ("y", PropType::SizeOrDim),
    ("width", PropType::SizeOrDim),
    ("height", PropType::SizeOrDim),
    ("command", PropType::String),
    ("cwd", PropType::String),
    ("borderless", PropType::Bool),
    ("start_suspended", PropType::Bool),
];

fn validate_node_header(
    node: &KdlNode,
    context: &str,
    allowed_props: &[(&str, PropType)],
) -> Result<(), LayoutError> {
    if !node.args.is_empty() {
        return Err(LayoutError::KdlParse {
            line: node.line,
            column: node.column,
            message: format!("unexpected positional argument on `{context}` node"),
        });
    }
    for (key, val) in &node.props {
        let Some((_, expected)) = allowed_props.iter().find(|(allowed, _)| allowed == key) else {
            return Err(LayoutError::KdlParse {
                line: node.line,
                column: node.column,
                message: format!("unknown property `{key}` on `{context}` node"),
            });
        };
        if !expected.matches(val) {
            return Err(LayoutError::KdlParse {
                line: node.line,
                column: node.column,
                message: format!(
                    "invalid type for property `{key}` on `{context}` node: expected {}",
                    expected.label()
                ),
            });
        }
    }
    Ok(())
}

pub(crate) fn validate_layout_node(node: &KdlNode) -> Result<(), LayoutError> {
    validate_node_header(node, "layout", &[])
}

pub(crate) fn validate_default_tab_template_node(node: &KdlNode) -> Result<(), LayoutError> {
    validate_node_header(node, "default_tab_template", &[])
}

pub(crate) fn validate_tab_template_node(node: &KdlNode) -> Result<(), LayoutError> {
    validate_node_header(node, "tab_template", TAB_TEMPLATE_PROPS)
}

pub(crate) fn validate_pane_template_node(node: &KdlNode) -> Result<(), LayoutError> {
    validate_node_header(node, "pane_template", PANE_TEMPLATE_PROPS)
}

pub(crate) fn validate_tab_node(node: &KdlNode) -> Result<(), LayoutError> {
    validate_node_header(node, "tab", TAB_PROPS)
}

pub(crate) fn validate_floating_panes_node(node: &KdlNode) -> Result<(), LayoutError> {
    validate_node_header(node, "floating_panes", &[])
}

pub(crate) fn validate_tiled_pane_node(node: &KdlNode) -> Result<(), LayoutError> {
    validate_node_header(node, "pane", TILED_PANE_PROPS)
}

pub(crate) fn validate_floating_pane_node(node: &KdlNode) -> Result<(), LayoutError> {
    validate_node_header(node, "floating pane", FLOATING_PANE_PROPS)
}

pub(crate) fn validate_children_node(node: &KdlNode) -> Result<(), LayoutError> {
    validate_node_header(node, "children", &[])?;
    if !node.children.is_empty() {
        return Err(LayoutError::KdlParse {
            line: node.line,
            column: node.column,
            message: "`children` placeholder must not contain child nodes".to_owned(),
        });
    }
    Ok(())
}

pub(crate) fn validate_single_arg_child(node: &KdlNode, field: &str) -> Result<(), LayoutError> {
    if !node.props.is_empty() {
        return Err(LayoutError::KdlParse {
            line: node.line,
            column: node.column,
            message: format!("unexpected property on `{field}` node"),
        });
    }
    if !node.children.is_empty() {
        return Err(LayoutError::KdlParse {
            line: node.line,
            column: node.column,
            message: format!("`{field}` node must not contain child nodes"),
        });
    }
    if node.args.len() > 1 {
        return Err(LayoutError::KdlParse {
            line: node.line,
            column: node.column,
            message: format!("`{field}` node accepts at most one positional argument"),
        });
    }
    Ok(())
}

pub(crate) fn validate_args_child(node: &KdlNode) -> Result<(), LayoutError> {
    if !node.props.is_empty() {
        return Err(LayoutError::KdlParse {
            line: node.line,
            column: node.column,
            message: "unexpected property on `args` node".to_owned(),
        });
    }
    if !node.children.is_empty() {
        return Err(LayoutError::KdlParse {
            line: node.line,
            column: node.column,
            message: "`args` node must not contain child nodes".to_owned(),
        });
    }
    Ok(())
}

pub(crate) fn require_first_arg_str<'a>(
    node: &'a KdlNode,
    field: &str,
) -> Result<&'a str, LayoutError> {
    validate_single_arg_child(node, field)?;
    node.first_arg_str().ok_or_else(|| LayoutError::KdlParse {
        line: node.line,
        column: node.column,
        message: format!("`{field}` child node requires a string argument"),
    })
}

pub(crate) fn parse_child_bool(node: &KdlNode, field: &str) -> Result<bool, LayoutError> {
    validate_single_arg_child(node, field)?;
    match node.args.first() {
        Some(KdlValue::Bool(b)) => Ok(*b),
        _ => Err(LayoutError::KdlParse {
            line: node.line,
            column: node.column,
            message: format!("`{field}` child node requires a boolean argument"),
        }),
    }
}

pub(crate) fn parse_child_pane_size(node: &KdlNode) -> Result<PaneSize, LayoutError> {
    validate_single_arg_child(node, "size")?;
    let val = node.args.first().ok_or_else(|| LayoutError::KdlParse {
        line: node.line,
        column: node.column,
        message: "`size` child node requires a size argument".to_owned(),
    })?;
    parse_pane_size(val, node.line, node.column)
}

pub(crate) fn parse_child_pane_dim(
    node: &KdlNode,
    field: &str,
) -> Result<PaneDimension, LayoutError> {
    validate_single_arg_child(node, field)?;
    let val = node.args.first().ok_or_else(|| LayoutError::KdlParse {
        line: node.line,
        column: node.column,
        message: format!("`{field}` child node requires a dimension argument"),
    })?;
    parse_pane_dim(val, node.line, node.column)
}

pub(crate) fn collect_string_args(node: &KdlNode) -> Result<Vec<String>, LayoutError> {
    validate_args_child(node)?;
    let mut out = Vec::with_capacity(node.args.len());
    for arg in &node.args {
        match arg {
            KdlValue::String(s) => out.push(s.clone()),
            _ => {
                return Err(LayoutError::KdlParse {
                    line: node.line,
                    column: node.column,
                    message: "`args` entries must be strings".to_owned(),
                });
            }
        }
    }
    Ok(out)
}

pub(crate) fn parse_split_dir(
    value: &str,
    line: usize,
    column: usize,
) -> Result<SplitDirection, LayoutError> {
    SplitDirection::from_kdl_str(value).ok_or_else(|| LayoutError::KdlParse {
        line,
        column,
        message: format!(
            "invalid split_direction {value:?}; expected \"horizontal\" or \"vertical\""
        ),
    })
}

pub(crate) fn parse_pane_size(
    val: &KdlValue,
    line: usize,
    column: usize,
) -> Result<PaneSize, LayoutError> {
    match val {
        KdlValue::String(s) => {
            if let Some(num) = s.strip_suffix('%') {
                let pct: u8 = num.parse().map_err(|_| LayoutError::KdlParse {
                    line,
                    column,
                    message: format!("invalid percentage size {s:?}"),
                })?;
                Ok(PaneSize::Percent(pct))
            } else {
                Err(LayoutError::KdlParse {
                    line,
                    column,
                    message: format!("expected percentage string like \"50%\", got {s:?}"),
                })
            }
        }
        KdlValue::Int(n) => {
            u16::try_from(*n)
                .map(PaneSize::Fixed)
                .map_err(|_| LayoutError::KdlParse {
                    line,
                    column,
                    message: format!("fixed size out of range: {n}"),
                })
        }
        KdlValue::Bool(_) => Err(LayoutError::KdlParse {
            line,
            column,
            message: "boolean is not a valid pane size".to_owned(),
        }),
    }
}

pub(crate) fn parse_pane_dim(
    val: &KdlValue,
    line: usize,
    column: usize,
) -> Result<PaneDimension, LayoutError> {
    match val {
        KdlValue::String(s) => {
            if let Some(num) = s.strip_suffix('%') {
                let pct: u8 = num.parse().map_err(|_| LayoutError::KdlParse {
                    line,
                    column,
                    message: format!("invalid percentage dimension {s:?}"),
                })?;
                Ok(PaneDimension::Percent(pct))
            } else {
                Err(LayoutError::KdlParse {
                    line,
                    column,
                    message: format!("expected percentage dimension like \"10%\", got {s:?}"),
                })
            }
        }
        KdlValue::Int(n) => {
            u16::try_from(*n)
                .map(PaneDimension::Fixed)
                .map_err(|_| LayoutError::KdlParse {
                    line,
                    column,
                    message: format!("fixed dimension out of range: {n}"),
                })
        }
        KdlValue::Bool(_) => Err(LayoutError::KdlParse {
            line,
            column,
            message: "boolean is not a valid floating pane dimension".to_owned(),
        }),
    }
}
