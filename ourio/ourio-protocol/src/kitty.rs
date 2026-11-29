//! Strict Kitty graphics protocol (`APC G <control>;<payload>`) validator.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

use crate::capability::ProtocolLimits;
use crate::error::DropReason;

/// Kitty graphics command action (`a=`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KittyAction {
    /// Transmit image data (`a=t`, default).
    Transmit,
    /// Transmit and display image (`a=T`).
    TransmitAndDisplay,
    /// Query terminal graphics support (`a=q`).
    Query,
    /// Display a previously transmitted image (`a=p`).
    Put,
    /// Delete images or placements (`a=d`).
    Delete,
    /// Transmit animation frame data (`a=f`).
    Frame,
    /// Control animation playback (`a=a`).
    Animate,
    /// Compose animation frames (`a=c`).
    Compose,
}

/// Kitty graphics payload transmission medium (`t=`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KittyTransmissionMedium {
    /// Direct inline base64 data (`t=d`, default).
    Direct,
    /// Regular local file path (`t=f`) — rejected by default for untrusted PTYs.
    File,
    /// Temporary local file path (`t=t`) — rejected by default for untrusted PTYs.
    TempFile,
    /// POSIX shared memory object (`t=s`) — rejected by default for untrusted PTYs.
    SharedMemory,
}

/// Validated Kitty graphics protocol command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KittyGraphicsCommand {
    /// Command action (`a=`).
    pub action: KittyAction,
    /// Optional pixel/image format (`f=`: 24, 32, or 100).
    pub format: Option<u32>,
    /// Transmission medium (`t=`).
    pub medium: KittyTransmissionMedium,
    /// Optional image identifier (`i=`).
    pub image_id: Option<u32>,
    /// Optional image width in pixels (`s=`).
    pub width: Option<u32>,
    /// Optional image height in pixels (`v=`).
    pub height: Option<u32>,
    /// Whether additional chunks follow (`m=1`).
    pub more_chunks: bool,
    /// Decoded base64 payload bytes (bounded by `kitty_max_payload_bytes`).
    pub payload: Vec<u8>,
}

pub(crate) fn parse_kitty_graphics(
    raw: &[u8],
    allow_file_transfer: bool,
    limits: &ProtocolLimits,
    used_images: usize,
    in_flight_action: Option<KittyAction>,
) -> Result<KittyGraphicsCommand, DropReason> {
    let max_total = limits
        .kitty_max_header_bytes
        .saturating_add(limits.kitty_max_payload_bytes)
        .saturating_add(2);
    if raw.len() > max_total {
        return Err(DropReason::PayloadTooLarge);
    }

    for &b in raw {
        if b == 0 {
            return Err(DropReason::NulByte);
        }
        if b < 0x20 || b == 0x7f {
            return Err(DropReason::ControlCharacter);
        }
    }

    let (&first, rest) = raw.split_first().ok_or(DropReason::MalformedSyntax)?;
    if first != b'G' {
        return Err(DropReason::MalformedSyntax);
    }

    let (header_bytes, payload_bytes) = match rest.iter().position(|&b| b == b';') {
        Some(idx) => (
            rest.get(..idx).ok_or(DropReason::MalformedSyntax)?,
            rest.get(idx.saturating_add(1)..)
                .ok_or(DropReason::MalformedSyntax)?,
        ),
        None => (rest, &[][..]),
    };

    if header_bytes.len() > limits.kitty_max_header_bytes {
        return Err(DropReason::PayloadTooLarge);
    }
    if payload_bytes.len() > limits.kitty_max_payload_bytes {
        return Err(DropReason::PayloadTooLarge);
    }

    let header =
        std::str::from_utf8(header_bytes).map_err(|_| DropReason::InvalidUtf8)?;
    let is_continuation = in_flight_action.is_some();
    let mut action = in_flight_action.unwrap_or(KittyAction::Transmit);
    let mut format = None;
    let mut medium = KittyTransmissionMedium::Direct;
    let mut has_medium = false;
    let mut image_id = None;
    let mut width = None;
    let mut height = None;
    let mut more_chunks = false;
    let mut seen_keys: u64 = 0;

    if !header.is_empty() {
        for pair in header.split(',') {
            let (key, val) = pair.split_once('=').ok_or(DropReason::MalformedSyntax)?;
            if key.len() != 1 || val.is_empty() {
                return Err(DropReason::MalformedSyntax);
            }
            let key_byte = key
                .as_bytes()
                .first()
                .copied()
                .ok_or(DropReason::MalformedSyntax)?;
            let bit_idx = match key_byte {
                b'a'..=b'z' => u32::from(key_byte - b'a'),
                b'A'..=b'Z' => 26 + u32::from(key_byte - b'A'),
                _ => return Err(DropReason::MalformedSyntax),
            };
            let mask = 1u64 << bit_idx;
            if (seen_keys & mask) != 0 {
                return Err(DropReason::MalformedSyntax);
            }
            seen_keys |= mask;

            if let Some(in_flight) = in_flight_action {
                match key {
                    "m" => match val {
                        "0" => more_chunks = false,
                        "1" => more_chunks = true,
                        _ => return Err(DropReason::MalformedSyntax),
                    },
                    "q" => {
                        if !val.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
                            return Err(DropReason::MalformedSyntax);
                        }
                    }
                    "a" if in_flight == KittyAction::Frame && val == "f" => {
                        action = KittyAction::Frame;
                    }
                    _ => return Err(DropReason::MalformedSyntax),
                }
                continue;
            }

            match key {
                "a" => action = parse_action(val)?,
                "f" => {
                    let parsed = val
                        .parse::<u32>()
                        .map_err(|_| DropReason::MalformedSyntax)?;
                    if !matches!(parsed, 24 | 32 | 100) {
                        return Err(DropReason::MalformedSyntax);
                    }
                    format = Some(parsed);
                }
                "t" => {
                    has_medium = true;
                    medium = parse_medium(val)?;
                    if medium != KittyTransmissionMedium::Direct && !allow_file_transfer {
                        return Err(DropReason::UnsupportedTransmissionMedium);
                    }
                }
                "i" => {
                    image_id = Some(
                        val.parse::<u32>()
                            .map_err(|_| DropReason::MalformedSyntax)?,
                    );
                }
                "s" => {
                    width = Some(
                        val.parse::<u32>()
                            .map_err(|_| DropReason::MalformedSyntax)?,
                    );
                }
                "v" => {
                    height = Some(
                        val.parse::<u32>()
                            .map_err(|_| DropReason::MalformedSyntax)?,
                    );
                }
                "m" => match val {
                    "0" => more_chunks = false,
                    "1" => more_chunks = true,
                    _ => return Err(DropReason::MalformedSyntax),
                },
                "o" => {
                    // Zlib compression (o=z) is rejected because bounded decompression
                    // is not performed at the protocol trust-boundary gate.
                    return Err(DropReason::MalformedSyntax);
                }
                // Recognized non-privileged placement/quiet keys
                "q" | "x" | "y" | "w" | "h" | "c" | "r" | "p" | "d" | "S" | "O" | "z"
                | "C" | "U" | "X" | "Y" | "I" => {
                    if !val.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
                        return Err(DropReason::MalformedSyntax);
                    }
                }
                _ => return Err(DropReason::MalformedSyntax),
            }
        }
    }

    if medium != KittyTransmissionMedium::Direct && !allow_file_transfer {
        return Err(DropReason::UnsupportedTransmissionMedium);
    }

    let is_image_alloc = matches!(
        action,
        KittyAction::Transmit | KittyAction::TransmitAndDisplay | KittyAction::Frame
    );
    let is_payload_action = is_image_alloc || action == KittyAction::Query;

    if more_chunks && (medium != KittyTransmissionMedium::Direct || !is_image_alloc) {
        return Err(DropReason::MalformedSyntax);
    }

    if !is_continuation
        && !is_payload_action
        && (!payload_bytes.is_empty() || format.is_some() || has_medium || more_chunks)
    {
        return Err(DropReason::MalformedSyntax);
    }

    if is_image_alloc && !is_continuation && used_images >= limits.kitty_max_images {
        return Err(DropReason::ImageCountQuotaExceeded);
    }

    let decoded = if payload_bytes.is_empty() {
        Vec::new()
    } else {
        STANDARD
            .decode(payload_bytes)
            .map_err(|_| DropReason::InvalidBase64)?
    };

    if !is_continuation {
        if is_payload_action {
            validate_initial_transmit_dimensions(
                format, medium, width, height, &decoded, limits,
            )?;
        } else {
            validate_optional_dimensions(width, height, limits.kitty_max_pixels)?;
        }
    }

    Ok(KittyGraphicsCommand {
        action,
        format,
        medium,
        image_id,
        width,
        height,
        more_chunks,
        payload: decoded,
    })
}

fn validate_optional_dimensions(
    width: Option<u32>,
    height: Option<u32>,
    max_pixels: u64,
) -> Result<(), DropReason> {
    for axis in [width, height].into_iter().flatten() {
        if axis == 0 {
            return Err(DropReason::MalformedSyntax);
        }
        if u64::from(axis) > max_pixels {
            return Err(DropReason::PixelQuotaExceeded);
        }
    }
    if let (Some(w), Some(h)) = (width, height) {
        let pixels = u64::from(w)
            .checked_mul(u64::from(h))
            .ok_or(DropReason::PixelQuotaExceeded)?;
        if pixels > max_pixels {
            return Err(DropReason::PixelQuotaExceeded);
        }
    }
    Ok(())
}

fn validate_initial_transmit_dimensions(
    format: Option<u32>,
    medium: KittyTransmissionMedium,
    width: Option<u32>,
    height: Option<u32>,
    decoded: &[u8],
    limits: &ProtocolLimits,
) -> Result<(), DropReason> {
    validate_optional_dimensions(width, height, limits.kitty_max_pixels)?;

    if format == Some(100) {
        if medium == KittyTransmissionMedium::Direct {
            validate_png_ihdr(decoded, limits.kitty_max_pixels)?;
        }
        return Ok(());
    }

    let (Some(w), Some(h)) = (width, height) else {
        return Err(DropReason::MalformedSyntax);
    };
    let pixels = u64::from(w)
        .checked_mul(u64::from(h))
        .ok_or(DropReason::PixelQuotaExceeded)?;
    let bytes_per_pixel: u64 = if format == Some(24) { 3 } else { 4 };
    let decoded_image_bytes = pixels
        .checked_mul(bytes_per_pixel)
        .ok_or(DropReason::PayloadTooLarge)?;
    if decoded_image_bytes > limits.kitty_max_payload_bytes as u64 {
        return Err(DropReason::PayloadTooLarge);
    }
    Ok(())
}

fn validate_png_ihdr(decoded: &[u8], max_pixels: u64) -> Result<(), DropReason> {
    const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    const IHDR_LEN: [u8; 4] = 13u32.to_be_bytes();

    let header = decoded.get(..24).ok_or(DropReason::MalformedSyntax)?;
    if header.get(..8) != Some(&PNG_MAGIC[..])
        || header.get(8..12) != Some(&IHDR_LEN[..])
        || header.get(12..16) != Some(&b"IHDR"[..])
    {
        return Err(DropReason::MalformedSyntax);
    }
    let width_bytes: [u8; 4] = header
        .get(16..20)
        .and_then(|s| s.try_into().ok())
        .ok_or(DropReason::MalformedSyntax)?;
    let height_bytes: [u8; 4] = header
        .get(20..24)
        .and_then(|s| s.try_into().ok())
        .ok_or(DropReason::MalformedSyntax)?;
    let ihdr_width = u32::from_be_bytes(width_bytes);
    let ihdr_height = u32::from_be_bytes(height_bytes);
    if ihdr_width == 0 || ihdr_height == 0 {
        return Err(DropReason::MalformedSyntax);
    }
    let pixels = u64::from(ihdr_width)
        .checked_mul(u64::from(ihdr_height))
        .ok_or(DropReason::PixelQuotaExceeded)?;
    if pixels > max_pixels {
        return Err(DropReason::PixelQuotaExceeded);
    }
    Ok(())
}

fn parse_action(val: &str) -> Result<KittyAction, DropReason> {
    match val {
        "t" => Ok(KittyAction::Transmit),
        "T" => Ok(KittyAction::TransmitAndDisplay),
        "q" => Ok(KittyAction::Query),
        "p" => Ok(KittyAction::Put),
        "d" => Ok(KittyAction::Delete),
        "f" => Ok(KittyAction::Frame),
        "a" => Ok(KittyAction::Animate),
        "c" => Ok(KittyAction::Compose),
        _ => Err(DropReason::MalformedSyntax),
    }
}

fn parse_medium(val: &str) -> Result<KittyTransmissionMedium, DropReason> {
    match val {
        "d" => Ok(KittyTransmissionMedium::Direct),
        "f" => Ok(KittyTransmissionMedium::File),
        "t" => Ok(KittyTransmissionMedium::TempFile),
        "s" => Ok(KittyTransmissionMedium::SharedMemory),
        _ => Err(DropReason::UnsupportedTransmissionMedium),
    }
}
