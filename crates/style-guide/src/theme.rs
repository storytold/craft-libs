use craft_drawingml::color::SchemeSlot;
use craft_drawingml::ns::NS_A;
use craft_drawingml::part::NoSource;
use craft_drawingml::theme::read_theme;
use craft_opc::{LazyPackage, Limits};
use craft_xml::{Canonical, Doctype, Options};

use crate::GuideTheme;

const LIMITS: Limits = Limits::new(256, 8 << 20, 12 << 20);
const NAMES: Canonical<'static> = Canonical::new(&[("a", NS_A), ("a", "http://purl.oclc.org/ooxml/drawingml/main")]);

pub(crate) fn parse(bytes: &[u8]) -> Result<GuideTheme, String> {
    let mut package = LazyPackage::open(bytes, &LIMITS).map_err(|error| error.to_string())?;
    let relationships = package.rels("").map_err(|error| error.to_string())?;
    let theme_part = relationships.first("officeDocument").filter(|rel| !rel.external).ok_or("the package has no internal theme relationship")?;
    let options = Options { doctype: Doctype::Reject, ..Options::canonical(&NAMES).strict() };
    let root = package
        .read_xml(&theme_part.target, &options)
        .map_err(|error| error.to_string())?
        .filter(|root| root.is("a:theme"))
        .ok_or("the package's main part is missing or is not a DrawingML theme")?;
    let elements = root.child("a:themeElements").ok_or("the theme has no themeElements")?;
    let colors = elements.child("a:clrScheme").ok_or("the theme has no color scheme")?;
    for slot in SchemeSlot::THEME {
        let slot_name = format!("a:{}", slot.xml_name());
        if colors.child(slot_name.as_str()).and_then(craft_drawingml::read::color).is_none() {
            return Err(format!("the theme has no valid {} color", slot.xml_name()));
        }
    }
    let fonts = elements.child("a:fontScheme").ok_or("the theme has no font scheme")?;
    for role in ["a:majorFont", "a:minorFont"] {
        let latin = fonts.child(role).and_then(|font| font.child("a:latin")).and_then(|latin| latin.attr("typeface"));
        if latin.is_none_or(|name| name.trim().is_empty()) {
            return Err(format!("the theme has no Latin typeface for {}", &role[2..]));
        }
    }
    let theme = read_theme(&mut NoSource, &root);
    Ok(GuideTheme { name: theme.name, colors: theme.colors, fonts: theme.fonts, sys_colors: theme.sys_colors })
}
