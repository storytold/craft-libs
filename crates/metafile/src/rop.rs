//! Ternary raster operations (MS-WMF 2.1.1.31). Bits 16 to 23 of an operation are its truth table:
//! bit `P << 2 | S << 1 | D` is the result for one pattern, source and destination bit.
//!
//! A picture has no destination pixels, so an operation is worked out for each color bit as far as
//! the pattern and the source decide it: the bit is cleared, set, kept from the destination, or
//! inverted from it. A pixel whose bits are all kept is transparent. Otherwise the kept bits are
//! read from an assumed destination: black for an operation that only sets bits, as over a cleared
//! area, and white (paper) for the rest.

/// The truth table of a raster operation.
pub(crate) fn table(rop: u32) -> u8 {
    (rop >> 16) as u8
}

/// Whether an operation reads the source bitmap: its table differs between a set and a clear
/// source bit.
pub(crate) fn uses_source(table: u8) -> bool {
    ((table >> 2) ^ table) & 0x33 != 0
}

/// Whether an operation reads the pattern (the selected brush).
pub(crate) fn uses_pattern(table: u8) -> bool {
    ((table >> 4) ^ table) & 0x0F != 0
}

/// Tables by name. NOP leaves the destination alone, and DSTINVERT inverts it.
pub(crate) const NOP: u8 = 0xAA;
pub(crate) const DSTINVERT: u8 = 0x55;
pub(crate) const SRCCOPY: u8 = 0xCC;
pub(crate) const SRCAND: u8 = 0x88;
pub(crate) const SRCPAINT: u8 = 0xEE;
/// Drawn as its source: over the black or white it is normally used on, the pixels it inverts are
/// the ones the source marks.
pub(crate) const SRCINVERT: u8 = 0x66;
/// The low 24 bits, one per color bit.
const ALL: u32 = 0x00FF_FFFF;

/// One pixel of an operation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Mixed {
    pub rgba: [u8; 4],
    /// The operation inverts destination bits here, which a picture cannot hold.
    pub inverts: bool,
}

fn pack(c: [u8; 4]) -> u32 {
    u32::from(c[0]) << 16 | u32::from(c[1]) << 8 | u32::from(c[2])
}

/// The color operation `table` gives for one pattern and source pixel. Alpha is the least of the
/// inputs the operation reads, so a gap in a hatch stays a gap.
pub(crate) fn pixel(table: u8, pattern: [u8; 4], source: [u8; 4]) -> Mixed {
    let alpha = match (uses_pattern(table), uses_source(table)) {
        (true, true) => pattern[3].min(source[3]),
        (true, false) => pattern[3],
        (false, true) => source[3],
        (false, false) => 255,
    };
    let clear = Mixed { rgba: [0; 4], inverts: false };
    if alpha == 0 {
        return clear;
    }
    let (p, s) = (pack(pattern), pack(source));
    if table == SRCINVERT {
        return if s == 0 { clear } else { Mixed { rgba: [source[0], source[1], source[2], alpha], inverts: false } };
    }
    let (mut zero, mut one, mut keep, mut inverted) = (0u32, 0u32, 0u32, 0u32);
    for (i, bits) in [!p & !s, !p & s, p & !s, p & s].into_iter().enumerate() {
        match (table >> (2 * i)) & 0b11 {
            0b00 => zero |= bits,
            0b11 => one |= bits,
            0b10 => keep |= bits,
            _ => inverted |= bits,
        }
    }
    let (zero, one, inverts) = (zero & ALL, one & ALL, inverted & ALL != 0);
    if zero | one == 0 {
        // Nothing here is known without the destination.
        return Mixed { rgba: [0; 4], inverts };
    }
    let over = if zero == 0 && !inverts { 0 } else { ALL };
    // Inverted bits are read over white, so they come out clear.
    let c = one | (keep & over);
    Mixed { rgba: [(c >> 16) as u8, (c >> 8) as u8, c as u8, alpha], inverts }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: [u8; 4] = [255, 0, 0, 255];
    const WHITE: [u8; 4] = [255, 255, 255, 255];
    const BLACK: [u8; 4] = [0, 0, 0, 255];
    const GRAY: [u8; 4] = [0x40, 0x80, 0xC0, 255];

    fn drawn(table: u8, p: [u8; 4], s: [u8; 4]) -> [u8; 4] {
        let m = pixel(table, p, s);
        assert!(!m.inverts, "{table:#x}");
        m.rgba
    }

    #[test]
    fn operations_without_the_destination_give_their_truth_table() {
        // For the 16 operations that never read D, the result is the table applied bit by bit.
        for half in 0..16u8 {
            let table = (0..4).fold(0u8, |t, i| if half >> i & 1 == 1 { t | 0b11 << (2 * i) } else { t });
            for p in [RED, WHITE, BLACK, GRAY] {
                for s in [RED, WHITE, BLACK, GRAY] {
                    let want: Vec<u8> = (0..3)
                        .map(|c| {
                            (0..8).fold(0u8, |v, b| {
                                let i = (p[c] >> b & 1) << 1 | (s[c] >> b & 1);
                                v | (half >> i & 1) << b
                            })
                        })
                        .collect();
                    assert_eq!(drawn(table, p, s), [want[0], want[1], want[2], 255], "{table:#x} {p:?} {s:?}");
                }
            }
        }
    }

    #[test]
    fn operations_that_keep_the_destination_are_transparent_there() {
        // SRCAND keeps D under white and SRCPAINT under black; other colors draw as themselves.
        assert_eq!(drawn(0x88, WHITE, WHITE), [0; 4]);
        assert_eq!(drawn(0x88, WHITE, GRAY), GRAY);
        assert_eq!(drawn(0xEE, WHITE, BLACK), [0; 4]);
        assert_eq!(drawn(0xEE, WHITE, GRAY), GRAY);
        // MERGEPAINT (D | ~S), and the destination alone.
        assert_eq!(drawn(0xBB, WHITE, WHITE), [0; 4]);
        assert_eq!(drawn(0xBB, WHITE, RED), [0, 255, 255, 255]);
        assert_eq!(drawn(0xAA, WHITE, GRAY), [0; 4]);
        // Table CA draws the source where the pattern is set, E2 the pattern where the source is.
        assert_eq!(drawn(0xCA, WHITE, GRAY), GRAY);
        assert_eq!(drawn(0xCA, BLACK, GRAY), [0; 4]);
        assert_eq!(drawn(0xE2, GRAY, WHITE), GRAY);
        assert_eq!(drawn(0xE2, GRAY, BLACK), [0; 4]);
    }

    #[test]
    fn inverted_destination_bits_are_reported() {
        // DSTINVERT, and PATINVERT with a brush that has bits to invert.
        assert_eq!(pixel(0x55, WHITE, WHITE), Mixed { rgba: [0; 4], inverts: true });
        assert_eq!(pixel(0x5A, WHITE, WHITE), Mixed { rgba: [0; 4], inverts: true });
        assert_eq!(pixel(0x5A, BLACK, WHITE), Mixed { rgba: [0; 4], inverts: false });
        // SRCERASE (S & ~D): the bits the source clears are black, and so are the inverted ones.
        assert_eq!(pixel(0x44, WHITE, RED), Mixed { rgba: BLACK, inverts: true });
        assert_eq!(pixel(0x44, WHITE, BLACK), Mixed { rgba: BLACK, inverts: false });
    }

    #[test]
    fn a_gap_in_the_pattern_or_the_source_stays_a_gap() {
        assert_eq!(drawn(0xC0, [0; 4], GRAY), [0; 4]);
        assert_eq!(drawn(0xCC, [0; 4], GRAY), GRAY, "SRCCOPY does not read the pattern");
        assert_eq!(drawn(0xF0, GRAY, [0; 4]), GRAY, "PATCOPY does not read the source");
        assert!(uses_pattern(0xC0) && uses_source(0xC0) && !uses_pattern(0xCC) && !uses_source(0xF0));
    }
}
