//! Explicit locale/code-page conversions. Windows uses the user's locale and system ANSI code page by default.
use super::{
    text::Text,
    value::{R, Value, VbaError, storage_indices},
};
use encoding_rs::{
    BIG5, EUC_KR, Encoding, GBK, SHIFT_JIS, UTF_8, WINDOWS_874, WINDOWS_1250, WINDOWS_1251, WINDOWS_1252, WINDOWS_1253, WINDOWS_1254, WINDOWS_1255,
    WINDOWS_1256, WINDOWS_1257, WINDOWS_1258,
};
const MAX: usize = 8 << 20;
fn error() -> VbaError {
    VbaError::new(5)
}
fn required(args: &[Value], index: usize) -> R<&Value> {
    args.get(index).filter(|v| !matches!(v, Value::Missing)).ok_or_else(|| VbaError::new(449))
}
#[cfg(windows)]
fn resolve(id: i32) -> R<(u32, u32)> {
    if id == 0 || id == 0x400 {
        return Ok((craft_win32::vba::user_default_lcid(), craft_win32::vba::ansi_code_page()));
    }
    let id = u32::try_from(id).map_err(|_| error())?;
    let page = craft_win32::vba::locale_ansi_code_page(id).map_err(|_| error())?;
    Ok((id, page))
}

#[cfg(not(windows))]
fn resolve(id: i32) -> R<(u32, u32)> {
    // Explicit LCIDs only. Do not silently accept arbitrary sublanguage IDs.
    let id = if id == 0 || id == 0x400 { 1033 } else { id };
    let page = match id {
        1025..=16385 if id % 1024 == 1 => 1256,
        1033..=18441 if id % 1024 == 9 => 1252,
        1034..=21514 if id % 1024 == 10 => 1252,
        1027 | 1030 | 1031 | 1035 | 1036 | 1039 | 1040 | 1043 | 1044 | 1046 | 1053 | 1057 | 1069 | 1080 | 1086 | 1110 | 2055 | 2060 | 2064 | 2067 | 2068
        | 2070 | 2077 | 2110 | 3079 | 3084 | 4103 | 4108 | 5127 | 5132 | 6156 => 1252,
        1029 | 1038 | 1045 | 1048 | 1050 | 1051 | 1052 | 1060 | 2074 | 4122 | 5146 => 1250,
        1026 | 1049 | 1058 | 1059 | 1071 | 1087 | 1088 | 1104 | 2092 | 2115 | 3098 => 1251,
        1032 => 1253,
        1055 | 1068 | 1091 => 1254,
        1037 => 1255,
        1056 | 1065 | 1123 => 1256,
        1061..=1063 => 1257,
        1066 => 1258,
        1054 => 874,
        1041 => 932,
        2052 | 4100 => 936,
        1028 | 3076 | 5124 => 950,
        1042 => 949,
        _ => return Err(error()),
    };
    Ok((id as u32, page))
}
fn encoding(page: u32) -> R<&'static Encoding> {
    Ok(match page {
        874 => WINDOWS_874,
        932 => SHIFT_JIS,
        936 => GBK,
        949 => EUC_KR,
        950 => BIG5,
        1250 => WINDOWS_1250,
        1251 => WINDOWS_1251,
        1252 => WINDOWS_1252,
        1253 => WINDOWS_1253,
        1254 => WINDOWS_1254,
        1255 => WINDOWS_1255,
        1256 => WINDOWS_1256,
        1257 => WINDOWS_1257,
        1258 => WINDOWS_1258,
        65001 => UTF_8,
        _ => return Err(error()),
    })
}
pub(super) fn bytes(value: &Value) -> R<Vec<u8>> {
    match value {
        Value::Str(text) => Ok(text.bytes()),
        Value::Array(array) => {
            let array = array.borrow();
            if !array.is_byte_array() {
                return Err(VbaError::new(13));
            }
            if array.data.len() > MAX {
                return Err(VbaError::new(7));
            }
            if array.data.is_empty() {
                return Ok(Vec::new());
            }
            storage_indices(&array.bounds, array.data.len())?
                .into_iter()
                .map(|i| match array.data.get(i) {
                    Some(Value::Byte(n)) => Ok(*n),
                    _ => Err(VbaError::new(13)),
                })
                .collect()
        }
        _ => Err(VbaError::new(13)),
    }
}
fn case(text: &str, mode: i16, turkish: bool) -> String {
    // Whole-string lowercasing retains the context required for Greek final sigma.
    if mode == 2 && !turkish {
        return text.to_lowercase();
    }
    let lowered;
    let text = if mode == 3 && !turkish && text.contains('Σ') {
        lowered = text.to_lowercase();
        &lowered
    } else {
        text
    };
    let mut result = String::new();
    let mut word = true;
    for c in text.chars() {
        let upper = mode == 1 || mode == 3 && word;
        if mode == 0 {
            result.push(c);
        } else if turkish && upper && c == 'i' {
            result.push('İ');
        } else if turkish && !upper && c == 'I' {
            result.push('ı');
        } else if turkish && !upper && c == 'İ' {
            result.push('i');
        } else if upper {
            result.extend(c.to_uppercase());
        } else {
            result.extend(c.to_lowercase());
        }
        word = matches!(c, '\0' | '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{3000}');
    }
    result
}
const FULL: &str = "。「」、・ヲァィゥェォャュョッーアイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワン゛゜";
fn compose(c: char, mark: char) -> Option<char> {
    if mark == '゛' {
        if "カキクケコサシスセソタチツテトハヒフヘホ".contains(c) {
            return char::from_u32(c as u32 + 1);
        }
        if c == 'ウ' {
            return Some('ヴ');
        }
        if let Some(i) = "ワヰヱヲ".chars().position(|v| v == c) {
            return char::from_u32(0x30f7 + i as u32);
        }
    }
    if mark == '゜' && "ハヒフヘホ".contains(c) {
        return char::from_u32(c as u32 + 2);
    }
    None
}
fn wide(text: &str, kana_only: bool) -> String {
    let mut result = String::new();
    for c in text.chars() {
        let c = match c {
            ' ' if !kana_only => '\u{3000}',
            '!'..='~' if !kana_only => char::from_u32(c as u32 + 0xfee0).unwrap_or(c),
            '\u{ff61}'..='\u{ff65}' if kana_only => c,
            '\u{ff61}'..='\u{ff9f}' => FULL.chars().nth(c as usize - 0xff61).unwrap_or(c),
            _ => c,
        };
        if matches!(c, '゛' | '゜')
            && let Some(previous) = result.chars().last()
            && let Some(combined) = compose(previous, c)
        {
            result.pop();
            result.push(combined);
            continue;
        }
        result.push(c);
    }
    result
}
fn narrow(text: &str) -> String {
    let mut forms = std::collections::BTreeMap::new();
    for (index, base) in FULL.chars().enumerate() {
        let half = char::from_u32(0xff61 + index as u32).unwrap_or(base);
        forms.insert(base, half.to_string());
        for (mark, half_mark) in [('゛', 'ﾞ'), ('゜', 'ﾟ')] {
            if let Some(combined) = compose(base, mark) {
                forms.insert(combined, format!("{half}{half_mark}"));
            }
        }
    }
    let mut result = String::new();
    for c in text.chars() {
        if c == '\u{3000}' {
            result.push(' ');
        } else if ('\u{ff01}'..='\u{ff5e}').contains(&c) {
            result.push(char::from_u32(c as u32 - 0xfee0).unwrap_or(c));
        } else if let Some(half) = forms.get(&c) {
            result.push_str(half);
        } else {
            result.push(c);
        }
    }
    result
}
pub(super) fn convert(args: &[Value]) -> R<Value> {
    if args.len() > 3 {
        return Err(VbaError::new(450));
    }
    let value = required(args, 0)?;
    let mode = required(args, 1)?.to_i16()?;
    let lcid = args.get(2).filter(|v| !matches!(v, Value::Missing)).map(Value::to_i32).transpose()?.unwrap_or(0);
    let (locale, page) = resolve(lcid)?;
    let language = locale & 0x3ff;
    let japanese = language == 17;
    let east_asia = matches!(language, 4 | 17 | 18);
    let turkish = matches!(language, 31 | 44);
    if mode < 0 || mode & !255 != 0 || mode & 12 == 12 || mode & 48 == 48 || mode & 192 == 192 {
        return Err(error());
    }
    if mode & 12 != 0 && !east_asia || mode & 48 != 0 && !japanese {
        return Err(error());
    }
    if matches!(value, Value::Null) {
        return Ok(Value::Null);
    }
    let mut text = if mode & 64 != 0 {
        let data = bytes(value)?;
        let (decoded, invalid) = encoding(page)?.decode_without_bom_handling(&data);
        if invalid {
            return Err(error());
        }
        decoded.into_owned()
    } else {
        value.to_str()?
    };
    if text.len() > MAX {
        return Err(VbaError::new(7));
    }
    // Bound intermediate case/width expansion before allocating it.
    if text.len().checked_mul(4).is_none_or(|n| n > MAX) {
        return Err(VbaError::new(7));
    }
    if mode & 4 != 0 || mode & 32 != 0 {
        text = wide(&text, mode & 4 == 0);
    }
    if mode & 16 != 0 {
        text = text
            .chars()
            .map(|c| {
                if ('\u{3041}'..='\u{3096}').contains(&c) || ('\u{309d}'..='\u{309e}').contains(&c) { char::from_u32(c as u32 + 0x60).unwrap_or(c) } else { c }
            })
            .collect();
    }
    if mode & 32 != 0 {
        text = text
            .chars()
            .map(|c| {
                if ('\u{30a1}'..='\u{30f6}').contains(&c) || ('\u{30fd}'..='\u{30fe}').contains(&c) { char::from_u32(c as u32 - 0x60).unwrap_or(c) } else { c }
            })
            .collect();
    }
    text = case(&text, mode & 3, turkish);
    if mode & 8 != 0 {
        text = narrow(&text);
    }
    if mode & 128 != 0 {
        let (encoded, _, invalid) = encoding(page)?.encode(&text);
        if invalid {
            return Err(error());
        }
        Ok(Value::Str(Text::packed(encoded.into_owned())))
    } else {
        Ok(Value::str(text))
    }
}
