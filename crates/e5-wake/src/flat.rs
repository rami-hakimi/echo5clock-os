//! Reads the FlatBuffers format, as far as models need it. Every access is checked.

use crate::Refused;

fn cut() -> Refused {
    Refused::new("damaged file")
}

/// A place in the file.
#[derive(Clone, Copy, Debug)]
pub struct At<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> At<'a> {
    /// The file's main table.
    pub fn root(data: &'a [u8]) -> Result<Self, Refused> {
        Self { data, pos: 0 }.follow()
    }

    fn bytes(&self, n: usize) -> Result<&'a [u8], Refused> {
        self.pos.checked_add(n).and_then(|end| self.data.get(self.pos..end)).ok_or_else(cut)
    }

    fn plus(self, n: usize) -> Result<Self, Refused> {
        Ok(Self { pos: self.pos.checked_add(n).ok_or_else(cut)?, ..self })
    }

    fn u16(self) -> Result<u16, Refused> {
        Ok(u16::from_le_bytes(self.bytes(2)?.try_into().map_err(|_| cut())?))
    }

    fn u32(self) -> Result<u32, Refused> {
        Ok(u32::from_le_bytes(self.bytes(4)?.try_into().map_err(|_| cut())?))
    }

    fn follow(self) -> Result<Self, Refused> {
        self.plus(self.u32()? as usize)
    }

    /// A field of a table, if it is present.
    fn field(self, number: usize) -> Result<Option<Self>, Refused> {
        let back = self.u32()? as i32;
        let start = i64::try_from(self.pos).map_err(|_| cut())? - i64::from(back);
        let list = Self { pos: usize::try_from(start).map_err(|_| cut())?, ..self };
        let entry = 4 + 2 * number;
        if entry + 2 > usize::from(list.u16()?) {
            return Ok(None);
        }
        let offset = list.plus(entry)?.u16()?;
        if offset == 0 { Ok(None) } else { self.plus(offset.into()).map(Some) }
    }

    /// A small number, or `default`.
    pub fn byte(self, number: usize, default: u8) -> Result<u8, Refused> {
        self.field(number)?.map_or(Ok(default), |f| Ok(f.bytes(1)?[0]))
    }

    /// A whole number, or `default`.
    pub fn int(self, number: usize, default: i32) -> Result<i32, Refused> {
        self.field(number)?.map_or(Ok(default), |f| Ok(f.u32()? as i32))
    }

    /// A nested table.
    pub fn table(self, number: usize) -> Result<Option<Self>, Refused> {
        self.field(number)?.map(Self::follow).transpose()
    }

    /// The raw content of a list whose items have `size` bytes.
    fn list(self, number: usize, size: usize) -> Result<(Self, &'a [u8]), Refused> {
        let Some(list) = self.field(number)? else { return Ok((self, &[])) };
        let list = list.follow()?;
        let length = (list.u32()? as usize).checked_mul(size).ok_or_else(cut)?;
        let start = list.plus(4)?;
        Ok((start, start.bytes(length)?))
    }

    /// A list of bytes, also used for text.
    pub fn raw(self, number: usize) -> Result<&'a [u8], Refused> {
        Ok(self.list(number, 1)?.1)
    }

    /// A list of whole numbers.
    pub fn ints(self, number: usize) -> Result<Vec<i32>, Refused> {
        Ok(self.list(number, 4)?.1.as_chunks::<4>().0.iter().map(|b| i32::from_le_bytes(*b)).collect())
    }

    /// A list of fractions.
    pub fn floats(self, number: usize) -> Result<Vec<f32>, Refused> {
        Ok(self.ints(number)?.into_iter().map(|v| f32::from_bits(v as u32)).collect())
    }

    /// A list of long whole numbers.
    pub fn longs(self, number: usize) -> Result<Vec<i64>, Refused> {
        Ok(self.list(number, 8)?.1.as_chunks::<8>().0.iter().map(|b| i64::from_le_bytes(*b)).collect())
    }

    /// A list of tables.
    pub fn tables(self, number: usize) -> Result<Vec<Self>, Refused> {
        let (start, content) = self.list(number, 4)?;
        (0..content.len() / 4).map(|i| start.plus(4 * i)?.follow()).collect()
    }
}
