//! Deterministic multi-client viewport non-clamping and auto-parking controller.

mod queries;

use std::collections::{BTreeMap, VecDeque};

use ourio_zellij_bridge::{SessionLifecycleState, validate_session_name};
use tracing::{debug, info};

use crate::error::ViewportPolicyError;
use crate::types::{
    CellSize, ClientAttachment, ClientId, ClientSnapshot, MAX_AUDIT_EVENTS_LIMIT,
    MAX_CLIENTS_LIMIT, ParkReason, ParkingState, PolicyAuditEvent, PolicyTransition,
    ViewportAction, ViewportPolicyConfig, WindowVisibility,
};

/// Multi-client viewport non-clamping, auto-parking, and claim-viewport policy
/// engine for stock Zellij `v0.46.1+` (`OUR-M2-3` / `OD-2`).
///
/// Enforces three core invariants:
/// 1. **Cross-tab non-clamping:** Clients viewing different tabs in the same
///    Zellij session never clamp each other's effective dimensions.
/// 2. **Off-screen / minimized / hidden auto-parking:** Non-visible clients are
///    automatically parked (`ViewportAction::ParkClient`) so they never shrink
///    an active tab, and restored (`ViewportAction::RestoreClient`) when visible.
/// 3. **Same-tab visible clamp indicator & `claim_viewport`:** When two or more
///    visible clients share the same tab, larger clients receive a typed
///    [`crate::ClampIndicator`] and may invoke [`Self::claim_viewport`] to park
///    competing peers cleanly.
///
/// # Examples
///
/// ```
/// use ourio_viewport_policy::{
///     CellSize, ClientAttachment, ClientId, ViewportPolicyController, WindowVisibility,
/// };
///
/// let mut ctrl = ViewportPolicyController::new();
/// ctrl.attach(ClientAttachment {
///     client_id: ClientId::new("win-1")?,
///     session_name: "work-1".to_owned(),
///     active_tab_id: 1,
///     size: CellSize::new(160, 48)?,
///     visibility: WindowVisibility::VisibleFocused,
/// })?;
/// assert_eq!(
///     ctrl.effective_tab_size("work-1", 1),
///     Some(CellSize::new(160, 48)?)
/// );
/// # Ok::<(), ourio_viewport_policy::ViewportPolicyError>(())
/// ```
#[derive(Debug)]
pub struct ViewportPolicyController {
    config: ViewportPolicyConfig,
    clients: BTreeMap<ClientId, ClientSnapshot>,
    audit_log: VecDeque<PolicyAuditEvent>,
}

impl Default for ViewportPolicyController {
    fn default() -> Self {
        Self::new()
    }
}

impl ViewportPolicyController {
    /// Creates a new controller with [`ViewportPolicyConfig::default`].
    #[must_use]
    pub fn new() -> Self {
        Self {
            config: ViewportPolicyConfig::default(),
            clients: BTreeMap::new(),
            audit_log: VecDeque::new(),
        }
    }

    /// Creates a new controller with explicit bounded capacity limits.
    ///
    /// # Errors
    ///
    /// Returns [`ViewportPolicyError::InvalidConfig`] if `config.max_clients == 0`,
    /// `config.max_clients > MAX_CLIENTS_LIMIT`, or
    /// `config.max_audit_events > MAX_AUDIT_EVENTS_LIMIT`.
    pub fn with_config(
        config: ViewportPolicyConfig,
    ) -> Result<Self, ViewportPolicyError> {
        if config.max_clients == 0 {
            return Err(ViewportPolicyError::InvalidConfig {
                reason: "max_clients must be at least 1",
            });
        }
        if config.max_clients > MAX_CLIENTS_LIMIT {
            return Err(ViewportPolicyError::InvalidConfig {
                reason: "max_clients exceeds MAX_CLIENTS_LIMIT",
            });
        }
        if config.max_audit_events > MAX_AUDIT_EVENTS_LIMIT {
            return Err(ViewportPolicyError::InvalidConfig {
                reason: "max_audit_events exceeds MAX_AUDIT_EVENTS_LIMIT",
            });
        }
        Ok(Self {
            config,
            clients: BTreeMap::new(),
            audit_log: VecDeque::new(),
        })
    }

    /// Attaches a new Ourio client to the policy controller.
    ///
    /// If the client's initial visibility requires parking (`Minimized`,
    /// `Hidden`, or `OffScreenWorkspace`), it is immediately auto-parked and a
    /// [`ViewportAction::ParkClient`] action is emitted so it never clamps an
    /// active Zellij tab.
    ///
    /// # Errors
    ///
    /// Returns [`ViewportPolicyError::Bridge`] if `session_name` fails
    /// `ourio-zellij-bridge` validation, [`ViewportPolicyError::InvalidCellSize`]
    /// if `size` has zero `cols` or `rows`, [`ViewportPolicyError::DuplicateClient`]
    /// if `client_id` is already attached, or [`ViewportPolicyError::CapacityExceeded`]
    /// if `max_clients` would be exceeded.
    pub fn attach(
        &mut self,
        attachment: ClientAttachment,
    ) -> Result<PolicyTransition, ViewportPolicyError> {
        validate_session_name(&attachment.session_name)?;
        let validated_size = CellSize::new(attachment.size.cols, attachment.size.rows)?;

        if self.clients.contains_key(&attachment.client_id) {
            return Err(ViewportPolicyError::DuplicateClient {
                client_id: attachment.client_id.to_string(),
            });
        }
        if self.clients.len() >= self.config.max_clients {
            return Err(ViewportPolicyError::CapacityExceeded {
                max: self.config.max_clients,
            });
        }

        let mut transition = PolicyTransition::default();
        let parking = if attachment.visibility.requires_parking() {
            transition.actions.push(ViewportAction::ParkClient {
                client_id: attachment.client_id.clone(),
                session_name: attachment.session_name.clone(),
            });
            self.record_event(
                &mut transition,
                PolicyAuditEvent::ClientAttached {
                    client_id: attachment.client_id.clone(),
                    session_name: attachment.session_name.clone(),
                    tab_id: attachment.active_tab_id,
                    size: validated_size,
                    visibility: attachment.visibility,
                },
            );
            self.record_event(
                &mut transition,
                PolicyAuditEvent::ClientParked {
                    client_id: attachment.client_id.clone(),
                    session_name: attachment.session_name.clone(),
                    reason: ParkReason::Visibility(attachment.visibility),
                },
            );
            ParkingState::AutoParked {
                visibility: attachment.visibility,
            }
        } else {
            self.record_event(
                &mut transition,
                PolicyAuditEvent::ClientAttached {
                    client_id: attachment.client_id.clone(),
                    session_name: attachment.session_name.clone(),
                    tab_id: attachment.active_tab_id,
                    size: validated_size,
                    visibility: attachment.visibility,
                },
            );
            ParkingState::Active
        };

        info!(
            client_id = %attachment.client_id,
            session = %attachment.session_name,
            tab_id = attachment.active_tab_id,
            cols = validated_size.cols,
            rows = validated_size.rows,
            parked = parking.is_parked(),
            "attached client to viewport policy"
        );

        let snapshot = ClientSnapshot {
            client_id: attachment.client_id.clone(),
            session_name: attachment.session_name,
            active_tab_id: attachment.active_tab_id,
            size: validated_size,
            visibility: attachment.visibility,
            parking,
        };
        self.clients.insert(attachment.client_id, snapshot);
        Ok(transition)
    }

    /// Removes a disconnected client from the registry, immediately releasing
    /// any viewport clamping it imposed on remaining peers.
    ///
    /// # Errors
    ///
    /// Returns [`ViewportPolicyError::UnknownClient`] if `client_id` is not attached.
    pub fn detach(
        &mut self,
        client_id: &ClientId,
    ) -> Result<PolicyTransition, ViewportPolicyError> {
        let Some(removed) = self.clients.remove(client_id) else {
            return Err(ViewportPolicyError::UnknownClient {
                client_id: client_id.to_string(),
            });
        };

        let mut transition = PolicyTransition::default();
        self.record_event(
            &mut transition,
            PolicyAuditEvent::ClientDetached {
                client_id: removed.client_id.clone(),
                session_name: removed.session_name.clone(),
                tab_id: removed.active_tab_id,
            },
        );

        info!(
            client_id = %removed.client_id,
            session = %removed.session_name,
            tab_id = removed.active_tab_id,
            "detached client from viewport policy"
        );
        self.release_claimed_peers(&removed.client_id, &mut transition);
        Ok(transition)
    }

    /// Updates a client's [`WindowVisibility`], automatically parking it when
    /// transitioning to `Minimized`, `Hidden`, or `OffScreenWorkspace` and
    /// restoring an auto-parked client when it becomes visible again.
    ///
    /// Clients currently in [`ParkingState::ClaimParked`] retain their claim-parked
    /// state across non-visible transitions so unminimizing never overrides an
    /// active peer claim.
    ///
    /// # Errors
    ///
    /// Returns [`ViewportPolicyError::UnknownClient`] if `client_id` is not attached.
    pub fn update_visibility(
        &mut self,
        client_id: &ClientId,
        visibility: WindowVisibility,
    ) -> Result<PolicyTransition, ViewportPolicyError> {
        let mut transition = PolicyTransition::default();
        let (session_name, tab_id, prev_parking) = {
            let Some(client) = self.clients.get_mut(client_id) else {
                return Err(ViewportPolicyError::UnknownClient {
                    client_id: client_id.to_string(),
                });
            };
            let prev_parking = client.parking.clone();
            client.visibility = visibility;
            (
                client.session_name.clone(),
                client.active_tab_id,
                prev_parking,
            )
        };

        if visibility.requires_parking() {
            match prev_parking {
                ParkingState::ClaimParked { .. } => {
                    // Preserve claim-parked ownership; `client.visibility` already
                    // records the non-visible state for later claim release or tab switch.
                }
                ParkingState::AutoParked { .. } => {
                    if let Some(client) = self.clients.get_mut(client_id) {
                        client.parking = ParkingState::AutoParked { visibility };
                    }
                }
                ParkingState::Active => {
                    if let Some(client) = self.clients.get_mut(client_id) {
                        client.parking = ParkingState::AutoParked { visibility };
                    }
                    transition.actions.push(ViewportAction::ParkClient {
                        client_id: client_id.clone(),
                        session_name: session_name.clone(),
                    });
                    self.record_event(
                        &mut transition,
                        PolicyAuditEvent::ClientParked {
                            client_id: client_id.clone(),
                            session_name: session_name.clone(),
                            reason: ParkReason::Visibility(visibility),
                        },
                    );
                    info!(
                        client_id = %client_id,
                        session = %session_name,
                        tab_id,
                        "auto-parked non-visible client"
                    );
                    self.release_claimed_peers(client_id, &mut transition);
                }
            }
        } else if matches!(prev_parking, ParkingState::AutoParked { .. }) {
            if let Some(client) = self.clients.get_mut(client_id) {
                client.parking = ParkingState::Active;
            }
            transition.actions.push(ViewportAction::RestoreClient {
                client_id: client_id.clone(),
                session_name: session_name.clone(),
                tab_id,
            });
            self.record_event(
                &mut transition,
                PolicyAuditEvent::ClientRestored {
                    client_id: client_id.clone(),
                    session_name: session_name.clone(),
                    tab_id,
                },
            );
            info!(
                client_id = %client_id,
                session = %session_name,
                tab_id,
                "restored auto-parked client"
            );
        }

        Ok(transition)
    }

    /// Updates a client's requested viewport dimensions.
    ///
    /// Returns an empty [`PolicyTransition`] when `size` matches the client's
    /// current dimensions.
    ///
    /// # Errors
    ///
    /// Returns [`ViewportPolicyError::InvalidCellSize`] if `size` has zero
    /// `cols` or `rows`, or [`ViewportPolicyError::UnknownClient`] if
    /// `client_id` is not attached.
    pub fn update_size(
        &mut self,
        client_id: &ClientId,
        size: CellSize,
    ) -> Result<PolicyTransition, ViewportPolicyError> {
        let validated = CellSize::new(size.cols, size.rows)?;
        let (session_name, tab_id) = {
            let Some(client) = self.clients.get_mut(client_id) else {
                return Err(ViewportPolicyError::UnknownClient {
                    client_id: client_id.to_string(),
                });
            };
            if client.size == validated {
                return Ok(PolicyTransition::default());
            }
            client.size = validated;
            (client.session_name.clone(), client.active_tab_id)
        };

        let mut transition = PolicyTransition::default();
        self.record_event(
            &mut transition,
            PolicyAuditEvent::ClientResized {
                client_id: client_id.clone(),
                session_name: session_name.clone(),
                tab_id,
                size: validated,
            },
        );
        debug!(
            client_id = %client_id,
            session = %session_name,
            tab_id,
            cols = validated.cols,
            rows = validated.rows,
            "updated client viewport size"
        );
        Ok(transition)
    }

    /// Switches a client to `new_tab_id` within its Zellij session.
    ///
    /// Returns an empty [`PolicyTransition`] when `new_tab_id` matches the
    /// client's current active tab. If the client was `ClaimParked` on the
    /// previous tab, it restores immediately when visible or transitions to
    /// [`ParkingState::AutoParked`] when non-visible. Any peers claim-parked by
    /// this client on the previous tab are released.
    ///
    /// # Errors
    ///
    /// Returns [`ViewportPolicyError::UnknownClient`] if `client_id` is not attached.
    pub fn switch_tab(
        &mut self,
        client_id: &ClientId,
        new_tab_id: u32,
    ) -> Result<PolicyTransition, ViewportPolicyError> {
        let (session_name, from_tab_id, should_restore) = {
            let Some(client) = self.clients.get_mut(client_id) else {
                return Err(ViewportPolicyError::UnknownClient {
                    client_id: client_id.to_string(),
                });
            };
            let from_tab_id = client.active_tab_id;
            if from_tab_id == new_tab_id {
                return Ok(PolicyTransition::default());
            }
            client.active_tab_id = new_tab_id;
            let should_restore =
                if matches!(client.parking, ParkingState::ClaimParked { .. }) {
                    if client.visibility.is_visible() {
                        client.parking = ParkingState::Active;
                        true
                    } else {
                        client.parking = ParkingState::AutoParked {
                            visibility: client.visibility,
                        };
                        false
                    }
                } else {
                    false
                };
            (client.session_name.clone(), from_tab_id, should_restore)
        };

        let mut transition = PolicyTransition::default();
        self.record_event(
            &mut transition,
            PolicyAuditEvent::ClientTabSwitched {
                client_id: client_id.clone(),
                session_name: session_name.clone(),
                from_tab_id,
                to_tab_id: new_tab_id,
            },
        );
        if should_restore {
            transition.actions.push(ViewportAction::RestoreClient {
                client_id: client_id.clone(),
                session_name: session_name.clone(),
                tab_id: new_tab_id,
            });
            self.record_event(
                &mut transition,
                PolicyAuditEvent::ClientRestored {
                    client_id: client_id.clone(),
                    session_name,
                    tab_id: new_tab_id,
                },
            );
        }
        self.release_claimed_peers(client_id, &mut transition);
        Ok(transition)
    }

    /// Claims full viewport dimensions for `client_id` on its active tab (`OD-2`).
    ///
    /// If `client_id` was `ClaimParked`, it is first restored; every other
    /// active client sharing `(session_name, active_tab_id)` is deterministically
    /// transitioned to `ParkingState::ClaimParked` with a corresponding
    /// [`ViewportAction::ParkClient`].
    ///
    /// # Errors
    ///
    /// Returns [`ViewportPolicyError::UnknownClient`] if `client_id` is not
    /// attached, or [`ViewportPolicyError::ClientNotVisible`] if `client_id` is
    /// minimized, hidden, or on an off-screen workspace.
    pub fn claim_viewport(
        &mut self,
        client_id: &ClientId,
    ) -> Result<PolicyTransition, ViewportPolicyError> {
        let (session_name, tab_id, claimer_size, was_claim_parked) = {
            let Some(claimer) = self.clients.get(client_id) else {
                return Err(ViewportPolicyError::UnknownClient {
                    client_id: client_id.to_string(),
                });
            };
            if !claimer.visibility.is_visible() {
                return Err(ViewportPolicyError::ClientNotVisible {
                    client_id: client_id.to_string(),
                });
            }
            (
                claimer.session_name.clone(),
                claimer.active_tab_id,
                claimer.size,
                matches!(claimer.parking, ParkingState::ClaimParked { .. }),
            )
        };

        let peers_to_park: Vec<ClientId> = self
            .clients
            .values()
            .filter(|peer| {
                &peer.client_id != client_id
                    && peer.session_name == session_name
                    && peer.active_tab_id == tab_id
                    && !peer.parking.is_parked()
            })
            .map(|peer| peer.client_id.clone())
            .collect();

        let mut transition = PolicyTransition::default();

        if was_claim_parked {
            if let Some(claimer) = self.clients.get_mut(client_id) {
                claimer.parking = ParkingState::Active;
            }
            transition.actions.push(ViewportAction::RestoreClient {
                client_id: client_id.clone(),
                session_name: session_name.clone(),
                tab_id,
            });
            self.record_event(
                &mut transition,
                PolicyAuditEvent::ClientRestored {
                    client_id: client_id.clone(),
                    session_name: session_name.clone(),
                    tab_id,
                },
            );
        }

        for peer in self.clients.values_mut() {
            if &peer.client_id != client_id
                && peer.session_name == session_name
                && peer.active_tab_id == tab_id
                && matches!(peer.parking, ParkingState::ClaimParked { .. })
            {
                peer.parking = ParkingState::ClaimParked {
                    claimed_by: client_id.clone(),
                };
            }
        }

        for peer_id in &peers_to_park {
            if let Some(peer) = self.clients.get_mut(peer_id) {
                peer.parking = ParkingState::ClaimParked {
                    claimed_by: client_id.clone(),
                };
            }
            transition.actions.push(ViewportAction::ParkClient {
                client_id: peer_id.clone(),
                session_name: session_name.clone(),
            });
            self.record_event(
                &mut transition,
                PolicyAuditEvent::ClientParked {
                    client_id: peer_id.clone(),
                    session_name: session_name.clone(),
                    reason: ParkReason::ClaimedByPeer {
                        claimer_id: client_id.clone(),
                    },
                },
            );
        }

        let effective_size = self
            .effective_tab_size(&session_name, tab_id)
            .unwrap_or(claimer_size);

        self.record_event(
            &mut transition,
            PolicyAuditEvent::ViewportClaimed {
                claimer_id: client_id.clone(),
                session_name: session_name.clone(),
                tab_id,
                parked_peers: peers_to_park.clone(),
                effective_size,
            },
        );

        info!(
            claimer_id = %client_id,
            session = %session_name,
            tab_id,
            parked_peer_count = peers_to_park.len(),
            effective_cols = effective_size.cols,
            effective_rows = effective_size.rows,
            "claimed tab viewport"
        );

        Ok(transition)
    }

    /// Reconciles a `ourio-zellij-bridge` [`SessionLifecycleState`] update.
    ///
    /// When a session transitions to [`SessionLifecycleState::Exited`], all
    /// clients tracked for that session are pruned cleanly and their IDs are
    /// returned in deterministic order.
    ///
    /// # Errors
    ///
    /// Returns [`ViewportPolicyError::Bridge`] if `session_name` is invalid.
    pub fn apply_session_lifecycle(
        &mut self,
        session_name: &str,
        state: SessionLifecycleState,
    ) -> Result<Vec<ClientId>, ViewportPolicyError> {
        validate_session_name(session_name)?;
        if state != SessionLifecycleState::Exited {
            return Ok(Vec::new());
        }

        let to_remove: Vec<ClientId> = self
            .clients
            .values()
            .filter(|c| c.session_name == session_name)
            .map(|c| c.client_id.clone())
            .collect();

        for id in &to_remove {
            if let Some(removed) = self.clients.remove(id) {
                self.push_audit_event(PolicyAuditEvent::ClientDetached {
                    client_id: removed.client_id.clone(),
                    session_name: removed.session_name.clone(),
                    tab_id: removed.active_tab_id,
                });
                info!(
                    client_id = %removed.client_id,
                    session = %removed.session_name,
                    tab_id = removed.active_tab_id,
                    "pruned client on session exit"
                );
            }
        }
        Ok(to_remove)
    }

    fn release_claimed_peers(
        &mut self,
        claimer_id: &ClientId,
        transition: &mut PolicyTransition,
    ) {
        let claimed_peers: Vec<ClientId> = self
            .clients
            .values()
            .filter(|peer| {
                matches!(
                    &peer.parking,
                    ParkingState::ClaimParked { claimed_by } if claimed_by == claimer_id
                )
            })
            .map(|peer| peer.client_id.clone())
            .collect();

        for peer_id in claimed_peers {
            let Some(peer) = self.clients.get_mut(&peer_id) else {
                continue;
            };
            if peer.visibility.is_visible() {
                let session_name = peer.session_name.clone();
                let tab_id = peer.active_tab_id;
                peer.parking = ParkingState::Active;
                transition.actions.push(ViewportAction::RestoreClient {
                    client_id: peer_id.clone(),
                    session_name: session_name.clone(),
                    tab_id,
                });
                self.record_event(
                    transition,
                    PolicyAuditEvent::ClientRestored {
                        client_id: peer_id,
                        session_name,
                        tab_id,
                    },
                );
            } else {
                peer.parking = ParkingState::AutoParked {
                    visibility: peer.visibility,
                };
            }
        }
    }

    fn record_event(
        &mut self,
        transition: &mut PolicyTransition,
        event: PolicyAuditEvent,
    ) {
        transition.audit_events.push(event.clone());
        self.push_audit_event(event);
    }

    fn push_audit_event(&mut self, event: PolicyAuditEvent) {
        if self.config.max_audit_events == 0 {
            return;
        }
        if self.audit_log.len() >= self.config.max_audit_events {
            let _ = self.audit_log.pop_front();
        }
        self.audit_log.push_back(event);
    }
}
