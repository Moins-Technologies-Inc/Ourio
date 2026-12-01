//! Live end-to-end integration test against stock `/usr/bin/zellij` `0.46.1`.

use std::fs::{self, DirBuilder};
use std::io::ErrorKind;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ourio_renderframe::client::{ClientConfig, RenderFrameClient};
use ourio_renderframe::mirror::{MirrorConfig, PaneMirrorClient};
use ourio_renderframe::proto::{
    PaneId, PaneMirrorSourceMessage, ServerToClientMsg, Size,
};
use ourio_renderframe::surface::RenderSurface;

struct TempZellijEnv {
    root: PathBuf,
    socket_dir: PathBuf,
    cache_dir: PathBuf,
    data_dir: PathBuf,
    cfg_dir: PathBuf,
    session_name: String,
    session_id: String,
    host_child: Option<Child>,
}

fn create_private_temp_dir(prefix: &str) -> PathBuf {
    let pid = std::process::id();
    for attempt in 0u64..128 {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let candidate = PathBuf::from(format!(
            "/tmp/{prefix}-{pid}-{}-{attempt}",
            nanos % 1_000_000
        ));
        let mut builder = DirBuilder::new();
        builder.mode(0o700);
        match builder.create(&candidate) {
            Ok(()) => return candidate,
            Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
            Err(err) => panic!("create temp dir {}: {err}", candidate.display()),
        }
    }
    panic!("exhausted attempts creating private temp dir");
}

impl TempZellijEnv {
    fn start() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = create_private_temp_dir("zj-rf25");
        let socket_dir = root.join("s");
        let cache_dir = root.join("c");
        let data_dir = root.join("d");
        let cfg_dir = root.join("cfg");
        fs::create_dir_all(&socket_dir).expect("create socket_dir");
        fs::create_dir_all(&cache_dir).expect("create cache_dir");
        fs::create_dir_all(&data_dir).expect("create data_dir");
        fs::create_dir_all(&cfg_dir).expect("create cfg_dir");

        let layout_path = root.join("bare.kdl");
        fs::write(
            &layout_path,
            "layout {\n  tab name=\"tab0\" focus=true {\n    pane command=\"/bin/sh\"\n  }\n  tab name=\"tab1\" {\n    pane command=\"/bin/sh\"\n  }\n}\n",
        )
        .expect("write layout");

        let config_path = cfg_dir.join("config.kdl");
        fs::write(
            &config_path,
            "simplified_ui true\nshow_release_notes false\nshow_startup_tips false\n",
        )
        .expect("write config");

        let session_name = format!("rf25{:06}", (nanos % 999_999) as u32);

        // Spawn an isolated host PTY (80x24) running zellij so both tab0 and tab1 boot.
        let py_script = r#"
import fcntl, os, pty, select, struct, subprocess, sys, termios
m, s = pty.openpty()
fcntl.ioctl(s, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))
p = subprocess.Popen(sys.argv[1:], stdin=s, stdout=s, stderr=s, close_fds=True)
os.close(s)
try:
    while p.poll() is None:
        r, _, _ = select.select([m], [], [], 0.2)
        if r:
            try:
                os.read(m, 4096)
            except OSError:
                break
finally:
    try:
        os.close(m)
    except OSError:
        pass
"#;
        let child = Command::new("python3")
            .arg("-c")
            .arg(py_script)
            .arg("/usr/bin/zellij")
            .arg("--config")
            .arg(&config_path)
            .arg("--new-session-with-layout")
            .arg(&layout_path)
            .arg("--session")
            .arg(&session_name)
            .env("ZELLIJ_SOCKET_DIR", &socket_dir)
            .env("XDG_CACHE_HOME", &cache_dir)
            .env("XDG_DATA_HOME", &data_dir)
            .env("XDG_CONFIG_HOME", &cfg_dir)
            .env("TERM", "xterm-256color")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn zellij host");

        let mut env = Self {
            root,
            socket_dir,
            cache_dir,
            data_dir,
            cfg_dir,
            session_name,
            session_id: String::new(),
            host_child: Some(child),
        };
        env.session_id = env.wait_for_socket(Duration::from_secs(10));
        // Give shells in both tabs a moment to spawn
        thread::sleep(Duration::from_millis(600));
        env
    }

    fn contract_dir(&self) -> PathBuf {
        self.socket_dir.join("contract_version_1")
    }

    fn wait_for_socket(&self, timeout: Duration) -> String {
        let deadline = Instant::now() + timeout;
        let dir = self.contract_dir();
        while Instant::now() < deadline {
            if let Ok(entries) = fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    if let Ok(name) = entry.file_name().into_string()
                        && !name.starts_with('.')
                    {
                        return name;
                    }
                }
            }
            thread::sleep(Duration::from_millis(50));
        }
        panic!(
            "timed out waiting for zellij socket inside {}",
            dir.display()
        );
    }
}

impl Drop for TempZellijEnv {
    fn drop(&mut self) {
        let _ = Command::new("/usr/bin/zellij")
            .arg("kill-session")
            .arg(&self.session_name)
            .env("ZELLIJ_SOCKET_DIR", &self.socket_dir)
            .env("XDG_CACHE_HOME", &self.cache_dir)
            .env("XDG_DATA_HOME", &self.data_dir)
            .env("XDG_CONFIG_HOME", &self.cfg_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if let Some(mut child) = self.host_child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn snapshot_contains_text(surface: &RenderSurface, needle: &str) -> bool {
    let snap = surface.snapshot();
    for y in 0..snap.rows() {
        let mut line = String::with_capacity(usize::from(snap.cols()));
        for x in 0..snap.cols() {
            if let Some(cell) = snap.cell(x, y) {
                if let Some(cluster) = &cell.cluster {
                    line.push_str(cluster);
                } else {
                    line.push(cell.ch);
                }
            }
        }
        if line.contains(needle) {
            return true;
        }
    }
    false
}

#[test]
fn live_zellij_renderframe_and_pane_mirror_end_to_end() {
    assert!(
        Path::new("/usr/bin/zellij").exists(),
        "/usr/bin/zellij must be installed on the workstation"
    );

    let env = TempZellijEnv::start();

    // 1. Direct contract_version_1 RenderFrameClient
    let mut cfg = ClientConfig::new(
        &env.socket_dir,
        &env.session_id,
        Size {
            cols: 120,
            rows: 40,
        },
    );
    cfg.read_timeout = Some(Duration::from_secs(5));
    cfg.write_timeout = Some(Duration::from_secs(5));
    cfg.kitty_graphics = true;
    cfg.sixel_support = true;

    let mut client = RenderFrameClient::connect(&cfg).expect("connect RenderFrameClient");
    let mut surface = RenderSurface::new(120, 40);

    let mut received_frames = 0usize;
    let deadline = Instant::now() + Duration::from_secs(8);
    while received_frames == 0 && Instant::now() < deadline {
        match client.recv_message().expect("recv_message") {
            ServerToClientMsg::RenderFrame { frame } => {
                let decoded = ourio_renderframe::frame::decode_frame(&frame)
                    .expect("decode live RenderFrame");
                assert!(
                    (ourio_renderframe::frame::OLDEST_WIRE_VERSION
                        ..=ourio_renderframe::frame::WIRE_VERSION)
                        .contains(&decoded.header.version)
                );
                surface.apply(&decoded).expect("apply live RenderFrame");
                client.send_ack(decoded.header.seq).expect("send_ack");
                surface.ack_frame(decoded.header.seq);
                received_frames += 1;
            }
            ServerToClientMsg::Exit { .. } => panic!("unexpected Exit during live test"),
            _ => {}
        }
    }
    assert!(
        received_frames >= 1,
        "must receive at least one live RenderFrame"
    );

    // 2. Exercise send_resize (smaller than the 80x24 host PTY so min(clients) actually shrinks)
    client
        .send_resize(Size { cols: 70, rows: 20 })
        .expect("send_resize");
    let resize_deadline = Instant::now() + Duration::from_secs(5);
    let mut saw_post_resize_frame = false;
    while Instant::now() < resize_deadline {
        match client.recv_message().expect("recv_message after resize") {
            ServerToClientMsg::RenderFrame { frame } => {
                let decoded = ourio_renderframe::frame::decode_frame(&frame)
                    .expect("decode post-resize RenderFrame");
                surface.apply(&decoded).expect("apply post-resize frame");
                client.send_ack(decoded.header.seq).expect("send_ack");
                surface.ack_frame(decoded.header.seq);
                saw_post_resize_frame = true;
                break;
            }
            ServerToClientMsg::Exit { .. } => panic!("unexpected Exit after resize"),
            _ => {}
        }
    }
    assert!(
        saw_post_resize_frame,
        "must receive a RenderFrame after send_resize"
    );

    // 3. Dedicated PaneMirrorClient targeting unfocused tab1 pane (Terminal(1))
    let mut mirror_cfg = MirrorConfig::new(
        &env.socket_dir,
        &env.session_id,
        PaneId::Terminal(1),
        Size { cols: 80, rows: 24 },
    );
    mirror_cfg.read_timeout = Some(Duration::from_secs(5));
    mirror_cfg.write_timeout = Some(Duration::from_secs(5));

    let mut mirror =
        PaneMirrorClient::connect(&mirror_cfg).expect("connect PaneMirrorClient");
    let mut mirror_surface = RenderSurface::new(80, 24);

    let mut got_attached = false;
    let mut got_initial_frame = false;
    let mirror_deadline = Instant::now() + Duration::from_secs(8);
    while !(got_attached && got_initial_frame) && Instant::now() < mirror_deadline {
        match mirror.recv_message().expect("mirror recv_message") {
            PaneMirrorSourceMessage::Attached { version, .. } => {
                assert_eq!(version, ourio_renderframe::mirror::PANE_MIRROR_VERSION);
                got_attached = true;
            }
            PaneMirrorSourceMessage::Frame { frame, .. } => {
                let decoded = ourio_renderframe::frame::decode_frame(&frame)
                    .expect("decode live mirror RenderFrame");
                mirror_surface.apply(&decoded).expect("apply mirror frame");
                mirror
                    .send_ack(decoded.header.seq)
                    .expect("mirror send_ack");
                mirror_surface.ack_frame(decoded.header.seq);
                got_initial_frame = true;
            }
            PaneMirrorSourceMessage::Closed { reason, detail } => {
                panic!("mirror closed unexpectedly: {reason:?} ({detail})");
            }
            PaneMirrorSourceMessage::PinState { .. }
            | PaneMirrorSourceMessage::Unknown { .. } => {}
        }
    }
    assert!(got_attached, "must receive MirrorAttached");
    assert!(
        got_initial_frame,
        "must receive initial off-screen MirrorFrame"
    );

    // Send interactive input to off-screen tab1 pane and verify output arrives in MirrorFrame
    mirror
        .send_bytes(b"echo OFFSCREEN_RF25_OK\r")
        .expect("mirror send_bytes");

    let mut saw_output = false;
    let input_deadline = Instant::now() + Duration::from_secs(8);
    while !saw_output && Instant::now() < input_deadline {
        match mirror.recv_message().expect("mirror recv after input") {
            PaneMirrorSourceMessage::Frame { frame, .. } => {
                let decoded = ourio_renderframe::frame::decode_frame(&frame)
                    .expect("decode mirror input frame");
                mirror_surface
                    .apply(&decoded)
                    .expect("apply mirror input frame");
                mirror.send_ack(decoded.header.seq).expect("mirror ack");
                mirror_surface.ack_frame(decoded.header.seq);
                if snapshot_contains_text(&mirror_surface, "OFFSCREEN_RF25_OK") {
                    saw_output = true;
                }
            }
            PaneMirrorSourceMessage::Closed { reason, detail } => {
                panic!("mirror closed during input: {reason:?} ({detail})");
            }
            _ => {}
        }
    }
    assert!(
        saw_output,
        "off-screen tab1 pane must echo OFFSCREEN_RF25_OK via PaneMirror"
    );

    mirror.detach().expect("mirror detach");
    client.detach().expect("client detach");
}

#[test]
fn live_zellij_needs_ack_pacing_avoids_watchdog_stalls() {
    assert!(
        Path::new("/usr/bin/zellij").exists(),
        "/usr/bin/zellij must be installed on the workstation"
    );

    let env = TempZellijEnv::start();

    let mut cfg = ClientConfig::new(
        &env.socket_dir,
        &env.session_id,
        Size { cols: 80, rows: 24 },
    );
    cfg.read_timeout = Some(Duration::from_secs(3));
    cfg.write_timeout = Some(Duration::from_secs(3));

    let mut client = RenderFrameClient::connect(&cfg).expect("connect RenderFrameClient");
    let mut surface = RenderSurface::new(80, 24);

    // Wait for initial RenderFrame and gate ack strictly on surface.needs_ack()
    let init_deadline = Instant::now() + Duration::from_secs(5);
    let mut got_initial = false;
    while !got_initial && Instant::now() < init_deadline {
        match client.recv_message().expect("recv initial") {
            ServerToClientMsg::RenderFrame { frame } => {
                let decoded = ourio_renderframe::frame::decode_frame(&frame)
                    .expect("decode initial frame");
                surface.apply(&decoded).expect("apply initial frame");
                if surface.needs_ack()
                    && let Some(seq) = surface.pending_ack_seq()
                {
                    client.send_ack(seq).expect("send_ack");
                    surface.ack_frame(seq);
                }
                got_initial = true;
            }
            ServerToClientMsg::Exit { .. } => panic!("unexpected Exit"),
            _ => {}
        }
    }
    assert!(got_initial, "must receive initial RenderFrame");

    // Attach mirror to focused tab0 pane (Terminal(0)) to inject rapid non-resize shell output
    let mut mirror_cfg = MirrorConfig::new(
        &env.socket_dir,
        &env.session_id,
        PaneId::Terminal(0),
        Size { cols: 80, rows: 24 },
    );
    mirror_cfg.read_timeout = Some(Duration::from_secs(3));
    mirror_cfg.write_timeout = Some(Duration::from_secs(3));
    let mut mirror =
        PaneMirrorClient::connect(&mirror_cfg).expect("connect mirror for tab0");
    let attach_deadline = Instant::now() + Duration::from_secs(5);
    let mut mirror_attached = false;
    while !mirror_attached && Instant::now() < attach_deadline {
        match mirror.recv_message().expect("mirror recv attach") {
            PaneMirrorSourceMessage::Attached { .. } => mirror_attached = true,
            PaneMirrorSourceMessage::Closed { reason, detail } => {
                panic!("tab0 mirror closed: {reason:?} ({detail})");
            }
            _ => {}
        }
    }
    assert!(
        mirror_attached,
        "tab0 mirror must attach before sending input"
    );

    // Drive 4 rapid non-resize outputs and verify each arrives in < 250 ms
    for step in 1..=4u32 {
        let marker = format!("PACE_STEP_{step}_OK");
        let cmd = format!("echo {marker}\r");
        let sent_at = Instant::now();
        mirror.send_bytes(cmd.as_bytes()).expect("send shell echo");

        let mut saw_marker = false;
        let step_deadline = sent_at + Duration::from_secs(3);
        while !saw_marker && Instant::now() < step_deadline {
            match client.recv_message() {
                Ok(ServerToClientMsg::RenderFrame { frame }) => {
                    let decoded = ourio_renderframe::frame::decode_frame(&frame)
                        .expect("decode rapid frame");
                    surface.apply(&decoded).expect("apply rapid frame");
                    if surface.needs_ack()
                        && let Some(seq) = surface.pending_ack_seq()
                    {
                        client.send_ack(seq).expect("send_ack");
                        surface.ack_frame(seq);
                    }
                    if snapshot_contains_text(&surface, &marker) {
                        let elapsed = sent_at.elapsed();
                        assert!(
                            elapsed < Duration::from_millis(250),
                            "step {step} stalled for {elapsed:?} (>= 250ms watchdog stall)"
                        );
                        saw_marker = true;
                    }
                }
                Ok(ServerToClientMsg::Exit { .. }) => panic!("unexpected Exit"),
                Ok(_) => {}
                Err(err) => {
                    let snap = surface.snapshot();
                    let mut lines = Vec::new();
                    for y in 0..snap.rows() {
                        let mut line = String::new();
                        for x in 0..snap.cols() {
                            if let Some(c) = snap.cell(x, y) {
                                line.push(c.ch);
                            }
                        }
                        let trimmed = line.trim_end();
                        if !trimmed.is_empty() {
                            lines.push(format!("{y}: {trimmed}"));
                        }
                    }
                    panic!(
                        "step {step} recv failed after {:?}: {err}; last_seq={:?}, unacked={}, lines={lines:?}",
                        sent_at.elapsed(),
                        surface.last_seq(),
                        surface.unacked_frames()
                    );
                }
            }
        }
        assert!(saw_marker, "never observed marker {marker}");
    }

    mirror.detach().expect("mirror detach");
    client.detach().expect("client detach");
}
