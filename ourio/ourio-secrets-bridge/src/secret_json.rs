//! Zeroizing JSON-RPC 2.0 decoder for `RequestSecret` responses.
//!
//! Decodes and unescapes the `"secret"` JSON string directly from a
//! [`Zeroizing<Vec<u8>>`] raw frame into a pre-allocated [`Zeroizing<Vec<u8>>`]
//! so `serde_json`'s unzeroized unescape scratch buffer is never touched for
//! secret material.

use zeroize::Zeroizing;

use crate::error::SecretsBridgeError;
use crate::secret::sanitize_metadata;

const MAX_JSON_DEPTH: usize = 32;
const MAX_ERROR_MESSAGE_CHARS: usize = 256;

struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<u8> {
        let b = self.bytes.get(self.pos).copied()?;
        self.pos += 1;
        Some(b)
    }

    fn skip_ws(&mut self) {
        while let Some(b) = self.peek() {
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn expect_byte(&mut self, expected: u8) -> Result<(), SecretsBridgeError> {
        self.skip_ws();
        if self.bump() == Some(expected) {
            Ok(())
        } else {
            Err(malformed())
        }
    }

    fn parse_hex4(&mut self) -> Result<u16, SecretsBridgeError> {
        let mut val: u16 = 0;
        for _ in 0..4 {
            let b = self.bump().ok_or_else(malformed)?;
            let digit = match b {
                b'0'..=b'9' => u16::from(b - b'0'),
                b'a'..=b'f' => u16::from(b - b'a' + 10),
                b'A'..=b'F' => u16::from(b - b'A' + 10),
                _ => return Err(malformed()),
            };
            val = (val << 4) | digit;
        }
        Ok(val)
    }

    /// Scans ahead from after the opening `"` to find the exact byte length of
    /// the raw JSON string content (stopping before the closing `"`), so the
    /// destination `Zeroizing<Vec<u8>>` can be pre-allocated without ever
    /// reallocating.
    fn measure_string_content_len(&self) -> Result<usize, SecretsBridgeError> {
        let mut i = self.pos;
        while let Some(&b) = self.bytes.get(i) {
            match b {
                b'"' => return Ok(i - self.pos),
                b'\\' => {
                    i += 2;
                    if i > self.bytes.len() {
                        return Err(malformed());
                    }
                }
                0x00..=0x1f => return Err(malformed()),
                _ => i += 1,
            }
        }
        Err(malformed())
    }

    /// Parses a JSON string directly into a pre-allocated
    /// [`Zeroizing<Vec<u8>>`], handling all RFC 8259 escapes including UTF-16
    /// surrogate pairs.
    fn parse_string_zeroizing(&mut self) -> Result<Zeroizing<Vec<u8>>, SecretsBridgeError> {
        self.skip_ws();
        if self.bump() != Some(b'"') {
            return Err(malformed());
        }
        let raw_len = self.measure_string_content_len()?;
        let mut out = Zeroizing::new(Vec::with_capacity(raw_len));
        let mut utf8_buf = Zeroizing::new([0u8; 4]);

        loop {
            let b = self.bump().ok_or_else(malformed)?;
            match b {
                b'"' => break,
                0x00..=0x1f => return Err(malformed()),
                b'\\' => {
                    let esc = self.bump().ok_or_else(malformed)?;
                    match esc {
                        b'"' => out.push(b'"'),
                        b'\\' => out.push(b'\\'),
                        b'/' => out.push(b'/'),
                        b'b' => out.push(0x08),
                        b'f' => out.push(0x0c),
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'u' => {
                            let code1 = self.parse_hex4()?;
                            let ch = if (0xD800..=0xDBFF).contains(&code1) {
                                // High surrogate: must be followed by \uXXXX low surrogate.
                                if self.bump() != Some(b'\\') || self.bump() != Some(b'u') {
                                    return Err(malformed());
                                }
                                let code2 = self.parse_hex4()?;
                                if !(0xDC00..=0xDFFF).contains(&code2) {
                                    return Err(malformed());
                                }
                                let combined = 0x10000
                                    + ((u32::from(code1 - 0xD800) << 10)
                                        | u32::from(code2 - 0xDC00));
                                char::from_u32(combined).ok_or_else(malformed)?
                            } else if (0xDC00..=0xDFFF).contains(&code1) {
                                return Err(malformed());
                            } else {
                                char::from_u32(u32::from(code1)).ok_or_else(malformed)?
                            };
                            let encoded = ch.encode_utf8(&mut *utf8_buf);
                            out.extend_from_slice(encoded.as_bytes());
                        }
                        _ => return Err(malformed()),
                    }
                }
                other => out.push(other),
            }
        }
        if std::str::from_utf8(out.as_slice()).is_err() {
            return Err(malformed());
        }
        Ok(out)
    }

    /// Parses a non-secret JSON string (e.g. key name, `"jsonrpc"`, error
    /// message).
    fn parse_string_non_secret(&mut self) -> Result<String, SecretsBridgeError> {
        let z = self.parse_string_zeroizing()?;
        String::from_utf8(z.to_vec()).map_err(|_| malformed())
    }

    fn parse_u64(&mut self) -> Result<Option<u64>, SecretsBridgeError> {
        self.skip_ws();
        if self.peek() == Some(b'n') {
            self.expect_literal(b"null")?;
            return Ok(None);
        }
        let start = self.pos;
        while let Some(b) = self.peek() {
            if b.is_ascii_digit() {
                self.pos += 1;
            } else {
                break;
            }
        }
        let slice = self.bytes.get(start..self.pos).ok_or_else(malformed)?;
        if slice.is_empty() || (slice.len() > 1 && slice.first() == Some(&b'0')) {
            return Err(malformed());
        }
        let s = std::str::from_utf8(slice).map_err(|_| malformed())?;
        let n = s.parse::<u64>().map_err(|_| malformed())?;
        Ok(Some(n))
    }

    fn parse_i32(&mut self) -> Result<i32, SecretsBridgeError> {
        self.skip_ws();
        let start = self.pos;
        let is_negative = self.peek() == Some(b'-');
        if is_negative {
            self.pos += 1;
        }
        let digits_start = self.pos;
        while let Some(b) = self.peek() {
            if b.is_ascii_digit() {
                self.pos += 1;
            } else {
                break;
            }
        }
        let digits = self
            .bytes
            .get(digits_start..self.pos)
            .ok_or_else(malformed)?;
        if digits.is_empty()
            || (digits.len() > 1 && digits.first() == Some(&b'0'))
            || (is_negative && digits == b"0")
        {
            return Err(malformed());
        }
        let slice = self.bytes.get(start..self.pos).ok_or_else(malformed)?;
        let s = std::str::from_utf8(slice).map_err(|_| malformed())?;
        s.parse::<i32>().map_err(|_| malformed())
    }

    fn expect_literal(&mut self, lit: &[u8]) -> Result<(), SecretsBridgeError> {
        for &expected in lit {
            if self.bump() != Some(expected) {
                return Err(malformed());
            }
        }
        Ok(())
    }

    fn skip_value(&mut self, depth: usize) -> Result<(), SecretsBridgeError> {
        if depth > MAX_JSON_DEPTH {
            return Err(malformed());
        }
        self.skip_ws();
        match self.peek().ok_or_else(malformed)? {
            b'"' => {
                let _ = self.parse_string_zeroizing()?;
                Ok(())
            }
            b'{' => {
                self.pos += 1;
                self.skip_ws();
                if self.peek() == Some(b'}') {
                    self.pos += 1;
                    return Ok(());
                }
                loop {
                    let _ = self.parse_string_zeroizing()?;
                    self.expect_byte(b':')?;
                    self.skip_value(depth + 1)?;
                    self.skip_ws();
                    match self.bump() {
                        Some(b',') => continue,
                        Some(b'}') => return Ok(()),
                        _ => return Err(malformed()),
                    }
                }
            }
            b'[' => {
                self.pos += 1;
                self.skip_ws();
                if self.peek() == Some(b']') {
                    self.pos += 1;
                    return Ok(());
                }
                loop {
                    self.skip_value(depth + 1)?;
                    self.skip_ws();
                    match self.bump() {
                        Some(b',') => continue,
                        Some(b']') => return Ok(()),
                        _ => return Err(malformed()),
                    }
                }
            }
            b't' => self.expect_literal(b"true"),
            b'f' => self.expect_literal(b"false"),
            b'n' => self.expect_literal(b"null"),
            b'-' | b'0'..=b'9' => self.skip_number(),
            _ => Err(malformed()),
        }
    }

    fn skip_number(&mut self) -> Result<(), SecretsBridgeError> {
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.bump() {
            Some(b'0') => {}
            Some(b'1'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(malformed()),
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            let mut has_digit = false;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
                has_digit = true;
            }
            if !has_digit {
                return Err(malformed());
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            let mut has_digit = false;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
                has_digit = true;
            }
            if !has_digit {
                return Err(malformed());
            }
        }
        Ok(())
    }
}

fn malformed() -> SecretsBridgeError {
    SecretsBridgeError::ProtocolError {
        code: -32700,
        message: "malformed JSON-RPC response".to_string(),
    }
}

fn protocol_violation(message: &str) -> SecretsBridgeError {
    SecretsBridgeError::ProtocolError {
        code: -32600,
        message: message.to_string(),
    }
}

fn parse_error_object(cursor: &mut Cursor<'_>) -> Result<(i32, String), SecretsBridgeError> {
    cursor.expect_byte(b'{')?;
    cursor.skip_ws();
    let mut code: Option<i32> = None;
    let mut message: Option<String> = None;
    let mut seen_code = false;
    let mut seen_message = false;

    if cursor.peek() == Some(b'}') {
        return Err(malformed());
    }
    loop {
        let key = cursor.parse_string_non_secret()?;
        cursor.expect_byte(b':')?;
        match key.as_str() {
            "code" => {
                if seen_code {
                    return Err(malformed());
                }
                seen_code = true;
                code = Some(cursor.parse_i32()?);
            }
            "message" => {
                if seen_message {
                    return Err(malformed());
                }
                seen_message = true;
                message = Some(cursor.parse_string_non_secret()?);
            }
            _ => cursor.skip_value(1)?,
        }
        cursor.skip_ws();
        match cursor.bump() {
            Some(b',') => continue,
            Some(b'}') => break,
            _ => return Err(malformed()),
        }
    }
    let code = code.ok_or_else(malformed)?;
    let message = message.ok_or_else(malformed)?;
    Ok((code, sanitize_metadata(&message, MAX_ERROR_MESSAGE_CHARS)))
}

fn parse_secret_result_object(
    cursor: &mut Cursor<'_>,
) -> Result<Zeroizing<Vec<u8>>, SecretsBridgeError> {
    cursor.expect_byte(b'{')?;
    cursor.skip_ws();
    if cursor.peek() == Some(b'}') {
        return Err(malformed());
    }
    let mut secret: Option<Zeroizing<Vec<u8>>> = None;
    let mut seen_secret = false;
    loop {
        let key = cursor.parse_string_non_secret()?;
        cursor.expect_byte(b':')?;
        if key == "secret" {
            if seen_secret {
                return Err(malformed());
            }
            seen_secret = true;
            secret = Some(cursor.parse_string_zeroizing()?);
        } else {
            cursor.skip_value(1)?;
        }
        cursor.skip_ws();
        match cursor.bump() {
            Some(b',') => continue,
            Some(b'}') => break,
            _ => return Err(malformed()),
        }
    }
    secret.ok_or_else(malformed)
}

/// Decodes a JSON-RPC 2.0 `RequestSecret` response directly from `raw` into a
/// zeroizing secret byte buffer without using `serde_json` unescape buffers.
pub(crate) fn decode_secret_json_rpc(
    raw: Zeroizing<Vec<u8>>,
    expected_id: u64,
) -> Result<Zeroizing<Vec<u8>>, SecretsBridgeError> {
    if std::str::from_utf8(raw.as_slice()).is_err() {
        return Err(malformed());
    }

    let mut cursor = Cursor::new(raw.as_slice());
    cursor.expect_byte(b'{')?;
    cursor.skip_ws();
    if cursor.peek() == Some(b'}') {
        return Err(malformed());
    }

    let mut jsonrpc: Option<String> = None;
    let mut seen_jsonrpc = false;
    let mut id: Option<Option<u64>> = None;
    let mut seen_id = false;
    let mut result_secret: Option<Zeroizing<Vec<u8>>> = None;
    let mut has_result = false;
    let mut seen_result = false;
    let mut error_obj: Option<(i32, String)> = None;
    let mut has_error = false;
    let mut seen_error = false;

    loop {
        let key = cursor.parse_string_non_secret()?;
        cursor.expect_byte(b':')?;
        match key.as_str() {
            "jsonrpc" => {
                if seen_jsonrpc {
                    return Err(malformed());
                }
                seen_jsonrpc = true;
                jsonrpc = Some(cursor.parse_string_non_secret()?);
            }
            "id" => {
                if seen_id {
                    return Err(malformed());
                }
                seen_id = true;
                id = Some(cursor.parse_u64()?);
            }
            "result" => {
                if seen_result {
                    return Err(malformed());
                }
                seen_result = true;
                cursor.skip_ws();
                if cursor.peek() == Some(b'n') {
                    cursor.expect_literal(b"null")?;
                } else {
                    has_result = true;
                    result_secret = Some(parse_secret_result_object(&mut cursor)?);
                }
            }
            "error" => {
                if seen_error {
                    return Err(malformed());
                }
                seen_error = true;
                cursor.skip_ws();
                if cursor.peek() == Some(b'n') {
                    cursor.expect_literal(b"null")?;
                } else {
                    has_error = true;
                    error_obj = Some(parse_error_object(&mut cursor)?);
                }
            }
            _ => cursor.skip_value(1)?,
        }
        cursor.skip_ws();
        match cursor.bump() {
            Some(b',') => continue,
            Some(b'}') => break,
            _ => return Err(malformed()),
        }
    }

    cursor.skip_ws();
    if cursor.peek().is_some() {
        return Err(malformed());
    }

    if jsonrpc.as_deref() != Some("2.0") {
        return Err(protocol_violation("invalid JSON-RPC version"));
    }
    if id != Some(Some(expected_id)) {
        return Err(protocol_violation("JSON-RPC response id mismatch"));
    }
    if has_result == has_error {
        return Err(protocol_violation(
            "JSON-RPC response must contain exactly one of result or error",
        ));
    }

    if let Some((code, message)) = error_obj {
        return Err(SecretsBridgeError::ProtocolError { code, message });
    }
    result_secret.ok_or_else(malformed)
}
