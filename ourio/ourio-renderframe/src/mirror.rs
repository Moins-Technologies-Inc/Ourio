//! Dedicated-socket `PaneMirror` (`PANE_MIRROR_VERSION = 1`) client for streaming
//! off-screen / unfocused-tab terminal panes without switching tabs or clamping viewports.
//!
//! # Example
//!
//! ```
//! use ourio_renderframe::mirror::{MirrorConfig, PANE_MIRROR_VERSION};
//! use ourio_renderframe::proto::{PaneId, Size};
//!
//! let cfg = MirrorConfig::new("/tmp/zj", "sess01", PaneId::Terminal(1), Size { cols: 80, rows: 24 });
//! assert_eq!(PANE_MIRROR_VERSION, 1);
//! assert_eq!(cfg.target_pane_id, PaneId::Terminal(1));
//! ```

use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

use crate::client::resolve_session_socket_path;
use crate::error::IpcError;
use crate::proto::{
    DEFAULT_MAX_IPC_FRAME_BYTES, MirrorAttach, MirrorInput, PaneId,
    PaneMirrorSourceMessage, PaneMirrorViewerMessage, ServerToClientMsg, Size,
    decode_pane_mirror_source, decode_server_to_client, encode_pane_mirror_envelope,
    encode_pane_mirror_viewer, read_framed_message, write_framed_message,
};

/// Supported Zellij `PaneMirror` protocol version (`1`).
pub const PANE_MIRROR_VERSION: u32 = 1;

/// Maximum consecutive non-`PaneMirror` envelopes tolerated before failing [`PaneMirrorClient::recv_message`].
pub const MAX_UNEXPECTED_ENVELOPES: usize = 256;

/// Standard capability list advertised during `PaneMirrorViewerMessage::Attach`.
pub const MIRROR_CAPABILITIES: &[&str] =
    &["structured-frame", "key", "bytes", "paste", "mouse", "pin"];

/// Configuration for connecting a [`PaneMirrorClient`] to an off-screen terminal pane.
#[derive(Debug, Clone)]
pub struct MirrorConfig {
    /// Root `ZELLIJ_SOCKET_DIR`.
    pub socket_dir: PathBuf,
    /// Target Zellij session ID/name.
    pub session_id: String,
    /// Target terminal pane identifier.
    pub target_pane_id: PaneId,
    /// Initial viewer dimensions.
    pub viewer_size: Size,
    /// Whether the viewer pane starts focused.
    pub focused: bool,
    /// Whether this viewer is allowed to resize the source pane.
    pub resize_allowed: bool,
    /// Whether this viewer is read-only.
    pub view_only: bool,
    /// Maximum accepted IPC message payload length in bytes.
    pub max_ipc_frame_bytes: usize,
    /// Optional socket read timeout.
    pub read_timeout: Option<Duration>,
    /// Optional socket write timeout.
    pub write_timeout: Option<Duration>,
}

impl MirrorConfig {
    /// Create a default mirror configuration targeting `target_pane_id`.
    pub fn new(
        socket_dir: impl Into<PathBuf>,
        session_id: impl Into<String>,
        target_pane_id: PaneId,
        viewer_size: Size,
    ) -> Self {
        Self {
            socket_dir: socket_dir.into(),
            session_id: session_id.into(),
            target_pane_id,
            viewer_size,
            focused: false,
            resize_allowed: false,
            view_only: false,
            max_ipc_frame_bytes: DEFAULT_MAX_IPC_FRAME_BYTES,
            read_timeout: None,
            write_timeout: None,
        }
    }
}

/// Dedicated Unix-socket `PaneMirror` client for an off-screen terminal pane.
#[derive(Debug)]
pub struct PaneMirrorClient {
    stream: UnixStream,
    max_ipc_frame_bytes: usize,
    inner_tx_buf: Vec<u8>,
    outer_tx_buf: Vec<u8>,
    rx_buf: Vec<u8>,
    detached: bool,
}

impl PaneMirrorClient {
    /// Open a dedicated `contract_version_1` Unix socket and send
    /// `ClientToServerMsg::PaneMirror(Attach)` as the very first message.
    pub fn connect(config: &MirrorConfig) -> Result<Self, IpcError> {
        let socket_path =
            resolve_session_socket_path(&config.socket_dir, &config.session_id)?;
        let stream = UnixStream::connect(&socket_path)?;
        stream.set_read_timeout(config.read_timeout)?;
        stream.set_write_timeout(config.write_timeout)?;

        let mut client = Self {
            stream,
            max_ipc_frame_bytes: config.max_ipc_frame_bytes,
            inner_tx_buf: Vec::with_capacity(256),
            outer_tx_buf: Vec::with_capacity(256),
            rx_buf: Vec::with_capacity(65_536),
            detached: false,
        };

        let attach = MirrorAttach {
            version: PANE_MIRROR_VERSION,
            capabilities: MIRROR_CAPABILITIES
                .iter()
                .map(|s| (*s).to_owned())
                .collect(),
            target_pane_id: config.target_pane_id,
            viewer_size: config.viewer_size,
            focused: config.focused,
            resize_allowed: config.resize_allowed,
            view_only: config.view_only,
            viewer_sessions: Vec::new(),
        };
        client.send_viewer_message(&PaneMirrorViewerMessage::Attach(attach))?;
        tracing::debug!(
            cols = config.viewer_size.cols,
            rows = config.viewer_size.rows,
            "connected PaneMirrorClient"
        );
        Ok(client)
    }

    /// Encode and send a [`PaneMirrorViewerMessage`] wrapped in `ClientToServerMsg::PaneMirror`.
    pub fn send_viewer_message(
        &mut self,
        msg: &PaneMirrorViewerMessage,
    ) -> Result<(), IpcError> {
        self.inner_tx_buf.clear();
        encode_pane_mirror_viewer(msg, &mut self.inner_tx_buf);
        self.outer_tx_buf.clear();
        encode_pane_mirror_envelope(&self.inner_tx_buf, &mut self.outer_tx_buf);
        write_framed_message(
            &mut self.stream,
            &self.outer_tx_buf,
            self.max_ipc_frame_bytes,
        )?;
        Ok(())
    }

    /// Receive and decode the next [`PaneMirrorSourceMessage`].
    pub fn recv_message(&mut self) -> Result<PaneMirrorSourceMessage, IpcError> {
        let mut unexpected = 0usize;
        loop {
            read_framed_message(
                &mut self.stream,
                &mut self.rx_buf,
                self.max_ipc_frame_bytes,
            )?;
            match decode_server_to_client(&self.rx_buf)? {
                ServerToClientMsg::PaneMirror { payload } => {
                    return Ok(decode_pane_mirror_source(&payload)?);
                }
                ServerToClientMsg::Exit { exit_reason, .. } => {
                    return Err(IpcError::Closed(format!(
                        "server exited mirror socket: {exit_reason:?}"
                    )));
                }
                _ => {
                    unexpected += 1;
                    if unexpected > MAX_UNEXPECTED_ENVELOPES {
                        return Err(IpcError::Closed(format!(
                            "exceeded {MAX_UNEXPECTED_ENVELOPES} consecutive non-mirror envelopes"
                        )));
                    }
                }
            }
        }
    }

    /// Acknowledge receipt of a mirrored `RenderFrame` sequence number.
    pub fn send_ack(&mut self, seq: u64) -> Result<(), IpcError> {
        self.send_viewer_message(&PaneMirrorViewerMessage::FrameAck { seq })
    }

    /// Forward raw terminal input bytes to the mirrored pane.
    pub fn send_bytes(&mut self, bytes: &[u8]) -> Result<(), IpcError> {
        self.send_viewer_message(&PaneMirrorViewerMessage::Input(MirrorInput::Bytes(
            bytes.to_vec(),
        )))
    }

    /// Forward bracketed paste bytes to the mirrored pane.
    pub fn send_paste(&mut self, bytes: &[u8]) -> Result<(), IpcError> {
        self.send_viewer_message(&PaneMirrorViewerMessage::Input(MirrorInput::Paste(
            bytes.to_vec(),
        )))
    }

    /// Notify the source pane of a viewer resize or focus change.
    pub fn send_resize(
        &mut self,
        size: Size,
        focused: bool,
        resize_allowed: bool,
    ) -> Result<(), IpcError> {
        self.send_viewer_message(&PaneMirrorViewerMessage::Resize {
            size,
            focused,
            resize_allowed,
        })
    }

    /// Park the mirror viewer while hidden.
    pub fn park(&mut self) -> Result<(), IpcError> {
        self.send_viewer_message(&PaneMirrorViewerMessage::Park)
    }

    /// Unpark the mirror viewer when visible again.
    pub fn unpark(&mut self, resize_allowed: bool) -> Result<(), IpcError> {
        self.send_viewer_message(&PaneMirrorViewerMessage::Unpark { resize_allowed })
    }

    /// Gracefully detach the mirror viewer.
    pub fn detach(mut self) -> Result<(), IpcError> {
        if !self.detached {
            self.detached = true;
            self.send_viewer_message(&PaneMirrorViewerMessage::Detach)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::encode_server_to_client;

    #[test]
    fn recv_message_caps_consecutive_non_mirror_envelopes() {
        let (client_stream, mut server_stream) =
            UnixStream::pair().expect("UnixStream::pair");
        client_stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .expect("set_read_timeout");

        let writer = std::thread::spawn(move || {
            let mut buf = Vec::new();
            encode_server_to_client(&ServerToClientMsg::Connected, &mut buf);
            for _ in 0..300 {
                if write_framed_message(
                    &mut server_stream,
                    &buf,
                    DEFAULT_MAX_IPC_FRAME_BYTES,
                )
                .is_err()
                {
                    break;
                }
            }
        });

        let mut client = PaneMirrorClient {
            stream: client_stream,
            max_ipc_frame_bytes: DEFAULT_MAX_IPC_FRAME_BYTES,
            inner_tx_buf: Vec::new(),
            outer_tx_buf: Vec::new(),
            rx_buf: Vec::new(),
            detached: true,
        };

        let err = client
            .recv_message()
            .expect_err("must cap consecutive non-mirror envelopes");
        assert!(matches!(err, IpcError::Closed(_)));
        let _ = writer.join();
    }
}
