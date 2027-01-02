//! The font picker's Appearance filter over synthetic faces built in memory: each property comes from the face's
//! own tables and outlines, the properties combine, and the rows show only when the host asks for them.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft_font_manager::craft_font_catalog::{Limits, Os, Source};
use craft_font_manager::picker::{
    FamilyInfos, FilterLayout, FontCase, FontFigures, FontFilters, FontPick, FontPicker, FontPickerSettings, FontProperties, FontScript, Grade,
    family_rows,
};
use craft_font_manager::{Catalog, FontEnv};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::testing::{Fixture, Room, trial};
use egui::{Key, Modifiers};
use write_fonts::FontBuilder;
use write_fonts::read::tables::glyf::CurvePoint;
use write_fonts::tables::cmap::Cmap;
use write_fonts::tables::fvar::{AxisInstanceArrays, Fvar, InstanceRecord, VariationAxisRecord};
use write_fonts::tables::glyf::{Contour, GlyfLocaBuilder, Glyph, SimpleGlyph};
use write_fonts::tables::gvar::{GlyphDelta, GlyphDeltas, GlyphVariations, Gvar, Tent};
use write_fonts::tables::head::Head;
use write_fonts::tables::hhea::Hhea;
use write_fonts::tables::hmtx::{Hmtx, LongMetric};
use write_fonts::tables::maxp::Maxp;
use write_fonts::tables::name::{Name, NameRecord};
use write_fonts::tables::os2::{Os2, SelectionFlags};
use write_fonts::types::{F2Dot14, FWord, Fixed, GlyphId, NameId, Tag};

/// What a synthetic face states and draws, in units of a 1000-unit em.
#[derive(Clone)]
struct Face {
    family: &'static str,
    style: &'static str,
    weight: u16,
    /// `usWidthClass`: 5 is normal, 3 condensed, 7 expanded.
    width: u16,
    /// `sxHeight`; `None` leaves the x-height to the top of `x`.
    x_height: Option<i16>,
    /// The top of the small letters (`x` and `o` included).
    small_top: i16,
    /// The top of the capitals.
    cap_top: i16,
    /// The top of `0`.
    zero_top: i16,
    /// The stroke of `o` at its sides and at its top and bottom.
    o_strokes: (i16, i16),
    /// Each small letter maps to its capital's glyph.
    caps_only: bool,
    blank: Option<char>,
    /// The top of `o`'s outer contour is a quadratic curve whose control point stands this far above it, so the
    /// curve rises half as far.
    o_bulge: i16,
    /// The counter of `o` sits this far left of center, so its left stroke is this much thinner and its right one
    /// this much thicker.
    o_shift: i16,
    /// A `wght` axis from 100 (the default) to 900 with a Regular instance at 400; at 900 the top of `x` rises by
    /// this much.
    x_rise: Option<i16>,
    /// The TrueType instructions of `x` raise its top by this much.
    x_instructed_rise: Option<i16>,
    /// The `cmap` holds only a Mac Roman table.
    mac_roman: bool,
}

fn face(family: &'static str) -> Face {
    Face {
        family,
        style: "Regular",
        weight: 400,
        width: 5,
        x_height: None,
        small_top: 480,
        cap_top: 700,
        zero_top: 700,
        o_strokes: (80, 80),
        caps_only: false,
        blank: None,
        o_bulge: 0,
        o_shift: 0,
        x_rise: None,
        x_instructed_rise: None,
        mac_roman: false,
    }
}

/// A `cmap` with one Mac Roman subtable (format 0). The characters are ASCII, whose codes are the same.
fn mac_roman_cmap(map: &[(char, GlyphId)]) -> Vec<u8> {
    let mut glyphs = [0u8; 256];
    for &(c, glyph) in map {
        glyphs[c as usize] = glyph.to_u32() as u8;
    }
    let mut cmap = [0u16, 1, 1, 0, 0, 12, 0, 262, 0].map(u16::to_be_bytes).concat();
    cmap.extend(glyphs);
    cmap
}

/// A closed rectangle contour from (`x0`, `y0`) to (`x1`, `y1`).
fn rect(x0: i16, y0: i16, x1: i16, y1: i16) -> Contour {
    let at = |x, y| CurvePoint { x, y, on_curve: true };
    Contour::from(vec![at(x0, y0), at(x0, y1), at(x1, y1), at(x1, y0)])
}

fn glyph(contours: Vec<Contour>) -> Glyph {
    let mut simple = SimpleGlyph { contours, ..SimpleGlyph::default() };
    simple.recompute_bounding_box();
    Glyph::Simple(simple)
}

/// The font file of `f`: `name`, `OS/2`, `head`, `hhea`, `hmtx`, `maxp`, `cmap` and outlines for A to Z, a to z and
/// `0`. Small letters are boxes up to `small_top`, `o` a box ring with `o_strokes`, capitals boxes up to `cap_top`.
fn font(f: &Face) -> Vec<u8> {
    let mut glyphs = vec![Glyph::Empty];
    let mut map: Vec<(char, GlyphId)> = Vec::new();
    for capital in 'A'..='Z' {
        map.push((capital, GlyphId::new(glyphs.len() as u32)));
        glyphs.push(if f.blank == Some(capital) { Glyph::Empty } else { glyph(vec![rect(50, 0, 550, f.cap_top)]) });
    }
    for (capital, small) in ('A'..='Z').zip('a'..='z') {
        if f.caps_only && f.blank != Some(small) && f.blank != Some(capital) {
            let id = map.iter().find(|(c, _)| *c == capital).map(|(_, id)| *id).unwrap_or(GlyphId::NOTDEF);
            map.push((small, id));
            continue;
        }
        map.push((small, GlyphId::new(glyphs.len() as u32)));
        if f.blank == Some(small) {
            glyphs.push(Glyph::Empty);
            continue;
        }
        let drawn = if small == 'o' {
            let (sides, ends) = f.o_strokes;
            let point = |x, y, on_curve| CurvePoint { x, y, on_curve };
            let top = f.small_top;
            let outer =
                vec![point(50, 0, true), point(50, top, true), point(275, top + f.o_bulge, false), point(500, top, true), point(500, 0, true)];
            vec![Contour::from(outer), rect(50 + sides - f.o_shift, ends, 500 - sides - f.o_shift, top - ends)]
        } else {
            vec![rect(50, 0, 450, f.small_top)]
        };
        let mut drawn = glyph(drawn);
        if let (Glyph::Simple(x), 'x', Some(rise)) = (&mut drawn, small, f.x_instructed_rise) {
            let [high, low] = (rise * 64).to_be_bytes();
            // SVTCA[y], PUSHB[0] 2, SLOOP, PUSHB[1] 1 2 (the top corners), PUSHW[0] distance in 1/64 pixel, SHPIX.
            x.instructions = vec![0x00, 0xB0, 2, 0x17, 0xB1, 1, 2, 0xB8, high, low, 0x38];
        }
        glyphs.push(drawn);
    }
    map.push(('0', GlyphId::new(glyphs.len() as u32)));
    glyphs.push(glyph(vec![rect(50, 0, 450, f.zero_top)]));

    let mut outlines = GlyfLocaBuilder::new();
    for g in &glyphs {
        outlines.add_glyph(g).expect("a valid glyph");
    }
    let (glyf, loca, loca_format) = outlines.build();
    let count = glyphs.len() as u16;

    let mut records = Vec::new();
    let mut add = |id: u16, text: String| records.push(NameRecord::new(3, 1, 0x409, NameId::new(id), text.into()));
    add(1, f.family.into());
    add(2, f.style.into());
    add(4, format!("{} {}", f.family, f.style));
    add(6, format!("{}-{}", f.family.replace(' ', ""), f.style));
    if f.x_rise.is_some() {
        add(255, "Weight".into());
        add(256, "Regular".into());
    }
    records.sort_by_key(|r| r.name_id);

    let mut builder = FontBuilder::new();
    builder.add_table(&Name::new(records)).expect("name");
    let os2 = Os2 {
        us_weight_class: f.weight,
        us_width_class: f.width,
        fs_selection: SelectionFlags::REGULAR,
        ul_code_page_range_1: Some(1),
        ul_code_page_range_2: Some(0),
        sx_height: Some(f.x_height.unwrap_or(0)),
        s_cap_height: Some(f.cap_top),
        us_default_char: Some(0),
        us_break_char: Some(32),
        us_max_context: Some(0),
        ..Default::default()
    };
    builder.add_table(&os2).expect("OS/2");
    let head = Head { units_per_em: 1000, index_to_loc_format: loca_format as i16, ..Default::default() };
    builder.add_table(&head).expect("head");
    let hhea = Hhea { ascender: FWord::new(800), descender: FWord::new(-200), number_of_h_metrics: count, ..Default::default() };
    builder.add_table(&hhea).expect("hhea");
    builder.add_table(&Hmtx::new(vec![LongMetric::new(600, 50); usize::from(count)], Vec::new())).expect("hmtx");
    builder.add_table(&Maxp::new(count)).expect("maxp");
    if f.mac_roman {
        builder.add_raw(Tag::new(b"cmap"), mac_roman_cmap(&map));
    } else {
        builder.add_table(&Cmap::from_mappings(map.clone()).expect("a cmap")).expect("cmap");
    }
    builder.add_table(&glyf).expect("glyf");
    builder.add_table(&loca).expect("loca");
    if let Some(rise) = f.x_rise {
        let axis = VariationAxisRecord {
            axis_tag: Tag::new(b"wght"),
            min_value: Fixed::from_f64(100.0),
            default_value: Fixed::from_f64(100.0),
            max_value: Fixed::from_f64(900.0),
            flags: 0,
            axis_name_id: NameId::new(255),
        };
        let regular =
            InstanceRecord { subfamily_name_id: NameId::new(256), flags: 0, coordinates: vec![Fixed::from_f64(400.0)], post_script_name_id: None };
        builder.add_table(&Fvar::new(AxisInstanceArrays::new(vec![axis], vec![regular]))).expect("fvar");
        let x = map.iter().find(|(c, _)| *c == 'x').map(|(_, id)| *id).expect("x is mapped");
        // The rectangle's corners in drawing order (its top is the second and third), then the four phantom points.
        let deltas: Vec<GlyphDelta> = [0, rise, rise, 0, 0, 0, 0, 0].into_iter().map(|dy| GlyphDelta::required(0, dy)).collect();
        let variations = (0..u32::from(count))
            .map(GlyphId::new)
            .map(|id| {
                let deltas = if id == x { vec![GlyphDeltas::new(vec![Tent::new(F2Dot14::ONE, None)], deltas.clone())] } else { Vec::new() };
                GlyphVariations::new(id, deltas)
            })
            .collect();
        builder.add_table(&Gvar::new(variations, 1).expect("a gvar")).expect("gvar");
    }
    builder.build()
}

fn catalog_of(faces: &[Face]) -> Arc<Catalog> {
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    for f in faces {
        catalog.add_bytes(font(f), Source::Bundled, &Limits::default()).expect("a font file");
    }
    catalog.rescan();
    catalog
}

/// The families of `catalog` the list keeps under `properties`.
fn kept(catalog: &Arc<Catalog>, properties: FontProperties) -> Vec<String> {
    let mut filters = FontFilters::default();
    filters.properties = properties;
    family_rows(catalog, &FamilyInfos::of(catalog), "", None, &filters, &[], "en").into_iter().map(|row| row.family).collect()
}

fn with(edit: impl FnOnce(&mut FontProperties)) -> FontProperties {
    let mut properties = FontProperties::default();
    edit(&mut properties);
    properties
}

/// A change to the catalog ranks the list again, even for the same catalog and the same family data: a family whose
/// face was removed leaves the list.
#[trial]
fn a_catalog_change_ranks_the_list_again() {
    let catalog = catalog_of(&[face("Book")]);
    catalog.add_bytes(font(&face("Poster")), Source::Document, &Limits::default()).expect("a font file");
    let infos = FamilyInfos::of(&catalog);
    let rows =
        || -> Vec<String> { family_rows(&catalog, &infos, "", None, &FontFilters::default(), &[], "en").into_iter().map(|row| row.family).collect() };
    assert_eq!(rows(), ["Book", "Poster"]);
    assert_eq!(catalog.remove_added(Source::Document), 1);
    assert_eq!(rows(), ["Book"], "the removed family leaves the list");
}

/// Weight and width come from every face of a family: a family with a bold face is heavy as well as regular, and a
/// condensed face makes its family narrow.
#[trial]
fn weight_and_width_keep_the_families_with_a_face_of_that_grade() {
    let bold = Face { style: "Bold", weight: 700, ..face("Pair") };
    let condensed = Face { width: 3, ..face("Narrow Set") };
    let catalog = catalog_of(&[face("Pair"), bold, face("Solo"), condensed, Face { weight: 200, ..face("Hairline") }]);
    assert_eq!(kept(&catalog, with(|p| p.weight = Some(Grade::High))), ["Pair"], "only the family with a bold face is heavy");
    let regular = kept(&catalog, with(|p| p.weight = Some(Grade::Medium)));
    assert!(regular.contains(&"Pair".to_owned()) && regular.contains(&"Solo".to_owned()), "regular: {regular:?}");
    assert!(!regular.contains(&"Hairline".to_owned()), "a family of only a light face is not regular");
    assert_eq!(kept(&catalog, with(|p| p.weight = Some(Grade::Low))), ["Hairline"]);
    assert_eq!(kept(&catalog, with(|p| p.width = Some(Grade::Low))), ["Narrow Set"], "the condensed face makes its family narrow");
    assert!(kept(&catalog, with(|p| p.width = Some(Grade::High))).is_empty(), "no face is expanded");
}

/// The x-height is `OS/2`'s `sxHeight` when the face states one, else the top of `x`; a face that states a tall
/// x-height is high even though its outlines are short.
#[trial]
fn height_reads_the_stated_x_height_else_the_top_of_x() {
    let catalog = catalog_of(&[
        Face { small_top: 400, ..face("Short") },
        Face { small_top: 560, ..face("Tall") },
        Face { small_top: 400, x_height: Some(560), ..face("Stated") },
    ]);
    assert_eq!(kept(&catalog, with(|p| p.height = Some(Grade::Low))), ["Short"]);
    assert_eq!(kept(&catalog, with(|p| p.height = Some(Grade::High))), ["Stated", "Tall"]);
}

/// A face that needs its TrueType instructions to draw correctly is measured with them: the stored `x` of both faces
/// is short, and the instructions make it tall.
#[trial]
fn a_face_that_needs_its_instructions_is_measured_with_them() {
    let short = |family| Face { small_top: 400, x_instructed_rise: Some(160), ..face(family) };
    let catalog = catalog_of(&[short("DFKai-SB"), short("Ordinary")]);
    assert_eq!(kept(&catalog, with(|p| p.height = Some(Grade::High))), ["DFKai-SB"]);
    assert_eq!(kept(&catalog, with(|p| p.height = Some(Grade::Low))), ["Ordinary"]);
}

/// A face whose only character table is Mac Roman passes the Latin filter and is measured by its letters.
#[trial]
fn a_mac_roman_face_is_latin_and_measured() {
    let catalog = catalog_of(&[Face { mac_roman: true, small_top: 560, ..face("Old Mac") }]);
    let mut latin = FontFilters::default();
    latin.script = Some(FontScript::Latin);
    let rows = family_rows(&catalog, &FamilyInfos::of(&catalog), "", None, &latin, &[], "en");
    assert_eq!(rows.iter().map(|row| row.family.as_str()).collect::<Vec<_>>(), ["Old Mac"]);
    assert_eq!(kept(&catalog, with(|p| p.height = Some(Grade::High))), ["Old Mac"]);
}

/// A family whose regular face is a named instance is measured at that instance's location, not at the font's
/// default: the default's `x` is short and the Regular instance's is tall.
#[trial]
fn a_named_instance_is_measured_at_its_own_location() {
    let catalog = catalog_of(&[Face { style: "Thin", weight: 100, small_top: 400, x_rise: Some(400), ..face("Flex") }]);
    assert_eq!(kept(&catalog, with(|p| p.height = Some(Grade::High))), ["Flex"]);
    assert!(kept(&catalog, with(|p| p.height = Some(Grade::Low))).is_empty(), "the default's short x does not count");
}

/// Contrast compares the thickest stroke of `o` with its thinnest, side by side. A curved edge counts as far as the
/// curve reaches, not as far as its control point stands: the domed top is 80 thick against 40 elsewhere, where its
/// control point would make it 120.
#[trial]
fn contrast_compares_the_strokes_of_o() {
    let catalog = catalog_of(&[
        face("Even"),
        Face { o_strokes: (100, 20), ..face("Sharp") },
        Face { o_strokes: (20, 40), ..face("Reversed") },
        Face { o_strokes: (40, 40), o_bulge: 80, ..face("Domed") },
        // 10 on the left and 70 on the right: the sides average 40, as thick as the ends.
        Face { o_strokes: (40, 40), o_shift: 30, ..face("Offset") },
    ]);
    assert_eq!(kept(&catalog, with(|p| p.contrast = Some(Grade::Low))), ["Even"]);
    let medium = kept(&catalog, with(|p| p.contrast = Some(Grade::Medium)));
    assert_eq!(medium, ["Domed", "Reversed"], "strokes twice as thick on the ends, the domed top's by the curve's height");
    let high = kept(&catalog, with(|p| p.contrast = Some(Grade::High)));
    assert_eq!(high, ["Offset", "Sharp"], "an offset counter is measured at its thinnest side");
}

/// A face whose small letters draw as its capitals is caps only; oldstyle figures stand near the x-height.
#[trial]
fn case_and_figures_read_the_outlines() {
    let catalog = catalog_of(&[face("Plain"), Face { caps_only: true, ..face("Titling") }, Face { zero_top: 500, ..face("Text Figures") }]);
    assert_eq!(kept(&catalog, with(|p| p.case = Some(FontCase::CapsOnly))), ["Titling"]);
    let standard = kept(&catalog, with(|p| p.case = Some(FontCase::Standard)));
    assert_eq!(standard, ["Plain", "Text Figures"]);
    assert_eq!(kept(&catalog, with(|p| p.figures = Some(FontFigures::Oldstyle))), ["Text Figures"]);
    let lining = kept(&catalog, with(|p| p.figures = Some(FontFigures::Lining)));
    assert_eq!(lining, ["Plain"], "a caps-only face has no x-height below its capitals to place its figures by");
}

/// Properties combine: only the families with every chosen property stay, and none chosen keeps them all.
#[trial]
fn chosen_properties_combine() {
    let catalog = catalog_of(&[
        Face { style: "Bold", weight: 700, zero_top: 500, ..face("Both") },
        Face { style: "Bold", weight: 700, ..face("Heavy Only") },
        Face { zero_top: 500, ..face("Oldstyle Only") },
    ]);
    let both = with(|p| {
        p.weight = Some(Grade::High);
        p.figures = Some(FontFigures::Oldstyle);
    });
    assert_eq!(kept(&catalog, both), ["Both"]);
    assert_eq!(kept(&catalog, FontProperties::default()).len(), 3, "nothing chosen keeps every family");
}

#[trial]
fn case_stays_unknown_without_comparable_outlines() {
    let catalog = catalog_of(&[
        Face { caps_only: true, blank: Some('a'), ..face("Blank Small") },
        Face { caps_only: true, blank: Some('A'), ..face("Blank Capital") },
        Face { blank: Some('a'), ..face("Standard") },
        Face { caps_only: true, ..face("Caps") },
    ]);
    assert_eq!(kept(&catalog, with(|p| p.case = Some(FontCase::Standard))), ["Standard"]);
    assert_eq!(kept(&catalog, with(|p| p.case = Some(FontCase::CapsOnly))), ["Caps"]);
}

/// An open library list over two families, in `layout`, with the Appearance rows when `properties` is set.
fn properties_rig(filters: Rc<RefCell<FontFilters>>, layout: FilterLayout, properties: bool) -> Fixture {
    properties_rig_on(filters, layout, properties, None)
}

fn properties_rig_on(filters: Rc<RefCell<FontFilters>>, layout: FilterLayout, properties: bool, jobs: Option<Arc<dyn craft_host::Jobs>>) -> Fixture {
    let catalog = catalog_of(&[face("Book"), Face { style: "Black", weight: 900, ..face("Poster") }]);
    let mut family = "Poster".to_owned();
    let mut settings = FontPickerSettings::default();
    let mut fx = Fixture::new(move |ui| {
        let mut filters = filters.borrow_mut();
        FontPicker::new("Font family", Bind::bound(&mut family), &catalog)
            .settings(Bind::bound(&mut settings))
            .filters(Bind::bound(&mut filters))
            .filter_layout(layout)
            .properties(properties)
            .show(ui);
    });
    if let Some(jobs) = jobs {
        let host = craft_host::Host::builder(craft_host::AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(jobs).build();
        fx.host(Arc::new(host));
    }
    fx.in_room(Room::Window);
    fx.settle();
    fx.key(Key::Tab, Modifiers::NONE);
    fx.key(Key::ArrowDown, Modifiers::ALT);
    fx.settle();
    fx
}

/// Whether `family` is named or painted in the open list.
fn listed(fx: &Fixture, family: &str) -> bool {
    fx.by_label(family).is_some() || fx.texts().iter().any(|painted| painted.text == family)
}

#[trial]
fn outline_properties_load_through_the_hosts_jobs() {
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let filters = Rc::new(RefCell::new(FontFilters::default()));
    filters.borrow_mut().properties.height = Some(Grade::Medium);
    let mut fx = properties_rig_on(filters, FilterLayout::Toolbar, true, Some(jobs.clone()));
    assert!(!listed(&fx, "Book"), "an unread outline does not count as a matching family");
    assert!(fx.texts().iter().any(|text| text.text == "Font information is loading."));
    assert!(jobs.waiting() > 0, "the host has not run the outline reads yet");
    jobs.run_all();
    fx.settle();
    jobs.run_all();
    fx.settle();
    assert!(listed(&fx, "Book"), "the matching family appears after its outline is read");
    assert!(!fx.texts().iter().any(|text| text.text == "Font information is loading."));
}

#[trial]
fn a_narrower_search_prioritizes_its_pending_reads() {
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let filters = Rc::new(RefCell::new(FontFilters::default()));
    filters.borrow_mut().properties.height = Some(Grade::Medium);
    let mut fx = properties_rig_on(filters, FilterLayout::Toolbar, true, Some(jobs.clone()));
    fx.type_text("Boo");
    fx.settle();
    assert!(!listed(&fx, "Book"), "the matching family's read is still pending");
    assert!(jobs.run_next(), "one queued read runs");
    fx.settle();
    assert!(listed(&fx, "Book"), "the search's read runs before unrelated pending reads");
    assert!(jobs.waiting() > 0, "unrelated reads remain queued");
}

#[trial]
fn outline_properties_resume_after_the_host_drops_a_lane() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let jobs = Arc::new(Refusing { ready: AtomicBool::new(false), jobs: craft_host::ManualJobs::new() });
    let filters = Rc::new(RefCell::new(FontFilters::default()));
    filters.borrow_mut().properties.height = Some(Grade::Medium);
    let mut fx = properties_rig_on(filters, FilterLayout::Toolbar, true, Some(jobs.clone()));
    assert!(!listed(&fx, "Book"));
    jobs.ready.store(true, Ordering::Relaxed);
    fx.settle();
    assert!(jobs.jobs.waiting() > 0, "a later frame retries the dropped lane");
    jobs.jobs.run_all();
    fx.settle();
    assert!(listed(&fx, "Book"));
}

/// The open list announces that font information is loading, and announces an empty result once it loads.
#[trial]
fn the_open_list_announces_loading_and_an_empty_result() {
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let filters = Rc::new(RefCell::new(FontFilters::default()));
    filters.borrow_mut().properties.height = Some(Grade::High);
    let mut fx = properties_rig_on(filters, FilterLayout::Toolbar, true, Some(jobs.clone()));
    let words = craft_font_manager::picker::FontPickerWords::default();
    let said = |fx: &Fixture, text: &str| {
        craft_ui::runtime::frame::take_output(fx.ctx()).announcements.iter().filter(|said| said.trim_end_matches('\u{200b}') == text).count()
    };
    fx.idle(2);
    assert_eq!(said(&fx, words.information_loading.as_str()), 1, "the loading line is announced once over several passes");
    jobs.run_all();
    fx.settle();
    assert!(jobs.waiting() == 0, "every read ran");
    assert_eq!(said(&fx, words.no_match_filters.as_str()), 1, "the empty result is announced once");
}

/// A host that drops every lane it is given until `ready` is set, and then hands them to `jobs`.
struct Refusing {
    ready: std::sync::atomic::AtomicBool,
    jobs: craft_host::ManualJobs,
}

impl craft_host::Jobs for Refusing {
    fn spawn(&self, name: &str, job: Box<dyn FnOnce() + Send>) {
        if self.ready.load(std::sync::atomic::Ordering::Relaxed) {
            craft_host::Jobs::spawn(&self.jobs, name, job);
        }
    }
}

/// A host that drops every lane sends no wake, so the list asks for a later pass itself: once the host takes lanes
/// again, that pass alone starts the reads.
#[trial]
fn outline_reads_dropped_by_the_host_ask_for_a_later_pass() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let setup = |outline| {
        let jobs = Arc::new(Refusing { ready: AtomicBool::new(false), jobs: craft_host::ManualJobs::new() });
        let family = Rc::new(RefCell::new("Book".to_owned()));
        let shown = Rc::clone(&family);
        let catalog = catalog_of(&[face("Book"), face("Poster")]);
        let mut filters = FontFilters::default();
        if outline {
            filters.properties.height = Some(Grade::Medium);
        }
        let mut fx = Fixture::new(move |ui| {
            FontPicker::new("Font family", Bind::bound(&mut *shown.borrow_mut()), &catalog).filters(Bind::bound(&mut filters)).show(ui);
        });
        let host = craft_host::Host::builder(craft_host::AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(jobs.clone()).build();
        fx.host(Arc::new(host));
        fx.in_room(Room::Window);
        fx.settle();
        fx.key(Key::Tab, Modifiers::NONE);
        (fx, jobs, family)
    };
    let (mut control, control_jobs, _) = setup(false);
    let (mut fx, jobs, family) = setup(true);
    // The arrow's pass submits the reads and asks for the retry. The key's own immediate passes come first, and the
    // focused field's caret asks for a pass of its own, so the wait is compared with a control that has no reads.
    for fx in [&mut control, &mut fx] {
        fx.key(Key::ArrowDown, Modifiers::NONE);
        fx.idle(2);
    }
    assert_eq!(control_jobs.jobs.waiting(), 0, "the control needs no outline reads");
    let control_delay = control.repaint_delay().expect("the focused control asks for a caret pass");
    let delay = fx.repaint_delay().expect("the waiting reads ask for a later pass");
    assert!(delay < control_delay, "the pending reads ask for an earlier pass: {delay:?} versus {control_delay:?}");
    jobs.ready.store(true, Ordering::Relaxed);
    fx.advance(delay.as_secs_f64()).idle(1);
    assert!(jobs.jobs.waiting() > 0, "the requested pass retries the dropped lane");
    jobs.jobs.run_all();
    fx.settle();
    assert_eq!(family.borrow().as_str(), "Poster", "the arrow waited for the reads");
}

/// How many host jobs an open list over Book and Poster runs with the Latin script filter on, with Heavy chosen in
/// the Weight dropdown when `heavy`.
fn script_reads_with_weight(heavy: bool) -> usize {
    use craft_font_manager::picker::FontScript;
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let filters = Rc::new(RefCell::new(FontFilters::default()));
    filters.borrow_mut().script = Some(FontScript::Latin);
    if heavy {
        filters.borrow_mut().properties.weight = Some(Grade::High);
    }
    let mut fx = properties_rig_on(filters, FilterLayout::Toolbar, true, Some(jobs.clone()));
    let mut ran = 0;
    for _ in 0..4 {
        ran += jobs.run_all();
        fx.settle();
    }
    // Poster is the field's value, so Book's row is the one that shows what the filters kept.
    assert_eq!(listed(&fx, "Book"), !heavy, "Book is Latin and regular");
    assert!(fx.texts().iter().all(|text| text.text != "Font information is loading."), "every read finished");
    ran
}

/// The weight and width come from the scan, so a family they rule out queues no script read: Heavy leaves only
/// Poster's reads, at most half of what both families run.
#[trial]
fn weight_and_width_narrow_the_list_before_script_reads() {
    let (heavy, all) = (script_reads_with_weight(true), script_reads_with_weight(false));
    assert!(heavy > 0, "Poster's script is read");
    assert!(heavy * 2 <= all, "the regular family is never read: {heavy} jobs with Heavy, {all} without");
}

/// A keyboard preview ends when its family leaves the rows, even while the new results are still loading.
#[trial]
fn a_keyboard_preview_ends_when_its_family_leaves_the_list() {
    use craft_behavior::Preview;
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let preview = Rc::new(RefCell::new(None::<String>));
    let shown = Rc::clone(&preview);
    let filters = Rc::new(RefCell::new(FontFilters::default()));
    let bound = Rc::clone(&filters);
    let catalog = catalog_of(&[face("Book"), Face { style: "Black", weight: 900, ..face("Poster") }]);
    let mut family = "Poster".to_owned();
    let mut fx = Fixture::new(move |ui| {
        let mut filters = bound.borrow_mut();
        let out = FontPicker::new("Font family", Bind::bound(&mut family), &catalog).filters(Bind::bound(&mut filters)).show(ui);
        match out.preview {
            Preview::Shows(family) => *shown.borrow_mut() = Some(family),
            Preview::Ended => *shown.borrow_mut() = None,
            _ => {}
        }
    });
    let host = craft_host::Host::builder(craft_host::AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(jobs.clone()).build();
    fx.host(Arc::new(host));
    fx.in_room(Room::Window);
    fx.settle();
    fx.key(Key::Tab, Modifiers::NONE);
    fx.key(Key::ArrowDown, Modifiers::ALT);
    fx.settle();
    fx.key(Key::ArrowUp, Modifiers::NONE);
    fx.settle();
    assert_eq!(preview.borrow().as_deref(), Some("Book"), "the arrow leads Book");
    // A height choice waits on outline reads, so the rows go empty while they load.
    filters.borrow_mut().properties.height = Some(Grade::Medium);
    fx.settle();
    assert!(jobs.waiting() > 0, "the outline reads are still pending");
    assert_eq!(*preview.borrow(), None, "Book left the list, so its preview ends");
}

/// Reads that the pass's replacement (`Reads::follow`) swaps for another jobs provider release the context their repaint
/// holds, though the old provider keeps a lane it never runs.
#[trial]
fn replaced_reads_release_the_repaint_an_unrun_lane_holds() {
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let (before, after) = craft_font_manager::picker::replaced_reads_hold(&jobs);
    assert!(jobs.waiting() > 0, "the old provider holds the lane unrun");
    assert_eq!(before, 2, "the repaint holds the context");
    assert_eq!(after, 1, "the replaced reads released the context");
}

/// The script filter and the shape reads use a bundled face's static bytes in place, so reading a face's tables makes
/// no short-lived copy of the font file.
#[trial]
fn table_reads_use_a_static_face_in_place() {
    static INTER: &[u8] = include_bytes!("../../../ui-contract/fonts/inter/Inter-Regular.ttf");
    let catalog = Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false);
    assert!(catalog.add_static(INTER, Source::Bundled).is_ok(), "bundled Inter must load");
    let face = catalog.faces().iter().find(|f| f.family == "Inter").cloned();
    let Some(face) = face else { panic!("Inter is listed") };
    let (scripts_from, shape_from, scripts) = craft_font_manager::picker::table_reads(&catalog, &face);
    assert_eq!(scripts_from, Some(INTER.as_ptr()), "the script read uses the static bytes");
    assert_eq!(shape_from, Some(INTER.as_ptr()), "the shape read uses the static bytes");
    assert!(scripts.contains(&craft_font_manager::picker::FontScript::Latin), "the scripts read from those bytes");
}

#[trial]
fn outline_properties_follow_replacement_host_jobs() {
    let first = Arc::new(craft_host::ManualJobs::new());
    let second = Arc::new(craft_host::ManualJobs::new());
    let filters = Rc::new(RefCell::new(FontFilters::default()));
    filters.borrow_mut().properties.height = Some(Grade::Medium);
    let mut fx = properties_rig_on(filters, FilterLayout::Toolbar, true, Some(first.clone()));
    assert!(first.waiting() > 0);
    let host = craft_host::Host::builder(craft_host::AppInfo { id: "replacement", name: "Replacement", version: "0" }).jobs(second.clone()).build();
    fx.host(Arc::new(host));
    fx.settle();
    assert!(second.waiting() > 0, "pending reads use the replacement host");
    second.run_all();
    fx.settle();
    assert!(listed(&fx, "Book"));
    first.run_all();
    fx.settle();
    assert!(listed(&fx, "Book"));
}

fn closed_property_field() -> (Fixture, Rc<RefCell<String>>, Arc<craft_host::ManualJobs>) {
    closed_property_field_from(&["Book", "Poster"])
}

fn closed_property_field_from(names: &[&'static str]) -> (Fixture, Rc<RefCell<String>>, Arc<craft_host::ManualJobs>) {
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let family = Rc::new(RefCell::new("Book".to_owned()));
    let shown = Rc::clone(&family);
    let catalog = catalog_of(&names.iter().map(|name| face(name)).collect::<Vec<_>>());
    let mut filters = FontFilters::default();
    filters.properties.height = Some(Grade::Medium);
    let mut fx = Fixture::new(move |ui| {
        FontPicker::new("Font family", Bind::bound(&mut *shown.borrow_mut()), &catalog).filters(Bind::bound(&mut filters)).show(ui);
        craft_ui::buttons::Button::new("Next").show(ui);
    });
    let host = craft_host::Host::builder(craft_host::AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(jobs.clone()).build();
    fx.host(Arc::new(host));
    fx.in_room(Room::Window);
    fx.settle();
    fx.key(Key::Tab, Modifiers::NONE);
    (fx, family, jobs)
}

#[trial]
fn closed_field_steps_wait_for_outline_properties() {
    let (mut fx, family, jobs) = closed_property_field();
    assert_eq!(jobs.waiting(), 0, "the closed field has not queued outline reads");
    fx.key(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(family.borrow().as_str(), "Book");
    assert!(jobs.waiting() > 0);
    jobs.run_all();
    fx.settle();
    assert_eq!(family.borrow().as_str(), "Poster", "the deferred arrow uses the complete filtered order");
}

#[trial]
fn closed_field_wheel_waits_for_outline_properties() {
    use craft_ui::testing::pointer::{moved, wheel_lines};
    let (mut fx, family, jobs) = closed_property_field();
    let field = fx.by_label("Font family").expect("the family field");
    fx.frame(vec![moved(field.center()), wheel_lines(-1.0)]);
    assert_eq!(family.borrow().as_str(), "Book");
    assert!(jobs.waiting() > 0);
    jobs.run_all();
    fx.settle();
    assert_eq!(family.borrow().as_str(), "Poster", "the deferred wheel uses the complete filtered order");
}

/// A trackpad gesture queued while outline reads load moves the family once the reads finish, and a gesture that the
/// device cancels before then moves nothing.
#[trial]
fn closed_field_drops_queued_notches_when_the_device_cancels_the_gesture() {
    use craft_ui::testing::pointer::{moved, trackpad};
    let cancel = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::Vec2::ZERO,
        phase: egui::TouchPhase::Cancel,
        modifiers: Modifiers::NONE,
        source: egui::MouseWheelSource::Trackpad,
    };
    for canceled in [false, true] {
        let (mut fx, family, jobs) = closed_property_field();
        let field = fx.by_label("Font family").expect("the family field");
        fx.frame(vec![moved(field.center()), trackpad(-60.0)]);
        if canceled {
            fx.frame(vec![cancel.clone()]);
        }
        assert!(jobs.waiting() > 0, "the gesture waits on outline reads");
        jobs.run_all();
        fx.settle();
        let expected = if canceled { "Book" } else { "Poster" };
        assert_eq!(family.borrow().as_str(), expected, "canceled: {canceled}");
    }
}

/// An arrow queued while outline reads load reports no pick once the picker has become read-only.
#[trial]
fn closed_field_drops_queued_steps_when_the_picker_becomes_read_only() {
    use craft_ui::contract::Props as _;
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let read_only = Rc::new(std::cell::Cell::new(false));
    let picks = Rc::new(RefCell::new(Vec::new()));
    let (locked, seen) = (Rc::clone(&read_only), Rc::clone(&picks));
    let catalog = catalog_of(&[face("Book"), face("Poster")]);
    let mut family = "Book".to_owned();
    let mut filters = FontFilters::default();
    filters.properties.height = Some(Grade::Medium);
    let mut fx = Fixture::new(move |ui| {
        let output =
            FontPicker::new("Font family", Bind::bound(&mut family), &catalog).filters(Bind::bound(&mut filters)).read_only(locked.get()).show(ui);
        seen.borrow_mut().extend(output.picked);
    });
    let host = craft_host::Host::builder(craft_host::AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(jobs.clone()).build();
    fx.host(Arc::new(host));
    fx.in_room(Room::Window);
    fx.settle();
    fx.key(Key::Tab, Modifiers::NONE);
    fx.key(Key::ArrowDown, Modifiers::NONE);
    assert!(jobs.waiting() > 0, "the arrow waits on outline reads");
    read_only.set(true);
    fx.settle();
    jobs.run_all();
    fx.settle();
    assert!(picks.borrow().is_empty(), "a read-only picker replays nothing: {:?}", picks.borrow());
}

/// A wheel notch, its explicit end and an arrow queued while outline reads load: the end commits the notch's family and
/// the arrow waits for the next pass. A host that replaces the family before that pass drops the arrow.
#[trial]
fn closed_field_drops_an_arrow_after_a_wheel_end_when_the_host_replaces_the_family() {
    use craft_ui::testing::pointer::{moved, wheel_lines};
    let (mut fx, family, jobs) = closed_property_field_from(&["Book", "Middle", "Poster"]);
    let field = fx.by_label("Font family").expect("the family field");
    fx.frame(vec![moved(field.center()), wheel_lines(-1.0)]);
    fx.advance(craft_behavior::GESTURE_GAP * 2.0).idle(1);
    fx.key(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(family.borrow().as_str(), "Book", "the inputs wait for the outline reads");
    jobs.run_all();
    fx.frame(Vec::new());
    assert_eq!(family.borrow().as_str(), "Middle", "the wheel's end commits its family and the arrow waits");
    *family.borrow_mut() = "Book".to_owned();
    fx.settle();
    assert_eq!(family.borrow().as_str(), "Book", "the waiting arrow does not step from the host's replacement family");
}

/// The open list ranks its candidates once while outline reads finish; each finished read filters the same order.
#[trial]
fn finished_outline_reads_reuse_the_ranked_candidates() {
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let catalog = catalog_of(&[face("Book"), face("Middle"), face("Poster"), face("Title")]);
    let mut family = "Title".to_owned();
    let mut filters = FontFilters::default();
    filters.properties.height = Some(Grade::Medium);
    let mut fx = Fixture::new(move |ui| {
        FontPicker::new("Font family", Bind::bound(&mut family), &catalog).filters(Bind::bound(&mut filters)).show(ui);
    });
    let host = craft_host::Host::builder(craft_host::AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(jobs.clone()).build();
    fx.host(Arc::new(host));
    fx.in_room(Room::Window);
    fx.settle();
    fx.key(Key::Tab, Modifiers::NONE);
    fx.key(Key::ArrowDown, Modifiers::ALT);
    fx.settle();
    assert!(jobs.waiting() > 0, "the open list waits on outline reads");
    let before = craft_font_manager::picker::rankings(fx.ctx());
    for _ in 0..4 {
        jobs.run_all();
        fx.settle();
    }
    assert!(listed(&fx, "Book"), "the finished reads list the matching families");
    assert_eq!(craft_font_manager::picker::rankings(fx.ctx()), before, "finished reads do not rank the candidates again");
}

/// Two wheel gestures queued while outline reads are pending stay two edits: the second gesture's start commits the
/// first one's stop, so Book to Middle and Middle to Poster are two picks.
#[trial]
fn closed_field_queued_wheel_gestures_stay_separate_edits() {
    assert_eq!(queued_wheel_gesture_picks(false, -1.0, false), ["Middle", "Poster"], "each gesture commits its own stop");
}

/// A caller that writes back only committed picks also gets both edits.
#[trial]
fn closed_field_queued_wheel_gestures_stay_separate_for_a_commit_only_caller() {
    assert_eq!(queued_wheel_gesture_picks(true, -1.0, false), ["Middle", "Poster"], "each gesture commits its own stop");
}

#[trial]
fn closed_field_queued_wheel_gestures_with_an_explicit_end_stay_separate_for_a_commit_only_caller() {
    assert_eq!(queued_wheel_gesture_picks(true, -1.0, true), ["Middle", "Poster", "Title"], "each gesture commits its own stop");
}

/// A queued gesture that ends where it started, a notch up from the first family, picks nothing.
#[trial]
fn closed_field_queued_wheel_gesture_that_stays_put_picks_nothing() {
    assert_eq!(queued_wheel_gesture_picks(false, 1.0, false), ["Middle"], "only the second gesture moves");
}

/// A queued gesture that scrolls past the last family, after one that reached it, picks nothing more.
#[trial]
fn closed_field_queued_wheel_gesture_past_the_last_family_picks_nothing() {
    assert_eq!(queued_wheel_gesture_picks(true, -3.0, false), ["Title"], "the second gesture cannot move");
}

/// A queued gesture that ends where it started and then ends explicitly, before the next gesture, picks nothing.
#[trial]
fn closed_field_queued_wheel_gesture_that_stays_put_with_an_explicit_end_picks_nothing() {
    use craft_ui::testing::pointer::{moved, wheel_lines};
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let picks = Rc::new(RefCell::new(Vec::<String>::new()));
    let seen = Rc::clone(&picks);
    let mut filters = FontFilters::default();
    filters.properties.height = Some(Grade::Medium);
    let catalog = catalog_of(&[face("Book"), face("Middle"), face("Poster")]);
    let mut family = "Book".to_owned();
    let mut fx = Fixture::new(move |ui| {
        let out = FontPicker::new("Font family", Bind::given(family.clone()), &catalog).filters(Bind::bound(&mut filters)).show(ui);
        if let Some(picked) = &out.picked {
            family = picked.clone();
        }
        seen.borrow_mut().extend(out.picked);
    });
    let host = craft_host::Host::builder(craft_host::AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(jobs.clone()).build();
    fx.host(Arc::new(host));
    fx.in_room(Room::Window);
    fx.settle();
    fx.key(Key::Tab, Modifiers::NONE);
    let field = fx.by_label("Font family").expect("the family field");
    fx.frame(vec![moved(field.center()), wheel_lines(1.0)]);
    assert!(jobs.waiting() > 0, "the outline reads are still pending");
    fx.advance(craft_behavior::GESTURE_GAP * 2.0).idle(1);
    fx.frame(vec![wheel_lines(-1.0)]);
    fx.advance(craft_behavior::GESTURE_GAP * 2.0).idle(1);
    assert!(picks.borrow().is_empty(), "both ends wait for the outline reads");
    jobs.run_all();
    fx.settle();
    assert_eq!(*picks.borrow(), ["Middle"], "only the second gesture moves");
}

/// Wheel notches queue in separate gestures while outline reads load: `first` lines, then one line down. With
/// `end_first`, an idle frame ends the first gesture before two more notches. With `commit_only`, the field is given
/// its value and takes back only committed picks.
fn queued_wheel_gesture_picks(commit_only: bool, first: f32, end_first: bool) -> Vec<String> {
    use craft_ui::testing::pointer::{moved, wheel_lines};
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let picks = Rc::new(RefCell::new(Vec::<String>::new()));
    let seen = Rc::clone(&picks);
    let catalog = catalog_of(&[face("Book"), face("Middle"), face("Poster"), face("Title")]);
    let mut family = "Book".to_owned();
    let mut filters = FontFilters::default();
    filters.properties.height = Some(Grade::Medium);
    let mut fx = Fixture::new(move |ui| {
        let bind = if commit_only { Bind::given(family.clone()) } else { Bind::bound(&mut family) };
        let out = FontPicker::new("Font family", bind, &catalog).filters(Bind::bound(&mut filters)).show(ui);
        if commit_only && let Some(picked) = &out.picked {
            family = picked.clone();
        }
        seen.borrow_mut().extend(out.picked);
    });
    let host = craft_host::Host::builder(craft_host::AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(jobs.clone()).build();
    fx.host(Arc::new(host));
    fx.in_room(Room::Window);
    fx.settle();
    fx.key(Key::Tab, Modifiers::NONE);
    let field = fx.by_label("Font family").expect("the family field");
    fx.frame(vec![moved(field.center()), wheel_lines(first)]);
    if end_first {
        fx.advance(craft_behavior::GESTURE_GAP * 2.0).idle(1);
        fx.frame(vec![wheel_lines(-1.0)]);
    }
    // The next notch lands in the pass where the previous gesture ends: one `Start` share and no `End` between them.
    fx.advance(craft_behavior::GESTURE_GAP * 2.0);
    fx.frame(vec![wheel_lines(-1.0)]);
    assert!(picks.borrow().is_empty(), "the gestures wait for the outline reads");
    jobs.run_all();
    fx.settle();
    fx.advance(craft_behavior::GESTURE_GAP * 2.0).idle(3);
    picks.take()
}

#[trial]
fn closed_field_preserves_multiple_steps_while_properties_load() {
    let (mut fx, family, jobs) = closed_property_field_from(&["Book", "Middle", "Poster"]);
    fx.key(Key::ArrowDown, Modifiers::NONE);
    fx.key(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(family.borrow().as_str(), "Book");
    jobs.run_all();
    fx.settle();
    assert_eq!(family.borrow().as_str(), "Poster", "both queued arrows advance the filtered order");
}

/// The queue of closed-field steps that wait on outline reads holds a bounded number of them: far more arrows than the
/// cap reach less far than the arrows entered, and the field neither runs to the last family nor stays put.
#[trial]
fn closed_field_queue_of_steps_waiting_on_reads_is_capped() {
    let names: Vec<&'static str> = std::iter::once("Book").chain((0..99).map(|at| &*Box::leak(format!("Fam{at:03}").into_boxed_str()))).collect();
    let (mut fx, family, jobs) = closed_property_field_from(&names);
    for _ in 0..200 {
        fx.key(Key::ArrowDown, Modifiers::NONE);
    }
    assert_eq!(family.borrow().as_str(), "Book", "the arrows wait for the outline reads");
    // Each pass submits at most 64 reads, so the families' reads finish over two passes.
    while jobs.run_all() > 0 {
        fx.settle();
    }
    fx.settle();
    let at = names.iter().position(|name| *name == family.borrow().as_str()).expect("a listed family");
    assert!(at > 0, "the queued arrows replay");
    assert!(at < names.len() - 1, "the queue held fewer arrows than were entered, so the field stops short of the last family");
}

#[trial]
fn closed_field_discards_pending_steps_after_focus_leaves() {
    let (mut fx, family, jobs) = closed_property_field();
    fx.key(Key::ArrowDown, Modifiers::NONE);
    let next = fx.by_label("Next").expect("another control");
    fx.click(&next);
    fx.settle();
    jobs.run_all();
    fx.settle();
    assert_eq!(family.borrow().as_str(), "Book", "leaving the field cancels the pending arrow");
}

#[trial]
fn opening_the_list_commits_a_wheel_gesture_whose_end_was_queued() {
    queued_wheel_end_dropped(true, false);
}

#[trial]
fn leaving_the_field_commits_a_wheel_gesture_whose_end_was_queued() {
    queued_wheel_end_dropped(false, false);
}

#[trial]
fn dropped_steps_cancel_a_wheel_gesture_after_the_host_changes_the_family() {
    queued_wheel_end_dropped(true, true);
    queued_wheel_end_dropped(false, true);
}

/// A wheel gesture whose end waits on outline reads commits nothing when the host selects a host row and the list
/// opens before the reads finish.
#[trial]
fn dropped_steps_cancel_a_wheel_gesture_after_the_host_row_changes() {
    use craft_font_manager::picker::{HostFontGroup, HostFontRow};
    use craft_ui::testing::pointer::{moved, wheel_lines};
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let current = Rc::new(RefCell::new(None::<String>));
    let shown = Rc::clone(&current);
    let family = Rc::new(RefCell::new("Book".to_owned()));
    let bound = Rc::clone(&family);
    let filters = Rc::new(RefCell::new(FontFilters::default()));
    let filtered = Rc::clone(&filters);
    let picks = Rc::new(RefCell::new(Vec::<String>::new()));
    let seen = Rc::clone(&picks);
    let catalog = catalog_of(&[face("Book"), face("Middle"), face("Poster")]);
    let rows = [HostFontRow::face("a", "A", None), HostFontRow::face("b", "B", None)];
    let mut fx = Fixture::new(move |ui| {
        let groups = [HostFontGroup::new(None, &rows)];
        let mut filters = filtered.borrow_mut();
        let mut family = bound.borrow_mut();
        let mut picker = FontPicker::new("Font family", Bind::bound(&mut family), &catalog).filters(Bind::bound(&mut filters)).host(&groups);
        if let Some(key) = shown.borrow().clone() {
            picker = picker.current_host(key);
        }
        seen.borrow_mut().extend(picker.show(ui).picked);
    });
    let host = craft_host::Host::builder(craft_host::AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(jobs.clone()).build();
    fx.host(Arc::new(host));
    fx.in_room(Room::Window);
    fx.settle();
    fx.key(Key::Tab, Modifiers::NONE);
    let field = fx.by_label("Font family").expect("the family field");
    fx.frame(vec![moved(field.center()), wheel_lines(-1.0)]);
    assert_eq!(family.borrow().as_str(), "Middle", "the wheel run proposes a family");
    filters.borrow_mut().properties.height = Some(Grade::Medium);
    fx.frame(vec![wheel_lines(-1.0)]);
    assert!(jobs.waiting() > 0, "the next notch waits on outline reads");
    fx.advance(craft_behavior::GESTURE_GAP * 2.0).idle(1);
    *current.borrow_mut() = Some("a".to_owned());
    fx.key(Key::ArrowDown, Modifiers::ALT);
    fx.settle();
    assert!(picks.borrow().is_empty(), "the host row cancels the open wheel run");
}

/// A wheel gesture that began before outline reads were needed, and whose later notches and end wait on them, is
/// committed when opening the list (`open`) or moving the focus away drops those steps. With `host_changed`, the host
/// replaces the family first, and the gesture commits nothing.
fn queued_wheel_end_dropped(open: bool, host_changed: bool) {
    use craft_ui::testing::pointer::{moved, wheel_lines};
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let family = Rc::new(RefCell::new("Book".to_owned()));
    let bound = Rc::clone(&family);
    let filters = Rc::new(RefCell::new(FontFilters::default()));
    let filtered = Rc::clone(&filters);
    let picks = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&picks);
    let catalog = catalog_of(&[face("Book"), face("Middle"), face("Poster")]);
    let mut fx = Fixture::new(move |ui| {
        let mut filters = filtered.borrow_mut();
        let mut family = bound.borrow_mut();
        let out = FontPicker::new("Font family", Bind::bound(&mut family), &catalog).filters(Bind::bound(&mut filters)).show(ui);
        if let Some(picked) = out.picked {
            seen.borrow_mut().push((picked, out.picked_by));
        }
        craft_ui::buttons::Button::new("Next").show(ui);
    });
    let host = craft_host::Host::builder(craft_host::AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(jobs.clone()).build();
    fx.host(Arc::new(host));
    fx.in_room(Room::Window);
    fx.settle();
    fx.key(Key::Tab, Modifiers::NONE);
    let field = fx.by_label("Font family").expect("the family field");
    fx.frame(vec![moved(field.center()), wheel_lines(-1.0)]);
    assert_eq!(family.borrow().as_str(), "Middle", "the wheel run proposes a family");
    assert!(picks.borrow().is_empty(), "the wheel run is still open");
    filters.borrow_mut().properties.height = Some(Grade::Medium);
    fx.frame(vec![wheel_lines(-1.0)]);
    assert!(jobs.waiting() > 0, "the next notch waits on outline reads");
    fx.advance(craft_behavior::GESTURE_GAP * 2.0).idle(1);
    assert!(picks.borrow().is_empty(), "the gesture's end waits with the notch");
    if host_changed {
        *family.borrow_mut() = "Poster".to_owned();
    }
    if open {
        fx.key(Key::ArrowDown, Modifiers::ALT);
    } else {
        let next = fx.by_label("Next").expect("another control");
        fx.click(&next);
    }
    fx.settle();
    if host_changed {
        assert!(picks.borrow().is_empty(), "the host's family cancels the open wheel run (open: {open})");
        assert_eq!(family.borrow().as_str(), "Poster", "the host's family stays (open: {open})");
    } else {
        assert_eq!(
            *picks.borrow(),
            [("Middle".to_owned(), Some(FontPick::Step))],
            "dropping the queued end commits the open wheel run (open: {open})"
        );
    }
}

#[trial]
fn closed_field_discards_pending_steps_after_the_family_changes() {
    let (mut fx, family, jobs) = closed_property_field_from(&["Book", "Middle", "Poster"]);
    fx.key(Key::ArrowDown, Modifiers::NONE);
    assert!(jobs.waiting() > 0);
    *family.borrow_mut() = "Middle".to_owned();
    jobs.run_all();
    fx.settle();
    assert_eq!(family.borrow().as_str(), "Middle", "the pending arrow does not advance the host's replacement value");
    fx.key(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(family.borrow().as_str(), "Poster", "a new arrow advances from the replacement value");
}

#[trial]
fn closed_field_discards_pending_steps_after_the_host_row_changes() {
    use craft_font_manager::picker::{HostFontGroup, HostFontRow};
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let current = Rc::new(RefCell::new("a".to_owned()));
    let shown = Rc::clone(&current);
    let catalog = catalog_of(&[face("Book")]);
    let rows = [HostFontRow::face("a", "A", None), HostFontRow::face("b", "B", None), HostFontRow::face("c", "C", None)];
    let mut family = String::new();
    let mut filters = FontFilters::default();
    filters.properties.height = Some(Grade::Medium);
    let mut fx = Fixture::new(move |ui| {
        let out = FontPicker::new("Font family", Bind::bound(&mut family), &catalog)
            .filters(Bind::bound(&mut filters))
            .host(&[HostFontGroup::new(None, &rows)])
            .current_host(shown.borrow().clone())
            .show(ui);
        if let Some(key) = out.host_picked {
            *shown.borrow_mut() = key;
        }
    });
    let host = craft_host::Host::builder(craft_host::AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(jobs.clone()).build();
    fx.host(Arc::new(host));
    fx.in_room(Room::Window);
    fx.settle();
    fx.key(Key::Tab, Modifiers::NONE);
    fx.key(Key::ArrowDown, Modifiers::NONE);
    assert!(jobs.waiting() > 0);
    *current.borrow_mut() = "b".to_owned();
    jobs.run_all();
    fx.settle();
    assert_eq!(current.borrow().as_str(), "b", "the pending arrow does not advance the replacement host row");
    fx.key(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(current.borrow().as_str(), "c", "a new arrow advances from the replacement host row");
}

#[trial]
fn closed_field_cancels_active_wheel_after_the_host_row_changes_while_properties_load() {
    wheel_host_change_while_properties_load(false);
}

#[trial]
fn closed_field_discards_continued_wheel_after_the_host_row_changes_while_properties_load() {
    wheel_host_change_while_properties_load(true);
}

fn wheel_host_change_while_properties_load(continues: bool) {
    use craft_font_manager::picker::{HostFontGroup, HostFontRow};
    use craft_ui::testing::pointer::{moved, wheel_lines};
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let current = Rc::new(RefCell::new(None::<String>));
    let shown = Rc::clone(&current);
    let family = Rc::new(RefCell::new("Book".to_owned()));
    let bound = Rc::clone(&family);
    let filters = Rc::new(RefCell::new(FontFilters::default()));
    let filtered = Rc::clone(&filters);
    let picks = Rc::new(RefCell::new(Vec::<String>::new()));
    let seen = Rc::clone(&picks);
    let host_picks = Rc::new(RefCell::new(Vec::<String>::new()));
    let host_seen = Rc::clone(&host_picks);
    let catalog = catalog_of(&[face("Book"), face("Middle"), face("Poster")]);
    let rows = [HostFontRow::face("a", "A", None), HostFontRow::face("b", "B", None)];
    let mut fx = Fixture::new(move |ui| {
        let groups = [HostFontGroup::new(None, &rows)];
        let mut filters = filtered.borrow_mut();
        let mut family = bound.borrow_mut();
        let mut picker = FontPicker::new("Font family", Bind::bound(&mut family), &catalog).filters(Bind::bound(&mut filters)).host(&groups);
        if let Some(key) = shown.borrow().clone() {
            picker = picker.current_host(key);
        }
        let out = picker.show(ui);
        seen.borrow_mut().extend(out.picked);
        host_seen.borrow_mut().extend(out.host_picked);
    });
    let host = craft_host::Host::builder(craft_host::AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(jobs.clone()).build();
    fx.host(Arc::new(host));
    fx.in_room(Room::Window);
    fx.settle();
    fx.key(Key::Tab, Modifiers::NONE);
    let field = fx.by_label("Font family").expect("the family field");
    fx.frame(vec![moved(field.center()), wheel_lines(-1.0)]);
    assert_eq!(family.borrow().as_str(), "Middle", "the active wheel proposes a family");
    assert!(picks.borrow().is_empty(), "the wheel edit is still active");
    filters.borrow_mut().properties.height = Some(Grade::Medium);
    fx.frame(vec![wheel_lines(-1.0)]);
    assert!(jobs.waiting() > 0, "the next notch waits for outline reads");
    if !continues {
        fx.advance(craft_behavior::GESTURE_GAP * 2.0).idle(1);
    }
    *current.borrow_mut() = Some("a".to_owned());
    if continues {
        fx.frame(vec![wheel_lines(-1.0)]);
    } else {
        fx.settle();
    }
    assert_eq!(family.borrow().as_str(), "Middle", "the host row changes without changing the family");
    jobs.run_all();
    fx.settle();
    if continues {
        fx.frame(vec![wheel_lines(-1.0)]);
        assert!(host_picks.borrow().is_empty(), "the canceled gesture cannot advance the replacement host row");
        fx.key(Key::ArrowDown, Modifiers::NONE);
        assert_eq!(*host_picks.borrow(), ["b"], "a new arrow still advances from the replacement host row");
        host_picks.borrow_mut().clear();
        fx.frame(vec![wheel_lines(-1.0)]);
        assert!(host_picks.borrow().is_empty(), "the remaining wheel ticks stay discarded after keyboard input");
        assert_eq!(family.borrow().as_str(), "Middle", "the canceled gesture cannot start another family edit");
        fx.advance(craft_behavior::GESTURE_GAP * 2.0).idle(3);
        assert!(picks.borrow().is_empty(), "the canceled gesture cannot commit a family");
    }
    fx.frame(vec![wheel_lines(-1.0)]);
    fx.advance(craft_behavior::GESTURE_GAP * 2.0).idle(3);
    assert_eq!(*host_picks.borrow(), ["b"], "the new gesture advances from the replacement host row");
    assert!(picks.borrow().is_empty(), "the new gesture cannot commit the discarded edit's family proposal");
}

#[trial]
fn closed_field_preserves_multiple_host_steps_while_properties_load() {
    use craft_font_manager::picker::{HostFontGroup, HostFontRow};
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let current = Rc::new(RefCell::new("a".to_owned()));
    let shown = Rc::clone(&current);
    let catalog = catalog_of(&[face("Book")]);
    let rows = [HostFontRow::face("a", "A", None), HostFontRow::face("b", "B", None), HostFontRow::face("c", "C", None)];
    let mut family = String::new();
    let mut filters = FontFilters::default();
    filters.properties.height = Some(Grade::Medium);
    let mut fx = Fixture::new(move |ui| {
        let out = FontPicker::new("Font family", Bind::bound(&mut family), &catalog)
            .filters(Bind::bound(&mut filters))
            .host(&[HostFontGroup::new(None, &rows)])
            .current_host(shown.borrow().clone())
            .show(ui);
        if let Some(key) = out.host_picked {
            *shown.borrow_mut() = key;
        }
    });
    let host = craft_host::Host::builder(craft_host::AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(jobs.clone()).build();
    fx.host(Arc::new(host));
    fx.in_room(Room::Window);
    fx.settle();
    fx.key(Key::Tab, Modifiers::NONE);
    fx.key(Key::ArrowDown, Modifiers::NONE);
    fx.key(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(current.borrow().as_str(), "a");
    jobs.run_all();
    fx.settle();
    assert_eq!(current.borrow().as_str(), "c", "both queued arrows advance through host rows");
}

/// Queued closed-field steps that pass a host row and stop on a family pick that family: the last stop decides, so
/// no host key is reported, and the family is the pick. `wheel` takes the second step with the wheel.
fn host_then_family_steps(wheel: bool) {
    use craft_font_manager::picker::{HostFontGroup, HostFontRow};
    use craft_ui::testing::pointer::{moved, wheel_lines};
    #[derive(Default)]
    struct Out {
        host: Vec<String>,
        picks: Vec<String>,
    }
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let seen = Rc::new(RefCell::new(Out::default()));
    let shown = Rc::clone(&seen);
    let catalog = catalog_of(&[face("Book")]);
    let rows = [HostFontRow::face("a", "A", None), HostFontRow::face("b", "B", None)];
    let mut family = String::new();
    let mut filters = FontFilters::default();
    filters.properties.height = Some(Grade::Medium);
    let mut fx = Fixture::new(move |ui| {
        let out = FontPicker::new("Font family", Bind::bound(&mut family), &catalog)
            .filters(Bind::bound(&mut filters))
            .host(&[HostFontGroup::new(None, &rows)])
            .current_host("a".to_owned())
            .show(ui);
        let mut seen = shown.borrow_mut();
        seen.host.extend(out.host_picked);
        seen.picks.extend(out.picked);
    });
    let host = craft_host::Host::builder(craft_host::AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(jobs.clone()).build();
    fx.host(Arc::new(host));
    fx.in_room(Room::Window);
    fx.settle();
    fx.key(Key::Tab, Modifiers::NONE);
    fx.key(Key::ArrowDown, Modifiers::NONE);
    if wheel {
        let field = fx.by_label("Font family").expect("the family field");
        fx.frame(vec![moved(field.center()), wheel_lines(-1.0)]);
    } else {
        fx.key(Key::ArrowDown, Modifiers::NONE);
    }
    assert!(seen.borrow().host.is_empty() && seen.borrow().picks.is_empty(), "the steps wait for the outline reads");
    jobs.run_all();
    fx.settle();
    if wheel {
        // The wheel's run picks its family when the gesture ends.
        fx.advance(craft_behavior::GESTURE_GAP * 2.0).idle(3);
    }
    let seen = seen.borrow();
    assert!(seen.host.is_empty(), "a later family stop reports no host key, got {:?}", seen.host);
    assert_eq!(seen.picks, ["Book"], "the family the steps stopped on is the pick");
}

/// How many host jobs an open list over Book and Poster runs for its height reads, with the Document set (Book only)
/// on when `set_on`.
fn outline_reads_with_set(set_on: bool) -> usize {
    use craft_font_manager::picker::FamilySet;
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let catalog = catalog_of(&[face("Book"), Face { style: "Black", weight: 900, ..face("Poster") }]);
    let members = vec!["book".to_owned()];
    // The field shows another family, so only Book's result row can paint its name.
    let mut family = "Poster".to_owned();
    let mut filters = FontFilters::default();
    filters.properties.height = Some(Grade::Medium);
    if set_on {
        filters.sets = vec!["document".to_owned()];
    }
    let mut fx = Fixture::new(move |ui| {
        let sets = [FamilySet::new("document", "Document", &members)];
        FontPicker::new("Font family", Bind::bound(&mut family), &catalog).filters(Bind::bound(&mut filters)).sets(&sets).show(ui);
    });
    let host = craft_host::Host::builder(craft_host::AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(jobs.clone()).build();
    fx.host(Arc::new(host));
    fx.in_room(Room::Window);
    fx.settle();
    fx.key(Key::Tab, Modifiers::NONE);
    fx.key(Key::ArrowDown, Modifiers::ALT);
    fx.settle();
    let mut ran = 0;
    for _ in 0..4 {
        ran += jobs.run_all();
        fx.settle();
    }
    assert!(listed(&fx, "Book"), "Book is in the set and matches the height");
    ran
}

/// An enabled family set narrows the list before the property filters, so families outside it queue no outline reads.
#[trial]
fn an_enabled_set_keeps_families_outside_it_from_queuing_outline_reads() {
    assert!(outline_reads_with_set(true) < outline_reads_with_set(false), "the set's other family is never read");
}

/// An outline read that finishes while the list is open keeps the keyboard lead where the arrows left it: the next
/// arrow moves on from that row.
#[trial]
fn finished_outline_reads_keep_the_open_lists_lead() {
    use craft_behavior::Preview;
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let preview = Rc::new(RefCell::new(None::<String>));
    let shown = Rc::clone(&preview);
    let catalog = catalog_of(&[face("Book"), face("Middle"), face("Poster")]);
    let mut family = "Book".to_owned();
    let mut filters = FontFilters::default();
    filters.properties.height = Some(Grade::Medium);
    let mut fx = Fixture::new(move |ui| {
        let out = FontPicker::new("Font family", Bind::bound(&mut family), &catalog).filters(Bind::bound(&mut filters)).show(ui);
        match out.preview {
            Preview::Shows(family) => *shown.borrow_mut() = Some(family),
            Preview::Ended => *shown.borrow_mut() = None,
            _ => {}
        }
    });
    let host = craft_host::Host::builder(craft_host::AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(jobs.clone()).build();
    fx.host(Arc::new(host));
    fx.in_room(Room::Window);
    fx.settle();
    fx.key(Key::Tab, Modifiers::NONE);
    fx.key(Key::ArrowDown, Modifiers::ALT);
    fx.settle();
    // Book is the field's text, so only Middle and Poster show whether their rows are read.
    while !(listed(&fx, "Middle") && listed(&fx, "Poster")) && jobs.run_next() {
        fx.settle();
    }
    assert!(fx.texts().iter().any(|text| text.text == "Font information is loading."), "a read is still pending");
    // The lead starts on the first row read (Poster); the arrow moves it up to Middle.
    fx.key(Key::ArrowUp, Modifiers::NONE);
    fx.settle();
    assert_eq!(preview.borrow().as_deref(), Some("Middle"), "the arrow leads Middle");
    jobs.run_all();
    fx.settle();
    jobs.run_all();
    fx.settle();
    assert!(!fx.texts().iter().any(|text| text.text == "Font information is loading."), "every read finished");
    fx.key(Key::ArrowUp, Modifiers::NONE);
    fx.settle();
    assert_eq!(preview.borrow().as_deref(), Some("Book"), "the next arrow moves on from Middle to the row read last");
}

#[trial]
fn closed_field_arrows_from_a_host_row_to_a_family_pick_the_family() {
    host_then_family_steps(false);
}

#[trial]
fn closed_field_wheel_from_a_host_row_to_a_family_picks_the_family() {
    host_then_family_steps(true);
}

/// Queued closed-field arrows that pass a family and stop on a host row report the host row and leave the family
/// binding as it was: the family stepped past is not written.
#[trial]
fn closed_field_arrows_past_a_family_to_a_host_row_leave_the_family() {
    use craft_font_manager::picker::{HostFontGroup, HostFontRow};
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let hosts = Rc::new(RefCell::new(Vec::<String>::new()));
    let family = Rc::new(RefCell::new("Poster".to_owned()));
    let (seen_hosts, seen_family) = (Rc::clone(&hosts), Rc::clone(&family));
    let catalog = catalog_of(&[face("Book"), face("Poster")]);
    let rows = [HostFontRow::face("a", "A", None)];
    let mut filters = FontFilters::default();
    filters.properties.height = Some(Grade::Medium);
    let mut fx = Fixture::new(move |ui| {
        let out = FontPicker::new("Font family", Bind::bound(&mut *seen_family.borrow_mut()), &catalog)
            .filters(Bind::bound(&mut filters))
            .host(&[HostFontGroup::new(None, &rows)])
            .show(ui);
        seen_hosts.borrow_mut().extend(out.host_picked);
    });
    let host = craft_host::Host::builder(craft_host::AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(jobs.clone()).build();
    fx.host(Arc::new(host));
    fx.in_room(Room::Window);
    fx.settle();
    fx.key(Key::Tab, Modifiers::NONE);
    fx.key(Key::ArrowUp, Modifiers::NONE);
    fx.key(Key::ArrowUp, Modifiers::NONE);
    assert!(hosts.borrow().is_empty(), "the arrows wait for the outline reads");
    jobs.run_all();
    fx.settle();
    assert_eq!(*hosts.borrow(), ["a"], "the host row the arrows stopped on is reported");
    assert_eq!(family.borrow().as_str(), "Poster", "Book, stepped past, is not written");
}

/// Picks Heavy in the open list's Weight dropdown.
fn pick_heavy(fx: &mut Fixture) {
    let weight = fx.by_label("Weight").expect("the weight dropdown");
    fx.click(&weight);
    fx.settle();
    let heavy = fx.by_label("Heavy").expect("the weight dropdown's Heavy choice");
    fx.click(&heavy);
    fx.settle();
}

/// The dropdowns show only when the host asks for them; under the toggle row, a choice narrows the list.
#[trial]
fn the_property_dropdowns_show_when_asked_and_a_choice_narrows_the_list() {
    let filters = Rc::new(RefCell::new(FontFilters::default()));
    let fx = properties_rig(Rc::clone(&filters), FilterLayout::Toolbar, false);
    assert!(fx.by_label("Weight").is_none(), "no property dropdowns unless asked");

    let mut fx = properties_rig(Rc::clone(&filters), FilterLayout::Toolbar, true);
    assert!(listed(&fx, "Book"), "every family lists before a choice");
    pick_heavy(&mut fx);
    assert_eq!(filters.borrow().properties.weight, Some(Grade::High), "the choice is in the filters");
    assert!(!listed(&fx, "Book"), "the regular family leaves the list");
}

#[trial]
fn property_labels_stay_with_their_dropdowns_when_wrapping() {
    let filters = Rc::new(RefCell::new(FontFilters::default()));
    let mut fx = properties_rig(filters, FilterLayout::Toolbar, true);
    let mut wrapped = false;
    for width in (360..=920).step_by(17) {
        fx.room(egui::vec2(width as f32, 720.0));
        fx.settle();
        let weight = fx.by_label("Weight").expect("the weight dropdown").rect;
        let figures = fx.by_label("Figures").expect("the figures dropdown").rect;
        wrapped |= figures.min.y > weight.max.y;
        for name in ["Weight", "Width", "Height", "Contrast", "Case", "Figures"] {
            let label = fx.texts().iter().find(|text| text.text == name).expect("the property label").rect;
            let control = fx.by_label(name).expect("the property dropdown").rect;
            assert!(label.min.y < control.max.y && label.max.y > control.min.y, "{name} stays on its dropdown's line at width {width}");
        }
    }
    assert!(wrapped, "the property controls span more than one line");
}

/// In the chips layout the dropdowns open behind the Appearance chip, so the closed chip adds no row, and turning
/// the chip off clears the choices it holds.
#[trial]
fn the_appearance_chip_opens_the_dropdowns_and_turned_off_clears_them() {
    let filters = Rc::new(RefCell::new(FontFilters::default()));
    let fx = properties_rig(Rc::clone(&filters), FilterLayout::Chips, false);
    assert!(fx.by_label("Appearance").is_none(), "no chip unless asked");

    let mut fx = properties_rig(Rc::clone(&filters), FilterLayout::Chips, true);
    assert!(fx.by_label("Weight").is_none(), "the dropdowns wait for the chip");
    let chip = fx.by_label("Appearance").expect("the Appearance chip");
    fx.click(&chip);
    fx.settle();
    pick_heavy(&mut fx);
    assert_eq!(filters.borrow().properties.weight, Some(Grade::High), "the choice is in the filters");
    let chip = fx.by_label("Appearance").expect("the Appearance chip");
    fx.click(&chip);
    fx.settle();
    assert!(!filters.borrow().properties.any(), "turning the chip off clears its choices");
    assert!(fx.by_label("Weight").is_none(), "and closes the dropdowns");
}
