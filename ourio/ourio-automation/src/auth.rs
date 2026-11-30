//! Session capability tokens and constant-time authorization for `ourio-automation`.

use std::fmt::{self, Write as _};

use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

use crate::error::AutomationError;

const TOKEN_ENTROPY_BYTES: usize = 32;

/// Capability scope granted to an authenticated automation client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapabilityScope {
    /// Read-only observation of windows, workspaces, sessions, tabs, and panes.
    Observe,
    /// Mutating control actions (focus, send input, run command) plus observation.
    Control,
}

impl CapabilityScope {
    /// Returns the static audit label for this capability scope.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Observe => "observe",
            Self::Control => "control",
        }
    }

    /// Returns `true` if a caller with `self` is permitted to invoke an RPC requiring `required`.
    ///
    /// ```
    /// use ourio_automation::CapabilityScope;
    ///
    /// assert!(CapabilityScope::Observe.allows(CapabilityScope::Observe));
    /// assert!(!CapabilityScope::Observe.allows(CapabilityScope::Control));
    /// assert!(CapabilityScope::Control.allows(CapabilityScope::Control));
    /// ```
    #[must_use]
    pub const fn allows(self, required: Self) -> bool {
        match (self, required) {
            (Self::Control, Self::Observe | Self::Control) | (Self::Observe, Self::Observe) => true,
            (Self::Observe, Self::Control) => false,
        }
    }
}

/// High-entropy per-session capability token stored in zeroized memory.
///
/// Its [`fmt::Debug`] implementation always redacts the secret value.
#[derive(Clone)]
pub struct CapabilityToken(Zeroizing<String>);

impl CapabilityToken {
    /// Generates a new 256-bit random hex-encoded capability token.
    pub fn generate() -> Result<Self, AutomationError> {
        let mut raw = Zeroizing::new([0u8; TOKEN_ENTROPY_BYTES]);
        getrandom::fill(raw.as_mut()).map_err(|err| AutomationError::Entropy(err.to_string()))?;

        let mut encoded = Zeroizing::new(String::with_capacity(TOKEN_ENTROPY_BYTES * 2));
        for byte in raw.iter() {
            let _ = write!(&mut *encoded, "{byte:02x}");
        }
        Ok(Self(encoded))
    }

    /// Returns the raw token string for delivery to an authorized local client.
    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// Compares `candidate` against this token in constant time.
    #[must_use]
    pub fn constant_time_eq(&self, candidate: &str) -> bool {
        self.0.as_bytes().ct_eq(candidate.as_bytes()).into()
    }
}

impl fmt::Debug for CapabilityToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CapabilityToken([REDACTED])")
    }
}

/// Pair of per-session capability tokens for a bound automation server.
#[derive(Clone)]
pub struct SessionTokens {
    observe: CapabilityToken,
    control: Option<CapabilityToken>,
}

impl SessionTokens {
    /// Generates session tokens. A `control` token is only created when `allow_control` is `true`.
    ///
    /// ```
    /// use ourio_automation::SessionTokens;
    ///
    /// let read_only = SessionTokens::generate(false).unwrap();
    /// assert!(read_only.control().is_none());
    ///
    /// let full = SessionTokens::generate(true).unwrap();
    /// assert!(full.control().is_some());
    /// ```
    pub fn generate(allow_control: bool) -> Result<Self, AutomationError> {
        let observe = CapabilityToken::generate()?;
        let control = if allow_control {
            Some(CapabilityToken::generate()?)
        } else {
            None
        };
        Ok(Self { observe, control })
    }

    /// Returns the read-only `observe` token.
    #[must_use]
    pub fn observe(&self) -> &CapabilityToken {
        &self.observe
    }

    /// Returns the `control` token if `allow_control` was enabled.
    #[must_use]
    pub fn control(&self) -> Option<&CapabilityToken> {
        self.control.as_ref()
    }

    /// Authenticates a presented token in constant time and returns its granted scope.
    #[must_use]
    pub fn authenticate(&self, presented: Option<&str>) -> Option<CapabilityScope> {
        let candidate = presented?;
        let is_control = self
            .control
            .as_ref()
            .is_some_and(|tok| tok.constant_time_eq(candidate));
        let is_observe = self.observe.constant_time_eq(candidate);
        if is_control {
            Some(CapabilityScope::Control)
        } else if is_observe {
            Some(CapabilityScope::Observe)
        } else {
            None
        }
    }
}

impl fmt::Debug for SessionTokens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionTokens")
            .field("observe", &"[REDACTED]")
            .field(
                "control",
                if self.control.is_some() {
                    &"[REDACTED]"
                } else {
                    &"disabled"
                },
            )
            .finish()
    }
}
