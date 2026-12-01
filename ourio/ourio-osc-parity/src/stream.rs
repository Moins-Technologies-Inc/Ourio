//! Bounded streaming escape-sequence framer for 7-bit, UTF-8 C1, and 8-bit C1 OSC/APC frames.

use crate::error::ParityError;

const ESC: u8 = 0x1B;
const BEL: u8 = 0x07;
const CAN: u8 = 0x18;
const SUB: u8 = 0x1A;
const C1_OSC: u8 = 0x9D;
const C1_APC: u8 = 0x9F;
const C1_ST: u8 = 0x9C;
const UTF8_C1_LEAD: u8 = 0xC2;

/// A raw, complete escape-sequence frame extracted from a PTY byte stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RawFrame {
    /// An Operating System Command (`ESC ] ...`, `0xC2 0x9D ...`, or `0x9D ...`) payload without delimiters.
    Osc(Vec<u8>),
    /// An Application Program Command (`ESC _ ...`, `0xC2 0x9F ...`, or `0x9F ...`) payload without delimiters.
    Apc(Vec<u8>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParserState {
    Ground,
    Escape,
    Osc,
    OscEsc,
    Apc,
    ApcEsc,
    Overflow { is_osc: bool, saw_esc: bool },
}

/// Byte-by-byte streaming parser that extracts bounded OSC and APC frames.
///
/// Ordinary terminal text outside escape sequences is ignored immediately and never
/// buffered, ensuring raw command text is never retained. Multi-byte UTF-8 continuation
/// bytes (`0x80..=0xBF` following `0xC3..=0xF4`) never trigger C1 control delimiters.
///
/// # Examples
///
/// ```
/// use ourio_osc_parity::{RawFrame, StreamParser};
///
/// let mut parser = StreamParser::new(4096);
/// let frames = parser.push(b"hello\x1b]7;file:///tmp\x07world");
/// assert_eq!(frames.len(), 1);
/// assert_eq!(frames.first(), Some(&Ok(RawFrame::Osc(b"7;file:///tmp".to_vec()))));
/// ```
#[derive(Debug, Clone)]
pub struct StreamParser {
    state: ParserState,
    buf: Vec<u8>,
    max_sequence_bytes: usize,
    utf8_cont_remaining: u8,
    pending_c2: bool,
}

impl StreamParser {
    /// Creates a new streaming parser with the given maximum frame buffer size.
    #[must_use]
    pub fn new(max_sequence_bytes: usize) -> Self {
        Self {
            state: ParserState::Ground,
            buf: Vec::new(),
            max_sequence_bytes,
            utf8_cont_remaining: 0,
            pending_c2: false,
        }
    }

    /// Feeds an arbitrary chunk of bytes and returns all completed frames or overflow errors.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<Result<RawFrame, ParityError>> {
        let mut out = Vec::new();
        for &byte in bytes {
            self.step(byte, &mut out);
        }
        out
    }

    /// Clears any in-flight partial sequence state and reclaims buffer capacity.
    pub fn reset(&mut self) {
        self.abort_to_ground();
    }

    fn abort_to_ground(&mut self) {
        self.state = ParserState::Ground;
        self.buf = Vec::new();
        self.utf8_cont_remaining = 0;
        self.pending_c2 = false;
    }

    fn dispatch_escape(&mut self, byte: u8) {
        self.utf8_cont_remaining = 0;
        self.pending_c2 = false;
        match byte {
            b']' => {
                self.buf = Vec::new();
                self.state = ParserState::Osc;
            }
            b'_' => {
                self.buf = Vec::new();
                self.state = ParserState::Apc;
            }
            ESC => {
                self.state = ParserState::Escape;
            }
            CAN | SUB => {
                self.abort_to_ground();
            }
            _ => {
                self.state = ParserState::Ground;
            }
        }
    }

    fn step(&mut self, byte: u8, out: &mut Vec<Result<RawFrame, ParityError>>) {
        if matches!(byte, CAN | SUB) {
            self.abort_to_ground();
            return;
        }

        match self.state {
            ParserState::Ground => self.step_ground(byte),
            ParserState::Escape => self.dispatch_escape(byte),
            ParserState::Osc => self.step_payload(byte, true, out),
            ParserState::Apc => self.step_payload(byte, false, out),
            ParserState::OscEsc => self.step_payload_esc(byte, true, out),
            ParserState::ApcEsc => self.step_payload_esc(byte, false, out),
            ParserState::Overflow { is_osc, saw_esc } => {
                self.step_overflow(byte, is_osc, saw_esc, out);
            }
        }
    }

    fn step_ground(&mut self, byte: u8) {
        if self.pending_c2 {
            self.pending_c2 = false;
            match byte {
                C1_OSC => {
                    self.buf = Vec::new();
                    self.state = ParserState::Osc;
                    return;
                }
                C1_APC => {
                    self.buf = Vec::new();
                    self.state = ParserState::Apc;
                    return;
                }
                b if is_utf8_cont(b) => return,
                _ => {}
            }
        }

        if self.utf8_cont_remaining > 0 {
            if is_utf8_cont(byte) {
                self.utf8_cont_remaining -= 1;
                return;
            }
            self.utf8_cont_remaining = 0;
        }

        match byte {
            ESC => self.state = ParserState::Escape,
            UTF8_C1_LEAD => self.pending_c2 = true,
            C1_OSC => {
                self.buf = Vec::new();
                self.state = ParserState::Osc;
            }
            C1_APC => {
                self.buf = Vec::new();
                self.state = ParserState::Apc;
            }
            b => self.utf8_cont_remaining = utf8_continuation_count(b),
        }
    }

    fn step_payload(
        &mut self,
        byte: u8,
        is_osc: bool,
        out: &mut Vec<Result<RawFrame, ParityError>>,
    ) {
        if self.pending_c2 {
            self.pending_c2 = false;
            if byte == C1_ST {
                let payload = std::mem::take(&mut self.buf);
                self.state = ParserState::Ground;
                out.push(Ok(make_frame(is_osc, payload)));
                return;
            }
            if is_utf8_cont(byte) {
                self.push_byte(UTF8_C1_LEAD, is_osc);
                if matches!(self.state, ParserState::Osc | ParserState::Apc) {
                    self.push_byte(byte, is_osc);
                }
                return;
            }
            self.push_byte(UTF8_C1_LEAD, is_osc);
            if matches!(self.state, ParserState::Overflow { .. }) {
                self.step(byte, out);
                return;
            }
        }

        if self.utf8_cont_remaining > 0 {
            if is_utf8_cont(byte) {
                self.utf8_cont_remaining -= 1;
                self.push_byte(byte, is_osc);
                return;
            }
            self.utf8_cont_remaining = 0;
        }

        match byte {
            BEL if is_osc => {
                let payload = std::mem::take(&mut self.buf);
                self.state = ParserState::Ground;
                out.push(Ok(make_frame(is_osc, payload)));
            }
            C1_ST => {
                let payload = std::mem::take(&mut self.buf);
                self.state = ParserState::Ground;
                out.push(Ok(make_frame(is_osc, payload)));
            }
            ESC => {
                self.state = if is_osc {
                    ParserState::OscEsc
                } else {
                    ParserState::ApcEsc
                };
            }
            UTF8_C1_LEAD => {
                self.pending_c2 = true;
            }
            b => {
                self.utf8_cont_remaining = utf8_continuation_count(b);
                self.push_byte(b, is_osc);
            }
        }
    }

    fn step_payload_esc(
        &mut self,
        byte: u8,
        is_osc: bool,
        out: &mut Vec<Result<RawFrame, ParityError>>,
    ) {
        if byte == b'\\' {
            let payload = std::mem::take(&mut self.buf);
            self.state = ParserState::Ground;
            self.utf8_cont_remaining = 0;
            self.pending_c2 = false;
            out.push(Ok(make_frame(is_osc, payload)));
        } else {
            self.buf = Vec::new();
            self.dispatch_escape(byte);
        }
    }

    fn step_overflow(
        &mut self,
        byte: u8,
        is_osc: bool,
        saw_esc: bool,
        out: &mut Vec<Result<RawFrame, ParityError>>,
    ) {
        if saw_esc {
            if byte == b'\\' {
                self.abort_to_ground();
                out.push(Err(ParityError::SequenceTooLong {
                    limit: self.max_sequence_bytes,
                }));
            } else {
                out.push(Err(ParityError::SequenceTooLong {
                    limit: self.max_sequence_bytes,
                }));
                self.buf = Vec::new();
                self.dispatch_escape(byte);
            }
            return;
        }

        if self.pending_c2 {
            self.pending_c2 = false;
            if byte == C1_ST {
                self.abort_to_ground();
                out.push(Err(ParityError::SequenceTooLong {
                    limit: self.max_sequence_bytes,
                }));
                return;
            }
            if is_utf8_cont(byte) {
                return;
            }
        }

        if self.utf8_cont_remaining > 0 {
            if is_utf8_cont(byte) {
                self.utf8_cont_remaining -= 1;
                return;
            }
            self.utf8_cont_remaining = 0;
        }

        match byte {
            ESC => {
                self.state = ParserState::Overflow {
                    is_osc,
                    saw_esc: true,
                };
            }
            C1_ST => {
                self.abort_to_ground();
                out.push(Err(ParityError::SequenceTooLong {
                    limit: self.max_sequence_bytes,
                }));
            }
            BEL if is_osc => {
                self.abort_to_ground();
                out.push(Err(ParityError::SequenceTooLong {
                    limit: self.max_sequence_bytes,
                }));
            }
            UTF8_C1_LEAD => {
                self.pending_c2 = true;
            }
            b => {
                self.utf8_cont_remaining = utf8_continuation_count(b);
            }
        }
    }

    fn push_byte(&mut self, byte: u8, is_osc: bool) {
        if self.buf.len() >= self.max_sequence_bytes {
            self.buf = Vec::new();
            self.state = ParserState::Overflow {
                is_osc,
                saw_esc: byte == ESC,
            };
        } else {
            self.buf.push(byte);
        }
    }
}

const fn make_frame(is_osc: bool, payload: Vec<u8>) -> RawFrame {
    if is_osc {
        RawFrame::Osc(payload)
    } else {
        RawFrame::Apc(payload)
    }
}

const fn is_utf8_cont(byte: u8) -> bool {
    matches!(byte, 0x80..=0xBF)
}

const fn utf8_continuation_count(byte: u8) -> u8 {
    match byte {
        0xC3..=0xDF => 1,
        0xE0..=0xEF => 2,
        0xF0..=0xF4 => 3,
        _ => 0,
    }
}
