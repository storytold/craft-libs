//! AutoFilter criteria: the AutoFilter record ([MS-XLS] 2.4.6) and its two DOPER structures (2.5.19).

use crate::Error;
use crate::formula::cell_error;
use crate::model::{FilterColumn, FilterCondition, FilterCriteria, FilterValue, Operator, Value};
use crate::records::Cursor;

/// A DOPER's type byte.
const VT_RK: u8 = 2;
const VT_NUMBER: u8 = 4;
const VT_STRING: u8 = 6;
const VT_BOOL_ERROR: u8 = 8;
const VT_BLANKS: u8 = 0x0C;
const VT_NON_BLANKS: u8 = 0x0E;

/// The comparison a DOPER's sign byte names.
fn operator(sign: u8) -> Option<Operator> {
    Some(match sign {
        1 => Operator::Less,
        2 => Operator::Equal,
        3 => Operator::LessOrEqual,
        4 => Operator::Greater,
        5 => Operator::NotEqual,
        6 => Operator::GreaterOrEqual,
        _ => return None,
    })
}

/// One DOPER: the comparison and the operand. A string operand's text follows the two DOPERs, so
/// it is read here from the record's tail. `None` for an unused or unknown DOPER.
fn condition(d: &[u8; 10], c: &mut Cursor<'_, '_>) -> Result<Option<FilterCondition>, Error> {
    let value = match d[0] {
        VT_RK => match crate::read::rk(u32::from_le_bytes([d[2], d[3], d[4], d[5]])) {
            Value::Number(n) => FilterValue::Number(n),
            _ => return Ok(None),
        },
        VT_NUMBER => FilterValue::Number(f64::from_le_bytes([d[2], d[3], d[4], d[5], d[6], d[7], d[8], d[9]])),
        VT_STRING => {
            let cch = usize::from(d[6]);
            // An empty string has no characters, and no flag byte before them.
            FilterValue::Text(if cch == 0 {
                String::new()
            } else {
                let high = c.u8()? & 1 != 0;
                c.chars(cch, high)?
            })
        }
        VT_BOOL_ERROR if d[3] != 0 => FilterValue::Error(cell_error(d[2])),
        VT_BOOL_ERROR => FilterValue::Bool(d[2] != 0),
        VT_BLANKS => return Ok(Some(FilterCondition { op: Operator::Equal, value: FilterValue::Blanks })),
        VT_NON_BLANKS => return Ok(Some(FilterCondition { op: Operator::NotEqual, value: FilterValue::NonBlanks })),
        _ => return Ok(None),
    };
    Ok(operator(d[1]).map(|op| FilterCondition { op, value }))
}

/// An AutoFilter record: the column (an offset into the filter's range), the flags, two DOPERs and the text of string operands.
pub(crate) fn column(c: &mut Cursor<'_, '_>) -> Result<Option<FilterColumn>, Error> {
    let column = c.u16()?;
    let flags = c.u16()?;
    let mut d = [[0u8; 10]; 2];
    for byte in d.iter_mut().flatten() {
        *byte = c.u8()?;
    }
    let criteria = if flags & 0x0010 != 0 {
        // fTop10: the first condition is not used; fTop, fPercent, then the count in the high nine bits.
        FilterCriteria::Top10 { top: flags & 0x0020 != 0, percent: flags & 0x0040 != 0, count: flags >> 7 }
    } else {
        let first = condition(&d[0], c)?;
        let second = condition(&d[1], c)?;
        // A second comparison that is present but unreadable leaves the column unfiltered, as an unreadable first one does.
        if d[1][0] != 0 && second.is_none() {
            return Ok(None);
        }
        let Some(first) = first else { return Ok(None) };
        FilterCriteria::Compare { first, second, or: flags & 0x0001 != 0 }
    };
    Ok(Some(FilterColumn { column, criteria }))
}
