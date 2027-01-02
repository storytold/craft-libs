use std::collections::BTreeMap;

use craft_drawingml::color::{self, ColorScheme, ColorTransform, Rgba, SchemeSlot};
use craft_drawingml::ns::NS_A;
use craft_drawingml::part::NoSource;
use craft_drawingml::read;
use craft_drawingml::style::{ColorBase, ColorRef};
use craft_drawingml::theme::read_theme;
use craft_opc::{LazyPackage, Limits};
use craft_xml::{Canonical, Doctype, El, Local, Node, Options};

use crate::GuideTheme;

// A theme can bundle layouts for multiple variants. Match craft-pptx's entry
// limit while retaining the tighter byte budgets for the parts we actually read.
const LIMITS: Limits = Limits::new(50_000, 8 << 20, 12 << 20);
const NAMES: Canonical<'static> = Canonical::new(&[("a", NS_A), ("a", "http://purl.oclc.org/ooxml/drawingml/main")]);

// A theme part is a complete document. Reject unbound prefixes before canonical
// name rewriting can turn an extension attribute into a palette or font setting.
fn read_part(package: &mut LazyPackage<'_>, part: &str, missing: &str) -> Result<El, String> {
    let bytes = package.read(part).map_err(|error| error.to_string())?.ok_or(missing)?;
    let options = Options { doctype: Doctype::Reject, ..Options::canonical(&NAMES) };
    options.parse_with_bound_prefixes(&bytes).map_err(|error| format!("{part}: {error}"))
}

pub(crate) fn parse(bytes: &[u8]) -> Result<GuideTheme, String> {
    let mut package = LazyPackage::open(bytes, &LIMITS).map_err(|error| error.to_string())?;
    let relationships = package.rels("").map_err(|error| error.to_string())?;
    let theme_part = relationships.first("officeDocument").filter(|rel| !rel.external).ok_or("the package has no internal theme relationship")?;
    let mut root = read_part(&mut package, &theme_part.target, "the package's main part is missing")?;
    // A theme package may point to a manager rather than directly to the theme.
    // Resolve exactly one internal relationship relative to that manager.
    if root.is("a:themeManager") {
        let links = package.rels(&theme_part.target).map_err(|error| error.to_string())?;
        let theme = links.first("theme").filter(|rel| !rel.external).ok_or("the theme manager has no internal theme relationship")?;
        root = read_part(&mut package, &theme.target, "the managed theme is missing")?;
    }
    if !root.is("a:theme") {
        return Err("the package does not point to a DrawingML theme".into());
    }
    let elements = drawing_child(&mut root, "themeElements").ok_or("the theme has no themeElements")?;
    let colors = drawing_child(elements, "clrScheme").ok_or("the theme has no color scheme")?;
    retain_drawing_children(colors);
    let mut definitions = BTreeMap::new();
    for slot in SchemeSlot::THEME {
        let name = slot.xml_name();
        let mut entries = colors.elements_mut().filter(|child| child.local() == name);
        let entry = entries.next();
        if entries.next().is_some() {
            return Err(format!("the theme defines the {name} color more than once"));
        }
        let color = entry.and_then(palette_color).ok_or_else(|| format!("the theme has no valid {name} color"))?;
        definitions.insert(slot, color);
    }
    let fonts = drawing_child(elements, "fontScheme").ok_or("the theme has no font scheme")?;
    retain_unqualified_attributes(fonts);
    for role in ["majorFont", "minorFont"] {
        let font = drawing_child(fonts, role).ok_or_else(|| format!("the theme has no {role}"))?;
        retain_drawing_children(font);
        retain_unqualified_attributes(font);
        for face in font.elements_mut() {
            retain_unqualified_attributes(face);
        }
        if font.child_attr("a:latin", "typeface").is_none_or(|name| name.trim().is_empty()) {
            return Err(format!("the theme has no Latin typeface for {role}"));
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

// Validate the same first child as the shared reader, including its namespace.
fn drawing_child<'a>(parent: &'a mut El, name: &str) -> Option<&'a mut El> {
    parent.child_mut(Local(name)).filter(|child| child.name.starts_with("a:"))
}

// The shared reader matches local names. Keep the same namespace rules for
// validation and decoding so an extension cannot supply or shadow a setting.
fn retain_drawing_children(parent: &mut El) {
    parent.children.retain(|node| !matches!(node, Node::El(child) if child.prefix() != "a"));
}

fn retain_unqualified_attributes(element: &mut El) {
    element.attrs.retain(|(name, _)| !name.contains(':'));
}

fn palette_color(slot: &mut El) -> Option<ColorRef> {
    let mut children = slot.elements_mut();
    let element = children.next()?;
    if children.next().is_some() {
        return None;
    }
    retain_unqualified_attributes(element);
    let val = element.attr("val");
    let unit = |name| read::pct(element, name).is_some_and(|n| (0.0..=1.0).contains(&n));
    let valid = match element.name.as_str() {
        "a:srgbClr" => val.is_some_and(hex_rgb),
        "a:sysClr" => val.is_some_and(|name| {
            color::is_system_name(name)
                && match element.attr("lastClr") {
                    Some(last) => hex_rgb(last),
                    None => color::system(name).is_some(),
                }
        }),
        "a:prstClr" => val.and_then(color::preset).is_some(),
        "a:schemeClr" => val.and_then(SchemeSlot::from_xml).is_some_and(|slot| slot != SchemeSlot::PhClr),
        "a:scrgbClr" => ["r", "g", "b"].into_iter().all(unit),
        "a:hslClr" => read::ang(element, "hue").is_some_and(|h| (0.0..360.0).contains(&h)) && ["sat", "lum"].into_iter().all(unit),
        _ => false,
    };
    if !valid {
        return None;
    }
    // The general reader bounds its work and tolerates lossy numbers. A guide must
    // not promise a palette that would be truncated or silently clamped.
    for (index, modifier) in element.elements_mut().enumerate() {
        if index >= read::MAX_COLOR_TRANSFORMS {
            return None;
        }
        retain_unqualified_attributes(modifier);
        let name = modifier.name.strip_prefix("a:")?;
        if ColorTransform::from_xml(name, None)?.value().is_some() {
            read::checked_color_transform_amount(modifier)?;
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
