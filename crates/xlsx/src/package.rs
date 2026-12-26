//! The OPC package of a workbook and the parts this crate reads from it.

use craft_opc::{ContentTypes, LazyPackage, Rels};
use craft_xml::{El, Options, UnknownEntity};

use craft_drawingml::chart::Chart;
use craft_drawingml::theme::Theme;

use crate::drawing::Drawing;
use crate::external::ExternalLink;
use crate::features::{Comments, NoteShape, Table};
use crate::pivot::{CacheRecord, PivotCacheDefinition, PivotTableDefinition, read_record};
use crate::sheet::{Row, RowReader, SheetPart};
use crate::strings::StringItem;
use crate::styles::Styles;
use crate::workbook::{SheetEntry, SheetKind, Workbook};
use crate::{Error, Limits, Warnings, xlsb};

/// Most bytes of `[Content_Types].xml` read from a binary workbook.
const MAX_CONTENT_TYPES: u64 = 1 << 20;

/// An open workbook package. Parts are inflated when they are asked for, against the
/// package's [`Limits`].
pub struct Package<'a> {
    opc: LazyPackage<'a>,
    limits: Limits,
    warnings: Warnings,
    workbook_part: String,
    /// Content types, for a binary workbook (which checks every part it reads against them).
    binary: Option<ContentTypes>,
    workbook_rels: Option<Rels>,
    budget: xlsb::Budget,
    /// What a binary workbook's formulas refer to, once its workbook part is read: `Some(None)`
    /// when that couldn't be read (every formula keeps its saved result).
    binary_links: Option<Option<xlsb::Links>>,
    /// Shared strings in a binary workbook, once counted: a cell's index is checked against it.
    binary_strings: Option<usize>,
    /// A binary workbook's external links, read once with its workbook part, for the formulas'
    /// index and for [`Package::external_links`].
    binary_external: Option<std::collections::BTreeMap<String, Option<ExternalLink>>>,
}

/// Is this a binary workbook (`.xlsb`): a package whose one workbook relationship points at a
/// part of the XLSB workbook content type?
pub fn is_xlsb(bytes: &[u8]) -> bool {
    Package::open(bytes, &Limits::default()).is_ok_and(|p| p.is_binary())
}

impl<'a> Package<'a> {
    /// Opens the package and finds the workbook part. Nothing else is read yet.
    pub fn open(bytes: &'a [u8], limits: &Limits) -> Result<Package<'a>, Error> {
        let mut opc = LazyPackage::open(bytes, &limits.package)?;
        let root = opc.rels("")?;
        let documents: Vec<_> = root.all("officeDocument").collect();
        let mut binary = None;
        let workbook_part = match documents.first() {
            Some(rel) if !rel.external && rel.target.to_ascii_lowercase().ends_with(".bin") => {
                let types = opc.read_limited("[Content_Types].xml", MAX_CONTENT_TYPES)?.map(|b| ContentTypes::parse(&b)).unwrap_or_default();
                if documents.len() != 1 {
                    return Err(xlsb::invalid("expected one workbook relationship"));
                }
                xlsb::check_type(&types, &rel.target, xlsb::MAIN)?;
                binary = Some(types);
                rel.target.clone()
            }
            Some(rel) if !rel.external => rel.target.clone(),
            _ => "xl/workbook.xml".to_string(),
        };
        Ok(Package {
            opc,
            limits: *limits,
            warnings: Warnings::default(),
            workbook_part,
            binary,
            workbook_rels: None,
            budget: xlsb::Budget::default(),
            binary_links: None,
            binary_strings: None,
            binary_external: None,
        })
    }

    /// A binary workbook (`.xlsb`).
    pub fn is_binary(&self) -> bool {
        self.binary.is_some()
    }

    /// The workbook part's name.
    pub fn workbook_part(&self) -> &str {
        &self.workbook_part
    }

    /// What reading skipped or repaired so far, each message once.
    pub fn warnings(&self) -> &[String] {
        &self.warnings.0
    }

    /// Adds a warning (a caller reading further parts keeps one list).
    pub fn warn(&mut self, m: impl Into<String>) {
        self.warnings.warn(m);
    }

    /// The package underneath, for the parts this crate does not read.
    pub fn opc(&mut self) -> &mut LazyPackage<'a> {
        &mut self.opc
    }

    /// The XML options parts are read with: the names of [`crate::ns::CANONICAL`], an undefined
    /// entity kept as written, [`Limits::xml`].
    pub fn xml_options(&self) -> Options<'static> {
        part_options(self.limits.xml)
    }

    /// Part `part` as XML; `Ok(None)` when there is no such part.
    pub fn read_xml(&mut self, part: &str) -> Result<Option<El>, Error> {
        let options = self.xml_options();
        Ok(self.opc.read_xml(part, &options)?)
    }

    /// A part the workbook can do without: missing or unreadable is a warning and `None`;
    /// only a limit is an error.
    pub fn optional_xml(&mut self, part: &str) -> Result<Option<El>, Error> {
        match self.read_xml(part) {
            Ok(Some(e)) => Ok(Some(e)),
            Ok(None) => {
                self.warn(format!("missing part {part}"));
                Ok(None)
            }
            Err(Error::TooLarge(m)) => Err(Error::TooLarge(m)),
            Err(e) => {
                self.warn(format!("skipped {part}: {e}"));
                Ok(None)
            }
        }
    }

    /// The relationships of `part`.
    pub fn rels(&mut self, part: &str) -> Result<Rels, Error> {
        Ok(self.opc.rels(part)?)
    }

    /// The workbook part's relationships.
    pub fn workbook_rels(&mut self) -> Result<Rels, Error> {
        if let Some(r) = &self.workbook_rels {
            return Ok(r.clone());
        }
        let rels = self.opc.rels(&self.workbook_part)?;
        self.workbook_rels = Some(rels.clone());
        Ok(rels)
    }

    /// The workbook part.
    pub fn workbook(&mut self) -> Result<Workbook, Error> {
        if self.binary.is_some() {
            let bytes = self.required(&self.workbook_part.clone())?;
            let rels = self.workbook_rels()?;
            let (mut wb, mut links, names) = xlsb::workbook(&bytes, &rels, &self.limits, &self.budget, &mut self.warnings)?;
            if let Some(links) = links.as_mut() {
                self.index_tables(&wb, links)?;
                let (by_part, infos) = self.read_binary_external_links(&wb)?;
                // A reference that could not be read keeps its place, so these match unless
                // the cap was reached.
                if infos.len() == links.external_count() {
                    for (k, info) in infos.into_iter().enumerate() {
                        if let Some(info) = info {
                            links.set_external(k, info);
                        }
                    }
                } else {
                    self.warn("XLSB: the external links could not be matched to their parts; formulas through them keep their saved results");
                }
                self.binary_external = Some(by_part);
            }
            // Both table and external metadata must precede defined-name decoding.
            xlsb::read_names(&mut wb, names, links.as_mut(), &self.limits, &self.budget, &mut self.warnings);
            self.binary_links = Some(links);
            return Ok(wb);
        }
        let options = self.xml_options();
        let root = match self.opc.read_xml(&self.workbook_part, &options)? {
            Some(root) => root,
            None if self.workbook_part != "xl/workbook.xml" && self.opc.has("xl/workbook.xml") => {
                self.workbook_part = "xl/workbook.xml".into();
                self.workbook_rels = None;
                self.opc.read_xml("xl/workbook.xml", &options)?.ok_or_else(|| Error::Invalid("no workbook part".into()))?
            }
            None if self.opc.has("content.xml") => return Err(Error::Invalid("this is an OpenDocument file, not XLSX".into())),
            None => return Err(Error::Invalid("no workbook part".into())),
        };
        if root.name != "workbook" {
            return Err(Error::Invalid(format!("unexpected root element <{}> in workbook part", root.name)));
        }
        let rels = self.workbook_rels()?;
        Ok(Workbook::from_xml(root, &rels))
    }

    /// The shared strings, empty when the workbook has none.
    pub fn shared_strings(&mut self) -> Result<Vec<StringItem>, Error> {
        let rels = self.workbook_rels()?;
        if self.binary.is_some() {
            let found: Vec<_> = rels.all("sharedStrings").collect();
            let Some(rel) = found.first() else {
                self.binary_strings = Some(0);
                return Ok(Vec::new());
            };
            if found.len() > 1 {
                return Err(xlsb::invalid("multiple shared-string relationships"));
            }
            if rel.external {
                return Err(xlsb::invalid("external shared-string relationship"));
            }
            if let Some(types) = &self.binary {
                xlsb::check_type(types, &rel.target, xlsb::STRINGS)?;
            }
            let bytes = self.required(&rel.target)?;
            let strings = xlsb::shared_strings(&bytes, &self.limits, &self.budget, &mut self.warnings)?;
            self.binary_strings = Some(strings.len());
            return Ok(strings);
        }
        let rel = rels.first("sharedStrings").filter(|r| !r.external);
        // Some older spreadsheet writers omit the workbook relationship but still emit the
        // conventional shared-string part. The pre-OPC reader accepted that layout, so retain
        // compatibility by checking the standard part name only when the relationship is absent.
        let target = rel.map_or("xl/sharedStrings.xml", |r| r.target.as_str());
        let Some(bytes) = self.opc.read(target)? else {
            if rel.is_some() {
                self.warn(format!("missing part {target}"));
            }
            return Ok(Vec::new());
        };
        let mut items = Vec::new();
        let (_, err) = self.xml_options().parse_streaming_partial(&bytes, &["si"], |si| {
            items.push(StringItem::read(&si));
            Ok::<(), craft_xml::Error>(())
        });
        if let Some(e) = err {
            self.warn(format!("shared strings are damaged ({e}); kept {} strings", items.len()));
        }
        let dropped: usize = items.iter().map(|s| s.dropped_phonetic_runs).sum();
        if dropped > 0 {
            self.warn(format!("shared strings: {dropped} phonetic runs were dropped (bad sb/eb or no reading)"));
        }
        Ok(items)
    }

    /// The styles part, `None` when the workbook has none. A damaged one is a warning and `None`;
    /// only a limit is an error.
    pub fn styles(&mut self) -> Result<Option<Styles>, Error> {
        let rels = self.workbook_rels()?;
        let Some(rel) = rels.first("styles").filter(|r| !r.external) else {
            self.warn("no styles part");
            return Ok(None);
        };
        if let Some(types) = &self.binary {
            let read = xlsb::check_type(types, &rel.target, xlsb::STYLES).and_then(|()| {
                let bytes = self.opc.read(&rel.target)?.ok_or_else(|| xlsb::invalid(format!("missing part {}", rel.target)))?;
                xlsb::styles(&bytes, &self.limits, &self.budget, &mut self.warnings)
            });
            return match read {
                Ok(styles) => Ok(Some(styles)),
                Err(Error::TooLarge(m)) => Err(Error::TooLarge(m)),
                Err(e) => {
                    self.warn(format!("skipped {}: {e}", rel.target));
                    Ok(None)
                }
            };
        }
        Ok(self.optional_xml(&rel.target.clone())?.map(Styles::read))
    }

    /// Reads a worksheet, handing each row to `each` in file order; an error from `each` stops the
    /// read and is returned. A damaged worksheet gives the rows before the damage and says so
    /// in [`SheetPart::damaged`] and in the warnings.
    pub fn sheet(&mut self, entry: &SheetEntry, mut each: impl FnMut(Row) -> Result<(), Error>) -> Result<SheetPart, Error> {
        let part = entry.part.clone().ok_or_else(|| Error::Invalid(format!("sheet \"{}\" has no part", entry.name)))?;
        if self.binary.is_some() {
            if let Some(types) = &self.binary {
                xlsb::check_type(types, &part, xlsb::WORKSHEET)?;
            }
            let strings = match self.binary_strings {
                Some(n) => n,
                None => self.shared_strings()?.len(),
            };
            // Formulas name sheets and functions through the workbook part.
            if self.binary_links.is_none() {
                self.workbook()?;
            }
            let bytes = self.required(&part)?;
            let links = self.binary_links.as_ref().and_then(Option::as_ref);
            let mut sheet = xlsb::worksheet(&bytes, strings, links, &self.limits, &self.budget, &mut self.warnings, &mut each)?;
            sheet.part = part;
            return Ok(sheet);
        }
        let bytes = self.required(&part)?;
        let rels = self.opc.rels(&part)?;
        let options = self.xml_options();
        let (root, err, rows) = sheet_rows(&bytes, &options, &mut each);
        drop(bytes);
        let damaged = match err {
            Some(Stop::Caller(e)) => return Err(e),
            Some(Stop::Xml(e)) => {
                self.warn(format!("sheet \"{}\" is damaged ({e}); kept {} rows", entry.name, rows.rows));
                Some(e.to_string())
            }
            None => None,
        };
        if rows.dropped > 0 {
            self.warn(format!("sheet \"{}\": {} cells or rows outside the 1,048,576 × 16,384 grid were dropped", entry.name, rows.dropped));
        }
        let mut sheet = SheetPart {
            part,
            root: root.unwrap_or_default(),
            rels,
            rows: rows.rows,
            dropped: rows.dropped,
            dropped_cells: rows.dropped_cells,
            damaged,
            ..SheetPart::default()
        };
        sheet.lift();
        Ok(sheet)
    }

    /// The comments of a worksheet read by [`Package::sheet`]; `None` when it has none.
    pub fn comments(&mut self, sheet: &SheetPart) -> Result<Option<Comments>, Error> {
        let Some(rel) = sheet.rels.first("comments").filter(|r| !r.external) else { return Ok(None) };
        Ok(self.optional_xml(&rel.target.clone())?.map(Comments::read))
    }

    /// The note shapes of a worksheet's legacy VML drawing: how its comments are shown.
    pub fn note_shapes(&mut self, sheet: &SheetPart) -> Result<Vec<NoteShape>, Error> {
        let Some(rel) = sheet.rels.first("vmlDrawing").filter(|r| !r.external) else { return Ok(Vec::new()) };
        Ok(self.optional_xml(&rel.target.clone())?.map(|v| NoteShape::read_all(&v)).unwrap_or_default())
    }

    /// The drawing part of a worksheet read by [`Package::sheet`]: its name, the drawing, and its
    /// relationships (charts, pictures). `None` when the sheet has none.
    pub fn drawing(&mut self, sheet: &SheetPart) -> Result<Option<(String, Drawing, Rels)>, Error> {
        let Some(rel) = sheet.rels.first("drawing").filter(|r| !r.external) else { return Ok(None) };
        let part = rel.target.clone();
        let Some(root) = self.optional_xml(&part)? else { return Ok(None) };
        let rels = self.rels(&part)?;
        Ok(Some((part, Drawing::read(&root), rels)))
    }

    /// The tables of a worksheet read by [`Package::sheet`], in the order of its `tableParts`
    /// (its `BrtListPart`s in a binary workbook), each with its part name. A table part that does
    /// not read is skipped with a warning.
    pub fn tables(&mut self, sheet: &SheetPart) -> Result<Vec<(String, Table)>, Error> {
        let mut out = Vec::new();
        if self.binary.is_some() {
            let rels = self.opc.rels(&sheet.part)?;
            for id in &sheet.features.table_parts {
                let Some(rel) = rels.by_id(id).filter(|r| !r.external && r.kind() == "table") else {
                    self.warn(format!("XLSB: {}: a table part relationship is missing", sheet.part));
                    continue;
                };
                let part = rel.target.clone();
                let read = self.binary_part(&part, xlsb::TABLE).and_then(|bytes| {
                    let links = self.binary_links.as_ref().and_then(Option::as_ref);
                    xlsb::table(&bytes, links, &self.limits, &self.budget, &mut self.warnings)
                });
                match read {
                    Ok(t) => out.push((part, t)),
                    Err(Error::TooLarge(m)) => return Err(Error::TooLarge(m)),
                    Err(e) => self.warn(format!("skipped {part}: {e}")),
                }
            }
            return Ok(out);
        }
        for id in &sheet.features.table_parts {
            let Some(rel) = sheet.rels.by_id(id).filter(|r| !r.external) else { continue };
            let part = rel.target.clone();
            match self.optional_xml(&part)?.map(|t| Table::read(&t)) {
                Some(Some(t)) => out.push((part, t)),
                Some(None) => self.warn(format!("skipped {part}: the table has no range")),
                None => {}
            }
        }
        Ok(out)
    }

    /// The pivot cache definition in `part` (a workbook relationship that
    /// [`Workbook::pivot_caches`] names). `None`, with a warning, when it is missing or does not
    /// read.
    pub fn pivot_cache(&mut self, part: &str) -> Result<Option<PivotCacheDefinition>, Error> {
        let Some(x) = self.optional_xml(part)? else { return Ok(None) };
        let def = PivotCacheDefinition::read(&x);
        if def.is_none() {
            self.warn(format!("{part}: a pivot cache this crate does not read (OLAP data, or not a cache definition)"));
        }
        Ok(def)
    }

    /// The records of the pivot cache in `cache_part`, one at a time, so a cache of any size is
    /// read without holding it. Nothing when it saved none.
    pub fn pivot_records(&mut self, cache_part: &str, mut each: impl FnMut(CacheRecord) -> Result<(), Error>) -> Result<(), Error> {
        let rels = self.opc.rels(cache_part)?;
        let Some(part) = rels.first("pivotCacheRecords").filter(|r| !r.external).map(|r| r.target.clone()) else { return Ok(()) };
        let Some(bytes) = self.opc.read(&part)? else {
            self.warn(format!("missing part {part}"));
            return Ok(());
        };
        let (_, err) = self.xml_options().parse_streaming_partial(&bytes, &["r"], |e| each(read_record(&e)).map_err(Stop::Caller));
        match err {
            Some(Stop::Caller(e)) => Err(e),
            Some(Stop::Xml(e)) if e.is_limit() => Err(e.into()),
            Some(Stop::Xml(e)) => {
                self.warn(format!("{part} is damaged ({e}); its records were read up to there"));
                Ok(())
            }
            None => Ok(()),
        }
    }

    /// The PivotTables of a worksheet read by [`Package::sheet`], each with its part name and
    /// the part of its cache: the one the table relates to, else the one `workbook` names by
    /// its `cacheId`. A part that does not read is skipped with a warning.
    pub fn pivot_tables(&mut self, workbook: &Workbook, sheet: &SheetPart) -> Result<Vec<(String, PivotTableDefinition, Option<String>)>, Error> {
        let mut out = Vec::new();
        for rel in sheet.rels.list.iter().filter(|r| r.kind() == "pivotTable" && !r.external) {
            let Some(x) = self.optional_xml(&rel.target)? else { continue };
            let Some(table) = PivotTableDefinition::read(&x) else {
                self.warn(format!("skipped {}: not a PivotTable with a location", rel.target));
                continue;
            };
            let own = self.opc.rels(&rel.target)?.first("pivotCacheDefinition").filter(|r| !r.external).map(|r| r.target.clone());
            let cache = match own {
                Some(c) => Some(c),
                None => {
                    let book = self.workbook_rels()?;
                    let entry = workbook.pivot_caches.iter().find(|c| Some(c.cache_id) == table.cache_id);
                    entry.and_then(|e| book.by_id(&e.rel_id)).filter(|r| !r.external).map(|r| r.target.clone())
                }
            };
            out.push((rel.target.clone(), table, cache));
        }
        Ok(out)
    }

    /// A chart part (`c:chartSpace`, or `cx:chartSpace` of an Office 2016 chart) through
    /// `craft-drawingml`. `None` when the part is missing or holds no chart it can read.
    pub fn chart(&mut self, part: &str) -> Result<Option<Chart>, Error> {
        let Some(bytes) = self.opc.read(part)? else {
            self.warn(format!("missing part {part}"));
            return Ok(None);
        };
        let chart = craft_drawingml::chart::read::read_chart_xml(&bytes).or_else(|| craft_drawingml::chart::chartex::read_chartex_xml(&bytes));
        if chart.is_none() {
            self.warn(format!("skipped {part}: not a chart that can be read"));
        }
        Ok(chart)
    }

    /// The workbook's theme (`a:theme`) through `craft-drawingml`; `None` when it has none.
    pub fn theme(&mut self) -> Result<Option<Theme>, Error> {
        let rels = self.workbook_rels()?;
        let Some(rel) = rels.first("theme").filter(|r| !r.external) else { return Ok(None) };
        let root = self.optional_xml(&rel.target.clone())?;
        Ok(root.map(|r| craft_drawingml::theme::read_theme(&mut craft_drawingml::part::NoSource, &r)))
    }

    /// The workbook's external links, one entry per [`Workbook::external_references`], so a
    /// formula's `[n]` is entry `n - 1`: the part's name and its link, `None` (with a warning)
    /// for a part that is missing or does not read.
    /// For a binary workbook these are the links read with its workbook part.
    pub fn external_links(&mut self, workbook: &Workbook) -> Result<Vec<(String, Option<ExternalLink>)>, Error> {
        let rels = self.workbook_rels()?;
        let mut out = Vec::with_capacity(workbook.external_references.len());
        for id in &workbook.external_references {
            let Some(rel) = rels.by_id(id).filter(|r| !r.external) else {
                self.warn(format!("external link {id}: the relationship is missing"));
                out.push((String::new(), None));
                continue;
            };
            let part = rel.target.clone();
            // The caller may reorder or replace the public relationship IDs. Reuse the
            // decoded part, not its former position, without charging its binary budget again.
            if let Some(link) = self.binary_external.as_ref().and_then(|read| read.get(&part)) {
                out.push((part, link.clone()));
                continue;
            }
            let link = match self.external_link(&part) {
                Ok(link) => link,
                Err(Error::TooLarge(m)) => return Err(Error::TooLarge(m)),
                Err(e) => {
                    self.warn(format!("skipped {part}: {e}"));
                    None
                }
            };
            if self.binary.is_some() {
                self.binary_external.get_or_insert_with(Default::default).insert(part.clone(), link.clone());
            }
            out.push((part, link));
        }
        Ok(out)
    }

    /// One external link part, `None` when it is missing.
    fn external_link(&mut self, part: &str) -> Result<Option<ExternalLink>, Error> {
        let rels = self.opc.rels(part)?;
        if let Some(types) = &self.binary {
            xlsb::check_type(types, part, xlsb::EXTERNAL_LINK)?;
            let Some(bytes) = self.opc.read(part)? else { return Ok(None) };
            return Ok(Some(xlsb::external_link(&bytes, &rels, &self.limits, &self.budget, &mut self.warnings)?.0));
        }
        Ok(self.optional_xml(part)?.map(|root| ExternalLink::read(&root, &rels)))
    }

    /// Reads each of a binary workbook's external link parts once: the unique links by part name
    /// and the formula metadata in reference order. A part that is missing or does not read is
    /// `None`, with a warning: formulas through it keep their saved results.
    #[allow(clippy::type_complexity)]
    fn read_binary_external_links(
        &mut self,
        wb: &Workbook,
    ) -> Result<(std::collections::BTreeMap<String, Option<ExternalLink>>, Vec<Option<xlsb::ExternalInfo>>), Error> {
        let rels = self.workbook_rels()?;
        let mut by_part: std::collections::BTreeMap<String, Option<ExternalLink>> = Default::default();
        let mut infos_by_part: std::collections::BTreeMap<String, Option<xlsb::ExternalInfo>> = Default::default();
        let mut infos = Vec::with_capacity(wb.external_references.len());
        for id in &wb.external_references {
            let Some(rel) = rels.by_id(id).filter(|r| !r.external) else {
                self.warn(format!("external link {id}: the relationship is missing"));
                infos.push(None);
                continue;
            };
            let part = rel.target.clone();
            if let Some(info) = infos_by_part.get(&part) {
                infos.push(info.clone());
                continue;
            }
            let read = (|| {
                if let Some(types) = &self.binary {
                    xlsb::check_type(types, &part, xlsb::EXTERNAL_LINK)?;
                }
                let bytes = self.required(&part)?;
                let part_rels = self.opc.rels(&part)?;
                xlsb::external_link(&bytes, &part_rels, &self.limits, &self.budget, &mut self.warnings)
            })();
            let (link, info) = match read {
                Ok((link, info)) => (Some(link), Some(info)),
                Err(Error::TooLarge(m)) => return Err(Error::TooLarge(m)),
                Err(e) => {
                    self.warn(format!("skipped {part}: {e}; formulas through it keep their saved results"));
                    (None, None)
                }
            };
            by_part.insert(part.clone(), link);
            infos_by_part.insert(part, info.clone());
            infos.push(info);
        }
        Ok((by_part, infos))
    }

    /// A part of a binary workbook, checked against its content type.
    fn binary_part(&mut self, part: &str, content_type: &str) -> Result<Vec<u8>, Error> {
        if let Some(types) = &self.binary {
            xlsb::check_type(types, part, content_type)?;
        }
        self.required(part)
    }

    /// Indexes the table parts of a binary workbook's worksheets, for the structured references
    /// in its formulas. A table part that does not read is left out with a warning: formulas
    /// using it keep their saved results.
    fn index_tables(&mut self, wb: &Workbook, links: &mut xlsb::Links) -> Result<(), Error> {
        for entry in wb.sheets.iter().filter(|e| e.kind == SheetKind::Worksheet) {
            let Some(part) = &entry.part else { continue };
            let rels = self.opc.rels(part)?;
            for rel in rels.list.iter().filter(|r| r.kind() == "table" && !r.external) {
                let read = self.binary_part(&rel.target, xlsb::TABLE).and_then(|bytes| xlsb::index_table(links, &bytes, &self.limits, &self.budget));
                match read {
                    Ok(()) => {}
                    Err(Error::TooLarge(m)) => return Err(Error::TooLarge(m)),
                    Err(e) => self.warn(format!("XLSB: {} could not be read ({e}); formulas using its table keep their saved results", rel.target)),
                }
            }
        }
        Ok(())
    }

    fn required(&mut self, part: &str) -> Result<Vec<u8>, Error> {
        self.opc.read(part)?.ok_or_else(|| Error::Invalid(format!("missing part {part}")))
    }
}

/// The options every part is read with, under `limits`.
pub(crate) fn part_options(limits: craft_xml::Limits) -> Options<'static> {
    Options { unknown_entity: UnknownEntity::Literal, ..Options::canonical(&crate::ns::CANONICAL) }.with_limits(limits)
}

/// Streams the rows of worksheet XML `bytes` to `each` in file order: the root (its
/// `sheetData` without rows), why the read stopped, and the row reader's counts. The fast path
/// is tried first; whatever it can't vouch for is read the slow way, with the same result.
pub(crate) fn sheet_rows(
    bytes: &[u8],
    options: &Options<'static>,
    each: &mut impl FnMut(Row) -> Result<(), Error>,
) -> (Option<El>, Option<Stop>, RowReader) {
    let mut skip = 0;
    if let Some(fast) = crate::fast_rows::prepare(bytes, options) {
        // The rest of the part first: rows are handed out only once it has read cleanly with
        // no row of its own, so a damaged part or a second `sheetData` goes the slow way.
        let mut more_rows = false;
        let (root, err) = options.parse_streaming_partial(&fast.tree(), &["row"], |_| {
            more_rows = true;
            Ok::<(), Stop>(())
        });
        if err.is_none() && !more_rows {
            match fast.rows(each) {
                Err(e) => return (root, Some(Stop::Caller(e)), RowReader::default()),
                Ok(crate::fast_rows::Outcome::Done(rows)) => return (root, None, rows),
                Ok(crate::fast_rows::Outcome::Fallback { delivered }) => skip = delivered,
            }
        }
    }
    slow_rows(bytes, options, each, skip)
}

/// [`sheet_rows`] with the tree reader alone, leaving out the first `skip` rows.
pub(crate) fn slow_rows(
    bytes: &[u8],
    options: &Options<'_>,
    each: &mut impl FnMut(Row) -> Result<(), Error>,
    skip: usize,
) -> (Option<El>, Option<Stop>, RowReader) {
    let mut rows = RowReader::default();
    let mut seen = 0usize;
    let (root, err) = options.parse_streaming_partial(bytes, &["row"], |e| match rows.row(&e) {
        Some(row) => {
            seen += 1;
            if seen <= skip { Ok(()) } else { each(row).map_err(Stop::Caller) }
        }
        None => Ok(()),
    });
    (root, err, rows)
}

/// Why a streamed worksheet stopped: the XML, or the caller.
pub(crate) enum Stop {
    Xml(craft_xml::Error),
    Caller(Error),
}

impl From<craft_xml::Error> for Stop {
    fn from(e: craft_xml::Error) -> Self {
        Stop::Xml(e)
    }
}
