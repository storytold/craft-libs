//! Writes a security descriptor's bytes as the text [`super::foreign_access`] reads.
//!
//! The layouts are those of [MS-DTYP](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-dtyp/cca27429-5689-4a16-b2b4-9325d93e4ba2):
//! `SECURITY_DESCRIPTOR` (2.4.6, self-relative), `ACL` (2.4.5), the access entries (2.4.4) and `SID` (2.4.2.2).

/// `SE_DACL_PRESENT`: the descriptor has an access list field.
const DACL_PRESENT: u16 = 0x0004;
/// `SE_SELF_RELATIVE`: the owner and lists are given as offsets into the same bytes.
const SELF_RELATIVE: u16 = 0x8000;
/// `INHERIT_ONLY_ACE`: the entry applies to what is created in the folder, not to the folder.
const INHERIT_ONLY: u8 = 0x08;
/// The bytes of a descriptor's header.
const HEADER: usize = 20;

/// The owner and access list of the self-relative descriptor `bytes`:
/// `O:<owner>D:(<type>;<flags>;<rights>;;;<sid>)…`, with every account as a full SID and no other tag. The type is `D`
/// for a deny entry and `A` for any other, and the flags are `IO` for an inherit-only entry. A descriptor with no
/// access list, or with the null one that lets every account in, gets no `D:`. An entry whose account can't be read
/// is written with none, which `foreign_access` refuses. `None` when the bytes are not a descriptor with an owner.
pub(super) fn describe(bytes: &[u8]) -> Option<String> {
    let control = u16_at(bytes, 2)?;
    if *bytes.first()? != 1 || control & SELF_RELATIVE == 0 {
        return None;
    }
    let mut text = format!("O:{}", sid(part(bytes, 4)??)?);
    let list = part(bytes, 16)?;
    if let Some(list) = list.filter(|_| control & DACL_PRESENT != 0) {
        text.push_str("D:");
        let size = usize::from(u16_at(list, 2)?);
        let count = u16_at(list, 4)?;
        let mut entries = list.get(8..size)?;
        for _ in 0..count {
            let size = usize::from(u16_at(entries, 2)?);
            // The rights follow the entry's 4-byte header in every type a list can hold.
            let entry = entries.get(..size).filter(|entry| entry.len() >= 8)?;
            text.push_str(&describe_entry(entry)?);
            entries = entries.get(size..)?;
        }
    }
    Some(text)
}

/// The bytes from the offset stored at `at`, for an owner or a list: `Some(None)` for offset 0, which stands for a
/// missing one, and `None` for an offset inside the header or past the end.
fn part(bytes: &[u8], at: usize) -> Option<Option<&[u8]>> {
    match usize::try_from(u32_at(bytes, at)?).ok()? {
        0 => Some(None),
        offset if offset >= HEADER => bytes.get(offset..).map(Some),
        _ => None,
    }
}

/// `(<type>;<flags>;<rights>;;;<sid>)` for one access entry.
fn describe_entry(entry: &[u8]) -> Option<String> {
    let kind = *entry.first()?;
    let flags = if entry.get(1)? & INHERIT_ONLY == 0 { "" } else { "IO" };
    let rights = u32_at(entry, 4)?;
    // Allowed, denied, and the same two with a condition after the SID (`_CALLBACK_`).
    let account = match kind {
        0x00 | 0x01 | 0x09 | 0x0A => entry.get(8..),
        // The same four for an object: flags say which of two 16-byte GUIDs come before the SID.
        0x05 | 0x06 | 0x0B | 0x0C => {
            let guids = u32_at(entry, 8)? & 0x3;
            entry.get(12 + 16 * guids.count_ones() as usize..)
        }
        _ => None,
    };
    let account = account.and_then(sid).unwrap_or_default();
    let kind = if matches!(kind, 0x01 | 0x06 | 0x0A | 0x0C) { 'D' } else { 'A' };
    Some(format!("({kind};{flags};{rights};;;{account})"))
}

/// The SID at the start of `bytes`, as `S-1-<authority>-<number>-…`.
fn sid(bytes: &[u8]) -> Option<String> {
    let numbers = usize::from(*bytes.get(1)?);
    // `SID_MAX_SUB_AUTHORITIES` is 15.
    if *bytes.first()? != 1 || numbers > 15 {
        return None;
    }
    let authority = bytes.get(2..8)?.iter().fold(0u64, |value, &byte| (value << 8) | u64::from(byte));
    let mut text = format!("S-1-{authority}");
    for number in 0..numbers {
        text.push_str(&format!("-{}", u32_at(bytes, 8 + 4 * number)?));
    }
    Some(text)
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    bytes.get(at..at + 2)?.try_into().ok().map(u16::from_le_bytes)
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    bytes.get(at..at + 4)?.try_into().ok().map(u32::from_le_bytes)
}

#[cfg(test)]
mod tests {
    use super::super::{foreign_access, foreign_folder_access};
    use super::*;

    const ME: &str = "S-1-5-21-1-2-3-1001";
    const ME_NUMBERS: [u32; 5] = [21, 1, 2, 3, 1001];
    /// Full control of a file.
    const FULL: u32 = 0x1F_01FF;

    /// The SID `S-1-5-<numbers>`.
    fn sid_bytes(numbers: &[u32]) -> Vec<u8> {
        let mut bytes = vec![1, numbers.len() as u8, 0, 0, 0, 0, 0, 5];
        bytes.extend(numbers.iter().flat_map(|n| n.to_le_bytes()));
        bytes
    }

    /// An access entry whose bytes after the rights are `rest`.
    fn entry(kind: u8, flags: u8, rights: u32, rest: &[u8]) -> Vec<u8> {
        let mut bytes = vec![kind, flags];
        bytes.extend((8 + rest.len() as u16).to_le_bytes());
        bytes.extend(rights.to_le_bytes());
        bytes.extend(rest);
        bytes
    }

    /// A descriptor owned by `owner`, with `entries` on its access list, or with the null list.
    fn descriptor(owner: &[u8], entries: Option<&[Vec<u8>]>) -> Vec<u8> {
        let list_at = HEADER + owner.len();
        let mut bytes = vec![1, 0];
        bytes.extend((SELF_RELATIVE | DACL_PRESENT).to_le_bytes());
        for offset in [HEADER, 0, 0, entries.map_or(0, |_| list_at)] {
            bytes.extend((offset as u32).to_le_bytes());
        }
        bytes.extend(owner);
        if let Some(entries) = entries {
            let size = 8 + entries.iter().map(Vec::len).sum::<usize>();
            // `ACL_REVISION_DS`, which a list with object entries has.
            bytes.extend([4, 0]);
            bytes.extend((size as u16).to_le_bytes());
            bytes.extend((entries.len() as u16).to_le_bytes());
            bytes.extend([0, 0]);
            bytes.extend(entries.concat());
        }
        bytes
    }

    #[test]
    fn a_descriptor_is_written_with_full_sids() {
        let (me, system, users) = (sid_bytes(&ME_NUMBERS), sid_bytes(&[18]), sid_bytes(&[32, 545]));
        let own = descriptor(&me, Some(&[entry(0, 0, FULL, &me), entry(0, 0x10, FULL, &system)]));
        let text = describe(&own).unwrap();
        assert_eq!(text, format!("O:{ME}D:(A;;2032127;;;{ME})(A;;2032127;;;S-1-5-18)"));
        assert_eq!(foreign_access(&text, ME), None);
        // Deny and inherit-only entries keep what `foreign_access` needs to tell them from a grant.
        let mixed = descriptor(&me, Some(&[entry(1, 0, 1, &users), entry(0, 0x0B, 1, &users), entry(0, 0, FULL, &me)]));
        let text = describe(&mixed).unwrap();
        assert_eq!(foreign_access(&text, ME), None, "{text}");
        assert!(foreign_folder_access(&text, ME).is_some_and(|p| p.contains("S-1-5-32-545")), "{text}");
    }

    /// Every type of entry that grants access is read with its account, whatever lies between the rights and the SID.
    #[test]
    fn every_kind_of_grant_to_another_account_is_refused() {
        let (me, users) = (sid_bytes(&ME_NUMBERS), sid_bytes(&[32, 545]));
        let object = |guids: u32| [guids.to_le_bytes().to_vec(), vec![7; 16 * guids.count_ones() as usize], users.clone()].concat();
        for (kind, rest) in [
            (0x00, users.clone()),
            (0x09, [users.clone(), b"artx".to_vec()].concat()),
            (0x05, object(0)),
            (0x05, object(1)),
            (0x05, object(2)),
            (0x0B, object(3)),
        ] {
            let text = describe(&descriptor(&me, Some(&[entry(0, 0, FULL, &me), entry(kind, 0, 1, &rest)]))).unwrap();
            assert!(foreign_access(&text, ME).is_some_and(|p| p.contains("S-1-5-32-545")), "type {kind:#x}: {text}");
        }
        // A type with no known layout, and an account that ends early, are refused instead of skipped.
        for odd in [entry(0x04, 0, 1, &users), entry(0x20, 0, 1, &users), entry(0, 0, 1, &users[..users.len() - 4])] {
            let text = describe(&descriptor(&me, Some(&[entry(0, 0, FULL, &me), odd]))).unwrap();
            assert!(foreign_access(&text, ME).is_some_and(|p| p.contains("can't be read")), "{text}");
        }
    }

    #[test]
    fn a_missing_or_null_access_list_is_open_to_everyone() {
        let me = sid_bytes(&ME_NUMBERS);
        let mut absent = descriptor(&me, Some(&[entry(0, 0, FULL, &me)]));
        absent[2..4].copy_from_slice(&SELF_RELATIVE.to_le_bytes());
        for bytes in [descriptor(&me, None), absent] {
            let text = describe(&bytes).unwrap();
            assert!(foreign_access(&text, ME).is_some_and(|p| p.contains("no access list")), "{text}");
        }
    }

    /// A descriptor cut off anywhere, or with one byte changed, is never read past its end, and one that is cut off is
    /// not taken for a whole one.
    #[test]
    fn damaged_descriptors_are_not_read_as_whole_ones() {
        let (me, users) = (sid_bytes(&ME_NUMBERS), sid_bytes(&[32, 545]));
        let whole = descriptor(&me, Some(&[entry(0, 0, FULL, &me), entry(0, 0, 1, &users)]));
        assert!(foreign_access(&describe(&whole).unwrap(), ME).is_some());
        for length in 0..whole.len() {
            assert_eq!(describe(&whole[..length]), None, "cut to {length} bytes");
        }
        for at in 0..whole.len() {
            for value in [0, 1, 4, 8, 0x7F, 0xFF] {
                let mut bytes = whole.clone();
                bytes[at] = value;
                let _ = describe(&bytes);
            }
        }
        // No owner, an owner inside the header, and a descriptor that is not self-relative.
        for (at, value) in [(4, 0), (4, 8), (3, 0)] {
            let mut bytes = whole.clone();
            bytes[at] = value;
            assert_eq!(describe(&bytes), None, "byte {at} set to {value}");
        }
    }
}
