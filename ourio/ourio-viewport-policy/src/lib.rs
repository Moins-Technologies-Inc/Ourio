//! Multi-client viewport non-clamping, auto-parking, and claim-viewport policy
//! engine for Ourio (`OUR-M2-3` / `OD-2`).
//!
//! Aligns with stock Zellij `v0.46.1+` (zero Zellij fork modifications):
//! - **Cross-tab non-clamping (PR #5133 model):** Clients viewing different tabs
//!   in the same Zellij session never clamp each other's dimensions.
//! - **Auto-parking:** Minimized, hidden, or off-screen Ourio windows emit
//!   [`ViewportAction::ParkClient`] so they never shrink an active tab, and
//!   [`ViewportAction::RestoreClient`] when they return to view.
//! - **Same-tab clamp indicator & `claim_viewport` (`OD-2`):** Surfaces a typed
//!   [`ClampIndicator`] for larger visible clients clamped by smaller same-tab
//!   peers and provides deterministic [`ViewportPolicyController::claim_viewport`]
//!   resolution with audit events.
//!
//! # Examples
//!
//! ```
//! use ourio_viewport_policy::{
//!     CellSize, ClientAttachment, ClientId, ViewportAction, ViewportPolicyController,
//!     WindowVisibility,
//! };
//!
//! let mut ctrl = ViewportPolicyController::new();
//! ctrl.attach(ClientAttachment {
//!     client_id: ClientId::new("desktop")?,
//!     session_name: "work-1".to_owned(),
//!     active_tab_id: 1,
//!     size: CellSize::new(160, 48)?,
//!     visibility: WindowVisibility::VisibleFocused,
//! })?;
//! ctrl.attach(ClientAttachment {
//!     client_id: ClientId::new("sidecar")?,
//!     session_name: "work-1".to_owned(),
//!     active_tab_id: 1,
//!     size: CellSize::new(80, 24)?,
//!     visibility: WindowVisibility::VisibleUnfocused,
//! })?;
//!
//! let parked = ctrl.update_visibility(
//!     &ClientId::new("sidecar")?,
//!     WindowVisibility::Minimized,
//! )?;
//! assert_eq!(
//!     parked.actions,
//!     vec![ViewportAction::ParkClient {
//!         client_id: ClientId::new("sidecar")?,
//!         session_name: "work-1".to_owned(),
//!     }]
//! );
//! assert_eq!(
//!     ctrl.effective_tab_size("work-1", 1),
//!     Some(CellSize::new(160, 48)?)
//! );
//! # Ok::<(), ourio_viewport_policy::ViewportPolicyError>(())
//! ```

pub mod controller;
pub mod error;
pub mod types;

pub use controller::ViewportPolicyController;
pub use error::ViewportPolicyError;
pub use types::{
    CellSize, ClaimViewportAction, ClampIndicator, ClientAttachment, ClientId,
    ClientSnapshot, DEFAULT_MAX_AUDIT_EVENTS, DEFAULT_MAX_CLIENTS,
    MAX_AUDIT_EVENTS_LIMIT, MAX_CLIENT_ID_LEN, MAX_CLIENTS_LIMIT, ParkReason,
    ParkingState, PolicyAuditEvent, PolicyTransition, ViewportAction,
    ViewportPolicyConfig, WindowVisibility,
};
