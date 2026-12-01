//! Zero-allocation stack cursor over a fixed byte slice.

use crate::error::InputError;

/// Zero-allocation stack cursor over a fixed byte slice.
pub(crate) struct StackWriter<'a> {
    buf: &'a mut [u8],
    pos: usize,
}

impl<'a> StackWriter<'a> {
    pub(crate) fn new(buf: &'a mut [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    pub(crate) const fn len(&self) -> usize {
        self.pos
    }

    pub(crate) fn push_byte(&mut self, byte: u8) -> Result<(), InputError> {
        let Some(slot) = self.buf.get_mut(self.pos) else {
            return Err(InputError::BufferTooSmall {
                required: self.pos.saturating_add(1),
                capacity: self.buf.len(),
            });
        };
        *slot = byte;
        self.pos += 1;
        Ok(())
    }

    pub(crate) fn push_bytes(&mut self, bytes: &[u8]) -> Result<(), InputError> {
        let end = self.pos.saturating_add(bytes.len());
        let Some(dst) = self.buf.get_mut(self.pos..end) else {
            return Err(InputError::BufferTooSmall {
                required: end,
                capacity: self.buf.len(),
            });
        };
        dst.copy_from_slice(bytes);
        self.pos = end;
        Ok(())
    }

    pub(crate) fn push_u32(&mut self, mut value: u32) -> Result<(), InputError> {
        let mut digits = [0u8; 10];
        let mut count = 0usize;
        if value == 0 {
            return self.push_byte(b'0');
        }
        while value > 0 {
            if let Some(slot) = digits.get_mut(count) {
                *slot = b'0' + (value % 10) as u8;
                count += 1;
            }
            value /= 10;
        }
        while count > 0 {
            count -= 1;
            if let Some(&digit) = digits.get(count) {
                self.push_byte(digit)?;
            }
        }
        Ok(())
    }
}
