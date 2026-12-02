//! Synchronous direct `contract_version_1` `RenderFrame` IPC client over Unix domain sockets.
//!
//! # Example
//!
//! ```
//! use std::path::Path;
//! use ourio_renderframe::client::resolve_session_socket_path;
//!
//! let path = resolve_session_socket_path(Path::new("/tmp/zj"), "abc123").unwrap();
//! assert!(path.ends_with("contract_version_1/abc123"));
//! ```

use std::net::Shutdown;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::error::IpcError;
use crate::proto::{
    CliAssets, ClientToServerMsg, DEFAULT_MAX_IPC_FRAME_BYTES, ServerToClientMsg, Size,
    decode_server_to_client, encode_client_to_server, read_framed_message,
    write_framed_message,
};

/// Zellij IPC client-server contract version (`contract_version_1`).
pub const CONTRACT_VERSION: u32 = 1;

/// Maximum Linux `sockaddr_un::sun_path` byte length (excluding NUL terminator).
pub const MAX_UNIX_SUN_PATH_BYTES: usize = 107;

/// Connection and capability options for [`RenderFrameClient`].
#[derive(Debug, Clone)]
pub struct ClientConfig {
    /// Root `ZELLIJ_SOCKET_DIR` containing `contract_version_1/<session_id>`.
    pub socket_dir: PathBuf,
    /// Target Zellij session ID/name.
    pub session_id: String,
    /// Initial viewport dimensions advertised in `AttachClient`.
    pub initial_size: Size,
    /// Advertise `ShiftRecord` row-shift support in `StructuredRenderSupport`.
    pub row_shifts: bool,
    /// Advertise Kitty graphics support (`local_media = true`).
    pub kitty_graphics: bool,
    /// Advertise Sixel graphics support.
    pub sixel_support: bool,
    /// Advertise Kitty zlib compression support.
    pub kitty_zlib: bool,
    /// Maximum accepted IPC message payload length in bytes.
    pub max_ipc_frame_bytes: usize,
    /// Optional socket read timeout.
    pub read_timeout: Option<Duration>,
    /// Optional socket write timeout.
    pub write_timeout: Option<Duration>,
}

impl ClientConfig {
    /// Create a default configuration for connecting to `session_id` under `socket_dir`.
    pub fn new(
        socket_dir: impl Into<PathBuf>,
        session_id: impl Into<String>,
        initial_size: Size,
    ) -> Self {
        Self {
            socket_dir: socket_dir.into(),
            session_id: session_id.into(),
            initial_size,
            row_shifts: true,
            kitty_graphics: false,
            sixel_support: false,
            kitty_zlib: false,
            max_ipc_frame_bytes: DEFAULT_MAX_IPC_FRAME_BYTES,
            read_timeout: None,
            write_timeout: None,
        }
    }
}

/// Resolve `<socket_dir>/contract_version_1/<session_id>` and verify `sun_path <= 107` bytes.
pub fn resolve_session_socket_path(
    socket_dir: &Path,
    session_id: &str,
) -> Result<PathBuf, IpcError> {
    let path = socket_dir
        .join(format!("contract_version_{CONTRACT_VERSION}"))
        .join(session_id);
    let len = path.as_os_str().as_bytes().len();
    if len > MAX_UNIX_SUN_PATH_BYTES {
        return Err(IpcError::SocketPathTooLong {
            len,
            max: MAX_UNIX_SUN_PATH_BYTES,
        });
    }
    Ok(path)
}

/// Synchronous direct `RenderFrame` IPC client attached to a live Zellij session.
#[derive(Debug)]
pub struct RenderFrameClient {
    stream: UnixStream,
    max_ipc_frame_bytes: usize,
    tx_buf: Vec<u8>,
    rx_buf: Vec<u8>,
    detached: bool,
}

impl RenderFrameClient {
    /// Connect to `<socket_dir>/contract_version_1/<session_id>` and send the initial
    /// `AttachClient` + `StructuredRenderSupport` (+ optional graphics capability) handshake.
    pub fn connect(config: &ClientConfig) -> Result<Self, IpcError> {
        let socket_path =
            resolve_session_socket_path(&config.socket_dir, &config.session_id)?;
        let stream = UnixStream::connect(&socket_path)?;
        stream.set_read_timeout(config.read_timeout)?;
        stream.set_write_timeout(config.write_timeout)?;

        let mut client = Self {
            stream,
            max_ipc_frame_bytes: config.max_ipc_frame_bytes,
            tx_buf: Vec::with_capacity(256),
            rx_buf: Vec::with_capacity(65_536),
            detached: false,
        };

        client.send_message(&ClientToServerMsg::AttachClient {
            cli_assets: CliAssets {
                terminal_window_size: Some(config.initial_size),
            },
            tab_position_to_focus: None,
            pane_to_focus: None,
            is_web_client: false,
        })?;
        client.send_message(&ClientToServerMsg::StructuredRenderSupport {
            supported: true,
            row_shifts: config.row_shifts,
        })?;

        if config.kitty_graphics {
            client.send_message(&ClientToServerMsg::KittyGraphicsSupport {
                supported: true,
                local_media: true,
            })?;
        }
        if config.sixel_support {
            client.send_message(&ClientToServerMsg::SixelSupport { supported: true })?;
        }
        if config.kitty_zlib {
            client
                .send_message(&ClientToServerMsg::KittyZlibSupport { supported: true })?;
        }

        tracing::debug!(
            cols = config.initial_size.cols,
            rows = config.initial_size.rows,
            row_shifts = config.row_shifts,
            "connected RenderFrameClient"
        );
        Ok(client)
    }

    /// Encode and send a single [`ClientToServerMsg`].
    pub fn send_message(&mut self, msg: &ClientToServerMsg) -> Result<(), IpcError> {
        self.tx_buf.clear();
        encode_client_to_server(msg, &mut self.tx_buf);
        write_framed_message(&mut self.stream, &self.tx_buf, self.max_ipc_frame_bytes)?;
        Ok(())
    }

    /// Read and decode the next [`ServerToClientMsg`] using the reusable receive buffer.
    pub fn recv_message(&mut self) -> Result<ServerToClientMsg, IpcError> {
        read_framed_message(
            &mut self.stream,
            &mut self.rx_buf,
            self.max_ipc_frame_bytes,
        )?;
        let msg = decode_server_to_client(&self.rx_buf)?;
        Ok(msg)
    }

    /// Send `RenderFrameAck { seq }` to advance server flow-control pacing.
    pub fn send_ack(&mut self, seq: u64) -> Result<(), IpcError> {
        self.send_message(&ClientToServerMsg::RenderFrameAck { seq })
    }

    /// Send `TerminalResize` with new `(cols, rows)` viewport dimensions.
    pub fn send_resize(&mut self, new_size: Size) -> Result<(), IpcError> {
        self.send_message(&ClientToServerMsg::TerminalResize {
            new_size: Some(new_size),
        })
    }

    /// Gracefully detach from the Zellij session by sending `ClientExited`.
    pub fn detach(mut self) -> Result<(), IpcError> {
        if !self.detached {
            self.detached = true;
            self.send_message(&ClientToServerMsg::ClientExited)?;
        }
        Ok(())
    }

    /// Current allocated capacity of the reusable receive buffer.
    pub fn rx_buffer_capacity(&self) -> usize {
        self.rx_buf.capacity()
    }

    /// Clone the underlying Unix socket into a [`RenderFrameWriter`] for
    /// zero-timeout concurrent outgoing messages and clean reader shutdown.
    ///
    /// # Single-Writer Invariant
    ///
    /// Unix stream writes from duplicated descriptors are not framed-atomic across
    /// threads. Once `try_clone_writer` is called, callers **must** serialize all
    /// subsequent outgoing messages exclusively through the returned
    /// [`RenderFrameWriter`] (e.g. behind a `Mutex`) and must not concurrently call
    /// `send_*` or `detach` on the original [`RenderFrameClient`].
    ///
    /// # Errors
    ///
    /// Returns [`IpcError::Io`] if duplicating the Unix socket descriptor fails.
    pub fn try_clone_writer(&self) -> Result<RenderFrameWriter, IpcError> {
        Ok(RenderFrameWriter {
            stream: self.stream.try_clone()?,
            max_ipc_frame_bytes: self.max_ipc_frame_bytes,
            tx_buf: Vec::with_capacity(256),
        })
    }
}

/// Cloned writer and shutdown handle sharing the underlying Unix socket of a
/// [`RenderFrameClient`].
#[derive(Debug)]
pub struct RenderFrameWriter {
    stream: UnixStream,
    max_ipc_frame_bytes: usize,
    tx_buf: Vec<u8>,
}

impl RenderFrameWriter {
    /// Encode and send a single [`ClientToServerMsg`].
    ///
    /// # Errors
    ///
    /// Returns [`IpcError`] if framing or writing to the socket fails.
    pub fn send_message(&mut self, msg: &ClientToServerMsg) -> Result<(), IpcError> {
        self.tx_buf.clear();
        encode_client_to_server(msg, &mut self.tx_buf);
        write_framed_message(&mut self.stream, &self.tx_buf, self.max_ipc_frame_bytes)?;
        Ok(())
    }

    /// Send `RenderFrameAck { seq }` to advance server flow-control pacing.
    ///
    /// # Errors
    ///
    /// Returns [`IpcError`] if writing the acknowledgment fails.
    pub fn send_ack(&mut self, seq: u64) -> Result<(), IpcError> {
        self.send_message(&ClientToServerMsg::RenderFrameAck { seq })
    }

    /// Send `TerminalResize` with new `(cols, rows)` viewport dimensions.
    ///
    /// # Errors
    ///
    /// Returns [`IpcError`] if writing the resize message fails.
    pub fn send_resize(&mut self, new_size: Size) -> Result<(), IpcError> {
        self.send_message(&ClientToServerMsg::TerminalResize {
            new_size: Some(new_size),
        })
    }

    /// Send `ClientExited` (best-effort with a 50 ms write timeout so `Drop`
    /// never blocks on a stalled peer) and shut down both halves of the socket
    /// so any blocked reader exits immediately without polling or timeouts.
    ///
    /// # Errors
    ///
    /// Returns [`IpcError`] if sending `ClientExited` fails; the socket is still
    /// shut down regardless.
    pub fn detach_and_shutdown(&mut self) -> Result<(), IpcError> {
        let _ = self
            .stream
            .set_write_timeout(Some(Duration::from_millis(50)));
        let send_res = self.send_message(&ClientToServerMsg::ClientExited);
        let _ = self.stream.shutdown(Shutdown::Both);
        send_res
    }
}
