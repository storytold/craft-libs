//! The Glyphs panel's flows over a source of plain cells: a marked cell far down the grid, and a pick in a cell's
//! alternates popup.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use craft_font_manager::glyphs::{CellInfo, GlyphCell, GlyphSource, GlyphsPanel, GlyphsPanelSettings, GlyphsWords};
use craft_ui::contract::{Bind, MemoProps, MemoView, Role, Show as _, ShowContainer as _};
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
    // The recent row and the glyph grid are both list boxes; the glyph grid is the lower one.
    let grid = fx.by_role(Role::LIST_BOX).into_iter().map(|list| list.rect.bottom()).fold(f32::NEG_INFINITY, f32::max);
    assert!(grid.is_finite(), "the panel shows the glyph grid");
    assert!(grid <= zoom.rect.top(), "the glyph grid ends at {grid}, below the footer's top {}", zoom.rect.top());
}

/// storytold/photocraft#30333: the recently used row stood under the pickers with smaller cells, and the grid jumped down
/// when the first glyph was used.
#[trial]
fn the_recent_row_stands_over_the_pickers_and_keeps_its_place_and_cell_size() {
    // Not in the grid, so its label names the recent cell only.
    const RECENT: char = '€';
    const USED: char = 'ā';
    let settings = Rc::new(RefCell::new(GlyphsPanelSettings::default()));
    let held = Rc::clone(&settings);
    let families = ["Plain".to_owned()];
    let (mut family, mut style) = ("Plain".to_owned(), "Regular".to_owned());
    let mut fx = Fixture::new(move |ui| {
        let mut settings = held.borrow_mut();
        GlyphsPanel::new("Glyphs", &Plain, Bind::bound(&mut family), Bind::bound(&mut style), Bind::bound(&mut *settings))
            .families(&families)
            .can_insert(true)
            .show(ui);
    });
    fx.room(egui::vec2(320.0, 420.0)).settle();
    let rect = |fx: &Fixture, label: &str| fx.by_label(label).unwrap_or_else(|| panic!("missing {label}")).rect;
    let first = rect(&fx, &name(FIRST));

    settings.borrow_mut().recent = vec![RECENT.to_string()];
    fx.frame(Vec::new());
    fx.settle();
    let (row, cell) = (rect(&fx, "Recently Used"), rect(&fx, &name(RECENT)));
    assert!(row.contains_rect(cell), "the cell {cell:?} fits in the row {row:?}");
    assert!(row.bottom() <= rect(&fx, "Font").top(), "the row {row:?} stands over the pickers");
    assert_eq!(rect(&fx, &name(FIRST)), first, "the first glyph used does not move the grid");
    assert_eq!(cell.size(), first.size(), "a recent cell is as large as a grid cell at the default zoom");

    settings.borrow_mut().recent = std::iter::once(RECENT).chain('①'..='⑳').map(String::from).collect();
    fx.frame(Vec::new());
    fx.settle();
    assert_eq!(rect(&fx, "Recently Used"), row, "the row takes the same space however many glyphs it holds");
    assert_eq!(rect(&fx, &name(FIRST)), first, "a full row does not move the grid");

    let in_row = |fx: &Fixture, c: char| fx.by_label(&name(c)).is_some_and(|shown| shown.rect.size() == cell.size() && row.contains_rect(shown.rect));
    let wheel = |fx: &mut Fixture| {
        fx.frame(vec![Event::PointerMoved(row.center())]).frame(vec![pointer::wheel_lines(-1.0)]);
        for _ in 0..4 {
            fx.advance(0.5);
            fx.frame(Vec::new());
        }
        fx.settle();
    };
    wheel(&mut fx);
    assert!(in_row(&fx, '⑩') && !in_row(&fx, '①'), "a wheel notch shows the next line whole");
    wheel(&mut fx);
    wheel(&mut fx);
    assert!(in_row(&fx, '⑳') && !in_row(&fx, '⑩'), "the last line is reached");
    let used = fx.by_label(&name(USED)).expect("a cell of the grid");
    fx.click(&used).key(egui::Key::Enter, egui::Modifiers::NONE).settle();
    assert_eq!(settings.borrow().recent[0], USED.to_string(), "the glyph is used");
    assert!(in_row(&fx, RECENT), "the row is back at its start, where the used glyph is");

    let recent = rect(&fx, &name(RECENT));
    settings.borrow_mut().zoom = 2.0;
    fx.frame(Vec::new());
    fx.settle();
    assert!(rect(&fx, &name(FIRST)).width() > first.width(), "the grid is zoomed");
    assert_eq!(rect(&fx, &name(RECENT)), recent, "zooming the grid leaves the row alone");
}

/// A host may show the panel in a memoized view that does not follow the panel's own settings, as PhotoCraft does: the
/// old recent row stayed until the next input reached the panel, here the release of Enter.
#[trial]
fn a_used_glyph_is_in_the_recent_row_of_a_memoized_panel_without_more_input() {
    #[derive(MemoProps)]
    struct Host<'a> {
        version: u64,
        #[memo_props(covered_by = "version", reason = "the settings are the panel's own, which asks for a run itself")]
        settings: &'a mut GlyphsPanelSettings,
    }
    fn host(host: &mut Host<'_>, ui: &mut egui::Ui) {
        let (mut family, mut style) = ("Plain".to_owned(), "Regular".to_owned());
        GlyphsPanel::new("Glyphs", &Plain, Bind::bound(&mut family), Bind::bound(&mut style), Bind::bound(&mut *host.settings))
            .can_insert(true)
            .show(ui);
    }
    const USED: char = 'ā';
    let mut settings = GlyphsPanelSettings::default();
    settings.recent = vec!['€'.to_string()];
    let mut fx = Fixture::new(move |ui| {
        MemoView::new("glyphs", Host { version: 0, settings: &mut settings }, host).show(ui);
    });
    fx.room(egui::vec2(320.0, 420.0)).settle();
    // The row stands over the grid, so its cell of the glyph is found first.
    let in_row = |fx: &Fixture| {
        let rect = |label: &str| fx.by_label(label).unwrap_or_else(|| panic!("missing {label}")).rect;
        rect("Recently Used").contains_rect(rect(&name(USED)))
    };
    assert!(!in_row(&fx), "the glyph is in the grid only");
    let used = fx.by_label(&name(USED)).expect("a cell of the grid");
    fx.click(&used).frame(vec![Event::PointerGone]).settle();
    let held = Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    fx.frame(vec![held]);
    for _ in 0..4 {
        fx.frame(Vec::new());
    }
    assert!(in_row(&fx), "the recent row shows the used glyph");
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

/// Offers its categories in groups, one of them empty, in place of the shared list.
struct Grouped;

impl GlyphSource for Grouped {
    fn cells(&self, _: &str, _: &str, category: &str) -> Vec<GlyphCell> {
        match category {
            "Entire Font" => vec![GlyphCell::Char('A'), GlyphCell::Char('B')],
            "feature:frac" => vec![GlyphCell::Char('B')],
            _ => Vec::new(),
        }
    }

    fn glyph(&self, _: &str, _: &str, _: GlyphCell, _: u32) -> Option<ColorImage> {
        None
    }

    fn category_groups(&self, words: &GlyphsWords, _: &str, _: &str) -> Vec<Vec<(String, String)>> {
        let entry = |id: &str, name: &str| (id.to_owned(), name.to_owned());
        vec![
            vec![entry("Entire Font", words.category_name("Entire Font"))],
            Vec::new(),
            vec![entry("feature:frac", "Fractions"), entry("feature:liga", "Ligatures")],
            vec![entry("script:latn", "Latin")],
        ]
    }
}

#[trial]
fn a_source_replaces_the_category_list_and_a_category_it_lacks_shows_the_entire_font() {
    let settings = Rc::new(RefCell::new(GlyphsPanelSettings::default()));
    settings.borrow_mut().category = "Ornaments".to_owned();
    let held = Rc::clone(&settings);
    let (mut family, mut style) = ("Plain".to_owned(), "Regular".to_owned());
    let mut fx = Fixture::new(move |ui| {
        let mut settings = held.borrow_mut();
        GlyphsPanel::new("Glyphs", &Grouped, Bind::bound(&mut family), Bind::bound(&mut style), Bind::bound(&mut *settings)).show(ui);
    });
    fx.in_room(Room::Window).settle();
    assert!(visible(&fx, 'A'), "a saved category the source lacks shows the entire font");
    assert_eq!(settings.borrow().category, "Ornaments", "it is kept for a face that offers it");

    let category = fx.by_label("Category").expect("the category list");
    fx.click(&category).settle();
    fx.key(egui::Key::ArrowDown, egui::Modifiers::NONE).settle();
    assert!(!visible(&fx, 'A') && visible(&fx, 'B'), "the grid follows the entry the keys reach");
    fx.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
    assert!(visible(&fx, 'A'));
    assert_eq!(settings.borrow().category, "Ornaments", "a preview that is cancelled saves nothing");

    fx.click(&category).settle();
    fx.key(egui::Key::Enter, egui::Modifiers::NONE).settle();
    assert_eq!(settings.borrow().category, "Entire Font", "picking the entry already shown saves it");

    fx.click(&category).settle();
    assert!(fx.by_label("Punctuation").is_none(), "the shared list is replaced");
    let fractions = fx.by_label("Fractions").expect("the source's own category");

    // A separator is a gap between two rows that the pitch of rows in one group does not have: one between the first two
    // non-empty groups, whichever empty group lies between them, and one before the last.
    let top = |label: &str| fx.by_label(label).unwrap_or_else(|| panic!("the entry {label}")).rect.min.y;
    let (entire, fractions_top, ligatures, latin) = (top("Entire Font"), top("Fractions"), top("Ligatures"), top("Latin"));
    let pitch = ligatures - fractions_top;
    let (first_gap, last_gap) = (fractions_top - entire - pitch, latin - ligatures - pitch);
    assert!(first_gap > 0.5, "a separator lies between two groups: {first_gap}");
    assert!((first_gap - last_gap).abs() < 0.5, "an empty group adds no separator of its own: {first_gap} against {last_gap}");
    fx.click(&fractions).settle();
    assert_eq!(settings.borrow().category, "feature:frac");
    assert!(!visible(&fx, 'A') && visible(&fx, 'B'), "the grid shows the picked category's cells");
}
