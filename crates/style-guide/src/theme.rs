use std::collections::BTreeMap;

use craft_drawingml::color::{self, ColorScheme, ColorTransform, Rgba, SchemeSlot};
use craft_drawingml::ns::NS_A;
use craft_drawingml::part::NoSource;
use craft_drawingml::read;
use craft_drawingml::style::{ColorBase, ColorRef};
use craft_drawingml::theme::read_theme;
use craft_opc::{LazyPackage, Limits};
use craft_xml::{Canonical, Doctype, El, Options, value};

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
    let mut definitions = BTreeMap::new();
    for slot in SchemeSlot::THEME {
        let slot_name = format!("a:{}", slot.xml_name());
        let color =
            colors.child(slot_name.as_str()).and_then(palette_color).ok_or_else(|| format!("the theme has no valid {} color", slot.xml_name()))?;
        definitions.insert(slot, color);
    }
    let fonts = elements.child("a:fontScheme").ok_or("the theme has no font scheme")?;
    for role in ["a:majorFont", "a:minorFont"] {
        let latin = fonts.child(role).and_then(|font| font.child("a:latin")).and_then(|latin| latin.attr("typeface"));
        if latin.is_none_or(|name| name.trim().is_empty()) {
            return Err(format!("the theme has no Latin typeface for {}", &role[2..]));
        }
    }
    let mut theme = read_theme(&mut NoSource, &root);
    // Resolve the palette's own transforms before the app resolves any role against it.
    for slot in SchemeSlot::THEME {
        let color = resolve_slot(slot, &definitions, &theme.colors, definitions.len())
            .ok_or_else(|| format!("the theme's {} color has a circular or unresolved reference", slot.xml_name()))?;
        theme.colors.set(slot, color);
    }
    Ok(GuideTheme { name: theme.name, colors: theme.colors, fonts: theme.fonts, sys_colors: theme.sys_colors })
}

fn palette_color(slot: &El) -> Option<ColorRef> {
    let mut children = slot.elements();
    let element = children.next()?;
    if children.next().is_some() {
        return None;
    }
    let val = element.attr("val");
    let valid = match element.name.as_str() {
        "a:srgbClr" => val.is_some_and(hex_rgb),
        "a:sysClr" => val.is_some_and(color::is_system_name) && element.attr("lastClr").is_none_or(hex_rgb),
        "a:prstClr" => val.and_then(color::preset).is_some(),
        "a:schemeClr" => val.and_then(SchemeSlot::from_xml).is_some_and(|slot| slot != SchemeSlot::PhClr),
        "a:scrgbClr" => ["r", "g", "b"].iter().all(|name| read::pct(element, name).is_some()),
        "a:hslClr" => {
            read::ang(element, "hue").is_some_and(|h| (0.0..360.0).contains(&h))
                && ["sat", "lum"].iter().all(|name| read::pct(element, name).is_some())
        }
        _ => false,
    };
    if !valid {
        return None;
    }
    // The general reader bounds its work and tolerates lossy numbers. A guide must
    // not promise a palette that would be truncated or silently clamped.
    for (index, modifier) in element.elements().enumerate() {
        if index >= read::MAX_COLOR_TRANSFORMS {
            return None;
        }
        if ColorTransform::from_xml(modifier.local(), None).and_then(|op| op.value()).is_some() {
            let amount = modifier.attr_local("val")?.trim();
            if amount.ends_with('%') {
                read::color_transform_amount(modifier)?;
            } else {
                value::to_i32(amount)?;
            }
        }
    }
    read::color_el(element)
}

fn hex_rgb(value: &str) -> bool {
    let value = value.trim();
    value.len() == 6 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn resolve_slot(slot: SchemeSlot, definitions: &BTreeMap<SchemeSlot, ColorRef>, scheme: &ColorScheme, depth: usize) -> Option<Rgba> {
    let physical = match slot {
        SchemeSlot::Tx1 => SchemeSlot::Dk1,
        SchemeSlot::Bg1 => SchemeSlot::Lt1,
        SchemeSlot::Tx2 => SchemeSlot::Dk2,
        SchemeSlot::Bg2 => SchemeSlot::Lt2,
        slot => slot,
    };
    let definition = definitions.get(&physical)?;
    if let ColorBase::Scheme { slot } = definition.base {
        // There are only twelve slots. A longer path must have revisited one.
        let base = resolve_slot(slot, definitions, scheme, depth.checked_sub(1)?)?;
        Some(color::apply(base, &definition.mods))
    } else {
        Some(definition.resolve(scheme, None))
    }
}
