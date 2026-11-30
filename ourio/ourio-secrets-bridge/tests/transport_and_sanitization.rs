//! Integration tests for PTY sanitization, JSON-RPC 2.0 validation, zeroizing
//! secret decoding, and Unix domain socket security/framing/deadlines.

mod common;

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use common::{
    FixedClock, MockTransport, RecordingPtySink, StaticConsentGate, TempSocketDir, enabled_config,
    sample_request,
};
use ourio_secrets_bridge::{
    Capabilities, ConsentDecision, OuroWardenConfig, PROTOCOL_INTERFACE, PROTOCOL_VERSION, PaneId,
    ProviderAvailability, RequestNonce, SanitizationPolicy, SecretBytes, SecretsBridge,
    SecretsBridgeError, SecretsTransport, SshAgentState, UnixSocketTransport, sanitize_for_pty,
};
use serde_json::{Value, json};
use zeroize::Zeroizing;

struct RawResponseTransport {
    discover_body: Vec<u8>,
    secret_body: Vec<u8>,
}

impl SecretsTransport for RawResponseTransport {
    fn call(
        &self,
        id: u64,
        method: &str,
        _params: Value,
    ) -> Result<Zeroizing<Vec<u8>>, SecretsBridgeError> {
        let raw = if method == "org.ouro.SecretsBridge1.Discover" {
            self.discover_body.clone()
        } else {
            self.secret_body.clone()
        };
        let replaced = String::from_utf8(raw)
            .unwrap()
            .replace("__ID__", &id.to_string());
        Ok(Zeroizing::new(replaced.into_bytes()))
    }
}

#[test]
fn sanitization_rejects_empty_oversized_invalid_utf8_controls_and_bidi() {
    let policy = SanitizationPolicy::default();

    let empty = SecretBytes::from_vec(Vec::new());
    assert!(matches!(
        sanitize_for_pty(&empty, &policy),
        Err(SecretsBridgeError::PayloadEmpty)
    ));

    let oversized = SecretBytes::from_vec(vec![b'a'; policy.max_bytes + 1]);
    assert!(matches!(
        sanitize_for_pty(&oversized, &policy),
        Err(SecretsBridgeError::PayloadTooLarge { .. })
    ));

    // Invalid UTF-8 including raw 0x80..=0x9F (8-bit CSI 0x9B) must fail closed.
    let raw_csi = SecretBytes::from_vec(b"abc\x9b2J".to_vec());
    assert!(matches!(
        sanitize_for_pty(&raw_csi, &policy),
        Err(SecretsBridgeError::InvalidUtf8Payload)
    ));
    let raw_c1 = SecretBytes::from_vec(b"abc\x80def".to_vec());
    assert!(matches!(
        sanitize_for_pty(&raw_c1, &policy),
        Err(SecretsBridgeError::InvalidUtf8Payload)
    ));

    // Valid UTF-8 with non-ASCII characters (whose continuation bytes fall in
    // 0x80..=0xBF) must still be accepted when no control/bidi chars are present.
    let valid_utf8 = SecretBytes::from_vec("pässwörd€-🔑".as_bytes().to_vec());
    assert!(sanitize_for_pty(&valid_utf8, &policy).is_ok());

    for bad in [
        "abc\x1b[31mred",
        "abc\x00def",
        "abc\x7fdef",
        "abc\ndef",
        "abc\rdef",
        "abc\tdef",
        "abc\u{009b}2J",
        "abc\u{0080}def",
        "abc\u{061C}def",
        "abc\u{200E}def",
        "abc\u{200F}def",
        "abc\u{202A}def",
        "abc\u{202E}def",
        "abc\u{2066}def",
        "abc\u{2069}def",
        "abc\u{2028}def",
        "abc\u{2029}def",
    ] {
        let candidate = SecretBytes::from_vec(bad.as_bytes().to_vec());
        let err = sanitize_for_pty(&candidate, &policy).unwrap_err();
        assert!(
            matches!(err, SecretsBridgeError::DisallowedControlCharacter { .. }),
            "expected DisallowedControlCharacter for {bad:?}, got {err:?}"
        );
        assert!(!err.to_string().contains("abc"));
    }

    // Opt-in newline policy allows \n, \r, U+2028, U+2029 while still rejecting
    // ESC, NUL, C1, and Bidi controls.
    let allow_nl = SanitizationPolicy {
        allow_newlines: true,
        ..SanitizationPolicy::default()
    };
    let multiline = SecretBytes::from_vec("line1\nline2\u{2028}line3".as_bytes().to_vec());
    assert!(sanitize_for_pty(&multiline, &allow_nl).is_ok());

    let esc_multiline = SecretBytes::from_vec(b"line1\n\x1b[2J".to_vec());
    assert!(matches!(
        sanitize_for_pty(&esc_multiline, &allow_nl),
        Err(SecretsBridgeError::DisallowedControlCharacter { .. })
    ));
}

#[test]
fn autofill_blocks_provider_control_chars_and_oversized_payloads() {
    let mut bridge = SecretsBridge::new(
        enabled_config(),
        MockTransport::full("pw\x1b]52;c;evil\x07"),
        FixedClock::new(100_000),
    );
    let req = sample_request("nonce-ctrl", 9);
    let approval = bridge.prepare_approval_request(&req).approve();
    let mut sink = RecordingPtySink::with_focus(PaneId(9));

    let err = bridge
        .request_secret_and_autofill(&req, Some(&approval), &mut sink)
        .unwrap_err();
    assert!(matches!(
        err,
        SecretsBridgeError::DisallowedControlCharacter { .. }
    ));
    assert!(!err.to_string().contains("evil"));
    assert!(sink.writes.is_empty());

    let mut small_cfg = enabled_config();
    small_cfg.max_payload_bytes = 8;
    let mut bridge2 = SecretsBridge::new(
        small_cfg,
        MockTransport::full("123456789"),
        FixedClock::new(100_000),
    );
    let req2 = sample_request("nonce-big", 9);
    let approval2 = bridge2.prepare_approval_request(&req2).approve();
    assert!(matches!(
        bridge2.request_secret_and_autofill(&req2, Some(&approval2), &mut sink),
        Err(SecretsBridgeError::PayloadTooLarge { len: 9, max: 8 })
    ));
    assert!(sink.writes.is_empty());
}

#[test]
fn zeroizing_secret_decoder_handles_json_escapes_and_surrogate_pairs() {
    let discover_body = br#"{"jsonrpc":"2.0","id":__ID__,"result":{"interface":"org.ouro.SecretsBridge1","version":1,"provider_name":"p","supported":["secret_prompt","auto_fill"]}}"#.to_vec();
    // Contains \", \\, \/, \u0041 ('A'), and UTF-16 surrogate pair \uD83D\uDD11 ('🔑')
    let secret_body = br#"{"jsonrpc":"2.0","id":__ID__,"result":{"extra":123,"secret":"p\"w\\\/\\u0041\u0041\uD83D\uDD11"}}"#.to_vec();

    let transport = RawResponseTransport {
        discover_body,
        secret_body,
    };
    let mut bridge = SecretsBridge::new(enabled_config(), transport, FixedClock::new(100_000));
    let req = sample_request("nonce-esc", 2);
    let gate = StaticConsentGate {
        decision: ConsentDecision::Approved,
    };
    let mut sink = RecordingPtySink::with_focus(PaneId(2));
    let receipt = bridge
        .request_confirmed_secret_and_autofill(&req, &gate, &mut sink)
        .unwrap();
    let expected = "p\"w\\/\\u0041A🔑";
    assert_eq!(sink.writes[0].1, expected.as_bytes());
    assert_eq!(receipt.bytes_written, expected.len());
}

#[test]
fn request_nonce_validation_and_serde_reject_invalid_values() {
    assert!(matches!(
        RequestNonce::new(""),
        Err(SecretsBridgeError::InvalidNonce { .. })
    ));
    assert!(matches!(
        RequestNonce::new("a".repeat(129)),
        Err(SecretsBridgeError::InvalidNonce { .. })
    ));
    assert!(matches!(
        RequestNonce::new("bad nonce!"),
        Err(SecretsBridgeError::InvalidNonce { .. })
    ));
    assert!(RequestNonce::new("valid-nonce_123").is_ok());

    // Serde deserialization must enforce the exact same validation.
    assert!(serde_json::from_str::<RequestNonce>("\"\"").is_err());
    assert!(serde_json::from_str::<RequestNonce>("\"bad\\nnonce\"").is_err());
    assert!(serde_json::from_str::<RequestNonce>(&format!("\"{}\"", "a".repeat(129))).is_err());
    let ok: RequestNonce = serde_json::from_str("\"valid-nonce_123\"").unwrap();
    assert_eq!(ok.as_str(), "valid-nonce_123");
}

#[test]
fn json_rpc_validation_rejects_bad_version_wrong_id_and_ambiguous_fields() {
    struct FixedRaw(Vec<u8>);
    impl SecretsTransport for FixedRaw {
        fn call(
            &self,
            _id: u64,
            _method: &str,
            _params: Value,
        ) -> Result<Zeroizing<Vec<u8>>, SecretsBridgeError> {
            Ok(Zeroizing::new(self.0.clone()))
        }
    }

    // Wrong jsonrpc version
    let bad_ver = serde_json::to_vec(&json!({
        "jsonrpc": "1.0",
        "id": 1,
        "result": {
            "interface": PROTOCOL_INTERFACE,
            "version": PROTOCOL_VERSION,
            "provider_name": "p",
            "supported": []
        }
    }))
    .unwrap();
    let b1 = SecretsBridge::new(enabled_config(), FixedRaw(bad_ver), FixedClock::new(100));
    assert!(matches!(
        b1.ssh_agent_status(),
        Err(SecretsBridgeError::ProtocolError { code: -32600, .. })
    ));

    // Wrong id (bridge sends id=1, response has id=999)
    let bad_id = serde_json::to_vec(&json!({
        "jsonrpc": "2.0",
        "id": 999,
        "result": {
            "interface": PROTOCOL_INTERFACE,
            "version": PROTOCOL_VERSION,
            "provider_name": "p",
            "supported": []
        }
    }))
    .unwrap();
    let b2 = SecretsBridge::new(enabled_config(), FixedRaw(bad_id), FixedClock::new(100));
    assert!(matches!(
        b2.ssh_agent_status(),
        Err(SecretsBridgeError::ProtocolError { code: -32600, .. })
    ));

    // Both result and error present
    let both = serde_json::to_vec(&json!({
        "jsonrpc": "2.0",
        "id": 1,
        "result": {
            "interface": PROTOCOL_INTERFACE,
            "version": PROTOCOL_VERSION,
            "provider_name": "p",
            "supported": []
        },
        "error": { "code": -32000, "message": "boom" }
    }))
    .unwrap();
    let b3 = SecretsBridge::new(enabled_config(), FixedRaw(both), FixedClock::new(100));
    assert!(matches!(
        b3.ssh_agent_status(),
        Err(SecretsBridgeError::ProtocolError { code: -32600, .. })
    ));

    // Neither result nor error present
    let neither = serde_json::to_vec(&json!({
        "jsonrpc": "2.0",
        "id": 1
    }))
    .unwrap();
    let b4 = SecretsBridge::new(enabled_config(), FixedRaw(neither), FixedClock::new(100));
    assert!(matches!(
        b4.ssh_agent_status(),
        Err(SecretsBridgeError::ProtocolError { code: -32600, .. })
    ));
}

#[test]
fn protocol_mismatch_and_capabilities_sanitize_untrusted_metadata() {
    let caps = Capabilities {
        interface: format!("evil\x1b[31m\u{202E}{}", "x".repeat(200)),
        version: 99,
        provider_name: "p".to_string(),
        supported: BTreeSet::new(),
    };
    let err = caps.validate_protocol().unwrap_err();
    let msg = err.to_string();
    assert!(!msg.contains('\x1b'));
    assert!(!msg.contains('\u{202E}'));
    assert!(msg.len() < 160);

    let mut bad_provider = MockTransport::full("pw");
    bad_provider.capabilities.provider_name = format!("prov\x1b[2J{}", "y".repeat(200));
    let bridge = SecretsBridge::new(enabled_config(), bad_provider, FixedClock::new(100));
    match bridge.discover() {
        ProviderAvailability::Available(c) => {
            assert!(!c.provider_name.contains('\x1b'));
            assert!(c.provider_name.chars().count() <= 64);
        }
        other => panic!("expected Available, got {other:?}"),
    }
}

#[test]
fn unix_socket_json_rpc_roundtrip_with_private_permissions() {
    let tmp = TempSocketDir::new("ourio-unix-rt");
    let sock_path = tmp.join("bridge.sock");

    let listener = UnixListener::bind(&sock_path).unwrap();
    std::fs::set_permissions(&sock_path, std::fs::Permissions::from_mode(0o600)).unwrap();

    let server = thread::spawn(move || {
        for _ in 0..5 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let req: Value = serde_json::from_str(&line).unwrap();
            let method = req["method"].as_str().unwrap();
            let id = req["id"].clone();
            let result = match method {
                "org.ouro.SecretsBridge1.Discover" => json!({
                    "interface": PROTOCOL_INTERFACE,
                    "version": PROTOCOL_VERSION,
                    "provider_name": "test-unix-provider",
                    "supported": ["ssh_agent_status", "secret_prompt", "auto_fill"]
                }),
                "org.ouro.SecretsBridge1.SshAgentStatus" => json!({
                    "state": "locked",
                    "key_count": 0,
                    "socket_present": true
                }),
                "org.ouro.SecretsBridge1.RequestSecret" => json!({
                    "secret": "unix-socket-secret-42"
                }),
                other => panic!("unexpected method {other}"),
            };
            let resp = json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": result,
            });
            writeln!(stream, "{}", serde_json::to_string(&resp).unwrap()).unwrap();
            stream.flush().unwrap();
        }
    });

    let config = OuroWardenConfig {
        ipc_enabled: true,
        socket_path: Some(sock_path.clone()),
        ..OuroWardenConfig::default()
    };
    let transport = UnixSocketTransport::new(sock_path, Duration::from_secs(2));
    let mut bridge = SecretsBridge::new(config, transport, FixedClock::new(500_000));

    assert!(matches!(
        bridge.discover(),
        ProviderAvailability::Available(_)
    ));

    let status = bridge.ssh_agent_status().unwrap().unwrap();
    assert_eq!(status.state, SshAgentState::Locked);
    assert_eq!(status.key_count, 0);
    assert!(status.socket_present);

    let req = sample_request("nonce-unix-1", 42);
    let gate = StaticConsentGate {
        decision: ConsentDecision::Approved,
    };
    let mut sink = RecordingPtySink::with_focus(PaneId(42));
    let receipt = bridge
        .request_confirmed_secret_and_autofill(&req, &gate, &mut sink)
        .unwrap();
    assert_eq!(receipt.pane_id, PaneId(42));
    assert_eq!(receipt.bytes_written, "unix-socket-secret-42".len());
    assert_eq!(sink.writes[0].1, b"unix-socket-secret-42");

    server.join().unwrap();
}

#[test]
fn unix_socket_rejects_insecure_paths_symlinks_permissions_and_zero_timeout() {
    let tmp = TempSocketDir::new("ourio-unix-sec");
    let sock_path = tmp.join("bridge.sock");
    let _listener = UnixListener::bind(&sock_path).unwrap();

    // Relative path rejected
    let rel = UnixSocketTransport::new(PathBuf::from("relative.sock"), Duration::from_secs(1));
    assert!(matches!(
        rel.call(1, "org.ouro.SecretsBridge1.Discover", json!({})),
        Err(SecretsBridgeError::InsecureSocket { .. })
    ));

    // Parent traversal rejected
    let parent =
        UnixSocketTransport::new(tmp.path().join("../bridge.sock"), Duration::from_secs(1));
    assert!(matches!(
        parent.call(1, "org.ouro.SecretsBridge1.Discover", json!({})),
        Err(SecretsBridgeError::InsecureSocket { .. })
    ));

    // Group-readable socket (0o660) rejected
    std::fs::set_permissions(&sock_path, std::fs::Permissions::from_mode(0o660)).unwrap();
    let bad_perm = UnixSocketTransport::new(sock_path.clone(), Duration::from_secs(1));
    assert!(matches!(
        bad_perm.call(1, "org.ouro.SecretsBridge1.Discover", json!({})),
        Err(SecretsBridgeError::InsecureSocket { .. })
    ));

    // Symlink target rejected
    std::fs::set_permissions(&sock_path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let link_path = tmp.join("link.sock");
    std::os::unix::fs::symlink(&sock_path, &link_path).unwrap();
    let sym = UnixSocketTransport::new(link_path, Duration::from_secs(1));
    assert!(matches!(
        sym.call(1, "org.ouro.SecretsBridge1.Discover", json!({})),
        Err(SecretsBridgeError::InsecureSocket { .. })
    ));

    // Symlink ancestor rejected
    let real_sub = tmp.join("real_sub");
    std::fs::create_dir_all(&real_sub).unwrap();
    std::fs::set_permissions(&real_sub, std::fs::Permissions::from_mode(0o700)).unwrap();
    let sub_sock = real_sub.join("s.sock");
    let _sub_listener = UnixListener::bind(&sub_sock).unwrap();
    std::fs::set_permissions(&sub_sock, std::fs::Permissions::from_mode(0o600)).unwrap();
    let sym_dir = tmp.join("sym_sub");
    std::os::unix::fs::symlink(&real_sub, &sym_dir).unwrap();
    let sym_anc = UnixSocketTransport::new(sym_dir.join("s.sock"), Duration::from_secs(1));
    assert!(matches!(
        sym_anc.call(1, "org.ouro.SecretsBridge1.Discover", json!({})),
        Err(SecretsBridgeError::InsecureSocket { .. })
    ));

    // Zero timeout rejected
    let zero_t = UnixSocketTransport::new(sock_path, Duration::ZERO);
    assert!(matches!(
        zero_t.call(1, "org.ouro.SecretsBridge1.Discover", json!({})),
        Err(SecretsBridgeError::InvalidConfig { .. })
    ));
}

#[test]
fn unix_socket_rejects_missing_newline_and_enforces_total_deadline() {
    // 1. Missing trailing newline rejected.
    let tmp = TempSocketDir::new("ourio-unix-frame");
    let sock_nl = tmp.join("no-nl.sock");
    let listener = UnixListener::bind(&sock_nl).unwrap();
    std::fs::set_permissions(&sock_nl, std::fs::Permissions::from_mode(0o600)).unwrap();

    let srv = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        stream
            .write_all(br#"{"jsonrpc":"2.0","id":1,"result":{}}"#)
            .unwrap();
        stream.flush().unwrap();
    });

    let t = UnixSocketTransport::new(sock_nl, Duration::from_secs(1));
    assert!(matches!(
        t.call(1, "org.ouro.SecretsBridge1.Discover", json!({})),
        Err(SecretsBridgeError::ProtocolError { code: -32700, .. })
    ));
    srv.join().unwrap();

    // 2. Slow trickle peer cannot defeat total deadline by sending 1 byte per
    //    chunk within the per-read timeout.
    let sock_slow = tmp.join("slow.sock");
    let listener2 = UnixListener::bind(&sock_slow).unwrap();
    std::fs::set_permissions(&sock_slow, std::fs::Permissions::from_mode(0o600)).unwrap();

    let srv2 = thread::spawn(move || {
        let (mut stream, _) = listener2.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        let _ = reader.read_line(&mut line);
        for _ in 0..20 {
            if stream.write_all(b" ").is_err() {
                break;
            }
            let _ = stream.flush();
            thread::sleep(Duration::from_millis(40));
        }
    });

    let start = Instant::now();
    let t_slow = UnixSocketTransport::new(sock_slow, Duration::from_millis(200));
    let res = t_slow.call(1, "org.ouro.SecretsBridge1.Discover", json!({}));
    let elapsed = start.elapsed();
    assert!(matches!(res, Err(SecretsBridgeError::TransportIo { .. })));
    assert!(
        elapsed < Duration::from_millis(600),
        "total deadline exceeded: {elapsed:?}"
    );
    srv2.join().unwrap();
}

#[test]
fn zeroizing_secret_decoder_rejects_duplicate_keys_invalid_utf8_and_leading_zeros() {
    struct RawBytesTransport {
        discover_body: Vec<u8>,
        secret_body: Vec<u8>,
    }
    impl SecretsTransport for RawBytesTransport {
        fn call(
            &self,
            id: u64,
            method: &str,
            _params: Value,
        ) -> Result<Zeroizing<Vec<u8>>, SecretsBridgeError> {
            let src = if method == "org.ouro.SecretsBridge1.Discover" {
                &self.discover_body
            } else {
                &self.secret_body
            };
            let needle = b"__ID__";
            let replacement = id.to_string().into_bytes();
            let mut out = Vec::with_capacity(src.len() + 16);
            let mut i = 0;
            while i < src.len() {
                if src.get(i..i + needle.len()) == Some(needle.as_slice()) {
                    out.extend_from_slice(&replacement);
                    i += needle.len();
                } else {
                    out.push(src[i]);
                    i += 1;
                }
            }
            Ok(Zeroizing::new(out))
        }
    }

    let discover_body = br#"{"jsonrpc":"2.0","id":__ID__,"result":{"interface":"org.ouro.SecretsBridge1","version":1,"provider_name":"p","supported":["secret_prompt","auto_fill"]}}"#.to_vec();

    let bad_payloads: &[&[u8]] = &[
        // Duplicate result (with null second)
        br#"{"jsonrpc":"2.0","id":__ID__,"result":{"secret":"ok"},"result":null}"#,
        // Duplicate result (with null first)
        br#"{"jsonrpc":"2.0","id":__ID__,"result":null,"result":{"secret":"ok"}}"#,
        // Duplicate jsonrpc
        br#"{"jsonrpc":"2.0","jsonrpc":"2.0","id":__ID__,"result":{"secret":"ok"}}"#,
        // Duplicate id
        br#"{"jsonrpc":"2.0","id":__ID__,"id":__ID__,"result":{"secret":"ok"}}"#,
        // Duplicate error
        br#"{"jsonrpc":"2.0","id":__ID__,"error":{"code":-32000,"message":"a"},"error":null}"#,
        // Duplicate secret
        br#"{"jsonrpc":"2.0","id":__ID__,"result":{"secret":"a","secret":"b"}}"#,
        // Duplicate code
        br#"{"jsonrpc":"2.0","id":__ID__,"error":{"code":-32000,"code":-32001,"message":"a"}}"#,
        // Duplicate message
        br#"{"jsonrpc":"2.0","id":__ID__,"error":{"code":-32000,"message":"a","message":"b"}}"#,
        // Leading zeros / negative zero in error code
        br#"{"jsonrpc":"2.0","id":__ID__,"error":{"code":-0,"message":"a"}}"#,
        br#"{"jsonrpc":"2.0","id":__ID__,"error":{"code":01,"message":"a"}}"#,
        br#"{"jsonrpc":"2.0","id":__ID__,"error":{"code":-01,"message":"a"}}"#,
        // Invalid UTF-8 inside secret string
        b"{\"jsonrpc\":\"2.0\",\"id\":__ID__,\"result\":{\"secret\":\"ok\xff\"}}",
        // Invalid UTF-8 outside secret string (in skipped field)
        b"{\"jsonrpc\":\"2.0\",\"id\":__ID__,\"extra\":\"\xfe\",\"result\":{\"secret\":\"ok\"}}",
    ];

    for (idx, payload) in bad_payloads.iter().enumerate() {
        let transport = RawBytesTransport {
            discover_body: discover_body.clone(),
            secret_body: payload.to_vec(),
        };
        let mut bridge = SecretsBridge::new(enabled_config(), transport, FixedClock::new(100_000));
        let req = sample_request(&format!("nonce-dup-{idx}"), 2);
        let gate = StaticConsentGate {
            decision: ConsentDecision::Approved,
        };
        let mut sink = RecordingPtySink::with_focus(PaneId(2));
        let err = bridge
            .request_confirmed_secret_and_autofill(&req, &gate, &mut sink)
            .unwrap_err();
        assert!(
            matches!(err, SecretsBridgeError::ProtocolError { code: -32700, .. }),
            "case {idx} expected malformed ProtocolError(-32700), got {err:?}"
        );
        assert!(sink.writes.is_empty());
    }
}

#[test]
fn unix_socket_rejects_insecure_parent_and_ancestor_permissions() {
    // 1. Group-writable (0o770), world-writable (0o777), and sticky world-writable (0o1777)
    //    immediate parent directories must all be rejected.
    for bad_mode in [0o770u32, 0o777, 0o1777] {
        let tmp = TempSocketDir::new("ourio-bad-parent");
        let sub = tmp.join("parent");
        std::fs::create_dir(&sub).unwrap();
        let sock_path = sub.join("bridge.sock");
        let _listener = UnixListener::bind(&sock_path).unwrap();
        std::fs::set_permissions(&sock_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(bad_mode)).unwrap();

        let t = UnixSocketTransport::new(sock_path, Duration::from_secs(1));
        let res = t.call(1, "org.ouro.SecretsBridge1.Discover", json!({}));
        // Restore 0o700 so TempSocketDir Drop can always clean up cleanly.
        let _ = std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o700));
        assert!(
            matches!(res, Err(SecretsBridgeError::InsecureSocket { .. })),
            "expected InsecureSocket for parent mode {bad_mode:#o}, got {res:?}"
        );
    }

    // 2. Non-immediate ancestor directory with non-sticky group/world write (0o770, 0o777)
    //    must be rejected even when immediate parent is 0o700.
    for bad_mode in [0o770u32, 0o777] {
        let tmp = TempSocketDir::new("ourio-bad-anc");
        let anc = tmp.join("ancestor");
        let parent = anc.join("parent");
        std::fs::create_dir(&anc).unwrap();
        std::fs::create_dir(&parent).unwrap();
        std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o700)).unwrap();
        let sock_path = parent.join("bridge.sock");
        let _listener = UnixListener::bind(&sock_path).unwrap();
        std::fs::set_permissions(&sock_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::set_permissions(&anc, std::fs::Permissions::from_mode(bad_mode)).unwrap();

        let t = UnixSocketTransport::new(sock_path, Duration::from_secs(1));
        let res = t.call(1, "org.ouro.SecretsBridge1.Discover", json!({}));
        let _ = std::fs::set_permissions(&anc, std::fs::Permissions::from_mode(0o700));
        assert!(
            matches!(res, Err(SecretsBridgeError::InsecureSocket { .. })),
            "expected InsecureSocket for ancestor mode {bad_mode:#o}, got {res:?}"
        );
    }

    // 3. Direct socket in /tmp/<sock> (immediate parent owned by root with mode 1777)
    //    must be rejected.
    {
        use std::os::unix::fs::MetadataExt;

        struct SocketFileGuard(PathBuf);
        impl Drop for SocketFileGuard {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
            }
        }

        let tmp_root = Path::new("/tmp")
            .canonicalize()
            .unwrap_or_else(|_| PathBuf::from("/tmp"));
        let tmp_meta = std::fs::symlink_metadata(&tmp_root).unwrap();
        assert!(
            tmp_meta.file_type().is_dir()
                && !tmp_meta.file_type().is_symlink()
                && (tmp_meta.mode() & 0o022) != 0,
            "expected /tmp ({tmp_root:?}) to be a group/world-writable directory, mode={:#o}",
            tmp_meta.mode()
        );

        let mut urandom = std::fs::File::open("/dev/urandom").unwrap();
        let mut rand_bytes = [0u8; 16];
        let mut bound = None;
        for _ in 0..32 {
            urandom.read_exact(&mut rand_bytes).unwrap();
            let mut hex = String::with_capacity(32);
            for b in rand_bytes {
                use std::fmt::Write as _;
                let _ = write!(&mut hex, "{b:02x}");
            }
            let candidate = tmp_root.join(format!("ourio-dtmp-{hex}.sock"));
            match UnixListener::bind(&candidate) {
                Ok(listener) => {
                    let guard = SocketFileGuard(candidate);
                    bound = Some((guard, listener));
                    break;
                }
                Err(err)
                    if matches!(err.kind(), ErrorKind::AddrInUse | ErrorKind::AlreadyExists) =>
                {
                    continue;
                }
                Err(err) => {
                    panic!("failed to bind direct /tmp socket {candidate:?}: {err}")
                }
            }
        }
        let (direct_sock, _direct_listener) =
            bound.expect("failed to allocate unique direct /tmp socket after 32 attempts");
        std::fs::set_permissions(&direct_sock.0, std::fs::Permissions::from_mode(0o600)).unwrap();
        let t_direct = UnixSocketTransport::new(direct_sock.0.clone(), Duration::from_secs(1));
        let res = t_direct.call(1, "org.ouro.SecretsBridge1.Discover", json!({}));
        assert!(
            matches!(res, Err(SecretsBridgeError::InsecureSocket { .. })),
            "expected InsecureSocket for direct /tmp socket, got {res:?}"
        );
    }
}

#[test]
fn temp_socket_dir_creates_unique_0700_dirs_with_random_suffix() {
    use std::os::unix::fs::MetadataExt;

    let d1 = TempSocketDir::new("ourio-rand");
    let d2 = TempSocketDir::new("ourio-rand");
    assert_ne!(d1.path(), d2.path());

    for d in [&d1, &d2] {
        let meta = std::fs::symlink_metadata(d.path()).unwrap();
        assert_eq!(meta.mode() & 0o777, 0o700);
        let name = d.path().file_name().unwrap().to_str().unwrap();
        let suffix = name.strip_prefix("ourio-rand-").unwrap();
        assert_eq!(
            suffix.len(),
            32,
            "expected 128-bit (32 hex char) random suffix, got {suffix:?}"
        );
        assert!(
            suffix
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
            "expected lowercase hex suffix, got {suffix:?}"
        );
    }
}
