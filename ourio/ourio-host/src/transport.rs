//! Event-driven live `RenderFrame` Unix socket transport for `ourio-host`.
//!
//! Spawns a single blocking reader thread ONLY when [`RenderFrameTransportHandle::connect`]
//! is explicitly invoked. Zero threads are spawned in `--plain` mode or when idle.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use ourio_renderframe::client::{ClientConfig, RenderFrameClient, RenderFrameWriter};
use ourio_renderframe::error::IpcError;
use ourio_renderframe::frame::decode_frame;
use ourio_renderframe::proto::{ServerToClientMsg, Size};

/// Maximum number of raw `RenderFrame` payloads retained in the bounded UI queue.
///
/// When the queue reaches capacity, the reader thread defers `RenderFrameAck`
/// until the UI drains the queue so Zellij's `MAX_UNACKED_FRAMES = 1` pacing
/// coalesces updates server-side without dropping stateful deltas.
pub const MAX_QUEUED_FRAMES: usize = 4;

struct FrameQueue {
    frames: VecDeque<Vec<u8>>,
    deferred_ack_seq: Option<u64>,
}

struct SharedTransportState {
    queue: Mutex<FrameQueue>,
    last_error: Mutex<Option<String>>,
    running: AtomicBool,
    shutdown_requested: AtomicBool,
}

/// Live blocking-reader handle wrapping [`RenderFrameClient`] over a Unix socket.
///
/// Dropping the handle cleanly sends `ClientExited`, shuts down the socket, and
/// joins the reader thread with zero polling.
pub struct RenderFrameTransportHandle {
    writer: Arc<Mutex<RenderFrameWriter>>,
    shared: Arc<SharedTransportState>,
    reader_thread: Option<JoinHandle<()>>,
}

impl RenderFrameTransportHandle {
    /// Connect to a live Zellij `contract_version_1` session socket and start
    /// the event-driven reader thread.
    ///
    /// `wake_fn` is invoked after each incoming `RenderFrame` (or disconnect /
    /// protocol error) so the frontend event loop wakes up with zero polling.
    ///
    /// # Errors
    ///
    /// Returns [`IpcError`] if connecting, cloning the socket writer, or
    /// spawning the reader thread fails.
    pub fn connect(
        config: &ClientConfig,
        wake_fn: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<Self, IpcError> {
        let client = RenderFrameClient::connect(config)?;
        let writer = Arc::new(Mutex::new(client.try_clone_writer()?));
        let shared = Arc::new(SharedTransportState {
            queue: Mutex::new(FrameQueue {
                frames: VecDeque::with_capacity(MAX_QUEUED_FRAMES),
                deferred_ack_seq: None,
            }),
            last_error: Mutex::new(None),
            running: AtomicBool::new(true),
            shutdown_requested: AtomicBool::new(false),
        });

        let reader_writer = Arc::clone(&writer);
        let reader_shared = Arc::clone(&shared);
        let reader_thread = thread::Builder::new()
            .name("ourio-renderframe-rx".to_owned())
            .spawn(move || {
                run_reader_loop(client, reader_writer, reader_shared, wake_fn);
            })
            .map_err(IpcError::Io)?;

        Ok(Self {
            writer,
            shared,
            reader_thread: Some(reader_thread),
        })
    }

    /// Return `true` while the reader thread is still active.
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.shared.running.load(Ordering::Acquire)
    }

    /// Drain all currently queued raw `RenderFrame` payloads in FIFO order and
    /// flush any deferred backpressure `RenderFrameAck`.
    #[must_use]
    pub fn drain_frames(&self) -> Vec<Vec<u8>> {
        let (frames, deferred_ack) = {
            let Ok(mut guard) = self.shared.queue.lock() else {
                return Vec::new();
            };
            let frames = guard.frames.drain(..).collect();
            let deferred_ack = guard.deferred_ack_seq.take();
            (frames, deferred_ack)
        };
        if let Some(seq) = deferred_ack {
            let ack_res = match self.writer.lock() {
                Ok(mut w) => w.send_ack(seq),
                Err(_) => Err(IpcError::Closed("writer lock poisoned".to_owned())),
            };
            if let Err(err) = ack_res
                && !self.shared.shutdown_requested.load(Ordering::Acquire)
            {
                record_error(
                    &self.shared,
                    format!("deferred renderframe ack failed: {err}"),
                );
            }
        }
        frames
    }

    /// Take any recorded transport or protocol error reported by the reader thread.
    #[must_use]
    pub fn take_error(&self) -> Option<String> {
        let Ok(mut guard) = self.shared.last_error.lock() else {
            return None;
        };
        guard.take()
    }

    /// Send a coalesced `TerminalResize` message over the live Unix socket.
    ///
    /// # Errors
    ///
    /// Returns [`IpcError`] if the writer lock is poisoned or socket write fails.
    pub fn send_resize(&self, size: Size) -> Result<(), IpcError> {
        let mut guard = self.writer.lock().map_err(|_| {
            IpcError::Closed("transport writer mutex poisoned".to_owned())
        })?;
        guard.send_resize(size)
    }

    /// Cleanly detach from the server, shut down the socket, and join the reader thread.
    ///
    /// Safe to call multiple times; subsequent calls are no-ops.
    pub fn disconnect(&mut self) {
        self.shared
            .shutdown_requested
            .store(true, Ordering::Release);
        if let Ok(mut guard) = self.writer.lock() {
            let _ = guard.detach_and_shutdown();
        }
        if let Some(join) = self.reader_thread.take() {
            let _ = join.join();
        }
        self.shared.running.store(false, Ordering::Release);
    }
}

impl Drop for RenderFrameTransportHandle {
    fn drop(&mut self) {
        self.disconnect();
    }
}

fn run_reader_loop(
    mut client: RenderFrameClient,
    writer: Arc<Mutex<RenderFrameWriter>>,
    shared: Arc<SharedTransportState>,
    wake_fn: Arc<dyn Fn() + Send + Sync>,
) {
    loop {
        if shared.shutdown_requested.load(Ordering::Acquire) {
            break;
        }
        match client.recv_message() {
            Ok(ServerToClientMsg::RenderFrame { frame }) => {
                let (seq, is_clear) = match decode_frame(&frame) {
                    Ok(decoded) => (decoded.header.seq, decoded.header.clear()),
                    Err(err) => {
                        record_error(
                            &shared,
                            format!("renderframe decode failed: {err}"),
                        );
                        shared.running.store(false, Ordering::Release);
                        wake_fn();
                        break;
                    }
                };

                let ack_now = match enqueue_frame(&shared.queue, frame, seq, is_clear) {
                    Ok(ack_now) => ack_now,
                    Err(detail) => {
                        record_error(&shared, detail);
                        shared.running.store(false, Ordering::Release);
                        wake_fn();
                        break;
                    }
                };

                if ack_now {
                    // Ack promptly while below queue capacity so Zellij's 1-in-flight pacing flows.
                    let ack_result = match writer.lock() {
                        Ok(mut w) => w.send_ack(seq),
                        Err(_) => {
                            Err(IpcError::Closed("writer lock poisoned".to_owned()))
                        }
                    };
                    if let Err(err) = ack_result {
                        if !shared.shutdown_requested.load(Ordering::Acquire) {
                            record_error(
                                &shared,
                                format!("renderframe ack failed: {err}"),
                            );
                            shared.running.store(false, Ordering::Release);
                            wake_fn();
                        }
                        break;
                    }
                }

                wake_fn();
            }
            Ok(ServerToClientMsg::Exit { exit_reason, .. }) => {
                tracing::debug!(?exit_reason, "live RenderFrame server exited cleanly");
                shared.running.store(false, Ordering::Release);
                wake_fn();
                break;
            }
            Ok(_) => {}
            Err(err) => {
                if !shared.shutdown_requested.load(Ordering::Acquire) {
                    tracing::warn!(%err, "live RenderFrame socket read failed");
                    record_error(&shared, format!("socket read failed: {err}"));
                    shared.running.store(false, Ordering::Release);
                    wake_fn();
                }
                break;
            }
        }
    }
    shared.running.store(false, Ordering::Release);
}

/// Push a validated frame into the bounded queue without ever dropping stateful
/// deltas. Returns `Ok(true)` if the caller should send `RenderFrameAck { seq }`
/// immediately, `Ok(false)` if the ack was deferred until `drain_frames()`, or
/// `Err(detail)` if a non-compliant peer overflowed the queue with a non-clear frame.
fn enqueue_frame(
    queue: &Mutex<FrameQueue>,
    frame: Vec<u8>,
    seq: u64,
    is_clear: bool,
) -> Result<bool, String> {
    let mut guard = queue
        .lock()
        .map_err(|_| "renderframe queue mutex poisoned".to_owned())?;
    if guard.frames.len() < MAX_QUEUED_FRAMES {
        guard.frames.push_back(frame);
        if guard.frames.len() < MAX_QUEUED_FRAMES {
            Ok(true)
        } else {
            guard.deferred_ack_seq = Some(seq);
            Ok(false)
        }
    } else if is_clear {
        // Full-clear keyframe resets surface state cleanly without depending on prior deltas.
        guard.frames.clear();
        guard.frames.push_back(frame);
        if guard.frames.len() < MAX_QUEUED_FRAMES {
            guard.deferred_ack_seq = None;
            Ok(true)
        } else {
            guard.deferred_ack_seq = Some(seq);
            Ok(false)
        }
    } else {
        Err(format!(
            "renderframe queue overflow (len >= {MAX_QUEUED_FRAMES}) on non-clear delta seq={seq}"
        ))
    }
}

fn record_error(shared: &SharedTransportState, detail: String) {
    if let Ok(mut guard) = shared.last_error.lock() {
        *guard = Some(detail);
    }
}
