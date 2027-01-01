//! The description of a job at the start of a worker's input: its length and then JSON. More bytes, such as a
//! picture, can follow it.

use std::io::{self, Read, Write};

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::count;

/// Writes the length of `head` as JSON, and then the JSON.
pub fn write_head(to: &mut dyn Write, head: &impl Serialize) -> io::Result<()> {
    let head = serde_json::to_vec(head)?;
    to.write_all(&u32::try_from(head.len()).map_err(io::Error::other)?.to_le_bytes())?;
    to.write_all(&head)
}

/// Reads what [`write_head`] wrote and nothing after it. JSON of more than `most` bytes is an error.
pub fn read_head<T: DeserializeOwned>(from: &mut dyn Read, most: usize) -> io::Result<T> {
    let mut length = [0u8; 4];
    from.read_exact(&mut length)?;
    let length = usize::try_from(u32::from_le_bytes(length)).map_err(io::Error::other)?;
    let mut head = vec![0u8; count(length, most).map_err(io::Error::other)?];
    from.read_exact(&mut head)?;
    Ok(serde_json::from_slice(&head)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_head_comes_back_and_what_follows_it_stays() {
        let mut bytes = Vec::new();
        write_head(&mut bytes, &["a", "b"]).unwrap();
        bytes.extend(b"rest");
        let mut from = bytes.as_slice();
        assert_eq!(read_head::<Vec<String>>(&mut from, 9).unwrap(), ["a", "b"]);
        assert_eq!(from, b"rest");
        assert!(read_head::<Vec<String>>(&mut bytes.as_slice(), 8).is_err(), "longer than allowed");
        assert!(read_head::<Vec<String>>(&mut &bytes[..7], 9).is_err(), "cut off");
        assert!(read_head::<Vec<u32>>(&mut bytes.as_slice(), 9).is_err(), "not what was asked for");
    }
}
