#[path = "../../fixtures/example.rs"]
mod fixture;

use std::io;
use std::io::{Cursor, Read as _};

use craft_drawingml::color::{ColorTransform, Rgba, SchemeSlot};
use craft_drawingml::style::ColorBase;
use craft_style_guide::{Error, ThemeFont, load};
use serde_json::json;

#[test]
fn the_same_house_style_loads_for_pages_and_slides() {
    let guide = load(fixture::MANIFEST, |name| {
        assert_eq!(name, "house.thmx");
        Ok(Cursor::new(fixture::house_theme().unwrap()))
    })
    .unwrap();
    let title = &guide.styles["title"];
    assert!(title.slide.as_ref().unwrap().size_pt > title.page.as_ref().unwrap().size_pt);
    assert!(guide.styles["projectLabel"].page.is_none());
    assert!(guide.styles["projectLabel"].slide.is_some());
    assert_eq!(title.font.as_ref().unwrap().theme_role, ThemeFont::Major);
    assert_eq!(guide.styles["body"].font.as_ref().unwrap().theme_role, ThemeFont::Minor);
    assert_eq!(guide.theme.fonts.major.latin, "Source Serif 4");
    assert_eq!(guide.theme.fonts.minor.latin, "Source Sans 3");
    assert_eq!(guide.font_sources[&ThemeFont::Major].fallback.as_deref(), Some("sans-serif"));

    let color = title.color.as_ref().unwrap();
    assert_eq!(color.base, ColorBase::Scheme { slot: SchemeSlot::Accent1 });
    assert_eq!(color.mods, vec![ColorTransform::LumMod(75000), ColorTransform::LumOff(25000)]);
    let mut alternate = guide.theme.colors.clone();
    alternate.set(SchemeSlot::Accent1, Rgba::BLACK);
    assert_ne!(color.resolve(&guide.theme.colors, None), color.resolve(&alternate, None));
}

#[test]
fn a_theme_manager_can_link_only_to_a_valid_internal_theme_part() {
    use craft_opc::{PackageOut, RelsOut};
    let package = |target: Option<bool>, xml: &str| {
        let mut package = PackageOut::default();
        let manager = "theme/theme/themeManager.xml";
        let mut root = RelsOut::default();
        root.add("officeDocument", manager, false);
        package.rels("", &root);
        package.xml_part(
            manager,
            "application/vnd.openxmlformats-officedocument.themeManager+xml",
            br#"<a:themeManager xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"/>"#.to_vec(),
        );
        if let Some(external) = target {
            let mut rels = RelsOut::default();
            rels.add("theme", "theme1.xml", external);
            package.rels(manager, &rels);
        }
        package.xml_part("theme/theme/theme1.xml", "application/vnd.openxmlformats-officedocument.theme+xml", xml.as_bytes().to_vec());
        load(fixture::MANIFEST, |_| Ok(Cursor::new(package.finish().unwrap())))
    };
    let managed = package(Some(false), fixture::HOUSE_THEME_XML).unwrap();
    let direct = load(fixture::MANIFEST, |_| Ok(Cursor::new(fixture::house_theme().unwrap()))).unwrap();
    assert_eq!(managed.theme.colors.colors, direct.theme.colors.colors);
    assert_eq!(managed.theme.fonts.major.latin, direct.theme.fonts.major.latin);
    for invalid in [None, Some(true)] {
        assert!(matches!(package(invalid, fixture::HOUSE_THEME_XML), Err(Error::Theme { .. })));
    }
    let unbound = fixture::HOUSE_THEME_XML.replacen("typeface=", "x:typeface=", 1);
    assert!(matches!(package(Some(false), &unbound), Err(Error::Theme { .. })));
}

#[test]
fn a_theme_with_many_layout_parts_still_supplies_its_palette() {
    use craft_opc::{PackageOut, RelsOut};

    let mut package = PackageOut::default();
    let mut root = RelsOut::default();
    let theme = "theme/theme/theme1.xml";
    root.add("officeDocument", theme, false);
    package.rels("", &root);
    package.xml_part(theme, "application/vnd.openxmlformats-officedocument.theme+xml", fixture::HOUSE_THEME_XML.as_bytes().to_vec());
    // Generate extra parts for the original Orchard Studio theme. Only the linked theme is needed.
    for variant in 1..=8 {
        for layout in 1..=40 {
            package.raw(&format!("variant{variant}/slideLayouts/slideLayout{layout}.xml"), b"<layout/>".to_vec());
        }
    }
    let guide = load(fixture::MANIFEST, |_| Ok(Cursor::new(package.finish().unwrap()))).unwrap();
    let original = load(fixture::MANIFEST, |_| Ok(Cursor::new(fixture::house_theme().unwrap()))).unwrap();
    assert_eq!(guide.theme.colors.colors, original.theme.colors.colors);
}

#[test]
fn optional_font_sources_ignore_future_roles_and_validate_known_ones() {
    let mut data: serde_json::Value = serde_json::from_slice(fixture::MANIFEST).unwrap();
    data["fontSources"]["mono"] = json!({"fallback":"monospace"});
    data["fontSources"]["future"] = json!(["metadata for another app"]);
    let read = |data: &serde_json::Value| load(data.to_string().as_bytes(), |_| Ok(Cursor::new(fixture::house_theme().unwrap())));
    assert_eq!(read(&data).unwrap().font_sources[&ThemeFont::Major].fallback.as_deref(), Some("sans-serif"));
    data["fontSources"]["major"]["fallback"] = json!(123);
    assert!(read(&data).is_err());
}

#[test]
fn arrays_cannot_stand_in_for_manifest_objects() {
    for (pointer, array) in [
        ("/styles/title/page", json!([26])),
        ("/fontSources", json!([null, null])),
        ("/fontSources/major", json!([null, null, "serif"])),
        ("/styles/title", json!([null, null, null, null])),
        ("/styles/title/font", json!(["major", 700, null])),
        ("/styles/title/color", json!(["accent1", 75000, 25000])),
        ("/styles/title/slide", json!([36])),
        ("", json!([2])),
    ] {
        let mut manifest: serde_json::Value = serde_json::from_slice(fixture::MANIFEST).unwrap();
        *manifest.pointer_mut(pointer).unwrap() = array;
        let result = load(manifest.to_string().as_bytes(), |_| -> io::Result<io::Empty> { panic!("opened a theme for an array at {pointer:?}") });
        assert!(matches!(result, Err(Error::Manifest(_))), "expected an object at {pointer:?}, got {result:?}");
    }
}

#[test]
fn font_roles_and_theme_slots_require_json_strings_before_opening_the_theme() {
    for (pointer, value) in [("/styles/title/font/themeRole", json!({"major": null})), ("/styles/title/color/slot", json!({"accent1": null}))] {
        let mut manifest: serde_json::Value = serde_json::from_slice(fixture::MANIFEST).unwrap();
        *manifest.pointer_mut(pointer).unwrap() = value;
        let result = load(manifest.to_string().as_bytes(), |_| -> io::Result<io::Empty> { panic!("opened a theme for an object at {pointer}") });
        assert!(matches!(result, Err(Error::Manifest(_))), "{pointer}: {result:?}");
    }
}

#[test]
fn optional_fields_can_be_omitted_but_cannot_be_null() {
    for pointer in
        ["/styles/title/page", "/fontSources/major", "/fontSources/major/fallback", "/styles/title/color/lumMod", "/styles/title/font/faceName"]
    {
        let mut manifest: serde_json::Value = serde_json::from_slice(fixture::MANIFEST).unwrap();
        let (parent, key) = pointer.rsplit_once('/').unwrap();
        manifest.pointer_mut(parent).unwrap()[key] = json!(null);
        let result = load(manifest.to_string().as_bytes(), |_| -> io::Result<io::Empty> { panic!("opened a theme for null at {pointer}") });
        assert!(matches!(result, Err(Error::Manifest(_))), "{pointer}: {result:?}");
    }
}

#[test]
fn an_unsupported_version_is_reported_before_v1_fields_are_required() {
    let result = load(&br#"{"schemaVersion":2,"futureFormat":true}"#[..], |_| -> io::Result<io::Empty> {
        panic!("an unsupported manifest must not open a companion")
    });
    assert!(matches!(result, Err(Error::Version(2))));
}

#[test]
fn a_duplicate_role_cannot_silently_replace_the_first_one() {
    let bytes = br#"{"schemaVersion":1,"name":"Guide","theme":"house.thmx","styles":{"title":{"page":{"sizePt":20}},"title":{}}}"#;
    let error = load(bytes.as_slice(), |_| -> io::Result<io::Empty> { panic!("invalid manifest") }).unwrap_err();
    assert!(error.to_string().contains("duplicate style role"));
}

#[test]
fn invalid_fields_are_rejected_before_opening_a_companion() {
    for (value, pointer, field) in [
        (json!(0), "/styles/title/page/sizePt", "styles.title.page.sizePt"),
        (json!(1e300), "/styles/title/slide/sizePt", "styles.title.slide.sizePt"),
        (json!(600), "/styles/title/font/weight", "styles.title.font.faceName"),
        (json!("phClr"), "/styles/title/color/slot", "styles.title.color.slot"),
        (json!(100001), "/styles/title/color/lumMod", "styles.title.color.lumMod"),
        (json!("../house.thmx"), "/theme", "theme"),
        (json!("..\\house.thmx"), "/theme", "theme"),
        (json!("C:house.thmx"), "/theme", "theme"),
        (json!("house.pptx"), "/theme", "theme"),
    ] {
        let mut manifest: serde_json::Value = serde_json::from_slice(fixture::MANIFEST).unwrap();
        *manifest.pointer_mut(pointer).unwrap() = value;
        let bytes = manifest.to_string().into_bytes();
        let result = load(bytes.as_slice(), |_| -> io::Result<io::Empty> { panic!("an invalid manifest must not open a companion") });
        assert!(matches!(result, Err(Error::Field { field: found, .. }) if found == field), "{pointer}");
    }
}

#[test]
fn a_missing_theme_reports_the_companion_filename() {
    let result = load(fixture::MANIFEST, |_| -> io::Result<io::Empty> { Err(io::ErrorKind::NotFound.into()) });
    assert!(matches!(result, Err(Error::Read { file, source }) if file == "house.thmx" && source.kind() == io::ErrorKind::NotFound));
}

#[test]
fn malformed_themes_and_presentations_cannot_supply_a_guide_theme() {
    for xml in [
        br#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:themeElements></a:theme>"#.as_slice(),
        br#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"/>"#.as_slice(),
        br#"<theme><themeElements><clrScheme/><fontScheme/></themeElements></theme>"#.as_slice(),
        br#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:themeElements/></a:theme>"#.as_slice(),
    ] {
        let result = load(fixture::MANIFEST, |_| Ok(Cursor::new(fixture::theme_package(xml).unwrap())));
        assert!(matches!(result, Err(Error::Theme { file, .. }) if file == "house.thmx"));
    }
}

fn guide_with_theme(xml: &str) -> Result<craft_style_guide::Guide, Error> {
    load(fixture::MANIFEST, |_| Ok(Cursor::new(fixture::theme_package(xml.as_bytes()).unwrap())))
}

fn guide_with_accent(color: &str) -> Result<craft_style_guide::Guide, Error> {
    let xml = fixture::HOUSE_THEME_XML.replacen(r#"<a:srgbClr val="49734D"/>"#, color, 1);
    guide_with_theme(&xml)
}

#[test]
fn every_palette_slot_requires_exactly_one_definition() {
    for slot in SchemeSlot::THEME {
        let name = slot.xml_name();
        let (before, rest) = fixture::HOUSE_THEME_XML.split_once(&format!("<a:{name}>")).unwrap();
        let (value, after) = rest.split_once(&format!("</a:{name}>")).unwrap();
        let original = format!("<a:{name}>{value}</a:{name}>");
        for definitions in [String::new(), format!(r#"{original}<a:{name}><a:srgbClr val="FF0000"/></a:{name}>"#), format!("{original}<a:{name}/>")] {
            let result = guide_with_theme(&format!("{before}{definitions}{after}"));
            assert!(matches!(&result, Err(Error::Theme { reason, .. }) if reason.contains(name)), "{name} {definitions}: {result:?}");
        }
    }
}

#[test]
fn an_extension_with_a_slot_name_cannot_shadow_the_real_color() {
    let xml =
        fixture::HOUSE_THEME_XML.replacen("<a:accent1>", r#"<x:accent1 xmlns:x="urn:other"><a:sysClr val="window"/></x:accent1><a:accent1>"#, 1);
    let expected = guide_with_theme(fixture::HOUSE_THEME_XML).unwrap().theme;
    let actual = guide_with_theme(&xml).unwrap().theme;
    assert_eq!(actual.colors.colors, expected.colors.colors);
    assert_eq!(actual.sys_colors, expected.sys_colors);
}

#[test]
fn qualified_attributes_cannot_supply_font_settings() {
    let xml = fixture::HOUSE_THEME_XML
        .replace("<a:fontScheme ", r#"<a:fontScheme xmlns:x="urn:other" "#)
        .replace("<a:latin ", r#"<a:latin x:typeface="Other" x:charset="240" x:panose="1234" "#)
        .replace(r#"<a:ea typeface=""/>"#, r#"<a:ea x:typeface="Other" x:pitchFamily="12"/>"#)
        .replace(r#"<a:cs typeface=""/>"#, r#"<a:cs x:typeface="Other"/><a:font x:script="Arab" typeface="Other"/>"#);
    let expected = guide_with_theme(fixture::HOUSE_THEME_XML).unwrap().theme.fonts;
    assert_eq!(guide_with_theme(&xml).unwrap().theme.fonts, expected);
    let missing = fixture::HOUSE_THEME_XML.replace("<a:latin typeface=", r#"<a:latin xmlns:x="urn:other" x:typeface="#);
    assert!(matches!(guide_with_theme(&missing), Err(Error::Theme { .. })));
}

#[test]
fn extension_elements_cannot_override_or_add_font_mappings() {
    let genuine = fixture::HOUSE_THEME_XML
        .replace(r#"<a:ea typeface=""/>"#, r#"<a:ea typeface="East" charset="128"/>"#)
        .replace(r#"<a:cs typeface=""/>"#, r#"<a:cs typeface="Complex"/><a:font script="Arab" typeface="Script"/>"#);
    let mixed = genuine
        .replace("<a:fontScheme ", r#"<a:fontScheme xmlns:x="urn:other" "#)
        .replace("<a:ea ", r#"<x:ea typeface="Other"/><a:ea x:typeface="Other" "#)
        .replace("<a:cs ", r#"<x:cs typeface="Other"/><a:cs x:typeface="Other" "#)
        .replace("<a:font ", r#"<x:font script="Hans" typeface="Other"/><a:font x:script="Hans" x:typeface="Other" "#);
    let expected = guide_with_theme(&genuine).unwrap().theme.fonts;
    let actual = guide_with_theme(&mixed).unwrap().theme.fonts;
    assert_eq!(actual, expected);
    for set in [&actual.major, &actual.minor] {
        assert_eq!(set.ea, "East");
        assert_eq!(set.cs, "Complex");
        assert_eq!(set.script("Arab"), Some("Script"));
        assert_eq!(set.ea_attrs.charset.as_deref(), Some("128"));
    }
}

#[test]
fn foreign_font_shadowing_a_valid_font_is_rejected() {
    let xml = fixture::HOUSE_THEME_XML.replacen("<a:majorFont>", r#"<other:majorFont xmlns:other="urn:other"/><a:majorFont>"#, 1);
    let result = load(fixture::MANIFEST, |_| Ok(Cursor::new(fixture::theme_package(xml.as_bytes()).unwrap())));
    assert!(matches!(result, Err(Error::Theme { .. })));
}

#[test]
fn system_colors_need_a_known_value_or_a_valid_last_color() {
    let get = |xml: &str| guide_with_accent(xml).map(|g| g.theme.colors.get(SchemeSlot::Accent1));
    assert!(get(r#"<a:sysClr val="infoBk"/>"#).is_err());
    assert_eq!(get(r#"<a:sysClr val="infoBk" lastClr="FFCCAA"/>"#).unwrap(), Rgba::rgb(255, 204, 170));
    assert_eq!(get(r#"<a:sysClr val="window"/>"#).unwrap(), Rgba::rgb(255, 255, 255));
}

#[test]
fn foreign_attributes_cannot_supply_palette_values() {
    let get = |xml: &str| guide_with_accent(xml).map(|g| g.theme.colors.get(SchemeSlot::Accent1));
    let window = get(r#"<a:sysClr val="window"/>"#).unwrap();
    assert_eq!(get(r#"<a:sysClr val="window" xmlns:x="urn:other" x:lastClr="FF0000"/>"#).unwrap(), window);
    for xml in [
        r#"<a:srgbClr val="106090"><a:alpha xmlns:x="urn:other" x:val="0"/></a:srgbClr>"#,
        r#"<a:scrgbClr xmlns:x="urn:other" x:r="100%" g="0" b="0"/>"#,
        r#"<a:hslClr xmlns:x="urn:other" x:hue="0" sat="0" lum="0"/>"#,
    ] {
        assert!(matches!(get(xml), Err(Error::Theme { .. })), "{xml}");
    }
}

#[test]
fn undeclared_prefixes_cannot_supply_palette_values() {
    for xml in [
        r#"<a:sysClr val="window" x:lastClr="FF0000"/>"#,
        r#"<a:srgbClr x:val="106090"/>"#,
        r#"<a:srgbClr val="106090"><a:alpha x:val="0"/></a:srgbClr>"#,
        r#"<a:scrgbClr x:r="100%" g="0" b="0"/>"#,
    ] {
        assert!(matches!(guide_with_accent(xml), Err(Error::Theme { file, .. }) if file == "house.thmx"), "{xml}");
    }
}

#[test]
fn unsupported_transforms_do_not_silently_change_a_color() {
    for op in ["lum", "gamma", "redOff", "lumMdo"] {
        let result = guide_with_accent(&format!(r#"<a:srgbClr val="FF0000"><a:{op} val="25000"/></a:srgbClr>"#));
        assert!(matches!(result, Err(Error::Theme { reason, .. }) if reason.contains("accent1")), "{op}");
    }
}

#[test]
fn malformed_palette_color_attributes_report_the_slot() {
    for color in [
        r#"<a:srgbClr/>"#,
        r#"<a:scrgbClr r="300%" g="0" b="0"/>"#,
        r#"<a:hslClr hue="0" sat="100%" lum="-1"/>"#,
        r#"<a:srgbClr val="FF0000"><other:lumMod xmlns:other="urn:other" val="50000"/></a:srgbClr>"#,
        r#"<a:srgbClr val="ZZ"/>"#,
        r#"<a:srgbClr val="abc"/>"#,
        r#"<a:sysClr val="windowText" lastClr="broken"/>"#,
        r#"<a:prstClr val="unknown"/>"#,
        r#"<a:scrgbClr r="0" g="0" b="NaN"/>"#,
        r#"<a:srgbClr val="FF0000"><a:lumMod/></a:srgbClr>"#,
        r#"<a:srgbClr val="FF0000"><a:lumMod val="broken"/></a:srgbClr>"#,
        r#"<a:srgbClr val="FF0000"><a:lumMod val="NaN%"/></a:srgbClr>"#,
        r#"<a:srgbClr val="FF0000"><a:lumMod val="1e100"/></a:srgbClr>"#,
        r#"<a:srgbClr val="FF0000"><a:lumMod val="3000000000"/></a:srgbClr>"#,
        r#"<a:srgbClr val="FF0000"><a:lumMod val="50000.5"/></a:srgbClr>"#,
        r#"<a:srgbClr val="FF0000"><a:lumMod val="3000000%"/></a:srgbClr>"#,
        r#"<a:srgbClr val="FF0000"><a:lumOff val="-3000000%"/></a:srgbClr>"#,
        r#"<a:srgbClr val="FF0000"><a:lumMod val="1e308%"/></a:srgbClr>"#,
        r#"<a:srgbClr val="FF0000"><a:hueOff val="50%"/></a:srgbClr>"#,
    ] {
        let result = guide_with_accent(color);
        assert!(matches!(result, Err(Error::Theme { file, reason }) if file == "house.thmx" && reason.contains("accent1")), "{color}");
    }
}

fn palette_transform(name: &str, amount: &str) -> Result<Rgba, Error> {
    let xml = format!(r#"<a:srgbClr val="402010"><a:{name} val="{amount}"/></a:srgbClr>"#);
    guide_with_accent(&xml).map(|guide| guide.theme.colors.get(SchemeSlot::Accent1))
}

#[test]
fn palette_rejects_out_of_domain_amounts_before_rounding_or_clamping() {
    let rejected = |name, amount| {
        let result = palette_transform(name, amount);
        assert!(matches!(result, Err(Error::Theme { file, reason }) if file == "house.thmx" && reason.contains("accent1")), "{name} {amount}");
    };
    for name in ["alpha", "tint", "shade"] {
        for amount in ["200000", "100001", "100.01%", "100.0001%", "100.00000000000000001%", "-1", "-0.01%", "-0.0001%"] {
            rejected(name, amount);
        }
    }
    for amount in ["-100001", "-100.01%", "100001", "100.01%", "-100.0001%"] {
        rejected("alphaOff", amount);
    }
    for name in ["alphaMod", "hueMod"] {
        for amount in ["-1", "-0.01%", "-0.0001%"] {
            rejected(name, amount);
        }
    }
    for amount in ["2147483648", "2147483.648%", "-2147483649", "-2147483.649%", "1e1%"] {
        rejected("lumMod", amount);
    }
}

#[test]
fn palette_accepts_fixed_endpoints_and_uncapped_modifiers_in_both_encodings() {
    let equivalent = |name, integer, percent| {
        let color = palette_transform(name, integer).unwrap();
        assert_eq!(color, palette_transform(name, percent).unwrap(), "{name} {percent}");
    };
    for name in ["alpha", "tint", "shade", "alphaOff"] {
        equivalent(name, "0", "0%");
        equivalent(name, "100000", "100%");
    }
    equivalent("alphaOff", "-100000", "-100%");
    for name in ["hueMod", "alphaMod", "satMod", "lumMod", "redMod", "greenMod", "blueMod"] {
        equivalent(name, "150000", "150%");
    }
    for name in ["lumOff", "satOff"] {
        equivalent(name, "-125000", "-125%");
    }
    equivalent("lumMod", "2147483647", "2147483.647%");
    equivalent("lumOff", "-2147483648", "-2147483.648%");
    palette_transform("hueOff", "-60000").unwrap();
    let red = palette_transform("redMod", "150%").unwrap();
    assert_ne!(red, palette_transform("redMod", "100%").unwrap());
}

#[test]
fn palette_never_silently_drops_the_last_transform() {
    let red = |count| {
        let identity = r#"<a:lumMod val="100000"/>"#.repeat(count);
        guide_with_accent(&format!(r#"<a:srgbClr val="FF0000">{identity}<a:lumMod val="50000"/></a:srgbClr>"#))
    };
    assert_eq!(red(31).unwrap().theme.colors.get(SchemeSlot::Accent1), Rgba::rgb(128, 0, 0));
    assert!(matches!(red(32), Err(Error::Theme { reason, .. }) if reason.contains("accent1")));
}

#[test]
fn palette_transforms_are_resolved_before_role_references() {
    let slot = SchemeSlot::Accent1;
    let dark_red = Rgba::rgb(128, 0, 0);
    for amount in ["50000", "50%"] {
        let guide = guide_with_accent(&format!(r#"<a:srgbClr val="ff0000"><a:lumMod val="{amount}"/></a:srgbClr>"#)).unwrap();
        assert_eq!(guide.theme.colors.get(slot), dark_red);
        let title_color = guide.styles["title"].color.as_ref().unwrap();
        assert_eq!(title_color.base, ColorBase::Scheme { slot });
        assert_ne!(title_color.resolve(&guide.theme.colors, None), dark_red, "the role applies its own tint to the resolved slot");
    }
}

#[test]
fn palette_accepts_rgb_percentages_and_resolves_referenced_slots() {
    let slot = SchemeSlot::Accent1;
    for color in [r#"<a:scrgbClr r="100%" g="0%" b="0%"/>"#, r#"<a:hslClr hue="0" sat="100%" lum="50%"/>"#] {
        let guide = guide_with_accent(color).unwrap();
        assert_eq!(guide.theme.colors.get(slot), Rgba::rgb(255, 0, 0));
    }
    let guide = guide_with_accent(r#"<a:schemeClr val="accent2"/>"#).unwrap();
    assert_eq!(guide.theme.colors.get(slot), guide.theme.colors.get(SchemeSlot::Accent2));
    let result = guide_with_accent(r#"<a:schemeClr val="accent1"/>"#);
    assert!(matches!(result, Err(Error::Theme { reason, .. }) if reason.contains("accent1") && reason.contains("circular")));
}

#[test]
fn an_oversized_manifest_is_refused_before_the_companion_is_opened() {
    let input = io::repeat(b' ').take(2 << 20);
    let result = load(input, |_| -> io::Result<io::Empty> { panic!("an oversized manifest must not open a companion") });
    assert!(matches!(result, Err(Error::TooLarge { file, .. }) if file == "style-guide.json"));
}

#[cfg(unix)]
#[test]
fn a_companion_link_cannot_leave_the_authorized_directory() {
    use cap_std::{ambient_authority, fs::Dir};

    let outside = tempfile::tempdir().unwrap();
    let outside_theme = outside.path().join("elsewhere.thmx");
    std::fs::write(&outside_theme, fixture::house_theme().unwrap()).unwrap();
    let guide_folder = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(outside_theme, guide_folder.path().join("house.thmx")).unwrap();
    let folder = Dir::open_ambient_dir(guide_folder.path(), ambient_authority()).unwrap();
    let result = load(fixture::MANIFEST, |name| folder.open(name));
    assert!(matches!(result, Err(Error::Read { file, .. }) if file == "house.thmx"));
}
