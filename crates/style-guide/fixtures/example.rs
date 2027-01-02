//! Original sample made for craft-libs #8211. Its names and palette were authored for this example.
//! No themes, assets, or fonts from another application are included.

use craft_opc::{PackageOut, RelsOut};

pub const MANIFEST: &[u8] = include_bytes!("style-guide.json");

pub fn theme_package(xml: &[u8]) -> Result<Vec<u8>, craft_opc::Error> {
    const PART: &str = "theme/theme/theme1.xml";
    let mut package = PackageOut::default();
    package.xml_part(PART, "application/vnd.openxmlformats-officedocument.theme+xml", xml.to_vec());
    let mut links = RelsOut::default();
    links.add("officeDocument", PART, false);
    package.rels("", &links);
    package.finish()
}

pub fn house_theme() -> Result<Vec<u8>, craft_opc::Error> {
    theme_package(HOUSE_THEME_XML.as_bytes())
}

// Theme metadata names installed faces. The fixture needs no font files.
pub const HOUSE_THEME_XML: &str = r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="Orchard Studio">
  <a:themeElements>
    <a:clrScheme name="Orchard palette">
      <a:dk1><a:srgbClr val="222A22"/></a:dk1><a:lt1><a:srgbClr val="FAF8EE"/></a:lt1>
      <a:dk2><a:srgbClr val="524A37"/></a:dk2><a:lt2><a:srgbClr val="E4E8D3"/></a:lt2>
      <a:accent1><a:srgbClr val="49734D"/></a:accent1><a:accent2><a:srgbClr val="AA653C"/></a:accent2>
      <a:accent3><a:srgbClr val="637B8E"/></a:accent3><a:accent4><a:srgbClr val="9B716D"/></a:accent4>
      <a:accent5><a:srgbClr val="8C873F"/></a:accent5><a:accent6><a:srgbClr val="7D6552"/></a:accent6>
      <a:hlink><a:srgbClr val="3E627C"/></a:hlink><a:folHlink><a:srgbClr val="785C74"/></a:folHlink>
    </a:clrScheme>
    <a:fontScheme name="Orchard typography">
      <a:majorFont><a:latin typeface="Source Serif 4"/><a:ea typeface=""/><a:cs typeface=""/></a:majorFont>
      <a:minorFont><a:latin typeface="Source Sans 3"/><a:ea typeface=""/><a:cs typeface=""/></a:minorFont>
    </a:fontScheme>
    <a:fmtScheme name="Orchard formats">
      <a:fillStyleLst>
        <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
        <a:solidFill><a:schemeClr val="phClr"><a:lumMod val="80000"/></a:schemeClr></a:solidFill>
        <a:solidFill><a:schemeClr val="phClr"><a:lumMod val="60000"/></a:schemeClr></a:solidFill>
      </a:fillStyleLst>
      <a:lnStyleLst>
        <a:ln w="6350"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln>
        <a:ln w="12700"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln>
        <a:ln w="25400"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln>
      </a:lnStyleLst>
      <a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst>
      <a:bgFillStyleLst>
        <a:solidFill><a:schemeClr val="lt1"/></a:solidFill>
        <a:solidFill><a:schemeClr val="lt2"/></a:solidFill>
        <a:solidFill><a:schemeClr val="dk2"/></a:solidFill>
      </a:bgFillStyleLst>
    </a:fmtScheme>
  </a:themeElements>
</a:theme>"#;
