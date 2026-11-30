//! Synchronous IPC transports for `org.ouro.SecretsBridge1`.

use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::os::unix::net::UnixStream;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use rustix::net::sockopt::socket_peercred;
use rustix::process::geteuid;
use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::config::MAX_IO_TIMEOUT_SECS;
use crate::error::SecretsBridgeError;

/// Upper bound (64 KiB) on a single JSON-RPC response frame to prevent
/// unbounded memory allocation from a misbehaving peer.
pub const MAX_RPC_RESPONSE_BYTES: usize = 64 * 1024;

/// Synchronous transport abstraction for calling `org.ouro.SecretsBridge1`
/// methods.
///
/// Implementations return [`Zeroizing<Vec<u8>>`] so raw JSON-RPC responses
/// (which may temporarily carry secret payloads) are zeroized on drop.
pub trait SecretsTransport {
    /// Invokes a JSON-RPC 2.0 `method` with `id` and `params` and returns the
    /// raw response bytes in a [`Zeroizing`] buffer.
    ///
    /// # Errors
    ///
    /// Returns [`SecretsBridgeError::ProviderUnavailable`] when no provider is
    /// reachable, or [`SecretsBridgeError::TransportIo`] /
    /// [`SecretsBridgeError::InsecureSocket`] /
    /// [`SecretsBridgeError::ProtocolError`] on transport, security, or framing
    /// failures.
    fn call(
        &self,
        id: u64,
        method: &str,
        params: Value,
    ) -> Result<Zeroizing<Vec<u8>>, SecretsBridgeError>;
}

/// Synchronous newline-delimited JSON-RPC 2.0 client over a Unix domain socket.
#[derive(Debug)]
pub struct UnixSocketTransport {
    socket_path: PathBuf,
    timeout: Duration,
}

impl UnixSocketTransport {
    /// Creates a new [`UnixSocketTransport`] targeting `socket_path` with the
    /// given synchronous read/write `timeout`.
    #[must_use]
    pub fn new(socket_path: PathBuf, timeout: Duration) -> Self {
        Self {
            socket_path,
            timeout,
        }
    }

    /// Returns the configured Unix socket path.
    #[must_use]
    pub fn socket_path(&self) -> &Path {
        self.socket_path.as_path()
    }
}

fn remaining_timeout(deadline: Instant) -> Result<Duration, SecretsBridgeError> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
        .ok_or_else(|| SecretsBridgeError::TransportIo {
            message: "unix socket operation timed out".to_string(),
        })
}

fn validate_socket_path(path: &Path) -> Result<rustix::process::Uid, SecretsBridgeError> {
    if !path.is_absolute() {
        tracing::warn!("refusing unix socket: path is not absolute");
        return Err(SecretsBridgeError::InsecureSocket {
            reason: "socket path must be absolute",
        });
    }

    let euid = geteuid();
    let euid_raw = euid.as_raw();

    let mut current = PathBuf::new();
    let components: Vec<Component<'_>> = path.components().collect();
    let Some((last_comp, ancestors)) = components.split_last() else {
        return Err(SecretsBridgeError::InsecureSocket {
            reason: "socket path is empty",
        });
    };
    if ancestors.is_empty() {
        return Err(SecretsBridgeError::InsecureSocket {
            reason: "socket path has no parent directory",
        });
    }

    for (idx, comp) in ancestors.iter().enumerate() {
        if matches!(comp, Component::ParentDir) {
            tracing::warn!("refusing unix socket: parent directory traversal in path");
            return Err(SecretsBridgeError::InsecureSocket {
                reason: "socket path must not contain '..'",
            });
        }
        current.push(comp.as_os_str());
        let meta = std::fs::symlink_metadata(&current).map_err(|err| match err.kind() {
            ErrorKind::NotFound => SecretsBridgeError::ProviderUnavailable {
                reason: "unix socket unavailable (NotFound)".to_string(),
            },
            kind => SecretsBridgeError::TransportIo {
                message: format!("failed to inspect socket ancestor ({kind:?})"),
            },
        })?;
        if meta.file_type().is_symlink() {
            tracing::warn!("refusing unix socket: symlink in ancestor path");
            return Err(SecretsBridgeError::InsecureSocket {
                reason: "socket ancestor path must not be a symlink",
            });
        }
        if !meta.file_type().is_dir() {
            tracing::warn!("refusing unix socket: ancestor path is not a directory");
            return Err(SecretsBridgeError::InsecureSocket {
                reason: "socket ancestor path must be a directory",
            });
        }

        let owner = meta.uid();
        let mode = meta.mode();
        if owner != 0 && owner != euid_raw {
            tracing::warn!("refusing unix socket: ancestor directory owner mismatch");
            return Err(SecretsBridgeError::InsecureSocket {
                reason: "socket ancestor directory must be owned by root or current user",
            });
        }

        let is_immediate_parent = idx + 1 == ancestors.len();
        if is_immediate_parent {
            if owner != euid_raw {
                tracing::warn!("refusing unix socket: parent directory not owned by current user");
                return Err(SecretsBridgeError::InsecureSocket {
                    reason: "socket parent directory must be owned by the current user",
                });
            }
            if (mode & 0o022) != 0 {
                tracing::warn!(
                    "refusing unix socket: parent directory is group- or world-writable"
                );
                return Err(SecretsBridgeError::InsecureSocket {
                    reason: "socket parent directory must not be group- or world-writable",
                });
            }
        } else {
            let sticky = (mode & 0o1000) != 0;
            if !sticky && (mode & 0o020) != 0 {
                tracing::warn!("refusing unix socket: ancestor directory is group-writable");
                return Err(SecretsBridgeError::InsecureSocket {
                    reason: "socket ancestor directory must not be group-writable",
                });
            }
            if !sticky && (mode & 0o002) != 0 {
                tracing::warn!(
                    "refusing unix socket: ancestor directory is world-writable without sticky bit"
                );
                return Err(SecretsBridgeError::InsecureSocket {
                    reason: "socket ancestor directory must not be world-writable without sticky bit",
                });
            }
        }
    }

    if matches!(last_comp, Component::ParentDir) {
        return Err(SecretsBridgeError::InsecureSocket {
            reason: "socket path must not contain '..'",
        });
    }

    let meta = std::fs::symlink_metadata(path).map_err(|err| match err.kind() {
        ErrorKind::NotFound => SecretsBridgeError::ProviderUnavailable {
            reason: "unix socket unavailable (NotFound)".to_string(),
        },
        kind => SecretsBridgeError::TransportIo {
            message: format!("failed to inspect socket path ({kind:?})"),
        },
    })?;
    if meta.file_type().is_symlink() {
        tracing::warn!("refusing unix socket: target path is a symlink");
        return Err(SecretsBridgeError::InsecureSocket {
            reason: "socket path must not be a symlink",
        });
    }
    if !meta.file_type().is_socket() {
        tracing::warn!("refusing unix socket: target path is not a socket");
        return Err(SecretsBridgeError::InsecureSocket {
            reason: "socket path is not a unix domain socket",
        });
    }

    if meta.uid() != euid_raw {
        tracing::warn!("refusing unix socket: owner uid mismatch");
        return Err(SecretsBridgeError::InsecureSocket {
            reason: "socket is not owned by the current user",
        });
    }
    if (meta.mode() & 0o077) != 0 {
        tracing::warn!("refusing unix socket: group or world permissions set");
        return Err(SecretsBridgeError::InsecureSocket {
            reason: "socket permissions must not allow group or world access",
        });
    }

    Ok(euid)
}

impl SecretsTransport for UnixSocketTransport {
    fn call(
        &self,
        id: u64,
        method: &str,
        params: Value,
    ) -> Result<Zeroizing<Vec<u8>>, SecretsBridgeError> {
        if self.timeout.is_zero() || self.timeout > Duration::from_secs(MAX_IO_TIMEOUT_SECS) {
            tracing::warn!("refusing unix socket call: invalid timeout");
            return Err(SecretsBridgeError::InvalidConfig {
                reason: "io_timeout must be non-zero and at most 60 seconds",
            });
        }

        let euid = validate_socket_path(&self.socket_path)?;
        let deadline = Instant::now() + self.timeout;

        let mut stream =
            UnixStream::connect(&self.socket_path).map_err(|err| match err.kind() {
                ErrorKind::NotFound
                | ErrorKind::ConnectionRefused
                | ErrorKind::PermissionDenied
                | ErrorKind::AddrNotAvailable => SecretsBridgeError::ProviderUnavailable {
                    reason: format!("unix socket unavailable ({:?})", err.kind()),
                },
                kind => SecretsBridgeError::TransportIo {
                    message: format!("unix socket connect failed ({kind:?})"),
                },
            })?;

        let peer = socket_peercred(&stream).map_err(|_| SecretsBridgeError::InsecureSocket {
            reason: "failed to verify unix socket peer credentials",
        })?;
        if peer.uid != euid {
            tracing::warn!("refusing unix socket connection: peer uid mismatch");
            return Err(SecretsBridgeError::InsecureSocket {
                reason: "unix socket peer uid does not match current user",
            });
        }

        let request = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let mut encoded =
            serde_json::to_vec(&request).map_err(|_| SecretsBridgeError::ProtocolError {
                code: -32603,
                message: "failed to serialize JSON-RPC request".to_string(),
            })?;
        encoded.push(b'\n');

        let write_timeout = remaining_timeout(deadline)?;
        stream
            .set_write_timeout(Some(write_timeout))
            .map_err(|err| SecretsBridgeError::TransportIo {
                message: format!("failed to set write timeout ({:?})", err.kind()),
            })?;
        stream
            .write_all(&encoded)
            .map_err(|err| SecretsBridgeError::TransportIo {
                message: format!("unix socket write failed ({:?})", err.kind()),
            })?;
        stream
            .flush()
            .map_err(|err| SecretsBridgeError::TransportIo {
                message: format!("unix socket flush failed ({:?})", err.kind()),
            })?;

        // Pre-allocate to MAX_RPC_RESPONSE_BYTES + 1 so raw_buf never
        // reallocates and leaves unzeroized heap chunks behind.
        let mut raw_buf = Zeroizing::new(Vec::with_capacity(MAX_RPC_RESPONSE_BYTES + 1));
        let mut chunk = Zeroizing::new([0u8; 4096]);
        let mut found_newline = false;

        loop {
            let remaining_cap = (MAX_RPC_RESPONSE_BYTES + 1).saturating_sub(raw_buf.len());
            if remaining_cap == 0 {
                return Err(SecretsBridgeError::ProtocolError {
                    code: -32603,
                    message: "provider response exceeded frame size limit".to_string(),
                });
            }

            let read_timeout = remaining_timeout(deadline)?;
            stream.set_read_timeout(Some(read_timeout)).map_err(|err| {
                SecretsBridgeError::TransportIo {
                    message: format!("failed to set read timeout ({:?})", err.kind()),
                }
            })?;

            let to_read = remaining_cap.min(chunk.len());
            let Some(buf) = chunk.get_mut(..to_read) else {
                break;
            };

            match stream.read(buf) {
                Ok(0) => break,
                Ok(n) => {
                    let Some(slice) = chunk.get(..n) else {
                        break;
                    };
                    if let Some(nl_pos) = slice.iter().position(|&b| b == b'\n') {
                        if let Some(head) = slice.get(..=nl_pos) {
                            raw_buf.extend_from_slice(head);
                        }
                        found_newline = true;
                        break;
                    }
                    raw_buf.extend_from_slice(slice);
                    if raw_buf.len() > MAX_RPC_RESPONSE_BYTES {
                        return Err(SecretsBridgeError::ProtocolError {
                            code: -32603,
                            message: "provider response exceeded frame size limit".to_string(),
                        });
                    }
                }
                Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                Err(err) => {
                    return Err(SecretsBridgeError::TransportIo {
                        message: format!("unix socket read failed ({:?})", err.kind()),
                    });
                }
            }
        }

        if raw_buf.is_empty() {
            return Err(SecretsBridgeError::ProtocolError {
                code: -32700,
                message: "empty response from provider".to_string(),
            });
        }
        if raw_buf.len() > MAX_RPC_RESPONSE_BYTES {
            return Err(SecretsBridgeError::ProtocolError {
                code: -32603,
                message: "provider response exceeded frame size limit".to_string(),
            });
        }
        if !found_newline {
            return Err(SecretsBridgeError::ProtocolError {
                code: -32700,
                message: "provider response missing newline delimiter".to_string(),
            });
        }

        Ok(raw_buf)
    }
}
