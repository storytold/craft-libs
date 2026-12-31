//! The font menu's size: it stays one size while it is open, whatever the filters and the typed text leave in the list.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft_font_manager::Catalog;
use craft_font_manager::picker::{
    FilterLayout, FontClass, FontFilters, FontPicker, FontPickerKind, FontPickerSettings, FontPreviewSize, FontScript, Grade, HostFontGroup,
    HostFontRow, IndicFontPreset,
};
use craft_theme::{Size, TextSize};
use craft_ui::buttons::IconButtonStyle;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{Bind, Role, Show as _};
use craft_ui::runtime::env::{Label, Overrides, Scale, with_env};
use craft_ui::style::Adjust;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Order, Rect, Shape, Vec2};

use super::picker::{catalog_of, classified_face, named_face, open};

/// A family name longer than any name column.
const LONG_NAME: &str = "Baskerville Old Style Semibold Condensed Display Extra Wide Alternate Numerals";

// PANOSE digits: a Latin text serif, a Latin text sans serif and a Latin handwritten face.
const SERIF: [u8; 10] = [2, 2, 0, 0, 0, 0, 0, 0, 0, 0];
const SANS: [u8; 10] = [2, 11, 0, 0, 0, 0, 0, 0, 0, 0];
const HANDWRITTEN: [u8; 10] = [3, 0, 0, 0, 0, 0, 0, 0, 0, 0];

/// `sans` sans serifs with short names, a serif named [`LONG_NAME`] and the handwritten Quill, in two styles. No family
/// is a slab serif.
fn families(sans: usize) -> Arc<Catalog> {
    let mut faces: Vec<Vec<u8>> = (0..sans).map(|at| classified_face(&format!("Plain {at:02}"), "Regular", 400, SANS)).collect();
    faces.push(classified_face(LONG_NAME, "Regular", 400, SERIF));
    faces.push(classified_face("Quill", "Regular", 400, HANDWRITTEN));
    faces.push(classified_face("Quill", "Bold", 700, HANDWRITTEN));
    catalog_of(&faces.iter().map(Vec::as_slice).collect::<Vec<_>>())
}

/// The window of a menu with room for its whole width.
const WINDOW: Vec2 = Vec2::new(1400.0, 1000.0);

/// What a menu under test is opened with.
struct Menu {
    catalog: Arc<Catalog>,
    family: &'static str,
    layout: FilterLayout,
    kind: FontPickerKind,
    change: fn(&mut Overrides),
    /// The host binds the filters.
    filtered: bool,
    /// The scripts the toolbar's Script select offers; without any it shows none.
    scripts: &'static [FontScript],
    /// The preview text, which the banner shows.
    text: &'static str,
    recent: &'static [&'static str],
    served: &'static [&'static str],
    actions: &'static [&'static str],
    /// The names of the faces in the host's group.
    host: &'static [&'static str],
    preview: FontPreviewSize,
    window: Vec2,
    density: Size,
    text_size: TextSize,
    scale: f32,
}

impl Menu {
    fn new(catalog: Arc<Catalog>) -> Menu {
        Menu {
            catalog,
            family: "Plain 01",
            layout: FilterLayout::Toolbar,
            kind: FontPickerKind::Library,
            change: |_| {},
            filtered: true,
            scripts: &[FontScript::Latin, FontScript::Devanagari],
            text: "Sample",
            recent: &["Plain 02"],
            served: &[],
            actions: &[],
            host: &[],
            preview: FontPreviewSize::default(),
            window: WINDOW,
            density: Size::default(),
            text_size: TextSize::default(),
            scale: 1.0,
        }
    }

    /// The open menu, and the filters it binds.
    fn open(self) -> (Fixture, Rc<RefCell<FontFilters>>) {
        let Menu { catalog, family, layout, kind, change, filtered, scripts, text, preview, window, density, text_size, scale, .. } = self;
        let served: Vec<String> = self.served.iter().map(|family| (*family).to_owned()).collect();
        let actions: Vec<Label> = self.actions.iter().map(|action| Label::from(*action)).collect();
        let host: Vec<HostFontRow> = self.host.iter().map(|name| HostFontRow::face(*name, *name, None)).collect();
        let filters = Rc::new(RefCell::new(FontFilters::default()));
        let shown = Rc::clone(&filters);
        let mut family = family.to_owned();
        let mut settings = FontPickerSettings::default();
        settings.preview = preview;
        settings.recent = self.recent.iter().map(|family| (*family).to_owned()).collect();
        let mut fx = Fixture::new(move |ui| {
            let mut filters = shown.borrow_mut();
            let groups = [HostFontGroup::new(Some(Label::from("Document fonts")), &host)];
            let mut picker = FontPicker::new("Font family", Bind::bound(&mut family), &catalog)
                .settings(Bind::bound(&mut settings))
                .filter_layout(layout)
                .scripts(scripts)
                .preview_text(text)
                .served(&served)
                .actions(&actions)
                .host(&groups)
                .kind(kind);
            if filtered {
                picker = picker.filters(Bind::bound(&mut *filters));
            }
            with_env(ui, change, |ui| picker.show(ui));
        });
        fx.density(density).text_size(text_size).scale(Scale::new(scale)).window(window);
        fx.settle();
        open(&mut fx);
        (fx, filters)
    }
}

/// The rect of the open menu: the largest layer above the window's background.
fn menu(fx: &Fixture) -> Rect {
    fx.ctx()
        .memory(|memory| {
            let above: Vec<_> = memory.layer_ids().filter(|layer| layer.order != Order::Background).collect();
            above.into_iter().filter_map(|layer| memory.area_rect(layer.id)).max_by(|a, b| a.area().total_cmp(&b.area()))
        })
        .expect("the open menu")
}

/// The menu's rect under the filters `set` turns on, alone.
fn filtered(fx: &mut Fixture, filters: &Rc<RefCell<FontFilters>>, set: impl FnOnce(&mut FontFilters)) -> Rect {
    let mut now = FontFilters::default();
    set(&mut now);
    *filters.borrow_mut() = now;
    fx.settle();
    menu(fx)
}

/// Whether the two rects are the same to within the pixel grid.
fn same(a: Rect, b: Rect) -> bool {
    (a.min - b.min).abs().max_elem() < 0.5 && (a.max - b.max).abs().max_elem() < 0.5
}

/// The menu `of` keeps its rect under filters that leave few, many and no families, and under typed text that matches
/// one family and none.
fn keeps_its_rect(name: &str, of: Menu) {
    let (mut fx, filters) = of.open();
    let all = menu(&fx);
    type Set = fn(&mut FontFilters);
    let cases: [(&str, Set); 8] = [
        ("many short names", |f| f.class = Some(FontClass::SansSerif)),
        ("the long name", |f| f.class = Some(FontClass::Serif)),
        ("one family", |f| f.class = Some(FontClass::Handwritten)),
        ("an empty class", |f| f.class = Some(FontClass::SlabSerif)),
        ("no favorites", |f| f.favorites = true),
        ("similar fonts", |f| f.similar = Some("Plain 01".to_owned())),
        ("a script and a preset", |f| {
            f.script = Some(FontScript::Devanagari);
            f.indic_preset = Some(IndicFontPreset::NotoSerifSouthIndian);
        }),
        ("a summary longer than the menu", |f| {
            f.class = Some(FontClass::Serif);
            (f.variable, f.favorites, f.similar) = (true, true, Some(LONG_NAME.to_owned()));
            (f.properties.weight, f.properties.width, f.properties.height) = (Some(Grade::Low), Some(Grade::High), Some(Grade::Medium));
        }),
    ];
    for (case, set) in cases {
        let now = filtered(&mut fx, &filters, set);
        assert!(same(now, all), "{name}, {case}: {now:?}, unfiltered {all:?}");
    }
    filtered(&mut fx, &filters, |_| {});
    for typed in ["quill", "qx"] {
        fx.key(Key::A, Modifiers::COMMAND).type_text(typed).settle();
        let now = menu(&fx);
        assert!(same(now, all), "{name}, typed {typed}: {now:?}, unfiltered {all:?}");
    }
}

#[trial]
fn the_toolbar_menu_keeps_its_rect_whatever_the_list_holds() {
    keeps_its_rect("in a large window", Menu::new(families(12)));
    keeps_its_rect("comfortable, large text", Menu { density: Size::Comfortable, text_size: TextSize::Medium, ..Menu::new(families(12)) });
    keeps_its_rect("in a small window", Menu { window: Vec2::new(700.0, 500.0), ..Menu::new(families(12)) });
}

#[trial]
fn the_chips_menu_keeps_its_rect_whatever_the_list_holds() {
    keeps_its_rect("chips", Menu { layout: FilterLayout::Chips, ..Menu::new(families(4)) });
    keeps_its_rect("chips, comfortable", Menu { layout: FilterLayout::Chips, density: Size::Comfortable, ..Menu::new(families(4)) });
}

#[trial]
fn the_plain_menu_keeps_its_rect_whatever_the_list_holds() {
    keeps_its_rect("plain", Menu { kind: FontPickerKind::Plain, ..Menu::new(families(20)) });
    let rows = Menu { actions: &["Add Font…"], host: &["Document Sans"], preview: FontPreviewSize::None, ..Menu::new(families(2)) };
    keeps_its_rect("plain, few fonts, host and action rows and no samples", Menu { kind: FontPickerKind::Plain, ..rows });
}

/// The class under the pointer stays under it: a click on a class moves no row of the class column.
#[trial]
fn a_click_on_a_class_leaves_the_class_column_where_it_is() {
    let (mut fx, _filters) = Menu::new(families(20)).open();
    let rows = |fx: &Fixture| ["All Classes", "Handwritten", "Decorative"].map(|class| fx.by_label(class).expect("the class's row").rect);
    let before = rows(&fx);
    let handwritten = fx.by_label("Handwritten").expect("the Handwritten class");
    fx.click(&handwritten).settle();
    assert!(fx.by_label("Favorite Plain 01").is_none(), "the class narrows the list");
    let after = rows(&fx);
    assert!(before.iter().zip(&after).all(|(a, b)| same(*a, *b)), "{before:?} then {after:?}");
}

/// The banner's sample follows the family under the pointer, so its width sets no width of the menu.
#[trial]
fn the_banners_text_does_not_size_the_menu() {
    const LONG: &str = "A sentence selected in the document, far longer than the menu is wide, shown in the family under the pointer";
    let faces: [&[u8]; 1] = [epaint_default_fonts::HACK_REGULAR];
    let of = |text| Menu { text, family: "Hack", ..Menu::new(catalog_of(&faces)) }.open().0;
    let (short, long) = (of("Ag"), of(LONG));
    let banner = long.by_label("Font preview: Hack").expect("the banner").rect;
    let inside = long.texts().iter().any(|painted| painted.text == LONG && banner.contains_rect(painted.rect));
    assert!(inside, "the banner {banner:?} shows the text inside it: {:?}", long.texts());
    assert!(same(menu(&short), menu(&long)), "{:?} and {:?}", menu(&short), menu(&long));
}

/// A family's name longer than the banner is cut at the banner's width.
#[trial]
fn a_long_family_name_is_cut_in_the_banner() {
    const FAMILY: &str = "Baskerville Old Style Semibold Condensed Display Extra Wide Alternate Numerals Small Capitals Titling Swash Ornaments Text";
    let face = classified_face(FAMILY, "Regular", 400, SERIF);
    let (fx, _) = Menu { family: FAMILY, kind: FontPickerKind::Plain, ..Menu::new(catalog_of(&[&face])) }.open();
    let banner = fx.by_label(&format!("Font preview: {FAMILY}")).expect("the banner").rect;
    let names = fx.texts().iter().filter(|painted| painted.text == FAMILY && banner.contains(painted.rect.left_top()));
    let names: Vec<_> = names.map(|painted| (painted.rect, painted.elided)).collect();
    let [(name, true)] = names[..] else { panic!("the banner cuts the name: {names:?}") };
    assert!(banner.contains_rect(name), "{name:?} in {banner:?}");
}

/// A name longer than its column is cut before the badge, and its row's tooltip holds it whole.
#[trial]
fn a_long_family_name_is_cut_in_its_column_and_whole_in_a_tooltip() {
    let (mut fx, filters) = Menu::new(families(4)).open();
    filtered(&mut fx, &filters, |f| f.class = Some(FontClass::Serif));
    let names = |fx: &Fixture| {
        fx.texts().iter().filter(|painted| painted.text == LONG_NAME).map(|painted| (painted.rect, painted.elided)).collect::<Vec<_>>()
    };
    let shown = names(&fx);
    let [(name, true)] = shown[..] else { panic!("the row's name is cut: {shown:?}") };
    let badge = fx.texts().iter().find(|painted| painted.text == "TT").map(|painted| painted.rect).expect("the format badge");
    assert!(name.right() <= badge.left() && badge.right() <= menu(&fx).right(), "the name {name:?} ends before the badge {badge:?}");
    fx.frame(vec![moved(name.center())]);
    fx.advance(DELAY);
    fx.settle();
    assert!(names(&fx).iter().any(|(_, elided)| !elided), "the tooltip shows the whole name: {:?}", names(&fx));
}

/// A window too narrow for the whole menu narrows the name and the sample columns: the menu stays in the window, and the
/// badges and the samples, the largest too, stay in the menu.
#[trial]
fn the_menu_fits_a_small_window_at_each_scale() {
    for (scale, preview) in [(1.0, FontPreviewSize::Medium), (2.0, FontPreviewSize::Medium), (1.0, FontPreviewSize::Large)] {
        let faces: [&[u8]; 2] = [epaint_default_fonts::HACK_REGULAR, epaint_default_fonts::UBUNTU_LIGHT];
        let of = |window| Menu { scale, preview, window, scripts: &[], ..Menu::new(catalog_of(&faces)) };
        let wide = menu(&of(WINDOW).open().0);
        let (fx, _) = of(Vec2::new(480.0, 600.0)).open();
        let (narrow, window) = (menu(&fx), fx.ctx().content_rect());
        assert!(narrow.width() < wide.width(), "{preview:?} at {scale}: {narrow:?} is narrower than {wide:?}");
        assert!(window.contains_rect(narrow), "{preview:?} at {scale}: {narrow:?} in {window:?}");
        let badge = fx.texts().iter().find(|painted| painted.text == "TT").map(|painted| painted.rect).expect("a format badge");
        assert!(narrow.contains_rect(badge), "{preview:?} at {scale}: the badge {badge:?} in {narrow:?}");
        let sample = fx.by_label("Hack: Sample").expect("a family's sample").rect;
        assert!(narrow.contains_rect(sample) && badge.right() <= sample.left(), "{preview:?} at {scale}: the sample {sample:?} in {narrow:?}");
    }
}

/// A window with no room for both the least name and the least sample shows no samples, and one with room for both shows
/// them. The rows end inside the window either way, and a filter that empties the list leaves the menu's rect.
#[trial]
fn a_list_too_narrow_for_its_samples_leaves_them_out() {
    let faces: [&[u8]; 2] = [epaint_default_fonts::HACK_REGULAR, epaint_default_fonts::UBUNTU_LIGHT];
    let cases = [
        (FontPickerKind::Library, 240.0, false),
        (FontPickerKind::Library, 320.0, false),
        (FontPickerKind::Library, 400.0, true),
        (FontPickerKind::Plain, 200.0, false),
        (FontPickerKind::Plain, 300.0, true),
    ];
    for (kind, width, samples) in cases {
        let of = Menu { kind, preview: FontPreviewSize::Large, window: Vec2::new(width, 600.0), scripts: &[], ..Menu::new(catalog_of(&faces)) };
        let (mut fx, filters) = of.open();
        let (row, sample) = (fx.by_label("Hack").expect("a family row").rect, fx.by_label("Hack: Sample").map(|sample| sample.rect));
        assert_eq!(sample.is_some(), samples, "{kind:?} at {width}: {sample:?}");
        assert!(row.right() <= width, "{kind:?} at {width}: {row:?} ends in the window");
        assert!(sample.is_none_or(|sample| row.contains_rect(sample)), "{kind:?} at {width}: {sample:?} in {row:?}");
        let all = menu(&fx);
        let empty = filtered(&mut fx, &filters, |f| f.favorites = true);
        assert!(same(empty, all), "{kind:?} at {width}: {empty:?}, unfiltered {all:?}");
    }
    // The rows without their samples are as high as rows with no samples chosen, and the menu as tall.
    let of = |preview| Menu { kind: FontPickerKind::Plain, preview, window: Vec2::new(200.0, 600.0), recent: &[], ..Menu::new(families(0)) };
    let (left_out, none) = (menu(&of(FontPreviewSize::Large).open().0), menu(&of(FontPreviewSize::None).open().0));
    assert!(same(left_out, none), "{left_out:?} is as tall as {none:?}");
}

/// A short catalog's menu is as short as its fonts, and the rows of a family opened in it get their room.
#[trial]
fn a_short_list_is_no_taller_than_its_fonts_and_grows_by_an_opened_family() {
    let of = |sans| Menu { filtered: false, recent: &[], ..Menu::new(families(sans)) };
    let (tall, _) = of(20).open();
    let (mut fx, _) = of(2).open();
    let closed = menu(&fx);
    assert!(closed.height() < menu(&tall).height(), "{closed:?} is shorter than {:?}", menu(&tall));
    let quill = fx.by_label("Quill").expect("the Quill row");
    fx.access(AccessActionKind::Expand, &quill);
    fx.settle();
    let opened = menu(&fx);
    assert!(opened.height() > closed.height(), "{opened:?} has room for the styles past {closed:?}");
    for row in ["Plain 00", "Bold", "Regular"] {
        let row = fx.by_label(row).expect("a listed row").rect;
        assert!(opened.contains_rect(row), "{row:?} in {opened:?}");
    }
    fx.key(Key::A, Modifiers::COMMAND).type_text("plain").settle();
    assert!(fx.by_label("Bold").is_none(), "the typed text leaves the opened family out");
    assert!(same(menu(&fx), opened), "{:?} keeps the size {opened:?}", menu(&fx));
}

/// A served family the catalog holds and an action row of a library list are no rows of their own, so they leave the
/// menu's height as it is.
#[trial]
fn rows_the_list_never_shows_take_no_room() {
    let of = |served, actions| menu(&Menu { filtered: false, recent: &[], served, actions, ..Menu::new(families(2)) }.open().0);
    let (plain, with) = (of(&[], &[]), of(&["Plain 00", "Plain 01", "Quill"], &["Add Font…", "Get Fonts…"]));
    assert!(same(plain, with), "{with:?} is as tall as {plain:?}");
    let more = of(&["Gotham"], &[]);
    assert!(more.height() > plain.height(), "{more:?} has room for the served family past {plain:?}");
    let twice = of(&["Gotham", "Gotham"], &[]);
    assert!(same(twice, more), "{twice:?} is as tall as {more:?}: a family served twice is one row");
}

/// A recent family the list leaves out, private or unknown, takes no room among the recents, and a listed or a served
/// one does.
#[trial]
fn only_a_recent_family_with_a_row_takes_room() {
    const PRIVATE: &str = ".Private Sans";
    let faces = ["Plain 00", "Plain 01", "Plain 02", "Plain 03", PRIVATE].map(|family| classified_face(family, "Regular", 400, SANS));
    let catalog = catalog_of(&faces.iter().map(Vec::as_slice).collect::<Vec<_>>());
    assert!(catalog.families().iter().any(|family| family == PRIVATE), "the catalog holds the private family");
    let of = |recent, served| menu(&Menu { filtered: false, recent, served, ..Menu::new(Arc::clone(&catalog)) }.open().0);
    let none = of(&[], &[]);
    for (recent, served) in [(&[PRIVATE][..], &[][..]), (&[PRIVATE], &[PRIVATE]), (&["Gotham"], &[])] {
        let now = of(recent, served);
        assert!(same(now, none), "recent {recent:?}, served {served:?}: {now:?} is as tall as {none:?}");
    }
    let listed = of(&["Plain 02"], &[]);
    assert!(listed.height() > none.height(), "{listed:?} has room for the recent family past {none:?}");
    let (served, recent) = (of(&[], &["Gotham"]), of(&["Gotham"], &["Gotham"]));
    assert!(recent.height() > served.height(), "{recent:?} has room for the recent served family past {served:?}");
}

/// Two faces of one style are one style row in an opened family, and take the room of one. Another style takes its own.
#[trial]
fn an_opened_family_takes_room_for_each_style_name_once() {
    let opened = |extra: Option<(&str, &str, u16)>| {
        let mut faces: Vec<Vec<u8>> = (0..3).map(|at| classified_face(&format!("Plain {at:02}"), "Regular", 400, SANS)).collect();
        faces.push(classified_face("Quill", "Regular", 400, HANDWRITTEN));
        faces.push(classified_face("Quill", "Bold", 700, HANDWRITTEN));
        faces.extend(extra.map(|(style, postscript, weight)| named_face("Quill", style, postscript, weight, HANDWRITTEN)));
        let catalog = catalog_of(&faces.iter().map(Vec::as_slice).collect::<Vec<_>>());
        assert_eq!(catalog.styles("Quill").len(), 2 + usize::from(extra.is_some()), "the catalog keeps each face");
        let (mut fx, _) = Menu { filtered: false, recent: &[], ..Menu::new(catalog) }.open();
        let quill = fx.by_label("Quill").expect("the Quill row");
        fx.access(AccessActionKind::Expand, &quill);
        fx.settle();
        menu(&fx)
    };
    let two = opened(None);
    let repeated = opened(Some(("Bold", "QuillAlternate-Bold", 700)));
    assert!(same(repeated, two), "{repeated:?} is as tall as {two:?}");
    let three = opened(Some(("Black", "Quill-Black", 900)));
    assert!(three.height() > two.height(), "{three:?} has room for the third style past {two:?}");
}

/// With no families, the menu has no room for a gap after the host's rows or for the heading over the families.
#[trial]
fn host_rows_without_families_take_only_their_own_room() {
    const HOST: &[&str] = &["Document Sans", "Document Serif", "Document Mono", "Document Slab"];
    let of = |kind| Menu { kind, filtered: false, recent: &[], host: HOST, ..Menu::new(catalog_of(&[])) }.open().0;
    for kind in [FontPickerKind::Library, FontPickerKind::Plain] {
        let fx = of(kind);
        let row = |name| fx.by_label(name).expect("the host's row").rect;
        let (above, last, menu) = (row(HOST[2]), row(HOST[3]), menu(&fx));
        let pitch = last.top() - above.top();
        assert!(menu.bottom() - last.bottom() < pitch, "{kind:?}: {menu:?} ends within a row of {last:?}");
    }
}

/// Hiding the class column gives its room to the list: the family rows widen into the room the classes took and the menu
/// keeps its edges, also in a window too small for the whole menu. Showing the classes again puts the rows back.
#[trial]
fn hiding_the_class_column_gives_its_room_to_the_list() {
    for window in [WINDOW, Vec2::new(700.0, 500.0)] {
        let (mut fx, _filters) = Menu { window, ..Menu::new(families(12)) }.open();
        let row = |fx: &Fixture| fx.by_label("Plain 01").expect("a family row").rect;
        let (before, shown) = (row(&fx), menu(&fx));
        assert!(fx.by_label("All Classes").is_some(), "in {window:?}: the class column shows");
        let collapse = fx.by_label("Collapse Class and Tag List").expect("the class column's toggle");
        fx.click(&collapse).settle();
        assert!(fx.by_label("All Classes").is_none(), "in {window:?}: the class column is hidden");
        let (hidden, kept) = (row(&fx), menu(&fx));
        assert!(hidden.width() > before.width() + 0.5, "in {window:?}: {hidden:?} takes the class column's room past {before:?}");
        assert!(hidden.left() < before.left(), "in {window:?}: {hidden:?} starts where the class column was, left of {before:?}");
        let edges = (kept.left() - shown.left()).abs().max((kept.right() - shown.right()).abs());
        assert!(edges < 0.5, "in {window:?}: {kept:?} keeps the edges of {shown:?}");
        assert!(kept.right() - hidden.right() <= shown.right() - before.right() + 0.5, "in {window:?}: {hidden:?} reaches the right of {kept:?}");
        assert!(fx.ctx().content_rect().contains_rect(hidden), "in {window:?}: {hidden:?} stays in the window");
        let collapse = fx.by_label("Collapse Class and Tag List").expect("the class column's toggle");
        fx.click(&collapse).settle();
        let back = row(&fx);
        assert!(same(back, before), "in {window:?}: {back:?} is back at {before:?}");
    }
}

/// Each preview size draws its family samples taller than the size before it, Extra Large and Huge too, whole inside
/// their rows. Up to Medium a row is as high as one without a sample; from Large on it grows by the measured steps and is
/// only a little higher than its sample (storytold/photocraft#32325).
#[trial]
fn each_preview_size_draws_a_taller_sample_than_the_size_before_it() {
    let faces: [&[u8]; 2] = [epaint_default_fonts::HACK_REGULAR, epaint_default_fonts::UBUNTU_LIGHT];
    let open = |preview| {
        // The rows show the sample word: its ink reaches from the top of a capital to the foot of a descender.
        let window = Vec2::new(1600.0, 1400.0);
        Menu { family: "Hack", preview, scripts: &[], window, ..Menu::new(catalog_of(&faces)) }.open().0
    };
    let plain = open(FontPreviewSize::None).by_label("Hack").expect("the family's row").rect.height();
    let sizes = [
        (FontPreviewSize::Small, 1.0),
        (FontPreviewSize::Medium, 1.0),
        (FontPreviewSize::Large, 1.3),
        (FontPreviewSize::ExtraLarge, 1.7),
        (FontPreviewSize::Huge, 2.6),
    ];
    let (mut last_band, mut last_capital) = (0.0, 0.0);
    for (preview, rows) in sizes {
        let mut fx = open(preview);
        let row = fx.by_label("Hack").expect("the family's row").rect;
        let band = fx.by_label("Hack: Sample").expect("the family's sample").rect;
        let within = if rows > 1.0 { 0.1 } else { 0.01 };
        assert!((row.height() / plain - rows).abs() < within, "{preview:?}: {row:?} is {rows} times as high as a plain row, {plain}");
        assert!(row.contains_rect(band), "{preview:?}: the sample {band:?} in its row {row:?}");
        assert!(band.height() > last_band, "{preview:?}: the sample {band:?} is taller than the last, {last_band}");
        let (ink, baseline) = fx.frame_shapes().iter().find_map(|shape| sample_ink(shape, "Sample", row)).expect("the painted sample");
        assert!(ink.top() >= row.top() && ink.bottom() <= row.bottom(), "{preview:?}: the ink {ink:?} in its row {row:?}");
        let capital = baseline - ink.top();
        assert!(capital > last_capital, "{preview:?}: a capital of {capital} is higher than the last, {last_capital}");
        if rows > 1.0 {
            let share = capital / row.height();
            assert!((0.58..0.72).contains(&share), "{preview:?}: a capital takes {share} of the row");
        }
        (last_band, last_capital) = (band.height(), capital);
    }
}

static BIG_BUTTONS: Adjust<IconButtonStyle> = Adjust::new("test.big-buttons", |style, _| style.metrics.min_size = Vec2::splat(50.0));

/// The filter area keeps the room of the button that ends Show Similar Fonts, however large an app makes its icon
/// buttons, so the list stays where it is when the view turns on.
#[trial]
fn the_list_stays_in_place_beside_larger_buttons_when_similar_fonts_show() {
    let change = |scope: &mut Overrides| _ = scope.adjust(&BIG_BUTTONS);
    let (mut fx, filters) = Menu { layout: FilterLayout::Chips, change, ..Menu::new(families(12)) }.open();
    let list = |fx: &Fixture| fx.by_role(Role::LIST_BOX)[0].rect;
    let before = list(&fx);
    filtered(&mut fx, &filters, |filters| filters.similar = Some("Plain 01".to_owned()));
    let after = list(&fx);
    assert!((after.top() - before.top()).abs() < 0.5, "{before:?} then {after:?}");
}

/// The ink and the baseline of the text `text` that `shape` paints inside `row`.
pub(super) fn sample_ink(shape: &Shape, text: &str, row: Rect) -> Option<(Rect, f32)> {
    let Shape::Text(painted) = shape else { return None };
    let ink = painted.galley.mesh_bounds.translate(painted.pos.to_vec2());
    if painted.galley.job.text != text || !row.contains(ink.center()) {
        return None;
    }
    let line = painted.galley.rows.first()?;
    Some((ink, painted.pos.y + line.pos.y + line.row.glyphs.first()?.pos.y))
}
