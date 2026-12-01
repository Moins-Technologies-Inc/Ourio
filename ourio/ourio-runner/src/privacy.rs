//! Privacy and Atuin/incognito filtering rules for the Linux OuroSearch runner provider.

use serde::{Deserialize, Serialize};

use crate::sanitize::{sanitize_command_payload, sanitize_display_text};

/// Privacy policy governing what Ourio state may be exposed to OuroSearch.
///
/// By default, recent command history is **disabled** (`include_recent_commands = false`)
/// and secret-looking command redaction/exclusion is **enabled** (`redact_secret_commands = true`).
///
/// # Examples
///
/// ```
/// use ourio_runner::RunnerPrivacyConfig;
///
/// let privacy = RunnerPrivacyConfig::default();
/// assert!(!privacy.include_recent_commands);
/// assert!(privacy.redact_secret_commands);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunnerPrivacyConfig {
    /// Opt-in gate for indexing recent commands in OuroSearch (default `false`).
    pub include_recent_commands: bool,
    /// Workspace identifiers excluded from all runner results.
    pub excluded_workspaces: Vec<String>,
    /// Pane identifiers treated as incognito (tabs and commands are excluded).
    pub incognito_panes: Vec<String>,
    /// Case-insensitive wildcard patterns (`*`) for commands that must never be indexed.
    pub command_filter_patterns: Vec<String>,
    /// Exclude commands that appear to contain credentials, passwords, or auth headers.
    pub redact_secret_commands: bool,
}

impl Default for RunnerPrivacyConfig {
    fn default() -> Self {
        Self {
            include_recent_commands: false,
            excluded_workspaces: Vec::new(),
            incognito_panes: Vec::new(),
            command_filter_patterns: Vec::new(),
            redact_secret_commands: true,
        }
    }
}

impl RunnerPrivacyConfig {
    /// Returns `true` if `workspace_id` (trimmed) is listed in [`Self::excluded_workspaces`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_runner::RunnerPrivacyConfig;
    ///
    /// let privacy = RunnerPrivacyConfig {
    ///     excluded_workspaces: vec!["ws-private".to_owned()],
    ///     ..RunnerPrivacyConfig::default()
    /// };
    /// assert!(privacy.is_workspace_excluded("ws-private"));
    /// assert!(!privacy.is_workspace_excluded("ws-core"));
    /// ```
    #[must_use]
    pub fn is_workspace_excluded(&self, workspace_id: &str) -> bool {
        let target = workspace_id.trim();
        if target.is_empty() {
            return false;
        }
        self.excluded_workspaces.iter().any(|w| w.trim() == target)
    }

    /// Returns `true` if `pane_id` (trimmed) is listed in [`Self::incognito_panes`].
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_runner::RunnerPrivacyConfig;
    ///
    /// let privacy = RunnerPrivacyConfig {
    ///     incognito_panes: vec!["pane-incog".to_owned()],
    ///     ..RunnerPrivacyConfig::default()
    /// };
    /// assert!(privacy.is_pane_incognito("pane-incog"));
    /// ```
    #[must_use]
    pub fn is_pane_incognito(&self, pane_id: &str) -> bool {
        let target = pane_id.trim();
        if target.is_empty() {
            return false;
        }
        self.incognito_panes.iter().any(|p| p.trim() == target)
    }

    /// Returns `true` if `command` should be permitted in OuroSearch results under this policy.
    ///
    /// Evaluates both the raw command string and its display-sanitized/normalized form to
    /// prevent tab/newline/ANSI/zero-width TOCTOU filter bypasses.
    ///
    /// # Examples
    ///
    /// ```
    /// use ourio_runner::RunnerPrivacyConfig;
    ///
    /// let privacy = RunnerPrivacyConfig {
    ///     include_recent_commands: true,
    ///     command_filter_patterns: vec!["vault *".to_owned()],
    ///     ..RunnerPrivacyConfig::default()
    /// };
    /// assert!(privacy.is_command_permitted("cargo test", None, None, false));
    /// assert!(!privacy.is_command_permitted("vault read secret/x", None, None, false));
    /// ```
    #[must_use]
    pub fn is_command_permitted(
        &self,
        command: &str,
        workspace_id: Option<&str>,
        pane_id: Option<&str>,
        incognito: bool,
    ) -> bool {
        if !self.include_recent_commands || incognito {
            return false;
        }
        if let Some(ws) = workspace_id
            && self.is_workspace_excluded(ws)
        {
            return false;
        }
        if let Some(pane) = pane_id
            && self.is_pane_incognito(pane)
        {
            return false;
        }

        if command.trim().is_empty() {
            return false;
        }

        let normalized = sanitize_display_text(command, command.chars().count());
        if normalized.is_empty() {
            return false;
        }
        if self.matches_command_filter(command) || self.matches_command_filter(&normalized) {
            return false;
        }
        if self.redact_secret_commands
            && (looks_like_secret_command(command) || looks_like_secret_command(&normalized))
        {
            return false;
        }
        if let Some(payload) = sanitize_command_payload(command)
            && payload != normalized
        {
            if self.matches_command_filter(&payload) {
                return false;
            }
            if self.redact_secret_commands && looks_like_secret_command(&payload) {
                return false;
            }
        }
        true
    }

    /// Returns `true` when `command` matches any pattern in [`Self::command_filter_patterns`].
    #[must_use]
    pub fn matches_command_filter(&self, command: &str) -> bool {
        let lower_cmd = command.trim().to_lowercase();
        self.command_filter_patterns.iter().any(|pattern| {
            let trimmed = pattern.trim();
            if trimmed.is_empty() {
                return false;
            }
            let lower_pat = trimmed.to_lowercase();
            if lower_pat.contains('*') {
                wildcard_match(&lower_pat, &lower_cmd)
            } else {
                lower_cmd.contains(&lower_pat)
            }
        })
    }
}

/// Sensitive environment-variable key fragments (uppercase) that indicate secret assignment.
const SENSITIVE_ASSIGNMENT_KEYS: &[&str] = &[
    "SECRET",
    "PASSWD",
    "PASSWORD",
    "API_KEY",
    "APIKEY",
    "PRIVATE_KEY",
    "ACCESS_KEY",
    "CREDENTIAL",
    "AUTH",
    "TOKEN",
];

/// Sensitive CLI flags or header markers (lowercase) that commonly carry inline credentials.
const SENSITIVE_CLI_MARKERS: &[&str] = &[
    "--password",
    "--passwd",
    "--passphrase",
    "--secret",
    "--api-key",
    "--bearer",
    "--token",
    "--access-token",
    "--auth-token",
    "--private-key",
    "--client-secret",
    "authorization: bearer",
    "authorization: basic",
    "authorization: token",
    "x-api-key:",
    "chpasswd",
];

/// Common high-signal credential and API token prefixes.
const SENSITIVE_TOKEN_PREFIXES: &[&str] = &[
    "ghp_",
    "github_pat_",
    "glpat-",
    "sk-",
    "xoxb-",
    "AKIA",
    "AGE-SECRET-KEY-",
];

/// Heuristically detects shell commands that appear to contain inline credentials or secrets.
///
/// # Examples
///
/// ```
/// use ourio_runner::looks_like_secret_command;
///
/// assert!(looks_like_secret_command("export APP_PASSWORD=demo"));
/// assert!(!looks_like_secret_command("cargo test --workspace"));
/// ```
#[must_use]
pub fn looks_like_secret_command(command: &str) -> bool {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return false;
    }

    let lower = trimmed.to_lowercase();
    if SENSITIVE_CLI_MARKERS
        .iter()
        .any(|marker| lower.contains(marker))
    {
        return true;
    }

    if has_embedded_url_credentials(&lower) {
        return true;
    }

    if has_known_token_prefix(trimmed) {
        return true;
    }

    let tokens: Vec<&str> = split_shell_tokens(trimmed).collect();

    if has_sshpass_or_user_pass_flag(&tokens) {
        return true;
    }

    // Detect env assignments like KEY=value, export KEY=value, or KEY=" spaced secret"
    for segment in tokens {
        let cleaned = segment.trim_matches(',');
        if let Some((raw_lhs, raw_rhs)) = cleaned.split_once('=') {
            let lhs = raw_lhs.trim_matches(|c: char| matches!(c, '\'' | '"'));
            let is_explicitly_empty = (!raw_lhs.starts_with(['\'', '"']) && raw_rhs.is_empty())
                || raw_rhs == "\"\""
                || raw_rhs == "''";
            if is_explicitly_empty {
                continue;
            }
            let lhs_upper = lhs.to_ascii_uppercase();
            if SENSITIVE_ASSIGNMENT_KEYS
                .iter()
                .any(|key| lhs_upper.contains(key))
            {
                return true;
            }
        }
    }

    false
}

/// Splits a shell command on whitespace and common shell separators (`;`, `&`, `|`, `(`, `)`).
fn split_shell_tokens(cmd: &str) -> impl Iterator<Item = &str> {
    cmd.split(|c: char| c.is_whitespace() || matches!(c, ';' | '&' | '|' | '(' | ')'))
        .filter(|s| !s.is_empty())
}

/// Detects `sshpass` at a token boundary and `-u`/`--user` inline `user:pass` credentials.
fn has_sshpass_or_user_pass_flag(tokens: &[&str]) -> bool {
    for (idx, &raw_tok) in tokens.iter().enumerate() {
        let tok = raw_tok.trim_matches(|c: char| matches!(c, '\'' | '"'));
        let tok_lower = tok.to_lowercase();

        if tok_lower == "sshpass" || tok_lower.ends_with("/sshpass") {
            return true;
        }

        if tok_lower == "-u" || tok_lower == "--user" {
            if let Some(&next_raw) = tokens.get(idx + 1) {
                let next = next_raw.trim_matches(|c: char| matches!(c, '\'' | '"'));
                if has_nonempty_colon_secret(next) {
                    return true;
                }
            }
            continue;
        }

        if let Some(rest) = tok_lower.strip_prefix("--user=")
            && has_nonempty_colon_secret(rest.trim_matches(|c: char| matches!(c, '\'' | '"')))
        {
            return true;
        }

        if let Some(rest) = tok.strip_prefix("-u")
            && !rest.is_empty()
            && has_nonempty_colon_secret(rest.trim_matches(|c: char| matches!(c, '\'' | '"')))
        {
            return true;
        }
    }

    false
}

/// Returns `true` when `val` has a `:` followed by a non-empty password/secret segment.
fn has_nonempty_colon_secret(val: &str) -> bool {
    matches!(val.split_once(':'), Some((_, pass)) if !pass.is_empty())
}

/// Returns `true` when any delimited value piece starts with a known secret token prefix.
fn has_known_token_prefix(command: &str) -> bool {
    command
        .split(|c: char| {
            c.is_whitespace()
                || matches!(
                    c,
                    ';' | '&' | '|' | '(' | ')' | '\'' | '"' | '=' | ',' | '/' | '@' | ':'
                )
        })
        .any(|piece| {
            SENSITIVE_TOKEN_PREFIXES
                .iter()
                .any(|prefix| piece.len() > prefix.len() && piece.starts_with(prefix))
        })
}

/// Returns `true` when `lower_cmd` contains a URL with `user:pass@host` (using `rsplit_once('@')`)
/// or an HTTP/HTTPS URL with token-only `https://<token>@host` authority syntax.
fn has_embedded_url_credentials(lower_cmd: &str) -> bool {
    let mut rest = lower_cmd;
    while let Some(idx) = rest.find("://") {
        let before = rest.get(..idx).unwrap_or("");
        let scheme = before
            .rsplit(|c: char| {
                c.is_whitespace() || matches!(c, ';' | '&' | '|' | '(' | ')' | '\'' | '"' | '=')
            })
            .next()
            .unwrap_or("");
        let after_scheme = rest.get(idx + 3..).unwrap_or("");
        let authority = after_scheme
            .split(|c: char| {
                c.is_whitespace()
                    || matches!(c, '/' | '?' | '#' | '\'' | '"' | ';' | '&' | '|' | ')')
            })
            .next()
            .unwrap_or("");

        if let Some((userinfo, host)) = authority.rsplit_once('@')
            && !userinfo.is_empty()
            && !host.is_empty()
            && (userinfo.contains(':') || matches!(scheme, "http" | "https"))
        {
            return true;
        }
        rest = after_scheme;
    }
    false
}

/// Linear-time wildcard matcher supporting `*` (matches zero or more characters).
fn wildcard_match(pattern: &str, text: &str) -> bool {
    let pat: Vec<char> = pattern.chars().collect();
    let txt: Vec<char> = text.chars().collect();

    let mut p = 0usize;
    let mut t = 0usize;
    let mut star_idx: Option<usize> = None;
    let mut match_idx = 0usize;

    while t < txt.len() {
        if let (Some(&pc), Some(&tc)) = (pat.get(p), txt.get(t))
            && pc == tc
        {
            p += 1;
            t += 1;
            continue;
        }
        if pat.get(p) == Some(&'*') {
            star_idx = Some(p);
            match_idx = t;
            p += 1;
            continue;
        }
        if let Some(si) = star_idx {
            p = si + 1;
            match_idx += 1;
            t = match_idx;
            continue;
        }
        return false;
    }

    while pat.get(p) == Some(&'*') {
        p += 1;
    }

    p == pat.len()
}
