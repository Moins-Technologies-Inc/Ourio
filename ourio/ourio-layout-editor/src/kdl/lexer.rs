//! KDL tokenizer and generic bounded recursive-descent node parser.

use crate::error::LayoutError;

/// Hard upper bound on KDL input size accepted by the lexer (1 MiB).
pub(crate) const MAX_KDL_INPUT_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TokenKind {
    Ident(String),
    StringLit(String),
    IntLit(i64),
    BoolLit(bool),
    Comment(String),
    LBrace,
    RBrace,
    Equals,
    Newline,
    Semicolon,
}

#[derive(Debug, Clone)]
pub(crate) struct Token {
    pub(crate) kind: TokenKind,
    pub(crate) line: usize,
    pub(crate) column: usize,
}

#[derive(Debug, Clone)]
pub(crate) enum KdlValue {
    String(String),
    Int(i64),
    Bool(bool),
}

#[derive(Debug, Clone)]
pub(crate) struct KdlNode {
    pub(crate) name: String,
    pub(crate) args: Vec<KdlValue>,
    pub(crate) props: Vec<(String, KdlValue)>,
    pub(crate) children: Vec<KdlNode>,
    pub(crate) line: usize,
    pub(crate) column: usize,
}

impl KdlNode {
    pub(crate) fn prop(&self, key: &str) -> Option<&KdlValue> {
        self.props
            .iter()
            .rev()
            .find_map(|(k, v)| (k == key).then_some(v))
    }

    pub(crate) fn prop_str(&self, key: &str) -> Option<&str> {
        match self.prop(key) {
            Some(KdlValue::String(s)) => Some(s.as_str()),
            _ => None,
        }
    }

    pub(crate) fn prop_bool(&self, key: &str) -> Option<bool> {
        match self.prop(key) {
            Some(KdlValue::Bool(b)) => Some(*b),
            _ => None,
        }
    }

    pub(crate) fn first_arg_str(&self) -> Option<&str> {
        match self.args.first() {
            Some(KdlValue::String(s)) => Some(s.as_str()),
            _ => None,
        }
    }
}

pub(crate) struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    max_depth: usize,
    max_nodes: usize,
    node_count: usize,
}

impl Parser {
    pub(crate) fn new(tokens: Vec<Token>, max_depth: usize, max_nodes: usize) -> Self {
        Self {
            tokens,
            pos: 0,
            max_depth,
            max_nodes,
            node_count: 0,
        }
    }

    pub(crate) fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn peek_next(&self) -> Option<&Token> {
        self.tokens.get(self.pos.saturating_add(1))
    }

    pub(crate) fn advance(&mut self) -> Option<Token> {
        let tok = self.tokens.get(self.pos).cloned();
        if tok.is_some() {
            self.pos = self.pos.saturating_add(1);
        }
        tok
    }

    pub(crate) fn parse_node(&mut self, depth: usize) -> Result<KdlNode, LayoutError> {
        if depth > self.max_depth {
            let (line, column) = self.peek().map_or((1, 1), |t| (t.line, t.column));
            return Err(LayoutError::KdlParse {
                line,
                column,
                message: format!("KDL nesting depth exceeds maximum {}", self.max_depth),
            });
        }
        self.node_count = self.node_count.saturating_add(1);
        if self.node_count > self.max_nodes {
            let (line, column) = self.peek().map_or((1, 1), |t| (t.line, t.column));
            return Err(LayoutError::KdlParse {
                line,
                column,
                message: format!("KDL node count exceeds maximum {}", self.max_nodes),
            });
        }

        let name_tok = self.advance().ok_or_else(|| LayoutError::KdlParse {
            line: 1,
            column: 1,
            message: "unexpected end of input while reading node name".to_owned(),
        })?;
        let name = match name_tok.kind {
            TokenKind::Ident(s) | TokenKind::StringLit(s) => s,
            _ => {
                return Err(LayoutError::KdlParse {
                    line: name_tok.line,
                    column: name_tok.column,
                    message: "expected node identifier".to_owned(),
                });
            }
        };

        let mut args = Vec::new();
        let mut props = Vec::new();
        let mut children = Vec::new();

        while let Some(tok) = self.peek() {
            match &tok.kind {
                TokenKind::Newline | TokenKind::Semicolon => {
                    self.advance();
                    break;
                }
                TokenKind::RBrace => {
                    break;
                }
                TokenKind::Comment(_) => {
                    self.advance();
                }
                TokenKind::LBrace => {
                    self.advance();
                    children = self.parse_children(depth.saturating_add(1))?;
                    break;
                }
                TokenKind::Ident(_)
                    if matches!(self.peek_next().map(|t| &t.kind), Some(TokenKind::Equals)) =>
                {
                    let Some(key_tok) = self.advance() else {
                        return Err(LayoutError::KdlParse {
                            line: name_tok.line,
                            column: name_tok.column,
                            message: "unexpected end of input while reading property key"
                                .to_owned(),
                        });
                    };
                    let TokenKind::Ident(key) = key_tok.kind else {
                        return Err(LayoutError::KdlParse {
                            line: key_tok.line,
                            column: key_tok.column,
                            message: "expected property identifier".to_owned(),
                        });
                    };
                    let _ = self.advance(); // consume '='
                    let val = self.parse_value()?;
                    props.push((key, val));
                }
                _ => {
                    let val = self.parse_value()?;
                    args.push(val);
                }
            }
        }

        Ok(KdlNode {
            name,
            args,
            props,
            children,
            line: name_tok.line,
            column: name_tok.column,
        })
    }

    fn parse_children(&mut self, depth: usize) -> Result<Vec<KdlNode>, LayoutError> {
        let mut children = Vec::new();
        while let Some(tok) = self.peek() {
            match &tok.kind {
                TokenKind::Newline | TokenKind::Semicolon | TokenKind::Comment(_) => {
                    self.advance();
                }
                TokenKind::RBrace => {
                    self.advance();
                    return Ok(children);
                }
                TokenKind::Ident(_) | TokenKind::StringLit(_) => {
                    children.push(self.parse_node(depth)?);
                }
                _ => {
                    return Err(LayoutError::KdlParse {
                        line: tok.line,
                        column: tok.column,
                        message: "unexpected token inside block".to_owned(),
                    });
                }
            }
        }
        Err(LayoutError::KdlParse {
            line: 1,
            column: 1,
            message: "unterminated `{` block".to_owned(),
        })
    }

    fn parse_value(&mut self) -> Result<KdlValue, LayoutError> {
        let tok = self.advance().ok_or_else(|| LayoutError::KdlParse {
            line: 1,
            column: 1,
            message: "expected value before end of input".to_owned(),
        })?;
        match tok.kind {
            TokenKind::StringLit(s) | TokenKind::Ident(s) => Ok(KdlValue::String(s)),
            TokenKind::IntLit(n) => Ok(KdlValue::Int(n)),
            TokenKind::BoolLit(b) => Ok(KdlValue::Bool(b)),
            _ => Err(LayoutError::KdlParse {
                line: tok.line,
                column: tok.column,
                message: "expected KDL scalar value".to_owned(),
            }),
        }
    }
}

fn push_token(tokens: &mut Vec<Token>, token: Token, max_tokens: usize) -> Result<(), LayoutError> {
    if tokens.len() >= max_tokens {
        return Err(LayoutError::KdlParse {
            line: token.line,
            column: token.column,
            message: format!("KDL token count exceeds maximum {max_tokens}"),
        });
    }
    tokens.push(token);
    Ok(())
}

pub(crate) fn tokenize(input: &str, max_tokens: usize) -> Result<Vec<Token>, LayoutError> {
    if input.len() > MAX_KDL_INPUT_BYTES {
        return Err(LayoutError::KdlParse {
            line: 1,
            column: 1,
            message: format!(
                "KDL input size {} bytes exceeds maximum {MAX_KDL_INPUT_BYTES} bytes",
                input.len()
            ),
        });
    }

    let mut tokens = Vec::new();
    let mut chars = input.chars().peekable();
    let mut line: usize = 1;
    let mut col: usize = 1;

    while let Some(&ch) = chars.peek() {
        match ch {
            ' ' | '\t' | '\r' => {
                chars.next();
                col = col.saturating_add(1);
            }
            '\n' => {
                chars.next();
                push_token(
                    &mut tokens,
                    Token {
                        kind: TokenKind::Newline,
                        line,
                        column: col,
                    },
                    max_tokens,
                )?;
                line = line.saturating_add(1);
                col = 1;
            }
            ';' => {
                chars.next();
                push_token(
                    &mut tokens,
                    Token {
                        kind: TokenKind::Semicolon,
                        line,
                        column: col,
                    },
                    max_tokens,
                )?;
                col = col.saturating_add(1);
            }
            '{' => {
                chars.next();
                push_token(
                    &mut tokens,
                    Token {
                        kind: TokenKind::LBrace,
                        line,
                        column: col,
                    },
                    max_tokens,
                )?;
                col = col.saturating_add(1);
            }
            '}' => {
                chars.next();
                push_token(
                    &mut tokens,
                    Token {
                        kind: TokenKind::RBrace,
                        line,
                        column: col,
                    },
                    max_tokens,
                )?;
                col = col.saturating_add(1);
            }
            '=' => {
                chars.next();
                push_token(
                    &mut tokens,
                    Token {
                        kind: TokenKind::Equals,
                        line,
                        column: col,
                    },
                    max_tokens,
                )?;
                col = col.saturating_add(1);
            }
            '/' => {
                let start_col = col;
                chars.next();
                col = col.saturating_add(1);
                if chars.peek() == Some(&'/') {
                    chars.next();
                    col = col.saturating_add(1);
                    let mut text = String::from("//");
                    while let Some(&c) = chars.peek() {
                        if c == '\n' {
                            break;
                        }
                        if c != '\r' {
                            text.push(c);
                        }
                        chars.next();
                        col = col.saturating_add(1);
                    }
                    push_token(
                        &mut tokens,
                        Token {
                            kind: TokenKind::Comment(text),
                            line,
                            column: start_col,
                        },
                        max_tokens,
                    )?;
                } else {
                    return Err(LayoutError::KdlParse {
                        line,
                        column: start_col,
                        message: "unexpected `/` (expected `//` comment)".to_owned(),
                    });
                }
            }
            '"' => {
                let start_line = line;
                let start_col = col;
                chars.next();
                col = col.saturating_add(1);
                let mut buf = String::new();
                let mut closed = false;
                while let Some(c) = chars.next() {
                    col = col.saturating_add(1);
                    if c == '"' {
                        closed = true;
                        break;
                    }
                    if c == '\n' {
                        return Err(LayoutError::KdlParse {
                            line: start_line,
                            column: start_col,
                            message: "unterminated string literal".to_owned(),
                        });
                    }
                    if c == '\\' {
                        let Some(esc) = chars.next() else {
                            return Err(LayoutError::KdlParse {
                                line: start_line,
                                column: start_col,
                                message: "unterminated escape sequence in string literal"
                                    .to_owned(),
                            });
                        };
                        col = col.saturating_add(1);
                        match esc {
                            '"' => buf.push('"'),
                            '\\' => buf.push('\\'),
                            'n' => buf.push('\n'),
                            'r' => buf.push('\r'),
                            't' => buf.push('\t'),
                            other => buf.push(other),
                        }
                    } else {
                        buf.push(c);
                    }
                }
                if !closed {
                    return Err(LayoutError::KdlParse {
                        line: start_line,
                        column: start_col,
                        message: "unterminated string literal".to_owned(),
                    });
                }
                push_token(
                    &mut tokens,
                    Token {
                        kind: TokenKind::StringLit(buf),
                        line: start_line,
                        column: start_col,
                    },
                    max_tokens,
                )?;
            }
            _ => {
                let start_col = col;
                let mut word = String::new();
                while let Some(&c) = chars.peek() {
                    if c.is_whitespace() || matches!(c, '{' | '}' | '=' | ';' | '"') {
                        break;
                    }
                    word.push(c);
                    chars.next();
                    col = col.saturating_add(1);
                }
                let kind = if word == "true" {
                    TokenKind::BoolLit(true)
                } else if word == "false" {
                    TokenKind::BoolLit(false)
                } else if let Ok(num) = word.parse::<i64>() {
                    TokenKind::IntLit(num)
                } else {
                    TokenKind::Ident(word)
                };
                push_token(
                    &mut tokens,
                    Token {
                        kind,
                        line,
                        column: start_col,
                    },
                    max_tokens,
                )?;
            }
        }
    }

    Ok(tokens)
}
