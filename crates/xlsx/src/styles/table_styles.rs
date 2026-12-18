//! Qualified SpreadsheetML table styles and their referenced differential formats.

use std::collections::{BTreeMap, BTreeSet};

use craft_xml::{El, Node, XML_NS};

use super::{NumFmt, set};
use crate::ns::{MAIN, MAIN_STRICT, MC, PREFIX_LISTS};

/// A named table or pivot style in the styles part.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TableStyle {
    pub name: String,
    pub table: Option<bool>,
    pub pivot: Option<bool>,
    pub elements: Vec<TableStyleElement>,
}

impl TableStyle {
    /// A style named `name`, with no table or pivot flag and no elements.
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into(), table: None, pivot: None, elements: Vec::new() }
    }
}

/// Formatting and band size for a region of a custom style.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TableStyleElement {
    pub kind: String,
    pub size: Option<u32>,
    /// Index in the source differential-format list, when the format exists.
    pub dxf_id: Option<u32>,
}

impl TableStyleElement {
    /// An element of type `kind`, with no band size and no format.
    pub fn new(kind: impl Into<String>) -> Self {
        Self { kind: kind.into(), size: None, dxf_id: None }
    }
}

/// Custom styles and the original XML of the differential formats they reference.
///
/// Use [Self::read] on qualified XML, before canonicalization discards unknown
/// namespaces. [`crate::Package::styles`] and [`Styles::root`](crate::Styles::root)
/// are canonicalized, so they cannot supply it; see [Self::read] for how to get it.
/// The application controls format ID allocation and model mapping.
#[derive(Clone, Debug, PartialEq)]
pub struct TableStyles {
    pub default_table: Option<String>,
    pub default_pivot: Option<String>,
    pub styles: Vec<TableStyle>,
    dxfs: BTreeMap<u32, El>,
    dxf_namespaces: BTreeMap<String, String>,
    dxf_compatibility: Vec<(String, String)>,
}

fn namespace<'a>(element: &'a El, prefix: &str) -> Option<&'a str> {
    element.ns_decls().find_map(|(key, uri)| (key == prefix).then_some(uri))
}

fn is_main<'a>(element: &El, local: &str, inherited: impl FnOnce(&str) -> Option<&'a str>) -> bool {
    let prefix = element.prefix();
    element.local() == local && matches!(namespace(element, prefix).or_else(|| inherited(prefix)), Some(MAIN | MAIN_STRICT))
}

fn transitional(uri: &str) -> &str {
    if uri == MAIN_STRICT { MAIN } else { uri }
}

fn normalize_dxf_namespaces(element: &mut El) {
    for (name, uri) in &mut element.attrs {
        if uri == MAIN_STRICT && (name == "xmlns" || name.starts_with("xmlns:")) {
            MAIN.clone_into(uri);
        }
    }
    for child in element.elements_mut() {
        normalize_dxf_namespaces(child);
    }
}

type Bindings<'a> = BTreeMap<&'a str, &'a str>;
type Compatibility<'a> = BTreeMap<&'static str, BTreeSet<(&'a str, Option<&'a str>)>>;

fn collect_directives<'a>(element: &'a El, bindings: &Bindings<'a>, rules: &mut Compatibility<'a>) {
    for (attribute, value) in &element.attrs {
        let Some((prefix, local)) = attribute.split_once(':') else { continue };
        if bindings.get(prefix) != Some(&MC) {
            continue;
        }
        let Some(&name) = PREFIX_LISTS.iter().find(|name| name.strip_prefix("mc:") == Some(local)) else { continue };
        let prefix_list = matches!(name, "mc:Ignorable" | "mc:MustUnderstand");
        for token in value.split_whitespace() {
            let target = if prefix_list { Some((token, None)) } else { token.split_once(':').map(|(p, local)| (p, Some(local))) };
            let Some((prefix, local)) = target else { continue };
            let uri = if prefix == "xml" { Some(XML_NS) } else { bindings.get(prefix).copied() };
            if let Some(uri) = uri.filter(|uri| !uri.is_empty() && *uri != MC) {
                rules.entry(name).or_default().insert((uri, local));
            }
        }
    }
}

fn dxf_list_context(root: &El, list: Option<&El>, has_dxfs: bool) -> (BTreeMap<String, String>, Vec<(String, String)>) {
    let root_bindings: Bindings<'_> = root.ns_decls().collect();
    let mut list_bindings = root_bindings.clone();
    list_bindings.extend(list.into_iter().flat_map(El::ns_decls));
    let mut output: BTreeMap<_, _> = list_bindings.iter().map(|(&prefix, &uri)| (prefix.to_owned(), uri.to_owned())).collect();

    let mut rules = Compatibility::new();
    if has_dxfs {
        collect_directives(root, &root_bindings, &mut rules);
        if let Some(list) = list {
            collect_directives(list, &list_bindings, &mut rules);
        }
    }
    if rules.is_empty() {
        return (output, Vec::new());
    }

    // Each token was resolved where declared. Reuse compatible output bindings,
    // and add aliases without rebinding any prefixes used by the retained XML.
    let mut prefixes: BTreeMap<_, _> = output
        .iter()
        .filter(|(prefix, uri)| !prefix.is_empty() && !uri.is_empty())
        .map(|(prefix, uri)| (transitional(uri).to_owned(), prefix.clone()))
        .collect();
    prefixes.insert(XML_NS.to_owned(), "xml".to_owned());
    let mut next_alias = 1;
    let mut prefix_for = |uri: &str| {
        let uri = transitional(uri);
        prefixes
            .entry(uri.to_owned())
            .or_insert_with(|| {
                let alias = if uri == MC && !output.contains_key("mc") {
                    "mc".to_owned()
                } else {
                    loop {
                        let candidate = format!("dxmc{next_alias}");
                        next_alias += 1;
                        if !output.contains_key(&candidate) {
                            break candidate;
                        }
                    }
                };
                output.insert(alias.clone(), uri.to_owned());
                alias
            })
            .clone()
    };
    let mc = prefix_for(MC);
    let attrs = rules
        .into_iter()
        .filter_map(|(name, tokens)| {
            let value = tokens
                .into_iter()
                .map(|(uri, local)| {
                    let prefix = prefix_for(uri);
                    match local {
                        Some(local) => format!("{prefix}:{local}"),
                        None => prefix,
                    }
                })
                .collect::<Vec<_>>()
                .join(" ");
            Some((format!("{mc}:{}", name.strip_prefix("mc:")?), value))
        })
        .collect();
    (output, attrs)
}

impl TableStyles {
    /// Reads custom styles from a qualified Transitional or Strict styles part.
    /// The input must retain the original prefix declarations, as [craft_xml::parse]
    /// does. A tree read with [`crate::Package::xml_options`], which is what
    /// [`crate::Package::styles`] uses, has lost them: this returns `None` for it, the
    /// same as for a part with no table-style settings.
    ///
    /// To get a qualified tree from a package, find the styles target with
    /// `package.workbook_rels()?.first("styles")`, read its bytes with
    /// `package.opc().read(&rel.target)?`, and pass them to [craft_xml::parse].
    ///
    /// `None` means the part has no `tableStyles` collection, or one with neither
    /// named styles nor a default. A collection with only `defaultTableStyle` or
    /// `defaultPivotStyle` gives those defaults and no styles.
    pub fn read(root: &El) -> Option<Self> {
        if !is_main(root, "styleSheet", |_| None) {
            return None;
        }
        let root_ns = |prefix: &str| namespace(root, prefix);
        let collection = root.elements().find(|e| is_main(e, "tableStyles", root_ns))?;
        let collection_ns = |prefix: &str| namespace(collection, prefix).or_else(|| root_ns(prefix));
        let dxf_list = root.elements().find(|e| is_main(e, "dxfs", root_ns));
        let dxf_ns = |prefix: &str| dxf_list.and_then(|e| namespace(e, prefix)).or_else(|| root_ns(prefix));
        let source_dxfs: Vec<_> = dxf_list.into_iter().flat_map(El::elements).filter(|e| is_main(e, "dxf", dxf_ns)).collect();
        let mut dxfs = BTreeMap::new();
        let mut styles = Vec::new();
        for source in collection.elements().filter(|e| is_main(e, "tableStyle", collection_ns)) {
            let Some(name) = source.attr("name").filter(|name| !name.is_empty()) else { continue };
            let style_ns = |prefix: &str| namespace(source, prefix).or_else(|| collection_ns(prefix));
            let mut elements = Vec::new();
            for element in source.elements().filter(|e| is_main(e, "tableStyleElement", style_ns)) {
                let Some(kind) = element.attr("type") else { continue };
                let size = element.attr_u32("size");
                let source_id = element.attr("dxfId");
                let dxf_id = element.attr_u32("dxfId").and_then(|id| {
                    let dxf = source_dxfs.get(id as usize)?;
                    dxfs.entry(id).or_insert_with(|| (**dxf).clone());
                    Some(id)
                });
                if source_id.is_some() && dxf_id.is_none() && size.is_none() {
                    continue;
                }
                elements.push(TableStyleElement { kind: kind.to_owned(), size, dxf_id });
            }
            styles.push(TableStyle { name: name.to_owned(), table: source.attr_bool("table"), pivot: source.attr_bool("pivot"), elements });
        }
        let default_table = collection.attr("defaultTableStyle").map(str::to_owned);
        let default_pivot = collection.attr("defaultPivotStyle").map(str::to_owned);
        if styles.is_empty() && default_table.is_none() && default_pivot.is_none() {
            return None;
        }
        let (dxf_namespaces, dxf_compatibility) = dxf_list_context(root, dxf_list, !dxfs.is_empty());
        Some(Self { default_table, default_pivot, styles, dxfs, dxf_namespaces, dxf_compatibility })
    }

    /// The inline SpreadsheetML number format as written. An ID with no code is
    /// retained, even when it cannot be resolved.
    pub fn dxf_number_format(&self, source_id: u32) -> Option<NumFmt> {
        let dxf = self.dxfs.get(&source_id)?;
        let position = self.number_format_position(dxf)?;
        match &dxf.children[position] {
            Node::El(format) => Some(NumFmt::read(format)),
            _ => None,
        }
    }

    fn number_format_position(&self, dxf: &El) -> Option<usize> {
        let scope = |prefix: &str| namespace(dxf, prefix).or_else(|| self.dxf_namespaces.get(prefix).map(String::as_str));
        dxf.children.iter().position(|node| matches!(node, Node::El(e) if is_main(e, "numFmt", scope)))
    }

    /// Makes a Transitional DXF list carrying the prefixes needed by [Self::dxf_element].
    /// Append the output DXFs in the application's assigned order, and then set the count.
    pub fn dxf_list_element(&self) -> El {
        let mut list = El::new("dxfs").with_attr("xmlns", MAIN);
        for (prefix, uri) in &self.dxf_namespaces {
            if !prefix.is_empty() {
                list.set_attr(&format!("xmlns:{prefix}"), transitional(uri));
            }
        }
        list.attrs.extend(self.dxf_compatibility.iter().cloned());
        list
    }

    /// Copies a referenced format into [Self::dxf_list_element]. Supply an assigned ID and
    /// code only to rewrite a resolved SpreadsheetML number format. Other qualified
    /// children and unresolved IDs are preserved.
    pub fn dxf_element(&self, source_id: u32, number_format: Option<(u32, &str)>) -> Option<El> {
        let mut dxf = self.dxfs.get(&source_id)?.clone();
        if let Some((id, code)) = number_format
            && let Some(position) = self.number_format_position(&dxf)
            && let Node::El(format) = &mut dxf.children[position]
        {
            format.set_attr("numFmtId", id);
            format.set_attr("formatCode", code);
        }
        normalize_dxf_namespaces(&mut dxf);
        let default = self.dxf_namespaces.get("").map_or("", |uri| transitional(uri));
        if default != MAIN && namespace(&dxf, "").is_none() {
            dxf.set_attr("xmlns", default);
        }
        Some(dxf)
    }

    /// Writes the custom styles for a Transitional styles part, using caller
    /// supplied output indexes. An unmapped reference leaves its stripe size.
    pub fn to_el(&self, mut dxf_id: impl FnMut(u32) -> Option<u32>) -> El {
        let mut list = El::new("tableStyles").with_attr("count", self.styles.len());
        set(&mut list, "defaultTableStyle", self.default_table.clone());
        set(&mut list, "defaultPivotStyle", self.default_pivot.clone());
        for style in &self.styles {
            let mut e = El::new("tableStyle").with_attr("name", &style.name).with_attr("count", style.elements.len());
            set(&mut e, "table", style.table.map(|flag| u8::from(flag).to_string()));
            set(&mut e, "pivot", style.pivot.map(|flag| u8::from(flag).to_string()));
            for element in &style.elements {
                let mut child = El::new("tableStyleElement").with_attr("type", &element.kind);
                set(&mut child, "dxfId", element.dxf_id.and_then(&mut dxf_id).map(|id| id.to_string()));
                set(&mut child, "size", element.size.map(|size| size.to_string()));
                e.push(child);
            }
            list.push(e);
        }
        list
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BorderStyle, ColorSource, Fill, Styles};

    #[test]
    fn qualified_table_styles_remap_dxfs_without_losing_unresolved_formats_or_bands() -> Result<(), Box<dyn std::error::Error>> {
        for main in [MAIN, MAIN_STRICT] {
            let xml = format!(
                r#"<s:styleSheet xmlns:s="{main}" xmlns="urn:unqualified" xmlns:f="urn:root-extension">
                  <f:tableStyles/>
                  <s:dxfs xmlns:x="urn:list-extension">
                    <f:dxf/>
                    <s:dxf xmlns:f="urn:dxf-extension">
                      <f:numFmt numFmtId="988" formatCode="foreign"/>
                      <s:numFmt numFmtId="164"/>
                      <x:extra f:tag="kept"/>
                      <extraDefault/>
                    </s:dxf>
                    <s:dxf><s:numFmt numFmtId="165" formatCode="0.000"/></s:dxf>
                  </s:dxfs>
                  <s:tableStyles defaultTableStyle="Custom" defaultPivotStyle="Pivot">
                    <f:tableStyle name="Foreign"/>
                    <s:tableStyle name="Custom" table="1" pivot="0">
                      <s:tableStyleElement type="wholeTable" dxfId="0"/>
                      <s:tableStyleElement type="headerRow" dxfId="1"/>
                      <s:tableStyleElement type="firstRowStripe" size="4" dxfId="99"/>
                      <s:tableStyleElement type="secondRowStripe" size="3" dxfId="invalid"/>
                      <s:tableStyleElement type="firstColumnStripe" size="2"/>
                      <f:tableStyleElement type="foreign"/>
                    </s:tableStyle>
                  </s:tableStyles>
                </s:styleSheet>"#
            );
            let root = craft_xml::parse(xml.as_bytes())?;
            let styles = TableStyles::read(&root).ok_or("custom table styles")?;
            assert_eq!(styles.default_table.as_deref(), Some("Custom"));
            assert_eq!(styles.default_pivot.as_deref(), Some("Pivot"));
            assert_eq!(styles.styles.len(), 1);
            let style = &styles.styles[0];
            assert_eq!((style.name.as_str(), style.table, style.pivot), ("Custom", Some(true), Some(false)));
            assert_eq!(
                style.elements.iter().map(|e| (e.dxf_id, e.size)).collect::<Vec<_>>(),
                [(Some(0), None), (Some(1), None), (None, Some(4)), (None, Some(3)), (None, Some(2))]
            );
            assert_eq!(styles.dxf_number_format(0), Some(NumFmt { id: Some(164), code: None }));
            assert!(styles.dxf_element(99, None).is_none());

            let retained = styles.dxf_element(0, None).ok_or("unresolved format")?;
            assert_eq!(retained.attr("xmlns"), Some("urn:unqualified"));
            assert_eq!(retained.attr("xmlns:f"), Some("urn:dxf-extension"));
            assert_eq!(retained.child("f:numFmt").and_then(|e| e.attr_u32("numFmtId")), Some(988));
            assert_eq!(retained.child("x:extra").and_then(|e| e.attr("f:tag")), Some("kept"));

            let mut list = styles.dxf_list_element().with_attr("count", 2);
            assert!(list.attrs.iter().all(|(name, _)| !name.contains("Ignorable") && !name.contains("ProcessContent")));
            assert_eq!(list.attr("xmlns:s"), Some(MAIN));
            assert_eq!(list.attr("xmlns:x"), Some("urn:list-extension"));
            list.push(styles.dxf_element(1, Some((177, "0.000"))).ok_or("resolved format")?);
            list.push(retained);
            let mut output = El::new("styleSheet").with_attr("xmlns", MAIN);
            output.push(list);
            output.push(styles.to_el(|source| match source {
                0 => Some(1),
                1 => Some(0),
                _ => None,
            }));
            let parsed = craft_xml::parse(output.to_xml().as_bytes())?;
            let reopened = TableStyles::read(&parsed).ok_or("reopened custom styles")?;
            assert_eq!(
                reopened.styles[0].elements.iter().map(|e| (e.dxf_id, e.size)).collect::<Vec<_>>(),
                [(Some(1), None), (Some(0), None), (None, Some(4)), (None, Some(3)), (None, Some(2))]
            );
            assert_eq!(reopened.dxf_number_format(1), Some(NumFmt { id: Some(164), code: None }));
            assert_eq!(reopened.dxf_number_format(0), Some(NumFmt { id: Some(177), code: Some("0.000".into()) }));
        }
        Ok(())
    }

    #[test]
    fn fresh_dxf_list_keeps_compatibility_rules_under_shadowed_prefixes() -> Result<(), Box<dyn std::error::Error>> {
        let xml = format!(
            r#"<s:styleSheet xmlns:s="{MAIN}" xmlns:m="{MC}" xmlns:f="urn:root"
                 m:Ignorable="f" m:ProcessContent="f:wrapper" m:PreserveAttributes="f:mark">
               <s:dxfs xmlns:f="urn:list" xmlns:m="urn:shadowed-mc" xmlns:n="{MC}" xmlns:dxmc1="urn:retained"
                  n:Ignorable="f" n:PreserveElements="f:extra" n:MustUnderstand="s" m:Ignorable="dxmc1">
                 <s:dxf><s:numFmt numFmtId="164"/><f:extra dxmc1:mark="retained"/>
                   <r:wrapper xmlns:r="urn:root" r:mark="yes"><s:font/></r:wrapper></s:dxf>
               </s:dxfs>
               <s:tableStyles><s:tableStyle name="Custom"><s:tableStyleElement type="wholeTable" dxfId="0"/></s:tableStyle></s:tableStyles>
             </s:styleSheet>"#
        );
        let styles = TableStyles::read(&craft_xml::parse(xml.as_bytes())?).ok_or("custom styles")?;
        let mut list = styles.dxf_list_element().with_attr("count", 1);
        list.push(styles.dxf_element(0, None).ok_or("retained dxf")?);
        let mut fresh = El::new("styleSheet").with_attr("xmlns", MAIN);
        fresh.push(list);
        fresh.push(styles.to_el(Some));
        let output = craft_xml::parse(fresh.to_xml().as_bytes())?;
        let list = output.child("dxfs").ok_or("fresh dxf list")?;
        let values = |local: &str| -> BTreeSet<(&str, Option<&str>)> {
            list.attrs
                .iter()
                .filter(|(name, _)| name.split_once(':').is_some_and(|(prefix, name)| name == local && namespace(list, prefix) == Some(MC)))
                .flat_map(|(_, value)| value.split_whitespace())
                .filter_map(|value| {
                    let (prefix, local) = value.split_once(':').map_or((value, None), |(prefix, local)| (prefix, Some(local)));
                    namespace(list, prefix).map(|uri| (uri, local))
                })
                .collect()
        };
        assert_eq!(values("Ignorable"), BTreeSet::from([("urn:root", None), ("urn:list", None)]));
        assert_eq!(values("ProcessContent"), BTreeSet::from([("urn:root", Some("wrapper"))]));
        assert_eq!(values("PreserveAttributes"), BTreeSet::from([("urn:root", Some("mark"))]));
        assert_eq!(values("PreserveElements"), BTreeSet::from([("urn:list", Some("extra"))]));
        assert_eq!(values("MustUnderstand"), BTreeSet::from([(MAIN, None)]));
        assert_eq!(namespace(list, "f"), Some("urn:list"));
        assert_eq!(namespace(list, "m"), Some("urn:shadowed-mc"));
        assert_eq!(namespace(list, "dxmc1"), Some("urn:retained"));
        let dxf = list.child("s:dxf").ok_or("qualified DXF")?;
        assert_eq!(dxf.child("f:extra").and_then(|e| e.attr("dxmc1:mark")), Some("retained"));
        let wrapper = dxf.child("r:wrapper").ok_or("preserved wrapper")?;
        assert_eq!(namespace(wrapper, "r"), Some("urn:root"));
        assert_eq!(wrapper.attr("r:mark"), Some("yes"));
        let reopened = TableStyles::read(&output).ok_or("reopened styles")?;
        assert_eq!(reopened.dxf_number_format(0), Some(NumFmt { id: Some(164), code: None }));
        Ok(())
    }

    #[test]
    fn defaults_only_collection_round_trips() -> Result<(), Box<dyn std::error::Error>> {
        let xml = format!(
            r#"<styleSheet xmlns="{MAIN}"><tableStyles count="0" defaultTableStyle="TableStyleMedium2" defaultPivotStyle="PivotStyleLight16"/></styleSheet>"#
        );
        let styles = TableStyles::read(&craft_xml::parse(xml.as_bytes())?).ok_or("defaults")?;
        assert!(styles.styles.is_empty());
        assert_eq!(styles.default_table.as_deref(), Some("TableStyleMedium2"));
        assert_eq!(styles.default_pivot.as_deref(), Some("PivotStyleLight16"));
        let mut output = El::new("styleSheet").with_attr("xmlns", MAIN);
        output.push(styles.to_el(Some));
        let reopened = TableStyles::read(&craft_xml::parse(output.to_xml().as_bytes())?).ok_or("reopened defaults")?;
        assert_eq!(reopened.default_table.as_deref(), Some("TableStyleMedium2"));
        assert_eq!(reopened.default_pivot.as_deref(), Some("PivotStyleLight16"));
        let bare = format!(r#"<styleSheet xmlns="{MAIN}"><tableStyles count="0"/></styleSheet>"#);
        assert!(TableStyles::read(&craft_xml::parse(bare.as_bytes())?).is_none());
        Ok(())
    }

    #[test]
    fn custom_palette_does_not_color_automatic_border_and_fill() -> Result<(), Box<dyn std::error::Error>> {
        let xml = format!(
            r#"<styleSheet xmlns="{MAIN}">
                 <fills><fill><patternFill patternType="solid"><fgColor indexed="64"/><bgColor indexed="65"/></patternFill></fill></fills>
                 <borders><border><left style="thin"><color indexed="64"/></left></border></borders>
                 <colors><indexedColors>{}</indexedColors></colors>
               </styleSheet>"#,
            r#"<rgbColor rgb="FF123456"/>"#.repeat(66)
        );
        let root = craft_xml::parse(xml.as_bytes())?;
        assert!(TableStyles::read(&root).is_none());
        let mut styles = Styles::read(root);
        assert_eq!(styles.palette().len(), 64);
        styles.indexed_colors.extend([0xAA_BBCC, 0x11_2233]);
        let saved = craft_xml::parse(&styles.to_xml())?;
        let palette = saved.path(&["colors", "indexedColors"]).ok_or("saved palette")?;
        assert_eq!(palette.children("rgbColor").count(), 64);
        let reopened = Styles::read(saved);
        for current in [&styles, &reopened] {
            let edge = current.borders[0].left.ok_or("left border")?;
            assert_eq!(edge.style, BorderStyle::Thin);
            let Fill::Pattern(fill) = &current.fills[0] else { return Err("pattern fill".into()) };
            for (color, index) in [(edge.color, 64), (fill.fg, 64), (fill.bg, 65)] {
                let color = color.ok_or("indexed color")?;
                assert_eq!(color.source, ColorSource::Indexed(index));
                assert_eq!(color.rgb(&current.indexed_colors), None);
            }
            assert_eq!(current.palette().get(63), Some(&0x12_3456));
        }
        let blank = craft_xml::parse(format!(r#"<styleSheet xmlns="{MAIN}"/>"#).as_bytes())?;
        assert!(TableStyles::read(&blank).is_none());
        let blank = Styles::read(blank);
        assert_eq!(blank.palette(), crate::DEFAULT_PALETTE.as_slice());
        assert!(craft_xml::parse(&blank.to_xml())?.child("colors").is_none());
        Ok(())
    }
}
