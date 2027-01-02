//! VBA's built-in functions that don't touch the host ([MS-VBAL] §6), and its constants.

use std::cell::RefCell;
use std::rc::Rc;

use super::ops;
use super::value::{Array, R, Value, VbaError, format_number, int_value, parse_number, round_half_even};

/// A built-in constant (`vbCrLf`, `xlUp`).
pub fn constant(name: &str) -> Option<Value> {
    let s = |x: &str| Some(Value::str(x));
    let l = |x: i32| Some(Value::Long(x));
    let i = |x: i16| Some(Value::Int(x));
    match name.to_ascii_lowercase().as_str() {
        "xlwbatworksheet" => l(-4167),
        "xlportrait" => l(1),
        "xllandscape" => l(2),
        "xlpaperletter" => l(1),
        "xlpaperlegal" => l(5),
        "xlpapera4" => l(9),
        "xlpapera3" => l(8),
        "xlpapera5" => l(11),
        "xldownthenover" => l(1),
        "xloverthendown" => l(2),
        "xldiagonaldown" => l(5),
        "xldiagonalup" => l(6),
        "xledgeleft" => l(7),
        "xledgetop" => l(8),
        "xledgebottom" => l(9),
        "xledgeright" => l(10),
        "xlinsidevertical" => l(11),
        "xlinsidehorizontal" => l(12),
        "xlcontinuous" => l(1),
        "xldash" => l(-4115),
        "xldot" => l(-4118),
        "xldouble" => l(-4119),
        "xldashdot" => l(4),
        "xldashdotdot" => l(5),
        "xlslantdashdot" => l(13),
        "xlhairline" => l(1),
        "xlthin" => l(2),
        "xlmedium" => l(-4138),
        "xlthick" => l(4),
        "xlerrnull" => l(2000),
        "xlerrdiv0" => l(2007),
        "xlerrvalue" => l(2015),
        "xlerrref" => l(2023),
        "xlerrname" => l(2029),
        "xlerrnum" => l(2036),
        "xlerrna" => l(2042),
        "xlerrgettingdata" => l(2043),
        "xlerrspill" => l(2045),
        "xlsrcrange" => l(1),
        "xltotalscalculationnone" => l(0),
        "xltotalscalculationaverage" => l(1),
        "xltotalscalculationcount" => l(2),
        "xltotalscalculationcountnums" => l(3),
        "xltotalscalculationmax" => l(4),
        "xltotalscalculationmin" => l(5),
        "xltotalscalculationsum" => l(6),
        "xltotalscalculationstddev" => l(7),
        "xltotalscalculationvar" => l(8),
        "xltotalscalculationcustom" => l(9),
        "xla1" => l(1),
        "xlr1c1" => l(-4150),
        "vbmethod" => i(1),
        "vbget" => i(2),
        "vblet" => i(4),
        "vbset" => i(8),
        "vbcrlf" | "vbnewline" => s("\r\n"),
        "vbcr" => s("\r"),
        "vblf" => s("\n"),
        "vbtab" => s("\t"),
        "vbnullstring" => s(""),
        "vbnullchar" => s("\0"),
        "vbokonly" => i(0),
        "vbokcancel" => i(1),
        "vbabortretryignore" => i(2),
        "vbyesnocancel" => i(3),
        "vbyesno" => i(4),
        "vbretrycancel" => i(5),
        "vbcritical" => i(16),
        "vbquestion" => i(32),
        "vbexclamation" => i(48),
        "vbinformation" => i(64),
        "vbok" => i(1),
        "vbcancel" => i(2),
        "vbabort" => i(3),
        "vbretry" => i(4),
        "vbignore" => i(5),
        "vbyes" => i(6),
        "vbno" => i(7),
        "vbblack" => l(0),
        "vbred" => l(255),
        "vbgreen" => l(65_280),
        "vbyellow" => l(65_535),
        "vbblue" => l(16_711_680),
        "vbmagenta" => l(16_711_935),
        "vbcyan" => l(16_776_960),
        "vbwhite" => l(16_777_215),
        "vbbinarycompare" => i(0),
        "vbuppercase" => i(1),
        "vblowercase" => i(2),
        "vbpropercase" => i(3),
        "vbwide" => i(4),
        "vbnarrow" => i(8),
        "vbkatakana" => i(16),
        "vbhiragana" => i(32),
        "vbunicode" => i(64),
        "vbfromunicode" => i(128),
        "vbusesystem" | "vbgeneraldate" | "vbfalse" => i(0),
        "vbtrue" => i(-1),
        "vbusedefault" => i(-2),
        "vblongdate" => i(1),
        "vbshortdate" => i(2),
        "vblongtime" => i(3),
        "vbshorttime" => i(4),
        "vbsunday" | "vbfirstjan1" => i(1),
        "vbmonday" | "vbfirstfourdays" => i(2),
        "vbtuesday" | "vbfirstfullweek" => i(3),
        "vbwednesday" => i(4),
        "vbthursday" => i(5),
        "vbfriday" => i(6),
        "vbsaturday" => i(7),
        "vbtextcompare" => i(1),
        "vbusecompareoption" => i(-1),
        "vbobjecterror" => l(-2_147_221_504),
        "vbempty" => i(0),
        "vbnull" => i(1),
        "vbbyte" => i(17),
        "vbinteger" => i(2),
        "vblong" => i(3),
        "vbsingle" => i(4),
        "vbdouble" => i(5),
        "vbcurrency" => i(6),
        "vbdecimal" => i(14),
        "vblonglong" => i(20),
        "vbdate" => i(7),
        "vbstring" => i(8),
        "vbobject" => i(9),
        "vberror" => i(10),
        "vbboolean" => i(11),
        "vbvariant" => i(12),
        "vbarray" => i(8192),
        "xlcolumnclustered" => l(51),
        "xlcolumnstacked" => l(52),
        "xlcolumnstacked100" => l(53),
        "xlbarclustered" => l(57),
        "xlbarstacked" => l(58),
        "xlbarstacked100" => l(59),
        "xlline" => l(4),
        "xllinemarkers" => l(65),
        "xllinestacked" => l(63),
        "xlpie" => l(5),
        "xldoughnut" => l(-4120),
        "xlarea" => l(1),
        "xlareastacked" => l(76),
        "xlareastacked100" => l(77),
        "xlxyscatter" => l(-4169),
        "xlxyscatterlines" => l(74),
        "xlbubble" => l(15),
        "xlradar" => l(-4151),
        "xllegendpositionbottom" => l(-4107),
        "xllegendpositiontop" => l(-4160),
        "xllegendpositionleft" => l(-4131),
        "xllegendpositionright" => l(-4152),
        "xlup" => l(-4162),
        "xlbyrows" | "xlnext" | "xlascending" | "xlyes" | "xland" | "xlsortcolumns" | "xlrows" | "xlprimary" => l(1),
        "xlbycolumns" | "xlprevious" | "xldescending" | "xlno" | "xlor" | "xlsortrows" | "xlcolumns" | "xlsecondary" => l(2),
        "xlguess" | "xlsortnormal" | "xlformatfromleftorabove" => l(0),
        "xlformatfromrightorbelow" => l(1),
        "xlpasteall" => l(-4104),
        "xlpasteformats" => l(-4122),
        "xlpastecomments" => l(-4144),
        "xlpastevalidation" => l(6),
        "xlpasteallexceptborders" => l(7),
        "xlpastecolumnwidths" => l(8),
        "xlpasteformulasandnumberformats" => l(11),
        "xlpastevaluesandnumberformats" => l(12),
        "xlpastespecialoperationnone" => l(-4142),
        "xlpastespecialoperationadd" => l(2),
        "xlpastespecialoperationsubtract" => l(3),
        "xlpastespecialoperationmultiply" => l(4),
        "xlpastespecialoperationdivide" => l(5),
        "xlfiltervalues" => l(7),
        "xltop10items" => l(3),
        "xlbottom10items" => l(4),
        "xltop10percent" => l(5),
        "xlbottom10percent" => l(6),
        "xlcelltypeconstants" => l(2),
        "xlcelltypeblanks" => l(4),
        "xlcelltypeformulas" => l(-4123),
        "xlcelltypecomments" | "xlcomments" => l(-4144),
        "xlcelltypelastcell" => l(11),
        "xlcelltypevisible" => l(12),
        "xlcelltypeallformatconditions" => l(-4172),
        "xlcelltypesameformatconditions" => l(-4173),
        "xlcelltypeallvalidation" => l(-4174),
        "xlcelltypesamevalidation" => l(-4175),
        "xlnumbers" => l(1),
        "xltextvalues" => l(2),
        "xllogical" => l(4),
        "xlerrors" => l(16),
        "xlshiftdown" => l(-4121),
        "xlshifttoright" => l(-4161),
        "xlshiftup" => l(-4162),
        "xlshifttoleft" => l(-4159),
        "xlpinyin" => l(1),
        "xlsheetvisible" => l(-1),
        "xlsheethidden" => l(0),
        "xlsheetveryhidden" => l(2),
        "xlopenxmlworkbookmacroenabled" => l(52),
        "xlopenxmlworkbook" => l(51),
        "xldown" => l(-4121),
        "xltoleft" => l(-4159),
        "xltoright" => l(-4161),
        "xlcenter" | "xlhaligncenter" | "xlvaligncenter" => l(-4108),
        "xlleft" | "xlhalignleft" => l(-4131),
        "xlright" | "xlhalignright" => l(-4152),
        "xlgeneral" | "xlhaligngeneral" => l(1),
        "xlfill" | "xlhalignfill" => l(5),
        "xljustify" | "xlhalignjustify" | "xlvalignjustify" => l(-4130),
        "xldistributed" | "xlhaligndistributed" | "xlvaligndistributed" => l(-4117),
        "xlcenteracrossselection" | "xlhaligncenteracrossselection" => l(7),
        "xltop" | "xlvaligntop" => l(-4160),
        "xlbottom" | "xlvalignbottom" => l(-4107),
        "xlcolorindexnone" | "xlnone" | "xlunderlinestylenone" => l(-4142),
        "xlunderlinestylesingle" => l(2),
        "xlunderlinestyledouble" => l(-4119),
        "xlcalculationautomatic" => l(-4105),
        "xlcalculationmanual" => l(-4135),
        "xlcalculationsemiautomatic" => l(2),
        "xlvalues" | "xlpastevalues" => l(-4163),
        "xlformulas" | "xlpasteformulas" => l(-4123),
        "xlwhole" => l(1),
        "xlpart" => l(2),
        "xlcolorindexautomatic" | "xlautomatic" => l(-4105),
        // XlDVType, XlDVAlertStyle and XlFormatConditionOperator
        "xlconditionvaluenumber" | "xltop10top" | "xlaboveaverage" | "xlunique" | "xldatabarfillsolid" => l(0),
        "xlconditionvaluelowestvalue" | "xltop10bottom" | "xlbelowaverage" | "xlduplicate" | "xldatabarfillgradient" => l(1),
        "xlconditionvaluehighestvalue" | "xlequalaboveaverage" => l(2),
        "xlconditionvaluepercent" | "xlequalbelowaverage" => l(3),
        "xlconditionvalueformula" | "xlabovestddev" => l(4),
        "xlconditionvaluepercentile" | "xlbelowstddev" | "xltop10" => l(5),
        "xlcolorscale" => l(3),
        "xldatabar" => l(4),
        "xliconsets" => l(6),
        "xluniquevalues" => l(8),
        "msoshaperectangle" | "msotextorientationhorizontal" => l(1),
        "msoshaperoundedrectangle" => l(5),
        "msoshapeoval" => l(9),
        "msoshapeisoscelestriangle" => l(7),
        "msotrue" => l(-1),
        "msofalse" => l(0),
        "xlcellvalue" => l(1),
        "xlexpression" => l(2),
        "xlvalidateinputonly" => l(0),
        "xlvalidatewholenumber" | "xlvalidalertstop" | "xlbetween" => l(1),
        "xlvalidatedecimal" | "xlvalidalertwarning" | "xlnotbetween" => l(2),
        "xlvalidatelist" | "xlvalidalertinformation" | "xlequal" => l(3),
        "xlvalidatedate" | "xlnotequal" => l(4),
        "xlvalidatetime" | "xlgreater" => l(5),
        "xlvalidatetextlength" | "xlless" => l(6),
        "xlvalidatecustom" | "xlgreaterequal" => l(7),
        "xllessequal" => l(8),
        // PivotTable constants (XlPivotTableSourceType, XlPivotFieldOrientation, XlConsolidationFunction,
        // XlLayoutRowType, XlPivotFieldCalculation, XlPivotTableVersionList).
        "xldatabase" => l(1),
        "xlexternal" => l(2),
        "xlconsolidation" => l(3),
        "xlscenario" => l(4),
        "xlpivottable" => l(-4148),
        "xlhidden" => l(0),
        "xlrowfield" => l(1),
        "xlcolumnfield" => l(2),
        "xlpagefield" => l(3),
        "xldatafield" => l(4),
        "xlsum" => l(-4157),
        "xlcount" => l(-4112),
        "xlaverage" => l(-4106),
        "xlmax" => l(-4136),
        "xlmin" => l(-4139),
        "xlproduct" => l(-4149),
        "xlcountnums" => l(-4113),
        "xlstdev" => l(-4155),
        "xlstdevp" => l(-4156),
        "xlvar" => l(-4164),
        "xlvarp" => l(-4165),
        "xlunknown" => l(1000),
        "xlcompactrow" => l(0),
        "xltabularrow" => l(1),
        "xloutlinerow" => l(2),
        "xlnoadditionalcalculation" => l(-4143),
        "xlrunningtotal" => l(5),
        "xlpercentofrow" => l(6),
        "xlpercentofcolumn" => l(7),
        "xlpercentoftotal" => l(8),
        "xlranklargesttosmallest" | "xlrankdecending" => l(15),
        "xlmanual" => l(-4135),
        "xldonotrepeatlabels" => l(1),
        "xlrepeatlabels" => l(2),
        "xlpivottableversion2000" => l(0),
        "xlpivottableversion10" => l(1),
        "xlpivottableversion12" => l(3),
        "xlpivottableversion14" => l(4),
        "xlpivottableversion15" => l(5),
        _ => None,
    }
}

fn arg(args: &[Value], i: usize) -> Option<&Value> {
    args.get(i).filter(|v| !matches!(v, Value::Missing))
}

fn need(args: &[Value], i: usize) -> R<&Value> {
    arg(args, i).ok_or(VbaError::new(449))
}

fn s(args: &[Value], i: usize) -> R<String> {
    need(args, i)?.to_str()
}

fn n(args: &[Value], i: usize) -> R<f64> {
    need(args, i)?.to_f64()
}

fn count(args: &[Value], i: usize) -> R<usize> {
    let v = need(args, i)?.to_i64()?;
    usize::try_from(v).map_err(|_| VbaError::new(5))
}

/// Days since 1899-12-30 for a civil date.
pub fn date_serial(y: i64, m: i64, d: i64) -> f64 {
    // Months beyond 12 or below 1 roll the year, as DateSerial does.
    let total = y * 12 + (m - 1);
    let (y, m) = (total.div_euclid(12), total.rem_euclid(12) + 1);
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468 + (d - 1) + 1;
    // 1970-01-01 is serial 25569.
    (days + 25_568) as f64
}

/// (year, month, day) of a serial date.
pub fn civil(serial: f64) -> (i64, i64, i64) {
    let z = serial.floor() as i64 - 25_569 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    (y, m, d)
}

fn local_now() -> chrono::NaiveDateTime {
    chrono::Local::now().naive_local()
}

#[cfg(all(test, unix))]
fn local_at(utc: chrono::DateTime<chrono::Utc>) -> chrono::NaiveDateTime {
    utc.with_timezone(&chrono::Local).naive_local()
}

fn date_serial_from_local(dt: chrono::NaiveDateTime) -> f64 {
    super::dates::epoch().map(|epoch| dt.date().signed_duration_since(epoch).num_days() as f64).unwrap_or(0.0)
}

fn timer_from_local(dt: chrono::NaiveDateTime) -> f64 {
    use chrono::Timelike;
    // Clamp leap-second nanoseconds into [0, 999_999_999] so Timer stays in [0, 86_400).
    let nanos = dt.nanosecond().min(999_999_999);
    f64::from(dt.num_seconds_from_midnight()) + f64::from(nanos) / 1e9
}

fn time_serial_from_local(dt: chrono::NaiveDateTime) -> f64 {
    timer_from_local(dt) / 86_400.0
}

fn serial_from_local(dt: chrono::NaiveDateTime) -> f64 {
    let day = date_serial_from_local(dt);
    let fraction = time_serial_from_local(dt);
    if day < 0.0 { day - fraction } else { day + fraction }
}

pub(super) fn timer_seconds() -> f64 {
    timer_from_local(local_now())
}

fn now() -> f64 {
    serial_from_local(local_now())
}

fn array_of(items: Vec<Value>, lo: i64) -> Value {
    Value::Array(Rc::new(RefCell::new(Array::from_vec(items, lo))))
}

fn numeric_prefix(args: &[Value]) -> R<Value> {
    let st = s(args, 0)?;
    let t: String = st.chars().filter(|c| !c.is_whitespace()).collect();
    let mut end = 0;
    let mut seen_dot = false;
    for (k, c) in t.char_indices() {
        if c.is_ascii_digit() || (k == 0 && (c == '-' || c == '+')) || (c == '.' && !seen_dot) {
            seen_dot |= c == '.';
            end = k + c.len_utf8();
        } else {
            break;
        }
    }
    Ok(Value::Double(
        t.get(..end)
            .and_then(|x| x.parse::<f64>().ok())
            .or_else(|| if t.starts_with("&H") || t.starts_with("&h") { parse_number(&t) } else { None })
            .unwrap_or(0.0),
    ))
}

fn value_length(name: &str, value: &Value) -> R<Value> {
    Ok(match value {
        Value::Null => Value::Null,
        Value::Str(text) => Value::Long((text.byte_len() / if name.eq_ignore_ascii_case("lenb") { 1 } else { 2 }) as i32),
        Value::Single(_) => Value::Long(4),
        Value::Byte(_) => Value::Long(1),
        Value::Currency(_) | Value::LongLong(_) => Value::Long(8),
        Value::Decimal(d) => Value::Long((d.normalize().to_string().len() * if name.eq_ignore_ascii_case("lenb") { 2 } else { 1 }) as i32),
        v => Value::Long((v.to_str()?.encode_utf16().count() * if name.eq_ignore_ascii_case("lenb") { 2 } else { 1 }) as i32),
    })
}

fn round_value(args: &[Value]) -> R<Value> {
    let d = arg(args, 1).map(Value::to_i64).transpose()?.unwrap_or(0);
    if !(0..=28).contains(&d) {
        return Err(VbaError::new(5));
    }
    Ok(if let Value::Currency(c) = need(args, 0)? {
        Value::Currency(c.round(d as u32)?)
    } else if let Value::Decimal(n) = need(args, 0)? {
        Value::Decimal(super::decimal::round(*n, d as u32))
    } else if let Value::Single(n) = need(args, 0)? {
        let factor = 10f64.powi(d as i32);
        Value::Single(if n.fract() == 0.0 { *n } else { super::single::from_f64(round_half_even(f64::from(*n) * factor) / factor)? })
    } else if let Value::LongLong(n) = need(args, 0)? {
        Value::LongLong(*n)
    } else {
        let x = n(args, 0)?;
        let f = 10f64.powi(d as i32);
        Value::Double(round_half_even(x * f) / f)
    })
}

/// A pure built-in function, or `None` when there is none by that name. `base` is the module's
/// `Option Base`, `text` its `Option Compare Text`.
pub fn call(name: &str, args: &[Value], base: i64, text: bool, rnd: &mut u64) -> Option<R<Value>> {
    // Only explicit conversion intrinsics may unwrap an Error code.
    if let [Value::Error(code)] = args {
        if name.eq_ignore_ascii_case("cstr") {
            return Some(Ok(Value::str(format!("Error {code}"))));
        }
        if matches!(name.to_ascii_lowercase().as_str(), "cint" | "clng" | "cbyte" | "cdbl" | "csng" | "cdec" | "clnglng" | "clngptr" | "ccur" | "cbool") {
            return call(name, &[Value::Long(i32::from(*code))], base, text, rnd);
        }
    }
    if let Some(result) = super::code_units::call(name, args, text) {
        return Some(result);
    }
    if let Some(result) = super::strings::call(name, args, text) {
        return Some(result);
    }
    if name.eq_ignore_ascii_case("strconv") {
        return Some(super::strconv::convert(args));
    }
    if let Some(result) = super::dates::call(name, args) {
        return Some(result);
    }
    if let Some(result) = super::financial::call(name, args) {
        return Some(result);
    }
    if let Some(result) = super::standard::call(name, args) {
        return Some(result);
    }
    if let Some(result) = super::random::call(name, args, rnd) {
        return Some(result);
    }
    let r = (|| -> R<Option<Value>> {
        Ok(Some(match name.to_ascii_lowercase().as_str() {
            "len" | "lenb" => value_length(name, need(args, 0)?)?,
            "trim" | "trim$" => Value::str(s(args, 0)?.trim_matches(' ')),
            "ltrim" | "ltrim$" => Value::str(s(args, 0)?.trim_start_matches(' ')),
            "rtrim" | "rtrim$" => Value::str(s(args, 0)?.trim_end_matches(' ')),
            "ucase" | "ucase$" => Value::str(s(args, 0)?.to_uppercase()),
            "lcase" | "lcase$" => Value::str(s(args, 0)?.to_lowercase()),
            "strreverse" => Value::str(s(args, 0)?.chars().rev().collect::<String>()),
            "space" | "space$" => Value::str(" ".repeat(count(args, 0)?.min(1 << 24))),
            "string" | "string$" => {
                let k = count(args, 0)?.min(1 << 24);
                let c = match need(args, 1)? {
                    Value::Str(x) => x.chars().next().ok_or(VbaError::new(5))?,
                    v => char::from_u32(v.to_i64()? as u32).ok_or(VbaError::new(5))?,
                };
                Value::str(std::iter::repeat_n(c, k).collect::<String>())
            }
            "join" => {
                let Value::Array(a) = need(args, 0)? else { return Err(VbaError::new(13)) };
                let delim = arg(args, 1).map(Value::to_str).transpose()?.unwrap_or_else(|| " ".into());
                let parts = a.borrow().data.iter().map(Value::to_str).collect::<R<Vec<_>>>()?;
                Value::str(parts.join(&delim))
            }
            "format" | "format$" => super::format::call(args)?,
            "cstr" => match need(args, 0)? {
                v @ Value::Str(_) => v.clone(),
                v @ Value::Date(_) => Value::str(super::regional::format_date_general(v)?),
                v @ (Value::Double(_) | Value::Single(_) | Value::Currency(_) | Value::Decimal(_)) if super::regional::brazil() => {
                    Value::str(v.to_str()?.replace('.', ","))
                }
                v => Value::str(v.to_str()?),
            },
            "cint" | "\0integer" => Value::Int(need(args, 0)?.to_i16()?),
            "clng" | "\0long" => Value::Long(need(args, 0)?.to_i32()?),
            "cbyte" => Value::Byte(need(args, 0)?.to_byte()?),
            "cdbl" => Value::Double(n(args, 0)?),
            "csng" => Value::Single(need(args, 0)?.to_single()?),
            "cdec" => Value::Decimal(need(args, 0)?.to_decimal()?),
            "clnglng" | "clngptr" => {
                if name.eq_ignore_ascii_case("clngptr") && usize::BITS == 32 {
                    Value::Long(need(args, 0)?.to_i32()?)
                } else if usize::BITS == 64 {
                    Value::LongLong(need(args, 0)?.to_wide()?)
                } else {
                    return Err(VbaError::with(5, "CLngLng requires a 64-bit VBA host"));
                }
            }
            "ccur" => Value::Currency(need(args, 0)?.to_currency()?),
            "cbool" => Value::Bool(need(args, 0)?.to_bool()?),
            "cvar" => need(args, 0)?.clone(),
            "formatnumber" => super::regional::number(args, false, false)?,
            "formatcurrency" => super::regional::number(args, true, false)?,
            "formatpercent" => super::regional::number(args, false, true)?,
            "formatdatetime" => super::regional::date_time(args)?,
            "cdate" => super::dates::convert(need(args, 0)?)?,
            "datevalue" | "timevalue" => {
                let Value::Date(d) = super::dates::convert(need(args, 0)?)? else { return Err(VbaError::new(13)) };
                Value::Date(if name.eq_ignore_ascii_case("datevalue") { d.trunc() } else { d.fract().abs() })
            }
            "val" => numeric_prefix(args)?,
            "isnumeric" => Value::Bool(match need(args, 0)? {
                Value::Str(st) => parse_number(st).is_some(),
                Value::Date(_) => false,
                v => v.is_numeric(),
            }),
            "isempty" => Value::Bool(matches!(need(args, 0)?, Value::Empty)),
            "isnull" => Value::Bool(matches!(need(args, 0)?, Value::Null)),
            "isarray" => Value::Bool(matches!(need(args, 0)?, Value::Array(_))),
            "isobject" => Value::Bool(matches!(need(args, 0)?, Value::Object(_) | Value::Nothing)),
            "ismissing" => Value::Bool(matches!(args.first(), Some(Value::Missing) | None)),
            "isdate" => Value::Bool(match need(args, 0)? {
                Value::Date(_) => true,
                Value::Str(st) => super::dates::text_date(st).is_ok(),
                _ => false,
            }),
            "iserror" => {
                if args.len() > 1 {
                    return Err(VbaError::new(450));
                }
                Value::Bool(matches!(need(args, 0)?, Value::Error(_)))
            }
            "cverr" => {
                if args.len() > 1 {
                    return Err(VbaError::new(450));
                }
                match need(args, 0)? {
                    v @ Value::Error(_) => v.clone(),
                    v => Value::Error(u16::try_from(v.to_i32()?).map_err(|_| VbaError::new(5))?),
                }
            }
            "str" | "str$" => {
                let x = n(args, 0)?;
                let t = format_number(x);
                Value::str(if x >= 0.0 { format!(" {t}") } else { t })
            }
            "chr" | "chr$" => {
                let c = need(args, 0)?.to_i64()?;
                let c = (0..=255).contains(&c).then(|| super::super::ovba::codepage::decode(&[c as u8], 1252).chars().next()).flatten();
                Value::str(c.ok_or(VbaError::new(5))?.to_string())
            }
            "asc" => {
                let st = s(args, 0)?;
                let c = st.chars().next().ok_or(VbaError::new(5))?;
                let code = super::super::ovba::codepage::encode(&c.to_string(), 1252).first().copied().map(i32::from).unwrap_or(63);
                Value::Int(code as i16)
            }
            "abs" => match need(args, 0)? {
                Value::Single(n) => Value::Single(super::single::finite(n.abs())?),
                Value::Currency(c) => Value::Currency(c.abs()?),
                Value::Decimal(d) => Value::Decimal(d.abs()),
                Value::LongLong(n) => Value::LongLong(n.checked_abs().ok_or(VbaError::new(6))?),
                v @ Value::Byte(_) => v.clone(),
                Value::Int(i) => i.checked_abs().map(Value::Int).unwrap_or(Value::Long(32768)),
                Value::Long(i) => Value::Long(i.checked_abs().ok_or(VbaError::new(6))?),
                v => Value::Double(v.to_f64()?.abs()),
            },
            "int" => match need(args, 0)? {
                Value::Single(n) => Value::Single(super::single::finite(n.floor())?),
                Value::Currency(c) => Value::Currency(c.integral(true)?),
                Value::Decimal(d) => Value::Decimal(d.floor()),
                v @ (Value::Byte(_) | Value::Int(_) | Value::Long(_) | Value::LongLong(_)) => v.clone(),
                v => Value::Double(v.to_f64()?.floor()),
            },
            "fix" => match need(args, 0)? {
                Value::Single(n) => Value::Single(super::single::finite(n.trunc())?),
                Value::Currency(c) => Value::Currency(c.integral(false)?),
                Value::Decimal(d) => Value::Decimal(d.trunc()),
                v @ (Value::Byte(_) | Value::Int(_) | Value::Long(_) | Value::LongLong(_)) => v.clone(),
                v => Value::Double(v.to_f64()?.trunc()),
            },
            "round" => round_value(args)?,
            "sqr" => {
                let x = n(args, 0)?;
                if x < 0.0 {
                    return Err(VbaError::new(5));
                }
                Value::Double(x.sqrt())
            }
            "sgn" => Value::Int(match n(args, 0)? {
                x if x > 0.0 => 1,
                x if x < 0.0 => -1,
                _ => 0,
            }),
            "exp" => Value::Double(n(args, 0)?.exp()),
            "log" => {
                let x = n(args, 0)?;
                if x <= 0.0 {
                    return Err(VbaError::new(5));
                }
                Value::Double(x.ln())
            }
            "sin" => Value::Double(n(args, 0)?.sin()),
            "cos" => Value::Double(n(args, 0)?.cos()),
            "tan" => Value::Double(n(args, 0)?.tan()),
            "atn" => Value::Double(n(args, 0)?.atan()),
            "hex" | "hex$" => Value::str(format!("{:X}", need(args, 0)?.to_i32()?)),
            "oct" | "oct$" => Value::str(format!("{:o}", need(args, 0)?.to_i32()?)),
            "now" => Value::Date(now()),
            "date" | "date$" => Value::Date(date_serial_from_local(local_now())),
            "time" | "time$" => Value::Date(time_serial_from_local(local_now())),
            "timer" => Value::Double(timer_seconds()),
            "year" | "month" | "day" | "hour" | "minute" | "second" => {
                use chrono::{Datelike, Timelike};
                let date = super::dates::date(need(args, 0)?)?;
                Value::Int(match name.to_ascii_lowercase().as_str() {
                    "year" => date.year() as i16,
                    "month" => date.month() as i16,
                    "day" => date.day() as i16,
                    "hour" => date.hour() as i16,
                    "minute" => date.minute() as i16,
                    _ => date.second() as i16,
                })
            }
            "dateserial" => Value::Date(date_serial(need(args, 0)?.to_i64()?, need(args, 1)?.to_i64()?, need(args, 2)?.to_i64()?)),
            "timeserial" => Value::Date((n(args, 0)? * 3600.0 + n(args, 1)? * 60.0 + n(args, 2)?) / 86_400.0),
            "ubound" | "lbound" => {
                let Value::Array(a) = need(args, 0)? else { return Err(VbaError::new(13)) };
                let dim = arg(args, 1).map(Value::to_i64).transpose()?.unwrap_or(1);
                let a = a.borrow();
                let (lo, hi) = *a.bounds.get(usize::try_from(dim - 1).map_err(|_| VbaError::new(9))?).ok_or(VbaError::new(9))?;
                Value::Long(if name.eq_ignore_ascii_case("ubound") { hi } else { lo } as i32)
            }
            "array" => array_of(args.to_vec(), base),
            "iif" => {
                if need(args, 0)?.to_bool()? {
                    need(args, 1)?.clone()
                } else {
                    need(args, 2)?.clone()
                }
            }
            "choose" => {
                let k = need(args, 0)?.to_i64()?;
                usize::try_from(k).ok().and_then(|k| args.get(k)).cloned().unwrap_or(Value::Null)
            }
            "typename" => Value::str(need(args, 0)?.type_name()),
            "vartype" => Value::Int(match need(args, 0)? {
                Value::Empty | Value::Missing => 0,
                Value::Null => 1,
                Value::Error(_) => 10,
                Value::Byte(_) => 17,
                Value::Int(_) => 2,
                Value::Long(_) => 3,
                Value::LongLong(_) => 20,
                Value::Decimal(_) => 14,
                Value::Single(_) => 4,
                Value::Double(_) => 5,
                Value::Currency(_) => 6,
                Value::Date(_) => 7,
                Value::Str(_) => 8,
                Value::Object(_) | Value::Nothing => 9,
                Value::Bool(_) => 11,
                Value::Array(a) if a.borrow().is_byte_array() => 8192 + 17,
                Value::Array(a) if a.borrow().element.as_deref().is_some_and(|t| t.eq_ignore_ascii_case("String")) => 8192 + 8,
                Value::Array(_) => 8204,
                Value::Record(_) => return Err(VbaError::with(13, "VarType cannot accept this user-defined value")),
            }),
            "strcomp" => {
                let insensitive = match arg(args, 2) {
                    Some(c) => c.to_i32()? == 1,
                    None => text,
                };
                Value::Int(match ops::str_cmp(&s(args, 0)?, &s(args, 1)?, insensitive) {
                    std::cmp::Ordering::Less => -1,
                    std::cmp::Ordering::Equal => 0,
                    std::cmp::Ordering::Greater => 1,
                })
            }
            "qbcolor" => {
                if args.len() > 1 {
                    return Err(VbaError::new(450));
                }
                const COLORS: [i32; 16] = [
                    0, 0x800000, 0x008000, 0x808000, 0x000080, 0x800080, 0x008080, 0xc0c0c0, 0x808080, 0xff0000, 0x00ff00, 0xffff00, 0x0000ff, 0xff00ff,
                    0x00ffff, 0xffffff,
                ];
                let i = need(args, 0)?.to_i32()?;
                Value::Long(*usize::try_from(i).ok().and_then(|i| COLORS.get(i)).ok_or(VbaError::new(5))?)
            }
            "rgb" => {
                let c = |i: usize| -> R<i32> { Ok(need(args, i)?.to_i32()?.clamp(0, 255)) };
                Value::Long(c(0)? + c(1)? * 256 + c(2)? * 65_536)
            }
            "environ" | "environ$" => Value::str(""),
            "nz" => need(args, 0)?.clone(),
            "createobject" | "getobject" => return Err(VbaError::with(429, "ActiveX component can't create object (COM isn't available to macros)")),
            "shell" => return Err(VbaError::with(5, "Shell isn't available to macros")),
            "inputbox" => return Err(VbaError::with(5, "InputBox isn't supported yet")),
            _ => return Ok(None),
        }))
    })();
    r.transpose()
}

/// The value `n` as an integer-typed value when it is one (for `UBound` and friends' callers).
pub fn int(n: i64) -> Value {
    int_value(n as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(name: &str, args: &[Value]) -> Value {
        let mut seed = 1;
        call(name, args, 0, false, &mut seed).unwrap().unwrap()
    }

    #[test]
    fn strings() {
        let st = |x: &str| Value::str(x);
        assert_eq!(c("Left", &[st("Hello"), Value::Int(2)]), st("He"));
        assert_eq!(c("Right", &[st("Hello"), Value::Int(9)]), st("Hello"));
        assert_eq!(c("Mid", &[st("Hello"), Value::Int(2), Value::Int(3)]), st("ell"));
        assert_eq!(c("InStr", &[st("Hello"), st("l")]), Value::Long(3));
        assert_eq!(c("InStr", &[Value::Int(4), st("Hello"), st("l")]), Value::Long(4));
        assert_eq!(c("InStr", &[st("Hello"), st("z")]), Value::Long(0));
        assert_eq!(c("Replace", &[st("a-b-c"), st("-"), st("+")]), st("a+b+c"));
        assert_eq!(c("Trim", &[st("  x  ")]), st("x"));
        assert_eq!(c("Join", &[c("Split", &[st("a,b,c"), st(",")]), st(";")]), st("a;b;c"));
        assert_eq!(c("Format", &[Value::Double(1234.567), st("#,##0.00")]), st("1,234.57"));
        assert_eq!(c("Format", &[Value::Double(0.256), st("0.0%")]), st("25.6%"));
        assert_eq!(c("Format", &[Value::Double(5.0), st("000")]), st("005"));
        assert_eq!(c("Val", &[st(" 12 abc")]), Value::Double(12.0));
        assert_eq!(c("Str", &[Value::Int(5)]), st(" 5"));
        assert_eq!(c("Chr", &[Value::Int(65)]), st("A"));
        assert_eq!(c("Asc", &[st("€")]), Value::Int(128));
        assert_eq!(c("UCase", &[st("straße")]), st("STRASSE"));
    }

    #[test]
    fn numbers_and_dates() {
        assert_eq!(c("Round", &[Value::Double(2.5)]), Value::Double(2.0));
        assert_eq!(c("Round", &[Value::Double(1.2345), Value::Int(2)]), Value::Double(1.23));
        assert_eq!(c("Int", &[Value::Double(-2.5)]), Value::Double(-3.0));
        assert_eq!(c("Fix", &[Value::Double(-2.5)]), Value::Double(-2.0));
        assert_eq!(c("RGB", &[Value::Int(255), Value::Int(0), Value::Int(0)]), Value::Long(255));
        assert_eq!(date_serial(2026, 10, 14), 46309.0);
        assert_eq!(date_serial(1900, 1, 1), 2.0);
        assert_eq!(civil(46309.0), (2026, 10, 14));
        assert_eq!(c("Year", &[Value::Date(46309.0)]), Value::Int(2026));
        assert_eq!(c("CDate", &[Value::str("2026-10-14")]), Value::Date(46309.0));
        assert_eq!(c("IsNumeric", &[Value::str("3.5")]), Value::Bool(true));
        assert_eq!(c("IsNumeric", &[Value::str("x")]), Value::Bool(false));
        let mut seed = 1;
        assert!(call("Sqr", &[Value::Int(-1)], 0, false, &mut seed).unwrap().is_err());
        assert!(call("NoSuchFunction", &[], 0, false, &mut seed).is_none());
        assert_eq!(constant("vbCrLf"), Some(Value::str("\r\n")));
        assert_eq!(constant("xlUp"), Some(Value::Long(-4162)));
    }

    #[test]
    fn cstr_formats_dates_in_active_locale() {
        let d = Value::Date(date_serial(2026, 12, 31));
        let t = Value::Date((17.0 * 3600.0 + 8.0 * 60.0 + 9.0) / 86_400.0);
        let dt = Value::Date(date_serial(2026, 4, 3) + (17.0 * 3600.0 + 8.0 * 60.0 + 9.0) / 86_400.0);
        let midnight = Value::Date(0.0);
        if super::super::regional::brazil() {
            assert_eq!(c("CStr", std::slice::from_ref(&d)), Value::str("31/12/2026"));
            assert_eq!(c("CStr", std::slice::from_ref(&t)), Value::str("17:08:09"));
            assert_eq!(c("CStr", std::slice::from_ref(&dt)), Value::str("03/04/2026 17:08:09"));
            assert_eq!(c("CStr", std::slice::from_ref(&midnight)), Value::str("00:00:00"));
            assert_eq!(d.to_str().unwrap(), "31/12/2026");
        } else {
            assert_eq!(c("CStr", std::slice::from_ref(&d)), Value::str("12/31/2026"));
            assert_eq!(c("CStr", std::slice::from_ref(&t)), Value::str("5:08:09 PM"));
            assert_eq!(c("CStr", std::slice::from_ref(&dt)), Value::str("4/3/2026 5:08:09 PM"));
            assert_eq!(c("CStr", std::slice::from_ref(&midnight)), Value::str("12:00:00 AM"));
            assert_eq!(d.to_str().unwrap(), "12/31/2026");
        }
    }

    #[test]
    fn local_civil_helpers_preserve_timer_precision_and_bounds() {
        let dt = chrono::NaiveDate::from_ymd_opt(2026, 12, 20).unwrap().and_hms_micro_opt(22, 30, 0, 123_456).unwrap();
        assert_eq!(date_serial_from_local(dt), date_serial(2026, 12, 20));
        assert!((timer_from_local(dt) - 81_000.123_456).abs() < 1e-6);
        assert!((time_serial_from_local(dt) - 81_000.123_456 / 86_400.0).abs() < 1e-12);
        assert!((serial_from_local(dt) - (date_serial(2026, 12, 20) + 81_000.123_456 / 86_400.0)).abs() < 1e-10);
        // Leap-second nanosecond value must stay strictly below 86_400.0.
        let leap = chrono::NaiveDate::from_ymd_opt(2026, 12, 31).unwrap().and_hms_nano_opt(23, 59, 59, 1_500_000_000).unwrap();
        let leap_timer = timer_from_local(leap);
        assert!((0.0..86_400.0).contains(&leap_timer), "leap timer out of bounds: {leap_timer}");
    }

    #[cfg(unix)]
    #[test]
    fn controlled_instant_respects_timezone_dst_day_rollover_and_independent_locale() {
        if let Ok(case) = std::env::var("CRAFT_VBA_TZ_CONTROLLED_CASE") {
            let utc_dec = chrono::DateTime::parse_from_rfc3339("2026-12-21T01:30:00.250Z").unwrap().with_timezone(&chrono::Utc);
            let utc_jul = chrono::DateTime::parse_from_rfc3339("2026-07-15T01:30:00.125Z").unwrap().with_timezone(&chrono::Utc);
            let dst_before = chrono::DateTime::parse_from_rfc3339("2026-03-08T06:59:59Z").unwrap().with_timezone(&chrono::Utc);
            let dst_after = chrono::DateTime::parse_from_rfc3339("2026-03-08T07:00:00Z").unwrap().with_timezone(&chrono::Utc);
            let fall_edt = chrono::DateTime::parse_from_rfc3339("2026-11-01T05:30:00Z").unwrap().with_timezone(&chrono::Utc);
            let fall_est = chrono::DateTime::parse_from_rfc3339("2026-11-01T06:30:00Z").unwrap().with_timezone(&chrono::Utc);
            match case.as_str() {
                "recife_pt" => {
                    let local = local_at(utc_dec);
                    assert_eq!(local.format("%Y-%m-%d %H:%M:%S%.3f").to_string(), "2026-12-20 22:30:00.250");
                    assert_eq!(date_serial_from_local(local), date_serial(2026, 12, 20));
                    assert!((timer_from_local(local) - 81_000.25).abs() < 1e-6);
                    assert_eq!(c("CStr", &[Value::Date(serial_from_local(local))]), Value::str("20/12/2026 22:30:00"));
                    assert_eq!(c("CStr", &[Value::Date(date_serial_from_local(local))]), Value::str("20/12/2026"));
                    assert_eq!(c("CStr", &[Value::Date(time_serial_from_local(local))]), Value::str("22:30:00"));
                }
                "recife_en" => {
                    let local = local_at(utc_dec);
                    assert_eq!(local.format("%Y-%m-%d %H:%M:%S%.3f").to_string(), "2026-12-20 22:30:00.250");
                    assert_eq!(date_serial_from_local(local), date_serial(2026, 12, 20));
                    assert!((timer_from_local(local) - 81_000.25).abs() < 1e-6);
                    assert_eq!(c("CStr", &[Value::Date(serial_from_local(local))]), Value::str("12/20/2026 10:30:00 PM"));
                    assert_eq!(c("CStr", &[Value::Date(date_serial_from_local(local))]), Value::str("12/20/2026"));
                    assert_eq!(c("CStr", &[Value::Date(time_serial_from_local(local))]), Value::str("10:30:00 PM"));
                }
                "utc_pt" => {
                    let local = local_at(utc_dec);
                    assert_eq!(local.format("%Y-%m-%d %H:%M:%S%.3f").to_string(), "2026-12-21 01:30:00.250");
                    assert_eq!(date_serial_from_local(local), date_serial(2026, 12, 21));
                    assert!((timer_from_local(local) - 5_400.25).abs() < 1e-6);
                    assert_eq!(c("CStr", &[Value::Date(serial_from_local(local))]), Value::str("21/12/2026 01:30:00"));
                }
                "ny_dst_en" => {
                    // Winter EST (UTC-5): 2026-12-21 01:30 UTC -> 2026-12-20 20:30 EST.
                    let winter = local_at(utc_dec);
                    assert_eq!(winter.format("%Y-%m-%d %H:%M:%S%.3f").to_string(), "2026-12-20 20:30:00.250");
                    assert!((timer_from_local(winter) - 73_800.25).abs() < 1e-6);
                    // Summer EDT (UTC-4): 2026-07-15 01:30 UTC -> 2026-07-14 21:30 EDT.
                    let summer = local_at(utc_jul);
                    assert_eq!(summer.format("%Y-%m-%d %H:%M:%S%.3f").to_string(), "2026-07-14 21:30:00.125");
                    assert!((timer_from_local(summer) - 77_400.125).abs() < 1e-6);
                    // Spring-forward gap: 01:59:59 EST -> 03:00:00 EDT.
                    assert_eq!(local_at(dst_before).format("%Y-%m-%d %H:%M:%S").to_string(), "2026-03-08 01:59:59");
                    assert_eq!(local_at(dst_after).format("%Y-%m-%d %H:%M:%S").to_string(), "2026-03-08 03:00:00");
                    // Fall-back overlap: both 05:30 UTC (EDT) and 06:30 UTC (EST) map to 01:30 local.
                    assert_eq!(local_at(fall_edt).format("%Y-%m-%d %H:%M:%S").to_string(), "2026-11-01 01:30:00");
                    assert_eq!(local_at(fall_est).format("%Y-%m-%d %H:%M:%S").to_string(), "2026-11-01 01:30:00");
                }
                other => panic!("unexpected case: {other}"),
            }
            return;
        }
        let exe = std::env::current_exe().unwrap();
        for (case, tz, locale) in [
            ("recife_pt", "America/Recife", "pt-BR"),
            ("recife_en", "America/Recife", "en-US"),
            ("utc_pt", "UTC", "pt-BR"),
            ("ny_dst_en", "America/New_York", "en-US"),
        ] {
            let out = std::process::Command::new(&exe)
                .args(["--exact", "vba::builtins::tests::controlled_instant_respects_timezone_dst_day_rollover_and_independent_locale", "--nocapture"])
                .env("CRAFT_VBA_TZ_CONTROLLED_CASE", case)
                .env("TZ", tz)
                .env("GRIDCRAFT_VBA_LOCALE", locale)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "controlled timezone case {case} ({tz}, {locale}) failed:\nstdout: {}\nstderr: {}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }
}
