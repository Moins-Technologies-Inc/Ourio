//! Privacy redaction helpers for exported diagnostics, explanations, and previews.

use crate::error::{DiagnosticSeverity, SettingsError};

/// Redacts Unix, macOS, and Windows personal home-directory prefixes in exported strings.
///
/// Scans at string start or after `:`, `=`, `"`, `'`, `(`, `[`, whitespace, `file://`,
/// or `file://localhost` for `/home/<user>`, `/var/home/<user>`, `/Users/<user>`
/// (case-insensitive `Users`), `/root` (boundary-checked), and
/// `<Drive>:[/\]Users[/\]<user>`, collapsing repeated slashes, stopping at path-token
/// delimiters (`:`, `;`, `,`, `"`, `'`, `)`, `]`), and rejecting `.` or `..` username
/// segments.
///
/// # Examples
///
/// ```
/// use ourio_settings_adapter::redact_personal_paths;
///
/// let personal = ["", "home", "someone", "bin", "fish"].join("/");
/// assert_eq!(redact_personal_paths(&personal), "~/bin/fish");
/// assert_eq!(redact_personal_paths("/usr/bin/fish"), "/usr/bin/fish");
/// ```
#[must_use]
pub fn redact_personal_paths(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut pos = 0;

    while pos < input.len() {
        let Some(rest) = input.get(pos..) else {
            break;
        };

        // Preserve `file://` (and optional `localhost` authority) verbatim so the path
        // immediately following it is evaluated at a clean boundary without matching
        // after `file:` or mangling Windows drive `file://` URIs.
        if let Some(uri_prefix_len) = match_file_uri_prefix(rest)
            && let Some(uri_prefix) = rest.get(..uri_prefix_len)
        {
            out.push_str(uri_prefix);
            pos += uri_prefix_len;
            continue;
        }

        if let Some(before) = input.get(..pos)
            && is_path_boundary(before, pos)
            && let Some(consumed) =
                match_home_prefix_at(rest, is_file_uri_boundary(before))
        {
            out.push('~');
            pos += consumed;
            continue;
        }

        let Some(ch) = rest.chars().next() else {
            break;
        };
        out.push(ch);
        pos += ch.len_utf8();
    }

    out
}

/// Renders a [`SettingsError`] for logs, notices and command output without
/// any file content.
///
/// A raw TOML parse error echoes the offending source line and value, so it is
/// reduced to a fixed sentence; a validation error is reduced to the keys and
/// codes of its blocking diagnostics. Nothing a user typed into the file is
/// returned.
///
/// # Examples
///
/// ```
/// use ourio_settings_adapter::{parse_patch_toml, sanitize_parse_error};
///
/// let err = parse_patch_toml("[terminal.ourio.ui]\nsidebar_width_px = \"secret\"\n")
///     .expect_err("type error");
/// assert_eq!(sanitize_parse_error(&err), "failed to parse settings TOML");
/// ```
#[must_use]
pub fn sanitize_parse_error(error: &SettingsError) -> String {
    match error {
        SettingsError::Parse(_) => "failed to parse settings TOML".to_owned(),
        SettingsError::Render(_) => "failed to render settings TOML".to_owned(),
        SettingsError::UnknownKey(_) => "unknown setting key".to_owned(),
        SettingsError::Validation(diagnostics) => {
            let mut out = String::from("settings validation failed");
            for (index, diagnostic) in diagnostics
                .iter()
                .filter(|d| d.severity == DiagnosticSeverity::Error)
                .enumerate()
            {
                out.push_str(if index == 0 { ": " } else { "; " });
                out.push_str(&diagnostic.key);
                out.push(' ');
                out.push_str(&diagnostic.code);
            }
            out
        }
        SettingsError::UnsafePath
        | SettingsError::OwnerOrMode
        | SettingsError::TooLarge
        | SettingsError::InvalidUtf8
        | SettingsError::Io(_)
        | SettingsError::FileParse { .. }
        | SettingsError::CredentialStorageForbidden => error.to_string(),
        SettingsError::ElevatedConfirmationRequired { keys, .. } => {
            if keys.is_empty() {
                error.to_string()
            } else {
                format!("{error}: {}", keys.join(", "))
            }
        }
        SettingsError::InvalidValue { key, reason } => {
            if crate::schema::descriptor_for(key).is_some() {
                format!("invalid value for {key}: {reason}")
            } else {
                "invalid setting value".to_owned()
            }
        }
    }
}

fn match_file_uri_prefix(rest: &str) -> Option<usize> {
    let scheme_len = "file://".len();
    if !rest.starts_with("file://") {
        return None;
    }
    let after_scheme = rest.get(scheme_len..)?;
    let localhost_len = "localhost".len();
    if after_scheme
        .get(..localhost_len)
        .is_some_and(|host| host.eq_ignore_ascii_case("localhost"))
        && after_scheme.as_bytes().get(localhost_len).copied() == Some(b'/')
    {
        return Some(scheme_len + localhost_len);
    }
    Some(scheme_len)
}

fn is_file_uri_boundary(before: &str) -> bool {
    if before.ends_with("file://") {
        return true;
    }
    let prefix_len = "file://localhost".len();
    before
        .len()
        .checked_sub(prefix_len)
        .and_then(|start| before.get(start..))
        .is_some_and(|tail| {
            tail.starts_with("file://")
                && tail
                    .get("file://".len()..)
                    .is_some_and(|host| host.eq_ignore_ascii_case("localhost"))
        })
}

fn is_path_boundary(before: &str, pos: usize) -> bool {
    if pos == 0 || is_file_uri_boundary(before) {
        return true;
    }
    before.chars().next_back().is_some_and(|ch| {
        matches!(ch, ':' | '=' | '"' | '\'' | '(' | '[') || ch.is_whitespace()
    })
}

fn is_path_token_delimiter(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, ':' | ';' | ',' | '"' | '\'' | ')' | ']')
}

fn match_home_prefix_at(rest: &str, after_file_uri: bool) -> Option<usize> {
    if after_file_uri
        && let Some(win_rest) = rest.strip_prefix('/')
        && let Some(len) = match_windows_home_prefix(win_rest)
    {
        return Some(1 + len);
    }
    if let Some(len) = match_unix_home_prefix(rest) {
        return Some(len);
    }
    match_windows_home_prefix(rest)
}

fn consume_chars(s: &str, mut offset: usize, pred: impl Fn(u8) -> bool) -> usize {
    let bytes = s.as_bytes();
    while bytes.get(offset).copied().is_some_and(&pred) {
        offset += 1;
    }
    offset
}

fn consume_literal(s: &str, offset: usize, literal: &str) -> Option<usize> {
    let tail = s.get(offset..)?;
    if tail.starts_with(literal) {
        Some(offset + literal.len())
    } else {
        None
    }
}

fn consume_literal_ignore_ascii_case(
    s: &str,
    offset: usize,
    literal: &str,
) -> Option<usize> {
    let slice = s.get(offset..offset + literal.len())?;
    if slice.eq_ignore_ascii_case(literal) {
        Some(offset + literal.len())
    } else {
        None
    }
}

fn consume_user_segment(
    s: &str,
    offset: usize,
    is_sep: impl Fn(char) -> bool,
) -> Option<usize> {
    let tail = s.get(offset..)?;
    let mut end = offset;
    for ch in tail.chars() {
        if is_sep(ch) || is_path_token_delimiter(ch) {
            break;
        }
        end += ch.len_utf8();
    }
    let segment = s.get(offset..end)?;
    if segment.is_empty() || segment == "." || segment == ".." {
        return None;
    }
    Some(end)
}

fn collapse_extra_separators(s: &str, offset: usize, sep: u8) -> usize {
    let bytes = s.as_bytes();
    if bytes.get(offset).copied() != Some(sep) {
        return offset;
    }
    let mut next = offset;
    while bytes.get(next + 1).copied() == Some(sep) {
        next += 1;
    }
    next
}

fn match_unix_home_prefix(rest: &str) -> Option<usize> {
    let after_lead = consume_chars(rest, 0, |b| b == b'/');
    if after_lead == 0 {
        return None;
    }

    // `/var/home/<user>`
    if let Some(after_var) = consume_literal(rest, after_lead, "var") {
        let after_var_sep = consume_chars(rest, after_var, |b| b == b'/');
        if after_var_sep > after_var
            && let Some(after_home) = consume_literal(rest, after_var_sep, "home")
        {
            let after_home_sep = consume_chars(rest, after_home, |b| b == b'/');
            if after_home_sep > after_home
                && let Some(end) =
                    consume_user_segment(rest, after_home_sep, |c| c == '/')
            {
                return Some(collapse_extra_separators(rest, end, b'/'));
            }
        }
    }

    // `/home/<user>` or `/Users/<user>` (case-insensitive `Users` for macOS APFS)
    if let Some(after_dir) = consume_literal(rest, after_lead, "home")
        .or_else(|| consume_literal_ignore_ascii_case(rest, after_lead, "Users"))
    {
        let after_dir_sep = consume_chars(rest, after_dir, |b| b == b'/');
        if after_dir_sep > after_dir
            && let Some(end) = consume_user_segment(rest, after_dir_sep, |c| c == '/')
        {
            return Some(collapse_extra_separators(rest, end, b'/'));
        }
    }

    // `/root` (boundary-checked so `/rootkit` is untouched)
    if let Some(after_root) = consume_literal(rest, after_lead, "root") {
        let next_ch = rest.get(after_root..).and_then(|t| t.chars().next());
        let valid_boundary = next_ch.is_none()
            || next_ch == Some('/')
            || next_ch.is_some_and(is_path_token_delimiter);
        if valid_boundary {
            return Some(collapse_extra_separators(rest, after_root, b'/'));
        }
    }

    None
}

fn match_windows_home_prefix(rest: &str) -> Option<usize> {
    let bytes = rest.as_bytes();
    let drive = *bytes.first()?;
    if !drive.is_ascii_alphabetic() || bytes.get(1).copied() != Some(b':') {
        return None;
    }

    let after_lead = consume_chars(rest, 2, |b| b == b'/' || b == b'\\');
    if after_lead == 2 {
        return None;
    }

    let users_slice = rest.get(after_lead..after_lead + 5)?;
    if !users_slice.eq_ignore_ascii_case("Users") {
        return None;
    }
    let after_users = after_lead + 5;
    let after_users_sep = consume_chars(rest, after_users, |b| b == b'/' || b == b'\\');
    if after_users_sep == after_users {
        return None;
    }

    let end = consume_user_segment(rest, after_users_sep, |c| c == '/' || c == '\\')?;
    let next_byte = bytes.get(end).copied();
    if let Some(sep @ (b'/' | b'\\')) = next_byte {
        return Some(collapse_extra_separators(rest, end, sep));
    }
    Some(end)
}

#[cfg(test)]
mod tests {
    use super::redact_personal_paths;

    #[test]
    fn redacts_unix_and_macos_home_prefixes() {
        let unix = ["/", "home", "/alice/.config/ourio/config.toml"].concat();
        assert_eq!(redact_personal_paths(&unix), "~/.config/ourio/config.toml");

        let mac = ["/", "Users", "/bob/bin/fish"].concat();
        assert_eq!(redact_personal_paths(&mac), "~/bin/fish");

        let bare = ["/", "home", "/alice"].concat();
        assert_eq!(redact_personal_paths(&bare), "~");

        assert_eq!(redact_personal_paths("/usr/bin/fish"), "/usr/bin/fish");
        assert_eq!(redact_personal_paths("cli:--mode"), "cli:--mode");
    }

    #[test]
    fn redacts_root_var_home_windows_repeated_slashes_and_embedded_paths() {
        let root_bare = ["/", "root"].concat();
        assert_eq!(redact_personal_paths(&root_bare), "~");

        let root_cfg = ["/", "root", "/.config/ourio/config.toml"].concat();
        assert_eq!(
            redact_personal_paths(&root_cfg),
            "~/.config/ourio/config.toml"
        );

        let var_home = ["/", "var/", "home", "/alice/.config/ourio/config.toml"].concat();
        assert_eq!(
            redact_personal_paths(&var_home),
            "~/.config/ourio/config.toml"
        );

        let file_uri = ["file:///", "home", "/alice/.config/ourio/config.toml"].concat();
        assert_eq!(
            redact_personal_paths(&file_uri),
            "file://~/.config/ourio/config.toml"
        );

        let cli_arg =
            ["cli:--config=/", "home", "/alice/.config/ourio/config.toml"].concat();
        assert_eq!(
            redact_personal_paths(&cli_arg),
            "cli:--config=~/.config/ourio/config.toml"
        );

        let double_lead = ["//", "home", "/alice/bin/fish"].concat();
        assert_eq!(redact_personal_paths(&double_lead), "~/bin/fish");

        let double_mid = ["/", "home", "//alice/bin/fish"].concat();
        assert_eq!(redact_personal_paths(&double_mid), "~/bin/fish");

        let win_fwd = ["C:/", "Users", "/alice/bin/fish"].concat();
        assert_eq!(redact_personal_paths(&win_fwd), "~/bin/fish");

        let win_back = ["C:\\", "Users", "\\alice\\bin\\fish"].concat();
        assert_eq!(redact_personal_paths(&win_back), "~\\bin\\fish");

        // Must NOT redact dot/dotdot segments, relative paths, or /rootkit.
        let dotdot = ["/", "home", "/.."].concat();
        assert_eq!(redact_personal_paths(&dotdot), dotdot);

        let dot = ["/", "home", "/."].concat();
        assert_eq!(redact_personal_paths(&dot), dot);

        let relative = ["home", "/alice/bin/fish"].concat();
        assert_eq!(redact_personal_paths(&relative), relative);

        assert_eq!(redact_personal_paths("/rootkit/bin"), "/rootkit/bin");
    }

    #[test]
    fn redacts_file_localhost_windows_file_uris_quotes_and_token_delimiters() {
        let localhost = [
            "file://localhost/",
            "home",
            "/alice/.config/ourio/config.toml",
        ]
        .concat();
        assert_eq!(
            redact_personal_paths(&localhost),
            "file://localhost~/.config/ourio/config.toml"
        );

        let win_uri = ["file:///C:/", "Users", "/alice/bin/fish"].concat();
        assert_eq!(redact_personal_paths(&win_uri), "file://~/bin/fish");

        let win_uri_lower = ["file:///C:/", "users", "/alice/bin/fish"].concat();
        assert_eq!(redact_personal_paths(&win_uri_lower), "file://~/bin/fish");

        let localhost_win_uri =
            ["file://localhost/C:/", "Users", "/alice/bin/fish"].concat();
        assert_eq!(
            redact_personal_paths(&localhost_win_uri),
            "file://localhost~/bin/fish"
        );

        let mac_lower = ["/", "users", "/bob/bin/fish"].concat();
        assert_eq!(redact_personal_paths(&mac_lower), "~/bin/fish");

        let quoted_colon =
            ["\"", "/", "home", "/example-user:/etc/ourio/config.toml\""].concat();
        assert_eq!(
            redact_personal_paths(&quoted_colon),
            "\"~:/etc/ourio/config.toml\""
        );

        let single_quoted = ["'", "/", "home", "/example-user'"].concat();
        assert_eq!(redact_personal_paths(&single_quoted), "'~'");

        let parens = ["(", "/", "home", "/example-user)"].concat();
        assert_eq!(redact_personal_paths(&parens), "(~)");

        let brackets = ["[", "/", "root", "]"].concat();
        assert_eq!(redact_personal_paths(&brackets), "[~]");

        let semicolon = ["/", "home", "/example-user;/usr/bin"].concat();
        assert_eq!(redact_personal_paths(&semicolon), "~;/usr/bin");

        let comma = ["/", "root", ",/etc/ourio"].concat();
        assert_eq!(redact_personal_paths(&comma), "~,/etc/ourio");
    }
}
