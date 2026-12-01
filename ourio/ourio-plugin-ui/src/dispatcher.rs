//! Non-blocking dispatcher combining `ourio-plugin-bridge` authorization,
//! [`PluginUiRegistry`] mutations, per-plugin timeout/error isolation, and
//! clean bridge teardown.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use ourio_plugin_bridge::{
    BridgeDecision, BridgeEnvelope, BridgeError, HostPermissionTable, MAX_ENVELOPE_BYTES,
    NegotiationOutcome, PermissionSet, PipeFrame, PluginBridgeGate, ScopedSurfaceId,
    is_valid_identifier, negotiate_pipe,
};

use crate::error::{QuarantineReason, SurfaceKind, UiSurfaceError};
use crate::registry::{PluginUiRegistry, SurfaceQuotas};
use crate::sanitize::{sanitize_ui_single_line, strip_ansi_from_envelope};
use crate::surfaces::{
    DesktopNotification, FilePickerRequest, InvocationContext, NativeDialog, NativeMenu,
    UiSurfaceEvent, WorkspaceActionInvocation,
};

/// Maximum Unicode scalar values retained in a sanitized sink failure reason.
const MAX_SINK_ERROR_REASON_LEN: usize = 64;

/// Non-blocking timeout and failure-isolation policy for plugin UI dispatch.
///
/// # Examples
///
/// ```
/// use std::time::Duration;
/// use ourio_plugin_ui::IsolationPolicy;
///
/// let policy = IsolationPolicy::default();
/// assert_eq!(policy.dispatch_timeout, Duration::from_millis(50));
/// assert_eq!(policy.max_consecutive_failures, 3);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IsolationPolicy {
    /// Non-blocking time budget per surface event dispatch.
    pub dispatch_timeout: Duration,
    /// Consecutive timeouts or handler errors before a plugin is quarantined.
    pub max_consecutive_failures: u32,
    /// Whether quarantining a plugin immediately evicts all of its UI surfaces.
    pub quarantine_evicts_surfaces: bool,
}

impl Default for IsolationPolicy {
    fn default() -> Self {
        Self {
            dispatch_timeout: Duration::from_millis(50),
            max_consecutive_failures: 3,
            quarantine_evicts_surfaces: true,
        }
    }
}

/// Per-plugin health and quarantine state tracked by [`PluginUiDispatcher`].
///
/// # Examples
///
/// ```
/// use ourio_plugin_ui::PluginHealth;
///
/// assert_eq!(PluginHealth::default(), PluginHealth::Healthy);
/// ```
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum PluginHealth {
    /// Plugin is operating within timeout and error budgets.
    #[default]
    Healthy,
    /// Plugin experienced transient failures below the quarantine threshold.
    Degraded {
        /// Number of consecutive timeouts or handler errors.
        consecutive_failures: u32,
    },
    /// Plugin is quarantined and blocked from dispatching native UI requests.
    Quarantined {
        /// Primary reason the plugin was quarantined.
        reason: QuarantineReason,
        /// Failure count that triggered quarantine.
        failure_count: u32,
    },
}

/// Error returned by a host [`UiSurfaceSink`] while applying a surface event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SinkError {
    /// Host handler exceeded the non-blocking dispatch budget.
    Timeout {
        /// Observed elapsed duration.
        elapsed: Duration,
    },
    /// Host handler failed to apply the surface event.
    HandlerFailed {
        /// Bounded failure description (must not contain untrusted payload data).
        reason: String,
    },
}

/// Non-blocking host render sink receiving validated [`UiSurfaceEvent`] updates.
pub trait UiSurfaceSink {
    /// Applies a single validated native UI surface event to the host renderer.
    ///
    /// # Errors
    ///
    /// Returns [`SinkError::Timeout`] if the operation exceeded the non-blocking
    /// budget, or [`SinkError::HandlerFailed`] if the host surface could not apply
    /// the event.
    fn on_surface_event(&mut self, event: UiSurfaceEvent) -> Result<(), SinkError>;
}

/// No-op [`UiSurfaceSink`] for headless or registry-only host configurations.
///
/// # Examples
///
/// ```
/// use ourio_plugin_bridge::ScopedSurfaceId;
/// use ourio_plugin_ui::{NullUiSink, StatusWidget, UiSurfaceEvent, UiSurfaceSink};
///
/// let mut sink = NullUiSink;
/// let ev = UiSurfaceEvent::StatusWidgetSet(StatusWidget {
///     id: ScopedSurfaceId::new("plugin.demo", "w1"),
///     text: "Ready".to_owned(),
///     tooltip: None,
/// });
/// assert!(sink.on_surface_event(ev).is_ok());
/// ```
#[derive(Debug, Default, Clone, Copy)]
pub struct NullUiSink;

impl UiSurfaceSink for NullUiSink {
    fn on_surface_event(&mut self, _event: UiSurfaceEvent) -> Result<(), SinkError> {
        Ok(())
    }
}

/// Successful outcome of dispatching an incoming `zellij pipe` frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DispatchResult {
    /// Non-`ourio.ui*` legacy Zellij plugin frame passed through untouched.
    PassThroughLegacy,
    /// Validated `ourio.ui.v1` request applied to the specified native UI surface.
    Applied(SurfaceKind),
}

/// Host-side native UI dispatcher combining `ourio-plugin-bridge` security
/// gating, [`PluginUiRegistry`], per-plugin timeout/error quarantine, and
/// clean bridge teardown.
///
/// # Examples
///
/// ```
/// use ourio_plugin_bridge::{
///     BridgeEnvelope, PROTOCOL_V1, PermissionSet, PermissionType, PipeFrame, UiRequest,
/// };
/// use ourio_plugin_ui::{
///     DispatchResult, InvocationContext, IsolationPolicy, NullUiSink, PluginUiDispatcher,
///     SurfaceKind, SurfaceQuotas,
/// };
///
/// let mut dispatcher = PluginUiDispatcher::new(
///     SurfaceQuotas::default(),
///     IsolationPolicy::default(),
/// );
/// dispatcher.register_plugin(
///     "plugin.demo",
///     PermissionSet::from_iter([PermissionType::ReadApplicationState]),
/// );
/// let envelope = BridgeEnvelope {
///     protocol: PROTOCOL_V1.to_owned(),
///     plugin_id: "plugin.demo".to_owned(),
///     request_id: "req-1".to_owned(),
///     payload: UiRequest::SetStatusWidget {
///         widget_id: "w1".to_owned(),
///         text: "Ready".to_owned(),
///         tooltip: None,
///     },
/// };
/// let frame = PipeFrame {
///     pipe_name: PROTOCOL_V1.to_owned(),
///     payload: serde_json::to_vec(&envelope).unwrap(),
/// };
/// let mut sink = NullUiSink;
/// let res = dispatcher
///     .dispatch_frame("plugin.demo", &frame, InvocationContext::Background, &mut sink)
///     .unwrap();
/// assert_eq!(res, DispatchResult::Applied(SurfaceKind::StatusWidget));
/// ```
#[derive(Debug, Clone)]
pub struct PluginUiDispatcher {
    enabled: bool,
    gate: PluginBridgeGate,
    permissions: HostPermissionTable,
    registry: PluginUiRegistry,
    isolation: IsolationPolicy,
    health: BTreeMap<String, PluginHealth>,
}

impl PluginUiDispatcher {
    /// Creates an enabled dispatcher with the given quotas and isolation policy,
    /// clamping `quotas.max_payload_bytes` to [`MAX_ENVELOPE_BYTES`].
    #[must_use]
    pub fn new(mut quotas: SurfaceQuotas, isolation: IsolationPolicy) -> Self {
        quotas.max_payload_bytes = quotas.max_payload_bytes.min(MAX_ENVELOPE_BYTES);
        Self {
            enabled: true,
            gate: PluginBridgeGate::with_max_envelope_bytes(quotas.max_payload_bytes),
            permissions: HostPermissionTable::new(),
            registry: PluginUiRegistry::new(quotas),
            isolation,
            health: BTreeMap::new(),
        }
    }

    /// Registers or updates the host-authoritative Zellij permissions for `plugin_id`.
    pub fn register_plugin(
        &mut self,
        plugin_id: impl Into<String>,
        permissions: PermissionSet,
    ) {
        let id = plugin_id.into();
        self.permissions.set_permissions(id.clone(), permissions);
        self.health.entry(id).or_insert(PluginHealth::Healthy);
    }

    /// Immediately unregisters `plugin_id`, revoking permissions, clearing health
    /// state, removing ALL UI contributions across all 9 surfaces, and notifying
    /// `sink` with [`UiSurfaceEvent::PluginSurfacesRemoved`].
    pub fn unregister_plugin<S: UiSurfaceSink>(
        &mut self,
        plugin_id: &str,
        sink: &mut S,
    ) -> usize {
        self.permissions.revoke_plugin(plugin_id);
        self.health.remove(plugin_id);
        let removed = self.registry.unregister_plugin(plugin_id);
        emit_teardown_event(
            sink,
            UiSurfaceEvent::PluginSurfacesRemoved {
                plugin_id: plugin_id.to_owned(),
            },
            plugin_id,
        );
        tracing::info!(
            plugin_id = audit_plugin_id(plugin_id),
            removed_items = removed,
            "unregistered plugin and removed all native UI contributions"
        );
        removed
    }

    /// Immediately disables the native UI bridge, removes ALL UI contributions
    /// for ALL plugins across all 9 surfaces, and notifies `sink` with
    /// [`UiSurfaceEvent::AllSurfacesCleared`].
    ///
    /// While disabled, `ourio.ui*` frames fail closed with
    /// [`UiSurfaceError::BridgeDisabled`] while legacy non-`ourio.ui*` frames
    /// continue to return [`DispatchResult::PassThroughLegacy`].
    pub fn disable_bridge<S: UiSurfaceSink>(&mut self, sink: &mut S) -> usize {
        self.enabled = false;
        let removed = self.registry.clear_all();
        emit_teardown_event(sink, UiSurfaceEvent::AllSurfacesCleared, "all");
        tracing::info!(
            removed_items = removed,
            "disabled native plugin UI bridge and cleared all UI contributions"
        );
        removed
    }

    /// Re-enables the native UI bridge.
    pub fn enable_bridge(&mut self) {
        self.enabled = true;
        tracing::info!("enabled native plugin UI bridge");
    }

    /// Returns `true` when the native UI bridge is enabled.
    #[must_use]
    pub const fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Returns the current [`PluginHealth`] state for `plugin_id`.
    #[must_use]
    pub fn plugin_health(&self, plugin_id: &str) -> PluginHealth {
        self.health
            .get(plugin_id)
            .copied()
            .unwrap_or(PluginHealth::Healthy)
    }

    /// Releases an already-tracked plugin back to [`PluginHealth::Healthy`],
    /// returning `true` if `plugin_id` was present in the health table.
    pub fn release_quarantine(&mut self, plugin_id: &str) -> bool {
        if let Some(state) = self.health.get_mut(plugin_id) {
            *state = PluginHealth::Healthy;
            true
        } else {
            false
        }
    }

    /// Returns a read-only reference to the underlying [`PluginUiRegistry`].
    #[must_use]
    pub const fn registry(&self) -> &PluginUiRegistry {
        &self.registry
    }

    /// Consumes the oldest queued desktop notification for `plugin_id`,
    /// refunding its tracked byte quota.
    pub fn pop_notification(&mut self, plugin_id: &str) -> Option<DesktopNotification> {
        self.registry.pop_notification(plugin_id)
    }

    /// Dismisses a specific queued desktop notification for `plugin_id` by
    /// `request_id`, refunding its tracked byte quota.
    pub fn dismiss_notification(
        &mut self,
        plugin_id: &str,
        request_id: &str,
    ) -> Option<DesktopNotification> {
        self.registry.dismiss_notification(plugin_id, request_id)
    }

    /// Consumes the oldest queued workspace action invocation for `plugin_id`,
    /// refunding its tracked byte quota.
    pub fn take_workspace_action(
        &mut self,
        plugin_id: &str,
    ) -> Option<WorkspaceActionInvocation> {
        self.registry.take_workspace_action(plugin_id)
    }

    /// Dismisses a specific queued workspace action invocation for `plugin_id`
    /// by `request_id`, refunding its tracked byte quota.
    pub fn dismiss_workspace_action(
        &mut self,
        plugin_id: &str,
        request_id: &str,
    ) -> Option<WorkspaceActionInvocation> {
        self.registry
            .dismiss_workspace_action(plugin_id, request_id)
    }

    /// Dismisses an active native dialog by scoped ID, refunding its tracked byte quota.
    pub fn dismiss_dialog(&mut self, id: &ScopedSurfaceId) -> Option<NativeDialog> {
        self.registry.dismiss_dialog(id)
    }

    /// Dismisses an active native menu by scoped ID, refunding its tracked byte quota.
    pub fn dismiss_menu(&mut self, id: &ScopedSurfaceId) -> Option<NativeMenu> {
        self.registry.dismiss_menu(id)
    }

    /// Dismisses an active native file picker request by scoped ID, refunding
    /// its tracked byte quota.
    pub fn dismiss_file_picker(
        &mut self,
        id: &ScopedSurfaceId,
    ) -> Option<FilePickerRequest> {
        self.registry.dismiss_file_picker(id)
    }

    /// Evaluates and dispatches an incoming `zellij pipe` frame through the
    /// bridge gate, registry staging, and non-blocking host sink.
    ///
    /// Registry state and quotas are committed ONLY when `sink.on_surface_event`
    /// returns `Ok(())` within `dispatch_timeout`.
    ///
    /// # Errors
    ///
    /// Returns [`UiSurfaceError`] when the bridge is disabled, the plugin is
    /// quarantined, the bridge gate rejects the frame, registry validation or
    /// quotas fail, or the sink times out or errors.
    pub fn dispatch_frame<S: UiSurfaceSink>(
        &mut self,
        sender_plugin_id: &str,
        frame: &PipeFrame,
        context: InvocationContext,
        sink: &mut S,
    ) -> Result<DispatchResult, UiSurfaceError> {
        if matches!(
            negotiate_pipe(&frame.pipe_name),
            NegotiationOutcome::PassThroughLegacy
        ) {
            return Ok(DispatchResult::PassThroughLegacy);
        }

        let audit_id = audit_plugin_id(sender_plugin_id);

        if !self.enabled {
            tracing::warn!(
                plugin_id = audit_id,
                outcome = "rejected_bridge_disabled",
                "rejected ourio.ui frame while bridge is disabled"
            );
            return Err(UiSurfaceError::BridgeDisabled);
        }

        if let PluginHealth::Quarantined { reason, .. } =
            self.plugin_health(sender_plugin_id)
        {
            tracing::warn!(
                plugin_id = audit_id,
                reason = reason.as_str(),
                outcome = "rejected_quarantined",
                "rejected ourio.ui frame from quarantined plugin"
            );
            return Err(UiSurfaceError::PluginQuarantined {
                plugin_id: sender_plugin_id.to_owned(),
                reason,
            });
        }

        // Pre-strip ANSI/C1 escape sequences on bounded JSON envelopes before
        // bridge gate single-char control stripping so full CSI/OSC/DCS/APC/nF
        // payloads are removed cleanly rather than leaving ASCII fragments.
        let cleaned_frame = self.strip_bounded_envelope_ansi(sender_plugin_id, frame)?;
        let frame_for_gate = cleaned_frame.as_ref().unwrap_or(frame);

        let decision = self.gate.evaluate_with_table(
            sender_plugin_id,
            frame_for_gate,
            &self.permissions,
        )?;
        let authorized = match decision {
            BridgeDecision::PassThroughLegacy => {
                return Ok(DispatchResult::PassThroughLegacy);
            }
            BridgeDecision::Dispatch(req) => req,
        };

        let staged = self.registry.stage_authorized(&authorized, context)?;
        let surface_kind = staged.surface_kind();
        let event = staged.event().clone();

        let started = Instant::now();
        let sink_outcome = sink.on_surface_event(event);
        let elapsed = started.elapsed();

        match sink_outcome {
            Ok(()) if elapsed <= self.isolation.dispatch_timeout => {
                let _ = self.registry.commit_staged(staged);
                self.health
                    .insert(sender_plugin_id.to_owned(), PluginHealth::Healthy);
                Ok(DispatchResult::Applied(surface_kind))
            }
            Ok(()) => {
                self.record_failure(
                    sender_plugin_id,
                    QuarantineReason::RepeatedTimeouts,
                    sink,
                );
                Err(UiSurfaceError::DispatchTimedOut {
                    plugin_id: sender_plugin_id.to_owned(),
                    elapsed,
                    limit: self.isolation.dispatch_timeout,
                })
            }
            Err(SinkError::Timeout { elapsed: reported }) => {
                self.record_failure(
                    sender_plugin_id,
                    QuarantineReason::RepeatedTimeouts,
                    sink,
                );
                Err(UiSurfaceError::DispatchTimedOut {
                    plugin_id: sender_plugin_id.to_owned(),
                    elapsed: reported.max(elapsed),
                    limit: self.isolation.dispatch_timeout,
                })
            }
            Err(SinkError::HandlerFailed { reason }) => {
                let sanitized_reason =
                    sanitize_ui_single_line(&reason, MAX_SINK_ERROR_REASON_LEN);
                self.record_failure(
                    sender_plugin_id,
                    QuarantineReason::RepeatedHandlerErrors,
                    sink,
                );
                Err(UiSurfaceError::SinkFailed {
                    plugin_id: sender_plugin_id.to_owned(),
                    reason: sanitized_reason,
                })
            }
        }
    }

    fn strip_bounded_envelope_ansi(
        &self,
        sender_plugin_id: &str,
        frame: &PipeFrame,
    ) -> Result<Option<PipeFrame>, UiSurfaceError> {
        let max_bytes = self.registry.quotas().max_payload_bytes;
        if frame.payload.len() > max_bytes || !is_valid_identifier(sender_plugin_id) {
            return Ok(None);
        }
        let Ok(mut envelope) = serde_json::from_slice::<BridgeEnvelope>(&frame.payload)
        else {
            return Ok(None);
        };
        strip_ansi_from_envelope(&mut envelope);
        let mut value = serde_json::to_value(&envelope).map_err(|_| {
            BridgeError::MalformedEnvelope {
                reason: "failed to encode sanitized envelope".to_owned(),
            }
        })?;
        if let Some(payload_value) = value.get_mut("payload") {
            remove_null_object_fields(payload_value);
        }
        let cleaned_payload =
            serde_json::to_vec(&value).map_err(|_| BridgeError::MalformedEnvelope {
                reason: "failed to serialize sanitized envelope".to_owned(),
            })?;
        if cleaned_payload.len() > max_bytes {
            return Err(BridgeError::PayloadTooLarge {
                size: cleaned_payload.len(),
                limit: max_bytes,
            }
            .into());
        }
        Ok(Some(PipeFrame {
            pipe_name: frame.pipe_name.clone(),
            payload: cleaned_payload,
        }))
    }

    fn record_failure<S: UiSurfaceSink>(
        &mut self,
        plugin_id: &str,
        reason: QuarantineReason,
        sink: &mut S,
    ) {
        let next_failures = match self.plugin_health(plugin_id) {
            PluginHealth::Healthy => 1,
            PluginHealth::Degraded {
                consecutive_failures,
            } => consecutive_failures.saturating_add(1),
            PluginHealth::Quarantined { failure_count, .. } => {
                failure_count.saturating_add(1)
            }
        };
        let threshold = self.isolation.max_consecutive_failures.max(1);
        let audit_id = audit_plugin_id(plugin_id);

        if next_failures >= threshold {
            self.health.insert(
                plugin_id.to_owned(),
                PluginHealth::Quarantined {
                    reason,
                    failure_count: next_failures,
                },
            );
            let evicted = if self.isolation.quarantine_evicts_surfaces {
                let count = self.registry.unregister_plugin(plugin_id);
                emit_teardown_event(
                    sink,
                    UiSurfaceEvent::PluginSurfacesRemoved {
                        plugin_id: plugin_id.to_owned(),
                    },
                    plugin_id,
                );
                count
            } else {
                0
            };
            tracing::warn!(
                plugin_id = audit_id,
                reason = reason.as_str(),
                failure_count = next_failures,
                evicted_items = evicted,
                "quarantined misbehaving plugin"
            );
        } else {
            self.health.insert(
                plugin_id.to_owned(),
                PluginHealth::Degraded {
                    consecutive_failures: next_failures,
                },
            );
            tracing::warn!(
                plugin_id = audit_id,
                reason = reason.as_str(),
                consecutive_failures = next_failures,
                "plugin UI dispatch degraded"
            );
        }
    }
}

fn emit_teardown_event<S: UiSurfaceSink>(
    sink: &mut S,
    event: UiSurfaceEvent,
    plugin_id: &str,
) {
    if sink.on_surface_event(event).is_err() {
        tracing::warn!(
            plugin_id = audit_plugin_id(plugin_id),
            "host UI sink returned error while processing teardown event"
        );
    }
}

fn remove_null_object_fields(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => {
            map.retain(|_, v| !v.is_null());
            for child in map.values_mut() {
                remove_null_object_fields(child);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                remove_null_object_fields(item);
            }
        }
        serde_json::Value::Null
        | serde_json::Value::Bool(_)
        | serde_json::Value::Number(_)
        | serde_json::Value::String(_) => {}
    }
}

fn audit_plugin_id(plugin_id: &str) -> &str {
    if is_valid_identifier(plugin_id) {
        plugin_id
    } else {
        "invalid"
    }
}
