//! Read-only inspection and clamp-indicator queries for
//! [`super::ViewportPolicyController`].

use std::collections::{BTreeMap, VecDeque};

use crate::controller::ViewportPolicyController;
use crate::types::{
    CellSize, ClaimViewportAction, ClampIndicator, ClientId, ClientSnapshot,
    PolicyAuditEvent,
};

impl ViewportPolicyController {
    /// Computes the effective cell dimensions for `(session_name, tab_id)` over
    /// all active (non-parked) clients currently viewing that specific tab.
    ///
    /// Clients on other tabs or in parked states never contribute to this value.
    /// Returns `None` when no active client is viewing the tab.
    #[must_use]
    pub fn effective_tab_size(
        &self,
        session_name: &str,
        tab_id: u32,
    ) -> Option<CellSize> {
        self.clients
            .values()
            .filter(|c| {
                c.session_name == session_name
                    && c.active_tab_id == tab_id
                    && !c.parking.is_parked()
            })
            .map(|c| c.size)
            .reduce(CellSize::min_dims)
    }

    /// Returns a [`ClampIndicator`] if `client_id` is an active (non-parked)
    /// client whose requested viewport dimensions are strictly larger than the
    /// effective dimensions of its current tab due to smaller same-tab peers.
    #[must_use]
    pub fn clamp_indicator(&self, client_id: &ClientId) -> Option<ClampIndicator> {
        let client = self.clients.get(client_id)?;
        if client.parking.is_parked() {
            return None;
        }
        let effective_size =
            self.effective_tab_size(&client.session_name, client.active_tab_id)?;
        if !client.size.is_clamped_by(effective_size) {
            return None;
        }

        let clamping_client_ids: Vec<ClientId> = self
            .clients
            .values()
            .filter(|peer| {
                &peer.client_id != client_id
                    && peer.session_name == client.session_name
                    && peer.active_tab_id == client.active_tab_id
                    && !peer.parking.is_parked()
                    && (peer.size.cols < client.size.cols
                        || peer.size.rows < client.size.rows)
            })
            .map(|peer| peer.client_id.clone())
            .collect();

        let peers_to_park: Vec<ClientId> = self
            .clients
            .values()
            .filter(|peer| {
                &peer.client_id != client_id
                    && peer.session_name == client.session_name
                    && peer.active_tab_id == client.active_tab_id
                    && !peer.parking.is_parked()
            })
            .map(|peer| peer.client_id.clone())
            .collect();

        Some(ClampIndicator {
            tab_id: client.active_tab_id,
            effective_size,
            requested_size: client.size,
            clamping_client_ids,
            claim_action: ClaimViewportAction {
                client_id: client.client_id.clone(),
                session_name: client.session_name.clone(),
                tab_id: client.active_tab_id,
                peers_to_park,
            },
        })
    }

    /// Returns all active [`ClampIndicator`]s across a Zellij session, keyed in
    /// deterministic `ClientId` order.
    #[must_use]
    pub fn active_clamp_indicators(
        &self,
        session_name: &str,
    ) -> BTreeMap<ClientId, ClampIndicator> {
        let mut out = BTreeMap::new();
        for client in self.clients.values() {
            if client.session_name == session_name
                && let Some(indicator) = self.clamp_indicator(&client.client_id)
            {
                out.insert(client.client_id.clone(), indicator);
            }
        }
        out
    }

    /// Returns the immutable snapshot for a tracked client, if present.
    #[must_use]
    pub fn client(&self, client_id: &ClientId) -> Option<&ClientSnapshot> {
        self.clients.get(client_id)
    }

    /// Returns the number of currently tracked clients.
    #[must_use]
    pub fn client_count(&self) -> usize {
        self.clients.len()
    }

    /// Returns the bounded audit log of policy transitions in chronological order.
    #[must_use]
    pub fn audit_log(&self) -> &VecDeque<PolicyAuditEvent> {
        &self.audit_log
    }
}
