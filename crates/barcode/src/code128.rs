//! Code 128 (ISO/IEC 15417), written from the public description at
//! <https://en.wikipedia.org/w/index.php?title=Code_128&oldid=1380899430>: the width table, the check symbol, the
//! quiet zone and when code set C saves symbols.

use crate::Error;

/// The most characters [`code128`] takes. This limit is ours: a symbol of that many letters is already over 1400 modules
/// wide.
pub const CODE128_MAX_CHARS: usize = 128;

/// Light modules required on each side of the symbol.
const QUIET_ZONE: u32 = 10;

/// Bar and space widths of each symbol value, starting with a bar. 103 to 105 start code sets A to C, and 106 is the
/// stop pattern with its final bar.
#[rustfmt::skip]
const PATTERNS: [&str; 107] = [
    "212222", "222122", "222221", "121223", "121322", "131222", "122213", "122312", "132212", "221213",
    "221312", "231212", "112232", "122132", "122231", "113222", "123122", "123221", "223211", "221132",
    "221231", "213212", "223112", "312131", "311222", "321122", "321221", "312212", "322112", "322211",
    "212123", "212321", "232121", "111323", "131123", "131321", "112313", "132113", "132311", "211313",
    "231113", "231311", "112133", "112331", "132131", "113123", "113321", "133121", "313121", "211331",
    "231131", "213113", "213311", "213131", "311123", "311321", "331121", "312113", "312311", "332111",
    "314111", "221411", "431111", "111224", "111422", "121124", "121421", "141122", "141221", "112214",
    "112412", "122114", "122411", "142112", "142211", "241211", "221114", "413111", "241112", "134111",
    "111242", "121142", "121241", "114212", "124112", "124211", "411212", "421112", "421211", "212141",
    "214121", "412121", "111143", "111341", "131141", "114113", "114311", "411113", "411311", "113141",
    "114131", "311141", "411131", "211412", "211214", "211232", "2331112",
];

const CODE_C: u8 = 99;
const CODE_B: u8 = 100;
const CODE_A: u8 = 101;
const START_A: u8 = 103;
const START_B: u8 = 104;
const START_C: u8 = 105;
const STOP: u8 = 106;

/// One dark bar, in modules from the left edge of the symbol.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Bar {
    /// Left edge.
    pub x: u32,
    /// Width.
    pub width: u32,
}

/// A linear symbol: dark bars on a line. All bars have the same height, which the app chooses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinearSymbol {
    width: u32,
    bars: Vec<Bar>,
}

impl LinearSymbol {
    /// Width in modules, quiet zones included.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// The dark bars from left to right.
    pub fn bars(&self) -> &[Bar] {
        &self.bars
    }
}

/// The Code 128 symbol of `text`, which may hold any ASCII character, control characters included.
///
/// Runs of digits use code set C where that makes the symbol shorter.
///
/// # Errors
///
/// [`Error::Empty`], [`Error::NotAscii`], or [`Error::TooLong`] over [`CODE128_MAX_CHARS`] characters.
pub fn code128(text: &str) -> Result<LinearSymbol, Error> {
    if text.is_empty() {
        return Err(Error::Empty);
    }
    if let Some((index, character)) = text.chars().enumerate().find(|(_, c)| !c.is_ascii()) {
        return Err(Error::NotAscii { character, position: index + 1 });
    }
    if text.len() > CODE128_MAX_CHARS {
        return Err(Error::TooLong { length: text.len(), max: CODE128_MAX_CHARS });
    }
    let mut values = symbols(text.as_bytes());
    values.push(check_value(&values));
    values.push(STOP);

    let mut bars = Vec::new();
    let mut x = QUIET_ZONE;
    for pattern in values.iter().filter_map(|&value| PATTERNS.get(usize::from(value))) {
        for (index, digit) in pattern.bytes().enumerate() {
            let width = u32::from(digit - b'0');
            if index.is_multiple_of(2) {
                bars.push(Bar { x, width });
            }
            x += width;
        }
    }
    Ok(LinearSymbol { width: x + QUIET_ZONE, bars })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Set {
    A,
    B,
    C,
}

/// Set A or B for the text from here on: the first byte that only one of them has decides, and B if there is none.
fn letters(rest: &[u8]) -> Set {
    match rest.iter().find(|&&byte| !(32..96).contains(&byte)) {
        Some(&byte) if byte < 32 => Set::A,
        _ => Set::B,
    }
}

/// The number of digits `rest` starts with.
fn digit_run(rest: &[u8]) -> usize {
    rest.iter().take_while(|byte| byte.is_ascii_digit()).count()
}

/// The start symbol and data symbols of ASCII `text`.
fn symbols(text: &[u8]) -> Vec<u8> {
    let run = digit_run(text);
    let mut set = if run >= 4 || (run == 2 && text.len() == 2) { Set::C } else { letters(text) };
    let mut values = vec![match set {
        Set::A => START_A,
        Set::B => START_B,
        Set::C => START_C,
    }];
    let mut rest = text;
    while let Some((&byte, tail)) = rest.split_first() {
        if set == Set::C {
            match rest {
                [tens, ones, after @ ..] if tens.is_ascii_digit() && ones.is_ascii_digit() => {
                    values.push((tens - b'0') * 10 + (ones - b'0'));
                    rest = after;
                }
                _ => {
                    set = letters(rest);
                    values.push(if set == Set::A { CODE_A } else { CODE_B });
                }
            }
            continue;
        }
        // Switching to set C costs a symbol, and switching back another: 6 digits repay both, 4 at the end repay one.
        let run = digit_run(rest);
        if run >= 6 || (run >= 4 && run == rest.len()) {
            // An odd digit stays in the current set, so that the others pair up.
            if run % 2 == 1 {
                values.push(byte - 32);
                rest = tail;
            }
            values.push(CODE_C);
            set = Set::C;
            continue;
        }
        let needed = match byte {
            0..32 => Set::A,
            96.. => Set::B,
            _ => set,
        };
        if needed != set {
            set = needed;
            values.push(if set == Set::A { CODE_A } else { CODE_B });
        }
        // Set A has the control characters after the printable ones.
        values.push(if byte < 32 { byte + 64 } else { byte - 32 });
        rest = tail;
    }
    values
}

/// The check symbol: the start value plus each data value times its position, modulo 103.
fn check_value(values: &[u8]) -> u8 {
    let sum: u32 = values.iter().zip(0u32..).map(|(&value, position)| u32::from(value) * position.max(1)).sum();
    (sum % 103) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a reader makes of the symbols, following the code set switches.
    fn read(values: &[u8]) -> String {
        let mut set = match values.first() {
            Some(&START_A) => Set::A,
            Some(&START_B) => Set::B,
            _ => Set::C,
        };
        let mut out = String::new();
        for &value in values.iter().skip(1) {
            match (set, value) {
                (Set::C, 0..=99) => out += &format!("{value:02}"),
                (Set::A | Set::B, CODE_C) => set = Set::C,
                (Set::A | Set::C, CODE_B) => set = Set::B,
                (Set::B | Set::C, CODE_A) => set = Set::A,
                (Set::A, 64..=95) => out.push(char::from(value - 64)),
                (Set::A, 0..=63) | (Set::B, 0..=95) => out.push(char::from(value + 32)),
                _ => panic!("value {value} has no meaning here"),
            }
        }
        out
    }

    #[test]
    fn a_reader_gets_the_text_back_across_code_set_switches() {
        let all: String = (0..128u8).map(char::from).collect();
        let texts = [all.as_str(), "12", "123", "12345", "12345ab", "ab12345", "ab123456\tc", "a\tb`c\u{1}", "1234\n5678"];
        for text in texts {
            assert_eq!(read(&symbols(text.as_bytes())), text, "{text:?}");
        }
    }

    /// The published examples of the source named at the top of this file.
    #[test]
    fn symbols_and_check_value_match_the_published_examples() {
        // "PJJ123C" from Start A has check value 54.
        assert_eq!(check_value(&[START_A, 48, 42, 42, 17, 18, 19, 35]), 54);
        // Two digits between letters are not worth code set C.
        assert_eq!(symbols(b"X00Y"), [START_B, 56, 16, 16, 57]);
        // Seven digits between letters are: one stays in set B and six are paired.
        assert_eq!(symbols(b"098x1234567y23"), [START_B, 16, 25, 24, 88, 17, CODE_C, 23, 45, 67, CODE_B, 89, 18, 19]);
    }
}
