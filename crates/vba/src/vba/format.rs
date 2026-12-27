//! VBA `Format` and `Format$` formatting ([MS-VBAL] / Microsoft Learn).
//!
//! Covers:
//! - Empty / omitted format (locale-aware general formatting)
//! - Named numeric formats: `General Number`, `Currency`, `Fixed`, `Standard`, `Percent`,
//!   `Scientific`, `Yes/No`, `True/False`, `On/Off`
//! - Named date/time formats: `General Date`, `Long Date`, `Medium Date`, `Short Date`,
//!   `Long Time`, `Medium Time`, `Short Time`
//! - User-defined numeric masks: 1–4 semicolon sections, `0`, `#`, `.`, `,` (grouping and
//!   thousands scaling), `%`, `E+`/`E-`/`e+`/`e-`, `"..."` and `\c` literals, exact decimal
//!   precision for `Currency`/`Decimal`/`LongLong`, active locale separators
//! - User-defined date/time masks: `c`, `d`..`dddddd`, `w`, `ww`, `m`..`mmmm` (including
//!   contextual minutes adjacent to `h`/`s`), `q`, `y`/`yy`/`yyyy`, `h`/`hh`, `n`/`nn`,
//!   `s`/`ss`, `ttttt`, `AM/PM`/`am/pm`/`A/P`/`a/p`/`AMPM`, `/`, `:`, `"..."` and `\c`
//!   literals, `FirstDayOfWeek` and `FirstWeekOfYear`
//! - Basic string masks: `<`, `>`, `@`, `&`, `!` with optional second section for empty/Null.
//!
//! Does not claim full Windows NLS custom-override or Access-specific format parity
//! (such as color tags `[Red]` or custom regional control-panel overrides).

use chrono::{Datelike, NaiveDateTime, Timelike};

use super::dates;
use super::regional;
use super::value::{R, Value, VbaError, parse_number};

const MAX_FORMAT_BYTES: usize = 4096;

pub(super) fn call(args: &[Value]) -> R<Value> {
    if args.len() > 4 {
        return Err(VbaError::new(450));
    }
    let expr = args.first().filter(|v| !matches!(v, Value::Missing)).ok_or_else(|| VbaError::new(449))?;
    if matches!(expr, Value::Error(_)) {
        return Err(VbaError::new(13));
    }
    let fmt = match args.get(1).filter(|v| !matches!(v, Value::Missing | Value::Null)) {
        Some(v) => v.to_str()?,
        None => String::new(),
    };
    if fmt.len() > MAX_FORMAT_BYTES {
        return Err(VbaError::new(7));
    }
    let first_day = dates::week_option(args, 2, 7)?;
    let first_week = dates::week_option(args, 3, 3)?;
    Ok(Value::str(format_value(expr, &fmt, first_day, first_week)?))
}

fn format_general(v: &Value) -> R<String> {
    match v {
        Value::Empty | Value::Null | Value::Missing => Ok(String::new()),
        Value::Str(s) => Ok(s.to_string()),
        Value::Date(_) => regional::format_date_general(v),
        Value::Double(_) | Value::Single(_) | Value::Currency(_) | Value::Decimal(_) if regional::brazil() => Ok(v.to_str()?.replace('.', ",")),
        other => other.to_str(),
    }
}

fn format_general_number(v: &Value) -> R<String> {
    match v {
        Value::Null => Ok(String::new()),
        Value::Empty => Ok("0".into()),
        Value::Str(s) => match parse_number(s) {
            Some(n) => Ok(format_f64_general(n)),
            None => Ok(s.to_string()),
        },
        Value::Date(d) => Ok(format_f64_general(*d)),
        Value::Double(_) | Value::Single(_) | Value::Currency(_) | Value::Decimal(_) if regional::brazil() => Ok(v.to_str()?.replace('.', ",")),
        other => other.to_str(),
    }
}

fn format_f64_general(n: f64) -> String {
    let s = super::value::format_number(n);
    if regional::brazil() { s.replace('.', ",") } else { s }
}

fn format_value(v: &Value, fmt: &str, first_day: i32, first_week: i32) -> R<String> {
    if fmt.is_empty() {
        return format_general(v);
    }
    let lower = fmt.to_ascii_lowercase();
    match lower.as_str() {
        "general number" => return format_general_number(v),
        "currency" => return named_numeric(v, |val| regional::format_number_value(val, 2, true, !regional::brazil(), true, true, false)),
        "fixed" => return named_numeric(v, |val| regional::format_number_value(val, 2, true, false, false, false, false)),
        "standard" => return named_numeric(v, |val| regional::format_number_value(val, 2, true, false, true, false, false)),
        "percent" => return named_numeric(v, |val| regional::format_number_value(val, 2, true, false, false, false, true)),
        "scientific" => return named_numeric(v, format_scientific_named),
        "yes/no" => return named_bool(v, "Yes", "No"),
        "true/false" => return named_bool(v, "True", "False"),
        "on/off" => return named_bool(v, "On", "Off"),
        "general date" => return named_date(v, |dt| regional::format_date_time(dt, 0)),
        "long date" => return named_date(v, |dt| regional::format_date_time(dt, 1)),
        "medium date" => {
            return named_date(v, |dt| Ok(format!("{:02}-{}-{:02}", dt.day(), regional::month_abbr(dt.month0() as usize), dt.year().rem_euclid(100))));
        }
        "short date" => return named_date(v, |dt| regional::format_date_time(dt, 2)),
        "long time" => return named_date(v, |dt| regional::format_date_time(dt, 3)),
        "medium time" => {
            return named_date(v, |dt| {
                let h = dt.hour();
                let h12 = if h.is_multiple_of(12) { 12 } else { h % 12 };
                Ok(format!("{h12:02}:{:02} {}", dt.minute(), if h < 12 { "AM" } else { "PM" }))
            });
        }
        "short time" => return named_date(v, |dt| regional::format_date_time(dt, 4)),
        _ => {}
    }

    let sections = split_sections(fmt)?;
    let kind = classify_format(&sections);
    match kind {
        FormatKind::Numeric => format_numeric_sections(v, &sections),
        FormatKind::DateTime => format_date_sections(v, &sections, first_day, first_week),
        FormatKind::String => format_string_sections(v, &sections),
    }
}

fn named_numeric(v: &Value, f: impl FnOnce(&Value) -> R<String>) -> R<String> {
    match v {
        Value::Null => Ok(String::new()),
        Value::Str(s) if parse_number(s).is_none() => Ok(s.to_string()),
        other => f(other),
    }
}

fn named_bool(v: &Value, t: &str, f: &str) -> R<String> {
    match v {
        Value::Null => Ok(String::new()),
        Value::Str(s) => match v.to_bool() {
            Ok(b) => Ok(if b { t } else { f }.into()),
            Err(_) => Ok(s.to_string()),
        },
        other => Ok(if other.to_bool()? { t } else { f }.into()),
    }
}

fn named_date(v: &Value, f: impl FnOnce(NaiveDateTime) -> R<String>) -> R<String> {
    match v {
        Value::Null => Ok(String::new()),
        Value::Str(s) => match dates::date(v) {
            Ok(dt) => f(dt),
            Err(_) => Ok(s.to_string()),
        },
        other => f(dates::date(other)?),
    }
}

fn format_scientific_named(v: &Value) -> R<String> {
    let n = v.to_f64()?;
    if !n.is_finite() {
        return Err(VbaError::new(6));
    }
    let neg = n < 0.0;
    let abs = n.abs();
    let s = format!("{abs:.2E}");
    let (mantissa, exp_str) = s.split_once('E').unwrap_or((&s, "0"));
    let exp: i32 = exp_str.parse().unwrap_or(0);
    let mantissa = if regional::brazil() { mantissa.replace('.', ",") } else { mantissa.to_string() };
    let sign = if neg && abs != 0.0 { "-" } else { "" };
    let exp_sign = if exp < 0 { '-' } else { '+' };
    Ok(format!("{sign}{mantissa}E{exp_sign}{:02}", exp.abs()))
}

fn split_sections(fmt: &str) -> R<Vec<&str>> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut in_quotes = false;
    let mut escaped = false;
    for (idx, ch) in fmt.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if in_quotes {
            if ch == '"' {
                in_quotes = false;
            }
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '"' => in_quotes = true,
            ';' => {
                out.push(fmt.get(start..idx).unwrap_or(""));
                start = idx + 1;
            }
            _ => {}
        }
    }
    out.push(fmt.get(start..).unwrap_or(""));
    if out.len() > 4 {
        return Err(VbaError::new(5));
    }
    Ok(out)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FormatKind {
    Numeric,
    DateTime,
    String,
}

fn classify_format(sections: &[&str]) -> FormatKind {
    let mut has_num = false;
    let mut has_date = false;
    let mut has_str = false;
    for sec in sections {
        let mut chars = sec.chars().peekable();
        let mut in_quotes = false;
        while let Some(ch) = chars.next() {
            if in_quotes {
                if ch == '"' {
                    in_quotes = false;
                }
                continue;
            }
            match ch {
                '\\' => {
                    chars.next();
                }
                '"' => in_quotes = true,
                '0' | '#' => has_num = true,
                '@' | '&' | '<' | '>' => has_str = true,
                'y' | 'Y' | 'm' | 'M' | 'd' | 'D' | 'h' | 'H' | 'n' | 'N' | 's' | 'S' | 'w' | 'W' | 'q' | 'Q' | 'c' | 'C' => has_date = true,
                't' | 'T' => {
                    let rest: String = std::iter::once(ch).chain(chars.clone().take(4)).collect();
                    if rest.eq_ignore_ascii_case("ttttt") {
                        has_date = true;
                        for _ in 0..4 {
                            chars.next();
                        }
                    }
                }
                'a' | 'A' => {
                    let rest: String = std::iter::once(ch).chain(chars.clone().take(4)).collect();
                    let lower = rest.to_ascii_lowercase();
                    if lower.starts_with("am/pm") || lower.starts_with("ampm") || lower.starts_with("a/p") {
                        has_date = true;
                    }
                }
                _ => {}
            }
        }
    }
    if has_num {
        FormatKind::Numeric
    } else if has_date {
        FormatKind::DateTime
    } else if has_str {
        FormatKind::String
    } else {
        FormatKind::Numeric
    }
}

// ---------------------------------------------------------------------------
// User-defined Numeric Formats
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
enum NumTok {
    Zero,
    Hash,
    Dot,
    Comma,
    Percent,
    Exp { upper: bool, plus: bool },
    Lit(char),
}

fn tokenize_numeric(sec: &str) -> Vec<NumTok> {
    let chars: Vec<char> = sec.chars().collect();
    let mut out = Vec::with_capacity(chars.len());
    let mut i = 0;
    let mut seen_dot = false;
    let mut seen_exp = false;
    while let Some(&ch) = chars.get(i) {
        match ch {
            '\\' => {
                if let Some(&next) = chars.get(i + 1) {
                    out.push(NumTok::Lit(next));
                    i += 2;
                } else {
                    i += 1;
                }
            }
            '"' => {
                i += 1;
                while let Some(&q) = chars.get(i) {
                    i += 1;
                    if q == '"' {
                        break;
                    }
                    out.push(NumTok::Lit(q));
                }
            }
            '0' => {
                out.push(NumTok::Zero);
                i += 1;
            }
            '#' => {
                out.push(NumTok::Hash);
                i += 1;
            }
            '.' if !seen_dot && !seen_exp => {
                seen_dot = true;
                out.push(NumTok::Dot);
                i += 1;
            }
            ',' if !seen_exp => {
                out.push(NumTok::Comma);
                i += 1;
            }
            '%' if !seen_exp => {
                out.push(NumTok::Percent);
                i += 1;
            }
            c @ ('E' | 'e') if !seen_exp => {
                if let Some(&sign @ ('+' | '-')) = chars.get(i + 1) {
                    seen_exp = true;
                    out.push(NumTok::Exp { upper: c == 'E', plus: sign == '+' });
                    i += 2;
                } else {
                    out.push(NumTok::Lit(c));
                    i += 1;
                }
            }
            c => {
                out.push(NumTok::Lit(c));
                i += 1;
            }
        }
    }
    out
}

fn render_literal_only(sec: &str) -> String {
    let mut out = String::new();
    let mut chars = sec.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => {
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            }
            '"' => {
                for q in chars.by_ref() {
                    if q == '"' {
                        break;
                    }
                    out.push(q);
                }
            }
            c => out.push(c),
        }
    }
    out
}

fn format_numeric_sections(v: &Value, sections: &[&str]) -> R<String> {
    if matches!(v, Value::Null) {
        return Ok(sections.get(3).filter(|s| !s.is_empty()).map(|s| render_literal_only(s)).unwrap_or_default());
    }
    if let Value::Str(s) = v
        && parse_number(s).is_none()
    {
        return Ok(s.to_string());
    }
    let (is_neg, is_zero) = match v {
        Value::Decimal(_) | Value::Currency(_) | Value::LongLong(_) => {
            let d = v.to_decimal()?;
            (d.is_sign_negative() && !d.is_zero(), d.is_zero())
        }
        _ => {
            let x = v.to_f64()?;
            if !x.is_finite() {
                return Err(VbaError::new(6));
            }
            (x < 0.0, x == 0.0)
        }
    };

    let first = sections.first().copied().unwrap_or("");
    // Microsoft Learn section rules:
    // 1 section: all values (negative gets automatic `-`)
    // 2 sections: pos/zero; neg (empty neg falls back to pos with `-`)
    // 3-4 sections: pos; neg; zero [; null] (empty section falls back to pos)
    let (sec, auto_minus) = if is_zero {
        match sections.get(2) {
            Some(s) if !s.is_empty() => (*s, false),
            _ => (first, false),
        }
    } else if is_neg {
        match sections.get(1) {
            Some(s) if !s.is_empty() => (*s, false),
            _ => (first, true),
        }
    } else {
        (first, false)
    };

    if sec.is_empty() {
        return Ok(String::new());
    }
    format_numeric_section(v, sec, auto_minus)
}

struct CommaLayout {
    scale_commas: usize,
    grouping: bool,
    int_comma_is_literal: Vec<bool>,
    frac_comma_is_literal: Vec<bool>,
}

fn comma_layout(int_toks: &[NumTok], frac_toks: &[NumTok]) -> CommaLayout {
    // Commas after the last digit placeholder in integer or fractional parts scale down by 1000 each;
    // commas between the first and last integer digit placeholder enable thousands grouping.
    let first_digit_int = int_toks.iter().position(|t| matches!(t, NumTok::Zero | NumTok::Hash));
    let last_digit_int = int_toks.iter().rposition(|t| matches!(t, NumTok::Zero | NumTok::Hash));
    let last_digit_frac = frac_toks.iter().rposition(|t| matches!(t, NumTok::Zero | NumTok::Hash));
    let mut scale_commas = 0usize;
    let mut grouping = false;
    let mut int_comma_is_literal = vec![false; int_toks.len()];
    let mut frac_comma_is_literal = vec![false; frac_toks.len()];
    for (idx, tok) in int_toks.iter().enumerate() {
        if matches!(tok, NumTok::Comma) {
            match (first_digit_int, last_digit_int) {
                (Some(_), Some(last)) if idx > last => scale_commas += 1,
                (Some(first), Some(last)) if idx > first && idx < last => grouping = true,
                _ => {
                    if let Some(slot) = int_comma_is_literal.get_mut(idx) {
                        *slot = true;
                    }
                }
            }
        }
    }
    for (idx, tok) in frac_toks.iter().enumerate() {
        if matches!(tok, NumTok::Comma) {
            if last_digit_frac.is_some_and(|last| idx > last) {
                scale_commas += 1;
            } else if let Some(slot) = frac_comma_is_literal.get_mut(idx) {
                *slot = true;
            }
        }
    }

    CommaLayout { scale_commas, grouping, int_comma_is_literal, frac_comma_is_literal }
}

fn format_numeric_section(v: &Value, sec: &str, auto_minus: bool) -> R<String> {
    let tokens = tokenize_numeric(sec);
    let exp_pos = tokens.iter().position(|t| matches!(t, NumTok::Exp { .. }));
    let (mantissa_toks, exp_toks) = match exp_pos {
        Some(pos) => {
            let head = tokens.get(..pos).unwrap_or(&[]);
            let exp = tokens.get(pos);
            let tail = tokens.get(pos + 1..).unwrap_or(&[]);
            (head, exp.map(|e| (e, tail)))
        }
        None => (tokens.as_slice(), None),
    };

    let has_digits = mantissa_toks.iter().any(|t| matches!(t, NumTok::Zero | NumTok::Hash));
    if !has_digits {
        return Ok(render_literal_only(sec));
    }

    let percent_count = mantissa_toks.iter().filter(|t| matches!(t, NumTok::Percent)).count();
    let dot_pos = mantissa_toks.iter().position(|t| matches!(t, NumTok::Dot));
    let (int_toks, frac_toks) = match dot_pos {
        Some(pos) => (mantissa_toks.get(..pos).unwrap_or(&[]), mantissa_toks.get(pos + 1..).unwrap_or(&[])),
        None => (mantissa_toks, &[][..]),
    };

    let CommaLayout { scale_commas, grouping, int_comma_is_literal, frac_comma_is_literal } = comma_layout(int_toks, frac_toks);

    let int_placeholders = int_toks.iter().filter(|t| matches!(t, NumTok::Zero | NumTok::Hash)).count();
    let min_int = int_toks.iter().filter(|t| matches!(t, NumTok::Zero)).count();
    let frac_placeholders = frac_toks.iter().filter(|t| matches!(t, NumTok::Zero | NumTok::Hash)).count();

    if let Some((NumTok::Exp { upper, plus }, exp_tail)) = exp_toks {
        let mut x = v.to_f64()?.abs();
        if !x.is_finite() {
            return Err(VbaError::new(6));
        }
        if percent_count > 0 {
            x *= 100f64.powi(percent_count as i32);
        }
        if scale_commas > 0 {
            x /= 1000f64.powi(scale_commas as i32);
        }
        if !x.is_finite() {
            return Err(VbaError::new(6));
        }

        let target_int_digits = int_placeholders.max(1);
        let (mut exp_val, mut scaled) = if x == 0.0 {
            (0i32, 0.0)
        } else {
            let e = x.log10().floor() as i32;
            let shift = e - (target_int_digits as i32 - 1);
            (shift, x / 10f64.powi(shift))
        };

        let factor = 10f64.powi(frac_placeholders as i32);
        let mut rounded = (scaled * factor).round() / factor;
        let limit = 10f64.powi(target_int_digits as i32);
        if rounded >= limit && x != 0.0 {
            scaled /= 10.0;
            exp_val += 1;
            rounded = (scaled * factor).round() / factor;
        }
        let raw = format!("{rounded:.frac_placeholders$}");
        let (int_raw, frac_raw) = raw.split_once('.').unwrap_or((&raw, ""));
        let mantissa_str = render_mantissa(
            MantissaPattern {
                int_toks,
                frac_toks,
                comma_is_literal: &int_comma_is_literal,
                frac_comma_is_literal: &frac_comma_is_literal,
                has_dot: dot_pos.is_some(),
                int_placeholders,
                min_int,
                grouping,
                auto_minus,
            },
            int_raw,
            frac_raw,
        );

        let exp_min = exp_tail.iter().filter(|t| matches!(t, NumTok::Zero)).count();
        let mut exp_digits = exp_val.unsigned_abs().to_string();
        while exp_digits.len() < exp_min {
            exp_digits.insert(0, '0');
        }
        let exp_sign = if exp_val < 0 {
            "-"
        } else if *plus {
            "+"
        } else {
            ""
        };
        let mut out = mantissa_str;
        out.push(if *upper { 'E' } else { 'e' });
        out.push_str(exp_sign);
        let exp_slots = exp_tail.iter().filter(|t| matches!(t, NumTok::Zero | NumTok::Hash)).count();
        if exp_slots == 0 {
            out.push_str(&exp_digits);
            for tok in exp_tail {
                if let NumTok::Lit(c) = tok {
                    out.push(*c);
                }
            }
        } else {
            let mut d_chars = exp_digits.chars();
            let extra = exp_digits.len().saturating_sub(exp_slots);
            let mut slot_seen = 0usize;
            for tok in exp_tail {
                match tok {
                    NumTok::Zero | NumTok::Hash => {
                        if slot_seen == 0 {
                            for _ in 0..extra {
                                if let Some(c) = d_chars.next() {
                                    out.push(c);
                                }
                            }
                        }
                        slot_seen += 1;
                        let remaining_slots = exp_slots - slot_seen + 1;
                        let remaining_digits = d_chars.as_str().len();
                        if remaining_digits >= remaining_slots
                            && let Some(c) = d_chars.next()
                        {
                            out.push(c);
                        }
                    }
                    NumTok::Lit(c) => out.push(*c),
                    NumTok::Percent => out.push('%'),
                    NumTok::Comma => out.push(','),
                    NumTok::Dot => out.push('.'),
                    NumTok::Exp { .. } => {}
                }
            }
        }
        return Ok(out);
    }

    let raw = format_magnitude_digits(v, frac_placeholders, percent_count, scale_commas)?;
    let (int_raw, frac_raw) = raw.split_once('.').unwrap_or((&raw, ""));
    Ok(render_mantissa(
        MantissaPattern {
            int_toks,
            frac_toks,
            comma_is_literal: &int_comma_is_literal,
            frac_comma_is_literal: &frac_comma_is_literal,
            has_dot: dot_pos.is_some(),
            int_placeholders,
            min_int,
            grouping,
            auto_minus,
        },
        int_raw,
        frac_raw,
    ))
}

fn format_magnitude_digits(v: &Value, frac_places: usize, percent_count: usize, scale_commas: usize) -> R<String> {
    if scale_commas == 0 && matches!(v, Value::Decimal(_) | Value::Currency(_) | Value::LongLong(_)) {
        let d = v.to_decimal()?;
        let mut s = d.mantissa().unsigned_abs().to_string();
        let scale = d.scale() as usize;
        let shift = percent_count.saturating_mul(2);
        if scale > shift {
            let n = scale - shift;
            s = format!("{s:0>width$}", width = n + 1);
            s.insert(s.len() - n, '.');
        } else {
            s.push_str(&"0".repeat(shift - scale));
        }
        let (head, tail) = s.split_once('.').unwrap_or((&s, ""));
        let mut digits = format!("{head}{tail:0<frac_places$}");
        let keep = head.len() + frac_places;
        if let Some(&next) = digits.as_bytes().get(keep) {
            let up = next >= b'5';
            digits.truncate(keep);
            if up {
                digits = add_one_decimal(&digits);
            }
        }
        digits = format!("{digits:0>width$}", width = frac_places + 1);
        if frac_places > 0 {
            digits.insert(digits.len() - frac_places, '.');
        }
        return Ok(digits);
    }

    let mut x = v.to_f64()?.abs();
    if !x.is_finite() {
        return Err(VbaError::new(6));
    }
    if percent_count > 0 {
        x *= 100f64.powi(percent_count as i32);
    }
    if scale_commas > 0 {
        x /= 1000f64.powi(scale_commas as i32);
    }
    if !x.is_finite() {
        return Err(VbaError::new(6));
    }
    if frac_places == 0 {
        return Ok(format!("{:.0}", x.round()));
    }
    let factor = 10f64.powi(frac_places as i32);
    if factor.is_finite() && (x * factor).is_finite() && (x * factor) < 4.5e15 {
        let rounded = (x * factor).round() / factor;
        Ok(format!("{rounded:.frac_places$}"))
    } else {
        Ok(format!("{x:.frac_places$}"))
    }
}

fn add_one_decimal(digits: &str) -> String {
    let mut bytes = digits.as_bytes().to_vec();
    let mut carry = true;
    for b in bytes.iter_mut().rev() {
        if !carry {
            break;
        }
        if *b == b'9' {
            *b = b'0';
        } else {
            *b += 1;
            carry = false;
        }
    }
    if carry {
        bytes.insert(0, b'1');
    }
    String::from_utf8(bytes).unwrap_or_else(|_| digits.to_string())
}

struct MantissaPattern<'a> {
    int_toks: &'a [NumTok],
    frac_toks: &'a [NumTok],
    comma_is_literal: &'a [bool],
    frac_comma_is_literal: &'a [bool],
    has_dot: bool,
    int_placeholders: usize,
    min_int: usize,
    grouping: bool,
    auto_minus: bool,
}

fn render_mantissa(pattern: MantissaPattern<'_>, int_raw: &str, frac_raw: &str) -> String {
    let MantissaPattern { int_toks, frac_toks, comma_is_literal, frac_comma_is_literal, has_dot, int_placeholders, min_int, grouping, auto_minus } = pattern;
    let dec_sep = regional::decimal_sep();
    let grp_sep = regional::group_sep();

    let mut int_digits = int_raw.trim_start_matches('0').to_string();
    while int_digits.len() < min_int {
        int_digits.insert(0, '0');
    }

    let frac_bytes = frac_raw.as_bytes();
    let mut last_required_frac = 0usize;
    let mut slot = 0usize;
    for tok in frac_toks {
        if matches!(tok, NumTok::Zero | NumTok::Hash) {
            let d = frac_bytes.get(slot).copied().unwrap_or(b'0');
            if matches!(tok, NumTok::Zero) || d != b'0' {
                last_required_frac = slot + 1;
            }
            slot += 1;
        }
    }
    let emitted_frac = frac_raw.get(..last_required_frac.min(frac_raw.len())).unwrap_or("");
    let nonzero_emitted = int_digits.bytes().any(|b| matches!(b, b'1'..=b'9')) || emitted_frac.bytes().any(|b| matches!(b, b'1'..=b'9'));

    let mut out = String::new();
    if auto_minus && nonzero_emitted {
        out.push('-');
    }

    let int_chars: Vec<char> = int_digits.chars().collect();
    let total_int_digits = int_chars.len();
    let emit_digit_with_group = |out: &mut String, digit_idx: usize| {
        if let Some(&ch) = int_chars.get(digit_idx) {
            if grouping && digit_idx > 0 && (total_int_digits - digit_idx).is_multiple_of(3) {
                out.push(grp_sep);
            }
            out.push(ch);
        }
    };

    if int_placeholders == 0 {
        for i in 0..total_int_digits {
            emit_digit_with_group(&mut out, i);
        }
        for (idx, tok) in int_toks.iter().enumerate() {
            match tok {
                NumTok::Lit(c) => out.push(*c),
                NumTok::Percent => out.push('%'),
                NumTok::Comma if comma_is_literal.get(idx).copied().unwrap_or(false) => out.push(','),
                _ => {}
            }
        }
    } else {
        let mut digit_idx = 0usize;
        let overflow = total_int_digits.saturating_sub(int_placeholders);
        let mut seen_slots = 0usize;
        for (idx, tok) in int_toks.iter().enumerate() {
            match tok {
                NumTok::Zero | NumTok::Hash => {
                    if seen_slots == 0 {
                        for _ in 0..overflow {
                            emit_digit_with_group(&mut out, digit_idx);
                            digit_idx += 1;
                        }
                    }
                    let remaining_slots = int_placeholders - seen_slots;
                    let remaining_digits = total_int_digits - digit_idx;
                    seen_slots += 1;
                    if remaining_digits >= remaining_slots {
                        emit_digit_with_group(&mut out, digit_idx);
                        digit_idx += 1;
                    }
                }
                NumTok::Lit(c) => out.push(*c),
                NumTok::Percent => out.push('%'),
                NumTok::Comma if comma_is_literal.get(idx).copied().unwrap_or(false) => out.push(','),
                _ => {}
            }
        }
    }

    if has_dot && !emitted_frac.is_empty() {
        out.push(dec_sep);
    }

    let mut frac_idx = 0usize;
    for (idx, tok) in frac_toks.iter().enumerate() {
        match tok {
            NumTok::Zero | NumTok::Hash => {
                if frac_idx < emitted_frac.len()
                    && let Some(&c) = emitted_frac.as_bytes().get(frac_idx)
                {
                    out.push(c as char);
                }
                frac_idx += 1;
            }
            NumTok::Lit(c) => out.push(*c),
            NumTok::Percent => out.push('%'),
            NumTok::Comma if frac_comma_is_literal.get(idx).copied().unwrap_or(false) => out.push(','),
            NumTok::Comma => {}
            NumTok::Dot => out.push('.'),
            NumTok::Exp { .. } => {}
        }
    }

    out
}

// ---------------------------------------------------------------------------
// User-defined Date / Time Formats
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
enum DateTok {
    Lit(String),
    DateSep,
    TimeSep,
    GeneralDate,
    LongDate,
    ShortDate,
    LongTime,
    WeekdayFull,
    WeekdayAbbr,
    Day2,
    Day1,
    MonthFull,
    MonthAbbr,
    MonthOrMin2,
    MonthOrMin1,
    Year4,
    Year2,
    DayOfYear,
    Quarter,
    WeekOfYear,
    WeekdayNum,
    Hour2,
    Hour1,
    Min2,
    Min1,
    Sec2,
    Sec1,
    AmPmSlash { am: String, pm: String },
    AmPmLocale,
}

impl DateTok {
    fn is_significant(&self) -> bool {
        !matches!(self, DateTok::Lit(_) | DateTok::DateSep | DateTok::TimeSep)
    }
}

fn format_date_sections(v: &Value, sections: &[&str], first_day: i32, first_week: i32) -> R<String> {
    if matches!(v, Value::Null) {
        return Ok(sections.get(3).filter(|s| !s.is_empty()).map(|s| render_literal_only(s)).unwrap_or_default());
    }
    let dt = match v {
        Value::Str(s) => match dates::date(v) {
            Ok(dt) => dt,
            Err(_) => return Ok(s.to_string()),
        },
        other => dates::date(other)?,
    };
    format_date_mask(dt, sections.first().copied().unwrap_or(""), first_day, first_week)
}

fn date_keyword(chars: &[char], i: usize, ch: char) -> (DateTok, usize) {
    let peek_eq = |start: usize, pat: &str| -> Option<String> {
        let slice = chars.get(start..start + pat.len())?;
        let text: String = slice.iter().collect();
        if text.eq_ignore_ascii_case(pat) { Some(text) } else { None }
    };

    if let Some(m) = peek_eq(i, "am/pm") {
        let (am, pm) = m.split_once('/').unwrap_or(("AM", "PM"));
        return (DateTok::AmPmSlash { am: am.to_string(), pm: pm.to_string() }, 5);
    }
    if peek_eq(i, "ampm").is_some() {
        return (DateTok::AmPmLocale, 4);
    }
    if let Some(m) = peek_eq(i, "a/p") {
        let (am, pm) = m.split_once('/').unwrap_or(("A", "P"));
        return (DateTok::AmPmSlash { am: am.to_string(), pm: pm.to_string() }, 3);
    }
    for (pattern, token) in [
        ("dddddd", DateTok::LongDate),
        ("ddddd", DateTok::ShortDate),
        ("ttttt", DateTok::LongTime),
        ("dddd", DateTok::WeekdayFull),
        ("ddd", DateTok::WeekdayAbbr),
        ("dd", DateTok::Day2),
        ("d", DateTok::Day1),
        ("mmmm", DateTok::MonthFull),
        ("mmm", DateTok::MonthAbbr),
        ("mm", DateTok::MonthOrMin2),
        ("m", DateTok::MonthOrMin1),
        ("yyyy", DateTok::Year4),
        ("yy", DateTok::Year2),
        ("y", DateTok::DayOfYear),
        ("ww", DateTok::WeekOfYear),
        ("w", DateTok::WeekdayNum),
        ("q", DateTok::Quarter),
        ("hh", DateTok::Hour2),
        ("h", DateTok::Hour1),
        ("nn", DateTok::Min2),
        ("n", DateTok::Min1),
        ("ss", DateTok::Sec2),
        ("s", DateTok::Sec1),
        ("c", DateTok::GeneralDate),
    ] {
        if peek_eq(i, pattern).is_some() {
            return (token, pattern.len());
        }
    }
    (DateTok::Lit(ch.to_string()), 1)
}

fn tokenize_date(mask: &str) -> Vec<DateTok> {
    let chars: Vec<char> = mask.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;

    while let Some(&ch) = chars.get(i) {
        match ch {
            '\\' => {
                if let Some(&next) = chars.get(i + 1) {
                    out.push(DateTok::Lit(next.to_string()));
                    i += 2;
                } else {
                    i += 1;
                }
            }
            '"' => {
                i += 1;
                let mut lit = String::new();
                while let Some(&q) = chars.get(i) {
                    i += 1;
                    if q == '"' {
                        break;
                    }
                    lit.push(q);
                }
                out.push(DateTok::Lit(lit));
            }
            '/' => {
                out.push(DateTok::DateSep);
                i += 1;
            }
            ':' => {
                out.push(DateTok::TimeSep);
                i += 1;
            }
            _ => {
                let (token, width) = date_keyword(&chars, i, ch);
                out.push(token);
                i += width;
            }
        }
    }
    out
}

fn format_date_mask(dt: NaiveDateTime, mask: &str, first_day: i32, first_week: i32) -> R<String> {
    let tokens = tokenize_date(mask);
    let has_12h = tokens.iter().any(|t| matches!(t, DateTok::AmPmSlash { .. } | DateTok::AmPmLocale));
    let hour24 = dt.hour();
    let hour_display = if has_12h { if hour24.is_multiple_of(12) { 12 } else { hour24 % 12 } } else { hour24 };
    let is_pm = hour24 >= 12;

    let mut out = String::new();
    for (idx, tok) in tokens.iter().enumerate() {
        let is_minute_context = || {
            let prev = tokens.get(..idx).and_then(|s| s.iter().rev().find(|t| t.is_significant()));
            let next = tokens.get(idx + 1..).and_then(|s| s.iter().find(|t| t.is_significant()));
            matches!(prev, Some(DateTok::Hour1 | DateTok::Hour2)) || matches!(next, Some(DateTok::Sec1 | DateTok::Sec2))
        };
        match tok {
            DateTok::Lit(s) => out.push_str(s),
            DateTok::DateSep => out.push('/'),
            DateTok::TimeSep => out.push(':'),
            DateTok::GeneralDate => out.push_str(&regional::format_date_time(dt, 0)?),
            DateTok::LongDate => out.push_str(&regional::format_date_time(dt, 1)?),
            DateTok::ShortDate => out.push_str(&regional::format_date_time(dt, 2)?),
            DateTok::LongTime => out.push_str(&regional::format_date_time(dt, 3)?),
            DateTok::WeekdayFull => out.push_str(regional::weekday_name(dt.weekday().num_days_from_sunday() as usize)),
            DateTok::WeekdayAbbr => out.push_str(regional::weekday_abbr(dt.weekday().num_days_from_sunday() as usize)),
            DateTok::Day2 => out.push_str(&format!("{:02}", dt.day())),
            DateTok::Day1 => out.push_str(&dt.day().to_string()),
            DateTok::MonthFull => out.push_str(regional::month_name(dt.month0() as usize)),
            DateTok::MonthAbbr => out.push_str(regional::month_abbr(dt.month0() as usize)),
            DateTok::MonthOrMin2 => {
                let n = if is_minute_context() { dt.minute() } else { dt.month() };
                out.push_str(&format!("{n:02}"));
            }
            DateTok::MonthOrMin1 => {
                let n = if is_minute_context() { dt.minute() } else { dt.month() };
                out.push_str(&n.to_string());
            }
            DateTok::Year4 => out.push_str(&format!("{:04}", dt.year())),
            DateTok::Year2 => out.push_str(&format!("{:02}", dt.year().rem_euclid(100))),
            DateTok::DayOfYear => out.push_str(&dt.ordinal().to_string()),
            DateTok::Quarter => out.push_str(&(dt.month0() / 3 + 1).to_string()),
            DateTok::WeekdayNum => out.push_str(&dates::weekday_number(dt.date(), first_day).to_string()),
            DateTok::WeekOfYear => out.push_str(&dates::week_number(dt.date(), first_day, first_week)?.to_string()),
            DateTok::Hour2 => out.push_str(&format!("{hour_display:02}")),
            DateTok::Hour1 => out.push_str(&hour_display.to_string()),
            DateTok::Min2 => out.push_str(&format!("{:02}", dt.minute())),
            DateTok::Min1 => out.push_str(&dt.minute().to_string()),
            DateTok::Sec2 => out.push_str(&format!("{:02}", dt.second())),
            DateTok::Sec1 => out.push_str(&dt.second().to_string()),
            DateTok::AmPmSlash { am, pm } => out.push_str(if is_pm { pm } else { am }),
            DateTok::AmPmLocale => out.push_str(regional::ampm_designator(is_pm)),
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Basic User-defined String Formats (`@`, `&`, `<`, `>`, `!`)
// ---------------------------------------------------------------------------

fn format_string_sections(v: &Value, sections: &[&str]) -> R<String> {
    let text = match v {
        Value::Null | Value::Empty | Value::Missing => String::new(),
        other => other.to_str()?,
    };
    if text.is_empty() {
        return Ok(sections.get(1).filter(|s| !s.is_empty()).map(|s| render_literal_only(s)).unwrap_or_default());
    }
    let sec = sections.first().copied().unwrap_or("");
    let mut upper = false;
    let mut lower = false;
    let mut left_to_right = false;
    let mut slots = Vec::new();
    let mut chars = sec.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => {
                if let Some(next) = chars.next() {
                    slots.push(StrTok::Lit(next));
                }
            }
            '"' => {
                for q in chars.by_ref() {
                    if q == '"' {
                        break;
                    }
                    slots.push(StrTok::Lit(q));
                }
            }
            '>' => upper = true,
            '<' => lower = true,
            '!' => left_to_right = true,
            '@' => slots.push(StrTok::At),
            '&' => slots.push(StrTok::Amp),
            c => slots.push(StrTok::Lit(c)),
        }
    }
    let transformed = if upper {
        text.to_uppercase()
    } else if lower {
        text.to_lowercase()
    } else {
        text
    };
    let placeholder_count = slots.iter().filter(|t| matches!(t, StrTok::At | StrTok::Amp)).count();
    if placeholder_count == 0 {
        return Ok(transformed);
    }
    let src: Vec<char> = transformed.chars().collect();
    let mut out = String::new();
    if left_to_right {
        let mut idx = 0usize;
        for tok in slots {
            match tok {
                StrTok::At => {
                    out.push(src.get(idx).copied().unwrap_or(' '));
                    idx += 1;
                }
                StrTok::Amp => {
                    if let Some(&c) = src.get(idx) {
                        out.push(c);
                    }
                    idx += 1;
                }
                StrTok::Lit(c) => out.push(c),
            }
        }
        if let Some(rest) = src.get(idx..) {
            out.extend(rest);
        }
    } else {
        let mut idx = src.len();
        let mut rev = Vec::new();
        for tok in slots.into_iter().rev() {
            match tok {
                StrTok::At => {
                    if let Some(next_idx) = idx.checked_sub(1) {
                        idx = next_idx;
                        if let Some(&c) = src.get(idx) {
                            rev.push(c);
                        }
                    } else {
                        rev.push(' ');
                    }
                }
                StrTok::Amp => {
                    if let Some(next_idx) = idx.checked_sub(1) {
                        idx = next_idx;
                        if let Some(&c) = src.get(idx) {
                            rev.push(c);
                        }
                    }
                }
                StrTok::Lit(c) => rev.push(c),
            }
        }
        while let Some(next_idx) = idx.checked_sub(1) {
            idx = next_idx;
            if let Some(&c) = src.get(idx) {
                rev.push(c);
            }
        }
        out.extend(rev.into_iter().rev());
    }
    Ok(out)
}

enum StrTok {
    At,
    Amp,
    Lit(char),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vba::builtins::date_serial;

    fn fmt(args: &[Value]) -> String {
        match call(args).unwrap() {
            Value::Str(s) => s.to_string(),
            other => panic!("expected Str, got {other:?}"),
        }
    }

    #[test]
    fn format_named_and_custom_patterns_respect_active_locale() {
        let br = regional::brazil();
        let dt = Value::Date(date_serial(2026, 4, 3) + (17.0 * 3600.0 + 8.0 * 60.0 + 9.0) / 86_400.0);
        if br {
            assert_eq!(fmt(&[Value::Double(1234.56), Value::str("Currency")]), "R$ 1.234,56");
            assert_eq!(fmt(&[Value::Double(-1234.56), Value::str("Currency")]), "-R$ 1.234,56");
            assert_eq!(fmt(&[Value::Double(1234.56), Value::str("Fixed")]), "1234,56");
            assert_eq!(fmt(&[Value::Double(1234.56), Value::str("Standard")]), "1.234,56");
            assert_eq!(fmt(&[Value::Double(0.125), Value::str("Percent")]), "12,50%");
            assert_eq!(fmt(&[Value::Double(1234.5), Value::str("Scientific")]), "1,23E+03");
            assert_eq!(fmt(&[dt.clone(), Value::str("Short Date")]), "03/04/2026");
            assert_eq!(fmt(&[dt.clone(), Value::str("Medium Date")]), "03-abr-26");
            assert_eq!(fmt(&[dt.clone(), Value::str("Long Date")]), "sexta-feira, 3 de abril de 2026");
            assert_eq!(fmt(&[dt.clone(), Value::str("Long Time")]), "17:08:09");
            assert_eq!(fmt(&[dt.clone(), Value::str("Medium Time")]), "05:08 PM");
            assert_eq!(fmt(&[dt.clone(), Value::str("Short Time")]), "17:08");
            assert_eq!(fmt(&[Value::Double(1234.5), Value::str("#,##0.00")]), "1.234,50");
        } else {
            assert_eq!(fmt(&[Value::Double(1234.56), Value::str("Currency")]), "$1,234.56");
            assert_eq!(fmt(&[Value::Double(-1234.56), Value::str("Currency")]), "($1,234.56)");
            assert_eq!(fmt(&[Value::Double(1234.56), Value::str("Fixed")]), "1234.56");
            assert_eq!(fmt(&[Value::Double(1234.56), Value::str("Standard")]), "1,234.56");
            assert_eq!(fmt(&[Value::Double(0.125), Value::str("Percent")]), "12.50%");
            assert_eq!(fmt(&[Value::Double(1234.5), Value::str("Scientific")]), "1.23E+03");
            assert_eq!(fmt(&[dt.clone(), Value::str("Short Date")]), "4/3/2026");
            assert_eq!(fmt(&[dt.clone(), Value::str("Medium Date")]), "03-Apr-26");
            assert_eq!(fmt(&[dt.clone(), Value::str("Long Date")]), "Friday, April 3, 2026");
            assert_eq!(fmt(&[dt.clone(), Value::str("Long Time")]), "5:08:09 PM");
            assert_eq!(fmt(&[dt.clone(), Value::str("Medium Time")]), "05:08 PM");
            assert_eq!(fmt(&[dt.clone(), Value::str("Short Time")]), "17:08");
            assert_eq!(fmt(&[Value::Double(1234.5), Value::str("#,##0.00")]), "1,234.50");
        }
    }

    #[test]
    fn format_sections_scaling_scientific_dates_and_errors() {
        let sep = regional::decimal_sep();
        let grp = regional::group_sep();
        assert_eq!(fmt(&[Value::Double(12.3), Value::str("0.0#")]), format!("12{sep}3"));
        assert_eq!(fmt(&[Value::Double(12.0), Value::str("0.##")]), "12");
        assert_eq!(fmt(&[Value::Double(0.0), Value::str("#")]), "");
        assert_eq!(fmt(&[Value::Double(1_500_000.0), Value::str("#,##0,")]), format!("1{grp}500"));
        assert_eq!(fmt(&[Value::Double(1_500_000.0), Value::str("0.0,,")]), format!("1{sep}5"));
        assert_eq!(fmt(&[Value::Double(-42.5), Value::str("0.00;(0.00);\"Zero\"")]), format!("(42{sep}50)"));
        assert_eq!(fmt(&[Value::Double(0.0), Value::str("0.00;(0.00);\"Zero\"")]), "Zero");
        // Empty middle section falls back to positive section with sign (Microsoft Learn rule).
        assert_eq!(fmt(&[Value::Double(-1234.0), Value::str("$#,##0;;\\Z\\e\\r\\o")]), format!("-$1{grp}234"));
        assert_eq!(fmt(&[Value::Double(0.0), Value::str("$#,##0;;\\Z\\e\\r\\o")]), "Zero");
        assert_eq!(fmt(&[Value::Null, Value::str("0.00;-0.00;0.00;\"N/A\"")]), "N/A");
        assert_eq!(fmt(&[Value::Null, Value::str("0.00")]), "");
        assert_eq!(fmt(&[Value::Double(1234.5), Value::str("0.00E-00")]), format!("1{sep}23E03"));
        assert_eq!(fmt(&[Value::Double(0.005), Value::str("0.00e+00")]), format!("5{sep}00e-03"));
        assert_eq!(fmt(&[Value::Int(5), Value::str("000-00")]), "000-05");
        assert_eq!(fmt(&[Value::str("abc"), Value::str(">")]), "ABC");
        assert_eq!(fmt(&[Value::str("ABC"), Value::str("<")]), "abc");
        assert_eq!(fmt(&[Value::str("1234"), Value::str("@@-@@")]), "12-34");

        // Contextual m/mm as month vs minute, plus 12h/24h and week rules.
        let dt = Value::Date(date_serial(2026, 4, 3) + (17.0 * 3600.0 + 8.0 * 60.0 + 9.0) / 86_400.0);
        assert_eq!(fmt(&[dt.clone(), Value::str("yyyy-mm-dd hh:mm:ss")]), "2026-04-03 17:08:09");
        assert_eq!(fmt(&[dt.clone(), Value::str("h:m:s am/pm")]), "5:8:9 pm");
        assert_eq!(fmt(&[dt.clone(), Value::str("hh:nn A/P")]), "05:08 P");
        assert_eq!(fmt(&[dt.clone(), Value::str("mm:ss")]), "08:09");
        assert_eq!(fmt(&[dt.clone(), Value::str("\"Q\"q-yyyy")]), "Q2-2026");
        assert_eq!(fmt(&[dt, Value::str("w"), Value::Int(2)]), "5");

        // Errors.
        assert_eq!(call(&[]).unwrap_err().number, 449);
        assert_eq!(call(&[Value::Error(2001), Value::str("0")]).unwrap_err().number, 13);
        assert_eq!(call(&[Value::Int(1), Value::str("0"), Value::Int(1), Value::Int(1), Value::Int(1)]).unwrap_err().number, 450);
        assert_eq!(call(&[Value::Int(1), Value::str("0;0;0;0;0")]).unwrap_err().number, 5);
        assert_eq!(call(&[Value::Int(1), Value::str("ww"), Value::Int(8)]).unwrap_err().number, 5);
    }
}
