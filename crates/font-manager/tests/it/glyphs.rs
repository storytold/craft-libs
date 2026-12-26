//! The Glyphs panel's flows over a source of plain cells: a marked cell far down the grid, and a pick in a cell's
//! alternates popup.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use craft_font_manager::glyphs::{CellInfo, GlyphCell, GlyphSource, GlyphsPanel, GlyphsPanelSettings};
use craft_ui::contract::{Bind, Role, Show as _, ShowContainer as _};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::testing::pointer;
use craft_ui::testing::{Fixture, Room, trial};
use egui::{ColorImage, Event};

/// The first cell, which has alternates.
const FIRST: char = 'Ā';
/// A cell several screens below the first.
const FAR: char = 'Ǻ';

/// Three hundred characters from U+0100 on, no pictures; the first has three alternates.
struct Plain;

impl GlyphSource for Plain {
    fn cells(&self, _: &str, _: &str, _: &str) -> Vec<GlyphCell> {
        (0..300).filter_map(|i| char::from_u32(0x100 + i)).map(GlyphCell::Char).collect()
    }

    fn glyph(&self, _: &str, _: &str, _: GlyphCell, _: u32) -> Option<ColorImage> {
        None
    }

    fn describe(&self, _: &str, _: &str, cell: GlyphCell) -> CellInfo {
        let mut info = CellInfo::default();
        info.has_alternates = cell == GlyphCell::Char(FIRST);
        info
    }

    fn alternates(&self, _: &str, _: &str, cell: GlyphCell) -> Vec<GlyphCell> {
        if cell == GlyphCell::Char(FIRST) { ['Ⓐ', 'Ⓑ', 'Ⓒ'].map(GlyphCell::Char).to_vec() } else { Vec::new() }
    }
}

/// What the host passes and what the panel reported over the passes.
#[derive(Default)]
struct Seen {
    marked: Option<GlyphCell>,
    reveal: Option<GlyphCell>,
    picks: Vec<(GlyphCell, GlyphCell)>,
    /// Cells a secondary click asked for a menu on, in order.
    menu: Vec<GlyphCell>,
}

fn rig() -> (Fixture, Rc<RefCell<Seen>>) {
    let seen = Rc::new(RefCell::new(Seen::default()));
    let shown = Rc::clone(&seen);
    let (mut family, mut style, mut settings) = ("Plain".to_owned(), "Regular".to_owned(), GlyphsPanelSettings::default());
    let mut fx = Fixture::new(move |ui| {
        let (marked, reveal) = {
            let mut seen = shown.borrow_mut();
            (seen.marked, seen.reveal.take())
        };
        let mut panel =
            GlyphsPanel::new("Glyphs", &Plain, Bind::bound(&mut family), Bind::bound(&mut style), Bind::bound(&mut settings)).can_insert(true);
        if let Some(cell) = marked {
            panel = panel.marked(cell);
        }
        if let Some(cell) = reveal {
            panel = panel.reveal(cell);
        }
        let out = panel.show(ui);
        if let Some(pick) = out.alternate {
            shown.borrow_mut().picks.push((pick.cell, pick.glyph));
        }
        if let Some(menu) = out.menu {
            shown.borrow_mut().menu.push(menu.cell);
        }
    });
    fx.in_room(Room::Window);
    fx.settle();
    (fx, seen)
}

fn name(c: char) -> String {
    format!("{c}, U+{:04X}", c as u32)
}

fn visible(fx: &Fixture, c: char) -> bool {
    fx.by_label(&name(c)).and_then(|cell| fx.visible(&cell)).is_some()
}

fn selected(fx: &Fixture, c: char) -> bool {
    fx.by_label(&name(c)).is_some_and(|cell| fx.tree().selected_of(cell.node).unwrap_or(false))
}

#[trial]
fn the_marked_cell_is_selected_and_revealed_only_in_the_pass_that_carries_reveal() {
    let (mut fx, seen) = rig();
    assert!(visible(&fx, FIRST), "the grid starts at its first cell");
    assert!(!visible(&fx, FAR), "a cell several screens down is out of view");

    {
        let mut seen = seen.borrow_mut();
        seen.marked = Some(GlyphCell::Char(FAR));
        seen.reveal = Some(GlyphCell::Char(FAR));
    }
    fx.frame(Vec::new());
    fx.settle();
    assert!(visible(&fx, FAR), "the pass with reveal scrolls the marked cell into view");
    assert!(selected(&fx, FAR), "the marked cell is the selected one, not a position");

    fx.frame(Vec::new());
    fx.settle();
    assert!(visible(&fx, FAR), "a pass without reveal keeps the scroll");
    assert!(!visible(&fx, FIRST), "the grid does not jump back to its start");
}

#[trial]
fn a_held_host_mark_leaves_the_keyboard_selection_on_the_active_glyph() {
    use egui::{Key, Modifiers};
    use std::cell::Cell;

    let mark = Rc::new(Cell::new(GlyphCell::Char('ā')));
    let held_mark = Rc::clone(&mark);
    let activated = Rc::new(Cell::new(None));
    let reported = Rc::clone(&activated);
    let (mut family, mut style) = ("Plain".to_owned(), "Regular".to_owned());
    let mut settings = GlyphsPanelSettings::default();
    let mut fx = Fixture::new(move |ui| {
        let out = GlyphsPanel::new("Glyphs", &Plain, Bind::bound(&mut family), Bind::bound(&mut style), Bind::bound(&mut settings))
            .can_insert(true)
            .marked(held_mark.get())
            .show(ui);
        if out.activated.is_some() {
            reported.set(out.activated);
        }
    });
    fx.in_room(Room::Window).settle();
    assert!(selected(&fx, 'ā'), "the host mark selects the starting glyph");
    let start = fx.by_label(&name('ā')).expect("the marked glyph");
    fx.click(&start).key(Key::ArrowRight, Modifiers::NONE).settle();
    assert!(selected(&fx, 'Ă'), "the selection follows the keyboard lead with the same host mark");
    fx.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(activated.get(), Some(GlyphCell::Char('Ă')));

    mark.set(GlyphCell::Char('Ą'));
    fx.frame(Vec::new()).settle();
    assert!(selected(&fx, 'Ą'), "a new host mark selects its glyph");
}

#[trial]
fn a_corner_pick_reports_the_cell_and_the_glyph() {
    let (mut fx, seen) = rig();
    let cell = fx.by_label(&name(FIRST)).expect("the first cell");
    fx.frame(vec![Event::PointerMoved(cell.center())]);
    // A tile declares its hover-revealed parts from the last pass's hover.
    fx.settle();
    let action = fx.by_label("Show Alternates").expect("the corner action shows while the pointer is over the cell");
    fx.click(&action);
    fx.settle();
    assert!(visible(&fx, 'Ⓑ'), "the corner action opens the popup of alternates");
    assert!(seen.borrow().picks.is_empty(), "opening the popup picks nothing");

    let second = fx.by_label(&name('Ⓑ')).expect("the second alternate");
    fx.click(&second);
    fx.settle();
    assert_eq!(seen.borrow().picks, vec![(GlyphCell::Char(FIRST), GlyphCell::Char('Ⓑ'))], "one pick, with the cell the popup was opened for");
    assert!(!visible(&fx, 'Ⓑ'), "a pick closes the popup");
}

#[trial]
fn a_secondary_click_reports_the_cell_the_menu_is_for() {
    let (mut fx, seen) = rig();
    let cell = fx.by_label(&name(FIRST)).expect("the first cell");
    let at = cell.center();
    fx.frame(vec![pointer::moved(at), pointer::secondary(at, true)]);
    fx.frame(vec![pointer::secondary(at, false)]);
    fx.settle();
    let menu = seen.borrow().menu.clone();
    assert!(!menu.is_empty(), "the secondary click names the cell");
    assert!(menu.iter().all(|cell| *cell == GlyphCell::Char(FIRST)), "the menu is for the clicked cell: {menu:?}");
}

/// A list whose first cell changes, at the same length, when `swapped` is set. The revision changes with it, so the
/// panel reads the list again.
struct Swap(Arc<AtomicBool>);

impl GlyphSource for Swap {
    fn cells(&self, _: &str, _: &str, _: &str) -> Vec<GlyphCell> {
        let first = if self.0.load(Ordering::Relaxed) { '\u{0102}' } else { FIRST };
        std::iter::once(GlyphCell::Char(first)).chain((1..300).filter_map(|i| char::from_u32(0x100 + i).map(GlyphCell::Char))).collect()
    }

    fn glyph(&self, _: &str, _: &str, _: GlyphCell, _: u32) -> Option<egui::ColorImage> {
        None
    }

    fn revision(&self) -> u64 {
        u64::from(self.0.load(Ordering::Relaxed))
    }
}

#[trial]
fn an_open_menu_keeps_the_clicked_cell_when_that_row_changes() {
    let swapped = Arc::new(AtomicBool::new(false));
    let source = Swap(Arc::clone(&swapped));
    let seen = Rc::new(RefCell::new(Vec::<GlyphCell>::new()));
    let shown = Rc::clone(&seen);
    let (mut family, mut style, mut settings) = ("Plain".to_owned(), "Regular".to_owned(), GlyphsPanelSettings::default());
    let mut fx = Fixture::new(move |ui| {
        let out = GlyphsPanel::new("Glyphs", &source, Bind::bound(&mut family), Bind::bound(&mut style), Bind::bound(&mut settings))
            .can_insert(true)
            .show(ui);
        if let Some(menu) = out.menu {
            shown.borrow_mut().push(menu.cell);
            Menu::context("Glyph", &menu.opener).show(ui, |ui, _| {
                MenuItem::new("Insert Glyph").show(ui);
            });
        }
    });
    fx.in_room(Room::Window);
    fx.settle();
    let cell = fx.by_label(&name(FIRST)).expect("the first cell");
    let at = cell.center();
    fx.frame(vec![pointer::moved(at), pointer::secondary(at, true)]);
    fx.frame(vec![pointer::secondary(at, false)]);
    fx.settle();
    assert!(seen.borrow().contains(&GlyphCell::Char(FIRST)), "the click names the cell");

    seen.borrow_mut().clear();
    swapped.store(true, Ordering::Relaxed);
    fx.frame(Vec::new());
    fx.settle();
    let menu = seen.borrow().clone();
    assert!(!menu.is_empty(), "the menu stays open");
    assert!(menu.iter().all(|cell| *cell == GlyphCell::Char(FIRST)), "the row's new glyph does not take the menu: {menu:?}");
}

/// Unencoded glyphs 1 to 300 in every face and at every revision: the same id names another glyph in another face,
/// or in a face the source replaced under the same names.
struct Unencoded(Arc<AtomicU64>);

impl GlyphSource for Unencoded {
    fn cells(&self, _: &str, _: &str, _: &str) -> Vec<GlyphCell> {
        (1..=300).map(GlyphCell::Glyph).collect()
    }

    fn glyph(&self, _: &str, _: &str, _: GlyphCell, _: u32) -> Option<ColorImage> {
        None
    }

    fn revision(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }
}

/// A host menu open on glyph 1 of an [`Unencoded`] source, with the family and the revision the test can change.
struct GlyphMenu {
    fx: Fixture,
    family: Rc<RefCell<String>>,
    revision: Arc<AtomicU64>,
    seen: Rc<RefCell<Vec<GlyphCell>>>,
}

impl GlyphMenu {
    fn open() -> Self {
        let revision = Arc::new(AtomicU64::new(0));
        let source = Unencoded(Arc::clone(&revision));
        let family = Rc::new(RefCell::new("Plain".to_owned()));
        let host_family = Rc::clone(&family);
        let seen = Rc::new(RefCell::new(Vec::<GlyphCell>::new()));
        let shown = Rc::clone(&seen);
        let (mut style, mut settings) = ("Regular".to_owned(), GlyphsPanelSettings::default());
        let mut fx = Fixture::new(move |ui| {
            let out = {
                let mut family = host_family.borrow_mut();
                GlyphsPanel::new("Glyphs", &source, Bind::bound(&mut *family), Bind::bound(&mut style), Bind::bound(&mut settings))
                    .can_insert(true)
                    .show(ui)
            };
            if let Some(menu) = out.menu {
                shown.borrow_mut().push(menu.cell);
                Menu::context("Glyph", &menu.opener).show(ui, |ui, _| {
                    MenuItem::new("Insert Glyph").show(ui);
                });
            }
        });
        fx.in_room(Room::Window);
        fx.settle();
        let cell = fx.by_label("1, glyph 1").expect("the first glyph");
        let at = cell.center();
        fx.frame(vec![pointer::moved(at), pointer::secondary(at, true)]);
        fx.frame(vec![pointer::secondary(at, false)]);
        fx.settle();
        assert!(seen.borrow().contains(&GlyphCell::Glyph(1)), "the click names the glyph");
        seen.borrow_mut().clear();
        GlyphMenu { fx, family, revision, seen }
    }

    /// The cells the menu reported over the next passes.
    fn reported(&mut self) -> Vec<GlyphCell> {
        self.fx.frame(Vec::new());
        self.fx.settle();
        self.seen.borrow().clone()
    }
}

#[trial]
fn an_open_menu_does_not_report_a_glyph_id_from_another_face() {
    let mut open = GlyphMenu::open();
    *open.family.borrow_mut() = "Other".to_owned();
    let menu = open.reported();
    assert!(menu.is_empty(), "the clicked id names another glyph in the new face, so the menu reports none: {menu:?}");
}

#[trial]
fn an_open_menu_does_not_report_a_glyph_id_after_the_source_replaces_the_face() {
    let mut open = GlyphMenu::open();
    open.revision.store(1, Ordering::Relaxed);
    let menu = open.reported();
    assert!(menu.is_empty(), "the face behind the same names changed, so the clicked id names another glyph: {menu:?}");
}

#[trial]
fn glyphs_panel_alternates() {
    let (mut fx, _seen) = rig();
    let cell = fx.by_label(&name(FIRST)).expect("the first cell");
    assert!(fx.by_label("Show Alternates").is_none(), "the corner action stays hidden while the pointer is elsewhere");
    fx.frame(vec![Event::PointerMoved(cell.center())]);
    fx.settle();
    let action = fx.by_label("Show Alternates").expect("the corner action shows while the pointer is over the cell");
    fx.click(&action);
    fx.settle();
    for alternate in ['Ⓐ', 'Ⓑ', 'Ⓒ'] {
        assert!(visible(&fx, alternate), "the popup lists every alternate of the cell");
    }
}

#[trial]
fn the_footer_stays_inside_the_panel_under_a_grid_that_fills_it() {
    let (mut family, mut style, mut settings) = ("Plain".to_owned(), "Regular".to_owned(), GlyphsPanelSettings::default());
    let mut fx = Fixture::new(move |ui| {
        GlyphsPanel::new("Glyphs", &Plain, Bind::bound(&mut family), Bind::bound(&mut style), Bind::bound(&mut settings)).show(ui);
    });
    let room = egui::vec2(320.0, 420.0);
    fx.room(room).settle();
    for label in ["300 glyphs", "Zoom", "Edit text to insert glyphs"] {
        let target = fx.by_label(label).unwrap_or_else(|| panic!("missing {label}"));
        assert!(target.rect.bottom() <= room.y, "{label} ends at {} below the panel's bottom edge {}", target.rect.bottom(), room.y);
        assert!(fx.visible(&target).is_some(), "{label} is in view");
    }
    let zoom = fx.by_label("Zoom").expect("the zoom slider");
    let first = fx.by_label(&name(FIRST)).expect("the first cell");
    assert!(first.rect.bottom() <= zoom.rect.top(), "the first cell ends above the footer");
    // The recent strip and the glyph grid are both list boxes; the glyph grid is the lower one.
    let grid = fx.by_role(Role::LIST_BOX).into_iter().map(|list| list.rect.bottom()).fold(f32::NEG_INFINITY, f32::max);
    assert!(grid.is_finite(), "the panel shows the glyph grid");
    assert!(grid <= zoom.rect.top(), "the glyph grid ends at {grid}, below the footer's top {}", zoom.rect.top());
}

#[trial]
fn the_zoom_slider_in_the_footer_writes_the_settings() {
    let settings = Rc::new(RefCell::new(GlyphsPanelSettings::default()));
    let held = Rc::clone(&settings);
    let (mut family, mut style) = ("Plain".to_owned(), "Regular".to_owned());
    let mut fx = Fixture::new(move |ui| {
        let mut settings = held.borrow_mut();
        GlyphsPanel::new("Glyphs", &Plain, Bind::bound(&mut family), Bind::bound(&mut style), Bind::bound(&mut *settings)).show(ui);
    });
    fx.room(egui::vec2(320.0, 420.0)).settle();
    let before = settings.borrow().zoom;
    let zoom = fx.by_label("Zoom").expect("the zoom slider");
    fx.access(craft_ui::testing::focus::AccessActionKind::Increment, &zoom).settle();
    let after = settings.borrow().zoom;
    assert!(after > before, "a step on the footer's slider is written to the settings: {before} then {after}");
}

/// The cells of [`Plain`], each with a picture that fills its square.
struct Solid;

impl GlyphSource for Solid {
    fn cells(&self, family: &str, style: &str, category: &str) -> Vec<GlyphCell> {
        Plain.cells(family, style, category)
    }

    fn glyph(&self, _: &str, _: &str, _: GlyphCell, px: u32) -> Option<ColorImage> {
        Some(ColorImage::filled([px as usize; 2], egui::Color32::WHITE))
    }
}

/// The rect of the cell of `c` and the width of the picture painted in it.
fn cell_and_picture(fx: &mut Fixture, c: char) -> (egui::Rect, f32) {
    let cell = fx.by_label(&name(c)).unwrap_or_else(|| panic!("no cell {c}")).rect;
    let shapes = fx.frame_shapes();
    let pictures = shapes.iter().filter(|shape| shape.texture_id() != egui::TextureId::default()).map(|shape| shape.visual_bounding_rect());
    let width = pictures.filter(|picture| cell.expand(0.5).contains_rect(*picture)).map(|picture| picture.width()).reduce(f32::max);
    (cell, width.unwrap_or_else(|| panic!("no picture in the cell {c}")))
}

/// storytold/photocraft#30332: the two buttons resize the glyphs of the grid, not its cells and not the recent glyphs.
#[trial]
fn the_scale_buttons_resize_only_the_glyphs_of_the_grid() {
    const RECENT: char = '€';
    let mut start = GlyphsPanelSettings::default();
    start.recent = vec![RECENT.to_string()];
    let settings = Rc::new(RefCell::new(start));
    let held = Rc::clone(&settings);
    let (mut family, mut style) = ("Solid".to_owned(), "Regular".to_owned());
    let mut fx = Fixture::new(move |ui| {
        let mut settings = held.borrow_mut();
        GlyphsPanel::new("Glyphs", &Solid, Bind::bound(&mut family), Bind::bound(&mut style), Bind::bound(&mut *settings)).show(ui);
    });
    let room = egui::vec2(320.0, 420.0);
    fx.room(room).settle();
    let press = |fx: &mut Fixture, label: &str| {
        let button = fx.by_label(label).unwrap_or_else(|| panic!("no button {label}"));
        assert!(egui::Rect::from_min_size(egui::Pos2::ZERO, room).contains_rect(button.rect), "{label} is inside the panel: {}", button.rect);
        fx.click(&button).settle();
    };
    // A selected glyph makes the footer's text its longest.
    let first = fx.by_label(&name(FIRST)).expect("the first cell");
    fx.click(&first).settle();
    // A cell of a later row moves when the columns change.
    let later = |fx: &Fixture| fx.by_label(&name('Ċ')).expect("a cell of a later row").rect;

    let (cell, usual) = cell_and_picture(&mut fx, FIRST);
    let (row, recent) = (later(&fx), cell_and_picture(&mut fx, RECENT));
    press(&mut fx, "Scale down glyphs");
    let (down_cell, down) = cell_and_picture(&mut fx, FIRST);
    assert!(down < usual, "the glyph is smaller: {usual} then {down}");
    press(&mut fx, "Scale up glyphs");
    press(&mut fx, "Scale up glyphs");
    let (up_cell, up) = cell_and_picture(&mut fx, FIRST);
    assert!(up > usual, "the glyph is larger: {usual} then {up}");
    assert_eq!([down_cell, up_cell], [cell; 2], "the cell keeps its size and place");
    assert_eq!(later(&fx), row, "the grid keeps its columns");
    assert_eq!(cell_and_picture(&mut fx, RECENT), recent, "the recent glyph keeps its size");

    let held = settings.borrow().glyph_scale;
    settings.borrow_mut().zoom = 0.1;
    fx.settle();
    press(&mut fx, "Scale down glyphs");
    assert_eq!(settings.borrow().glyph_scale, held, "at the smallest zoom Scale down glyphs is off");
}

#[trial]
fn the_font_style_and_category_pickers_fit_in_a_narrow_glyphs_panel() {
    let expected_family = "A particularly long font family name";
    let families = ["Plain".to_owned(), expected_family.to_owned()];
    let styles = ["Regular".to_owned(), "Extra Bold Extended Italic".to_owned()];
    let selected = Rc::new(RefCell::new(String::new()));
    let seen = Rc::clone(&selected);
    let (mut family, mut style, mut settings) = ("Plain".to_owned(), "Regular".to_owned(), GlyphsPanelSettings::default());
    let mut fx = Fixture::new(move |ui| {
        let out = GlyphsPanel::new("Glyphs", &Plain, Bind::bound(&mut family), Bind::bound(&mut style), Bind::bound(&mut settings))
            .families(&families)
            .styles(&styles)
            .show(ui);
        if out.font_changed {
            *seen.borrow_mut() = family.clone();
        }
    });
    let width = 100.0;
    fx.room(egui::vec2(width, 520.0)).settle();
    for label in ["Font", "Style", "Category"] {
        let target = fx.by_label(label).unwrap_or_else(|| panic!("missing {label}"));
        assert!(target.rect.left() >= 0.0 && target.rect.right() <= width, "{label} overflows at {:?}", target.rect);
    }
    let category = fx.by_label("Category").expect("the Category picker");
    fx.access(craft_ui::testing::focus::AccessActionKind::Focus, &category).settle();
    fx.room(egui::vec2(480.0, 520.0)).settle();
    let wide_category = fx.by_label("Category").expect("the Category picker stays available");
    let caption = fx.by_label("Show:").expect("the Category caption");
    assert_eq!(wide_category.node, category.node);
    assert_eq!(fx.tree().focused_key(), category.node);
    assert!(wide_category.rect.center().y >= caption.rect.top() && wide_category.rect.center().y <= caption.rect.bottom());
    fx.room(egui::vec2(width, 520.0)).settle();
    let font = fx.by_label("Font").expect("the Font picker");
    fx.click(&font).settle();
    let choice = fx.by_label(expected_family).expect("the long font name is accessible in the picker");
    fx.click(&choice).settle();
    assert_eq!(&*selected.borrow(), expected_family);
}

/// `count` unencoded glyphs, counting how many tiles the panel builds: the grid describes a cell each time it builds
/// its tile.
struct Counted {
    count: u32,
    described: Arc<AtomicU64>,
}

impl GlyphSource for Counted {
    fn cells(&self, _: &str, _: &str, _: &str) -> Vec<GlyphCell> {
        (1..=self.count).map(GlyphCell::Glyph).collect()
    }

    fn glyph(&self, _: &str, _: &str, _: GlyphCell, _: u32) -> Option<ColorImage> {
        None
    }

    fn describe(&self, _: &str, _: &str, _: GlyphCell) -> CellInfo {
        self.described.fetch_add(1, Ordering::Relaxed);
        CellInfo::default()
    }
}

/// The tiles a Glyphs panel over a source of `count` glyphs builds while it opens and settles, then while it settles
/// again at another size.
fn tiles_built_opening_and_resizing(count: u32) -> (u64, u64) {
    let described = Arc::new(AtomicU64::new(0));
    let source = Counted { count, described: Arc::clone(&described) };
    let (mut family, mut style, mut settings) = ("Plain".to_owned(), "Regular".to_owned(), GlyphsPanelSettings::default());
    let mut fx = Fixture::new(move |ui| {
        GlyphsPanel::new("Glyphs", &source, Bind::bound(&mut family), Bind::bound(&mut style), Bind::bound(&mut settings)).show(ui);
    });
    fx.room(egui::vec2(360.0, 600.0)).settle();
    let opening = described.swap(0, Ordering::Relaxed);
    fx.room(egui::vec2(300.0, 500.0)).settle();
    (opening, described.load(Ordering::Relaxed))
}

/// The panel builds the tiles in view, not one per glyph: opening it or resizing it over a font ten times larger
/// builds no more tiles.
#[trial]
fn opening_and_resizing_build_the_tiles_in_view_however_many_glyphs_the_font_has() {
    let (small_open, small_resize) = tiles_built_opening_and_resizing(1000);
    let (large_open, large_resize) = tiles_built_opening_and_resizing(10_000);
    assert!(small_open > 0 && small_resize > 0, "the panel builds the tiles in view");
    assert!(small_open < 1000, "opening builds fewer tiles than the font's 1000 glyphs: {small_open}");
    assert_eq!(large_open, small_open, "opening over a font ten times larger builds the same tiles");
    assert_eq!(large_resize, small_resize, "resizing over a font ten times larger builds the same tiles");
}
