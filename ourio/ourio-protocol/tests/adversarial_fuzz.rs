//! Deterministic adversarial corpus and seeded pseudo-random fuzz tests for `ourio-protocol`.

use ourio_protocol::{
    KittyTransmissionMedium, Osc52Action, ProtocolCapabilities, ProtocolGate, TrustPolicy,
};

struct XorShift64(u64);

impl XorShift64 {
    const fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn next_byte(&mut self) -> u8 {
        (self.next_u64() & 0xff) as u8
    }

    fn next_range(&mut self, max_exclusive: usize) -> usize {
        if max_exclusive == 0 {
            return 0;
        }
        (self.next_u64() as usize) % max_exclusive
    }
}

fn adversarial_corpus() -> Vec<Vec<u8>> {
    vec![
        b"".to_vec(),
        b"\x00".to_vec(),
        b"\x1b]7;file:///etc/passwd\x07".to_vec(),
        b"file://".to_vec(),
        b"file:///".to_vec(),
        b"file:///a/../b".to_vec(),
        b"file:///a/%2e%2e/b".to_vec(),
        b"file:///a/%00/b".to_vec(),
        b"file://localhost/%ff%fe".to_vec(),
        b"file://attacker.tld/tmp".to_vec(),
        b"c;?".to_vec(),
        b"p;?".to_vec(),
        b";?".to_vec(),
        b"c;====".to_vec(),
        b"c;aGVs\x00bG8=".to_vec(),
        b"D;99999999999999999999999999".to_vec(),
        b"D;-99999999999999999999999999".to_vec(),
        b"A;k=\x1b[2J".to_vec(),
        b"state=running;progress=255".to_vec(),
        b"state=running;label=\x07bell".to_vec(),
        b"Ga=t,t=f;/ZXRjL3Bhc3N3ZA==".to_vec(),
        b"Ga=t,t=t;/dG1wL2ZpbGU=".to_vec(),
        b"Ga=t,t=s;c2ht".to_vec(),
        b"Ga=t,s=4294967295,v=4294967295;AAAA".to_vec(),
        b"G;".to_vec(),
        b"G====".to_vec(),
        vec![b'A'; 100_000],
        vec![0xff; 8192],
    ]
}

#[test]
fn adversarial_corpus_never_panics_and_preserves_security_invariants() {
    let mut gate = ProtocolGate::from_policy(TrustPolicy::default());
    for payload in adversarial_corpus() {
        check_all_invariants(&mut gate, &payload);
    }
}

#[test]
fn seeded_fuzz_4000_inputs_never_panic_and_preserve_invariants() {
    let mut rng = XorShift64::new(0x0000_5eed_cafe_babe);
    let mut caps = ProtocolCapabilities::default();
    // Keep tight caps so oversized cases are frequently hit too.
    caps.limits.osc7_max_bytes = 256;
    caps.limits.osc52_max_encoded_bytes = 512;
    caps.limits.osc52_max_decoded_bytes = 256;
    caps.limits.kitty_max_payload_bytes = 512;
    caps.limits.kitty_max_images = 32;

    let mut gate = ProtocolGate::from_policy(TrustPolicy::new(caps));

    let prefixes: &[&[u8]] = &[
        b"",
        b"file://",
        b"file://localhost/",
        b"file:///tmp/",
        b"c;",
        b"cp;",
        b"A;",
        b"D;",
        b"state=",
        b"progress=",
        b"label=",
        b"Ga=t,t=d,",
        b"Ga=t,t=f,",
        b"Ga=t,t=t,",
        b"Ga=t,t=s,",
    ];

    for i in 0..4000 {
        let prefix = prefixes[rng.next_range(prefixes.len())];
        let extra_len = if i % 20 == 0 {
            rng.next_range(1024)
        } else {
            rng.next_range(96)
        };
        let mut buf = Vec::with_capacity(prefix.len() + extra_len);
        buf.extend_from_slice(prefix);
        for _ in 0..extra_len {
            let b = match rng.next_range(6) {
                0 => rng.next_byte(),
                1 => b"%;=/,.?-+0123456789abcdefABCDEF"[rng.next_range(31)],
                2 => b"\x00\x07\x1b\x7f\r\n"[rng.next_range(6)],
                _ => b' ' + (rng.next_byte() % 95),
            };
            buf.push(b);
        }
        check_all_invariants(&mut gate, &buf);
    }
}

fn check_all_invariants(gate: &mut ProtocolGate, payload: &[u8]) {
    if let Ok(cwd) = gate.validate_osc7(payload) {
        let s = cwd.as_path().to_str().expect("validated cwd must be UTF-8");
        assert!(s.starts_with('/'));
        assert!(!s.contains('\0'));
        assert!(!s.chars().any(char::is_control));
        assert!(
            !cwd.as_path()
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        );
    }

    if let Ok(action) = gate.validate_osc52(payload) {
        assert!(
            !matches!(action, Osc52Action::Read { .. }),
            "osc52_read is false in default policy, must never return Read"
        );
    }

    let _ = gate.validate_osc133(payload);

    if let Ok(act) = gate.validate_osc7501(payload) {
        if let Some(p) = act.progress {
            assert!(p <= 100);
        }
        if let Some(label) = act.label {
            assert!(!label.chars().any(char::is_control));
        }
    }

    if let Ok(cmd) = gate.validate_kitty_graphics(payload) {
        assert_eq!(
            cmd.medium,
            KittyTransmissionMedium::Direct,
            "file/temp/shm transfer must never be accepted under default policy"
        );
        gate.release_kitty_image();
    }

    let _ = gate.validate_dcs(payload);
    let _ = gate.validate_csi(payload);
}
