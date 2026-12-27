//! Excel's object model for macros (`Application`, `Workbook`, `Worksheets`, `Worksheet`,
//! `Range`, `Font`, `Interior`), over the host's `host/sync`: each object is a path from the
//! workbook, as the Office add-ins' bridge reads them (see GridCraft's `office.sync`).
//!
//! Reads are cached by cell until a write could change them (writes don't change other plain
//! values, only formulas), and the first read of a sheet loads its used range in one request.
//! Writes are queued and sent together before the next read, at most 500 at a time, and when the
//! macro ends.

use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use serde_json::{Value as Json, json};

use crate::host::{Host, HostError};
use crate::vba::value::{Array, R, Value, VbaError};

mod books;
mod borders;
pub mod charts;
pub mod shapes;
use shapes::ShapeRef;
mod calculation;
#[cfg(test)]
mod calculation_tests;
mod collections;
pub mod conditional_formats;
mod documents;
pub mod features;
use conditional_formats::ConditionRef;
mod multi;
#[cfg(test)]
mod objects_tests;
mod operations;
pub mod pivots;
#[cfg(test)]
mod reliability_v60_tests;
use features::Feature;
mod printing;
mod range_format;
pub mod tables;
use charts::ChartRef;
use pivots::{PivotCacheRef, PivotKindRef, PivotRef};
use tables::{TableKind, TableRef};
#[cfg(test)]
mod range_format_tests;

pub const MAX_ROWS: u32 = 1_048_576;
pub const MAX_COLS: u32 = 16_384;
/// Most cells one value read or write may cover.
const MAX_CELLS: u64 = 1_000_000;
const MAX_PENDING: usize = 500;

/// A rectangle of cells on a sheet (0-based, inclusive). `sheet` is the [`Excel::sheets`] id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct XlRange {
    pub sheet: usize,
    pub r1: u32,
    pub c1: u32,
    pub r2: u32,
    pub c2: u32,
}

impl XlRange {
    pub fn rows(&self) -> u32 {
        self.r2 - self.r1 + 1
    }
    pub fn cols(&self) -> u32 {
        self.c2 - self.c1 + 1
    }
    pub fn count(&self) -> u64 {
        u64::from(self.rows()) * u64::from(self.cols())
    }
    fn a1(&self) -> String {
        if self.r1 == self.r2 && self.c1 == self.c2 {
            cell_a1(self.r1, self.c1)
        } else {
            format!("{}:{}", cell_a1(self.r1, self.c1), cell_a1(self.r2, self.c2))
        }
    }
    /// `$A$1` or `$A$1:$B$2`, as `Address` writes it.
    #[cfg(test)]
    fn absolute(&self) -> String {
        let one = |r: u32, c: u32| format!("${}${}", col_name(c), r + 1);
        if self.r1 == self.r2 && self.c1 == self.c2 { one(self.r1, self.c1) } else { format!("{}:{}", one(self.r1, self.c1), one(self.r2, self.c2)) }
    }
    fn cell(&self, r: u32, c: u32) -> XlRange {
        XlRange { sheet: self.sheet, r1: r, c1: c, r2: r, c2: c }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum XlObj {
    Application,
    Workbook,
    Workbooks,
    InWorkbook(u64, Rc<XlObj>),
    Worksheets,
    Worksheet(usize),
    PageSetup(usize),
    Range(XlRange),
    MultiRange(Rc<Vec<XlRange>>),
    Areas(Rc<Vec<XlRange>>),
    Borders(XlRange, Option<u8>),
    Font(XlRange),
    Interior(XlRange),
    Rows(XlRange),
    Columns(XlRange),
    WorksheetFunction,
    ListObjects(usize),
    Table(TableRef),
    Shapes(usize),
    Shape(ShapeRef),
    ChartObjects(usize),
    Chart(ChartRef),
    Feature(XlRange, Feature),
    FormatCondition(ConditionRef),
    PivotCaches,
    PivotCache(PivotCacheRef),
    PivotTables(usize),
    Pivot(PivotRef),
    Names(Option<usize>),
    DefinedName {
        sheet: Option<usize>,
        name: Rc<str>,
    },
    AutoFilter(usize),
    Filters(usize),
    Filter(usize, u32),
    MultiFont(Rc<Vec<XlRange>>),
    MultiInterior(Rc<Vec<XlRange>>),
    /// The ribbon button a macro was called from (`Sub Go(control As IRibbonControl)`).
    RibbonControl {
        id: Rc<str>,
        tag: Rc<str>,
    },
}

impl XlObj {
    pub fn type_name(&self) -> &'static str {
        match self {
            XlObj::Application => "Application",
            XlObj::Workbook => "Workbook",
            XlObj::Workbooks => "Workbooks",
            XlObj::InWorkbook(_, o) => o.type_name(),
            XlObj::Worksheets => "Sheets",
            XlObj::Worksheet(_) => "Worksheet",
            XlObj::PageSetup(_) => "PageSetup",
            XlObj::Range(_) | XlObj::MultiRange(_) | XlObj::Rows(_) | XlObj::Columns(_) => "Range",
            XlObj::Areas(_) => "Areas",
            XlObj::Borders(_, None) => "Borders",
            XlObj::Borders(_, Some(_)) => "Border",
            XlObj::Font(_) => "Font",
            XlObj::Interior(_) => "Interior",
            XlObj::WorksheetFunction => "WorksheetFunction",
            XlObj::ListObjects(_) => "ListObjects",
            XlObj::Table(t) => t.type_name(),
            XlObj::Shapes(_) => "Shapes",
            XlObj::Shape(c) => c.part.name(),
            XlObj::ChartObjects(_) => "ChartObjects",
            XlObj::Chart(c) => c.kind.type_name(),
            XlObj::Feature(_, kind) => kind.name(),
            XlObj::FormatCondition(c) => c.part.name(),
            XlObj::PivotCaches => "PivotCaches",
            XlObj::PivotCache(_) => "PivotCache",
            XlObj::PivotTables(_) => "PivotTables",
            XlObj::Pivot(p) => p.kind.type_name(),
            XlObj::Names(_) => "Names",
            XlObj::DefinedName { .. } => "Name",
            XlObj::AutoFilter(_) => "AutoFilter",
            XlObj::Filters(_) => "Filters",
            XlObj::Filter(..) => "Filter",
            XlObj::MultiFont(_) => "Font",
            XlObj::MultiInterior(_) => "Interior",
            XlObj::RibbonControl { .. } => "IRibbonControl",
        }
    }
}

pub fn col_name(c: u32) -> String {
    let mut n = c + 1;
    let mut s = Vec::new();
    while n > 0 {
        let r = (n - 1) % 26;
        s.push(b'A' + r as u8);
        n = (n - 1) / 26;
    }
    s.reverse();
    String::from_utf8(s).unwrap_or_default()
}

fn cell_a1(r: u32, c: u32) -> String {
    format!("{}{}", col_name(c), r + 1)
}

/// `B2`, `$B$2` → (row, col).
fn parse_cell(s: &str) -> Option<(u32, u32)> {
    let s = s.replace('$', "");
    let letters: String = s.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    let digits = s.get(letters.len()..)?;
    if letters.is_empty() || digits.is_empty() || letters.len() > 3 {
        return None;
    }
    let col = letters.to_ascii_uppercase().bytes().fold(0u32, |a, b| a * 26 + u32::from(b - b'A' + 1)) - 1;
    let row: u32 = digits.parse().ok()?;
    ((1..=MAX_ROWS).contains(&row) && col < MAX_COLS).then(|| (row - 1, col))
}

/// `A1`, `A1:B2`, `A:C`, `2:5` (no sheet) → the rectangle.
pub fn parse_a1(s: &str) -> Option<(u32, u32, u32, u32)> {
    let s = s.trim();
    let (a, b) = s.split_once(':').unwrap_or((s, s));
    if let (Some((r1, c1)), Some((r2, c2))) = (parse_cell(a), parse_cell(b)) {
        return Some((r1.min(r2), c1.min(c2), r1.max(r2), c1.max(c2)));
    }
    // Whole columns or rows.
    let col = |t: &str| -> Option<u32> {
        let t = t.replace('$', "");
        (!t.is_empty() && t.len() <= 3 && t.chars().all(|c| c.is_ascii_alphabetic()))
            .then(|| t.to_ascii_uppercase().bytes().fold(0u32, |a, b| a * 26 + u32::from(b - b'A' + 1)) - 1)
    };
    let row = |t: &str| -> Option<u32> { t.replace('$', "").parse::<u32>().ok().filter(|r| *r >= 1 && *r <= MAX_ROWS).map(|r| r - 1) };
    if let (Some(c1), Some(c2)) = (col(a), col(b)) {
        return Some((0, c1.min(c2), MAX_ROWS - 1, c1.max(c2)));
    }
    if let (Some(r1), Some(r2)) = (row(a), row(b)) {
        return Some((r1.min(r2), 0, r1.max(r2), MAX_COLS - 1));
    }
    None
}

/// `Sheet1!A1:B2`, `'My Sheet'!A1` → (sheet, rectangle).
fn parse_address(s: &str) -> Option<(String, (u32, u32, u32, u32))> {
    let (sheet, a1) = s.rsplit_once('!')?;
    let sheet = sheet.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')).map(|x| x.replace("''", "'")).unwrap_or_else(|| sheet.to_string());
    Some((sheet, parse_a1(a1)?))
}

/// `#RRGGBB` → VBA's colour number (`R + G*256 + B*65536`).
pub(crate) fn color_from_hex(h: &str) -> Option<i32> {
    let h = h.strip_prefix('#')?;
    let v = u32::from_str_radix(h, 16).ok()?;
    let (r, g, b) = ((v >> 16) & 0xFF, (v >> 8) & 0xFF, v & 0xFF);
    i32::try_from(r | (g << 8) | (b << 16)).ok()
}

pub(crate) fn color_to_hex(n: i32) -> String {
    let n = n.max(0) as u32;
    format!("#{:02X}{:02X}{:02X}", n & 0xFF, (n >> 8) & 0xFF, (n >> 16) & 0xFF)
}

const CELL_ERRORS: &[(u16, &str)] = &[
    (2000, "#NULL!"),
    (2007, "#DIV/0!"),
    (2015, "#VALUE!"),
    (2023, "#REF!"),
    (2029, "#NAME?"),
    (2036, "#NUM!"),
    (2042, "#N/A"),
    (2043, "#GETTING_DATA"),
    (2045, "#SPILL!"),
];

/// A cell's value in the bridge's JSON.
pub fn to_value(j: &Json) -> Value {
    match j {
        Json::Null => Value::Empty,
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n) => Value::Double(n.as_f64().unwrap_or(0.0)),
        Json::String(s) => Value::str(s.as_str()),
        Json::Object(o) if o.contains_key("error") => {
            let text = o.get("error").and_then(Json::as_str).unwrap_or("#VALUE!");
            CELL_ERRORS.iter().find(|(_, name)| name.eq_ignore_ascii_case(text)).map(|(code, _)| Value::Error(*code)).unwrap_or_else(|| Value::str(text))
        }
        other => Value::str(other.to_string()),
    }
}

pub fn to_json(v: &Value) -> R<Json> {
    Ok(match v {
        Value::Empty | Value::Missing | Value::Null => Json::Null,
        Value::Error(code) => {
            let text = CELL_ERRORS
                .iter()
                .find(|(n, _)| n == code)
                .map(|(_, text)| *text)
                .ok_or_else(|| VbaError::with(1004, "This Error code has no supported Excel cell representation"))?;
            json!({"error":text})
        }
        Value::Bool(b) => json!(b),
        Value::Byte(i) => json!(i),
        Value::Int(i) => json!(i),
        Value::Long(i) => json!(i),
        Value::Single(_) | Value::LongLong(_) | Value::Decimal(_) => json!(v.to_f64()?),
        // Workbook numeric cells are binary64. Use CStr for lossless wide/decimal text.
        Value::Currency(c) => json!(c.as_f64()),
        Value::Double(d) | Value::Date(d) => {
            if d.is_finite() {
                json!(d)
            } else {
                return Err(VbaError::new(6));
            }
        }
        Value::Str(s) => json!(s.as_ref()),
        _ => return Err(VbaError::new(13)),
    })
}

pub(crate) fn host_error(e: HostError) -> VbaError {
    let code = e.data.get("code").and_then(Json::as_str).unwrap_or("");
    let number = match code {
        "ItemNotFound" => 9,
        "NotImplemented" => 438,
        _ => 1004,
    };
    VbaError::with(number, e.message)
}

#[derive(Clone, Copy, Debug)]
struct Cached {
    formula: bool,
}

/// The macro's view of the workbook.
#[derive(Default)]
pub struct Excel {
    pub(crate) owner_uid: Option<u64>,
    pub(crate) bound: bool,
    pub(crate) books: HashMap<u64, Excel>,
    pub(crate) relocations: std::collections::BTreeMap<(u64, usize), (u64, usize)>,
    pub events_disabled: bool,
    pub track_events: bool,
    pub events: VecDeque<Json>,
    pub(crate) form_pending: bool,
    /// Sheets the macro has seen, by id (a renamed sheet keeps its id).
    pub sheets: Vec<String>,
    pub(crate) find_state: Json,
    pending: Vec<Json>,
    cache: HashMap<(usize, u32, u32), (Json, Cached)>,
    /// Sheets whose used range was loaded (cells outside it are empty), until something is written.
    used: HashMap<usize, Option<(u32, u32, u32, u32)>>,
    /// Requests sent (for tests and tuning).
    pub requests: usize,
    /// Something was written: reads no longer load whole used ranges.
    wrote: bool,
    /// The active sheet, until something may change it.
    active: Option<usize>,
}

type Args<'a> = &'a [Value];

impl Excel {
    pub fn sheet_id(&mut self, name: &str) -> usize {
        match self.sheets.iter().position(|n| n.eq_ignore_ascii_case(name)) {
            Some(i) => i,
            None => {
                self.sheets.push(name.to_string());
                self.sheets.len() - 1
            }
        }
    }

    fn sheet_path(&self, id: usize) -> Json {
        let name = self.sheets.get(id).cloned().unwrap_or_default();
        json!([{"p": "workbook"}, {"p": "worksheets"}, {"m": "getItem", "a": [name]}])
    }

    fn range_path(&self, r: &XlRange) -> Json {
        let mut p = self.sheet_path(r.sheet);
        if let Some(a) = p.as_array_mut() {
            a.push(json!({"m": "getRange", "a": [r.a1()]}));
        }
        p
    }

    fn sub_path(&self, r: &XlRange, steps: &[&str]) -> Json {
        let mut p = self.range_path(r);
        if let Some(a) = p.as_array_mut() {
            for s in steps {
                a.push(json!({"p": s}));
            }
        }
        p
    }

    /// Sends the queued writes and `actions`; the results of `actions`.
    fn sync(&mut self, host: &mut dyn Host, actions: Vec<Json>) -> R<Vec<Json>> {
        let queued = self.pending.len();
        let mut all = std::mem::take(&mut self.pending);
        all.extend(actions);
        if all.is_empty() && !self.form_pending {
            return Ok(Vec::new());
        }
        self.form_pending = false;
        self.requests += 1;
        let out = host.call("host/sync", json!({"actions": all})).map_err(host_error)?;
        if let Some(enabled) = out.get("eventsEnabled").and_then(Json::as_bool) {
            self.events_disabled = !enabled;
        }
        if self.track_events
            && !self.events_disabled
            && let Some(events) = out.get("events").and_then(Json::as_array)
        {
            if self.events.len().saturating_add(events.len()) > 1024 {
                return Err(VbaError::with(7, "Too many pending document events"));
            }
            self.events.extend(events.iter().cloned());
        }
        let results = out.get("results").and_then(Json::as_array).cloned().unwrap_or_default();
        Ok(results.into_iter().skip(queued).collect())
    }

    /// Sends the queued writes (the macro ended, or something outside the cache is next).
    pub fn flush(&mut self, host: &mut dyn Host) -> R<()> {
        if !self.pending.is_empty() || self.form_pending {
            self.sync(host, Vec::new())?;
        }
        Ok(())
    }

    /// A form can write a ControlSource cell outside the queued Excel actions.
    pub(crate) fn after_form(&mut self) {
        self.cache.clear();
        self.used.clear();
        self.wrote = true;
        self.form_pending = true;
    }

    fn write(&mut self, host: &mut dyn Host, action: Json) -> R<()> {
        self.pending.push(action);
        self.wrote = true;
        // Formula cells may change with any write; the used range may grow.
        self.cache.retain(|_, (_, c)| !c.formula);
        self.used.clear();
        if self.pending.len() >= MAX_PENDING {
            self.flush(host)?;
        }
        Ok(())
    }

    fn load(&mut self, host: &mut dyn Host, path: Json, props: &[&str]) -> R<Json> {
        let mut r = self.sync(host, vec![json!({"op": "load", "path": path, "props": props})])?;
        Ok(r.pop().unwrap_or(Json::Null))
    }

    fn call_host(&mut self, host: &mut dyn Host, path: Json, method: &str, args: Vec<Json>) -> R<Json> {
        let mut r = self.sync(host, vec![json!({"op": "call", "path": path, "method": method, "args": args})])?;
        Ok(r.pop().unwrap_or(Json::Null))
    }

    /// Something changed the sheets (added, deleted, renamed, activated): nothing cached holds.
    fn forget(&mut self) {
        self.cache.clear();
        self.used.clear();
        self.active = None;
    }

    fn cache_rows(&mut self, sheet: usize, r1: u32, c1: u32, values: &Json, formulas: &Json) {
        for (i, row) in values.as_array().into_iter().flatten().enumerate() {
            for (j, v) in row.as_array().into_iter().flatten().enumerate() {
                let f = formulas.get(i).and_then(|r| r.get(j)).and_then(Json::as_str).is_some_and(|s| s.starts_with('='));
                self.cache.insert((sheet, r1 + i as u32, c1 + j as u32), (v.clone(), Cached { formula: f }));
            }
        }
    }

    fn cached(&self, sheet: usize, r: u32, c: u32) -> Option<Json> {
        if let Some((v, _)) = self.cache.get(&(sheet, r, c)) {
            return Some(v.clone());
        }
        match self.used.get(&sheet) {
            Some(Some((r1, c1, r2, c2))) if r < *r1 || r > *r2 || c < *c1 || c > *c2 => Some(Json::Null),
            Some(None) => Some(Json::Null),
            _ => None,
        }
    }

    /// Loads a sheet's used range into the cache (one request for a macro's reads).
    fn ensure_used(&mut self, host: &mut dyn Host, sheet: usize) -> R<Option<(u32, u32, u32, u32)>> {
        if let Some(u) = self.used.get(&sheet) {
            return Ok(*u);
        }
        let mut path = self.sheet_path(sheet);
        if let Some(a) = path.as_array_mut() {
            a.push(json!({"m": "getUsedRange"}));
        }
        let out = self.load(host, path, &["address", "values", "formulas"])?;
        let rect = out.get("address").and_then(Json::as_str).and_then(parse_address).map(|(_, r)| r);
        let values = out.get("values").cloned().unwrap_or(Json::Null);
        let empty = values.as_array().is_none_or(|rows| rows.iter().all(|r| r.as_array().is_none_or(|c| c.iter().all(Json::is_null))));
        let used = if empty { None } else { rect };
        if let Some((r1, c1, _, _)) = used {
            let formulas = out.get("formulas").cloned().unwrap_or(Json::Null);
            self.cache_rows(sheet, r1, c1, &values, &formulas);
        }
        self.used.insert(sheet, used);
        Ok(used)
    }

    fn values(&mut self, host: &mut dyn Host, r: &XlRange) -> R<Vec<Vec<Json>>> {
        if r.count() > MAX_CELLS {
            return Err(VbaError::with(7, "Out of memory (more than a million cells)"));
        }
        let grid = |me: &Excel| -> Option<Vec<Vec<Json>>> {
            (r.r1..=r.r2).map(|row| (r.c1..=r.c2).map(|c| me.cached(r.sheet, row, c)).collect::<Option<Vec<_>>>()).collect()
        };
        if let Some(g) = grid(self) {
            return Ok(g);
        }
        // A sheet's first read loads its used range; it's small enough and saves a request per cell.
        if !self.wrote && !self.used.contains_key(&r.sheet) {
            self.ensure_used(host, r.sheet)?;
            if let Some(g) = grid(self) {
                return Ok(g);
            }
        }
        let out = self.load(host, self.range_path(r), &["values", "formulas"])?;
        let values = out.get("values").cloned().unwrap_or(Json::Null);
        let formulas = out.get("formulas").cloned().unwrap_or(Json::Null);
        self.cache_rows(r.sheet, r.r1, r.c1, &values, &formulas);
        Ok(values.as_array().cloned().unwrap_or_default().into_iter().map(|row| row.as_array().cloned().unwrap_or_default()).collect())
    }

    /// Rows of `prop` (`text`, `formulas`, `numberFormat`) for a range.
    fn rows_of(&mut self, host: &mut dyn Host, r: &XlRange, prop: &str) -> R<Vec<Vec<Json>>> {
        if r.count() > MAX_CELLS {
            return Err(VbaError::with(7, "Out of memory (more than a million cells)"));
        }
        let out = self.load(host, self.range_path(r), &[prop])?;
        Ok(out.get(prop).and_then(Json::as_array).cloned().unwrap_or_default().into_iter().map(|row| row.as_array().cloned().unwrap_or_default()).collect())
    }

    /// One value for one cell, a 1-based 2-D array for several.
    fn grid_value(rows: Vec<Vec<Json>>, f: impl Fn(&Json) -> Value) -> R<Value> {
        let h = rows.len();
        let w = rows.first().map(Vec::len).unwrap_or(0);
        if h == 1 && w == 1 {
            return Ok(rows.first().and_then(|r| r.first()).map(&f).unwrap_or(Value::Empty));
        }
        let mut a = Array::new(vec![(1, h as i64), (1, w as i64)])?;
        for (i, row) in rows.iter().enumerate() {
            for (j, v) in row.iter().enumerate() {
                a.set(&[i as i64 + 1, j as i64 + 1], f(v))?;
            }
        }
        Ok(Value::Array(std::rc::Rc::new(std::cell::RefCell::new(a))))
    }

    /// The same value for every cell, else Null (Excel's `NumberFormat`, `Text` on several cells).
    fn uniform(rows: Vec<Vec<Json>>, f: impl Fn(&Json) -> Value) -> Value {
        let mut it = rows.iter().flatten();
        let Some(first) = it.next() else { return Value::Null };
        if it.all(|v| v == first) { f(first) } else { Value::Null }
    }

    /// `value` as rows the size of `r` (Excel fills cells beyond a smaller array with #N/A).
    fn rows_for(r: &XlRange, value: &Value) -> R<Json> {
        match value {
            Value::Array(a) => {
                let a = a.borrow();
                let get = |i: u32, j: u32| -> R<Json> {
                    let v = match a.bounds.as_slice() {
                        [(lo, hi)] => {
                            // A 1-D array fills a row, and repeats down the rows.
                            let k = lo + i64::from(j);
                            if k <= *hi { a.get(&[k])? } else { Value::str("#N/A") }
                        }
                        [(lo1, hi1), (lo2, hi2)] => {
                            let (x, y) = (lo1 + i64::from(i), lo2 + i64::from(j));
                            if x <= *hi1 && y <= *hi2 { a.get(&[x, y])? } else { Value::str("#N/A") }
                        }
                        _ => return Err(VbaError::new(13)),
                    };
                    to_json(&v)
                };
                let mut rows = Vec::new();
                for i in 0..r.rows() {
                    let mut row = Vec::new();
                    for j in 0..r.cols() {
                        row.push(get(i, j)?);
                    }
                    rows.push(Json::Array(row));
                }
                Ok(Json::Array(rows))
            }
            other => to_json(other),
        }
    }

    fn set_values(&mut self, host: &mut dyn Host, r: &XlRange, prop: &str, value: &Value) -> R<()> {
        if r.count() > MAX_CELLS {
            return Err(VbaError::with(7, "Out of memory (more than a million cells)"));
        }
        let rows = Excel::rows_for(r, value)?;
        let action = json!({"op": "set", "path": self.range_path(r), "prop": prop, "value": rows});
        self.write(host, action)?;
        // What was written is known, unless it's text the app may read as a number or a formula.
        for row in r.r1..=r.r2 {
            for c in r.c1..=r.c2 {
                let v = match &rows {
                    Json::Array(rs) => rs.get((row - r.r1) as usize).and_then(|x| x.get((c - r.c1) as usize)).cloned().unwrap_or(Json::Null),
                    v => v.clone(),
                };
                if prop == "values" && !v.is_string() {
                    self.cache.insert((r.sheet, row, c), (v, Cached { formula: false }));
                } else {
                    self.cache.remove(&(r.sheet, row, c));
                }
            }
        }
        Ok(())
    }

    /// The range an object stands for (a cell's or a sheet's).
    fn range_of(&self, o: &XlObj) -> Option<XlRange> {
        match o {
            XlObj::Range(r) | XlObj::Rows(r) | XlObj::Columns(r) => Some(*r),
            _ => None,
        }
    }

    fn active_sheet(&mut self, host: &mut dyn Host) -> R<usize> {
        if let Some(a) = self.active {
            return Ok(a);
        }
        let out = self.load(host, json!([{"p": "workbook"}, {"p": "worksheets"}, {"m": "getActiveWorksheet"}]), &["name"])?;
        let name = out.get("name").and_then(Json::as_str).ok_or(VbaError::new(91))?.to_string();
        let id = self.sheet_id(&name);
        self.active = Some(id);
        Ok(id)
    }

    fn range_at(&mut self, host: &mut dyn Host, path: Json) -> R<XlRange> {
        let out = self.load(host, path, &["address"])?;
        let (sheet, (r1, c1, r2, c2)) = out.get("address").and_then(Json::as_str).and_then(parse_address).ok_or(VbaError::new(1004))?;
        Ok(XlRange { sheet: self.sheet_id(&sheet), r1, c1, r2, c2 })
    }

    fn sheet_names(&mut self, host: &mut dyn Host) -> R<Vec<String>> {
        let out = self.load(host, json!([{"p": "workbook"}, {"p": "worksheets"}]), &["items"])?;
        Ok(out.get("items").and_then(Json::as_array).into_iter().flatten().filter_map(|i| i.get("name").and_then(Json::as_str)).map(str::to_string).collect())
    }

    /// `Range("A1")`, `Range("A1", "B2")`, `Range(Cells(1, 1), Cells(2, 2))` on `sheet`.
    fn range_arg(&mut self, host: &mut dyn Host, sheet: usize, args: Args) -> R<XlRange> {
        let one = |me: &mut Excel, v: &Value| -> R<XlRange> {
            match v {
                Value::Object(crate::vba::value::Obj::Xl(o)) => me.range_of(o).ok_or(VbaError::new(13)),
                v => {
                    let s = v.to_str()?;
                    if let Some((name, (r1, c1, r2, c2))) = parse_address(&s) {
                        return Ok(XlRange { sheet: me.sheet_id(&name), r1, c1, r2, c2 });
                    }
                    let (r1, c1, r2, c2) = parse_a1(&s).ok_or_else(|| VbaError::with(1004, format!("Method 'Range' of object '_Global' failed (`{s}`)")))?;
                    Ok(XlRange { sheet, r1, c1, r2, c2 })
                }
            }
        };
        let _ = host;
        match args {
            [a] => one(self, a),
            [a, b] => {
                let (x, y) = (one(self, a)?, one(self, b)?);
                if x.sheet != y.sheet {
                    return Err(VbaError::new(1004));
                }
                Ok(XlRange { sheet: x.sheet, r1: x.r1.min(y.r1), c1: x.c1.min(y.c1), r2: x.r2.max(y.r2), c2: x.c2.max(y.c2) })
            }
            _ => Err(VbaError::new(450)),
        }
    }

    /// `Cells(r, c)` relative to `base` (1-based); `Cells` alone is all of it.
    fn cells(base: XlRange, args: Args) -> R<XlObj> {
        match args {
            [] => Ok(XlObj::Range(base)),
            [i] => {
                // Cells(n): the nth cell, row by row.
                let n = i.to_i64()?;
                if n < 1 {
                    return Err(VbaError::new(1004));
                }
                let w = i64::from(base.cols());
                let (r, c) = ((n - 1) / w, (n - 1) % w);
                Excel::offset(base.cell(base.r1, base.c1), r, c).map(XlObj::Range)
            }
            [r, c] => {
                let col = match c {
                    Value::Str(s) => i64::from(parse_a1(&format!("{s}1")).map(|x| x.1).ok_or(VbaError::new(13))?) + 1,
                    v => v.to_i64()?,
                };
                Excel::offset(base.cell(base.r1, base.c1), r.to_i64()? - 1, col - 1).map(XlObj::Range)
            }
            _ => Err(VbaError::new(450)),
        }
    }

    fn offset(r: XlRange, dr: i64, dc: i64) -> R<XlRange> {
        let shift = |v: u32, d: i64, max: u32| -> R<u32> {
            let n = i64::from(v) + d;
            if n < 0 || n >= i64::from(max) { Err(VbaError::new(1004)) } else { Ok(n as u32) }
        };
        Ok(XlRange {
            sheet: r.sheet,
            r1: shift(r.r1, dr, MAX_ROWS)?,
            c1: shift(r.c1, dc, MAX_COLS)?,
            r2: shift(r.r2, dr, MAX_ROWS)?,
            c2: shift(r.c2, dc, MAX_COLS)?,
        })
    }

    fn whole_sheet(sheet: usize) -> XlRange {
        XlRange { sheet, r1: 0, c1: 0, r2: MAX_ROWS - 1, c2: MAX_COLS - 1 }
    }

    /// `Range.End(direction)`: the edge of the region, as Ctrl+arrow moves.
    fn end(&mut self, host: &mut dyn Host, r: XlRange, dir: i64) -> R<XlRange> {
        self.flush(host)?;
        self.used.remove(&r.sheet);
        let used = self.ensure_used(host, r.sheet)?;
        let filled = |me: &Excel, row: u32, col: u32| -> bool { me.cached(r.sheet, row, col).is_some_and(|v| !v.is_null() && v != json!("")) };
        let (dr, dc): (i64, i64) = match dir {
            -4162 => (-1, 0),
            -4121 => (1, 0),
            -4159 => (0, -1),
            -4161 => (0, 1),
            _ => return Err(VbaError::new(5)),
        };
        let (mut row, mut col) = (i64::from(r.r1), i64::from(r.c1));
        let inside = |row: i64, col: i64| row >= 0 && col >= 0 && row < i64::from(MAX_ROWS) && col < i64::from(MAX_COLS);
        // Beyond the used range everything is empty: jump straight to its edge.
        let (ur1, uc1, ur2, uc2) = used.unwrap_or((0, 0, 0, 0));
        let next_filled = |me: &Excel, row: i64, col: i64| inside(row, col) && filled(me, row as u32, col as u32);
        let here = next_filled(self, row, col);
        let ahead = next_filled(self, row + dr, col + dc);
        let mut steps = 0u64;
        if here && ahead {
            while next_filled(self, row + dr, col + dc) && steps < u64::from(MAX_ROWS) {
                row += dr;
                col += dc;
                steps += 1;
            }
        } else {
            // Skip the empty cells to the next filled one, or to the sheet's edge.
            loop {
                let (nr, nc) = (row + dr, col + dc);
                if !inside(nr, nc) {
                    break;
                }
                row = nr;
                col = nc;
                if filled(self, row as u32, col as u32) {
                    break;
                }
                // Outside the used range nothing is filled further along: go to the edge.
                let outside = used.is_none()
                    || row < i64::from(ur1) && dr < 0
                    || row > i64::from(ur2) && dr > 0
                    || col < i64::from(uc1) && dc < 0
                    || col > i64::from(uc2) && dc > 0;
                if outside {
                    row = if dr < 0 {
                        0
                    } else if dr > 0 {
                        i64::from(MAX_ROWS) - 1
                    } else {
                        row
                    };
                    col = if dc < 0 {
                        0
                    } else if dc > 0 {
                        i64::from(MAX_COLS) - 1
                    } else {
                        col
                    };
                    break;
                }
                steps += 1;
                if steps > u64::from(MAX_ROWS) {
                    break;
                }
            }
        }
        Ok(r.cell(row as u32, col as u32))
    }

    fn sheet_count_name(&mut self, host: &mut dyn Host) -> R<String> {
        let names = self.sheet_names(host)?;
        let mut n = names.len() + 1;
        loop {
            let candidate = format!("Sheet{n}");
            if !names.iter().any(|x| x.eq_ignore_ascii_case(&candidate)) {
                return Ok(candidate);
            }
            n += 1;
        }
    }

    fn relocated_member(&mut self, host: &mut dyn Host, o: &XlObj, name: &str, args: Args, named: &[(String, Value)]) -> R<Option<Value>> {
        let n = name.to_ascii_lowercase();
        if matches!(n.as_str(), "copy" | "move")
            && self.owner_uid.is_some()
            && let Some(result) = self.transfer_sheet(host, o, &n, args, named)?
        {
            return Ok(Some(result));
        }
        if matches!(n.as_str(), "copy" | "cut")
            && (matches!(o, XlObj::Range(_)) || matches!(o,XlObj::InWorkbook(_,inner) if matches!(inner.as_ref(),XlObj::Range(_))))
            && self.owner_uid.is_some()
            && let Some(result) = self.cross_copy(host, o, &n, args, named)?
        {
            return Ok(Some(result));
        }
        if let XlObj::InWorkbook(id, inner) = o {
            return self.scoped_member(host, *id, inner, name, args, named).map(Some);
        }
        if !self.bound
            && self.owner_uid.is_some()
            && matches!(o, XlObj::Application)
            && matches!(
                n.as_str(),
                "activesheet"
                    | "activecell"
                    | "selection"
                    | "sheets"
                    | "worksheets"
                    | "range"
                    | "cells"
                    | "rows"
                    | "columns"
                    | "names"
                    | "chartobjects"
                    | "pivottables"
            )
        {
            let active = self.active_book(host)?;
            if Some(active) != self.owner_uid {
                return self.scoped_member(host, active, o, name, args, named).map(Some);
            }
            self.forget();
        }
        Ok(None)
    }

    /// `object.name` or `object.name(args)`: a property's value or a method's result.
    pub fn member(&mut self, host: &mut dyn Host, o: &XlObj, name: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        let o = self.relocated(o);
        let o = &o;
        let args = args.iter().map(|v| self.relocated_value(v)).collect::<Vec<_>>();
        let args = args.as_slice();
        let named = named.iter().map(|(k, v)| (k.clone(), self.relocated_value(v))).collect::<Vec<_>>();
        let named = named.as_slice();
        let n = name.to_ascii_lowercase();
        if let Some(value) = self.relocated_member(host, o, name, args, named)? {
            return Ok(value);
        }
        let obj = |x: XlObj| Ok(Value::Object(crate::vba::value::Obj::Xl(x)));
        match (o, n.as_str()) {
            (XlObj::Workbook | XlObj::Worksheet(_) | XlObj::Range(_), "printout" | "printpreview") => self.print_object(host, o, &n, args, named),
            (XlObj::Worksheet(s), "pagesetup") => {
                operations::bind(args, named, &[], 0)?;
                obj(XlObj::PageSetup(*s))
            }
            (XlObj::PageSetup(s), p) => self.page_setup(host, *s, p, args, named, None),
            (XlObj::Application, "inchestopoints" | "centimeterstopoints") => {
                let a = operations::bind(args, named, if n == "inchestopoints" { &["Inches"] } else { &["Centimeters"] }, 1)?;
                let n = a.first().ok_or(VbaError::new(449))?.to_f64()? * if n == "inchestopoints" { 72.0 } else { 72.0 / 2.54 };
                if !n.is_finite() {
                    return Err(VbaError::new(6));
                }
                Ok(Value::Double(n))
            }
            (XlObj::ListObjects(sheet), p) => self.list_objects_member(host, *sheet, p, args, named),
            (XlObj::Table(t), p) => self.table_member(host, *t, p, args, named),
            (XlObj::Worksheet(sheet), "shapes") => {
                if args.is_empty() && named.is_empty() {
                    obj(XlObj::Shapes(*sheet))
                } else {
                    self.shapes_member(host, *sheet, "item", args, named)
                }
            }
            (XlObj::Shapes(sheet), p) => self.shapes_member(host, *sheet, p, args, named),
            (XlObj::Shape(c), p) => self.shape_member(host, *c, p, args, named),
            (XlObj::Worksheet(sheet), "chartobjects") => self.chart_objects(host, *sheet, args, named),
            (XlObj::ChartObjects(sheet), p) => self.chart_objects_member(host, *sheet, p, args, named),
            (XlObj::Chart(c), p) => self.chart_member(host, *c, p, args, named),
            (XlObj::Application, "chartobjects") => {
                let sheet = self.active_sheet(host)?;
                self.chart_objects(host, sheet, args, named)
            }
            (XlObj::Feature(r, k), p) => self.feature_member(host, *r, *k, p, args, named),
            (XlObj::FormatCondition(c), p) => self.condition_member(host, *c, p, args, named),
            (XlObj::Worksheet(sheet), p @ ("comments" | "hyperlinks")) => {
                self.cell_member(host, XlRange { sheet: *sheet, r1: 0, c1: 0, r2: MAX_ROWS - 1, c2: MAX_COLS - 1 }, p, args, named)
            }
            (XlObj::Workbook, "pivotcaches") => self.pivot_caches(host, args, named),
            (XlObj::Workbook, "refreshall") => self.refresh_all_pivots(host, args, named),
            (XlObj::PivotCaches, p) => self.pivot_caches_member(host, p, args, named),
            (XlObj::PivotCache(c), p) => self.pivot_cache_member(host, c, p, args, named),
            (XlObj::Worksheet(sheet), "pivottables") => self.pivot_tables(host, *sheet, args, named),
            (XlObj::PivotTables(sheet), p) => self.pivot_tables_member(host, *sheet, p, args, named),
            (XlObj::Pivot(pt), p) => self.pivot_member(host, pt, p, args, named),
            (XlObj::Application, "pivottables") => {
                let sheet = self.active_sheet(host)?;
                self.pivot_tables(host, sheet, args, named)
            }
            (XlObj::Worksheet(sheet), "listobjects") => self.list_objects(host, *sheet, args, named),
            (XlObj::Names(_) | XlObj::DefinedName { .. } | XlObj::AutoFilter(_) | XlObj::Filters(_) | XlObj::Filter(..), p) => {
                self.collection_member(host, o, p, args, named)
            }
            (XlObj::Application, "union" | "intersect") => self.combine_ranges(&n, args, named),
            (XlObj::Application | XlObj::Workbook, "names") => self.names_member(host, None, args, named),
            (XlObj::Worksheet(s), "names") => self.names_member(host, Some(*s), args, named),
            (XlObj::Worksheet(s), "autofilter") => {
                operations::bind(args, named, &[], 0)?;
                let data = self.filter_data(host, *s)?;
                if data.is_null() { Ok(Value::Nothing) } else { obj(XlObj::AutoFilter(*s)) }
            }
            (XlObj::Worksheet(s), "showalldata") => {
                operations::bind(args, named, &[], 0)?;
                self.call_host(host, self.sheet_path(*s), "showalldata", Vec::new())?;
                self.forget();
                Ok(Value::Empty)
            }
            (XlObj::Workbook, "colors" | "resetcolors") => self.palette(host, args, named, None, n == "resetcolors"),
            (XlObj::Workbook, "save" | "saveas" | "close") => self.workbook_member(host, &n, args, named),
            (XlObj::Workbook, "saved" | "fullname" | "path" | "readonly") => {
                let out = self.load(host, json!([{"p":"workbook"}]), &[&n])?;
                Ok(to_value(out.get(&n).unwrap_or(&Json::Null)))
            }
            (XlObj::Worksheet(s), "copy" | "move" | "protect" | "unprotect") => self.worksheet_member(host, *s, &n, args, named),
            (XlObj::Worksheet(s), "visible" | "protectcontents" | "autofiltermode" | "filtermode") => {
                let out = self.load(host, self.sheet_path(*s), &[&n])?;
                Ok(to_value(out.get(&n).unwrap_or(&Json::Null)))
            }
            (XlObj::MultiRange(ranges), p) => self.multi_member(host, ranges, p, args, named),
            (XlObj::MultiFont(ranges) | XlObj::MultiInterior(ranges), p) => {
                self.multi_format_member(host, ranges, matches!(o, XlObj::MultiFont(_)), p, args, named)
            }
            (XlObj::Areas(ranges), p) => self.areas_member(ranges, p, args, named),
            // Application and the globals.
            (XlObj::Application | XlObj::Workbook, "activesheet") => {
                let s = self.active_sheet(host)?;
                obj(XlObj::Worksheet(s))
            }
            (XlObj::Application, "thisworkbook") => obj(XlObj::Workbook),
            (XlObj::Application, "activeworkbook") => {
                if self.owner_uid.is_none() {
                    obj(XlObj::Workbook)
                } else {
                    let id = self.active_book(host)?;
                    obj(self.in_book(id, XlObj::Workbook))
                }
            }
            (XlObj::Application, "workbooks") => {
                if args.is_empty() && named.is_empty() {
                    obj(XlObj::Workbooks)
                } else {
                    self.workbooks(host, "item", args, named)
                }
            }
            (XlObj::Workbooks, p) => self.workbooks(host, p, args, named),
            (XlObj::Workbook, "activate") => {
                operations::bind(args, named, &[], 0)?;
                self.activate_book(host)
            }
            (XlObj::Application, "activecell") => {
                let r = self.range_at(host, json!([{"p": "workbook"}, {"m": "getActiveCell"}]))?;
                obj(XlObj::Range(r))
            }
            (XlObj::Application, "selection") => {
                let r = self.range_at(host, json!([{"p": "workbook"}, {"m": "getSelectedRange"}]))?;
                obj(XlObj::Range(r))
            }
            (XlObj::Application | XlObj::Workbook, "worksheets" | "sheets") => {
                if args.is_empty() {
                    obj(XlObj::Worksheets)
                } else {
                    self.member(host, &XlObj::Worksheets, "item", args, named)
                }
            }
            (XlObj::Application, "range" | "cells" | "rows" | "columns") => {
                let s = self.active_sheet(host)?;
                self.member(host, &XlObj::Worksheet(s), name, args, named)
            }
            (XlObj::Application, "worksheetfunction") => obj(XlObj::WorksheetFunction),
            (XlObj::RibbonControl { id, .. }, "id") => Ok(Value::Str(id.clone().into())),
            (XlObj::RibbonControl { tag, .. }, "tag") => Ok(Value::Str(tag.clone().into())),
            (XlObj::RibbonControl { .. }, "context") => obj(XlObj::Application),
            (XlObj::Application, "enableevents") => {
                if self.owner_uid.is_some() {
                    self.book_request(host, json!({"op":"list"}))?;
                }
                Ok(Value::Bool(!self.events_disabled))
            }
            (XlObj::Application, "screenupdating" | "displayalerts" | "interactive") => Ok(Value::Bool(true)),
            (XlObj::Application, "calculation") => {
                operations::bind(args, named, &[], 0)?;
                let out = self.book_request(host, json!({"op":"calculation"}))?;
                let mode = out.get("mode").and_then(Json::as_i64).and_then(|n| i32::try_from(n).ok()).ok_or(VbaError::new(1004))?;
                Ok(Value::Long(mode))
            }
            (XlObj::Application | XlObj::Worksheet(_) | XlObj::Range(_) | XlObj::Rows(_) | XlObj::Columns(_), "calculate") => {
                self.calculate(host, o, args, named)
            }
            (XlObj::Application, "statusbar") => Ok(Value::Bool(false)),
            (XlObj::Application, "name") => Ok(Value::str("GridCraft")),
            (XlObj::Application, "version") => Ok(Value::str("16.0")),
            (XlObj::Application, "application") | (_, "application") => obj(XlObj::Application),
            (XlObj::Workbook, "name") => {
                let out = self.load(host, json!([{"p": "workbook"}]), &["name"])?;
                Ok(to_value(out.get("name").unwrap_or(&Json::Null)))
            }
            (XlObj::Workbook, "parent") => obj(XlObj::Application),

            // Worksheets.
            (XlObj::Worksheets, "count") => Ok(Value::Long(self.sheet_names(host)?.len() as i32)),
            (XlObj::Worksheets, "item") => {
                let names = self.sheet_names(host)?;
                let name = match args.first() {
                    Some(Value::Str(s)) => names.iter().find(|n| n.eq_ignore_ascii_case(s)).cloned().ok_or(VbaError::new(9))?,
                    Some(v) => {
                        let i = v.to_i64()?;
                        names.get(usize::try_from(i - 1).map_err(|_| VbaError::new(9))?).cloned().ok_or(VbaError::new(9))?
                    }
                    None => return Err(VbaError::new(449)),
                };
                obj(XlObj::Worksheet(self.sheet_id(&name)))
            }
            (XlObj::Worksheets, "add") => {
                let name = self.sheet_count_name(host)?;
                self.flush(host)?;
                let out = self.call_host(host, json!([{"p": "workbook"}, {"p": "worksheets"}]), "add", vec![json!(name)])?;
                let name = out.get("name").and_then(Json::as_str).map(str::to_string).unwrap_or(name);
                self.forget();
                let id = self.sheet_id(&name);
                // A new sheet becomes the active one, as in Excel.
                self.call_host(host, self.sheet_path(id), "activate", Vec::new())?;
                obj(XlObj::Worksheet(id))
            }

            // A worksheet.
            (XlObj::Worksheet(s), "name") => {
                let name = self.sheets.get(*s).filter(|name| !name.starts_with('\0')).ok_or(VbaError::new(1004))?;
                Ok(Value::str(name.clone()))
            }
            (XlObj::Worksheet(s), "index") => {
                let out = self.load(host, self.sheet_path(*s), &["position"])?;
                let index = out.get("position").and_then(Json::as_u64).and_then(|n| i32::try_from(n).ok()).and_then(|n| n.checked_add(1));
                Ok(Value::Long(index.ok_or(VbaError::new(1004))?))
            }
            (XlObj::Worksheet(s), "range") => obj(self.range_object(host, *s, args)?),
            (XlObj::Worksheet(s), "cells") => obj(Excel::cells(Excel::whole_sheet(*s), args)?),
            (XlObj::Worksheet(s), "rows") => self
                .member(host, &XlObj::Rows(Excel::whole_sheet(*s)), "item", args, named)
                .or_else(|e| if args.is_empty() { obj(XlObj::Rows(Excel::whole_sheet(*s))) } else { Err(e) }),
            (XlObj::Worksheet(s), "columns") => self
                .member(host, &XlObj::Columns(Excel::whole_sheet(*s)), "item", args, named)
                .or_else(|e| if args.is_empty() { obj(XlObj::Columns(Excel::whole_sheet(*s))) } else { Err(e) }),
            (XlObj::Worksheet(s), "usedrange") => {
                let mut path = self.sheet_path(*s);
                if let Some(a) = path.as_array_mut() {
                    a.push(json!({"m": "getUsedRange"}));
                }
                let r = self.range_at(host, path)?;
                obj(XlObj::Range(r))
            }
            (XlObj::Worksheet(s), "activate" | "select") => {
                self.flush(host)?;
                self.call_host(host, self.sheet_path(*s), "activate", Vec::new())?;
                self.forget();
                Ok(Value::Empty)
            }
            (XlObj::Worksheet(s), "delete") => {
                self.flush(host)?;
                let out = self.call_host(host, self.sheet_path(*s), "delete", Vec::new())?;
                // Keep the slot as a tombstone: existing objects (including
                // ranges) must never resolve to a new sheet with the same name.
                // GridCraft supplies the persistent UID for checkpoint rebinding.
                if let Some(slot) = self.sheets.get_mut(*s) {
                    *slot = match out.get("sheetUid").and_then(Json::as_u64) {
                        Some(uid) => format!("\0deleted:{uid}"),
                        None => format!("\0deleted-local:{s}"),
                    };
                }
                self.forget();
                Ok(Value::Empty)
            }
            (XlObj::Worksheet(_), "parent") => obj(XlObj::Workbook),

            // Rows and Columns.
            (XlObj::Rows(r) | XlObj::Columns(r), "autofit") => {
                operations::bind(args, named, &[], 0)?;
                self.operation(host, *r, "autofit", json!({"rows":matches!(o,XlObj::Rows(_))}), true)?;
                Ok(Value::Empty)
            }
            (XlObj::Rows(r), "count") => Ok(Value::Long(r.rows() as i32)),
            (XlObj::Columns(r), "count") => Ok(Value::Long(r.cols() as i32)),
            (XlObj::Rows(r) | XlObj::Columns(r), "item") => {
                if args.is_empty() && named.is_empty() {
                    return obj(o.clone());
                }
                let bound = operations::bind(args, named, &["Index"], 1)?;
                let [index] = bound.as_slice() else {
                    return Err(VbaError::new(450));
                };
                let rows = matches!(o, XlObj::Rows(_));
                let (start, end) = if let Value::Str(s) = index {
                    let (r1, c1, r2, c2) = parse_a1(s).ok_or(VbaError::new(1004))?;
                    if rows {
                        if c1 != 0 || c2 != MAX_COLS - 1 {
                            return Err(VbaError::new(1004));
                        }
                        (i64::from(r1), i64::from(r2))
                    } else {
                        if r1 != 0 || r2 != MAX_ROWS - 1 {
                            return Err(VbaError::new(1004));
                        }
                        (i64::from(c1), i64::from(c2))
                    }
                } else {
                    let n = index.to_i64()?.checked_sub(1).ok_or(VbaError::new(1004))?;
                    (n, n)
                };
                let mut out = if rows { Excel::offset(XlRange { r2: r.r1, ..*r }, start, 0)? } else { Excel::offset(XlRange { c2: r.c1, ..*r }, 0, start)? };
                let length = u32::try_from(end - start).map_err(|_| VbaError::new(1004))?;
                if rows {
                    out.r2 = out.r1.checked_add(length).filter(|n| *n < MAX_ROWS).ok_or(VbaError::new(1004))?;
                } else {
                    out.c2 = out.c1.checked_add(length).filter(|n| *n < MAX_COLS).ok_or(VbaError::new(1004))?;
                }
                obj(XlObj::Range(out))
            }

            // A range.
            (XlObj::Range(r) | XlObj::Rows(r) | XlObj::Columns(r), p) => self.range_member(host, *r, p, args, named),

            (XlObj::Borders(r, index), p) => self.border_member(host, *r, *index, p, args, named),
            // Font and Interior.
            (XlObj::Font(r) | XlObj::Interior(r), "parent") => obj(XlObj::Range(*r)),
            (XlObj::Font(r) | XlObj::Interior(r), "colorindex") => {
                let part = if matches!(o, XlObj::Font(_)) { "font" } else { "fill" };
                let out = self.load(host, self.sub_path(r, &["format", part]), &["colorIndex"])?;
                match out.get("colorIndex") {
                    Some(Json::Null) => Ok(Value::Null),
                    Some(v) => Ok(Value::Long(v.as_i64().and_then(|n| i32::try_from(n).ok()).ok_or(VbaError::new(1004))?)),
                    None => Err(VbaError::new(1004)),
                }
            }
            (XlObj::Font(r), p) => {
                let key = match p {
                    "bold" | "italic" | "size" | "name" | "color" | "underline" | "strikethrough" => p,
                    _ => return Err(VbaError::new(438)),
                };
                let host_key = if key == "strikethrough" { "strikethrough" } else { key };
                let out = self.load(host, self.sub_path(r, &["format", "font"]), &[host_key])?;
                let v = out.get(host_key).cloned().unwrap_or(Json::Null);
                if v.is_null() {
                    return Ok(Value::Null);
                }
                Ok(match key {
                    "color" => Value::Long(v.as_str().and_then(color_from_hex).unwrap_or(0)),
                    "underline" => Value::Long(match v.as_str().unwrap_or("None") {
                        "None" => -4142,
                        "Double" => -4119,
                        _ => 2,
                    }),
                    "size" => Value::Double(v.as_f64().unwrap_or(11.0)),
                    _ => to_value(&v),
                })
            }
            (XlObj::Interior(r), "color") => {
                let out = self.load(host, self.sub_path(r, &["format", "fill"]), &["color"])?;
                if out.get("color") == Some(&Json::Null) {
                    return Ok(Value::Null);
                }
                Ok(Value::Long(out.get("color").and_then(Json::as_str).and_then(color_from_hex).unwrap_or(16_777_215)))
            }

            // WorksheetFunction.
            (XlObj::WorksheetFunction, "counta") => self.counta(host, args, named),
            (XlObj::WorksheetFunction, f)
                if matches!(
                    f,
                    "vlookup"
                        | "hlookup"
                        | "match"
                        | "index"
                        | "countif"
                        | "sumif"
                        | "iferror"
                        | "if"
                        | "round"
                        | "roundup"
                        | "rounddown"
                        | "sumifs"
                        | "countifs"
                        | "sumproduct"
                        | "text"
                ) =>
            {
                self.worksheet_function(host, f, args, named)
            }
            (XlObj::WorksheetFunction, f) if matches!(f, "sum" | "max" | "min" | "average" | "count") => self.aggregate(host, f, args, named),
            _ => Err(VbaError::new(438)),
        }
    }

    fn range_member(&mut self, host: &mut dyn Host, r: XlRange, p: &str, args: Args, named: &[(String, Value)]) -> R<Value> {
        let obj = |x: XlObj| Ok(Value::Object(crate::vba::value::Obj::Xl(x)));
        match p {
            "listobject" => {
                operations::bind(args, named, &[], 0)?;
                let v = self.table_call(host, r.sheet, json!({"op":"containing","range":self.range_path(&r)}))?;
                if v.is_null() {
                    Ok(Value::Nothing)
                } else {
                    Ok(Value::Object(crate::vba::value::Obj::Xl(XlObj::Table(self.table_ref(r.sheet, &v, TableKind::Object, 0)?))))
                }
            }
            "formatconditions" | "comment" | "addcomment" | "clearcomments" | "validation" | "hyperlinks" | "clearhyperlinks" => {
                self.cell_member(host, r, p, args, named)
            }
            "pivottable" => self.range_pivot_table(host, r, args, named),
            "find" | "findnext" | "findprevious" | "sort" | "autofilter" | "copy" | "cut" | "pastespecial" | "insert" | "delete" | "currentregion"
            | "specialcells" | "rowheight" | "columnwidth" | "height" | "width" | "autofit" | "areas" => self.range_operation(host, r, p, args, named),
            "merge" | "unmerge" | "mergearea" | "mergecells" | "wraptext" | "horizontalalignment" | "verticalalignment" | "locked" | "formulahidden" => {
                self.range_format_member(host, r, p, args, named)
            }
            "value" | "value2" => {
                let rows = self.values(host, &r)?;
                Excel::grid_value(rows, to_value)
            }
            "hasformula" => {
                operations::bind(args, named, &[], 0)?;
                let out = self.load(host, self.range_path(&r), &["hasFormula"])?;
                match out.get("hasFormula") {
                    Some(Json::Null) => Ok(Value::Null),
                    Some(Json::Bool(b)) => Ok(Value::Bool(*b)),
                    _ => Err(VbaError::new(1004)),
                }
            }
            "formula" | "formulalocal" => {
                if r.count() > MAX_CELLS {
                    return Err(VbaError::new(7));
                }
                // The host's raw formula grid keeps null markers for constant cells.
                // Load both grids together without changing the value cache's markers.
                let out = self.load(host, self.range_path(&r), &["formulas", "values"])?;
                let mut rows = Vec::new();
                for (i, row) in out.get("values").and_then(Json::as_array).into_iter().flatten().enumerate() {
                    let mut cells = Vec::new();
                    for (j, value) in row.as_array().into_iter().flatten().enumerate() {
                        let formula = out.get("formulas").and_then(|f| f.get(i)).and_then(|r| r.get(j)).filter(|v| !v.is_null());
                        cells.push(formula.unwrap_or(value).clone());
                    }
                    rows.push(cells);
                }
                Excel::grid_value(rows, |v| if v.is_null() { Value::str("") } else { to_value(v) })
            }
            "text" => {
                let rows = self.rows_of(host, &r, "text")?;
                Ok(Excel::uniform(rows, to_value))
            }
            "numberformat" | "numberformatlocal" => {
                let rows = self.rows_of(host, &r, "numberFormat")?;
                Ok(Excel::uniform(rows, to_value))
            }
            "address" | "addresslocal" => self.range_address(host, &[r], args, named),
            "row" => Ok(Value::Long(r.r1 as i32 + 1)),
            "column" => Ok(Value::Long(r.c1 as i32 + 1)),
            "count" | "countlarge" => Ok(Value::Double(r.count() as f64)),
            "rows" => {
                if args.is_empty() {
                    obj(XlObj::Rows(r))
                } else {
                    self.member(host, &XlObj::Rows(r), "item", args, named)
                }
            }
            "columns" => {
                if args.is_empty() {
                    obj(XlObj::Columns(r))
                } else {
                    self.member(host, &XlObj::Columns(r), "item", args, named)
                }
            }
            "cells" | "item" => obj(Excel::cells(r, args)?),
            "offset" => {
                let bound = operations::bind(args, named, &["RowOffset", "ColumnOffset"], 0)?;
                let args = bound.as_slice();
                let dr = args.first().filter(|v| !matches!(v, Value::Missing)).map(Value::to_i64).transpose()?.unwrap_or(0);
                let dc = args.get(1).filter(|v| !matches!(v, Value::Missing)).map(Value::to_i64).transpose()?.unwrap_or(0);
                obj(XlObj::Range(Excel::offset(r, dr, dc)?))
            }
            "resize" => {
                let bound = operations::bind(args, named, &["RowSize", "ColumnSize"], 0)?;
                let args = bound.as_slice();
                let h = args.first().filter(|v| !matches!(v, Value::Missing)).map(Value::to_i64).transpose()?.unwrap_or(i64::from(r.rows()));
                let w = args.get(1).filter(|v| !matches!(v, Value::Missing)).map(Value::to_i64).transpose()?.unwrap_or(i64::from(r.cols()));
                if h < 1 || w < 1 {
                    return Err(VbaError::new(1004));
                }
                let end = Excel::offset(r.cell(r.r1, r.c1), h - 1, w - 1)?;
                obj(XlObj::Range(XlRange { r2: end.r1, c2: end.c1, ..r }))
            }
            "entirerow" => obj(XlObj::Range(XlRange { c1: 0, c2: MAX_COLS - 1, ..r })),
            "entirecolumn" => obj(XlObj::Range(XlRange { r1: 0, r2: MAX_ROWS - 1, ..r })),
            "end" => {
                let dir = args.first().ok_or(VbaError::new(449))?.to_i64()?;
                obj(XlObj::Range(self.end(host, r, dir)?))
            }
            "borders" => self.border_member_or_object(host, r, args, named),
            "font" => obj(XlObj::Font(r)),
            "interior" => obj(XlObj::Interior(r)),
            "worksheet" | "parent" => obj(XlObj::Worksheet(r.sheet)),
            "range" => {
                // A range relative to this one: Range("A1") is its top-left cell.
                let inner = self.range_object(host, r.sheet, args)?;
                self.member(host, &inner, "offset", &[Value::Long(r.r1 as i32), Value::Long(r.c1 as i32)], &[])
            }
            "clearcontents" | "clearformats" | "clear" => {
                let apply = match p {
                    "clearcontents" => "Contents",
                    "clearformats" => "Formats",
                    _ => "All",
                };
                let action = json!({"op": "call", "path": self.range_path(&r), "method": "clear", "args": [apply]});
                self.write(host, action)?;
                if apply != "Formats" && r.count() <= MAX_CELLS {
                    for row in r.r1..=r.r2 {
                        for c in r.c1..=r.c2 {
                            self.cache.insert((r.sheet, row, c), (Json::Null, Cached { formula: false }));
                        }
                    }
                }
                Ok(Value::Empty)
            }
            "select" | "activate" => {
                self.flush(host)?;
                self.call_host(host, self.range_path(&r), "select", Vec::new())?;
                self.active = Some(r.sheet);
                Ok(Value::Empty)
            }
            _ => Err(VbaError::with(438, format!("Range.{p} isn't supported yet"))),
        }
    }

    /// `object.name = value` (and `object.name(args) = value`).
    pub fn assign(&mut self, host: &mut dyn Host, o: &XlObj, name: &str, args: Args, value: &Value) -> R<()> {
        let o = self.relocated(o);
        let o = &o;
        let n = name.to_ascii_lowercase();
        if let XlObj::InWorkbook(id, inner) = o {
            return self.scoped_assign(host, *id, inner, name, args, value);
        }
        if !self.bound && self.owner_uid.is_some() && matches!(o, XlObj::Application) && matches!(n.as_str(), "range" | "cells") {
            let id = self.active_book(host)?;
            if Some(id) != self.owner_uid {
                return self.scoped_assign(host, id, o, name, args, value);
            }
        }
        match (o, n.as_str()) {
            (XlObj::PageSetup(s), p) => {
                self.page_setup(host, *s, p, args, &[], Some(value))?;
                Ok(())
            }
            (XlObj::Table(t), p) => self.assign_table(host, *t, p, args, value),
            (XlObj::Chart(c), p) => self.assign_chart(host, *c, p, args, value),
            (XlObj::Feature(r, k), p) => self.feature_assign(host, *r, *k, p, args, value),
            (XlObj::Shape(c), p) => self.shape_assign(host, *c, p, args, value),
            (XlObj::FormatCondition(c), p) => self.condition_assign(host, *c, p, args, value),
            (XlObj::PivotCache(c), p) => self.assign_pivot_cache(host, c, p, args, value),
            (XlObj::Pivot(pt), p) => self.assign_pivot(host, pt, p, args, value),
            (XlObj::DefinedName { sheet, name }, p) => self.assign_name(host, *sheet, name, p, args, value),
            (XlObj::Worksheet(s), "autofiltermode") => {
                if !args.is_empty() {
                    return Err(VbaError::new(450));
                }
                if value.to_bool()? {
                    return Err(VbaError::new(1004));
                }
                self.call_host(host, self.sheet_path(*s), "removeautofilter", Vec::new())?;
                self.forget();
                Ok(())
            }
            (XlObj::MultiFont(ranges) | XlObj::MultiInterior(ranges), _) => {
                for r in ranges.iter() {
                    self.assign(host, &if matches!(o, XlObj::MultiFont(_)) { XlObj::Font(*r) } else { XlObj::Interior(*r) }, name, args, value)?;
                }
                Ok(())
            }
            (XlObj::Workbook, "colors") => {
                self.palette(host, args, &[], Some(value), false)?;
                Ok(())
            }
            (XlObj::Workbook, "saved") => {
                self.sync(host, vec![json!({"op":"set","path":[{"p":"workbook"}],"prop":"saved","value":value.to_bool()?})])?;
                Ok(())
            }
            (XlObj::Worksheet(s), "visible") => {
                self.sync(host, vec![json!({"op":"set","path":self.sheet_path(*s),"prop":"visible","value":value.to_i32()?})])?;
                self.forget();
                Ok(())
            }
            (XlObj::MultiRange(ranges), _) => {
                for r in ranges.iter() {
                    self.assign(host, &XlObj::Range(*r), name, args, value)?;
                }
                Ok(())
            }
            (XlObj::Range(r) | XlObj::Rows(r) | XlObj::Columns(r), "rowheight" | "columnwidth") => self.assign_size(host, *r, &n, args, value),
            (XlObj::Application, "enableevents") => {
                self.events_disabled = !value.to_bool()?;
                if self.owner_uid.is_some() {
                    self.book_request(host, json!({"op":"events","enabled":!self.events_disabled}))?;
                }
                Ok(())
            }
            (XlObj::Application, "calculation") => {
                operations::bind(args, &[], &[], 0)?;
                let mode = value.to_i32()?;
                if !matches!(mode, -4105 | -4135 | 2) {
                    return Err(VbaError::new(1004));
                }
                let result = self.book_request(host, json!({"op":"calculation","mode":mode}));
                self.forget_calculation();
                result?;
                Ok(())
            }
            (XlObj::Application, "screenupdating" | "displayalerts" | "statusbar" | "interactive" | "cutcopymode") => Ok(()),
            (XlObj::Application, "range" | "cells") => {
                let s = self.active_sheet(host)?;
                self.assign(host, &XlObj::Worksheet(s), name, args, value)
            }
            (XlObj::Worksheet(s), "name") => {
                let new = value.to_str()?;
                self.flush(host)?;
                let action = json!({"op": "set", "path": self.sheet_path(*s), "prop": "name", "value": new});
                self.sync(host, vec![action])?;
                if let Some(slot) = self.sheets.get_mut(*s) {
                    *slot = new;
                }
                self.forget();
                Ok(())
            }
            (XlObj::Worksheet(s), "range" | "cells") => {
                let target = match n.as_str() {
                    "range" => self.range_object(host, *s, args)?,
                    _ => Excel::cells(Excel::whole_sheet(*s), args)?,
                };
                self.assign(host, &target, "value", &[], value)
            }
            (XlObj::Range(r), "value" | "value2") => self.set_values(host, r, "values", value),
            (XlObj::Range(r), "formula" | "formulalocal") => self.set_values(host, r, "formulas", value),
            (XlObj::Range(r), "numberformat" | "numberformatlocal") => {
                let action = json!({"op": "set", "path": self.range_path(r), "prop": "numberFormat", "value": value.to_str()?});
                self.write(host, action)
            }
            (
                XlObj::Range(r) | XlObj::Rows(r) | XlObj::Columns(r),
                "mergecells" | "wraptext" | "horizontalalignment" | "verticalalignment" | "locked" | "formulahidden",
            ) => self.assign_range_format(host, *r, &n, args, value),
            (XlObj::Range(r), "cells" | "item") => {
                let target = Excel::cells(*r, args)?;
                self.assign(host, &target, "value", &[], value)
            }
            (XlObj::Borders(r, index), p) => self.assign_border(host, *r, *index, p, args, value),
            (XlObj::Font(r), p) if p != "colorindex" => {
                let v = match p {
                    "bold" | "italic" | "strikethrough" => json!(value.to_bool()?),
                    "size" => json!(value.to_f64()?),
                    "name" => json!(value.to_str()?),
                    "color" => json!(color_to_hex(value.to_i32()?)),
                    "underline" => json!(match value {
                        Value::Bool(true) => "Single",
                        Value::Bool(false) => "None",
                        v => match v.to_i32()? {
                            -4142 => "None",
                            -4119 => "Double",
                            _ => "Single",
                        },
                    }),
                    _ => return Err(VbaError::new(438)),
                };
                let action = json!({"op": "set", "path": self.sub_path(r, &["format", "font"]), "prop": p, "value": v});
                self.write(host, action)
            }
            (XlObj::Interior(r), "color") => {
                let action = json!({"op": "set", "path": self.sub_path(r, &["format", "fill"]), "prop": "color", "value": color_to_hex(value.to_i32()?)});
                self.write(host, action)
            }
            (XlObj::Interior(r), "pattern") if value.to_i32()? == -4142 => {
                self.write(host, json!({"op":"set","path":self.sub_path(r,&["format","fill"]),"prop":"color","value":"none"}))
            }
            (XlObj::Font(r) | XlObj::Interior(r), "colorindex") => {
                let index = value.to_i32()?;
                let font = matches!(o, XlObj::Font(_));
                if !(1..=56).contains(&index) && index != -4105 && (font || index != -4142) {
                    return Err(VbaError::new(1004));
                }
                self.write(host, json!({"op":"set","path":self.sub_path(r,&["format",if font {"font"}else{"fill"}]),"prop":"colorIndex","value":index}))
            }
            _ => Err(VbaError::new(438)),
        }
    }

    /// `object(args)`: the default member (`Range(1, 1)` is `Range.Item(1, 1)`).
    pub fn default_call(&mut self, host: &mut dyn Host, o: &XlObj, args: Args) -> R<Value> {
        let o = self.relocated(o);
        let o = &o;
        if let XlObj::InWorkbook(id, inner) = o {
            return self.scoped_member(host, *id, inner, "item", args, &[]);
        }
        if matches!(o, XlObj::Workbooks) {
            return self.workbooks(host, "item", args, &[]);
        }
        match o {
            XlObj::MultiRange(_)
            | XlObj::Areas(_)
            | XlObj::Names(_)
            | XlObj::Filters(_)
            | XlObj::ListObjects(_)
            | XlObj::Table(_)
            | XlObj::Shapes(_)
            | XlObj::ChartObjects(_)
            | XlObj::Chart(_)
            | XlObj::PivotCaches
            | XlObj::PivotTables(_)
            | XlObj::Feature(_, Feature::Comments | Feature::Hyperlinks | Feature::FormatConditions)
            | XlObj::FormatCondition(_)
            | XlObj::Pivot(_) => self.member(host, o, "item", args, &[]),
            XlObj::Range(_) | XlObj::Rows(_) | XlObj::Columns(_) if !args.is_empty() => self.member(host, o, "item", args, &[]),
            XlObj::Borders(_, None) | XlObj::Worksheets => self.member(host, o, "item", args, &[]),
            XlObj::Range(_) => self.member(host, o, "value", args, &[]),
            _ => Err(VbaError::new(438)),
        }
    }

    /// The objects `For Each` walks: a range's cells (row by row), the worksheets.
    pub fn items(&mut self, host: &mut dyn Host, o: &XlObj) -> R<Vec<Value>> {
        let o = self.relocated(o);
        let o = &o;
        if let XlObj::InWorkbook(id, inner) = o {
            return self.scoped_items(host, *id, inner);
        }
        if matches!(o, XlObj::Workbooks) {
            return self.workbook_items(host);
        }
        let obj = |x: XlObj| Value::Object(crate::vba::value::Obj::Xl(x));
        match o {
            XlObj::ListObjects(_) | XlObj::Table(_) => self.table_items(host, o),
            XlObj::ChartObjects(_) | XlObj::Chart(_) => self.chart_items(host, o),
            XlObj::Shapes(sheet) => self.shapes_items(host, *sheet),
            XlObj::FormatCondition(c) => self.condition_children(host, *c),
            XlObj::Feature(r, k) => self.feature_items(host, *r, *k),
            XlObj::PivotCaches | XlObj::PivotTables(_) | XlObj::Pivot(_) => self.pivot_items_for_each(host, o),
            XlObj::Names(scope) => self.name_items(host, *scope),
            XlObj::Filters(s) => {
                let data = self.filter_data(host, *s)?;
                let n = data.get("filters").and_then(Json::as_array).ok_or(VbaError::new(1004))?.len();
                Ok((0..n).map(|i| obj(XlObj::Filter(*s, i as u32))).collect())
            }
            XlObj::Borders(r, None) => Ok((7..=10).map(|i| obj(XlObj::Borders(*r, Some(i)))).collect()),
            XlObj::Areas(ranges) => Ok(ranges.iter().map(|r| obj(XlObj::Range(*r))).collect()),
            XlObj::MultiRange(ranges) => {
                if ranges.iter().map(XlRange::count).sum::<u64>() > MAX_CELLS {
                    return Err(VbaError::new(7));
                }
                let mut items = Vec::new();
                for r in ranges.iter() {
                    items.extend(self.items(host, &XlObj::Range(*r))?);
                }
                Ok(items)
            }
            XlObj::Worksheets => {
                let names = self.sheet_names(host)?;
                Ok(names.iter().map(|n| obj(XlObj::Worksheet(self.sheet_id(n)))).collect())
            }
            XlObj::Range(r) => {
                if r.count() > MAX_CELLS {
                    return Err(VbaError::with(7, "Out of memory (more than a million cells)"));
                }
                Ok((r.r1..=r.r2).flat_map(|row| (r.c1..=r.c2).map(move |c| (row, c))).map(|(row, c)| obj(XlObj::Range(r.cell(row, c)))).collect())
            }
            XlObj::Rows(r) => Ok((r.r1..=r.r2).take(MAX_CELLS as usize).map(|row| obj(XlObj::Range(XlRange { r1: row, r2: row, ..*r }))).collect()),
            XlObj::Columns(r) => Ok((r.c1..=r.c2).map(|c| obj(XlObj::Range(XlRange { c1: c, c2: c, ..*r }))).collect()),
            _ => Err(VbaError::new(438)),
        }
    }

    /// The value an object stands for where a value is wanted (a range's `Value`).
    pub fn default_value(&mut self, host: &mut dyn Host, o: &XlObj) -> R<Value> {
        let o = self.relocated(o);
        let o = &o;
        if let XlObj::InWorkbook(id, inner) = o {
            return self.scoped_value(host, *id, inner);
        }
        match o {
            XlObj::Range(_) | XlObj::MultiRange(_) => self.member(host, o, "value", &[], &[]),
            XlObj::Pivot(pt) if matches!(pt.kind, PivotKindRef::Table | PivotKindRef::Field | PivotKindRef::DataField | PivotKindRef::Item) => {
                self.member(host, o, "name", &[], &[])
            }
            XlObj::Worksheet(s) => Ok(Value::str(self.sheets.get(*s).cloned().unwrap_or_default())),
            XlObj::Application => Ok(Value::str("GridCraft")),
            _ => Err(VbaError::new(438)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variant_error_cell_json_preserves_codes_and_distinguishes_text() {
        assert_eq!(CELL_ERRORS.len(), 9);
        for (code, text) in CELL_ERRORS {
            assert_eq!(to_value(&json!({"error":text})), Value::Error(*code));
            assert_eq!(to_json(&Value::Error(*code)).unwrap(), json!({"error":text}));
            assert_eq!(to_value(&json!(text)), Value::str(*text));
        }
        assert_eq!(to_json(&Value::Error(2001)).unwrap_err().number, 1004);
    }
    #[test]
    fn addresses() {
        assert_eq!(col_name(0), "A");
        assert_eq!(col_name(25), "Z");
        assert_eq!(col_name(26), "AA");
        assert_eq!(col_name(16_383), "XFD");
        assert_eq!(parse_a1("B2"), Some((1, 1, 1, 1)));
        assert_eq!(parse_a1("$C$3:A1"), Some((0, 0, 2, 2)));
        assert_eq!(parse_a1("B:C"), Some((0, 1, MAX_ROWS - 1, 2)));
        assert_eq!(parse_a1("2:4"), Some((1, 0, 3, MAX_COLS - 1)));
        assert_eq!(parse_a1("ZZZZ1"), None);
        assert_eq!(parse_a1("A0"), None);
        assert_eq!(parse_address("'It''s'!A1:B2"), Some(("It's".into(), (0, 0, 1, 1))));
        let r = XlRange { sheet: 0, r1: 0, c1: 0, r2: 1, c2: 2 };
        assert_eq!(r.absolute(), "$A$1:$C$2");
        assert_eq!(color_from_hex("#FF0000"), Some(255));
        assert_eq!(color_from_hex("#0000FF"), Some(16_711_680));
        assert_eq!(color_to_hex(65_280), "#00FF00");
    }
}
