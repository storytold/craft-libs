use crate::Kind;
use crate::parts::Input;

const PLACEABLE_KEY: u32 = 0x9AC6_CDD7;

/// Whether the stream stops before an EOF record header is recognizable.
///
/// This is a diagnostic, not validation: a recognizable EOF header ends
/// the scan even if its payload is incomplete. A parser's resource-limit
/// status is independent of this result.
pub fn ends_early(bytes: &[u8], kind: Kind) -> bool {
    stops_early(Input::memory(bytes), kind)
}

/// [`ends_early`] for a file in memory or read in parts.
pub(crate) fn stops_early(input: Input<'_>, kind: Kind) -> bool {
    let mut file = input.body;
    let mut at = match kind {
        Kind::Emf => 0,
        Kind::Wmf => {
            let start = if file.u32(0) == Some(PLACEABLE_KEY) { 22 } else { 0 };
            let Some(words) = file.u16(start + 2) else { return true };
            start + usize::from(words) * 2
        }
    };
    loop {
        let size = match kind {
            Kind::Emf => {
                let (Some(kind), Some(size)) = (file.u32(at), file.u32(at.saturating_add(4))) else { return true };
                if kind == 14 {
                    return false;
                }
                // Records are a multiple of 4 bytes long; reading stops at one that isn't.
                if !size.is_multiple_of(4) {
                    return true;
                }
                size as usize
            }
            Kind::Wmf => {
                let (Some(words), Some(function)) = (file.u32(at), file.u16(at.saturating_add(4))) else { return true };
                if function == 0 {
                    return false;
                }
                (words as usize).saturating_mul(2)
            }
        };
        if size < 6 {
            return true;
        }
        at = at.saturating_add(size);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emf_eof_header_is_enough_but_other_records_need_aligned_lengths() {
        let mut bytes = [1u32, 8, 14, 20].into_iter().flat_map(u32::to_le_bytes).collect::<Vec<_>>();
        assert!(!ends_early(&bytes, Kind::Emf));
        assert!(ends_early(&bytes[..12], Kind::Emf));
        bytes[4] = 9;
        assert!(ends_early(&bytes, Kind::Emf));
        bytes[4] = 40;
        assert!(ends_early(&bytes, Kind::Emf));
    }

    #[test]
    fn wmf_eof_follows_standard_and_placeable_headers() {
        for prefix in [0usize, 22] {
            let mut bytes = vec![0u8; prefix + 18];
            if prefix == 22 {
                bytes[..4].copy_from_slice(&PLACEABLE_KEY.to_le_bytes());
            }
            bytes[prefix + 2] = 9;
            bytes.extend_from_slice(&[5, 0, 0, 0, 0, 0]);
            assert!(!ends_early(&bytes, Kind::Wmf));
            assert!(ends_early(&bytes[..bytes.len() - 1], Kind::Wmf));
            let function = bytes.len() - 2;
            bytes[function] = 1;
            assert!(ends_early(&bytes, Kind::Wmf));
        }
    }
}
