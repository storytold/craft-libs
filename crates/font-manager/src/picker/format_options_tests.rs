//! The picker's format and duplicate options (FND-FONT): rows per technology for a family of two technologies
//! (`distinct_duplicates`), the colour format (`color_format`), the format icons (`format_marks`), and the document
//! fonts read through a document's view of the catalog (`missing::document_fonts_in`).
//!
//! It runs in the `it` binary (`tests/it/main.rs` includes it): its faces are built in memory with the crate's
//! dev-dependencies.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

use craft_behavior::PartKey;
use craft_font_manager::Catalog;
use craft_font_manager::craft_font_catalog::{CatalogView, Limits, Source};
use craft_font_manager::missing::{DocumentFont, FontStatus, document_fonts, document_fonts_in};
use craft_font_manager::picker::{FontPicker, FontPickerSettings, FontPreviewSize, FormatMarks};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::testing::{Fixture, Room, trial};

use crate::picker::{INTER_REGULAR, catalog_of, classified_face, open};

/// How a test face draws.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    TrueType,
    Cff,
    Variable,
    Color,
    /// TrueType outlines with a `wght` axis and a `COLR` table.
    ColorVariable,
}

/// A one-face font of `family` in Regular with the PostScript name `postscript`, drawn as `kind`: TrueType outlines,
/// CFF outlines, TrueType outlines with a `wght` axis, or TrueType outlines with a `COLR` table.
fn face(family: &str, postscript: &str, kind: Kind) -> Vec<u8> {
    styled_face(family, "Regular", postscript, kind, &[])
}

/// [`face`] in the style `style`, with the family names `localized` (Windows language ID and name) beside the English
/// one.
fn styled_face(family: &str, style: &str, postscript: &str, kind: Kind, localized: &[(u16, &str)]) -> Vec<u8> {
    use write_fonts::FontBuilder;
    use write_fonts::tables::fvar::{AxisInstanceArrays, Fvar, VariationAxisRecord};
    use write_fonts::tables::maxp::Maxp;
    use write_fonts::tables::name::{Name, NameRecord};
    use write_fonts::tables::os2::Os2;
    use write_fonts::types::{Fixed, NameId, Tag};

    let mut records = vec![
        NameRecord::new(3, 1, 0x409, NameId::new(1), family.to_owned().into()),
        NameRecord::new(3, 1, 0x409, NameId::new(2), style.to_owned().into()),
        NameRecord::new(3, 1, 0x409, NameId::new(4), format!("{family} {style}").into()),
        NameRecord::new(3, 1, 0x409, NameId::new(6), postscript.to_owned().into()),
    ];
    records.extend(localized.iter().map(|(language, name)| NameRecord::new(3, 1, *language, NameId::new(1), (*name).to_owned().into())));
    records.sort_by_key(|record| (record.language_id, record.name_id));
    let variable = matches!(kind, Kind::Variable | Kind::ColorVariable);
    if variable {
        records.push(NameRecord::new(3, 1, 0x409, NameId::new(256), "Weight".to_owned().into()));
    }
    let mut builder = FontBuilder::new();
    builder.add_table(&Name::new(records)).expect("name");
    builder.add_table(&Os2 { us_weight_class: 400, us_width_class: 5, ..Default::default() }).expect("OS/2");
    builder.add_table(&Maxp::new(1)).expect("maxp");
    if variable {
        let axis = VariationAxisRecord {
            axis_tag: Tag::new(b"wght"),
            min_value: Fixed::from_f64(100.0),
            default_value: Fixed::from_f64(400.0),
            max_value: Fixed::from_f64(900.0),
            flags: 0,
            axis_name_id: NameId::new(256),
        };
        builder.add_table(&Fvar::new(AxisInstanceArrays::new(vec![axis], vec![]))).expect("fvar");
    }
    match kind {
        Kind::Cff => builder.add_raw(Tag::new(b"CFF "), vec![0u8; 4]),
        _ => builder.add_raw(Tag::new(b"glyf"), vec![0u8; 4]),
    };
    if matches!(kind, Kind::Color | Kind::ColorVariable) {
        builder.add_raw(Tag::new(b"COLR"), vec![0u8; 4]);
    }
    builder.build()
}

/// A picker over `catalog` holding `family`, with rows without samples, set up by `options`; opened. Returns the
/// fixture and the family the field holds.
fn opened(catalog: Arc<Catalog>, family: &str, options: impl Fn(FontPicker<'_>) -> FontPicker<'_> + 'static) -> (Fixture, Rc<RefCell<String>>) {
    let mut settings = FontPickerSettings::default();
    settings.preview = FontPreviewSize::None;
    let family = Rc::new(RefCell::new(family.to_owned()));
    let bound = Rc::clone(&family);
    let mut fx = Fixture::new(move |ui| {
        let mut family = bound.borrow_mut();
        options(FontPicker::new("Font family", Bind::bound(&mut *family), &catalog).settings(Bind::bound(&mut settings))).show(ui);
    });
    fx.in_room(Room::Window);
    fx.settle();
    open(&mut fx);
    (fx, family)
}

fn painted(fx: &Fixture, text: &str) -> bool {
    fx.texts().iter().any(|painted| painted.text == text)
}

/// A family whose faces are a TrueType font and a CFF font lists as one row, or with `distinct_duplicates` as a row
/// per technology whose pick carries the suffix; copies of one font (one PostScript name) in the two technologies stay
/// one row either way.
#[trial]
fn a_family_of_two_technologies_lists_a_row_per_technology_only_with_distinct_duplicates() {
    let faces = [
        face("Dual Sans", "DualSansTT-Regular", Kind::TrueType),
        face("Dual Sans", "DualSans-Regular", Kind::Cff),
        // Its style spelled another way, so the catalog lists both copies.
        styled_face("Twin Serif", "Regular", "TwinSerif-Regular", Kind::TrueType, &[]),
        styled_face("Twin Serif", "Roman", "TwinSerif-Regular", Kind::Cff, &[]),
        face("Other Mono", "OtherMono-Regular", Kind::TrueType),
    ];
    let catalog = catalog_of(&faces.iter().map(Vec::as_slice).collect::<Vec<_>>());

    let (fx, _) = opened(Arc::clone(&catalog), "Other Mono", |picker| picker);
    assert!(painted(&fx, "Dual Sans"), "off, the family has one row");
    assert!(!painted(&fx, "Dual Sans (TT)") && !painted(&fx, "Dual Sans (OTF)"), "off, no row per technology");

    let (mut fx, family) = opened(catalog, "Other Mono", |picker| picker.distinct_duplicates(true));
    assert!(painted(&fx, "Dual Sans (TT)") && painted(&fx, "Dual Sans (OTF)"), "on, a row per technology");
    assert!(!painted(&fx, "Dual Sans"), "on, the family has no row of its own");
    assert!(painted(&fx, "Twin Serif") && !painted(&fx, "Twin Serif (TT)"), "two copies of one font stay one row");
    let row = fx.by_label("Dual Sans (OTF)").expect("the OpenType row");
    fx.click(&row).settle();
    assert_eq!(*family.borrow(), "Dual Sans (OTF)", "the pick carries the suffix");
}

/// With `distinct_duplicates`, an active host set that names a family keeps the family's rows per technology.
#[trial]
fn a_host_set_naming_a_split_family_keeps_its_rows() {
    use craft_font_manager::picker::{FamilySet, FontFilters};
    let faces = [
        face("Dual Sans", "DualSansTT-Regular", Kind::TrueType),
        face("Dual Sans", "DualSans-Regular", Kind::Cff),
        face("Other Mono", "OtherMono-Regular", Kind::TrueType),
        face("Plain Serif", "PlainSerif-Regular", Kind::TrueType),
    ];
    let catalog = catalog_of(&faces.iter().map(Vec::as_slice).collect::<Vec<_>>());
    // The host keeps canonical lowercase names.
    let members = vec!["dual sans".to_owned(), "other mono".to_owned()];
    let mut family = "Other Mono".to_owned();
    let mut filters = FontFilters::default();
    filters.sets = vec!["document".to_owned()];
    let mut settings = FontPickerSettings::default();
    settings.preview = FontPreviewSize::None;
    let mut fx = Fixture::new(move |ui| {
        let sets = [FamilySet::new("document", "Document", &members)];
        FontPicker::new("Font family", Bind::bound(&mut family), &catalog)
            .settings(Bind::bound(&mut settings))
            .filters(Bind::bound(&mut filters))
            .sets(&sets)
            .distinct_duplicates(true)
            .show(ui);
    });
    fx.in_room(Room::Window);
    fx.settle();
    open(&mut fx);
    assert!(!painted(&fx, "Plain Serif"), "the set narrows the list");
    assert!(painted(&fx, "Dual Sans (TT)") && painted(&fx, "Dual Sans (OTF)"), "the family the set names keeps both rows");
}

/// A family of two technologies stays one row when another family has the name of one of its rows, so each row's
/// pick names one family.
#[trial]
fn a_family_named_like_a_row_keeps_the_other_family_whole() {
    let faces = [
        face("Dual Sans", "DualSansTT-Regular", Kind::TrueType),
        face("Dual Sans", "DualSans-Regular", Kind::Cff),
        face("Dual Sans (TT)", "DualSansLiteral-Regular", Kind::TrueType),
        face("Other Mono", "OtherMono-Regular", Kind::TrueType),
    ];
    let catalog = catalog_of(&faces.iter().map(Vec::as_slice).collect::<Vec<_>>());
    let (fx, _) = opened(catalog, "Other Mono", |picker| picker.distinct_duplicates(true));
    let rows = |text: &str| fx.texts().iter().filter(|painted| painted.text == text).count();
    assert_eq!(rows("Dual Sans (TT)"), 1, "the family of that name has one row");
    assert!(painted(&fx, "Dual Sans") && !painted(&fx, "Dual Sans (OTF)"), "the other family keeps one row");

    // The catalog finds other names than a family's own by their letters and digits: "Dual Sans (TT)" names this one.
    let faces = [
        face("Dual Sans", "DualSansTT-Regular", Kind::TrueType),
        face("Dual Sans", "DualSans-Regular", Kind::Cff),
        face("Dual Sans TT", "DualSansPlain-Regular", Kind::TrueType),
    ];
    let catalog = catalog_of(&faces.iter().map(Vec::as_slice).collect::<Vec<_>>());
    let (fx, _) = opened(catalog, "Dual Sans TT", |picker| picker.distinct_duplicates(true));
    assert!(!painted(&fx, "Dual Sans (TT)"), "no row is named like another family");
}

/// A family whose regular face draws in colour shows its outline format's badge, or with `color_format` the colour
/// badge instead.
#[trial]
fn a_colour_family_reports_the_colour_format_only_with_color_format() {
    let catalog = catalog_of(&[&face("Chroma Sans", "ChromaSans-Regular", Kind::Color)]);
    let (off, _) = opened(Arc::clone(&catalog), "Chroma Sans", |picker| picker);
    let (on, _) = opened(catalog, "Chroma Sans", |picker| picker.color_format(true));
    assert!(painted(&off, "TT") && !painted(&off, "CLR"), "off, the outline format's badge");
    assert!(painted(&on, "CLR") && !painted(&on, "TT"), "on, the colour badge in its place");
}

/// With `FormatMarks::Icons` each family row carries its format's icon in place of the badge: named for the format
/// in the row's description, and each format's icon drawn differently from the others.
#[trial]
fn format_icons_name_each_format_and_draw_each_differently() {
    let families = [
        ("Tee Sans", Kind::TrueType, "TrueType font"),
        ("Cff Serif", Kind::Cff, "OpenType font"),
        ("Var Grotesk", Kind::Variable, "Variable font"),
        ("Chroma Sans", Kind::Color, "Color font"),
    ];
    let faces: Vec<Vec<u8>> = families.iter().map(|(family, kind, _)| face(family, &format!("{}-Regular", family.replace(' ', "")), *kind)).collect();
    let catalog = catalog_of(&faces.iter().map(Vec::as_slice).collect::<Vec<_>>());
    let (mut fx, _) = opened(catalog, "Tee Sans", |picker| picker.format_marks(FormatMarks::Icons).color_format(true));

    for badge in ["TT", "O", "VAR", "CLR"] {
        assert!(!painted(&fx, badge), "no badge text with icons: {badge}");
    }
    let rows: Vec<egui::Rect> = {
        let tree = fx.tree();
        families
            .iter()
            .map(|(family, _, name)| {
                let row = tree.keys().into_iter().find(|key| {
                    tree.name_of(*key).is_some_and(|n| n.starts_with(family)) && tree.description_of(*key).is_some_and(|d| d.contains(name))
                });
                row.and_then(|key| tree.bounds_of(key)).unwrap_or_else(|| panic!("the {family} row is named {name}"))
            })
            .collect()
    };
    // An icon paints as a textured mesh: its texture and the part of it the mesh shows tell the drawings apart.
    let shapes = fx.frame_clipped_shapes();
    let drawings = |row: &egui::Rect| -> BTreeSet<String> {
        shapes
            .iter()
            .filter_map(|(_, shape)| match shape {
                egui::Shape::Mesh(mesh) if row.contains(mesh.calc_bounds().center()) => {
                    let (lo, hi) =
                        mesh.vertices.iter().fold((egui::pos2(1.0, 1.0), egui::pos2(0.0, 0.0)), |(lo, hi), v| (lo.min(v.uv), hi.max(v.uv)));
                    Some(format!("{:?} {:.4} {:.4} {:.4} {:.4}", mesh.texture_id, lo.x, lo.y, hi.x, hi.y))
                }
                _ => None,
            })
            .collect()
    };
    let drawn: Vec<BTreeSet<String>> = rows.iter().map(drawings).collect();
    for (at, row) in drawn.iter().enumerate() {
        for other in &drawn[at + 1..] {
            assert_ne!(row, other, "two formats draw the same icons");
        }
    }
}

/// A font only a document's scope holds is missing to the catalog and installed in the scope's view.
#[trial]
fn document_fonts_in_a_view_find_the_documents_own_fonts() {
    let catalog = catalog_of(&[&face("Plain Sans", "PlainSans-Regular", Kind::TrueType)]);
    let scope = catalog.new_scope();
    catalog
        .add_scoped_bytes(scope, face("Doc Serif", "DocSerif-Regular", Kind::TrueType), Source::Document, &Limits::default())
        .expect("a font file");
    let fonts = [DocumentFont::new("Doc Serif", "Regular", None), DocumentFont::new("Plain Sans", "Regular", None)];
    let status = |rows: Vec<craft_font_manager::missing::DocumentFontRow>| rows.into_iter().map(|row| row.status).collect::<Vec<_>>();
    assert_eq!(status(document_fonts(&catalog, &fonts)), [FontStatus::Missing, FontStatus::Installed]);
    assert_eq!(status(document_fonts_in(&catalog.view(scope), &fonts)), [FontStatus::Installed, FontStatus::Installed]);
}

/// A document font named with a format suffix is installed only when a face of that technology is; another
/// technology's face stands in for it, and it stays missing.
#[trial]
fn document_fonts_with_a_format_suffix_need_that_technology() {
    let catalog = catalog_of(&[
        &face("Mono Sans", "MonoSans-Regular", Kind::TrueType),
        &legacy_face("Legacy Sans", "Legacy Sans (OTF)"),
        &face("Alias (OTF)", "Alias", Kind::TrueType),
    ]);
    let fonts = [
        DocumentFont::new("Mono Sans (TT)", "Regular", None),
        DocumentFont::new("Mono Sans (OTF)", "Regular", None),
        DocumentFont::new("Mono Sans (OTF)", "Regular", Some("MonoSans-Regular (OTF)")),
        // A face's own name that ends like a suffix names that face.
        DocumentFont::new("Legacy Sans (OTF)", "Regular", None),
        // A PostScript name counts only the face's own PostScript name, not a family named like it.
        DocumentFont::new("Absent", "Regular", Some("Alias (OTF)")),
    ];
    let status: Vec<FontStatus> = document_fonts(&catalog, &fonts).into_iter().map(|row| row.status).collect();
    assert_eq!(status, [FontStatus::Installed, FontStatus::Missing, FontStatus::Missing, FontStatus::Installed, FontStatus::Missing]);
}

/// A TrueType face in Regular of the typographic family `family` (name ID 16) whose legacy family (ID 1) is `legacy`.
fn legacy_face(family: &str, legacy: &str) -> Vec<u8> {
    use write_fonts::FontBuilder;
    use write_fonts::tables::maxp::Maxp;
    use write_fonts::tables::name::{Name, NameRecord};
    use write_fonts::tables::os2::Os2;
    use write_fonts::types::{NameId, Tag};

    let records = vec![
        NameRecord::new(3, 1, 0x409, NameId::new(1), legacy.to_owned().into()),
        NameRecord::new(3, 1, 0x409, NameId::new(2), "Regular".to_owned().into()),
        NameRecord::new(3, 1, 0x409, NameId::new(4), format!("{family} Regular").into()),
        NameRecord::new(3, 1, 0x409, NameId::new(6), "LegacyFace-Regular".to_owned().into()),
        NameRecord::new(3, 1, 0x409, NameId::new(16), family.to_owned().into()),
        NameRecord::new(3, 1, 0x409, NameId::new(17), "Regular".to_owned().into()),
    ];
    let mut builder = FontBuilder::new();
    builder.add_table(&Name::new(records)).expect("name");
    builder.add_table(&Os2 { us_weight_class: 400, us_width_class: 5, ..Default::default() }).expect("OS/2");
    builder.add_table(&Maxp::new(1)).expect("maxp");
    builder.add_raw(Tag::new(b"glyf"), vec![0u8; 4]);
    builder.build()
}

/// Whether a closed picker over `catalog` holding `family` marks the family missing, in `view` when given, with the
/// duplicate rows of `distinct_duplicates`.
fn marked(catalog: Arc<Catalog>, view: Option<CatalogView>, family: &str, distinct_duplicates: bool) -> bool {
    let id = Rc::new(Cell::new(None));
    let seen = Rc::clone(&id);
    let mut family = family.to_owned();
    let mut fx = Fixture::new(move |ui| {
        let mut picker =
            FontPicker::new("Font family", Bind::bound(&mut family), &catalog).shown_as("Fallback Face").distinct_duplicates(distinct_duplicates);
        if let Some(view) = &view {
            picker = picker.view(view);
        }
        seen.set(Some(picker.show(ui).edit.response.id));
    });
    fx.in_room(Room::Window);
    fx.settle();
    fx.part_rect(id.get().expect("the picker"), PartKey::new("missing")).is_some()
}

/// A family named with a format suffix whose family has no face of that technology keeps the field's missing mark, as
/// `document_fonts` calls it missing; the suffix of a technology the family has clears it.
#[trial]
fn a_suffixed_family_without_a_face_of_its_technology_keeps_the_missing_mark() {
    let catalog = catalog_of(&[&face("Mono Sans", "MonoSans-Regular", Kind::TrueType)]);
    let fonts = [DocumentFont::new("Mono Sans (OTF)", "", None)];
    assert_eq!(document_fonts(&catalog, &fonts)[0].status, FontStatus::Missing, "the document calls it missing");
    for split in [false, true] {
        assert!(marked(Arc::clone(&catalog), None, "Mono Sans (OTF)", split), "another technology's face only stands in (split: {split})");
        assert!(!marked(Arc::clone(&catalog), None, "Mono Sans (TT)", split), "a face of the named technology is installed (split: {split})");
    }
}

/// A picker given a document's view lists the document's own families, shows a scoped face in place of the catalog's
/// face it supersedes, and judges the missing mark in the view.
#[trial]
fn a_picker_given_a_view_lists_and_finds_the_documents_own_fonts() {
    let catalog = catalog_of(&[&face("Plain Sans", "PlainSans-Regular", Kind::TrueType), &face("Other Mono", "OtherMono-Regular", Kind::TrueType)]);
    let scope = catalog.new_scope();
    for bytes in [face("Doc Serif", "DocSerif-Regular", Kind::TrueType), face("Plain Sans", "PlainSans-Regular", Kind::Cff)] {
        catalog.add_scoped_bytes(scope, bytes, Source::Document, &Limits::default()).expect("a font file");
    }
    let view = catalog.view(scope);

    let (fx, _) = opened(Arc::clone(&catalog), "Other Mono", |picker| picker);
    assert!(!painted(&fx, "Doc Serif"), "without the view the document's family is not listed");
    let shown = view.clone();
    let mut settings = FontPickerSettings::default();
    settings.preview = FontPreviewSize::None;
    let mut family = "Other Mono".to_owned();
    let listed = Arc::clone(&catalog);
    let mut fx = Fixture::new(move |ui| {
        FontPicker::new("Font family", Bind::bound(&mut family), &listed).settings(Bind::bound(&mut settings)).view(&shown).show(ui);
    });
    fx.in_room(Room::Window);
    fx.settle();
    open(&mut fx);
    assert!(painted(&fx, "Doc Serif"), "the view lists the document's family");
    let plain = fx.by_label("Plain Sans").expect("the superseded family's row");
    assert!(
        fx.texts().iter().any(|text| text.text == "O" && plain.rect.y_range().contains(text.rect.center().y)),
        "the family shows the document's CFF face in place of the catalog's TrueType face"
    );

    assert!(marked(Arc::clone(&catalog), None, "Doc Serif", false), "the catalog lacks the document's family");
    assert!(!marked(catalog, Some(view), "Doc Serif", false), "the view has it");
}

/// The Variable filter keeps a variable family that `color_format` shows as a colour font.
#[trial]
fn the_variable_filter_keeps_a_colour_variable_family_under_color_format() {
    use craft_font_manager::picker::FontFilters;
    let catalog =
        catalog_of(&[&face("Chroma Var", "ChromaVar-Regular", Kind::ColorVariable), &face("Flat Sans", "FlatSans-Regular", Kind::TrueType)]);
    let mut filters = FontFilters::default();
    filters.variable = true;
    let mut settings = FontPickerSettings::default();
    settings.preview = FontPreviewSize::None;
    let mut family = String::new();
    let mut fx = Fixture::new(move |ui| {
        FontPicker::new("Font family", Bind::bound(&mut family), &catalog)
            .settings(Bind::bound(&mut settings))
            .filters(Bind::bound(&mut filters))
            .color_format(true)
            .show(ui);
    });
    fx.in_room(Room::Window);
    fx.settle();
    open(&mut fx);
    assert!(painted(&fx, "CLR"), "the family shows as a colour font");
    assert!(painted(&fx, "Chroma Var"), "the Variable filter keeps it");
    assert!(!painted(&fx, "Flat Sans"), "the Variable filter drops a static family");
}

/// A picker told a Chinese interface language names a family in that script's records: Simplified Chinese takes a
/// Singapore record over a Taiwan one, Traditional Chinese a Macao record over a Simplified one, whatever their order.
#[trial]
fn a_chinese_interface_language_names_families_in_its_script() {
    let catalog = catalog_of(&[
        &styled_face("Script One", "Regular", "ScriptOne-Regular", Kind::TrueType, &[(0x0404, "台灣名一"), (0x1004, "新加坡名一")]),
        &styled_face("Script Two", "Regular", "ScriptTwo-Regular", Kind::TrueType, &[(0x0804, "简体名二"), (0x1404, "澳門名二")]),
    ]);
    let shown = |language: &'static str| {
        let (fx, _) = opened(Arc::clone(&catalog), "Script One", move |picker| picker.ui_language(language));
        ["台灣名一", "新加坡名一", "简体名二", "澳門名二"].into_iter().filter(|name| painted(&fx, name)).collect::<Vec<_>>()
    };
    assert_eq!(shown("zh-Hans"), ["新加坡名一", "简体名二"], "Simplified Chinese names");
    assert_eq!(shown("zh-Hant"), ["台灣名一", "澳門名二"], "Traditional Chinese names");
}

/// An app without the picker lists a document's view through `family_rows` and reads the class and scripts of a family
/// only the document holds.
#[trial]
fn a_documents_view_lists_and_reads_without_the_picker() {
    use craft_font_manager::classify::{class_of, class_of_in};
    use craft_font_manager::picker::{FamilyInfos, FamilyOptions, FontFilters, FontScript, family_rows};
    let catalog = catalog_of(&[&face("Plain Sans", "PlainSans-Regular", Kind::TrueType)]);
    let scope = catalog.new_scope();
    for bytes in [INTER_REGULAR.to_vec(), classified_face("Doc Serif", "Regular", 400, [2, 2, 5, 0, 0, 0, 0, 0, 0, 0])] {
        catalog.add_scoped_bytes(scope, bytes, Source::Document, &Limits::default()).expect("a font file");
    }
    let view = catalog.view(scope);
    let mut options = FamilyOptions::default();
    options.view = Some(view.clone());
    let listed = |infos: &FamilyInfos| {
        family_rows(&catalog, infos, "", None, &FontFilters::default(), &[], "en").into_iter().map(|row| row.family).collect::<Vec<_>>()
    };
    assert!(!listed(&FamilyInfos::of(&catalog)).iter().any(|family| family == "Inter"), "the catalog lacks the document's family");
    assert!(listed(&FamilyInfos::with_options(&catalog, options)).iter().any(|family| family == "Inter"), "the view lists it");
    assert!(class_of(&catalog, "Doc Serif").is_none() && class_of_in(&view, "Doc Serif").is_some(), "its class is read in the view");
    assert!(
        FontScript::of_family(&catalog, "Inter").is_empty() && FontScript::of_family_in(&view, "Inter").contains(&FontScript::Latin),
        "its scripts are read in the view"
    );
}
