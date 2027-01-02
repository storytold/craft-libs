//! Locale-sensitive VBA conversions. Literal tokens and serialized values stay invariant.
use super::value::{R, Value, VbaError};
use chrono::{Datelike, Timelike};
use std::sync::OnceLock;

pub(super) fn brazil() -> bool {
    static BR: OnceLock<bool> = OnceLock::new();
    *BR.get_or_init(|| {
        if let Ok(s) = std::env::var("GRIDCRAFT_VBA_LOCALE") {
            match s.to_ascii_lowercase().replace('_', "-").as_str() {
                "pt-br" => return true,
                "en-us" => return false,
                _ => {}
            }
        }
        #[cfg(windows)]
        {
            craft_win32::vba::user_default_lcid() & 0xffff == 0x0416
        }
        #[cfg(not(windows))]
        {
            ["LC_ALL", "LC_NUMERIC", "LANG"]
                .iter()
                .filter_map(|k| std::env::var(k).ok())
                .find(|v| !v.is_empty())
                .is_some_and(|v| v.split('.').next().is_some_and(|s| s.eq_ignore_ascii_case("pt_BR") || s.eq_ignore_ascii_case("pt-BR")))
        }
    })
}

pub(super) fn normalize(input: &str) -> R<String> {
    let bad = || VbaError::new(13);
    if input.len() > 4096 {
        return Err(VbaError::new(7));
    }
    let br = brazil();
    let (point, group, symbol) = if br { (',', '.', "R$") } else { ('.', ',', "$") };
    let raw = input.trim();
    let parens = raw.starts_with('(') && raw.ends_with(')');
    let raw = if parens { raw[1..raw.len() - 1].trim() } else { raw };
    let prefix = raw.strip_prefix(symbol);
    let raw = prefix.unwrap_or(raw).trim_start();
    let (neg, raw) = match raw.as_bytes().first() {
        Some(b'-' | b'+') if parens => return Err(bad()),
        Some(sign @ (b'-' | b'+')) => (*sign == b'-', raw[1..].trim_start()),
        _ => (parens, raw),
    };
    let raw = if prefix.is_none() { raw.strip_prefix(symbol).unwrap_or(raw).trim_start() } else { raw };
    let split = raw.find(['e', 'E']).unwrap_or(raw.len());
    let (mantissa, exp) = raw.split_at(split);
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if !exp.is_empty() {
        let e = exp[1..].strip_prefix(['+', '-']).unwrap_or(&exp[1..]);
        if e.is_empty() || !digits(e) {
            return Err(bad());
        }
    }
    let (whole, frac) = mantissa.split_once(point).unwrap_or((mantissa, ""));
    if !digits(frac) || whole.is_empty() && frac.is_empty() {
        return Err(bad());
    }
    let grouped = whole.contains(group);
    let mut out = String::with_capacity(raw.len() + 2);
    if neg {
        out.push('-')
    }
    for (i, g) in whole.split(group).enumerate() {
        if !digits(g) || grouped && (if i == 0 { !(1..=3).contains(&g.len()) } else { g.len() != 3 }) {
            return Err(bad());
        }
        out.push_str(g);
    }
    if whole.is_empty() {
        out.push('0')
    }
    if !frac.is_empty() {
        out.push('.');
        out.push_str(frac)
    }
    out.push_str(exp);
    Ok(out)
}

fn option(args: &[Value], index: usize, default: i32) -> R<i32> {
    Ok(args.get(index).filter(|a| !matches!(a, Value::Missing)).map(Value::to_i32).transpose()?.unwrap_or(default))
}
fn flag(args: &[Value], index: usize, default: bool) -> R<bool> {
    match option(args, index, -2)? {
        -2 => Ok(default),
        -1 => Ok(true),
        0 => Ok(false),
        _ => Err(VbaError::new(5)),
    }
}
pub(super) fn decimal_sep() -> char {
    if brazil() { ',' } else { '.' }
}
pub(super) fn group_sep() -> char {
    if brazil() { '.' } else { ',' }
}
pub(super) fn weekday_name(sunday_zero: usize) -> &'static str {
    const PT: [&str; 7] = ["domingo", "segunda-feira", "terça-feira", "quarta-feira", "quinta-feira", "sexta-feira", "sábado"];
    const EN: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
    let table = if brazil() { &PT } else { &EN };
    table.get(sunday_zero % 7).copied().unwrap_or("")
}
pub(super) fn weekday_abbr(sunday_zero: usize) -> &'static str {
    const PT: [&str; 7] = ["dom", "seg", "ter", "qua", "qui", "sex", "sáb"];
    const EN: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    let table = if brazil() { &PT } else { &EN };
    table.get(sunday_zero % 7).copied().unwrap_or("")
}
pub(super) fn month_name(jan_zero: usize) -> &'static str {
    const PT: [&str; 12] = ["janeiro", "fevereiro", "março", "abril", "maio", "junho", "julho", "agosto", "setembro", "outubro", "novembro", "dezembro"];
    const EN: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    let table = if brazil() { &PT } else { &EN };
    table.get(jan_zero % 12).copied().unwrap_or("")
}
pub(super) fn month_abbr(jan_zero: usize) -> &'static str {
    const PT: [&str; 12] = ["jan", "fev", "mar", "abr", "mai", "jun", "jul", "ago", "set", "out", "nov", "dez"];
    const EN: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let table = if brazil() { &PT } else { &EN };
    table.get(jan_zero % 12).copied().unwrap_or("")
}
pub(super) fn ampm_designator(is_pm: bool) -> &'static str {
    if brazil() {
        ""
    } else if is_pm {
        "PM"
    } else {
        "AM"
    }
}

pub(super) fn format_number_value(v: &Value, precision: usize, leading: bool, parens: bool, group: bool, currency: bool, percent: bool) -> R<String> {
    let br = brazil();
    let (point, separator) = (decimal_sep(), group_sep());
    // Keep the full decimal coefficient, including Currency's four fractional digits.
    let (negative, raw) = match v {
        Value::Decimal(_) | Value::Currency(_) | Value::LongLong(_) => {
            let d = v.to_decimal()?;
            let mut s = d.mantissa().unsigned_abs().to_string();
            let scale = d.scale() as usize;
            let places = if percent { 2 } else { 0 };
            if scale > places {
                let n = scale - places;
                s = format!("{s:0>width$}", width = n + 1);
                s.insert(s.len() - n, '.');
            } else {
                s.push_str(&"0".repeat(places - scale))
            }
            let (head, tail) = s.split_once('.').unwrap_or((&s, ""));
            let mut digits = format!("{head}{tail:0<precision$}");
            let keep = head.len() + precision;
            if let Some(&next) = digits.as_bytes().get(keep) {
                let prev_odd = keep.checked_sub(1).and_then(|k| digits.as_bytes().get(k)).is_some_and(|b| b % 2 == 1);
                let tail_nonzero = digits.as_bytes().get(keep + 1..).is_some_and(|tail| tail.iter().any(|b| *b != b'0'));
                let up = next > b'5' || next == b'5' && (prev_odd || tail_nonzero);
                digits.truncate(keep);
                if up {
                    digits = (digits.parse::<u128>().map_err(|_| VbaError::new(6))? + 1).to_string();
                }
            }
            digits = format!("{digits:0>width$}", width = precision + 1);
            if precision > 0 {
                digits.insert(digits.len() - precision, '.')
            }
            (d.is_sign_negative(), digits)
        }
        _ => {
            let n = v.to_f64()? * if percent { 100.0 } else { 1.0 };
            if !n.is_finite() {
                return Err(VbaError::new(6));
            }
            (n < 0.0, format!("{:.*}", precision, n.abs()))
        }
    };
    let negative = negative && raw.bytes().any(|b| matches!(b, b'1'..=b'9'));
    let (whole, frac) = raw.split_once('.').unwrap_or((&raw, ""));
    let mut out = String::new();
    if negative {
        out.push(if parens { '(' } else { '-' })
    }
    if currency {
        out.push_str(if br { "R$ " } else { "$" })
    }
    if leading || whole != "0" || precision == 0 {
        for (i, ch) in whole.chars().enumerate() {
            if group && i > 0 && (whole.len() - i) % 3 == 0 {
                out.push(separator)
            }
            out.push(ch);
        }
    }
    if precision > 0 {
        out.push(point);
        out.push_str(frac)
    }
    if percent {
        out.push('%')
    }
    if negative && parens {
        out.push(')')
    }
    Ok(out)
}
pub(super) fn number(args: &[Value], currency: bool, percent: bool) -> R<Value> {
    let v = args.first().filter(|v| !matches!(v, Value::Missing)).ok_or(VbaError::new(449))?;
    let br = brazil();
    let precision = match option(args, 1, -1)? {
        -1 => 2,
        n @ 0..=99 => n as usize,
        _ => return Err(VbaError::new(5)),
    };
    let leading = flag(args, 2, true)?;
    let parens = flag(args, 3, currency && !br)?;
    let group = flag(args, 4, true)?;
    Ok(Value::str(format_number_value(v, precision, leading, parens, group, currency, percent)?))
}

pub(super) fn format_date_time(dt: chrono::NaiveDateTime, named_format: i32) -> R<String> {
    let br = brazil();
    let short = dt.format(if br { "%d/%m/%Y" } else { "%-m/%-d/%Y" }).to_string();
    let time = dt.format(if br { "%H:%M:%S" } else { "%-I:%M:%S %p" }).to_string();
    Ok(match named_format {
        0 if dt.date() == super::dates::epoch()? => time,
        0 if dt.num_seconds_from_midnight() == 0 => short,
        0 => format!("{short} {time}"),
        1 if br => {
            let day = weekday_name(dt.weekday().num_days_from_sunday() as usize);
            let month = month_name(dt.month0() as usize);
            format!("{day}, {} de {month} de {}", dt.day(), dt.year())
        }
        1 => format!("{}, {} {}, {}", weekday_name(dt.weekday().num_days_from_sunday() as usize), month_name(dt.month0() as usize), dt.day(), dt.year()),
        2 => short,
        3 => time,
        4 => dt.format("%H:%M").to_string(),
        _ => return Err(VbaError::new(5)),
    })
}
pub(super) fn format_date_general(v: &Value) -> R<String> {
    format_date_time(super::dates::date(v)?, 0)
}
pub(super) fn date_time(args: &[Value]) -> R<Value> {
    let dt = super::dates::date(args.first().filter(|a| !matches!(a, Value::Missing)).ok_or(VbaError::new(449))?)?;
    Ok(Value::str(format_date_time(dt, option(args, 1, 0)?)?))
}
