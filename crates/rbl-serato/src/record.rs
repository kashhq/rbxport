//! The framing `database V2` and `.crate` files share: a four-character tag,
//! a big-endian u32 length, then that many bytes. A tag's first letter is its
//! type; `o` holds more records.

use crate::{Error, Result};

pub(crate) struct Record<'a> {
    pub tag: &'a [u8],
    pub data: &'a [u8],
}

impl Record<'_> {
    pub fn to_bytes(&self) -> Vec<u8> {
        // It was read from a u32 length, so it fits one.
        [self.tag, &u32::try_from(self.data.len()).unwrap_or(u32::MAX).to_be_bytes(), self.data].concat()
    }
}

/// Every record in `bytes`. Strict: a file cut short is refused, since a
/// partial crate would import as a complete one.
pub(crate) fn records(mut bytes: &[u8]) -> Result<Vec<Record<'_>>> {
    let mut found = Vec::new();
    while !bytes.is_empty() {
        let (Some(tag), Some(length)) = (bytes.get(..4), bytes.get(4..8)) else {
            return Err(Error::Damaged("a record header is cut short"));
        };
        let length = u32::from_be_bytes([length[0], length[1], length[2], length[3]]) as usize;
        let end = length.checked_add(8).ok_or(Error::Damaged("a record length is out of range"))?;
        let data = bytes.get(8..end).ok_or(Error::Damaged("a record is longer than its file"))?;
        found.push(Record { tag, data });
        bytes = &bytes[end..];
    }
    Ok(found)
}

/// UTF-16BE text, up to a NUL when there is one.
pub(crate) fn text(data: &[u8]) -> String {
    let units: Vec<u16> = data.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
    String::from_utf16_lossy(&units)
}
