//! Live stock `/usr/bin/zellij 0.46.1` integration tests for `OurioHostRuntime`
//! `RenderFrame` socket transport (RED-before-GREEN TDD).

use std::fs::{self, DirBuilder};
use std::io::ErrorKind;
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ourio_host::OurioHostRuntime;
use ourio_renderframe::client::ClientConfig;
use ourio_renderframe::frame::{FLAG_CLEAR, FrameEncoder};
use ourio_renderframe::proto::{
    ClientToServerMsg, DEFAULT_MAX_IPC_FRAME_BYTES, ServerToClientMsg, Size,
    decode_client_to_server, encode_server_to_client, read_framed_message,
    write_framed_message,
};
use ourio_renderframe::records::{GeometryRecord, PaneRect, TypedRecord, WireCell};
use ourio_renderframe::resize::IntegrationMode;
use ourio_stack::EffectiveStackMode;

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

fn create_private_temp_dir(prefix: &str) -> Result<PathBuf, Box<dyn std::error::Error>> {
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
            Ok(()) => return Ok(candidate),
            Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(Box::new(err)),
        }
    }
    Err("exhausted attempts creating private temp dir".into())
}

impl TempZellijEnv {
    fn start() -> Result<Self, Box<dyn std::error::Error>> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = create_private_temp_dir("ourio-live-rf")?;
        let socket_dir = root.join("s");
        let cache_dir = root.join("c");
        let data_dir = root.join("d");
        let cfg_dir = root.join("cfg");
        fs::create_dir_all(&socket_dir)?;
        fs::create_dir_all(&cache_dir)?;
        fs::create_dir_all(&data_dir)?;
        fs::create_dir_all(&cfg_dir)?;

        let layout_path = root.join("bare.kdl");
        fs::write(
            &layout_path,
            "layout {\n  tab name=\"tab0\" focus=true {\n    pane command=\"/bin/sh\"\n  }\n}\n",
        )?;

        let config_path = cfg_dir.join("config.kdl");
        fs::write(
            &config_path,
            "simplified_ui true\nshow_release_notes false\nshow_startup_tips false\n",
        )?;

        let session_name = format!("lt{:06}", (nanos % 999_999) as u32);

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
            .spawn()?;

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
        env.session_id = env.wait_for_socket(Duration::from_secs(10))?;
        thread::sleep(Duration::from_millis(500));
        Ok(env)
    }

    fn wait_for_socket(
        &self,
        timeout: Duration,
    ) -> Result<String, Box<dyn std::error::Error>> {
        let deadline = Instant::now() + timeout;
        let dir = self.socket_dir.join("contract_version_1");
        while Instant::now() < deadline {
            if let Ok(entries) = fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    if let Ok(name) = entry.file_name().into_string()
                        && !name.starts_with('.')
                    {
                        return Ok(name);
                    }
                }
            }
            thread::sleep(Duration::from_millis(50));
        }
        Err(format!(
            "timed out waiting for zellij socket inside {}",
            dir.display()
        )
        .into())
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

#[test]
fn plain_mode_connect_live_renderframe_is_strict_noop()
-> Result<(), Box<dyn std::error::Error>> {
    let mut plain = OurioHostRuntime::from_stack_mode(EffectiveStackMode::Plain);
    let wakes = Arc::new(AtomicUsize::new(0));
    let wakes_clone = Arc::clone(&wakes);
    let cfg = ClientConfig::new(
        "/nonexistent/ourio-plain-noop",
        "no-session",
        Size { cols: 80, rows: 24 },
    );
    plain.connect_live_renderframe(
        cfg,
        Arc::new(move || {
            wakes_clone.fetch_add(1, Ordering::Relaxed);
        }),
    )?;
    assert_eq!(plain.drain_live_frames(), 0);
    assert_eq!(wakes.load(Ordering::Relaxed), 0);
    plain.disconnect_live_renderframe();
    Ok(())
}

#[test]
fn live_zellij_transport_connects_wakes_drains_resizes_and_disconnects()
-> Result<(), Box<dyn std::error::Error>> {
    assert!(
        Path::new("/usr/bin/zellij").exists(),
        "/usr/bin/zellij must be installed on the workstation"
    );

    let env = TempZellijEnv::start()?;
    let mut runtime = OurioHostRuntime::from_stack_mode(EffectiveStackMode::FullStack);

    let wakes = Arc::new(AtomicUsize::new(0));
    let wakes_clone = Arc::clone(&wakes);
    let mut cfg = ClientConfig::new(
        &env.socket_dir,
        &env.session_id,
        Size {
            cols: 100,
            rows: 30,
        },
    );
    cfg.write_timeout = Some(Duration::from_secs(5));

    runtime.connect_live_renderframe(
        cfg,
        Arc::new(move || {
            wakes_clone.fetch_add(1, Ordering::Release);
        }),
    )?;

    let deadline = Instant::now() + Duration::from_secs(8);
    let mut total_drained = 0usize;
    while Instant::now() < deadline && total_drained == 0 {
        if wakes.load(Ordering::Acquire) > 0 {
            total_drained += runtime.drain_live_frames();
        }
        if total_drained == 0 {
            thread::sleep(Duration::from_millis(20));
        }
    }
    assert!(
        wakes.load(Ordering::Acquire) >= 1,
        "wake_fn must fire when live RenderFrame arrives"
    );
    assert!(
        total_drained >= 1,
        "drain_live_frames must apply at least one live RenderFrame"
    );

    let draw_list = runtime
        .build_overlay_draw_list(8.0, 16.0, 13.0)
        .ok_or("expected non-None SugarloafDrawList after live RenderFrame")?;
    assert!(
        !draw_list.text_runs.is_empty() || !draw_list.bg_rects.is_empty(),
        "expected non-empty draw list with real cells"
    );

    // Resize smaller than the 80x24 host PTY so Zellij emits a live resized RenderFrame.
    let wakes_before_resize = wakes.load(Ordering::Acquire);
    runtime.on_resize(68, 19);

    let resize_deadline = Instant::now() + Duration::from_secs(8);
    let mut saw_resized_dims = false;
    while Instant::now() < resize_deadline && !saw_resized_dims {
        if wakes.load(Ordering::Acquire) > wakes_before_resize {
            let _ = runtime.drain_live_frames();
            if let Some(rf) = runtime.renderframe() {
                let snap = rf.surface_snapshot();
                if snap.cols() == 68 && snap.rows() == 19 {
                    saw_resized_dims = true;
                    break;
                }
            }
        }
        thread::sleep(Duration::from_millis(20));
    }
    assert!(
        saw_resized_dims,
        "on_resize(68, 19) must update live RenderFrame surface dimensions"
    );

    runtime.disconnect_live_renderframe();
    assert_eq!(runtime.drain_live_frames(), 0);
    Ok(())
}

struct MockSocketServer {
    root: PathBuf,
    socket_dir: PathBuf,
    session_id: String,
    listener: UnixListener,
}

impl MockSocketServer {
    fn bind(prefix: &str) -> Result<Self, Box<dyn std::error::Error>> {
        let root = create_private_temp_dir(prefix)?;
        let socket_dir = root.join("s");
        let contract_dir = socket_dir.join("contract_version_1");
        fs::create_dir_all(&contract_dir)?;
        let session_id = "mock".to_owned();
        let listener = UnixListener::bind(contract_dir.join(&session_id))?;
        Ok(Self {
            root,
            socket_dir,
            session_id,
            listener,
        })
    }

    fn client_config(&self, cols: u32, rows: u32) -> ClientConfig {
        let mut cfg =
            ClientConfig::new(&self.socket_dir, &self.session_id, Size { cols, rows });
        cfg.write_timeout = Some(Duration::from_secs(2));
        cfg
    }
}

impl Drop for MockSocketServer {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn read_client_msg(
    stream: &mut UnixStream,
    buf: &mut Vec<u8>,
) -> Result<ClientToServerMsg, Box<dyn std::error::Error>> {
    read_framed_message(stream, buf, DEFAULT_MAX_IPC_FRAME_BYTES)?;
    Ok(decode_client_to_server(buf)?)
}

fn send_server_msg(
    stream: &mut UnixStream,
    msg: &ServerToClientMsg,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut buf = Vec::new();
    encode_server_to_client(msg, &mut buf);
    write_framed_message(stream, &buf, DEFAULT_MAX_IPC_FRAME_BYTES)?;
    Ok(())
}

fn read_handshake(stream: &mut UnixStream) -> Result<(), Box<dyn std::error::Error>> {
    let mut buf = Vec::new();
    let first = read_client_msg(stream, &mut buf)?;
    assert!(
        matches!(first, ClientToServerMsg::AttachClient { .. }),
        "expected AttachClient, got {first:?}"
    );
    let second = read_client_msg(stream, &mut buf)?;
    assert!(
        matches!(second, ClientToServerMsg::StructuredRenderSupport { .. }),
        "expected StructuredRenderSupport, got {second:?}"
    );
    Ok(())
}

fn wait_for_wakes(wakes: &AtomicUsize, min_wakes: usize, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if wakes.load(Ordering::Acquire) >= min_wakes {
            return true;
        }
        thread::sleep(Duration::from_millis(5));
    }
    wakes.load(Ordering::Acquire) >= min_wakes
}

fn accept_and_handshake(listener: &UnixListener) -> Result<UnixStream, String> {
    let (mut stream, _) = listener.accept().map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(Some(Duration::from_secs(2)))
        .map_err(|e| e.to_string())?;
    read_handshake(&mut stream).map_err(|e| e.to_string())?;
    Ok(stream)
}

fn send_frame(stream: &mut UnixStream, frame: Vec<u8>) -> Result<(), String> {
    send_server_msg(stream, &ServerToClientMsg::RenderFrame { frame })
        .map_err(|e| e.to_string())
}

fn delta_frame(seq: u64, row: u16, ch: char) -> Vec<u8> {
    let mut enc = FrameEncoder::new(80, 24, seq);
    enc.push_row(
        row,
        0,
        &[WireCell {
            ch: ch as u32,
            ..WireCell::BLANK
        }],
    );
    enc.finish()
}

fn connect_runtime(
    cfg: ClientConfig,
) -> Result<(OurioHostRuntime, Arc<AtomicUsize>), Box<dyn std::error::Error>> {
    let mut runtime = OurioHostRuntime::from_stack_mode(EffectiveStackMode::FullStack);
    let wakes = Arc::new(AtomicUsize::new(0));
    let wakes_clone = Arc::clone(&wakes);
    runtime.connect_live_renderframe(
        cfg,
        Arc::new(move || {
            wakes_clone.fetch_add(1, Ordering::Release);
        }),
    )?;
    Ok((runtime, wakes))
}

#[test]
fn backpressure_defers_ack_at_max_queue_and_preserves_all_deltas_and_geometry()
-> Result<(), Box<dyn std::error::Error>> {
    let server = MockSocketServer::bind("ourio-bp")?;
    let cfg = server.client_config(80, 24);
    let (ack4_early_tx, ack4_early_rx) = std::sync::mpsc::channel::<bool>();
    let (ack4_after_drain_tx, ack4_after_drain_rx) = std::sync::mpsc::channel::<u64>();
    let (drain_now_tx, drain_now_rx) = std::sync::mpsc::channel::<()>();

    let server_thread = thread::spawn(move || -> Result<(), String> {
        let mut stream = accept_and_handshake(&server.listener)?;
        let mut rx = Vec::new();

        // Frame 1 (clear + GeometryRecord + row 0 'A')
        let mut f1 = FrameEncoder::new(80, 24, 1);
        f1.set_flags(FLAG_CLEAR);
        f1.push_typed_record(TypedRecord::Geometry(GeometryRecord {
            panes: vec![PaneRect {
                x: 0,
                y: 0,
                cols: 80,
                rows: 24,
                top: 0,
                bottom: 0,
                left: 0,
                right: 0,
                flags: 1,
            }],
        }));
        f1.push_row(
            0,
            0,
            &[WireCell {
                ch: 'A' as u32,
                ..WireCell::BLANK
            }],
        );
        send_frame(&mut stream, f1.finish())?;
        assert_eq!(
            read_client_msg(&mut stream, &mut rx).map_err(|e| e.to_string())?,
            ClientToServerMsg::RenderFrameAck { seq: 1 }
        );

        // Frames 2 & 3 (deltas on rows 1 & 2): below capacity, acked immediately.
        for (seq, row, ch) in [(2u64, 1u16, 'B'), (3, 2, 'C')] {
            send_frame(&mut stream, delta_frame(seq, row, ch))?;
            assert_eq!(
                read_client_msg(&mut stream, &mut rx).map_err(|e| e.to_string())?,
                ClientToServerMsg::RenderFrameAck { seq }
            );
        }

        // Frame 4 (delta row 3 'D'): fills MAX_QUEUED_FRAMES = 4, ack MUST be deferred!
        send_frame(&mut stream, delta_frame(4, 3, 'D'))?;

        stream
            .set_read_timeout(Some(Duration::from_millis(120)))
            .map_err(|e| e.to_string())?;
        let got_early_ack = read_client_msg(&mut stream, &mut rx).is_ok();
        let _ = ack4_early_tx.send(got_early_ack);

        // Signal client to drain, then expect deferred ack(4).
        let _ = drain_now_tx.send(());
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .map_err(|e| e.to_string())?;
        if !got_early_ack {
            let msg = read_client_msg(&mut stream, &mut rx).map_err(|e| e.to_string())?;
            if let ClientToServerMsg::RenderFrameAck { seq } = msg {
                let _ = ack4_after_drain_tx.send(seq);
            }
        }
        Ok(())
    });

    let (mut runtime, wakes) = connect_runtime(cfg)?;
    assert!(wait_for_wakes(&wakes, 4, Duration::from_secs(2)));
    drain_now_rx.recv_timeout(Duration::from_secs(2))?;
    let got_early_ack = ack4_early_rx.recv_timeout(Duration::from_secs(2))?;
    assert!(
        !got_early_ack,
        "ack for frame 4 must be deferred while queue is full at MAX_QUEUED_FRAMES"
    );

    let drained = runtime.drain_live_frames();
    assert_eq!(
        drained, 4,
        "all 4 queued frames must be drained with zero drops"
    );
    let ack4 = ack4_after_drain_rx.recv_timeout(Duration::from_secs(2))?;
    assert_eq!(
        ack4, 4,
        "deferred ack(4) must be flushed by drain_live_frames"
    );

    let rf = runtime.renderframe().ok_or("active renderframe")?;
    let snap = rf.surface_snapshot();
    assert_eq!(
        snap.panes().len(),
        1,
        "GeometryRecord from frame 1 must not be dropped"
    );
    assert_eq!(snap.cell(0, 0).map(|c| c.ch), Some('A'));
    assert_eq!(snap.cell(0, 1).map(|c| c.ch), Some('B'));
    assert_eq!(snap.cell(0, 2).map(|c| c.ch), Some('C'));
    assert_eq!(snap.cell(0, 3).map(|c| c.ch), Some('D'));

    runtime.disconnect_live_renderframe();
    server_thread
        .join()
        .map_err(|_| "server thread panicked")??;
    Ok(())
}

#[test]
fn non_compliant_overflow_without_clear_falls_back_to_side_channel()
-> Result<(), Box<dyn std::error::Error>> {
    let server = MockSocketServer::bind("ourio-ovf")?;
    let cfg = server.client_config(80, 24);

    let server_thread = thread::spawn(move || -> Result<(), String> {
        let mut stream = accept_and_handshake(&server.listener)?;
        for seq in 1u64..=5 {
            let ch = char::from(b'A' + (seq as u8));
            send_frame(&mut stream, delta_frame(seq, 0, ch))?;
        }
        thread::sleep(Duration::from_millis(200));
        Ok(())
    });

    let (mut runtime, wakes) = connect_runtime(cfg)?;
    assert!(wait_for_wakes(&wakes, 5, Duration::from_secs(2)));
    let _ = runtime.drain_live_frames();
    assert_eq!(
        runtime.renderframe().ok_or("active")?.integration_mode(),
        IntegrationMode::SideChannel,
        "overflowing non-clear delta must fall back to SideChannel instead of dropping deltas"
    );
    assert!(!runtime.is_live_transport_connected());

    server_thread
        .join()
        .map_err(|_| "server thread panicked")??;
    Ok(())
}

#[test]
fn two_step_resize_dispatches_second_resize_after_first_settles()
-> Result<(), Box<dyn std::error::Error>> {
    let server = MockSocketServer::bind("ourio-rsz")?;
    let cfg = server.client_config(80, 24);
    let (second_resize_tx, second_resize_rx) = std::sync::mpsc::channel::<Size>();

    let server_thread = thread::spawn(move || -> Result<(), String> {
        let mut stream = accept_and_handshake(&server.listener)?;
        let mut init = FrameEncoder::new(80, 24, 1);
        init.set_flags(FLAG_CLEAR);
        send_frame(&mut stream, init.finish())?;

        let mut rx = Vec::new();
        let mut saw_first_resize = false;
        while !saw_first_resize {
            match read_client_msg(&mut stream, &mut rx).map_err(|e| e.to_string())? {
                ClientToServerMsg::RenderFrameAck { .. } => {}
                ClientToServerMsg::TerminalResize { new_size: Some(sz) } => {
                    assert_eq!(sz, Size { cols: 90, rows: 26 });
                    saw_first_resize = true;
                }
                other => {
                    return Err(format!("unexpected msg before first resize: {other:?}"));
                }
            }
        }

        let mut f90 = FrameEncoder::new(90, 26, 2);
        f90.set_flags(FLAG_CLEAR);
        send_frame(&mut stream, f90.finish())?;

        loop {
            match read_client_msg(&mut stream, &mut rx).map_err(|e| e.to_string())? {
                ClientToServerMsg::RenderFrameAck { .. } => {}
                ClientToServerMsg::TerminalResize { new_size: Some(sz) } => {
                    let _ = second_resize_tx.send(sz);
                    break;
                }
                other => {
                    return Err(format!(
                        "unexpected msg waiting for second resize: {other:?}"
                    ));
                }
            }
        }
        Ok(())
    });

    let (mut runtime, wakes) = connect_runtime(cfg)?;
    assert!(wait_for_wakes(&wakes, 1, Duration::from_secs(2)));
    assert_eq!(runtime.drain_live_frames(), 1);

    runtime.on_resize(90, 26);
    runtime.on_resize(68, 19);

    assert!(wait_for_wakes(&wakes, 2, Duration::from_secs(2)));
    assert_eq!(runtime.drain_live_frames(), 1);

    let dispatched = second_resize_rx
        .recv_timeout(Duration::from_secs(2))
        .map_err(|_| "second resize (68x19) was stranded and never dispatched after 90x26 settled")?;
    assert_eq!(dispatched, Size { cols: 68, rows: 19 });

    runtime.disconnect_live_renderframe();
    server_thread
        .join()
        .map_err(|_| "server thread panicked")??;
    Ok(())
}

#[test]
fn abrupt_peer_eof_falls_back_to_side_channel() -> Result<(), Box<dyn std::error::Error>>
{
    let server = MockSocketServer::bind("ourio-eof")?;
    let cfg = server.client_config(80, 24);

    let server_thread = thread::spawn(move || -> Result<(), String> {
        let mut stream = accept_and_handshake(&server.listener)?;
        let mut f1 = FrameEncoder::new(80, 24, 1);
        f1.set_flags(FLAG_CLEAR);
        send_frame(&mut stream, f1.finish())?;
        let mut rx = Vec::new();
        let _ = read_client_msg(&mut stream, &mut rx);
        drop(stream);
        Ok(())
    });

    let (mut runtime, wakes) = connect_runtime(cfg)?;
    assert!(wait_for_wakes(&wakes, 2, Duration::from_secs(2)));
    assert!(
        !runtime.is_live_transport_connected(),
        "running must be false before wake_fn fires on abrupt EOF"
    );
    let _ = runtime.drain_live_frames();
    assert_eq!(
        runtime.renderframe().ok_or("active")?.integration_mode(),
        IntegrationMode::SideChannel
    );
    assert!(!runtime.is_live_transport_connected());

    server_thread
        .join()
        .map_err(|_| "server thread panicked")??;
    Ok(())
}

#[test]
fn malformed_frame_bytes_fall_back_to_side_channel()
-> Result<(), Box<dyn std::error::Error>> {
    let server = MockSocketServer::bind("ourio-bad")?;
    let cfg = server.client_config(80, 24);

    let server_thread = thread::spawn(move || -> Result<(), String> {
        let mut stream = accept_and_handshake(&server.listener)?;
        send_frame(&mut stream, vec![0xFF, 0x00, 0x01])?;
        thread::sleep(Duration::from_millis(100));
        Ok(())
    });

    let (mut runtime, wakes) = connect_runtime(cfg)?;
    assert!(wait_for_wakes(&wakes, 1, Duration::from_secs(2)));
    assert!(
        !runtime.is_live_transport_connected(),
        "running must be false before wake_fn fires on malformed frame"
    );
    let _ = runtime.drain_live_frames();
    assert_eq!(
        runtime.renderframe().ok_or("active")?.integration_mode(),
        IntegrationMode::SideChannel
    );
    assert!(!runtime.is_live_transport_connected());

    server_thread
        .join()
        .map_err(|_| "server thread panicked")??;
    Ok(())
}
