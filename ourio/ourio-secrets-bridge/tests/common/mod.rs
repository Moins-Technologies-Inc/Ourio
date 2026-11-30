//! Shared test fixtures for `ourio-secrets-bridge` integration tests.

#![expect(
    dead_code,
    reason = "shared integration test helpers used selectively across test binaries"
)]

use std::collections::BTreeSet;
use std::io::{ErrorKind, Read};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ourio_secrets_bridge::{
    ApprovalRequest, ApprovalToken, Capabilities, Capability, Clock, ConsentDecision, ConsentGate,
    OuroWardenConfig, PROTOCOL_INTERFACE, PROTOCOL_VERSION, PaneId, PtySink, RequestNonce,
    SecretPromptRequest, SecretsBridgeError, SecretsTransport, SshAgentState, SshAgentStatus,
};
use serde_json::{Value, json};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};
use zeroize::Zeroizing;

/// Private (`0o700`) unique per-test temporary directory cleaned up on drop.
pub struct TempSocketDir {
    path: PathBuf,
}

/// Maximum byte length of a base directory used by [`TempSocketDir`] so that
/// `<base>/<prefix>-<32_hex>/ancestor/parent/bridge.sock` stays strictly below
/// Linux's 108-byte `SUN_LEN` limit (`28 + 78 = 106 < 108`).
const MAX_SOCKET_BASE_BYTES: usize = 28;

fn is_usable_socket_base(dir: &Path) -> bool {
    if !dir.is_absolute() || dir.as_os_str().as_encoded_bytes().len() > MAX_SOCKET_BASE_BYTES {
        return false;
    }
    let euid_raw = rustix::process::geteuid().as_raw();
    for anc in dir.ancestors() {
        let Ok(meta) = std::fs::symlink_metadata(anc) else {
            return false;
        };
        if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
            return false;
        }
        let owner = meta.uid();
        if owner != 0 && owner != euid_raw {
            return false;
        }
        let mode = meta.mode();
        let sticky = (mode & 0o1000) != 0;
        if !sticky && (mode & 0o022) != 0 {
            return false;
        }
    }
    true
}

impl TempSocketDir {
    pub fn new(prefix: &str) -> Self {
        let base = std::env::temp_dir()
            .canonicalize()
            .ok()
            .filter(|dir| is_usable_socket_base(dir))
            .unwrap_or_else(|| {
                Path::new("/tmp")
                    .canonicalize()
                    .unwrap_or_else(|_| PathBuf::from("/tmp"))
            });
        let mut urandom = std::fs::File::open("/dev/urandom").unwrap();
        let mut rand_bytes = [0u8; 16];
        for _ in 0..32 {
            urandom.read_exact(&mut rand_bytes).unwrap();
            let mut hex = String::with_capacity(32);
            for b in rand_bytes {
                use std::fmt::Write as _;
                let _ = write!(&mut hex, "{b:02x}");
            }
            let path = base.join(format!("{prefix}-{hex}"));
            match std::fs::DirBuilder::new()
                .recursive(false)
                .mode(0o700)
                .create(&path)
            {
                Ok(()) => return Self { path },
                Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
                Err(err) => {
                    panic!("failed to create private temp socket dir {path:?}: {err}")
                }
            }
        }
        panic!("failed to allocate unique private temp socket dir after 32 attempts");
    }

    pub fn path(&self) -> &Path {
        self.path.as_path()
    }

    pub fn join(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for TempSocketDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[derive(Clone)]
pub struct FixedClock(Arc<Mutex<u64>>);

impl FixedClock {
    pub fn new(now_ms: u64) -> Self {
        Self(Arc::new(Mutex::new(now_ms)))
    }

    pub fn set(&self, now_ms: u64) {
        *self.0.lock().unwrap() = now_ms;
    }

    pub fn advance(&self, delta_ms: u64) {
        let mut guard = self.0.lock().unwrap();
        *guard = guard.saturating_add(delta_ms);
    }
}

impl Clock for FixedClock {
    fn now_monotonic_millis(&self) -> u64 {
        *self.0.lock().unwrap()
    }
}

#[derive(Default)]
pub struct RecordingPtySink {
    pub focused: Option<PaneId>,
    pub writes: Vec<(PaneId, Vec<u8>)>,
}

impl RecordingPtySink {
    pub fn with_focus(pane: PaneId) -> Self {
        Self {
            focused: Some(pane),
            writes: Vec::new(),
        }
    }
}

impl PtySink for RecordingPtySink {
    fn focused_pane(&self) -> Option<PaneId> {
        self.focused
    }

    fn write_secret(&mut self, pane_id: PaneId, bytes: &[u8]) -> Result<(), SecretsBridgeError> {
        self.writes.push((pane_id, bytes.to_vec()));
        Ok(())
    }
}

pub struct MockTransport {
    pub capabilities: Capabilities,
    pub ssh_status: SshAgentStatus,
    pub secret_payload: String,
    pub unavailable: bool,
}

impl MockTransport {
    pub fn full(secret_payload: &str) -> Self {
        let mut supported = BTreeSet::new();
        supported.insert(Capability::SshAgentStatus);
        supported.insert(Capability::SecretPrompt);
        supported.insert(Capability::AutoFill);
        Self {
            capabilities: Capabilities {
                interface: PROTOCOL_INTERFACE.to_string(),
                version: PROTOCOL_VERSION,
                provider_name: "mock-ourowarden".to_string(),
                supported,
            },
            ssh_status: SshAgentStatus {
                state: SshAgentState::Unlocked,
                key_count: 2,
                socket_present: true,
            },
            secret_payload: secret_payload.to_string(),
            unavailable: false,
        }
    }
}

impl SecretsTransport for MockTransport {
    fn call(
        &self,
        id: u64,
        method: &str,
        _params: Value,
    ) -> Result<Zeroizing<Vec<u8>>, SecretsBridgeError> {
        if self.unavailable {
            return Err(SecretsBridgeError::ProviderUnavailable {
                reason: "mock provider absent".to_string(),
            });
        }
        let result = match method {
            "org.ouro.SecretsBridge1.Discover" => serde_json::to_value(&self.capabilities).unwrap(),
            "org.ouro.SecretsBridge1.SshAgentStatus" => {
                serde_json::to_value(&self.ssh_status).unwrap()
            }
            "org.ouro.SecretsBridge1.RequestSecret" => {
                json!({ "secret": self.secret_payload })
            }
            other => {
                return Err(SecretsBridgeError::ProtocolError {
                    code: -32601,
                    message: format!("unknown method {other}"),
                });
            }
        };
        let body = serde_json::to_vec(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": result,
        }))
        .unwrap();
        Ok(Zeroizing::new(body))
    }
}

pub struct StaticConsentGate {
    pub decision: ConsentDecision,
}

impl ConsentGate for StaticConsentGate {
    fn confirm(&self, request: &ApprovalRequest) -> Result<ApprovalToken, SecretsBridgeError> {
        Ok(request.decide(self.decision))
    }
}

pub struct CapturingSubscriber {
    pub logs: Arc<Mutex<Vec<String>>>,
}

struct FieldCollector(String);

impl Visit for FieldCollector {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        use std::fmt::Write as _;
        let _ = write!(&mut self.0, "{}={:?} ", field.name(), value);
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        use std::fmt::Write as _;
        let _ = write!(&mut self.0, "{}={} ", field.name(), value);
    }
}

impl Subscriber for CapturingSubscriber {
    fn enabled(&self, _metadata: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _span: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _span: &Id, _values: &Record<'_>) {}

    fn record_follows_from(&self, _span: &Id, _follows: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut collector = FieldCollector(String::new());
        event.record(&mut collector);
        self.logs.lock().unwrap().push(collector.0);
    }

    fn enter(&self, _span: &Id) {}

    fn exit(&self, _span: &Id) {}
}

pub fn enabled_config() -> OuroWardenConfig {
    OuroWardenConfig {
        ipc_enabled: true,
        ..OuroWardenConfig::default()
    }
}

pub fn sample_request(nonce: &str, pane: u64) -> SecretPromptRequest {
    SecretPromptRequest {
        nonce: RequestNonce::new(nonce).unwrap(),
        pane_id: PaneId(pane),
        prompt_label: "Database password".to_string(),
        item_hint: Some("prod-db".to_string()),
    }
}
