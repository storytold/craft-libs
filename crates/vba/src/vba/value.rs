//! VBA values and their conversions ([MS-VBAL] §5.5: let-coercion; §5.6: operators).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::excel::XlObj;
use crate::powerpoint::PpObj;
use crate::word::WdObj;

/// Ordered values and their optional collection keys.
pub type CollectionItems = Rc<RefCell<Vec<(Option<String>, Value)>>>;

impl Obj {
    /// An object of the host application (its model answers for it).
    pub fn is_host(&self) -> bool {
        matches!(self, Obj::Xl(_) | Obj::Pp(_) | Obj::Wd(_) | Obj::Form(_) | Obj::Ado(_) | Obj::Com(_))
    }
}

/// A run-time error: VBA's number and description.
#[derive(Clone, Debug, PartialEq)]
pub struct VbaError {
    pub number: i32,
    pub description: String,
}

impl VbaError {
    pub fn new(number: i32) -> VbaError {
        VbaError { number, description: describe(number).to_string() }
    }
    pub fn with(number: i32, description: impl Into<String>) -> VbaError {
        VbaError { number, description: description.into() }
    }
}

/// VBA's messages for its error numbers.
pub fn describe(n: i32) -> &'static str {
    match n {
        3 => "Return without GoSub",
        5 => "Invalid procedure call or argument",
        6 => "Overflow",
        7 => "Out of memory",
        9 => "Subscript out of range",
        10 => "This array is fixed or temporarily locked",
        11 => "Division by zero",
        13 => "Type mismatch",
        17 => "Can't perform requested operation",
        20 => "Resume without error",
        28 => "Out of stack space",
        35 => "Sub or Function not defined",
        52 => "Bad file name or number",
        53 => "File not found",
        54 => "Bad file mode",
        55 => "File already open",
        57 => "Device I/O error",
        59 => "Bad record length",
        62 => "Input past end of file",
        63 => "Bad record number",
        67 => "Too many files",
        70 => "Permission denied",
        76 => "Path not found",
        91 => "Object variable or With block variable not set",
        92 => "For loop not initialized",
        94 => "Invalid use of Null",
        424 => "Object required",
        438 => "Object doesn't support this property or method",
        440 => "Automation error",
        448 => "Named argument not found",
        449 => "Argument not optional",
        450 => "Wrong number of arguments or invalid property assignment",
        1004 => "Application-defined or object-defined error",
        _ => "Application-defined or object-defined error",
    }
}

pub type R<T> = Result<T, VbaError>;

/// An array: its bounds per dimension and its elements (row-major on the first index).
#[derive(Debug, Default, PartialEq)]
pub struct Array {
    pub element: Option<String>,
    pub(crate) locks: Rc<Cell<usize>>,
    pub bounds: Vec<(i64, i64)>,
    pub data: Vec<Value>,
}

impl Clone for Array {
    fn clone(&self) -> Self {
        Self { bounds: self.bounds.clone(), data: self.data.clone(), element: self.element.clone(), ..Self::default() }
    }
}
/// Most elements one array may hold.
pub const MAX_ELEMENTS: usize = 10_000_000;

pub(super) fn storage_indices(bounds: &[(i64, i64)], count: usize) -> R<Vec<usize>> {
    if count > MAX_ELEMENTS || bounds.is_empty() || bounds.len() > 60 {
        return Err(VbaError::new(9));
    }
    let mut out = Vec::with_capacity(count);
    for flat in 0..count {
        let (mut rest, mut index) = (flat, 0usize);
        let mut coordinates = Vec::new();
        for (lo, hi) in bounds {
            let len =
                hi.checked_sub(*lo).and_then(|n| n.checked_add(1)).and_then(|n| usize::try_from(n).ok()).filter(|n| *n > 0).ok_or_else(|| VbaError::new(9))?;
            coordinates.push((rest % len, len));
            rest /= len;
        }
        if rest != 0 {
            return Err(VbaError::new(9));
        }
        for (n, len) in coordinates {
            index = index.checked_mul(len).and_then(|i| i.checked_add(n)).ok_or_else(|| VbaError::new(7))?;
        }
        if index >= count {
            return Err(VbaError::new(9));
        }
        out.push(index);
    }
    Ok(out)
}
impl Array {
    pub fn is_byte_array(&self) -> bool {
        self.element.as_deref().is_some_and(|name| name.eq_ignore_ascii_case("Byte"))
    }

    fn byte_text(&self) -> R<String> {
        let mut bytes = Vec::with_capacity(self.data.len());
        let mut push = |v: &Value| match v {
            Value::Byte(n) => {
                bytes.push(*n);
                Ok(())
            }
            _ => Err(VbaError::new(13)),
        };
        if self.bounds.len() <= 1 {
            for v in &self.data {
                push(v)?;
            }
        } else {
            for i in storage_indices(&self.bounds, self.data.len())? {
                push(self.data.get(i).ok_or_else(|| VbaError::new(9))?)?;
            }
        }
        let units = bytes.as_chunks::<2>().0.iter().copied().map(u16::from_le_bytes);
        Ok(char::decode_utf16(units).map(|c| c.unwrap_or('?')).collect())
    }

    pub fn new(bounds: Vec<(i64, i64)>) -> R<Array> {
        let mut n: usize = 1;
        for (lo, hi) in &bounds {
            if hi < lo {
                if *hi == lo - 1 {
                    n = 0;
                    continue;
                }
                return Err(VbaError::new(9));
            }
            let len = usize::try_from(hi - lo + 1).map_err(|_| VbaError::new(7))?;
            n = n.checked_mul(len).ok_or(VbaError::new(7))?;
        }
        if n > MAX_ELEMENTS {
            return Err(VbaError::new(7));
        }
        Ok(Array { bounds, data: vec![Value::Empty; n], ..Array::default() })
    }

    pub fn index(&self, idx: &[i64]) -> R<usize> {
        if idx.len() != self.bounds.len() {
            return Err(VbaError::new(9));
        }
        let mut at: usize = 0;
        for (i, (lo, hi)) in idx.iter().zip(&self.bounds) {
            if i < lo || i > hi {
                return Err(VbaError::new(9));
            }
            let len = usize::try_from(hi - lo + 1).map_err(|_| VbaError::new(9))?;
            at = at * len + usize::try_from(i - lo).map_err(|_| VbaError::new(9))?;
        }
        Ok(at)
    }

    pub fn get(&self, idx: &[i64]) -> R<Value> {
        let i = self.index(idx)?;
        self.data.get(i).cloned().ok_or(VbaError::new(9))
    }

    pub fn set(&mut self, idx: &[i64], v: Value) -> R<()> {
        let i = self.index(idx)?;
        match self.data.get_mut(i) {
            Some(slot) => {
                *slot = v;
                Ok(())
            }
            None => Err(VbaError::new(9)),
        }
    }

    /// A 1-D array of `items`, from `lo`.
    pub fn from_vec(items: Vec<Value>, lo: i64) -> Array {
        let hi = lo + items.len() as i64 - 1;
        Array { bounds: vec![(lo, hi)], data: items, ..Array::default() }
    }
}

/// Identity is an arena key, not an Rc cycle; the interpreter owns instance storage.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClassRef {
    pub id: u64,
    pub name: Rc<str>,
    pub interface: Option<Rc<str>>,
}

/// A typed VBA value. Field slots remain addressable for ByRef; value assignment deep-copies them.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    pub name: Rc<str>,
    pub(super) module: usize,
    pub(super) fields: std::collections::HashMap<String, super::interp::Slot>,
}

/// An object reference.
#[derive(Clone, Debug, PartialEq)]
pub enum Obj {
    Ado(crate::ado::AdoRef),
    Com(crate::com::ComRef),
    Dictionary(Rc<RefCell<super::dictionary::Dictionary>>),
    Class(ClassRef),
    Form(crate::userforms::FormObject),
    /// Excel's objects (GridCraft).
    Xl(XlObj),
    /// PowerPoint's objects (DeckCraft).
    Pp(PpObj),
    /// Word's objects (WordCraft).
    Wd(WdObj),
    /// The `Err` object.
    Err,
    /// The `Debug` object.
    Debug,
    /// A `Collection`.
    Collection(CollectionItems),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Empty,
    Null,
    Bool(bool),
    Byte(u8),
    Int(i16),
    Long(i32),
    LongLong(i64),
    Decimal(super::decimal::Decimal),
    Single(f32),
    Double(f64),
    Currency(super::currency::Currency),
    Date(f64),
    Str(super::text::Text),
    Record(Rc<Record>),
    Array(Rc<RefCell<Array>>),
    Object(Obj),
    Nothing,
    /// A left-out optional argument.
    Missing,
    /// A Variant Error value, distinct from a raised runtime error.
    Error(u16),
}

impl Value {
    pub fn str(s: impl Into<Rc<str>>) -> Value {
        Value::Str(super::text::Text::unicode(s))
    }

    pub fn type_name(&self) -> &str {
        match self {
            Value::Empty => "Empty",
            Value::Null => "Null",
            Value::Error(_) => "Error",
            Value::Bool(_) => "Boolean",
            Value::Byte(_) => "Byte",
            Value::Int(_) => "Integer",
            Value::Long(_) => "Long",
            Value::LongLong(_) => "LongLong",
            Value::Decimal(_) => "Decimal",
            Value::Single(_) => "Single",
            Value::Double(_) => "Double",
            Value::Currency(_) => "Currency",
            Value::Date(_) => "Date",
            Value::Str(_) => "String",
            Value::Record(r) => &r.name,
            Value::Array(a) if a.borrow().is_byte_array() => "Byte()",
            Value::Array(a) if a.borrow().element.as_deref().is_some_and(|t| t.eq_ignore_ascii_case("String")) => "String()",
            Value::Array(_) => "Variant()",
            Value::Object(Obj::Class(x)) => &x.name,
            Value::Object(Obj::Ado(x)) => x.type_name(),
            Value::Object(Obj::Com(_)) => "IDispatch",
            Value::Object(Obj::Xl(x)) => x.type_name(),
            Value::Object(Obj::Pp(x)) => x.type_name(),
            Value::Object(Obj::Wd(x)) => x.type_name(),
            Value::Object(Obj::Form(x)) => {
                if x.control.is_some() {
                    "Control"
                } else {
                    "UserForm"
                }
            }
            Value::Object(Obj::Err) => "ErrObject",
            Value::Object(Obj::Debug) => "Debug",
            Value::Object(Obj::Collection(_)) => "Collection",
            Value::Object(Obj::Dictionary(_)) => "Dictionary",
            Value::Nothing => "Nothing",
            Value::Missing => "Error",
        }
    }

    pub fn is_numeric(&self) -> bool {
        matches!(
            self,
            Value::Byte(_)
                | Value::Int(_)
                | Value::Long(_)
                | Value::LongLong(_)
                | Value::Decimal(_)
                | Value::Single(_)
                | Value::Double(_)
                | Value::Currency(_)
                | Value::Date(_)
                | Value::Bool(_)
                | Value::Empty
        )
    }

    /// The number a value is, by let-coercion (strings that read as numbers too).
    pub fn to_f64(&self) -> R<f64> {
        match self {
            Value::Empty => Ok(0.0),
            Value::Bool(b) => Ok(if *b { -1.0 } else { 0.0 }),
            Value::Byte(i) => Ok(f64::from(*i)),
            Value::Int(i) => Ok(f64::from(*i)),
            Value::Long(i) => Ok(f64::from(*i)),
            Value::LongLong(i) => Ok(*i as f64),
            Value::Decimal(d) => super::decimal::as_f64(*d),
            Value::Currency(c) => Ok(c.as_f64()),
            Value::Single(n) => Ok(f64::from(super::single::finite(*n)?)),
            Value::Double(d) | Value::Date(d) => Ok(*d),
            Value::Str(s) => parse_number(s).ok_or(VbaError::new(13)),
            Value::Null => Err(VbaError::new(94)),
            _ => Err(VbaError::new(13)),
        }
    }

    /// Exact Currency conversion. Normalize localized text before parsing the exact coefficient.
    pub fn to_currency(&self) -> R<super::currency::Currency> {
        use super::currency::Currency;
        match self {
            Value::Currency(c) => Ok(*c),
            Value::Empty => Ok(Currency::default()),
            Value::Bool(b) => Ok(Currency::integer(if *b { -1 } else { 0 })),
            Value::Byte(i) => Ok(Currency::integer(i32::from(*i))),
            Value::Int(i) => Ok(Currency::integer(i32::from(*i))),
            Value::Long(i) => Ok(Currency::integer(*i)),
            Value::LongLong(i) => Currency::parse(&i.to_string()),
            Value::Decimal(d) => Currency::parse(&d.to_string()),
            Value::Single(n) => Currency::from_f64(f64::from(super::single::finite(*n)?)),
            Value::Double(n) | Value::Date(n) => Currency::from_f64(*n),
            Value::Str(s) => Currency::parse(&super::regional::normalize(s)?),
            Value::Null => Err(VbaError::new(94)),
            _ => Err(VbaError::new(13)),
        }
    }

    /// Exact decimal coercion; Decimal exists only as a Variant subtype.
    pub fn to_decimal(&self) -> R<super::decimal::Decimal> {
        use super::decimal::{Decimal, parse, parts};
        match self {
            Value::Decimal(d) => Ok(*d),
            Value::Empty => Ok(Decimal::ZERO),
            Value::Bool(b) => Ok(Decimal::from(if *b { -1 } else { 0 })),
            Value::Byte(n) => Ok(Decimal::from(*n)),
            Value::Int(n) => Ok(Decimal::from(*n)),
            Value::Long(n) => Ok(Decimal::from(*n)),
            Value::LongLong(n) => Ok(Decimal::from(*n)),
            Value::Currency(c) => parts(i128::from(c.units()), 4),
            Value::Single(n) => super::decimal::from_f64(f64::from(super::single::finite(*n)?)),
            Value::Double(n) | Value::Date(n) => super::decimal::from_f64(*n),
            Value::Str(s) => parse(&super::regional::normalize(s)?),
            Value::Null => Err(VbaError::new(94)),
            _ => Err(VbaError::new(13)),
        }
    }
    /// Single conversion rounds once; decimal and wide integer inputs stay exact until rounding.
    pub fn to_single(&self) -> R<f32> {
        use super::single::{finite, from_decimal, from_f64, parse};
        match self {
            Value::Single(n) => finite(*n),
            Value::Decimal(d) => from_decimal(*d),
            Value::Currency(c) => from_decimal(super::decimal::parts(i128::from(c.units()), 4)?),
            Value::LongLong(n) => Ok(*n as f32),
            Value::Long(n) => Ok(*n as f32),
            Value::Byte(n) => Ok(f32::from(*n)),
            Value::Int(n) => Ok(f32::from(*n)),
            Value::Bool(b) => Ok(if *b { -1.0 } else { 0.0 }),
            Value::Empty => Ok(0.0),
            Value::Double(n) | Value::Date(n) => from_f64(*n),
            Value::Str(s) => parse(&super::regional::normalize(s)?),
            Value::Null => Err(VbaError::new(94)),
            _ => Err(VbaError::new(13)),
        }
    }
    /// True signed 64-bit coercion. Coordinate/count APIs keep their Long bounds.
    pub fn to_wide(&self) -> R<i64> {
        super::decimal::integer(self.to_decimal()?, i64::MIN, i64::MAX)
    }

    /// Banker's rounding to a Long (`CLng`).
    pub fn to_i32(&self) -> R<i32> {
        if let Value::Currency(c) = self {
            return c.to_long();
        }
        if matches!(self, Value::LongLong(_) | Value::Decimal(_) | Value::Single(_)) {
            return super::decimal::integer(self.to_decimal()?, i64::from(i32::MIN), i64::from(i32::MAX))
                .and_then(|n| i32::try_from(n).map_err(|_| VbaError::new(6)));
        }
        let f = round_half_even(self.to_f64()?);
        if f < f64::from(i32::MIN) - 0.5 || f > f64::from(i32::MAX) + 0.5 || !f.is_finite() {
            return Err(VbaError::new(6));
        }
        Ok(f as i32)
    }

    pub fn to_i64(&self) -> R<i64> {
        Ok(i64::from(self.to_i32()?))
    }

    /// `CByte`: banker's rounding to 0..=255, overflow (6) outside.
    pub fn to_byte(&self) -> R<u8> {
        match self {
            Value::Byte(n) => return Ok(*n),
            // VarUI1FromBool keeps the low byte of True (-1): CByte(True) is 255.
            Value::Bool(b) => return Ok(if *b { 255 } else { 0 }),
            _ => {}
        }
        u8::try_from(self.to_i32()?).map_err(|_| VbaError::new(6))
    }

    pub fn to_i16(&self) -> R<i16> {
        if let Value::Currency(c) = self {
            return c.to_short();
        }
        if matches!(self, Value::Decimal(_) | Value::Single(_)) {
            return super::decimal::integer(self.to_decimal()?, i64::from(i16::MIN), i64::from(i16::MAX))
                .and_then(|n| i16::try_from(n).map_err(|_| VbaError::new(6)));
        }
        let v = self.to_i32()?;
        i16::try_from(v).map_err(|_| VbaError::new(6))
    }

    pub fn to_bool(&self) -> R<bool> {
        match self {
            Value::Bool(b) => Ok(*b),
            Value::Str(s) => match s.trim().to_ascii_lowercase().as_str() {
                "true" => Ok(true),
                "false" => Ok(false),
                _ => parse_number(s).map(|n| n != 0.0).ok_or(VbaError::new(13)),
            },
            other => Ok(other.to_f64()? != 0.0),
        }
    }

    /// The string a value is (`CStr`).
    pub fn to_str(&self) -> R<String> {
        Ok(match self {
            Value::Empty | Value::Missing => String::new(),
            Value::Bool(b) => if *b { "True" } else { "False" }.to_string(),
            Value::Byte(i) => i.to_string(),
            Value::Int(i) => i.to_string(),
            Value::Long(i) => i.to_string(),
            Value::LongLong(i) => i.to_string(),
            Value::Decimal(d) => d.normalize().to_string(),
            Value::Currency(c) => c.to_string(),
            Value::Single(n) => format_single(*n),
            Value::Double(d) => format_number(*d),
            Value::Date(_) => super::regional::format_date_general(self)?,
            Value::Str(s) => s.to_string(),
            Value::Array(a) if a.borrow().is_byte_array() => a.borrow().byte_text()?,
            Value::Null => return Err(VbaError::new(94)),
            _ => return Err(VbaError::new(13)),
        })
    }
}

/// Regional numeric coercion, preserving VBA hexadecimal syntax.
pub fn parse_number(s: &str) -> Option<f64> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    if let Some(h) = t.strip_prefix("&H").or_else(|| t.strip_prefix("&h")) {
        return i64::from_str_radix(h, 16).ok().map(|v| v as f64);
    }
    let t = super::regional::normalize(t).ok()?;
    t.parse::<f64>().ok().filter(|f| f.is_finite())
}

pub fn round_half_even(f: f64) -> f64 {
    let r = f.round();
    if (f - f.trunc()).abs() == 0.5 { 2.0 * (f / 2.0).round() } else { r }
}

/// A Double as VBA writes it: up to 15 significant digits, no trailing zeros, E notation for
/// large and small magnitudes.
pub fn format_number(d: f64) -> String {
    format_precision(d, 15)
}
pub fn format_single(n: f32) -> String {
    format_precision(f64::from(n), 7)
}
fn format_precision(d: f64, significant: usize) -> String {
    if d == 0.0 {
        return "0".into();
    }
    if !d.is_finite() {
        return if d.is_nan() {
            "NaN".into()
        } else if d > 0.0 {
            "Infinity".into()
        } else {
            "-Infinity".into()
        };
    }
    let precision = significant - 1;
    let e = format!("{d:.precision$e}");
    let (mantissa, exp) = e.split_once('e').unwrap_or((&e, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let negative = mantissa.starts_with('-');
    let digits: String = mantissa.chars().filter(|c| c.is_ascii_digit()).collect();
    let digits = digits.trim_end_matches('0');
    let digits = if digits.is_empty() { "0" } else { digits };
    let sign = if negative { "-" } else { "" };
    if !(-5..significant as i32).contains(&exp) {
        let (first, rest) = digits.split_at(1.min(digits.len()));
        let frac = if rest.is_empty() { String::new() } else { format!(".{rest}") };
        let es = if exp < 0 { "-" } else { "+" };
        return format!("{sign}{first}{frac}E{es}{:02}", exp.abs());
    }
    let n = digits.len() as i32;
    let s = if exp >= 0 {
        if n <= exp + 1 {
            format!("{digits}{}", "0".repeat((exp + 1 - n) as usize))
        } else {
            let (int, frac) = digits.split_at((exp + 1) as usize);
            format!("{int}.{frac}")
        }
    } else {
        format!("0.{}{digits}", "0".repeat((-exp - 1) as usize))
    };
    format!("{sign}{s}")
}

/// The narrowest numeric value for an integer result: Integer, Long, else Double.
pub fn int_value(v: f64) -> Value {
    if v.fract() == 0.0 && v >= f64::from(i16::MIN) && v <= f64::from(i16::MAX) {
        Value::Int(v as i16)
    } else if v.fract() == 0.0 && v >= f64::from(i32::MIN) && v <= f64::from(i32::MAX) {
        Value::Long(v as i32)
    } else {
        Value::Double(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_print_like_vba() {
        assert_eq!(format_number(0.1 + 0.2), "0.3");
        assert_eq!(format_number(1.0 / 3.0), "0.333333333333333");
        assert_eq!(format_number(1234.5), "1234.5");
        assert_eq!(format_number(-2.0), "-2");
        assert_eq!(format_number(1e15), "1E+15");
        assert_eq!(format_number(1.5e-7), "1.5E-07");
        assert_eq!(format_number(0.00012), "0.00012");
        assert_eq!(round_half_even(2.5), 2.0);
        assert_eq!(round_half_even(3.5), 4.0);
        assert_eq!(round_half_even(-2.5), -2.0);
        assert_eq!(Value::str("2.5").to_i32().unwrap(), 2);
        assert_eq!(Value::Double(40000.0).to_i16().unwrap_err().number, 6);
        assert_eq!(Value::str("abc").to_f64().unwrap_err().number, 13);
        assert_eq!(Value::Bool(true).to_str().unwrap(), "True");
    }

    #[test]
    fn arrays_check_their_bounds() {
        let mut a = Array::new(vec![(1, 3), (0, 1)]).unwrap();
        a.set(&[3, 1], Value::Int(7)).unwrap();
        assert_eq!(a.get(&[3, 1]).unwrap(), Value::Int(7));
        assert_eq!(a.get(&[4, 0]).unwrap_err().number, 9);
        assert_eq!(a.get(&[1]).unwrap_err().number, 9);
        assert!(Array::new(vec![(0, 1_000_000), (0, 1_000_000)]).is_err());
        assert_eq!(Array::new(vec![(0, -1)]).unwrap().data.len(), 0);
    }
}
