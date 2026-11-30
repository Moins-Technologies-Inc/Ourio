//! Bounded, panic-free pure Rust parser for Zellij KDL `keybinds` blocks.

use crate::keymap::{
    KeyChord, KeyParseError, LeaderConfig, ZellijKeybinds, ZellijMode, ZellijPreset,
};

/// Maximum input size accepted by the KDL parser (256 KiB).
pub const MAX_KDL_BYTES: usize = 256 * 1024;

/// Maximum brace nesting depth accepted by the KDL parser.
pub const MAX_KDL_DEPTH: usize = 32;

/// Error returned when parsing a Zellij KDL configuration.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KdlError {
    /// Input exceeded `MAX_KDL_BYTES`.
    #[error("KDL input too large ({len} bytes, max {max})")]
    InputTooLarge {
        /// Actual byte length.
        len: usize,
        /// Configured maximum byte length.
        max: usize,
    },
    /// Block nesting exceeded `MAX_KDL_DEPTH`.
    #[error("KDL nesting exceeds max depth {max}")]
    NestingTooDeep {
        /// Configured maximum nesting depth.
        max: usize,
    },
    /// Unterminated string or raw string literal.
    #[error("unterminated string literal at byte {offset}")]
    UnterminatedString {
        /// Byte offset where the string began.
        offset: usize,
    },
    /// Unterminated `/* ... */` block comment.
    #[error("unterminated block comment at byte {offset}")]
    UnterminatedBlockComment {
        /// Byte offset where the comment began.
        offset: usize,
    },
    /// Unexpected closing brace or unbalanced braces.
    #[error("unbalanced braces at byte {offset}")]
    UnbalancedBraces {
        /// Byte offset of the mismatch.
        offset: usize,
    },
    /// Invalid key chord inside `bind` or `unbind`.
    #[error("invalid key chord '{chord}': {source}")]
    InvalidKeyChord {
        /// Raw chord text.
        chord: String,
        /// Underlying key chord parse error.
        #[source]
        source: KeyParseError,
    },
    /// Unknown Zellij mode name in a mode block or `shared_except`/`shared_among` argument.
    #[error("unknown Zellij mode: {mode}")]
    UnknownMode {
        /// Raw mode name.
        mode: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TokenKind {
    Word(String),
    Str(String),
    LBrace,
    RBrace,
    Semi,
    Newline,
    SlashDash,
}

#[derive(Debug, Clone)]
struct Token {
    kind: TokenKind,
    offset: usize,
}

#[derive(Debug, Clone)]
struct KdlNode {
    name: String,
    args: Vec<String>,
    props: Vec<(String, String)>,
    children: Vec<KdlNode>,
}

/// Parse a Zellij KDL configuration string and return the resolved [`ZellijKeybinds`].
///
/// Supports Zellij `0.46.1` KDL syntax including `clear-defaults`, `preset`, leader placeholders
/// (`{primary}`, `{secondary}`, `{unlock}`), `//` and `/* ... */` comments, `/-` slashdash
/// comments, raw strings (`r#"..."#`), `\` line continuations, and quoted properties (`key="val"`).
///
/// # Example
///
/// ```
/// use ourio_a11y_keymap::kdl_parser::parse_zellij_keybinds;
/// use ourio_a11y_keymap::keymap::{KeyChord, ZellijMode};
///
/// let parsed = parse_zellij_keybinds(r#"keybinds { normal { bind "{primary} p" { SwitchToMode "Pane"; } } }"#)
///     .expect("valid KDL");
/// let ctrl_p = KeyChord::parse_zellij("Ctrl p").expect("valid chord");
/// assert_eq!(parsed.get(ZellijMode::Normal, ctrl_p), Some("SwitchToMode \"Pane\""));
/// ```
pub fn parse_zellij_keybinds(input: &str) -> Result<ZellijKeybinds, KdlError> {
    if input.len() > MAX_KDL_BYTES {
        tracing::warn!(
            input_bytes = input.len(),
            max_bytes = MAX_KDL_BYTES,
            "rejected oversized KDL input"
        );
        return Err(KdlError::InputTooLarge {
            len: input.len(),
            max: MAX_KDL_BYTES,
        });
    }

    let tokens = tokenize(input)?;
    let mut cursor = Cursor::new(&tokens);
    let nodes = parse_node_list(&mut cursor, 0)?;

    let mut result = ZellijKeybinds::with_defaults();

    for node in &nodes {
        if node.name.eq_ignore_ascii_case("keybinds") {
            let leaders = LeaderConfig::from_props(&node.props);
            let preset_prop = prop_value(&node.props, "preset");
            let preset_empty = preset_prop
                .is_some_and(|p| p.eq_ignore_ascii_case("none") || p.eq_ignore_ascii_case("empty"));
            result = if has_clear_defaults(&node.props) || preset_empty {
                ZellijKeybinds::empty()
            } else if preset_prop.is_some_and(|p| p.eq_ignore_ascii_case("unlock-first")) {
                ZellijKeybinds::from_preset(ZellijPreset::UnlockFirst, &leaders)?
            } else {
                ZellijKeybinds::from_preset(ZellijPreset::Default, &leaders)?
            };
            apply_keybinds_block(node, &leaders, &mut result)?;
        }
    }

    tracing::debug!(
        input_bytes = input.len(),
        binding_count = result.bindings.len(),
        "parsed zellij keybinds"
    );

    Ok(result)
}

pub(crate) fn apply_preset_kdl(
    kdl: &str,
    leaders: &LeaderConfig,
    out: &mut ZellijKeybinds,
) -> Result<(), KdlError> {
    let tokens = tokenize(kdl)?;
    let mut cursor = Cursor::new(&tokens);
    let nodes = parse_node_list(&mut cursor, 0)?;
    for node in &nodes {
        if node.name.eq_ignore_ascii_case("keybinds") {
            apply_keybinds_block(node, leaders, out)?;
        }
    }
    Ok(())
}

fn prop_value<'a>(props: &'a [(String, String)], key: &str) -> Option<&'a str> {
    props
        .iter()
        .rev()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.as_str())
}

fn has_clear_defaults(props: &[(String, String)]) -> bool {
    prop_value(props, "clear-defaults").is_some_and(|v| v.eq_ignore_ascii_case("true"))
}

fn apply_keybinds_block(
    node: &KdlNode,
    leaders: &LeaderConfig,
    out: &mut ZellijKeybinds,
) -> Result<(), KdlError> {
    for child in &node.children {
        let name_lower = child.name.to_ascii_lowercase();
        match name_lower.as_str() {
            "unbind" => {
                for raw in &child.args {
                    let chord = parse_kdl_chord(raw, leaders)?;
                    for mode in ZellijMode::ALL {
                        out.bindings.remove(&(mode, chord));
                    }
                }
            }
            "shared" => {
                let modes: Vec<ZellijMode> = ZellijMode::ALL.to_vec();
                apply_mode_children(&child.children, &modes, leaders, out)?;
            }
            "shared_except" => {
                let mut excluded = Vec::with_capacity(child.args.len());
                for arg in &child.args {
                    let mode = ZellijMode::from_kdl_name(arg)
                        .ok_or_else(|| KdlError::UnknownMode { mode: arg.clone() })?;
                    excluded.push(mode);
                }
                let modes: Vec<ZellijMode> = ZellijMode::ALL
                    .into_iter()
                    .filter(|m| !excluded.contains(m))
                    .collect();
                apply_mode_children(&child.children, &modes, leaders, out)?;
            }
            "shared_among" => {
                let mut modes = Vec::with_capacity(child.args.len());
                for arg in &child.args {
                    let mode = ZellijMode::from_kdl_name(arg)
                        .ok_or_else(|| KdlError::UnknownMode { mode: arg.clone() })?;
                    modes.push(mode);
                }
                apply_mode_children(&child.children, &modes, leaders, out)?;
            }
            other => {
                let mode =
                    ZellijMode::from_kdl_name(other).ok_or_else(|| KdlError::UnknownMode {
                        mode: child.name.clone(),
                    })?;
                if has_clear_defaults(&child.props) {
                    out.bindings.retain(|(m, _), _| *m != mode);
                }
                apply_mode_children(&child.children, &[mode], leaders, out)?;
            }
        }
    }
    Ok(())
}

fn apply_mode_children(
    children: &[KdlNode],
    modes: &[ZellijMode],
    leaders: &LeaderConfig,
    out: &mut ZellijKeybinds,
) -> Result<(), KdlError> {
    for stmt in children {
        let lower = stmt.name.to_ascii_lowercase();
        match lower.as_str() {
            "bind" => {
                let action_desc = summarize_actions(&stmt.children);
                for raw in &stmt.args {
                    let chord = parse_kdl_chord(raw, leaders)?;
                    for &mode in modes {
                        out.bindings.insert((mode, chord), action_desc.clone());
                    }
                }
            }
            "unbind" => {
                for raw in &stmt.args {
                    let chord = parse_kdl_chord(raw, leaders)?;
                    for &mode in modes {
                        out.bindings.remove(&(mode, chord));
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn summarize_actions(actions: &[KdlNode]) -> String {
    if actions.is_empty() {
        return "NoOp".into();
    }
    let parts: Vec<String> = actions
        .iter()
        .map(|a| {
            if a.args.is_empty() {
                a.name.clone()
            } else {
                let quoted_args: Vec<String> = a.args.iter().map(|s| format!("\"{s}\"")).collect();
                format!("{} {}", a.name, quoted_args.join(" "))
            }
        })
        .collect();
    parts.join("; ")
}

fn parse_kdl_chord(raw: &str, leaders: &LeaderConfig) -> Result<KeyChord, KdlError> {
    let expanded = leaders.expand(raw);
    KeyChord::parse_zellij(&expanded).map_err(|source| KdlError::InvalidKeyChord {
        chord: raw.to_owned(),
        source,
    })
}

fn tokenize(input: &str) -> Result<Vec<Token>, KdlError> {
    let mut tokens = Vec::new();
    let mut chars = input.char_indices().peekable();

    while let Some((offset, ch)) = chars.next() {
        match ch {
            ' ' | '\t' | '\r' => {}
            '\n' => tokens.push(Token {
                kind: TokenKind::Newline,
                offset,
            }),
            ';' => tokens.push(Token {
                kind: TokenKind::Semi,
                offset,
            }),
            '{' => tokens.push(Token {
                kind: TokenKind::LBrace,
                offset,
            }),
            '}' => tokens.push(Token {
                kind: TokenKind::RBrace,
                offset,
            }),
            '\\' => {
                // KDL line continuation: consume horizontal whitespace, optional // comment, and newline.
                while let Some(&(_, next)) = chars.peek() {
                    if matches!(next, ' ' | '\t' | '\r') {
                        chars.next();
                    } else if next == '/' {
                        let mut clone = chars.clone();
                        clone.next();
                        if matches!(clone.peek(), Some((_, '/'))) {
                            chars.next();
                            chars.next();
                            while let Some(&(_, c)) = chars.peek() {
                                if c == '\n' {
                                    break;
                                }
                                chars.next();
                            }
                        }
                        break;
                    } else {
                        break;
                    }
                }
                if matches!(chars.peek(), Some((_, '\n'))) {
                    chars.next();
                }
            }
            '/' => match chars.peek().copied() {
                Some((_, '/')) => {
                    chars.next();
                    for (_, c) in chars.by_ref() {
                        if c == '\n' {
                            tokens.push(Token {
                                kind: TokenKind::Newline,
                                offset,
                            });
                            break;
                        }
                    }
                }
                Some((_, '*')) => {
                    chars.next();
                    let mut depth = 1_usize;
                    while depth > 0 {
                        let Some((_, c)) = chars.next() else {
                            tracing::warn!(offset, "unterminated KDL block comment");
                            return Err(KdlError::UnterminatedBlockComment { offset });
                        };
                        if c == '/' && matches!(chars.peek(), Some((_, '*'))) {
                            chars.next();
                            depth += 1;
                        } else if c == '*' && matches!(chars.peek(), Some((_, '/'))) {
                            chars.next();
                            depth -= 1;
                        }
                    }
                }
                Some((_, '-')) => {
                    chars.next();
                    tokens.push(Token {
                        kind: TokenKind::SlashDash,
                        offset,
                    });
                }
                _ => {
                    let mut word = String::from('/');
                    collect_word(&mut chars, &mut word);
                    tokens.push(Token {
                        kind: TokenKind::Word(word),
                        offset,
                    });
                }
            },
            '"' => {
                let s = read_quoted_string(&mut chars, offset)?;
                tokens.push(Token {
                    kind: TokenKind::Str(s),
                    offset,
                });
            }
            'r' if starts_raw_string(&chars) => {
                let hashes = count_and_consume_hashes(&mut chars);
                // Consume opening '"'
                chars.next();
                let s = read_raw_string(&mut chars, hashes, offset)?;
                tokens.push(Token {
                    kind: TokenKind::Str(s),
                    offset,
                });
            }
            '#' if starts_raw_string(&chars) => {
                let hashes = 1 + count_and_consume_hashes(&mut chars);
                // Consume opening '"'
                chars.next();
                let s = read_raw_string(&mut chars, hashes, offset)?;
                tokens.push(Token {
                    kind: TokenKind::Str(s),
                    offset,
                });
            }
            other => {
                let mut word = String::new();
                word.push(other);
                collect_word(&mut chars, &mut word);
                tokens.push(Token {
                    kind: TokenKind::Word(word),
                    offset,
                });
            }
        }
    }

    Ok(tokens)
}

fn starts_raw_string(chars: &std::iter::Peekable<std::str::CharIndices<'_>>) -> bool {
    for (_, c) in chars.clone() {
        if c == '"' {
            return true;
        }
        if c != '#' {
            return false;
        }
    }
    false
}

fn count_and_consume_hashes(chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>) -> usize {
    let mut hashes = 0_usize;
    while matches!(chars.peek(), Some((_, '#'))) {
        chars.next();
        hashes += 1;
    }
    hashes
}

fn read_raw_string(
    chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
    hashes: usize,
    offset: usize,
) -> Result<String, KdlError> {
    let mut s = String::new();
    while let Some((_, c)) = chars.next() {
        if c == '"' {
            let mut matched = 0_usize;
            let mut look = chars.clone();
            while matched < hashes && matches!(look.peek(), Some((_, '#'))) {
                look.next();
                matched += 1;
            }
            if matched == hashes {
                for _ in 0..hashes {
                    chars.next();
                }
                return Ok(s);
            }
        }
        s.push(c);
    }
    tracing::warn!(offset, "unterminated KDL raw string");
    Err(KdlError::UnterminatedString { offset })
}

fn read_quoted_string(
    chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
    offset: usize,
) -> Result<String, KdlError> {
    let mut s = String::new();
    let mut closed = false;
    while let Some((_, c)) = chars.next() {
        if c == '"' {
            closed = true;
            break;
        }
        if c == '\\' {
            let Some((_, esc)) = chars.next() else {
                tracing::warn!(offset, "unterminated KDL string escape");
                return Err(KdlError::UnterminatedString { offset });
            };
            match esc {
                'n' => s.push('\n'),
                'r' => s.push('\r'),
                't' => s.push('\t'),
                '"' => s.push('"'),
                '\\' => s.push('\\'),
                other => s.push(other),
            }
        } else {
            s.push(c);
        }
    }
    if !closed {
        tracing::warn!(offset, "unterminated KDL string literal");
        return Err(KdlError::UnterminatedString { offset });
    }
    Ok(s)
}

fn collect_word(chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>, buf: &mut String) {
    while let Some(&(_, next)) = chars.peek() {
        if matches!(
            next,
            ' ' | '\t' | '\r' | '\n' | ';' | '{' | '}' | '"' | '/' | '\\'
        ) {
            break;
        }
        buf.push(next);
        chars.next();
        if next == '=' {
            // Stop right after '=' if a quoted/raw string follows (e.g. key="val" or key=r#"val"#)
            if matches!(chars.peek(), Some((_, '"' | 'r' | '#'))) {
                break;
            }
        }
    }
}

struct Cursor<'a> {
    tokens: &'a [Token],
    pos: usize,
}

impl<'a> Cursor<'a> {
    const fn new(tokens: &'a [Token]) -> Self {
        Self { tokens, pos: 0 }
    }

    fn peek(&self) -> Option<&'a Token> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<&'a Token> {
        let tok = self.tokens.get(self.pos)?;
        self.pos += 1;
        Some(tok)
    }
}

fn parse_node_list(cursor: &mut Cursor<'_>, depth: usize) -> Result<Vec<KdlNode>, KdlError> {
    if depth > MAX_KDL_DEPTH {
        tracing::warn!(max_depth = MAX_KDL_DEPTH, "KDL nesting exceeded max depth");
        return Err(KdlError::NestingTooDeep { max: MAX_KDL_DEPTH });
    }

    let mut nodes = Vec::new();
    while let Some(tok) = cursor.peek() {
        match &tok.kind {
            TokenKind::Newline | TokenKind::Semi => {
                cursor.next();
            }
            TokenKind::SlashDash => {
                cursor.next();
                while matches!(cursor.peek().map(|t| &t.kind), Some(TokenKind::Newline)) {
                    cursor.next();
                }
                // Parse and discard the slashdashed node
                if let Some(next_tok) = cursor.peek() {
                    match &next_tok.kind {
                        TokenKind::Word(_) | TokenKind::Str(_) => {
                            let _ = parse_single_node(cursor, depth)?;
                        }
                        TokenKind::LBrace => {
                            let open_offset = next_tok.offset;
                            cursor.next();
                            let _ = parse_node_list(cursor, depth + 1)?;
                            expect_rbrace(cursor, open_offset)?;
                        }
                        _ => {}
                    }
                }
            }
            TokenKind::RBrace => {
                if depth == 0 {
                    return Err(KdlError::UnbalancedBraces { offset: tok.offset });
                }
                break;
            }
            TokenKind::LBrace => {
                let open_offset = tok.offset;
                cursor.next();
                let _ = parse_node_list(cursor, depth + 1)?;
                expect_rbrace(cursor, open_offset)?;
            }
            TokenKind::Word(_) | TokenKind::Str(_) => {
                let node = parse_single_node(cursor, depth)?;
                nodes.push(node);
            }
        }
    }

    Ok(nodes)
}

fn expect_rbrace(cursor: &mut Cursor<'_>, open_offset: usize) -> Result<(), KdlError> {
    match cursor.next() {
        Some(close) if close.kind == TokenKind::RBrace => Ok(()),
        _ => {
            tracing::warn!(offset = open_offset, "unbalanced KDL braces");
            Err(KdlError::UnbalancedBraces {
                offset: open_offset,
            })
        }
    }
}

fn parse_single_node(cursor: &mut Cursor<'_>, depth: usize) -> Result<KdlNode, KdlError> {
    let name = match cursor.next().map(|t| &t.kind) {
        Some(TokenKind::Word(w) | TokenKind::Str(w)) => w.clone(),
        _ => String::new(),
    };

    let mut args = Vec::new();
    let mut props = Vec::new();
    let mut children = Vec::new();

    while let Some(next_tok) = cursor.peek() {
        match &next_tok.kind {
            TokenKind::Newline | TokenKind::Semi => {
                cursor.next();
                break;
            }
            TokenKind::RBrace => {
                break;
            }
            TokenKind::SlashDash => {
                cursor.next();
                // Skip one argument, property, or children block
                if let Some(skipped) = cursor.peek() {
                    match &skipped.kind {
                        TokenKind::LBrace => {
                            let open_offset = skipped.offset;
                            cursor.next();
                            let _ = parse_node_list(cursor, depth + 1)?;
                            expect_rbrace(cursor, open_offset)?;
                        }
                        TokenKind::Str(_) => {
                            cursor.next();
                        }
                        TokenKind::Word(w) => {
                            let has_trailing_eq = w.ends_with('=') && w.len() > 1;
                            cursor.next();
                            if has_trailing_eq
                                && matches!(
                                    cursor.peek().map(|t| &t.kind),
                                    Some(TokenKind::Str(_) | TokenKind::Word(_))
                                )
                            {
                                cursor.next();
                            }
                        }
                        _ => {}
                    }
                }
            }
            TokenKind::LBrace => {
                let open_offset = next_tok.offset;
                cursor.next();
                children = parse_node_list(cursor, depth + 1)?;
                expect_rbrace(cursor, open_offset)?;
                break;
            }
            TokenKind::Str(s) => {
                args.push(s.clone());
                cursor.next();
            }
            TokenKind::Word(w) => {
                let w_owned = w.clone();
                cursor.next();
                if let Some(key) = w_owned.strip_suffix('=').filter(|k| !k.is_empty()) {
                    if let Some(val_tok) = cursor.peek() {
                        match &val_tok.kind {
                            TokenKind::Str(v) | TokenKind::Word(v) => {
                                props.push((key.to_owned(), v.clone()));
                                cursor.next();
                            }
                            _ => {
                                props.push((key.to_owned(), String::new()));
                            }
                        }
                    } else {
                        props.push((key.to_owned(), String::new()));
                    }
                } else if let Some((k, v)) = w_owned.split_once('=') {
                    props.push((k.to_owned(), v.to_owned()));
                } else {
                    args.push(w_owned);
                }
            }
        }
    }

    Ok(KdlNode {
        name,
        args,
        props,
        children,
    })
}
