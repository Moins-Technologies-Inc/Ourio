//! Integration tests for Ouro infra auto-detection and lock-screen access policy.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use ourio_widgets::{
    AdaptiveWidgetHub, BackendKind, OuroInfraEndpoint, OuroInfraProbe, SystemOuroInfraProbe,
    WidgetAccessPolicy, WidgetAction, WidgetBackend, WidgetError, WidgetKind, WidgetSnapshot,
    authorize_action,
};
use tempfile::tempdir;

struct FixedProbe(Option<OuroInfraEndpoint>);

impl OuroInfraProbe for FixedProbe {
    fn probe(&self) -> Option<OuroInfraEndpoint> {
        self.0.clone()
    }
}

struct CountingBackend {
    kind: BackendKind,
    execute_calls: Arc<AtomicUsize>,
    snapshot_calls: Arc<AtomicUsize>,
}

impl CountingBackend {
    fn new(kind: BackendKind) -> (Self, Arc<AtomicUsize>, Arc<AtomicUsize>) {
        let exec = Arc::new(AtomicUsize::new(0));
        let snap = Arc::new(AtomicUsize::new(0));
        (
            Self {
                kind,
                execute_calls: Arc::clone(&exec),
                snapshot_calls: Arc::clone(&snap),
            },
            exec,
            snap,
        )
    }
}

impl WidgetBackend for CountingBackend {
    fn kind(&self) -> BackendKind {
        self.kind
    }

    fn snapshot(&self) -> Result<WidgetSnapshot, WidgetError> {
        self.snapshot_calls.fetch_add(1, Ordering::SeqCst);
        Ok(WidgetSnapshot::empty(self.kind))
    }

    fn execute(&self, _action: &WidgetAction) -> Result<(), WidgetError> {
        self.execute_calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

#[test]
fn auto_detects_ouro_infra_when_endpoint_is_present() {
    let probe = FixedProbe(Some(OuroInfraEndpoint::ControlCenterSocket(PathBuf::from(
        "/srv/test/run/ouro-control-center.sock",
    ))));
    let (ouro_backend, ouro_exec, ouro_snap) = CountingBackend::new(BackendKind::OuroInfra);
    let (fallback_backend, fb_exec, fb_snap) = CountingBackend::new(BackendKind::CommandFallback);

    let hub = AdaptiveWidgetHub::resolve(
        WidgetAccessPolicy::Unlocked,
        &probe,
        |_endpoint| Box::new(ouro_backend),
        Box::new(fallback_backend),
    );

    assert_eq!(hub.active_backend_kind(), BackendKind::OuroInfra);
    let snap = hub.snapshot().expect("ouro snapshot should succeed");
    assert_eq!(snap.backend, BackendKind::OuroInfra);
    assert_eq!(ouro_snap.load(Ordering::SeqCst), 1);
    assert_eq!(fb_snap.load(Ordering::SeqCst), 0);

    hub.dispatch(&WidgetAction::MediaPlayPause)
        .expect("ouro dispatch should succeed");
    assert_eq!(ouro_exec.load(Ordering::SeqCst), 1);
    assert_eq!(fb_exec.load(Ordering::SeqCst), 0);
}

#[test]
fn falls_back_to_command_backend_when_ouro_infra_is_absent() {
    let probe = FixedProbe(None);
    let (fallback_backend, fb_exec, fb_snap) = CountingBackend::new(BackendKind::CommandFallback);

    let hub = AdaptiveWidgetHub::resolve(
        WidgetAccessPolicy::Unlocked,
        &probe,
        |_endpoint| panic!("ouro factory must not be called when probe returns None"),
        Box::new(fallback_backend),
    );

    assert_eq!(hub.active_backend_kind(), BackendKind::CommandFallback);
    let snap = hub.snapshot().expect("fallback snapshot should succeed");
    assert_eq!(snap.backend, BackendKind::CommandFallback);
    assert_eq!(fb_snap.load(Ordering::SeqCst), 1);

    hub.dispatch(&WidgetAction::AudioToggleMute)
        .expect("fallback dispatch should succeed");
    assert_eq!(fb_exec.load(Ordering::SeqCst), 1);
}

#[test]
fn system_probe_detects_ouro_sockets_and_returns_none_when_absent() {
    let dir = tempdir().expect("create tempdir");
    let probe = SystemOuroInfraProbe::with_runtime_dir(dir.path().to_path_buf());
    assert_eq!(probe.probe(), None);

    let system_sock = dir.path().join("ouro-system.sock");
    std::fs::write(&system_sock, b"").expect("create ouro-system marker");
    assert_eq!(
        probe.probe(),
        Some(OuroInfraEndpoint::OuroSystemSocket(system_sock))
    );

    let cc_sock = dir.path().join("ouro-control-center.sock");
    std::fs::write(&cc_sock, b"").expect("create ouro-control-center marker");
    assert_eq!(
        probe.probe(),
        Some(OuroInfraEndpoint::ControlCenterSocket(cc_sock))
    );
}

#[test]
fn system_probe_rejects_relative_and_traversal_runtime_dirs() {
    struct CwdGuard(PathBuf);
    impl Drop for CwdGuard {
        fn drop(&mut self) {
            let _ = std::env::set_current_dir(&self.0);
        }
    }

    let dir = tempdir().expect("create tempdir");
    std::fs::write(dir.path().join("ouro-control-center.sock"), b"")
        .expect("create cwd control-center marker");
    let sub = dir.path().join("run");
    std::fs::create_dir(&sub).expect("create run subdir");
    std::fs::write(sub.join("ouro-system.sock"), b"").expect("create sub ouro-system marker");

    let original_cwd = std::env::current_dir().expect("get cwd");
    let _guard = CwdGuard(original_cwd);
    std::env::set_current_dir(dir.path()).expect("chdir to tempdir");

    for bad_dir in [
        PathBuf::from(""),
        PathBuf::from("."),
        PathBuf::from("run"),
        dir.path().join("run").join(".."),
    ] {
        let probe = SystemOuroInfraProbe::with_runtime_dir(bad_dir.clone());
        assert_eq!(
            probe.probe(),
            None,
            "runtime_dir {bad_dir:?} must be rejected"
        );
    }
}

#[test]
fn locked_policy_allows_safe_media_volume_and_brightness_actions() {
    let safe_actions = [
        WidgetAction::MediaPlay,
        WidgetAction::MediaPause,
        WidgetAction::MediaPlayPause,
        WidgetAction::MediaNext,
        WidgetAction::MediaPrevious,
        WidgetAction::AudioSetVolume { percent: 55 },
        WidgetAction::AudioToggleMute,
        WidgetAction::BrightnessSet { percent: 80 },
    ];

    let probe = FixedProbe(None);
    let (backend, exec_calls, _) = CountingBackend::new(BackendKind::CommandFallback);
    let hub = AdaptiveWidgetHub::resolve(
        WidgetAccessPolicy::Locked,
        &probe,
        |_| unreachable!(),
        Box::new(backend),
    );

    for action in &safe_actions {
        assert!(action.is_allowed_when_locked());
        authorize_action(WidgetAccessPolicy::Locked, action)
            .expect("safe action should be authorized when locked");
        hub.dispatch(action)
            .expect("safe action should dispatch when locked");
    }

    assert_eq!(exec_calls.load(Ordering::SeqCst), safe_actions.len());
}

#[test]
fn locked_policy_refuses_privileged_mutations_before_calling_backend() {
    let privileged_actions = [
        (
            WidgetAction::AudioSelectSink {
                sink_id: "42".to_owned(),
            },
            WidgetKind::Audio,
            "audio.select_sink",
        ),
        (
            WidgetAction::BluetoothSetPower { enabled: false },
            WidgetKind::Bluetooth,
            "bluetooth.set_power",
        ),
        (
            WidgetAction::BluetoothConnect {
                address: "AA:BB:CC:DD:EE:FF".to_owned(),
            },
            WidgetKind::Bluetooth,
            "bluetooth.connect",
        ),
        (
            WidgetAction::BluetoothDisconnect {
                address: "AA:BB:CC:DD:EE:FF".to_owned(),
            },
            WidgetKind::Bluetooth,
            "bluetooth.disconnect",
        ),
        (
            WidgetAction::BluetoothPair {
                address: "AA:BB:CC:DD:EE:FF".to_owned(),
            },
            WidgetKind::Bluetooth,
            "bluetooth.pair",
        ),
        (
            WidgetAction::NetworkSetWifi { enabled: true },
            WidgetKind::Network,
            "network.set_wifi",
        ),
        (
            WidgetAction::NetworkConnect {
                connection_id: "corp-wifi".to_owned(),
            },
            WidgetKind::Network,
            "network.connect",
        ),
        (
            WidgetAction::CustomAction {
                id: "vpn".to_owned(),
                action: "toggle".to_owned(),
            },
            WidgetKind::Custom("vpn".to_owned()),
            "custom.action",
        ),
    ];

    let probe = FixedProbe(None);
    let (backend, exec_calls, _) = CountingBackend::new(BackendKind::CommandFallback);
    let hub = AdaptiveWidgetHub::resolve(
        WidgetAccessPolicy::Locked,
        &probe,
        |_| unreachable!(),
        Box::new(backend),
    );

    for (action, expected_widget, expected_name) in &privileged_actions {
        assert!(!action.is_allowed_when_locked());
        let err = hub
            .dispatch(action)
            .expect_err("privileged action must be refused when locked");
        match err {
            WidgetError::UnlockRequired { widget, action } => {
                assert_eq!(&widget, expected_widget);
                assert_eq!(action, *expected_name);
            }
            other => panic!("expected UnlockRequired, got {other:?}"),
        }
    }

    assert_eq!(
        exec_calls.load(Ordering::SeqCst),
        0,
        "backend must never be invoked for refused lock-screen mutations"
    );
}

#[test]
fn unlocking_hub_permits_previously_refused_mutations() {
    let probe = FixedProbe(None);
    let (backend, exec_calls, _) = CountingBackend::new(BackendKind::CommandFallback);
    let mut hub = AdaptiveWidgetHub::resolve(
        WidgetAccessPolicy::Locked,
        &probe,
        |_| unreachable!(),
        Box::new(backend),
    );

    let action = WidgetAction::BluetoothSetPower { enabled: true };
    assert!(matches!(
        hub.dispatch(&action),
        Err(WidgetError::UnlockRequired {
            widget: WidgetKind::Bluetooth,
            action: "bluetooth.set_power",
        })
    ));
    assert_eq!(exec_calls.load(Ordering::SeqCst), 0);

    hub.set_policy(WidgetAccessPolicy::Unlocked);
    assert_eq!(hub.policy(), WidgetAccessPolicy::Unlocked);
    hub.dispatch(&action)
        .expect("unlocked hub must permit bluetooth toggle");
    assert_eq!(exec_calls.load(Ordering::SeqCst), 1);
}
