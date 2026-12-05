//! Bounded structural validation of block metadata (ECMA-363 §9.2.6).
//! Values are not imported or executed, including entries marked as actions or files.
use super::{Budget, malformed};
use crate::Result;

struct Fields<'a> {
    rest: &'a [u8],
}
impl<'a> Fields<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        let (value, rest) = self.rest.split_at_checked(count).ok_or_else(|| malformed("truncated metadata field"))?;
        self.rest = rest;
        Ok(value)
    }
    fn u32(&mut self) -> Result<u32> {
        let bytes: [u8; 4] = self.take(4)?.try_into().map_err(|_| malformed("metadata integer"))?;
        Ok(u32::from_le_bytes(bytes))
    }
    fn text(&mut self, budget: &mut Budget) -> Result<()> {
        let length: [u8; 2] = self.take(2)?.try_into().map_err(|_| malformed("metadata string length"))?;
        let bytes = self.take(usize::from(u16::from_le_bytes(length)))?;
        budget.work(bytes.len())?;
        std::str::from_utf8(bytes).map_err(|_| malformed("metadata string is not UTF-8"))?;
        Ok(())
    }
}

pub(super) fn validate(data: &[u8], budget: &mut Budget) -> Result<()> {
    if data.is_empty() {
        return Ok(());
    }
    let mut fields = Fields { rest: data };
    let count = fields.u32()? as usize;
    if count > fields.rest.len() / 8 {
        return Err(malformed("metadata pair count exceeds its section"));
    }
    for _ in 0..count {
        budget.work(1)?;
        let flags = fields.u32()?;
        if flags & !0x773 != 0 {
            return Err(malformed("reserved metadata attributes"));
        }
        fields.text(budget)?;
        if flags & 1 == 0 {
            fields.text(budget)?;
        } else {
            let count = fields.u32()? as usize;
            fields.take(count)?;
        }
    }
    if !fields.rest.is_empty() {
        return Err(malformed("trailing metadata fields"));
    }
    Ok(())
}
