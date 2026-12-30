//! The few parts of the protocol-buffer format the link needs.
//!
//! Reading never panics and never allocates more than the message itself.

/// The message is not valid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Malformed;

/// One field's value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value<'a> {
    /// Whole numbers and booleans.
    Varint(u64),
    /// `fixed32` and `float`.
    Fixed32(u32),
    /// `fixed64` and `double`.
    Fixed64(u64),
    /// Text, bytes and nested messages.
    Bytes(&'a [u8]),
}

impl<'a> Value<'a> {
    /// As a boolean.
    pub fn bool(self) -> Result<bool, Malformed> {
        self.u64().map(|v| v != 0)
    }

    /// As an unsigned number.
    pub fn u64(self) -> Result<u64, Malformed> {
        if let Self::Varint(v) = self { Ok(v) } else { Err(Malformed) }
    }

    /// As an unsigned number that must fit 32 bits.
    pub fn u32(self) -> Result<u32, Malformed> {
        self.u64()?.try_into().map_err(|_| Malformed)
    }

    /// As a `sint32`.
    pub fn sint32(self) -> Result<i32, Malformed> {
        let v = self.u32()?;
        Ok((v >> 1) as i32 ^ -((v & 1) as i32))
    }

    /// As a `fixed32`.
    pub fn fixed32(self) -> Result<u32, Malformed> {
        if let Self::Fixed32(v) = self { Ok(v) } else { Err(Malformed) }
    }

    /// As a finite `float`.
    pub fn float(self) -> Result<f32, Malformed> {
        Some(f32::from_bits(self.fixed32()?)).filter(|v| v.is_finite()).ok_or(Malformed)
    }

    /// As bytes.
    pub fn bytes(self) -> Result<&'a [u8], Malformed> {
        if let Self::Bytes(v) = self { Ok(v) } else { Err(Malformed) }
    }

    /// As text.
    pub fn text(self) -> Result<&'a str, Malformed> {
        std::str::from_utf8(self.bytes()?).map_err(|_| Malformed)
    }
}

/// Reads the fields of a message in order. Stops after the first error.
#[derive(Clone, Debug)]
pub struct Fields<'a>(&'a [u8]);

impl<'a> Fields<'a> {
    /// Starts reading.
    pub fn new(message: &'a [u8]) -> Self {
        Self(message)
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], Malformed> {
        let (head, rest) = self.0.split_at_checked(n).ok_or(Malformed)?;
        self.0 = rest;
        Ok(head)
    }

    fn varint(&mut self) -> Result<u64, Malformed> {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let byte = self.take(1)?[0];
            // The tenth byte has room for one bit only.
            if shift == 63 && byte > 1 {
                return Err(Malformed);
            }
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(Malformed)
    }

    fn field(&mut self) -> Result<(u32, Value<'a>), Malformed> {
        let tag = u32::try_from(self.varint()?).map_err(|_| Malformed)?;
        if tag >> 3 == 0 {
            return Err(Malformed);
        }
        let value = match tag & 7 {
            0 => Value::Varint(self.varint()?),
            1 => Value::Fixed64(u64::from_le_bytes(self.take(8)?.try_into().map_err(|_| Malformed)?)),
            2 => {
                let length = usize::try_from(self.varint()?).map_err(|_| Malformed)?;
                Value::Bytes(self.take(length)?)
            }
            5 => Value::Fixed32(u32::from_le_bytes(self.take(4)?.try_into().map_err(|_| Malformed)?)),
            _ => return Err(Malformed),
        };
        Ok((tag >> 3, value))
    }
}

impl<'a> Iterator for Fields<'a> {
    type Item = Result<(u32, Value<'a>), Malformed>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.0.is_empty() {
            return None;
        }
        let field = self.field();
        if field.is_err() {
            self.0 = &[];
        }
        Some(field)
    }
}

/// Builds a message. Fields equal to their default are left out, as the format allows.
#[derive(Clone, Debug, Default)]
pub struct Writer(Vec<u8>);

impl Writer {
    /// An empty message.
    pub fn new() -> Self {
        Self::default()
    }

    /// The finished message.
    pub fn done(self) -> Vec<u8> {
        self.0
    }

    fn varint(&mut self, mut v: u64) {
        while v >= 0x80 {
            self.0.push(v as u8 | 0x80);
            v >>= 7;
        }
        self.0.push(v as u8);
    }

    /// A whole number.
    pub fn uint(mut self, field: u32, v: u32) -> Self {
        if v != 0 {
            self.varint(u64::from(field << 3));
            self.varint(u64::from(v));
        }
        self
    }

    /// A boolean.
    pub fn bool(self, field: u32, v: bool) -> Self {
        self.uint(field, u32::from(v))
    }

    /// A `fixed32`, always written: entity keys must be present.
    pub fn fixed32(mut self, field: u32, v: u32) -> Self {
        self.varint(u64::from(field << 3 | 5));
        self.0.extend(v.to_le_bytes());
        self
    }

    /// A `float`.
    pub fn float(self, field: u32, v: f32) -> Self {
        if v == 0.0 { self } else { self.fixed32(field, v.to_bits()) }
    }

    /// Bytes or a nested message, written even if empty.
    pub fn bytes(mut self, field: u32, v: &[u8]) -> Self {
        self.varint(u64::from(field << 3 | 2));
        self.varint(v.len() as u64);
        self.0.extend(v);
        self
    }

    /// Text.
    pub fn text(self, field: u32, v: &str) -> Self {
        if v.is_empty() { self } else { self.bytes(field, v.as_bytes()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_bytes() {
        // Examples from the protocol-buffer encoding guide: 150 in field 1, "testing" in field 2.
        assert_eq!(Writer::new().uint(1, 150).done(), [0x08, 0x96, 0x01]);
        let text = [0x12, 7, b't', b'e', b's', b't', b'i', b'n', b'g'];
        assert_eq!(Writer::new().text(2, "testing").done(), text);
        assert_eq!(Fields::new(&text).next(), Some(Ok((2, Value::Bytes(b"testing")))));
        for (raw, value) in [(0, 0), (1, -1), (2, 1), (3, -2), (u32::MAX, i32::MIN), (u32::MAX - 1, i32::MAX)] {
            assert_eq!(Value::Varint(u64::from(raw)).sint32(), Ok(value));
        }
    }

    #[test]
    fn damaged_messages_are_refused() {
        let bad: [&[u8]; 9] = [
            &[0x08],                                                             // no value
            &[0x80],                                                             // unfinished tag
            &[0x00, 1],                                                          // field zero
            &[0x12, 5, 1, 2],                                                    // longer than the message
            &[0x12, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 1],    // enormous length
            &[0x08, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f], // more than 64 bits
            &[0x0b],                                                             // old group type
            &[0x0d, 1, 2, 3],                                                    // short fixed32
            &[0x09, 1, 2, 3, 4, 5, 6, 7],                                        // short fixed64
        ];
        for message in bad {
            let read: Vec<_> = Fields::new(message).collect();
            assert_eq!(read, [Err(Malformed)], "{message:x?}");
        }
        assert_eq!(Value::Fixed32(f32::NAN.to_bits()).float(), Err(Malformed));
        assert_eq!(Value::Bytes(&[0xff]).text(), Err(Malformed));
        assert_eq!(Value::Varint(1 << 32).u32(), Err(Malformed));
        assert_eq!(Value::Varint(1).text(), Err(Malformed));
    }
}
