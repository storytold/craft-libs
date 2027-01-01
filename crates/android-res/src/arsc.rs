//! Android compiled resource tables (`resources.arsc`): the global string pool, packages, type
//! and key string pools, type specs, and typed entries per configuration (locale, density,
//! orientation, SDK level…). Simple and complex (bag) entries, sparse and 16-bit offset tables.

use crate::Error;
use crate::axml::{
    MAX_RETAINED_VALUE_BYTES, NameBudget, PoolBudget, ResValue, StringPool, ValueBudget, chunk, push_warning, report_partial_string_pool,
    warning_name,
};
use crate::bytes::Reader;
use crate::visits::CountedName;
use serde::Serialize;
use std::borrow::Cow;
use std::collections::HashMap;

const RES_TABLE: u16 = 0x0002;
const RES_PACKAGE: u16 = 0x0200;
const RES_TYPE: u16 = 0x0201;
const RES_TYPE_SPEC: u16 = 0x0202;
const RES_LIBRARY: u16 = 0x0203;
const NO_ENTRY: u32 = 0xffff_ffff;
const MAX_PACKAGES: usize = 64;
const MAX_BAG: usize = 4096;
/// Budget for the names copied into types and entries: package, type and key names,
/// configurations and locales. It leaves 134 bytes for each of the default 2,000,000 entries.
const MAX_RETAINED_NAME_BYTES: usize = 256 << 20;
/// Budget for the items of all bags, without their values, which the value budget covers.
const MAX_RETAINED_BAG_BYTES: usize = 256 << 20;
/// Bytes one bag item keeps apart from its value: the item and its name, `@0x` and 8 digits.
const BAG_ITEM_BYTES: usize = size_of::<BagItem>() + 11;
/// Most configurations listed for one type.
const MAX_CONFIGS: usize = 4096;

/// Limits for one table.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Most entries decoded across all types and configurations.
    pub max_entries: usize,
    /// Most bytes retained in formatted simple-entry and bag values.
    pub max_value_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { max_entries: 2_000_000, max_value_bytes: MAX_RETAINED_VALUE_BYTES }
    }
}

const VALUE_BUDGET_WARNING: &str = "resource value budget reached; remaining values were omitted";
const NAME_BUDGET_WARNING: &str = "resource name budget reached; types, configurations and entries whose names do not fit were omitted";
const BAG_BUDGET_WARNING: &str = "resource bag budget reached; remaining bag items were omitted";
const CONFIG_LIMIT_WARNING: &str = "too many configurations for one resource type; the rest were left out of its list";

/// What is left of each budget while a table is decoded. Many slots can point at one entry, and
/// every entry copies its names, so the copies can take far more memory than the file does.
struct Budgets {
    values: ValueBudget,
    names: NameBudget,
    names_warned: bool,
    bag_items: usize,
    bags_warned: bool,
    configs_warned: bool,
    pools: PoolBudget,
}

impl Budgets {
    fn new(max_value_bytes: usize, max_name_bytes: usize, max_bag_bytes: usize) -> Self {
        Budgets {
            values: ValueBudget::new(max_value_bytes),
            names: NameBudget::new(max_name_bytes),
            names_warned: false,
            bag_items: max_bag_bytes / BAG_ITEM_BYTES,
            bags_warned: false,
            configs_warned: false,
            // Set from the size of the table once its header is read.
            pools: PoolBudget::new(0),
        }
    }

    /// Report once that a type, a configuration or an entry was left out because its names do not fit.
    fn names_spent(&mut self, table: &mut Table) {
        table.truncated = true;
        if !self.names_warned {
            self.names_warned = true;
            table.warnings.push(NAME_BUDGET_WARNING.into());
        }
    }

    /// Report once that a configuration was left out because its type lists [`MAX_CONFIGS`] already.
    fn configs_full(&mut self, table: &mut Table) {
        table.truncated = true;
        if !self.configs_warned {
            self.configs_warned = true;
            table.warnings.push(CONFIG_LIMIT_WARNING.into());
        }
    }

    /// How many of `wanted` bag items may be kept.
    fn take_bag_items(&mut self, wanted: usize, table: &mut Table) -> usize {
        let kept = wanted.min(self.bag_items);
        self.bag_items -= kept;
        if kept < wanted {
            table.truncated = true;
            if !self.bags_warned {
                self.bags_warned = true;
                table.warnings.push(BAG_BUDGET_WARNING.into());
            }
        }
        kept
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TypeInfo {
    pub id: u8,
    pub name: String,
    pub entry_count: u32,
    /// Configuration qualifiers that have values for this type ("default" for none).
    pub configs: Vec<String>,
}

/// The configurations of one type, each with its place in the order they were first seen.
#[derive(Default)]
struct Configs(HashMap<CountedName, usize>);

impl Configs {
    /// List `config` unless the type has it already.
    fn add(&mut self, config: &CountedName, table: &mut Table, budgets: &mut Budgets) {
        if self.0.contains_key(config) {
            return;
        }
        if self.0.len() >= MAX_CONFIGS {
            budgets.configs_full(table);
            return;
        }
        match budgets.names.copy(&config.0) {
            Some(copy) => {
                self.0.insert(CountedName(copy), self.0.len());
            }
            None => budgets.names_spent(table),
        }
    }

    fn into_names(self) -> Vec<String> {
        let mut configs: Vec<(CountedName, usize)> = self.0.into_iter().collect();
        configs.sort_unstable_by_key(|&(_, place)| place);
        configs.into_iter().map(|(name, _)| name.0).collect()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Package {
    pub id: u32,
    pub name: String,
    pub types: Vec<TypeInfo>,
    pub keys: usize,
    /// Shared-library package references (id → name).
    pub libraries: Vec<(u32, String)>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BagItem {
    pub name: String,
    pub value: String,
    pub value_type: &'static str,
}

/// One value of one resource in one configuration.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Entry {
    /// `0xPPTTEEEE`
    pub id: String,
    pub package: String,
    #[serde(rename = "type")]
    pub type_name: String,
    pub key: String,
    /// Qualifier string, e.g. `fr`, `es-rMX`, `night-xhdpi`, or `default`. A field value Android
    /// has no name for appears as `field=value`, so such configurations stay distinguishable.
    pub config: String,
    /// Android locale as a BCP 47 tag, empty for the default locale.
    pub locale: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value_type: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub bag: Vec<BagItem>,
    #[serde(skip)]
    pub raw: Option<ResValue>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Table {
    pub packages: Vec<Package>,
    pub global_strings: usize,
    pub entries: Vec<Entry>,
    pub truncated: bool,
    pub warnings: Vec<String>,
}

fn utf16_fixed(r: &Reader<'_>, off: usize, chars: usize) -> String {
    let units: Vec<u16> = (0..chars).map_while(|i| r.u16_le(off + i * 2)).take_while(|&u| u != 0).collect();
    String::from_utf16_lossy(&units)
}

fn ascii2(b: &[u8]) -> String {
    b.iter().take_while(|&&c| c != 0).map(|&c| if c.is_ascii_graphic() { c as char } else { '?' }).collect()
}

/// A packed 2-byte language or region code (3-letter codes are packed into 15 bits).
fn unpack_code(b: &[u8], base: u8) -> String {
    let (b0, b1) = (b.first().copied().unwrap_or(0), b.get(1).copied().unwrap_or(0));
    if b0 & 0x80 != 0 {
        let first = b1 & 0x1f;
        let second = ((b1 & 0xe0) >> 5) | ((b0 & 0x03) << 3);
        let third = (b0 & 0x7c) >> 2;
        [first, second, third].iter().map(|c| (c.wrapping_add(base)) as char).collect()
    } else {
        ascii2(&[b0, b1])
    }
}

fn locale_qualifier(r: &Reader<'_>, off: usize, size: usize, get8: impl Fn(usize) -> Option<u8>) -> String {
    let lang = if size >= 12 { r.slice(off + 8, 2).map(|b| unpack_code(b, b'a')).unwrap_or_default() } else { String::new() };
    let region = if size >= 12 { r.slice(off + 10, 2).map(|b| unpack_code(b, b'0')).unwrap_or_default() } else { String::new() };
    // Extended locale fields were appended to ResTable_config. Older
    // configurations end before one or more of these fields.
    let subtag = |start: usize, len: usize| {
        if start + len <= size { r.slice(off + start, len).map(ascii2).unwrap_or_default() } else { String::new() }
    };
    let script = if get8(52).unwrap_or(0) == 0 { subtag(36, 4) } else { String::new() };
    let variant = subtag(40, 8);
    let numbering = subtag(53, 8);
    let mut locale = lang;
    if !locale.is_empty() && (!script.is_empty() || !variant.is_empty() || !numbering.is_empty()) {
        locale.insert_str(0, "b+");
        for part in [&script, &region, &variant].into_iter().filter(|p| !p.is_empty()) {
            locale.push('+');
            locale.push_str(part);
        }
        if !numbering.is_empty() {
            locale.push_str("+u+nu+");
            locale.push_str(&numbering);
        }
    } else if !locale.is_empty() && !region.is_empty() {
        locale.push_str(&format!("-r{region}"));
    }
    locale
}

/// Locale tag in BCP 47 form, as AOSP's ResTable_config::getBcp47Locale()
/// produces (e.g. `zh-Hant-TW`, `es-MX`, `zh-TW`, or a numbering extension
/// `...-u-nu-latn`). Unlike the directory qualifier this never carries the
/// `b+` prefix or `+` separators, so it can be handed to a locale
/// canonicaliser or compared against device locale tags.
fn locale_bcp47(r: &Reader<'_>, off: usize, size: usize, get8: impl Fn(usize) -> Option<u8>) -> String {
    let lang = if size >= 12 { r.slice(off + 8, 2).map(|b| unpack_code(b, b'a')).unwrap_or_default() } else { String::new() };
    let region = if size >= 12 { r.slice(off + 10, 2).map(|b| unpack_code(b, b'0')).unwrap_or_default() } else { String::new() };
    let subtag = |start: usize, len: usize| {
        if start + len <= size { r.slice(off + start, len).map(ascii2).unwrap_or_default() } else { String::new() }
    };
    let script = if get8(52).unwrap_or(0) == 0 { subtag(36, 4) } else { String::new() };
    let variant = subtag(40, 8);
    let numbering = subtag(53, 8);

    // Matches ResTable_config::getBcp47Locale: an empty language and country
    // means the "any" locale, represented by the empty string.
    if lang.is_empty() && region.is_empty() {
        return String::new();
    }

    let mut tag = lang;
    if !script.is_empty() {
        if !tag.is_empty() {
            tag.push('-');
        }
        tag.push_str(&script);
    }
    if !region.is_empty() {
        if !tag.is_empty() {
            tag.push('-');
        }
        tag.push_str(&region);
    }
    if !variant.is_empty() {
        if !tag.is_empty() {
            tag.push('-');
        }
        tag.push_str(&variant);
    }
    if !numbering.is_empty() && !tag.is_empty() {
        tag.push_str("-u-nu-");
        tag.push_str(&numbering);
    }
    tag
}

/// One packed configuration field: the qualifier Android uses for a value it names, and
/// `field=value` for any other, so configurations from tables that Android's own parser could
/// not have produced still decode to different qualifiers instead of all reading as "default".
fn push_axis(q: &mut Vec<String>, field: &str, value: u8, names: &[(u8, &str)]) {
    match names.iter().find(|(named, _)| *named == value) {
        Some((_, name)) => q.push((*name).to_owned()),
        None => {
            if value != 0 {
                q.push(format!("{field}={value}"));
            }
        }
    }
}

/// Qualifier string and locale for a `ResTable_config` at `off`.
fn config_qualifiers(r: &Reader<'_>, off: usize) -> (String, String) {
    let size = r.u32_le(off).unwrap_or(0) as usize;
    let get8 = |o: usize| if o < size { r.u8(off + o) } else { None };
    let get16 = |o: usize| if o + 1 < size { r.u16_le(off + o) } else { None };
    let mut q: Vec<String> = Vec::new();
    if let Some(mcc) = get16(4).filter(|&v| v != 0) {
        q.push(format!("mcc{mcc}"));
    }
    if let Some(mnc) = get16(6).filter(|&v| v != 0) {
        // 0 means that no MNC is set, so an MNC of zero is stored as 0xffff (`ACONFIGURATION_MNC_ZERO` in the NDK).
        q.push(format!("mnc{}", if mnc == u16::MAX { 0 } else { mnc }));
    }
    let dir_locale = locale_qualifier(r, off, size, get8);
    let bcp_locale = locale_bcp47(r, off, size, get8);
    if !dir_locale.is_empty() {
        q.push(dir_locale.clone());
    }
    if let Some(v) = get8(19) {
        push_axis(&mut q, "grammaticalInflection", v & 0x03, &[(1, "neuter"), (2, "feminine"), (3, "masculine")]);
    }
    if let Some(sl) = get8(28) {
        push_axis(&mut q, "layoutDir", sl & 0xc0, &[(0x40, "ldltr"), (0x80, "ldrtl")]);
    }
    if let Some(sw) = get16(30).filter(|&v| v != 0) {
        q.push(format!("sw{sw}dp"));
    }
    if let Some(w) = get16(32).filter(|&v| v != 0) {
        q.push(format!("w{w}dp"));
    }
    if let Some(h) = get16(34).filter(|&v| v != 0) {
        q.push(format!("h{h}dp"));
    }
    if let Some(sl) = get8(28) {
        push_axis(&mut q, "screenLayoutSize", sl & 0x0f, &[(1, "small"), (2, "normal"), (3, "large"), (4, "xlarge")]);
        push_axis(&mut q, "screenLayoutLong", sl & 0x30, &[(0x10, "notlong"), (0x20, "long")]);
    }
    if let Some(sl) = get8(48) {
        push_axis(&mut q, "screenRound", sl & 0x03, &[(1, "notround"), (2, "round")]);
    }
    if let Some(cm) = get8(49) {
        push_axis(&mut q, "wideColorGamut", cm & 0x03, &[(1, "nowidecg"), (2, "widecg")]);
        push_axis(&mut q, "hdr", cm & 0x0c, &[(4, "lowdr"), (8, "highdr")]);
    }
    if let Some(v) = get8(12) {
        push_axis(&mut q, "orientation", v, &[(1, "port"), (2, "land"), (3, "square")]);
    }
    if let Some(ui) = get8(29) {
        // Android's formatter prints this field through the screen-layout size bits, which would
        // give uiMode 8 and 9 the same qualifier; print this field's own value.
        push_axis(&mut q, "uiModeType", ui & 0x0f, &[(2, "desk"), (3, "car"), (4, "television"), (5, "appliance"), (6, "watch"), (7, "vrheadset")]);
        push_axis(&mut q, "uiModeNight", ui & 0x30, &[(0x10, "notnight"), (0x20, "night")]);
    }
    if let Some(d) = get16(14).filter(|&v| v != 0) {
        q.push(match d {
            120 => "ldpi".into(),
            160 => "mdpi".into(),
            213 => "tvdpi".into(),
            240 => "hdpi".into(),
            320 => "xhdpi".into(),
            480 => "xxhdpi".into(),
            640 => "xxxhdpi".into(),
            0xfffe => "anydpi".into(),
            0xffff => "nodpi".into(),
            d => format!("{d}dpi"),
        });
    }
    if let Some(v) = get8(13) {
        push_axis(&mut q, "touchscreen", v, &[(1, "notouch"), (2, "stylus"), (3, "finger")]);
    }
    if let Some(v) = get8(18) {
        push_axis(&mut q, "inputFlagsKeysHidden", v & 0x03, &[(1, "keysexposed"), (2, "keyshidden"), (3, "keyssoft")]);
    }
    if let Some(v) = get8(16) {
        push_axis(&mut q, "keyboard", v, &[(1, "nokeys"), (2, "qwerty"), (3, "12key")]);
    }
    if let Some(v) = get8(18) {
        push_axis(&mut q, "inputFlagsNavHidden", v & 0x0c, &[(4, "navexposed"), (8, "navhidden")]);
    }
    if let Some(v) = get8(17) {
        push_axis(&mut q, "navigation", v, &[(1, "nonav"), (2, "dpad"), (3, "trackball"), (4, "wheel")]);
    }
    if let (Some(w), Some(h)) = (get16(20), get16(22))
        && (w != 0 || h != 0)
    {
        q.push(format!("{w}x{h}"));
    }
    let sdk_version = get16(24).unwrap_or(0);
    let minor_version = get16(26).unwrap_or(0);
    // The version qualifier is keyed on the packed version word, not on
    // sdkVersion alone: AOSP prints "v%d" (sdkVersion) and, when minorVersion
    // is non-zero, appends ".%d" (minorVersion).
    if (sdk_version as u32) | ((minor_version as u32) << 16) != 0 {
        let mut v = format!("v{sdk_version}");
        if minor_version != 0 {
            v.push_str(&format!(".{minor_version}"));
        }
        q.push(v);
    }
    let s = if q.is_empty() { "default".to_string() } else { q.join("-") };
    (s, bcp_locale)
}

/// A type's configuration is part of its header, not the entry offsets or payload.
fn type_config(r: &Reader<'_>, at: usize, header_size: usize) -> Option<(String, String)> {
    let config = Reader::new(r.slice(at.checked_add(20)?, header_size.checked_sub(20)?)?);
    let size = config.u32_le(0)? as usize;
    if size < 4 || config.slice(0, size).is_none() {
        return None;
    }
    Some(config_qualifiers(&config, 0))
}

struct Pkg<'a> {
    name: &'a str,
    id: u32,
    types: &'a StringPool,
    keys: &'a StringPool,
}

fn type_name<'a>(p: &Pkg<'a>, id: u8) -> Cow<'a, str> {
    p.types.get(u32::from(id).wrapping_sub(1)).map_or_else(|| Cow::Owned(format!("type{id}")), Cow::Borrowed)
}

/// Parse a resource table.
///
/// Names and bag items have their own memory budgets, apart from [`Limits`]. A table that passes
/// one is marked truncated, with a warning: types, configurations and entries whose names do not
/// fit and bag items past the budget are left out.
pub fn parse(data: &[u8], limits: Limits) -> Result<Table, Error> {
    parse_with_budgets(data, limits, Budgets::new(limits.max_value_bytes, MAX_RETAINED_NAME_BYTES, MAX_RETAINED_BAG_BYTES))
}

fn parse_with_budgets(data: &[u8], limits: Limits, mut budgets: Budgets) -> Result<Table, Error> {
    let r = Reader::new(data);
    let (t, h, size) = chunk(&r, 0).ok_or_else(|| Error::Truncated("resource table header".into()))?;
    if t != RES_TABLE {
        return Err(Error::Malformed(format!("not a resource table (chunk type {t:#x})")));
    }
    if h < 12 {
        return Err(Error::Truncated("resource table header".into()));
    }
    let data = data.get(..size).ok_or_else(|| Error::Truncated("resource table payload".into()))?;
    budgets.pools = PoolBudget::new(size);
    let r = Reader::new(data);
    let mut table = Table::default();
    let mut global = StringPool::default();
    let mut pos = h;
    while pos < size {
        let Some((ct, _ch, cs)) = chunk(&r, pos) else {
            table.warn(format!("unreadable chunk at offset {pos}"));
            break;
        };
        match ct {
            crate::axml::RES_STRING_POOL => match StringPool::parse_with_budget(data, pos, &mut budgets.pools) {
                Ok(p) => {
                    report_partial_string_pool(&p, "global string pool", |warning| table.warn(warning));
                    table.global_strings = p.declared;
                    global = p;
                }
                Err(e) => table.warn(format!("global string pool: {e}")),
            },
            RES_PACKAGE => {
                if table.packages.len() >= MAX_PACKAGES {
                    table.warn("too many packages; the rest were skipped".into());
                } else {
                    parse_package(data, pos, cs, &global, &mut table, limits, &mut budgets);
                }
            }
            _ => {}
        }
        pos = match pos.checked_add(cs) {
            Some(p) => p,
            None => break,
        };
    }
    Ok(table)
}

fn parse_package(data: &[u8], pos: usize, cs: usize, global: &StringPool, table: &mut Table, limits: Limits, budgets: &mut Budgets) {
    let Some(data) = pos.checked_add(cs).and_then(|end| data.get(..end)) else {
        table.warn("package runs past its resource table".into());
        return;
    };
    let r = Reader::new(data);
    let hsize = usize::from(r.u16_le(pos + 2).unwrap_or(0));
    if hsize < 284 {
        table.warn(format!("package at offset {pos}: incomplete header"));
        return;
    }
    let id = r.u32_le(pos + 8).unwrap_or(0);
    let name = utf16_fixed(&r, pos + 12, 128);
    // Older 284-byte packages predate this field. Type names still use the
    // unshifted chunk ID, while public resource identities include the offset.
    let type_id_offset = if hsize >= 288 { r.u32_le(pos + 284).unwrap_or(0) } else { 0 };
    let Ok(type_id_offset) = u8::try_from(type_id_offset) else {
        table.warn(format!("package {name}: type ID offset is outside the one-byte type field"));
        return;
    };
    let type_strings = r.u32_le(pos + 268).unwrap_or(0) as usize;
    let key_strings = r.u32_le(pos + 276).unwrap_or(0) as usize;
    let end = data.len();
    let mut read_pool = |offset: usize, label: &str| {
        if offset == 0 {
            return StringPool::default();
        }
        let Some(start) = pos.checked_add(offset).filter(|&start| offset >= hsize && start < end) else {
            table.warn(format!("package {name}: {label} string pool is outside its payload"));
            return StringPool::default();
        };
        match StringPool::parse_with_budget(data, start, &mut budgets.pools) {
            Ok(pool) => {
                report_partial_string_pool(&pool, &format!("package {name}: {label} string pool"), |warning| table.warn(warning));
                pool
            }
            Err(error) => {
                table.warn(format!("package {name}: {label} string pool: {error}"));
                StringPool::default()
            }
        }
    };
    // One pool can hold both the types and the keys; it is decoded once.
    let shared = type_strings == key_strings;
    let types = read_pool(type_strings, if shared { "type and key" } else { "type" });
    let own_keys = (!shared).then(|| read_pool(key_strings, "key"));
    let keys = own_keys.as_ref().unwrap_or(&types);
    let mut package = Package { id, name: name.clone(), types: Vec::new(), keys: keys.declared, libraries: Vec::new() };
    // The configurations of each type ID, which move into the package at its end.
    let mut configs: HashMap<u8, Configs> = HashMap::new();
    let p = Pkg { name: &name, id, types: &types, keys };
    let mut c = pos.saturating_add(hsize.max(8));
    while c < end {
        let Some((ct, ch, sz)) = chunk(&r, c) else {
            table.warn(format!("package {name}: unreadable chunk at offset {c}"));
            break;
        };
        // Each child was checked against its package; reads within it must also stop before
        // the next sibling, including fixed-width library records and bag headers.
        let Some(child) = data.get(..c.saturating_add(sz)) else {
            table.warn(format!("package {name}: child chunk runs past its package"));
            break;
        };
        let r = Reader::new(child);
        let local_tid = r.u8(c + 8).unwrap_or(0);
        let type_id = local_tid.checked_add(type_id_offset).filter(|_| local_tid != 0);
        match (ct, type_id) {
            (RES_TYPE_SPEC, Some(tid)) if ch >= 16 => {
                let count = r.u32_le(c + 12).unwrap_or(0);
                if !package.types.iter().any(|t| t.id == tid) && package.types.len() < 256 {
                    match budgets.names.copy(&type_name(&p, local_tid)) {
                        Some(name) => package.types.push(TypeInfo { id: tid, name, entry_count: count, configs: Vec::new() }),
                        None => budgets.names_spent(table),
                    }
                }
            }
            (RES_TYPE, Some(tid)) if ch >= 24 => {
                let Some((cfg, locale)) = type_config(&r, c, ch) else {
                    table.warn(format!("package {name}: incomplete type configuration at offset {c}"));
                    // The child extent was already validated by chunk().
                    c += sz;
                    continue;
                };
                let cfg = CountedName(cfg);
                if package.types.iter().any(|t| t.id == tid) {
                    configs.entry(tid).or_default().add(&cfg, table, budgets);
                } else if package.types.len() < 256 {
                    let name = type_name(&p, local_tid);
                    match budgets.names.take(name.len() + cfg.0.len()) {
                        Some(()) => {
                            package.types.push(TypeInfo {
                                id: tid,
                                name: name.into_owned(),
                                entry_count: r.u32_le(c + 12).unwrap_or(0),
                                configs: Vec::new(),
                            });
                            configs.insert(tid, Configs(HashMap::from([(CountedName(cfg.0.clone()), 0)])));
                        }
                        None => budgets.names_spent(table),
                    }
                }
                parse_type(&r, c, (ch, sz), (cfg.0, locale), &p, tid, global, table, limits, budgets);
            }
            (RES_TYPE_SPEC | RES_TYPE, None) if ch >= 16 => {
                table.warn(format!("package {name}: type ID {local_tid} with offset {type_id_offset} is outside the one-byte type field"));
            }
            (RES_LIBRARY, _) if ch >= 12 => {
                let n = r.u32_le(c + 8).unwrap_or(0) as usize;
                let available = (sz - ch) / 260;
                if n > available {
                    table.warn(format!("package {name}: library records run past their chunk"));
                }
                if n > available.min(256) {
                    table.truncated = true;
                }
                for i in 0..n.min(256).min(available) {
                    let e = c + ch + i * 260;
                    if let Some(lid) = r.u32_le(e) {
                        package.libraries.push((lid, utf16_fixed(&r, e + 4, 128)));
                    }
                }
            }
            (RES_TYPE_SPEC | RES_TYPE | RES_LIBRARY, _) => {
                table.warn(format!("package {name}: incomplete chunk header at offset {c}"));
            }
            _ => {}
        }
        c = match c.checked_add(sz) {
            Some(x) => x,
            None => break,
        };
    }
    for t in &mut package.types {
        t.configs = configs.remove(&t.id).map(Configs::into_names).unwrap_or_default();
    }
    table.packages.push(package);
}

#[allow(clippy::too_many_arguments)]
fn parse_type(
    r: &Reader<'_>,
    c: usize,
    (ch, sz): (usize, usize),
    (cfg, locale): (String, String),
    p: &Pkg<'_>,
    type_id: u8,
    global: &StringPool,
    table: &mut Table,
    limits: Limits,
    budgets: &mut Budgets,
) {
    let tid = r.u8(c + 8).unwrap_or(0);
    let flags = r.u8(c + 9).unwrap_or(0);
    let count = r.u32_le(c + 12).unwrap_or(0) as usize;
    let entries_start = r.u32_le(c + 16).unwrap_or(0) as usize;
    let end = c + sz;
    let tname = type_name(p, tid);
    let label = warning_name(&tname);
    let sparse = flags & 0x01 != 0;
    let off16 = flags & 0x02 != 0;
    // (entry index, offset from entries_start)
    let mut slots: Vec<(u32, usize)> = Vec::new();
    let table_bytes = if sparse || off16 { count.saturating_mul(if sparse { 4 } else { 2 }) } else { count.saturating_mul(4) };
    if c.saturating_add(ch).saturating_add(table_bytes) > end {
        table.warn(format!("{label} ({cfg}): entry table runs past its chunk"));
        return;
    }
    if count != 0 && (entries_start < ch.saturating_add(table_bytes) || entries_start > sz) {
        table.warn(format!("{label} ({cfg}): invalid entry data start"));
        return;
    }
    for i in 0..count {
        let at = c + ch;
        if sparse {
            let (Some(idx), Some(o)) = (r.u16_le(at + i * 4), r.u16_le(at + i * 4 + 2)) else { break };
            slots.push((u32::from(idx), usize::from(o) * 4));
        } else if off16 {
            let Some(o) = r.u16_le(at + i * 2) else { break };
            if o != 0xffff {
                slots.push((i as u32, usize::from(o) * 4));
            }
        } else {
            let Some(o) = r.u32_le(at + i * 4) else { break };
            if o != NO_ENTRY {
                slots.push((i as u32, o as usize));
            }
        }
    }
    let mut skipped = 0usize;
    for (idx, o) in slots {
        if table.entries.len() >= limits.max_entries {
            table.truncated = true;
            break;
        }
        let Some(e) = c.checked_add(entries_start).and_then(|x| x.checked_add(o)).filter(|e| e.saturating_add(8) <= end) else {
            skipped += 1;
            continue;
        };
        let esize = usize::from(r.u16_le(e).unwrap_or(0));
        let eflags = r.u16_le(e + 2).unwrap_or(0);
        // Compact entry: key index in the size field, type in the high byte of flags.
        let compact = eflags & 0x08 != 0;
        let key = if compact { r.u16_le(e).map(u32::from) } else { r.u32_le(e + 4) };
        let key = key.and_then(|k| p.keys.get(k)).unwrap_or("");
        // Without one of its names an entry would read as a different one, so it is left out.
        let name_bytes: usize = [p.name, &tname, key, &cfg, &locale].iter().map(|s| s.len()).sum();
        if budgets.names.take(name_bytes).is_none() {
            budgets.names_spent(table);
            continue;
        }
        let id = (p.id << 24) | (u32::from(type_id) << 16) | (idx & 0xffff);
        let mut entry = Entry {
            id: format!("{id:#010x}"),
            package: p.name.to_string(),
            type_name: tname.to_string(),
            key: key.to_string(),
            config: cfg.clone(),
            locale: locale.clone(),
            value: None,
            value_type: None,
            parent: None,
            bag: Vec::new(),
            raw: None,
        };
        if compact {
            let v = ResValue { data_type: (eflags >> 8) as u8, data: r.u32_le(e + 4).unwrap_or(0) };
            entry.value = budgets.values.take(v.text(global), &mut table.truncated, &mut table.warnings, VALUE_BUDGET_WARNING);
            entry.value_type = Some(v.type_name());
            entry.raw = Some(v);
        } else if eflags & 0x01 != 0 {
            if esize < 16 || e.saturating_add(esize) > end {
                table.warn(format!("{label} ({cfg}): incomplete bag header"));
                table.entries.push(entry);
                continue;
            }
            let n = r.u32_le(e + 12).unwrap_or(0) as usize;
            let mut m = e + esize;
            if n > (end - m) / 12 {
                table.warn(format!("{label} ({cfg}): incomplete bag data"));
                table.entries.push(entry);
                continue;
            }
            let parent = r.u32_le(e + 8).unwrap_or(0);
            if parent != 0 {
                entry.parent = Some(format!("@{parent:#010x}"));
            }
            if n > MAX_BAG {
                table.truncated = true;
            }
            let kept = budgets.take_bag_items(n.min(MAX_BAG), table);
            // The exact capacity, since a vector that grows can hold up to four times its items.
            entry.bag.reserve_exact(kept);
            for _ in 0..kept {
                let name = r.u32_le(m).unwrap_or(0);
                let v = ResValue { data_type: r.u8(m + 7).unwrap_or(0), data: r.u32_le(m + 8).unwrap_or(0) };
                let value = budgets.values.take(v.text(global), &mut table.truncated, &mut table.warnings, VALUE_BUDGET_WARNING).unwrap_or_default();
                entry.bag.push(BagItem { name: format!("@{name:#010x}"), value, value_type: v.type_name() });
                m += 12;
            }
        } else {
            let v_at = e.saturating_add(esize.max(8));
            if v_at.saturating_add(8) <= end {
                let v = ResValue { data_type: r.u8(v_at + 3).unwrap_or(0), data: r.u32_le(v_at + 4).unwrap_or(0) };
                entry.value = budgets.values.take(v.text(global), &mut table.truncated, &mut table.warnings, VALUE_BUDGET_WARNING);
                entry.value_type = Some(v.type_name());
                entry.raw = Some(v);
            } else {
                table.warn(format!("{label} ({cfg}): incomplete value"));
            }
        }
        table.entries.push(entry);
    }
    if skipped > 0 {
        table.warn(format!("{label} ({cfg}): {skipped} entries run past their chunk"));
    }
}

impl Table {
    /// Mark the table partial and say why, unless the list of warnings is full.
    fn warn(&mut self, warning: String) {
        self.truncated = true;
        push_warning(&mut self.warnings, warning);
    }

    /// String resources grouped by locale (`""` = default): (locale, key, value).
    pub fn strings_by_locale(&self) -> std::collections::BTreeMap<String, Vec<(String, String)>> {
        let mut out: std::collections::BTreeMap<String, Vec<(String, String)>> = Default::default();
        for e in self.entries.iter().filter(|e| e.type_name == "string") {
            if let Some(v) = &e.value {
                out.entry(e.locale.clone()).or_default().push((e.key.clone(), v.clone()));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::axml::{MAX_WARNINGS, WARNINGS_OMITTED};
    use crate::fixtures as fx;
    use crate::visits::count;

    #[test]
    fn incomplete_table_prefix_is_rejected() {
        let bytes = fx::resources_arsc();
        assert!(matches!(parse(&bytes[..7], Limits::default()), Err(Error::Truncated(_))));
    }

    #[test]
    fn decodes_table() {
        let t = parse(&fx::resources_arsc(), Limits::default()).unwrap();
        assert!(t.warnings.is_empty(), "{:?}", t.warnings);
        assert_eq!(t.packages.len(), 1);
        let p = &t.packages[0];
        assert_eq!(p.id, 0x7f);
        assert_eq!(p.name, fx::PACKAGE);
        assert_eq!(p.types[0].name, "string");
        assert_eq!(p.types[0].configs, vec!["default", "fr"]);
        let by = t.strings_by_locale();
        assert_eq!(by[""], vec![("app_name".to_string(), "Notes".to_string()), ("greeting".to_string(), "Hello".to_string())]);
        assert_eq!(by["fr"], vec![("app_name".to_string(), "Notes FR".to_string()), ("greeting".to_string(), "Bonjour".to_string())]);
        let app = t.entries.iter().find(|e| e.key == "app_name" && e.locale.is_empty()).unwrap();
        assert_eq!(app.id, "0x7f010000");
        let style = t.entries.iter().find(|e| e.type_name == "style").unwrap();
        assert_eq!(style.key, "AppTheme");
        assert_eq!(style.parent.as_deref(), Some("@0x01030005"));
        assert_eq!(style.bag[0].value, "#ff336699");
        assert_eq!(style.config, "night-xhdpi-v21");
    }

    #[test]
    fn skipped_type_chunks_and_entries_mark_the_table_partial() {
        let bytes = fx::resources_arsc();
        // The French type chunk: RES_TYPE, an 84-byte header, and "fr" in its configuration.
        let fr = (0..bytes.len() - 30).find(|&i| bytes[i..i + 4] == [0x01, 0x02, 84, 0] && &bytes[i + 28..i + 30] == b"fr").unwrap();
        let corrupt = |at: usize, value: u32| {
            let mut b = bytes.clone();
            b[at..at + 4].copy_from_slice(&value.to_le_bytes());
            parse(&b, Limits::default()).unwrap()
        };
        for (what, t) in [
            ("entry table past its chunk", corrupt(fr + 12, 1000)),
            ("invalid entry data start", corrupt(fr + 16, 0xffff)),
            ("an entry past its chunk", corrupt(fr + 84, 0x1000)),
            // The second entry's header fits, but its value runs past the chunk.
            ("a value past its chunk", corrupt(fr + 88, 24)),
        ] {
            let french = t.entries.iter().filter(|e| e.locale == "fr" && e.value.is_some()).count();
            assert!(french < 2, "{what}: the corruption should lose a French value");
            assert!(t.truncated, "{what}: lost content must mark the table partial");
            assert!(!t.warnings.is_empty(), "{what}: lost content must be reported");
        }
    }

    #[test]
    fn distinct_locale_scripts_and_variants_keep_separate_keys() {
        let mut cfg = [0u8; 64];
        cfg[0] = 64;
        cfg[8..12].copy_from_slice(b"zhTW");
        cfg[36..40].copy_from_slice(b"Hant");
        assert_eq!(config_qualifiers(&Reader::new(&cfg), 0).1, "zh-Hant-TW");
        cfg[36..40].copy_from_slice(b"Hans");
        assert_eq!(config_qualifiers(&Reader::new(&cfg), 0).1, "zh-Hans-TW");
        cfg[52] = 1; // The inferred script is not part of the requested locale.
        assert_eq!(config_qualifiers(&Reader::new(&cfg), 0).1, "zh-TW");
        cfg[40..45].copy_from_slice(b"POSIX");
        assert_eq!(config_qualifiers(&Reader::new(&cfg), 0).1, "zh-TW-POSIX");
        cfg[53..57].copy_from_slice(b"latn");
        assert_eq!(config_qualifiers(&Reader::new(&cfg), 0).1, "zh-TW-POSIX-u-nu-latn");
        cfg[0] = 36; // Bytes beyond the declared configuration are unrelated.
        assert_eq!(config_qualifiers(&Reader::new(&cfg), 0).1, "zh-TW");
    }

    #[test]
    fn locale_is_reported_as_a_bcp47_tag() {
        let mut cfg = [0u8; 64];
        cfg[0] = 64;
        cfg[8..12].copy_from_slice(b"zhTW");
        cfg[36..40].copy_from_slice(b"Hant");
        let (qualifier, locale) = config_qualifiers(&Reader::new(&cfg), 0);
        // The directory qualifier keeps the b+ / + form.
        assert_eq!(qualifier, "b+zh+Hant+TW");
        // Entry.locale (and thus strings_by_locale keys) uses the BCP 47 tag.
        assert_eq!(locale, "zh-Hant-TW");
        assert_ne!(locale, qualifier);
    }

    #[test]
    fn qualifiers() {
        let mut cfg = vec![0u8; 64];
        cfg[0] = 64;
        cfg[8] = b'e';
        cfg[9] = b's';
        cfg[10] = b'M';
        cfg[11] = b'X';
        cfg[12] = 2;
        let (q, l) = config_qualifiers(&Reader::new(&cfg), 0);
        assert_eq!(q, "es-rMX-land");
        assert_eq!(l, "es-MX");
    }
    #[test]
    fn version_qualifier_includes_minor_version() {
        let mut cfg = [0u8; 64];
        cfg[0] = 64;
        cfg[24..26].copy_from_slice(&21u16.to_le_bytes());
        cfg[26..28].copy_from_slice(&1u16.to_le_bytes());
        assert_eq!(config_qualifiers(&Reader::new(&cfg), 0).0, "v21.1");

        let mut cfg = [0u8; 64];
        cfg[0] = 64;
        cfg[26..28].copy_from_slice(&1u16.to_le_bytes());
        assert_eq!(config_qualifiers(&Reader::new(&cfg), 0).0, "v0.1");
    }

    #[test]
    fn touchscreen_stylus_is_rendered() {
        let mut cfg = [0u8; 64];
        cfg[0] = 64;
        cfg[13] = 2;
        assert_eq!(config_qualifiers(&Reader::new(&cfg), 0).0, "stylus");
        // Neighbours keep their distinct qualifiers.
        cfg[13] = 1;
        assert_eq!(config_qualifiers(&Reader::new(&cfg), 0).0, "notouch");
        cfg[13] = 3;
        assert_eq!(config_qualifiers(&Reader::new(&cfg), 0).0, "finger");
        cfg[13] = 0;
        assert_eq!(config_qualifiers(&Reader::new(&cfg), 0).0, "default");
    }

    #[test]
    fn a_zero_mnc_is_told_from_none() {
        let mut cfg = vec![0u8; 64];
        cfg[0] = 64;
        cfg[4..6].copy_from_slice(&310u16.to_le_bytes());
        cfg[6..8].copy_from_slice(&u16::MAX.to_le_bytes());
        assert_eq!(config_qualifiers(&Reader::new(&cfg), 0).0, "mcc310-mnc0");
        cfg[6..8].fill(0);
        assert_eq!(config_qualifiers(&Reader::new(&cfg), 0).0, "mcc310");
    }

    #[test]
    fn screen_size_qualifier_prints_when_only_one_dimension_set() {
        // AOSP keys the screen-size qualifier off the packed screenSize word, so a
        // configuration with only one of width/height set is still distinguishable.
        let mut cfg = vec![0u8; 64];
        cfg[0] = 64;
        cfg[20..22].copy_from_slice(&480u16.to_le_bytes());
        assert_eq!(config_qualifiers(&Reader::new(&cfg), 0).0, "480x0");

        let mut cfg = vec![0u8; 64];
        cfg[0] = 64;
        cfg[22..24].copy_from_slice(&320u16.to_le_bytes());
        assert_eq!(config_qualifiers(&Reader::new(&cfg), 0).0, "0x320");

        // Both zero keeps the qualifier absent ("default").
        let cfg = vec![0u8; 64];
        let mut cfg = cfg;
        cfg[0] = 64;
        assert_eq!(config_qualifiers(&Reader::new(&cfg), 0).0, "default");
    }

    /// Android's formatter keeps an unrecognised field value (`field=value`) instead of dropping
    /// it, so tables from other toolchains still decode to distinct configurations.
    #[test]
    fn unrecognised_config_field_values_stay_distinguishable() {
        let qualifier = |offset: usize, value: u8| {
            let mut cfg = vec![0u8; 64];
            cfg[0] = 64;
            cfg[offset] = value;
            config_qualifiers(&Reader::new(&cfg), 0).0
        };
        for (what, offset, value, expected) in [
            ("layout direction", 28, 0xc0, "layoutDir=192"),
            ("screen size", 28, 5, "screenLayoutSize=5"),
            ("screen length", 28, 0x30, "screenLayoutLong=48"),
            ("keyboard", 16, 4, "keyboard=4"),
            ("touchscreen", 13, 4, "touchscreen=4"),
            ("orientation", 12, 4, "orientation=4"),
            ("navigation", 17, 5, "navigation=5"),
            ("screen round", 48, 3, "screenRound=3"),
            ("wide colour gamut", 49, 3, "wideColorGamut=3"),
            ("hdr", 49, 12, "hdr=12"),
            ("nav hidden", 18, 12, "inputFlagsNavHidden=12"),
        ] {
            assert_eq!(qualifier(offset, value), expected, "{what}: {value:#04x} was dropped");
        }
        // Values Android does name keep their qualifier; 2 is stylus, not an unknown touchscreen.
        assert_eq!(qualifier(16, 2), "qwerty");
        assert_eq!(qualifier(13, 2), "stylus");
        // The defect: unnamed values of one field must not all read as the same configuration.
        for (what, offset) in [("screen size", 28), ("keyboard", 16), ("orientation", 12), ("uiMode type", 29)] {
            let (eight, nine) = (qualifier(offset, 8), qualifier(offset, 9));
            assert_ne!(eight, nine, "{what}: values 8 and 9 must stay apart");
            assert_ne!(eight, "default", "{what}: an unnamed value must not read as default");
        }
    }

    fn le_u16(v: &mut Vec<u8>, x: u16) {
        v.extend_from_slice(&x.to_le_bytes());
    }

    fn le_u32(v: &mut Vec<u8>, x: u32) {
        v.extend_from_slice(&x.to_le_bytes());
    }

    fn type_spec(id: u8, entries: u32) -> Vec<u8> {
        let mut c = Vec::new();
        le_u16(&mut c, 0x0202);
        le_u16(&mut c, 16);
        le_u32(&mut c, 16 + 4 * entries);
        c.push(id);
        c.push(0);
        le_u16(&mut c, 0);
        le_u32(&mut c, entries);
        for _ in 0..entries {
            le_u32(&mut c, 0);
        }
        c
    }

    fn type_chunk(id: u8, entries: &[Vec<u8>]) -> Vec<u8> {
        let mut body = Vec::new();
        let mut offs = Vec::new();
        for e in entries {
            offs.push(body.len() as u32);
            body.extend_from_slice(e);
        }
        type_chunk_at(id, &offs, body)
    }

    /// A type chunk whose slots hold the offsets `offs` into `body`; several may be the same.
    fn type_chunk_at(id: u8, offs: &[u32], body: Vec<u8>) -> Vec<u8> {
        let mut cfg = vec![0u8; 64];
        cfg[0] = 64;
        let header = 20 + cfg.len();
        let start = header + 4 * offs.len();
        let mut c = Vec::new();
        le_u16(&mut c, 0x0201);
        le_u16(&mut c, header as u16);
        le_u32(&mut c, (start + body.len()) as u32);
        c.push(id);
        c.push(0);
        le_u16(&mut c, 0);
        le_u32(&mut c, offs.len() as u32);
        le_u32(&mut c, start as u32);
        c.extend_from_slice(&cfg);
        for &o in offs {
            le_u32(&mut c, o);
        }
        c.extend(body);
        c
    }

    fn table_with_entries(pool: &[&str], type_name: &str, keys: &[&str], entries: &[Vec<u8>]) -> Vec<u8> {
        let mut chunks = type_spec(1, entries.len() as u32);
        chunks.extend(type_chunk(1, entries));
        table_with_chunks(pool, type_name, keys, chunks)
    }

    fn table_with_chunks(pool: &[&str], type_name: &str, keys: &[&str], chunks: Vec<u8>) -> Vec<u8> {
        let global = fx::string_pool(pool, true);
        let types = fx::string_pool(&[type_name], false);
        let key_pool = fx::string_pool(keys, false);
        let header = 288usize;
        let mut pkg = Vec::new();
        le_u16(&mut pkg, 0x0200);
        le_u16(&mut pkg, header as u16);
        le_u32(&mut pkg, (header + types.len() + key_pool.len() + chunks.len()) as u32);
        le_u32(&mut pkg, 0x7f);
        pkg.extend(vec![0u8; 256]);
        le_u32(&mut pkg, header as u32);
        le_u32(&mut pkg, 1);
        le_u32(&mut pkg, (header + types.len()) as u32);
        le_u32(&mut pkg, keys.len() as u32);
        le_u32(&mut pkg, 0);
        pkg.extend(types);
        pkg.extend(key_pool);
        pkg.extend(chunks);
        let mut out = Vec::new();
        le_u16(&mut out, 0x0002);
        le_u16(&mut out, 12);
        le_u32(&mut out, (12 + global.len() + pkg.len()) as u32);
        le_u32(&mut out, 1);
        out.extend(global);
        out.extend(pkg);
        out
    }

    fn simple_string_entry(key: u32, pool_index: u32) -> Vec<u8> {
        let mut e = Vec::new();
        le_u16(&mut e, 8);
        le_u16(&mut e, 0);
        le_u32(&mut e, key);
        le_u16(&mut e, 8);
        e.push(0);
        e.push(0x03);
        le_u32(&mut e, pool_index);
        e
    }

    fn compact_string_entry(key: u16, pool_index: u32) -> Vec<u8> {
        let mut e = Vec::new();
        le_u16(&mut e, key);
        le_u16(&mut e, 0x0308);
        le_u32(&mut e, pool_index);
        e
    }

    fn bag_string_entry(key: u32, pool_indices: &[u32]) -> Vec<u8> {
        let mut e = Vec::new();
        le_u16(&mut e, 16);
        le_u16(&mut e, 1);
        le_u32(&mut e, key);
        le_u32(&mut e, 0);
        le_u32(&mut e, pool_indices.len() as u32);
        for (i, idx) in pool_indices.iter().enumerate() {
            le_u32(&mut e, 0x0101_0000 + i as u32);
            le_u16(&mut e, 8);
            e.push(0);
            e.push(0x03);
            le_u32(&mut e, *idx);
        }
        e
    }

    #[test]
    fn value_budget_omits_long_copies_and_keeps_a_later_short_value() {
        let long = "x".repeat(16);
        let tight = Limits { max_value_bytes: 20, ..Limits::default() };
        let keys = ["a", "b", "c"];

        let simple =
            table_with_entries(&[&long, "ok"], "string", &keys, &[simple_string_entry(0, 0), simple_string_entry(1, 0), simple_string_entry(2, 1)]);
        let complete = parse(&simple, Limits::default()).unwrap();
        assert!(!complete.truncated, "{:?}", complete.warnings);
        assert_eq!(complete.entries.iter().map(|e| e.value.as_deref()).collect::<Vec<_>>(), [Some(long.as_str()), Some(long.as_str()), Some("ok")]);

        let partial = parse(&simple, tight).unwrap();
        assert!(partial.truncated);
        assert!(partial.warnings.iter().any(|w| w.contains("value budget")), "{:?}", partial.warnings);
        assert_eq!(partial.entries.iter().map(|e| e.value.as_deref()).collect::<Vec<_>>(), [Some(long.as_str()), None, Some("ok")]);

        let compact = table_with_entries(
            &[&long, "ok"],
            "string",
            &keys,
            &[compact_string_entry(0, 0), compact_string_entry(1, 0), compact_string_entry(2, 1)],
        );
        let partial = parse(&compact, tight).unwrap();
        assert!(partial.truncated);
        assert!(partial.warnings.iter().any(|w| w.contains("value budget")), "{:?}", partial.warnings);
        assert_eq!(partial.entries.iter().map(|e| e.value.as_deref()).collect::<Vec<_>>(), [Some(long.as_str()), None, Some("ok")]);

        let bag = table_with_entries(&[&long, "ok"], "style", &["theme"], &[bag_string_entry(0, &[0, 0, 1])]);
        let complete = parse(&bag, Limits::default()).unwrap();
        assert!(!complete.truncated, "{:?}", complete.warnings);
        assert_eq!(complete.entries[0].bag.iter().map(|i| i.value.as_str()).collect::<Vec<_>>(), [long.as_str(), long.as_str(), "ok"]);

        let partial = parse(&bag, tight).unwrap();
        assert!(partial.truncated);
        assert!(partial.warnings.iter().any(|w| w.contains("value budget")), "{:?}", partial.warnings);
        assert_eq!(partial.entries[0].bag.iter().map(|i| i.value.as_str()).collect::<Vec<_>>(), [long.as_str(), "", "ok"]);
    }

    fn with_name_budget(bytes: &[u8], max_name_bytes: usize) -> Table {
        let limits = Limits::default();
        parse_with_budgets(bytes, limits, Budgets::new(limits.max_value_bytes, max_name_bytes, MAX_RETAINED_BAG_BYTES)).unwrap()
    }

    /// The bytes of names that one item of the type list keeps.
    fn type_bytes(t: &TypeInfo) -> usize {
        t.name.len() + t.configs.iter().map(String::len).sum::<usize>()
    }

    fn count_warnings(t: &Table, warning: &str) -> usize {
        t.warnings.iter().filter(|w| *w == warning).count()
    }

    #[test]
    fn slots_that_share_an_entry_keep_no_more_names_than_the_budget() {
        let (type_name, key) = ("t".repeat(500), "k".repeat(1000));
        let chunk = type_chunk_at(1, &[0; 100], simple_string_entry(0, 0));
        let bytes = table_with_chunks(&["v"], &type_name, &[&key], chunk);
        let complete = parse(&bytes, Limits::default()).unwrap();
        assert!(!complete.truncated, "{:?}", complete.warnings);
        assert_eq!(complete.entries.len(), 100);

        let partial = with_name_budget(&bytes, 10_000);
        let types: usize = partial.packages[0].types.iter().map(type_bytes).sum();
        let entries: usize =
            partial.entries.iter().map(|e| [&e.package, &e.type_name, &e.key, &e.config, &e.locale].iter().map(|s| s.len()).sum::<usize>()).sum();
        assert!(types + entries <= 10_000, "{types} bytes of type names and {entries} bytes of entry names");
        // The type list takes 507 bytes and each entry 1,507, both with the configuration "default".
        assert_eq!(partial.entries, complete.entries[..6]);
        assert!(partial.truncated);
        assert_eq!(count_warnings(&partial, NAME_BUDGET_WARNING), 1, "{:?}", partial.warnings);
    }

    #[test]
    fn an_entry_whose_names_do_not_fit_leaves_room_for_a_later_one() {
        let long = "k".repeat(200);
        let encodings: [fn(u32, u32) -> Vec<u8>; 2] = [simple_string_entry, |key, value| compact_string_entry(key as u16, value)];
        for entry in encodings {
            let bytes = table_with_entries(&["v"], "string", &[&long, "b"], &[entry(0, 0), entry(1, 0)]);
            let partial = with_name_budget(&bytes, 100);
            assert_eq!(partial.entries.iter().map(|e| (e.key.as_str(), e.id.as_str())).collect::<Vec<_>>(), [("b", "0x7f010001")]);
            assert!(partial.truncated);
            assert_eq!(count_warnings(&partial, NAME_BUDGET_WARNING), 1, "{:?}", partial.warnings);
        }
    }

    #[test]
    fn a_type_name_that_does_not_fit_leaves_the_type_out() {
        let name = "t".repeat(500);
        // A type chunk also keeps its configuration, "default".
        for (what, chunk, needed) in [("type spec", type_spec(1, 1), 500), ("type", type_chunk_at(1, &[], Vec::new()), 507)] {
            let bytes = table_with_chunks(&["v"], &name, &["a"], chunk);
            let complete = with_name_budget(&bytes, needed);
            assert!(!complete.truncated, "{what}: {:?}", complete.warnings);
            assert_eq!(complete.packages[0].types[0].name, name, "{what}");

            let partial = with_name_budget(&bytes, needed - 1);
            assert!(partial.packages[0].types.is_empty(), "{what}");
            assert!(partial.truncated, "{what}");
            assert_eq!(count_warnings(&partial, NAME_BUDGET_WARNING), 1, "{what}: {:?}", partial.warnings);
        }
    }

    #[test]
    fn a_configuration_of_a_type_counts_once_against_the_name_budget() {
        // Chunks without entries, whose configurations nothing else charges.
        let chunk = |language: &[u8; 2]| {
            let mut c = type_chunk_at(1, &[], Vec::new());
            c[28..30].copy_from_slice(language);
            c
        };
        let chunks = [chunk(&[0, 0]), chunk(&[0, 0]), chunk(b"fr"), chunk(b"de")].concat();
        for (what, chunks) in [("type", chunks.clone()), ("type spec", [type_spec(1, 1), chunks].concat())] {
            let bytes = table_with_chunks(&["v"], "t", &["a"], chunks);
            // "t", "default", "fr" and "de"; the second "default" is not kept again.
            let complete = with_name_budget(&bytes, 12);
            assert!(!complete.truncated, "{what}: {:?}", complete.warnings);
            assert_eq!(complete.packages[0].types[0].configs, ["default", "fr", "de"], "{what}");

            let partial = with_name_budget(&bytes, 9);
            assert_eq!(partial.packages[0].types.iter().map(type_bytes).sum::<usize>(), 8, "{what}");
            assert_eq!(partial.packages[0].types[0].configs, ["default"], "{what}");
            assert!(partial.truncated, "{what}");
            assert_eq!(count_warnings(&partial, NAME_BUDGET_WARNING), 1, "{what}: {:?}", partial.warnings);
        }
    }

    /// A type chunk without entries for each number, which is its mobile country code.
    fn country_chunks(codes: impl Iterator<Item = u16>) -> Vec<u8> {
        let mut chunks = Vec::new();
        for code in codes {
            let mut c = type_chunk_at(1, &[], Vec::new());
            c[24..26].copy_from_slice(&code.to_le_bytes());
            chunks.extend(c);
        }
        chunks
    }

    #[test]
    fn finding_a_configuration_does_not_compare_it_with_every_other() {
        // 1,000 configurations, then each of them again from the last to the first.
        let bytes = table_with_chunks(&["v"], "t", &["a"], country_chunks((1..=1000).chain((1..=1000).rev())));
        let (t, compared) = count(|| parse(&bytes, Limits::default()).unwrap());
        assert!(!t.truncated, "{:?}", t.warnings);
        assert_eq!(t.packages[0].types[0].configs, (1..=1000).map(|code| format!("mcc{code}")).collect::<Vec<_>>());
        // Each repeat is compared with its equal, and now and then with a name whose hash is close.
        assert!((1000..4000).contains(&compared), "{compared} comparisons for 2,000 chunks");
    }

    #[test]
    fn a_type_with_too_many_configurations_marks_the_table_partial() {
        let max = MAX_CONFIGS as u16;
        let with = |codes: &[u16]| {
            let bytes = table_with_chunks(&["v"], "t", &["a"], country_chunks((1..=max).chain(codes.iter().copied())));
            parse(&bytes, Limits::default()).unwrap()
        };
        let full = with(&[1, max]);
        assert!(!full.truncated, "{:?}", full.warnings);
        assert_eq!(full.packages[0].types[0].configs.len(), MAX_CONFIGS);

        let partial = with(&[max + 1, max + 2, max + 3]);
        assert!(partial.truncated);
        assert_eq!(partial.warnings, [CONFIG_LIMIT_WARNING]);
        assert_eq!(partial.packages[0].types[0].configs, full.packages[0].types[0].configs);
    }

    #[test]
    fn slots_that_share_a_bag_keep_no_more_items_than_the_budget() {
        let chunk = type_chunk_at(1, &[0; 100], bag_string_entry(0, &[0, 0, 0]));
        let bytes = table_with_chunks(&["v"], "style", &["theme"], chunk);
        let complete = parse(&bytes, Limits::default()).unwrap();
        assert!(!complete.truncated, "{:?}", complete.warnings);
        assert_eq!(complete.entries.iter().map(|e| e.bag.len()).sum::<usize>(), 300);

        let limits = Limits::default();
        let max = 10 * BAG_ITEM_BYTES;
        let partial = parse_with_budgets(&bytes, limits, Budgets::new(limits.max_value_bytes, MAX_RETAINED_NAME_BYTES, max)).unwrap();
        let retained: usize =
            partial.entries.iter().map(|e| e.bag.len() * size_of::<BagItem>() + e.bag.iter().map(|i| i.name.len()).sum::<usize>()).sum();
        assert_eq!(retained, max);
        assert_eq!(partial.entries.len(), 100, "an entry stays when its bag items do not fit");
        assert_eq!(partial.entries[3].bag, complete.entries[3].bag[..1]);
        assert!(partial.truncated);
        assert_eq!(count_warnings(&partial, BAG_BUDGET_WARNING), 1, "{:?}", partial.warnings);
    }

    /// A bag entry whose header is 8 bytes long, half of what a bag needs.
    fn damaged_bag_entry() -> Vec<u8> {
        let mut e = Vec::new();
        le_u16(&mut e, 8);
        le_u16(&mut e, 1);
        le_u32(&mut e, 0);
        e
    }

    #[test]
    fn a_budget_warning_after_the_omission_notice_does_not_repeat_the_notice() {
        let mut body = damaged_bag_entry();
        let value_at = body.len() as u32;
        body.extend(simple_string_entry(0, 0));
        // More damaged entries than warnings, a value the budget has no room for, and two more.
        let mut offs = vec![0; MAX_WARNINGS + 1];
        offs.extend([value_at, 0, 0]);
        let bytes = table_with_chunks(&["v"], "style", &["a"], type_chunk_at(1, &offs, body));
        let t = parse(&bytes, Limits { max_value_bytes: 0, ..Limits::default() }).unwrap();
        assert_eq!(t.entries.len(), offs.len());
        assert_eq!(t.warnings[MAX_WARNINGS..], [WARNINGS_OMITTED, VALUE_BUDGET_WARNING]);
    }

    #[test]
    fn slots_that_share_a_damaged_entry_keep_a_bounded_number_of_short_warnings() {
        let chunk = type_chunk_at(1, &[0; 2 * MAX_WARNINGS], damaged_bag_entry());
        let bytes = table_with_chunks(&["v"], &"t".repeat(1000), &["a"], chunk);
        let t = parse(&bytes, Limits::default()).unwrap();
        assert!(t.truncated);
        assert_eq!(t.entries.len(), 2 * MAX_WARNINGS);
        assert_eq!(t.warnings.len(), MAX_WARNINGS + 1);
        assert_eq!(t.warnings.last().map(String::as_str), Some(WARNINGS_OMITTED));
        let kept: usize = t.warnings.iter().map(String::len).sum();
        assert!(kept <= 200 * t.warnings.len(), "{kept} bytes of warnings");

        // Each entry takes 1,008 bytes of names, so this budget is spent after the last warning kept.
        let partial = with_name_budget(&bytes, 1_008 * (MAX_WARNINGS + 100));
        assert!(partial.entries.len() < t.entries.len());
        assert_eq!(count_warnings(&partial, NAME_BUDGET_WARNING), 1, "a full list still says that entries were left out");
    }

    #[test]
    fn a_string_value_is_borrowed_until_the_budget_is_checked() {
        let pool = StringPool::parse(&fx::string_pool(&["text"], true), 0).unwrap();
        let text = |data_type| ResValue { data_type, data: 0 }.text(&pool);
        assert!(matches!(text(0x03), Cow::Borrowed("text")));
        assert_eq!(text(0x10), "0");
    }
}
