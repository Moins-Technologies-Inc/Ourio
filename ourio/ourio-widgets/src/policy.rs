//! Lock-screen and authenticated session access policy for widget actions.

use serde::{Deserialize, Serialize};

use crate::error::WidgetError;
use crate::model::WidgetAction;

/// Session security posture controlling which widget mutations are permitted.
///
/// # Examples
///
/// ```
/// use ourio_widgets::{WidgetAccessPolicy, WidgetAction, authorize_action};
///
/// assert!(authorize_action(WidgetAccessPolicy::Locked, &WidgetAction::MediaPlayPause).is_ok());
/// assert!(
///     authorize_action(
///         WidgetAccessPolicy::Locked,
///         &WidgetAction::BluetoothSetPower { enabled: false },
///     )
///     .is_err()
/// );
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WidgetAccessPolicy {
    /// Lock screen or greeter: read-only status plus safe media, volume, and brightness only.
    Locked,
    /// Authenticated desktop session: all configured widget actions permitted.
    Unlocked,
}

/// Authorizes `action` under `policy` before any backend call is executed.
///
/// Never logs secrets, device addresses, connection names, or notification bodies.
///
/// # Examples
///
/// ```
/// use ourio_widgets::{WidgetAccessPolicy, WidgetAction, WidgetError, authorize_action};
///
/// let res = authorize_action(
///     WidgetAccessPolicy::Locked,
///     &WidgetAction::NetworkSetWifi { enabled: false },
/// );
/// assert!(matches!(res, Err(WidgetError::UnlockRequired { .. })));
/// ```
pub fn authorize_action(
    policy: WidgetAccessPolicy,
    action: &WidgetAction,
) -> Result<(), WidgetError> {
    let action_name = action.action_name();
    match policy {
        WidgetAccessPolicy::Unlocked => {
            tracing::debug!(
                policy = "unlocked",
                action = action_name,
                "widget action authorized"
            );
            Ok(())
        }
        WidgetAccessPolicy::Locked if action.is_allowed_when_locked() => {
            tracing::debug!(
                policy = "locked",
                action = action_name,
                "safe lock-screen widget action authorized"
            );
            Ok(())
        }
        WidgetAccessPolicy::Locked => {
            tracing::warn!(
                policy = "locked",
                action = action_name,
                "widget action refused while session is locked"
            );
            Err(WidgetError::UnlockRequired {
                widget: action.widget_kind(),
                action: action_name,
            })
        }
    }
}
