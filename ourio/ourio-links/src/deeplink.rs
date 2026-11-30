//! Safe allowlisted URI parsing and validation for `ourio://` and opt-in `rio://` deep links.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Default maximum accepted URI length in bytes.
pub const MAX_URI_BYTES: usize = 512;

/// Maximum length of a workspace, session, or tab slug.
pub const MAX_SLUG_LEN: usize = 64;

/// Policy governing accepted deep-link schemes and limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeepLinkPolicy {
    /// Whether `ourio://` URIs are accepted (default: `true`).
    pub enable_ourio_scheme: bool,
    /// Whether legacy `rio://` compatibility URIs are accepted (default: `false`, per OD-8).
    pub enable_rio_compat_scheme: bool,
    /// Maximum allowed URI length in bytes (default: [`MAX_URI_BYTES`]).
    pub max_uri_bytes: usize,
}

impl Default for DeepLinkPolicy {
    fn default() -> Self {
        Self {
            enable_ourio_scheme: true,
            enable_rio_compat_scheme: false,
            max_uri_bytes: MAX_URI_BYTES,
        }
    }
}

/// URI scheme accepted by the deep-link parser.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DeepLinkScheme {
    /// Primary `ourio://` scheme.
    Ourio,
    /// Opt-in `rio://` compatibility scheme.
    RioCompat,
}

impl DeepLinkScheme {
    /// Returns the lowercase scheme identifier.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_links::DeepLinkScheme;
    ///
    /// assert_eq!(DeepLinkScheme::Ourio.as_str(), "ourio");
    /// assert_eq!(DeepLinkScheme::RioCompat.as_str(), "rio");
    /// ```
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Ourio => "ourio",
            Self::RioCompat => "rio",
        }
    }
}

/// Validated deep-link route target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeepLinkRoute {
    /// Focus or open a named workspace, optionally selecting a tab and focus behavior.
    Workspace {
        /// Validated workspace slug.
        name: String,
        /// Optional validated tab slug (`?tab=<name>`).
        tab: Option<String>,
        /// Optional focus flag (`?focus=true|false`).
        focus: Option<bool>,
    },
    /// Focus an existing named session.
    Session {
        /// Validated session slug.
        name: String,
        /// Optional focus flag (`?focus=true|false`).
        focus: Option<bool>,
    },
}

/// Parsed and sanitized deep link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeepLink {
    /// The matched URI scheme.
    pub scheme: DeepLinkScheme,
    /// The validated target route.
    pub route: DeepLinkRoute,
}

/// Typed errors returned when a deep-link URI fails policy or security validation.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DeepLinkError {
    /// The URI string was empty.
    #[error("deep-link URI is empty")]
    EmptyUri,
    /// The URI exceeded the configured byte length limit.
    #[error("deep-link URI length {len} exceeds maximum {max} bytes")]
    UriTooLong {
        /// Actual URI length in bytes.
        len: usize,
        /// Maximum allowed length in bytes.
        max: usize,
    },
    /// The URI contained a forbidden control or bidirectional formatting character.
    #[error("deep-link URI contains forbidden character U+{codepoint:04X}")]
    InvalidCharacter {
        /// Unicode scalar value of the rejected character.
        codepoint: u32,
    },
    /// The URI did not contain a `scheme://` separator.
    #[error("deep-link URI is missing a scheme")]
    MissingScheme,
    /// The URI scheme is not in the allowlist.
    #[error("unsupported deep-link scheme `{scheme}`")]
    UnsupportedScheme {
        /// The unrecognized scheme name.
        scheme: String,
    },
    /// The `ourio://` scheme was disabled by policy.
    #[error("deep-link scheme `{}` is disabled by policy", scheme.as_str())]
    SchemeDisabled {
        /// The disabled scheme.
        scheme: DeepLinkScheme,
    },
    /// The `rio://` compatibility scheme was used while disabled by default policy.
    #[error("`rio://` compatibility scheme is disabled by policy")]
    CompatSchemeDisabled,
    /// URI fragments (`#...`) are rejected.
    #[error("deep-link URI fragments are not allowed")]
    FragmentNotAllowed,
    /// Authority userinfo (`user@...`) is rejected.
    #[error("deep-link URI userinfo is not allowed")]
    UserinfoNotAllowed,
    /// Authority port numbers (`:port`) are rejected.
    #[error("deep-link URI port numbers are not allowed")]
    PortNotAllowed,
    /// The route authority is not an allowlisted route for the matched scheme.
    #[error("unknown deep-link route `{route}`")]
    UnknownRoute {
        /// The rejected route name.
        route: String,
    },
    /// Path traversal or forbidden path separators were detected.
    #[error("deep-link URI contains forbidden path traversal or separator")]
    PathTraversal,
    /// A `%XX` percent-encoding sequence was malformed.
    #[error("deep-link URI contains invalid percent-encoding")]
    InvalidPercentEncoding,
    /// No target workspace or session name was provided in the path.
    #[error("deep-link URI is missing a target name")]
    MissingTargetName,
    /// A workspace, session, or tab slug did not match the strict slug rules.
    #[error("invalid slug for field `{field}`")]
    InvalidSlug {
        /// The field name whose slug failed validation.
        field: &'static str,
    },
    /// A query parameter attempted to pass a forbidden command-execution key.
    #[error("forbidden query parameter `{key}` is never allowed in deep links")]
    ForbiddenQueryKey {
        /// The rejected query parameter name.
        key: String,
    },
    /// A query parameter key is not in the route's allowlist.
    #[error("unknown query parameter `{key}`")]
    UnknownQueryKey {
        /// The unrecognized query parameter name.
        key: String,
    },
    /// A query parameter key appeared more than once.
    #[error("duplicate query parameter `{key}`")]
    DuplicateQueryKey {
        /// The duplicated query parameter name.
        key: String,
    },
    /// The query string had an empty pair or lacked a `key=value` separator.
    #[error("malformed query string")]
    MalformedQuery,
    /// A query parameter value failed validation.
    #[error("invalid value for query parameter `{key}`")]
    InvalidQueryValue {
        /// The query parameter name.
        key: &'static str,
    },
}

/// Parses and validates a deep-link URI according to `policy`.
///
/// # Examples
///
/// ```
/// use ourio_links::{DeepLinkError, DeepLinkPolicy, DeepLinkRoute, parse_deep_link};
///
/// let policy = DeepLinkPolicy::default();
/// let link = parse_deep_link("ourio://workspace/main?focus=true", &policy)?;
/// assert_eq!(
///     link.route,
///     DeepLinkRoute::Workspace {
///         name: "main".to_owned(),
///         tab: None,
///         focus: Some(true),
///     }
/// );
/// assert_eq!(
///     parse_deep_link("rio://workspace/main", &policy),
///     Err(DeepLinkError::CompatSchemeDisabled)
/// );
/// # Ok::<(), DeepLinkError>(())
/// ```
///
/// # Errors
///
/// Returns a [`DeepLinkError`] if the URI violates policy, length limits,
/// character safety, route allowlisting, slug rules, or query allowlisting.
pub fn parse_deep_link(raw: &str, policy: &DeepLinkPolicy) -> Result<DeepLink, DeepLinkError> {
    if raw.is_empty() {
        tracing::debug!("rejected empty deep-link URI");
        return Err(DeepLinkError::EmptyUri);
    }
    if raw.len() > policy.max_uri_bytes {
        tracing::warn!(
            len = raw.len(),
            max = policy.max_uri_bytes,
            "rejected oversized deep-link URI"
        );
        return Err(DeepLinkError::UriTooLong {
            len: raw.len(),
            max: policy.max_uri_bytes,
        });
    }

    reject_forbidden_chars(raw)?;

    if raw.contains('#') {
        return Err(DeepLinkError::FragmentNotAllowed);
    }

    let (scheme_raw, after_colon) = raw.split_once(':').ok_or(DeepLinkError::MissingScheme)?;
    if scheme_raw.is_empty() {
        return Err(DeepLinkError::MissingScheme);
    }
    let scheme_lower = scheme_raw.to_ascii_lowercase();

    let Some(rest) = after_colon.strip_prefix("//") else {
        return match scheme_lower.as_str() {
            "ourio" | "rio" => Err(DeepLinkError::MissingScheme),
            _ => Err(DeepLinkError::UnsupportedScheme {
                scheme: scheme_lower,
            }),
        };
    };

    let scheme = match scheme_lower.as_str() {
        "ourio" => {
            if !policy.enable_ourio_scheme {
                return Err(DeepLinkError::SchemeDisabled {
                    scheme: DeepLinkScheme::Ourio,
                });
            }
            DeepLinkScheme::Ourio
        }
        "rio" => {
            if !policy.enable_rio_compat_scheme {
                tracing::debug!("rejected rio:// deep-link because compat scheme is disabled");
                return Err(DeepLinkError::CompatSchemeDisabled);
            }
            DeepLinkScheme::RioCompat
        }
        _ => {
            return Err(DeepLinkError::UnsupportedScheme {
                scheme: scheme_lower,
            });
        }
    };

    let (authority_and_path, query_opt) = match rest.split_once('?') {
        Some((head, query)) => (head, Some(query)),
        None => (rest, None),
    };

    let (authority, path_opt) = match authority_and_path.split_once('/') {
        Some((auth, path)) => (auth, Some(path)),
        None => (authority_and_path, None),
    };

    if authority.contains('@') {
        return Err(DeepLinkError::UserinfoNotAllowed);
    }
    if authority.contains(':') {
        return Err(DeepLinkError::PortNotAllowed);
    }

    let route_name = authority.to_ascii_lowercase();
    let is_workspace = match (scheme, route_name.as_str()) {
        (DeepLinkScheme::Ourio | DeepLinkScheme::RioCompat, "workspace") => true,
        (DeepLinkScheme::Ourio, "session") => false,
        _ => {
            return Err(DeepLinkError::UnknownRoute { route: route_name });
        }
    };

    let raw_target = path_opt.ok_or(DeepLinkError::MissingTargetName)?;
    if raw_target.is_empty() {
        return Err(DeepLinkError::MissingTargetName);
    }
    let target_name = decode_and_validate_slug(raw_target, "name")?;

    let (tab, focus) = parse_query(query_opt, is_workspace)?;

    let route = if is_workspace {
        DeepLinkRoute::Workspace {
            name: target_name,
            tab,
            focus,
        }
    } else {
        DeepLinkRoute::Session {
            name: target_name,
            focus,
        }
    };

    tracing::debug!(scheme = scheme.as_str(), "parsed valid deep-link URI");
    Ok(DeepLink { scheme, route })
}

fn reject_forbidden_chars(input: &str) -> Result<(), DeepLinkError> {
    for ch in input.chars() {
        if is_forbidden_char(ch) {
            return Err(DeepLinkError::InvalidCharacter {
                codepoint: u32::from(ch),
            });
        }
    }
    Ok(())
}

const fn is_forbidden_char(ch: char) -> bool {
    let cp = ch as u32;
    matches!(
        cp,
        0x0000..=0x001F
            | 0x007F..=0x009F
            | 0x061C
            | 0x200E
            | 0x200F
            | 0x202A..=0x202E
            | 0x2066..=0x2069
    )
}

fn decode_and_validate_slug(raw: &str, field: &'static str) -> Result<String, DeepLinkError> {
    if raw.contains('/') || raw.contains('\\') {
        return Err(DeepLinkError::PathTraversal);
    }

    let decoded = decode_percent_checked(raw)?;
    if decoded == "." || decoded == ".." || decoded.contains("..") {
        return Err(DeepLinkError::PathTraversal);
    }

    validate_slug(&decoded, field)?;
    Ok(decoded)
}

fn decode_percent_checked(raw: &str) -> Result<String, DeepLinkError> {
    let mut out = Vec::with_capacity(raw.len());
    let mut bytes = raw.bytes();

    while let Some(b) = bytes.next() {
        if b == b'%' {
            let hi = bytes
                .next()
                .and_then(hex_nibble)
                .ok_or(DeepLinkError::InvalidPercentEncoding)?;
            let lo = bytes
                .next()
                .and_then(hex_nibble)
                .ok_or(DeepLinkError::InvalidPercentEncoding)?;
            let decoded_byte = (hi << 4) | lo;
            if decoded_byte == b'/' || decoded_byte == b'\\' {
                return Err(DeepLinkError::PathTraversal);
            }
            if decoded_byte <= 0x1F || decoded_byte == 0x7F {
                return Err(DeepLinkError::InvalidCharacter {
                    codepoint: u32::from(decoded_byte),
                });
            }
            out.push(decoded_byte);
        } else {
            out.push(b);
        }
    }

    let text = String::from_utf8(out).map_err(|_| DeepLinkError::InvalidPercentEncoding)?;
    reject_forbidden_chars(&text)?;
    Ok(text)
}

const fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn validate_slug(value: &str, field: &'static str) -> Result<(), DeepLinkError> {
    let len = value.len();
    if len == 0 || len > MAX_SLUG_LEN {
        return Err(DeepLinkError::InvalidSlug { field });
    }

    let mut bytes = value.bytes();
    let Some(first) = bytes.next() else {
        return Err(DeepLinkError::InvalidSlug { field });
    };
    if !first.is_ascii_alphanumeric() {
        return Err(DeepLinkError::InvalidSlug { field });
    }

    if bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')) {
        Ok(())
    } else {
        Err(DeepLinkError::InvalidSlug { field })
    }
}

fn parse_query(
    query_opt: Option<&str>,
    allow_tab: bool,
) -> Result<(Option<String>, Option<bool>), DeepLinkError> {
    let Some(query) = query_opt else {
        return Ok((None, None));
    };
    if query.is_empty() {
        return Err(DeepLinkError::MalformedQuery);
    }

    let mut tab: Option<String> = None;
    let mut focus: Option<bool> = None;

    for pair in query.split('&') {
        if pair.is_empty() {
            return Err(DeepLinkError::MalformedQuery);
        }
        let (key_raw, val_raw) = pair.split_once('=').ok_or(DeepLinkError::MalformedQuery)?;
        if key_raw.is_empty() {
            return Err(DeepLinkError::MalformedQuery);
        }

        let key = key_raw.to_ascii_lowercase();
        if matches!(
            key.as_str(),
            "cmd" | "exec" | "command" | "shell" | "args" | "cwd"
        ) {
            tracing::warn!(key = %key, "blocked forbidden command-execution query key");
            return Err(DeepLinkError::ForbiddenQueryKey { key });
        }

        match key.as_str() {
            "tab" if allow_tab => {
                if tab.is_some() {
                    return Err(DeepLinkError::DuplicateQueryKey { key });
                }
                let decoded_tab = decode_and_validate_slug(val_raw, "tab")?;
                tab = Some(decoded_tab);
            }
            "focus" => {
                if focus.is_some() {
                    return Err(DeepLinkError::DuplicateQueryKey { key });
                }
                let parsed = match val_raw {
                    "true" => true,
                    "false" => false,
                    _ => return Err(DeepLinkError::InvalidQueryValue { key: "focus" }),
                };
                focus = Some(parsed);
            }
            _ => {
                return Err(DeepLinkError::UnknownQueryKey { key });
            }
        }
    }

    Ok((tab, focus))
}
