//! Kitty graphics protocol (`APC G ... ST`) validator, chunk reassembler, and decoder.

use std::io::Read;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use flate2::read::ZlibDecoder;

use crate::error::ParityError;
use crate::is_forbidden_control_or_bidi;
use crate::kitty_shm::{load_shm_file, resolve_shm_path};
use crate::limits::ParityLimits;

/// Kitty graphics transmission medium (`t=` key).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KittyTransmission {
    /// Direct inline base64 payload (`t=d`, default).
    #[default]
    Direct,
    /// Shared regular file or shared-memory object strictly inside `/dev/shm/` (`t=f` / `t=s`).
    SharedFile,
}

/// Kitty graphics compression mode (`o=` key).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KittyCompression {
    /// Uncompressed payload.
    #[default]
    None,
    /// Zlib-compressed payload (`o=z`), decompressed under strict byte caps.
    Zlib,
}

/// Kitty graphics action (`a=` key).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KittyAction {
    /// Transmit image data (`a=t`, default).
    #[default]
    Transmit,
    /// Transmit and display image (`a=T`).
    TransmitAndDisplay,
    /// Query terminal support (`a=q`).
    Query,
    /// Place an existing image (`a=p`).
    Place,
    /// Delete images (`a=d`).
    Delete,
    /// Animation / frame operation (`a=f`, `a=a`, `a=c`).
    Animate,
}

impl KittyAction {
    /// Returns `true` for control-only actions that do not store an image payload.
    #[must_use]
    pub const fn is_control(self) -> bool {
        matches!(self, Self::Query | Self::Place | Self::Delete)
    }
}

/// Metadata parsed from a Kitty graphics `APC G` header.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct KittyHeader {
    /// Action requested by the frame.
    pub action: KittyAction,
    /// Transmission medium.
    pub transmission: KittyTransmission,
    /// Compression mode.
    pub compression: KittyCompression,
    /// Optional client-assigned image identifier (`i=`).
    pub id: Option<u32>,
    /// Optional pixel format (`f=`).
    pub format: Option<u32>,
    /// Optional image width in pixels (`s=`).
    pub width: Option<u32>,
    /// Optional image height in pixels (`v=`).
    pub height: Option<u32>,
    /// Whether additional chunks follow (`m=1`).
    pub more: bool,
}

#[derive(Debug, Clone, Copy, Default)]
struct ParsedKittyHeader {
    header: KittyHeader,
    explicit_action: Option<KittyAction>,
    explicit_transmission: Option<KittyTransmission>,
    explicit_compression: Option<KittyCompression>,
    is_shm_name: bool,
}

/// A fully reassembled, validated, and decoded Kitty graphics image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KittyImage {
    /// Optional client-assigned image identifier (`i=`).
    pub id: Option<u32>,
    /// Action from the initiating chunk.
    pub action: KittyAction,
    /// Transmission medium used.
    pub transmission: KittyTransmission,
    /// Compression mode used.
    pub compression: KittyCompression,
    /// Optional pixel format (`f=`).
    pub format: Option<u32>,
    /// Optional image width in pixels (`s=`).
    pub width: Option<u32>,
    /// Optional image height in pixels (`v=`).
    pub height: Option<u32>,
    /// Decoded (and decompressed if `o=z`) image payload bytes.
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone)]
struct PendingTransfer {
    header: KittyHeader,
    is_shm_name: bool,
    encoded_b64: Vec<u8>,
}

/// Stateful per-pane Kitty graphics chunk reassembler and decoder.
///
/// # Examples
///
/// ```
/// use ourio_osc_parity::{KittyAssembler, ParityLimits};
///
/// let mut assembler = KittyAssembler::new(ParityLimits::default());
/// let image = assembler
///     .push_apc(b"Ga=T,t=d,i=1;AQID")
///     .unwrap()
///     .expect("single-chunk image");
/// assert_eq!(image.id, Some(1));
/// assert_eq!(image.payload, vec![1, 2, 3]);
/// ```
#[derive(Debug, Clone)]
pub struct KittyAssembler {
    limits: ParityLimits,
    pending: Option<PendingTransfer>,
}

impl KittyAssembler {
    /// Creates a new Kitty graphics assembler enforcing `limits`.
    #[must_use]
    pub fn new(limits: ParityLimits) -> Self {
        Self {
            limits,
            pending: None,
        }
    }

    /// Clears any in-flight multi-chunk transfer state.
    pub fn reset(&mut self) {
        self.pending = None;
    }

    /// Returns the number of encoded bytes currently buffered in an in-flight transfer.
    #[must_use]
    pub fn pending_bytes(&self) -> usize {
        self.pending.as_ref().map_or(0, |t| t.encoded_b64.len())
    }

    /// Returns the image `id` associated with the active transfer or incoming APC frame, if any.
    pub(crate) fn target_id_hint(&self, apc_body: &[u8]) -> Option<u32> {
        if let Some(pending) = &self.pending {
            return pending.header.id;
        }
        let rest = apc_body.strip_prefix(b"G")?;
        let header_bytes = match rest.iter().position(|&b| b == b';') {
            Some(idx) => rest.get(..idx)?,
            None => rest,
        };
        parse_kitty_header(header_bytes).ok()?.header.id
    }

    /// Processes a single raw `APC` payload (without `ESC _` / `ST`).
    ///
    /// Returns `Ok(None)` when a chunk has `m=1` (more chunks expected), or
    /// `Ok(Some(KittyImage))` when the final chunk (`m=0`) completes validation and decoding.
    ///
    /// # Errors
    ///
    /// Returns a [`ParityError`] if headers, base64, `/dev/shm/` path validation,
    /// decompression, or size caps fail. On error, any in-flight transfer is aborted.
    pub fn push_apc(
        &mut self,
        apc_body: &[u8],
    ) -> Result<Option<KittyImage>, ParityError> {
        self.push_apc_with_budget(
            apc_body,
            self.limits.max_total_bytes,
            self.limits.max_total_bytes,
        )
    }

    pub(crate) fn push_apc_with_budget(
        &mut self,
        apc_body: &[u8],
        pending_budget: usize,
        finalize_budget: usize,
    ) -> Result<Option<KittyImage>, ParityError> {
        let rest = match apc_body.strip_prefix(b"G") {
            Some(r) => r,
            None => {
                self.pending = None;
                return Err(ParityError::InvalidKitty {
                    reason: "APC payload does not start with Kitty 'G' prefix",
                });
            }
        };

        let (header_bytes, payload_b64) = match rest.iter().position(|&b| b == b';') {
            Some(idx) => {
                let h = rest.get(..idx).ok_or(ParityError::InvalidKitty {
                    reason: "invalid header slice",
                })?;
                let p = rest.get(idx + 1..).ok_or(ParityError::InvalidKitty {
                    reason: "invalid payload slice",
                })?;
                (h, p)
            }
            None => (rest, &[][..]),
        };

        let parsed = match parse_kitty_header(header_bytes) {
            Ok(h) => h,
            Err(err) => {
                self.pending = None;
                return Err(err);
            }
        };

        let chunk_decoded_est = estimate_decoded_base64_len(payload_b64);
        if chunk_decoded_est > self.limits.max_chunk_bytes {
            self.pending = None;
            return Err(ParityError::ChunkLimitExceeded {
                limit: self.limits.max_chunk_bytes,
            });
        }

        let max_b64_total = max_base64_len_for(self.limits.max_image_bytes);

        if let Some(mut transfer) = self.pending.take() {
            validate_continuation_header(&transfer.header, &parsed)?;

            let next_len = transfer.encoded_b64.len().saturating_add(payload_b64.len());
            if next_len > max_b64_total {
                return Err(ParityError::ImageLimitExceeded {
                    limit: self.limits.max_image_bytes,
                });
            }
            if parsed.header.more && next_len > pending_budget {
                return Err(ParityError::TotalMemoryLimitExceeded {
                    limit: self.limits.max_total_bytes,
                });
            }

            transfer.encoded_b64.extend_from_slice(payload_b64);
            if parsed.header.more {
                self.pending = Some(transfer);
                return Ok(None);
            }
            return self
                .finalize_transfer(
                    transfer.header,
                    transfer.is_shm_name,
                    &transfer.encoded_b64,
                    finalize_budget,
                )
                .map(Some);
        }

        if parsed.header.more {
            if parsed.header.action.is_control() {
                return Err(ParityError::InvalidKitty {
                    reason: "control Kitty action cannot start a chunked transfer",
                });
            }
            if payload_b64.len() > max_b64_total {
                return Err(ParityError::ImageLimitExceeded {
                    limit: self.limits.max_image_bytes,
                });
            }
            if payload_b64.len() > pending_budget {
                return Err(ParityError::TotalMemoryLimitExceeded {
                    limit: self.limits.max_total_bytes,
                });
            }
            self.pending = Some(PendingTransfer {
                header: parsed.header,
                is_shm_name: parsed.is_shm_name,
                encoded_b64: payload_b64.to_vec(),
            });
            return Ok(None);
        }

        self.finalize_transfer(
            parsed.header,
            parsed.is_shm_name,
            payload_b64,
            finalize_budget,
        )
        .map(Some)
    }

    fn finalize_transfer(
        &self,
        header: KittyHeader,
        is_shm_name: bool,
        encoded_b64: &[u8],
        finalize_budget: usize,
    ) -> Result<KittyImage, ParityError> {
        let decoded =
            BASE64
                .decode(encoded_b64)
                .map_err(|_| ParityError::InvalidKitty {
                    reason: "invalid base64 payload",
                })?;

        let is_control = header.action.is_control();
        let raw_bytes = match header.transmission {
            KittyTransmission::Direct => {
                if decoded.len() > self.limits.max_image_bytes {
                    return Err(ParityError::ImageLimitExceeded {
                        limit: self.limits.max_image_bytes,
                    });
                }
                decoded
            }
            KittyTransmission::SharedFile => {
                let path = resolve_shm_path(&decoded, is_shm_name)?;
                let read_cap =
                    if !is_control && header.compression == KittyCompression::None {
                        self.limits.max_image_bytes.min(finalize_budget)
                    } else {
                        self.limits.max_image_bytes
                    };
                match load_shm_file(&path, read_cap) {
                    Ok(bytes) => bytes,
                    Err(ParityError::ImageLimitExceeded { .. })
                        if !is_control
                            && header.compression == KittyCompression::None
                            && finalize_budget < self.limits.max_image_bytes =>
                    {
                        return Err(ParityError::TotalMemoryLimitExceeded {
                            limit: self.limits.max_total_bytes,
                        });
                    }
                    Err(err) => return Err(err),
                }
            }
        };

        let payload = match header.compression {
            KittyCompression::None => raw_bytes,
            KittyCompression::Zlib => {
                let decomp_image_cap = self
                    .limits
                    .max_decompressed_bytes
                    .min(self.limits.max_image_bytes);
                let decomp_cap = if is_control {
                    decomp_image_cap
                } else {
                    decomp_image_cap.min(finalize_budget)
                };
                match decompress_zlib_bounded(&raw_bytes, decomp_cap) {
                    Ok(out) => out,
                    Err(ParityError::DecompressionLimitExceeded { .. })
                        if !is_control && finalize_budget < decomp_image_cap =>
                    {
                        return Err(ParityError::TotalMemoryLimitExceeded {
                            limit: self.limits.max_total_bytes,
                        });
                    }
                    Err(err) => return Err(err),
                }
            }
        };

        if payload.len() > self.limits.max_image_bytes {
            return Err(ParityError::ImageLimitExceeded {
                limit: self.limits.max_image_bytes,
            });
        }

        tracing::debug!(
            id = ?header.id,
            transmission = ?header.transmission,
            compression = ?header.compression,
            payload_len = payload.len(),
            "decoded Kitty graphics image"
        );

        Ok(KittyImage {
            id: header.id,
            action: header.action,
            transmission: header.transmission,
            compression: header.compression,
            format: header.format,
            width: header.width,
            height: header.height,
            payload,
        })
    }
}

fn validate_continuation_header(
    initial: &KittyHeader,
    continuation: &ParsedKittyHeader,
) -> Result<(), ParityError> {
    if let Some(action) = continuation.explicit_action
        && action.is_control()
    {
        return Err(ParityError::InvalidKitty {
            reason: "non-transmit action during pending Kitty transfer",
        });
    }
    if continuation.header.id.is_some() && continuation.header.id != initial.id {
        return Err(ParityError::InvalidKitty {
            reason: "conflicting Kitty image id in continuation chunk",
        });
    }
    if let Some(trans) = continuation.explicit_transmission
        && trans != initial.transmission
    {
        return Err(ParityError::InvalidKitty {
            reason: "conflicting Kitty transmission medium in continuation chunk",
        });
    }
    if let Some(comp) = continuation.explicit_compression
        && comp != initial.compression
    {
        return Err(ParityError::InvalidKitty {
            reason: "conflicting Kitty compression mode in continuation chunk",
        });
    }
    if continuation.header.format.is_some()
        && continuation.header.format != initial.format
    {
        return Err(ParityError::InvalidKitty {
            reason: "conflicting Kitty pixel format in continuation chunk",
        });
    }
    Ok(())
}

/// Decompresses a zlib stream with a strict streaming byte cap to defeat zip bombs.
///
/// # Errors
///
/// Returns [`ParityError::DecompressionLimitExceeded`] as soon as output exceeds
/// `max_bytes`, or [`ParityError::DecompressionFailed`] on corrupt zlib streams.
///
/// # Examples
///
/// ```
/// use std::io::Write;
/// use flate2::Compression;
/// use flate2::write::ZlibEncoder;
/// use ourio_osc_parity::decompress_zlib_bounded;
///
/// let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
/// enc.write_all(b"hello kitty").unwrap();
/// let compressed = enc.finish().unwrap();
/// let out = decompress_zlib_bounded(&compressed, 1024).unwrap();
/// assert_eq!(out, b"hello kitty");
/// ```
pub fn decompress_zlib_bounded(
    compressed: &[u8],
    max_bytes: usize,
) -> Result<Vec<u8>, ParityError> {
    let cap_u64 = u64::try_from(max_bytes).unwrap_or(u64::MAX);
    let decoder = ZlibDecoder::new(compressed);
    let mut limited = decoder.take(cap_u64.saturating_add(1));
    let mut out = Vec::new();
    let mut scratch = [0u8; 8192];

    loop {
        let n = limited
            .read(&mut scratch)
            .map_err(|_| ParityError::DecompressionFailed)?;
        if n == 0 {
            break;
        }
        let slice = scratch.get(..n).ok_or(ParityError::DecompressionFailed)?;
        if out.len().saturating_add(n) > max_bytes {
            return Err(ParityError::DecompressionLimitExceeded { limit: max_bytes });
        }
        out.extend_from_slice(slice);
    }

    Ok(out)
}

fn parse_kitty_header(header_bytes: &[u8]) -> Result<ParsedKittyHeader, ParityError> {
    let mut parsed = ParsedKittyHeader::default();
    if header_bytes.is_empty() {
        return Ok(parsed);
    }

    let text =
        std::str::from_utf8(header_bytes).map_err(|_| ParityError::InvalidKitty {
            reason: "Kitty header is not valid UTF-8",
        })?;
    if text.chars().any(is_forbidden_control_or_bidi) {
        return Err(ParityError::InvalidKitty {
            reason: "Kitty header contains control or bidi character",
        });
    }

    for pair in text.split(',') {
        if pair.is_empty() {
            return Err(ParityError::InvalidKitty {
                reason: "empty key=value pair in Kitty header",
            });
        }
        let (key, val) = pair.split_once('=').ok_or(ParityError::InvalidKitty {
            reason: "Kitty header entry missing '='",
        })?;
        if val.is_empty() {
            return Err(ParityError::InvalidKitty {
                reason: "empty value in Kitty header",
            });
        }

        match key {
            "a" => {
                let action = match val {
                    "t" => KittyAction::Transmit,
                    "T" => KittyAction::TransmitAndDisplay,
                    "q" => KittyAction::Query,
                    "p" => KittyAction::Place,
                    "d" => KittyAction::Delete,
                    "f" | "a" | "c" => KittyAction::Animate,
                    _ => {
                        return Err(ParityError::InvalidKitty {
                            reason: "unknown Kitty action",
                        });
                    }
                };
                parsed.header.action = action;
                parsed.explicit_action = Some(action);
            }
            "t" => {
                let trans = match val {
                    "d" => {
                        parsed.is_shm_name = false;
                        KittyTransmission::Direct
                    }
                    "f" => {
                        parsed.is_shm_name = false;
                        KittyTransmission::SharedFile
                    }
                    "s" => {
                        parsed.is_shm_name = true;
                        KittyTransmission::SharedFile
                    }
                    _ => {
                        return Err(ParityError::InvalidKitty {
                            reason: "unsupported or unsafe Kitty transmission medium",
                        });
                    }
                };
                parsed.header.transmission = trans;
                parsed.explicit_transmission = Some(trans);
            }
            "o" => {
                let comp = match val {
                    "z" => KittyCompression::Zlib,
                    _ => {
                        return Err(ParityError::InvalidKitty {
                            reason: "unsupported Kitty compression mode",
                        });
                    }
                };
                parsed.header.compression = comp;
                parsed.explicit_compression = Some(comp);
            }
            "m" => {
                parsed.header.more = match val {
                    "0" => false,
                    "1" => true,
                    _ => {
                        return Err(ParityError::InvalidKitty {
                            reason: "invalid Kitty chunk continuation flag",
                        });
                    }
                };
            }
            "i" => {
                parsed.header.id =
                    Some(val.parse::<u32>().map_err(|_| ParityError::InvalidKitty {
                        reason: "invalid Kitty image id",
                    })?);
            }
            "f" => {
                parsed.header.format =
                    Some(val.parse::<u32>().map_err(|_| ParityError::InvalidKitty {
                        reason: "invalid Kitty pixel format",
                    })?);
            }
            "s" => {
                parsed.header.width =
                    Some(val.parse::<u32>().map_err(|_| ParityError::InvalidKitty {
                        reason: "invalid Kitty image width",
                    })?);
            }
            "v" => {
                parsed.header.height =
                    Some(val.parse::<u32>().map_err(|_| ParityError::InvalidKitty {
                        reason: "invalid Kitty image height",
                    })?);
            }
            other
                if other.len() == 1 && other.bytes().all(|b| b.is_ascii_alphabetic()) =>
            {
                if !val
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                {
                    return Err(ParityError::InvalidKitty {
                        reason: "invalid value for Kitty header parameter",
                    });
                }
            }
            _ => {
                return Err(ParityError::InvalidKitty {
                    reason: "unknown Kitty header key",
                });
            }
        }
    }

    Ok(parsed)
}

fn estimate_decoded_base64_len(encoded: &[u8]) -> usize {
    let mut padding = 0usize;
    if encoded.ends_with(b"==") {
        padding = 2;
    } else if encoded.ends_with(b"=") {
        padding = 1;
    }
    (encoded.len().saturating_mul(3) / 4).saturating_sub(padding)
}

fn max_base64_len_for(max_decoded_bytes: usize) -> usize {
    // base64 expands 3 bytes -> 4 chars, rounded up to a multiple of 4.
    let triples = max_decoded_bytes.div_ceil(3);
    triples.saturating_mul(4)
}
