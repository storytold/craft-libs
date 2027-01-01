//! The Glyphs panel's flows over a source of plain cells: a marked cell far down the grid, and a pick in a cell's
//! alternates popup.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use craft_behavior::PartKey;
use craft_font_manager::glyphs::{CellInfo, FontType, GlyphCell, GlyphFont, GlyphSource, GlyphsPanel, GlyphsPanelSettings, GlyphsWords, RecentGlyph};
use craft_theme::ControlSize;
use craft_ui::contract::{Bind, MemoProps, MemoView, Role, Show as _, ShowContainer as _};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::runtime::env::{Env, with_env};
use craft_ui::testing::pointer;
use craft_ui::testing::{Fixture, Room, trial};
use egui::{ColorImage, Event, Key, Modifiers, Shape};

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

/// The characters of the recents, in order.
fn glyphs(settings: &GlyphsPanelSettings) -> Vec<&str> {
    settings.recent.iter().map(|recent| recent.glyph.as_str()).collect()
}

/// A recent glyph without a font of its own.
fn saved(c: char) -> RecentGlyph {
    RecentGlyph::from(c.to_string().as_str())
}

fn visible(fx: &Fixture, c: char) -> bool {
    fx.by_label(&name(c)).and_then(|cell| fx.visible(&cell)).is_some()
}

/// The piece of the control `label` that shows, without what a scrolling body hides; `None` when all of it is hidden.
fn in_view(fx: &Fixture, label: &str) -> Option<egui::Rect> {
    fx.platform_tree().bounds_of(fx.by_label(label)?.node).filter(|rect| rect.is_positive())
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
    fx.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(activated.get(), Some(GlyphCell::Char('Ą')), "and Enter takes it");
}

/// storytold/photocraft#30282.
#[trial]
fn a_double_click_without_a_place_to_insert_only_makes_the_glyph_recent() {
    let seen = Rc::new(RefCell::new((GlyphsPanelSettings::default(), None)));
    seen.borrow_mut().0.recent = vec!["x".into()];
    let shown = Rc::clone(&seen);
    let (mut family, mut style) = ("Plain".to_owned(), "Regular".to_owned());
    let mut fx = Fixture::new(move |ui| {
        let (settings, activated) = &mut *shown.borrow_mut();
        let out = GlyphsPanel::new("Glyphs", &Plain, Bind::bound(&mut family), Bind::bound(&mut style), Bind::bound(settings)).show(ui);
        *activated = out.activated.or(*activated);
    });
    fx.in_room(Room::Window).settle();
    // Not the first cell: its alternates button takes the click.
    let cell = fx.by_label(&name('ā')).expect("a cell without alternates");
    fx.click(&cell).click(&cell).settle();
    let (settings, activated) = &*seen.borrow();
    assert_eq!(glyphs(settings), ["ā", "x"], "the glyph goes to the front of the recent row");
    assert_eq!(*activated, None, "the host is asked to insert nothing");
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

/// A panel docked in a short group (storytold/photocraft#30342): no control is drawn over another, and scrolling the
/// controls away brings a glyph into view. A panel with room for everything does not scroll.
#[trial]
fn a_short_panel_keeps_its_controls_apart_and_scrolls_to_the_glyphs() {
    for height in [80.0, 110.0, 140.0, 180.0, 260.0, 420.0] {
        let families = ["Plain".to_owned()];
        let styles = ["Regular".to_owned()];
        let (mut family, mut style, mut settings) = ("Plain".to_owned(), "Regular".to_owned(), GlyphsPanelSettings::default());
        let panel = Rc::new(Cell::new(egui::Id::NULL));
        let shown_as = Rc::clone(&panel);
        let mut fx = Fixture::new(move |ui| {
            let out = GlyphsPanel::new("Glyphs", &Plain, Bind::bound(&mut family), Bind::bound(&mut style), Bind::bound(&mut settings))
                .families(&families)
                .styles(&styles)
                .show(ui);
            shown_as.set(out.response.id);
        });
        let room = egui::vec2(274.0, height);
        fx.room(room).settle();
        let shown = |fx: &Fixture| -> Vec<(&'static str, egui::Rect)> {
            let labels = ["Font", "Style", "Category", "Recently Used", "300 glyphs", "Zoom", "Edit text to insert glyphs"];
            labels.into_iter().filter_map(|label| Some((label, in_view(fx, label)?))).collect()
        };
        let apart = |fx: &Fixture, when: &str| {
            let shown = shown(fx);
            assert!(shown.iter().any(|(label, _)| *label == "Zoom"), "{height} high, {when}: the footer shows: {shown:?}");
            for (at, (label, rect)) in shown.iter().enumerate() {
                for (other, over) in &shown[at + 1..] {
                    let common = rect.intersect(*over);
                    assert!(common.width() <= 0.5 || common.height() <= 0.5, "{height} high, {when}: {label} {rect:?} lies over {other} {over:?}");
                }
            }
        };
        apart(&fx, "at the top");
        let bar = fx.part_rect(panel.get(), PartKey::new("body_scroll_y"));
        assert_eq!(bar.is_some(), height < 200.0, "{height} high: only a panel without room for everything has a scroll bar: {bar:?}");
        fx.frame(vec![pointer::moved(egui::pos2(room.x / 2.0, 8.0))]);
        fx.frame(vec![pointer::wheel(-10_000.0)]).settle();
        apart(&fx, "scrolled");
        assert!(
            (0x100..0x22C).filter_map(char::from_u32).any(|c| in_view(&fx, &name(c)).is_some()),
            "{height} high: a glyph is in view after scrolling"
        );
    }
}

/// The grid scrolls its own rows, so a short panel has to scroll to the grid as well: for the glyph a host reveals, and
/// for the one Tab reaches.
#[trial]
fn a_short_panel_scrolls_to_the_glyph_that_is_revealed_or_takes_the_focus() {
    let short = |reveal: Rc<Cell<Option<char>>>| {
        let families = ["Plain".to_owned()];
        let styles = ["Regular".to_owned()];
        let (mut family, mut style, mut settings) = ("Plain".to_owned(), "Regular".to_owned(), GlyphsPanelSettings::default());
        let mut fx = Fixture::new(move |ui| {
            let mut panel = GlyphsPanel::new("Glyphs", &Plain, Bind::bound(&mut family), Bind::bound(&mut style), Bind::bound(&mut settings))
                .families(&families)
                .styles(&styles);
            if let Some(c) = reveal.get() {
                panel = panel.reveal(GlyphCell::Char(c));
            }
            panel.show(ui);
        });
        fx.room(egui::vec2(274.0, 110.0)).settle();
        fx
    };
    let any_glyph = |fx: &Fixture| (0x100..0x22C).filter_map(char::from_u32).any(|c| in_view(fx, &name(c)).is_some());

    let (reveal, far) = (Rc::new(Cell::new(None)), char::from_u32(0x100 + 200).expect("a character"));
    let mut fx = short(Rc::clone(&reveal));
    assert!(!any_glyph(&fx), "the controls fill the view at first");
    reveal.set(Some(far));
    fx.frame(Vec::new());
    reveal.set(None);
    fx.settle();
    assert!(in_view(&fx, &name(far)).is_some(), "the revealed glyph shows");

    let mut fx = short(Rc::default());
    let reached = (0..8).any(|_| {
        fx.key(Key::Tab, Modifiers::NONE).settle();
        any_glyph(&fx)
    });
    assert!(reached, "Tab into the grid shows a glyph");
}

/// storytold/photocraft#30284: one click on a recent glyph inserted it, and a double-click inserted it twice.
#[trial]
fn a_recent_glyph_is_selected_by_a_click_and_inserted_once_by_a_double_click() {
    // Neither glyph is in the grid, so a label names the recent cell only.
    let settings = Rc::new(RefCell::new(GlyphsPanelSettings::default()));
    settings.borrow_mut().recent = ["€", "→"].map(RecentGlyph::from).to_vec();
    let inserted = Rc::new(RefCell::new(Vec::<GlyphCell>::new()));
    let (held, reported) = (Rc::clone(&settings), Rc::clone(&inserted));
    let (mut family, mut style) = ("Plain".to_owned(), "Regular".to_owned());
    let mut fx = Fixture::new(move |ui| {
        let mut settings = held.borrow_mut();
        let out = GlyphsPanel::new("Glyphs", &Plain, Bind::bound(&mut family), Bind::bound(&mut style), Bind::bound(&mut *settings))
            .can_insert(true)
            .show(ui);
        reported.borrow_mut().extend(out.activated);
    });
    fx.in_room(Room::Window).settle();

    let arrow = fx.by_label(&name('→')).expect("the second recent glyph");
    fx.click(&arrow);
    assert!(selected(&fx, '→'), "a click highlights the cell");
    assert!(inserted.borrow().is_empty(), "a click inserts nothing");
    assert_eq!(glyphs(&settings.borrow()), ["€", "→"], "a click keeps the order");

    // The second click of the double-click.
    fx.click(&arrow).settle();
    assert_eq!(*inserted.borrow(), [GlyphCell::Char('→')], "a double-click inserts the glyph once");
    assert_eq!(glyphs(&settings.borrow()), ["→", "€"], "the glyph moves to the front, without a duplicate");
    let font = settings.borrow().recent[0].font.clone();
    assert_eq!(font, Some(GlyphFont::new("Plain", "Regular")), "an entry without a font gets the one it was used in");

    // The selection went along: Enter takes the same glyph again, not the one now in its old place.
    assert!(selected(&fx, '→') && !selected(&fx, '€'), "the used glyph stays selected");
    fx.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*inserted.borrow(), [GlyphCell::Char('→'); 2], "Enter inserts the selected glyph");
}

/// storytold/photocraft#30286: a recent glyph took the font the panel showed.
#[trial]
fn a_recent_glyph_keeps_the_font_it_was_picked_from() {
    /// `Plain` that notes the faces it draws the recent `€` in; `€` is not in the grid.
    struct Faces(std::sync::Mutex<Vec<String>>);
    impl GlyphSource for Faces {
        fn cells(&self, family: &str, style: &str, category: &str) -> Vec<GlyphCell> {
            Plain.cells(family, style, category)
        }

        fn glyph(&self, family: &str, style: &str, cell: GlyphCell, _: u32) -> Option<ColorImage> {
            if cell == GlyphCell::Char('€') {
                self.0.lock().unwrap().push(format!("{family} {style}"));
            }
            None
        }
    }

    // `€` from two fonts, and once as settings without fonts saved it.
    let saved = r#"{"recent":["€",{"glyph":"€","font":{"family":"One","style":"Bold"}},{"glyph":"€","font":{"family":"Two","style":"Regular"}}]}"#;
    let settings: GlyphsPanelSettings = serde_json::from_str(saved).expect("old and new entries load");
    let settings = Rc::new(RefCell::new(settings));
    let source = Rc::new(Faces(std::sync::Mutex::default()));
    let inserted = Rc::new(RefCell::new(Vec::new()));
    let (held, drawn, reported) = (Rc::clone(&settings), Rc::clone(&source), Rc::clone(&inserted));
    let (mut family, mut style) = ("Plain".to_owned(), "Regular".to_owned());
    let mut fx = Fixture::new(move |ui| {
        let mut settings = held.borrow_mut();
        let out = GlyphsPanel::new("Glyphs", &*drawn, Bind::bound(&mut family), Bind::bound(&mut style), Bind::bound(&mut *settings))
            .can_insert(true)
            .show(ui);
        reported.borrow_mut().extend(out.activated.zip(out.font));
    });
    fx.in_room(Room::Window).settle();
    let mut faces = source.0.lock().unwrap().clone();
    faces.sort();
    faces.dedup();
    assert_eq!(faces, ["One Bold", "Plain Regular", "Two Regular"], "each cell is drawn in its own font, the old one in the panel's");

    assert!(fx.by_label(&name('€')).is_some(), "the old entry is a cell of its own");
    assert!(fx.by_label("€, U+20AC, One Bold").is_some(), "the same character from another font is a cell of its own");
    let two = fx.by_label("€, U+20AC, Two Regular").expect("and from a third");
    fx.click(&two).click(&two).settle();
    let two = GlyphFont::new("Two", "Regular");
    assert_eq!(*inserted.borrow(), [(GlyphCell::Char('€'), two.clone())], "the pick names the glyph's own font");
    let fonts: Vec<_> = settings.borrow().recent.iter().map(|recent| recent.font.clone()).collect();
    assert_eq!(fonts, [Some(two), None, Some(GlyphFont::new("One", "Bold"))], "the used entry moves to the front, the others stay");

    let first = fx.by_label(&name(FIRST)).expect("a grid cell");
    fx.click(&first).click(&first).settle();
    let recent = settings.borrow().recent.first().cloned();
    assert_eq!(recent, Some(RecentGlyph::new(FIRST, GlyphFont::new("Plain", "Regular"))), "a grid cell is kept with the panel's font");

    // As a category the recents keep their fonts too: the cell below the row is the grid's.
    source.0.lock().unwrap().clear();
    settings.borrow_mut().category = "Recently Used".to_owned();
    // Larger than the row's cells, so the grid needs pictures of its own.
    settings.borrow_mut().zoom = 2.0;
    fx.frame(Vec::new()).settle();
    let drawn: std::collections::BTreeSet<String> = source.0.lock().unwrap().iter().cloned().collect();
    assert!(drawn.contains("One Bold") && drawn.contains("Two Regular"), "the grid draws them in their own fonts: {drawn:?}");
    let row = fx.by_label("€, U+20AC, One Bold").expect("the recent row's cell");
    let role = fx.tree().role_of(row.node).expect("its role");
    let named = |target: &craft_ui::testing::Target| fx.tree().name_of(target.node) == Some("€, U+20AC, One Bold");
    let in_grid = fx.by_role(role).into_iter().rfind(named).expect("the grid's cell");
    assert!(in_grid.rect.top() > row.rect.bottom(), "the grid's cell is not the row's");
    fx.click(&in_grid).click(&in_grid).settle();
    let bold = (GlyphCell::Char('€'), GlyphFont::new("One", "Bold"));
    assert_eq!(inserted.borrow().last(), Some(&bold));
    let before = inserted.borrow().len();
    fx.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(inserted.borrow()[before..], [bold], "Enter takes the glyph that moved to the front of the grid");

    let saved = serde_json::to_string(&*settings.borrow()).expect("the settings save");
    let loaded: GlyphsPanelSettings = serde_json::from_str(&saved).expect("and load");
    assert_eq!(loaded, *settings.borrow(), "the fonts are saved");
}

/// The selections are positions in lists that change under them.
#[trial]
fn enter_takes_no_other_glyph_after_the_font_or_the_category_changed() {
    let font = |family: &str| GlyphFont::new(family, "Regular");
    let settings = Rc::new(RefCell::new(GlyphsPanelSettings::default()));
    settings.borrow_mut().recent =
        vec![RecentGlyph::from("€"), RecentGlyph::new('€', font("One")), RecentGlyph::new('→', font("Two")), RecentGlyph::new('ß', font("Three"))];
    let family = Rc::new(RefCell::new("Plain".to_owned()));
    let inserted = Rc::new(RefCell::new(Vec::new()));
    let (held, shown, reported) = (Rc::clone(&settings), Rc::clone(&family), Rc::clone(&inserted));
    let mut style = "Regular".to_owned();
    let mut fx = Fixture::new(move |ui| {
        let (mut settings, mut family) = (held.borrow_mut(), shown.borrow_mut());
        let out = GlyphsPanel::new("Glyphs", &Plain, Bind::bound(&mut *family), Bind::bound(&mut style), Bind::bound(&mut *settings))
            .can_insert(true)
            .show(ui);
        reported.borrow_mut().extend(out.activated.zip(out.font).map(|(cell, font)| (cell, font, out.recent)));
    });
    fx.in_room(Room::Window).settle();

    // In the font `One` both euros are the same entry, so the glyphs after them move up.
    let arrow = fx.by_label("→, U+2192, Two Regular").expect("the third recent glyph");
    fx.click(&arrow).settle();
    *family.borrow_mut() = "One".to_owned();
    fx.frame(Vec::new()).settle();
    fx.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*inserted.borrow(), [(GlyphCell::Char('→'), font("Two"), true)], "the selected glyph, not the one now in its place");

    // Not the first cell: its alternates button takes a click on the middle.
    let cell = fx.by_label(&name('ā')).expect("a grid cell");
    fx.click(&cell).click(&cell).settle();
    assert_eq!(inserted.borrow().last(), Some(&(GlyphCell::Char('ā'), font("One"), false)), "a grid cell is not a recent glyph");
    let before = inserted.borrow().len();
    settings.borrow_mut().category = "Recently Used".to_owned();
    fx.frame(Vec::new()).settle();
    fx.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(inserted.borrow().len(), before, "the cell in the same place of another category was not selected");
}

/// `Plain` whose cells start at another character in the category `Extra`, two characters later in the font `Two`, and past all of these in `None`.
struct Shifted;

impl GlyphSource for Shifted {
    fn categories(&self, family: &str, _: &str) -> Vec<(String, String)> {
        if family == "One" { vec![("Extra".to_owned(), "Extra".to_owned())] } else { Vec::new() }
    }

    fn cells(&self, family: &str, _: &str, category: &str) -> Vec<GlyphCell> {
        let first = match family {
            "One" if category == "Extra" => 0x104,
            "Two" => 0x102,
            "None" => 0x400,
            _ => 0x100,
        };
        (first..first + 200).filter_map(char::from_u32).map(GlyphCell::Char).collect()
    }

    fn glyph(&self, _: &str, _: &str, _: GlyphCell, _: u32) -> Option<ColorImage> {
        None
    }
}

#[trial]
fn one_glyph_is_selected_and_stays_so_in_another_font() {
    let settings = Rc::new(RefCell::new(GlyphsPanelSettings::default()));
    settings.borrow_mut().recent = ['€', '→'].map(saved).to_vec();
    let family = Rc::new(RefCell::new("One".to_owned()));
    let inserted = Rc::new(RefCell::new(Vec::new()));
    let mark = Rc::new(std::cell::Cell::new(Some(GlyphCell::Char('ć'))));
    let (held, marked, shown, reported) = (Rc::clone(&settings), Rc::clone(&mark), Rc::clone(&family), Rc::clone(&inserted));
    let mut style = "Regular".to_owned();
    let mut fx = Fixture::new(move |ui| {
        let (mut settings, mut family) = (held.borrow_mut(), shown.borrow_mut());
        let panel =
            GlyphsPanel::new("Glyphs", &Shifted, Bind::bound(&mut *family), Bind::bound(&mut style), Bind::bound(&mut *settings)).can_insert(true);
        let out = match marked.get() {
            Some(cell) => panel.marked(cell).show(ui),
            None => panel.show(ui),
        };
        reported.borrow_mut().extend(out.activated.zip(out.font));
    });
    fx.in_room(Room::Window).settle();

    let cell = fx.by_label(&name('ą')).expect("a grid cell");
    fx.click(&cell).settle();
    let arrow = fx.by_label(&name('→')).expect("a recent glyph");
    fx.click(&arrow).settle();
    assert!(selected(&fx, '→') && !selected(&fx, 'ą'), "a click in the row takes the selection from the grid");
    assert!(fx.by_label("U+2192  ·  200 glyphs").is_some(), "the footer names the selected glyph");
    // Longer than a double-click.
    fx.advance(1.0);
    fx.click(&cell).settle();
    assert!(selected(&fx, 'ą') && !selected(&fx, '→'), "and a click in the grid takes it back");

    // The unchanged mark on another glyph does not take the selection either.
    for (font, has_it) in [("Two", true), ("None", false), ("Two", true)] {
        *family.borrow_mut() = font.to_owned();
        fx.frame(Vec::new()).settle();
        assert_eq!(selected(&fx, 'ą'), has_it, "the selection stays on its character in {font}");
    }
    // `Extra` is a category of the font `One` only.
    (*family.borrow_mut(), settings.borrow_mut().category) = ("One".to_owned(), "Extra".to_owned());
    fx.frame(Vec::new()).settle();
    let cell = fx.by_label(&name('ą')).expect("a cell of the category");
    fx.advance(1.0);
    fx.click(&cell).settle();
    *family.borrow_mut() = "Two".to_owned();
    fx.frame(Vec::new()).settle();
    assert!(selected(&fx, 'ą'), "the selection goes along from a category the new font has not");
    fx.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*inserted.borrow(), [(GlyphCell::Char('ą'), GlyphFont::new("Two", "Regular"))], "Enter takes the selected character");

    let arrow = fx.by_label(&name('→')).expect("a recent glyph");
    fx.click(&arrow).settle();
    mark.set(Some(GlyphCell::Char('Ĉ')));
    fx.frame(Vec::new()).settle();
    assert!(selected(&fx, 'Ĉ') && !selected(&fx, '→'), "a new mark takes the selection, from the row too");
}

#[trial]
fn a_recent_glyphs_menu_and_alternates_name_its_own_font() {
    let bold = GlyphFont::new("One", "Bold");
    let label = format!("{}, One Bold", name(FIRST));
    let mut start = GlyphsPanelSettings::default();
    start.recent = vec![RecentGlyph::new(FIRST, bold.clone())];
    start.category = "Recently Used".to_owned();
    let family = Rc::new(RefCell::new("Plain".to_owned()));
    let (menus, picks) = (Rc::new(RefCell::new(Vec::new())), Rc::new(RefCell::new(Vec::new())));
    let style = Rc::new(RefCell::new("Regular".to_owned()));
    let (shown, shown_style, seen, picked) = (Rc::clone(&family), Rc::clone(&style), Rc::clone(&menus), Rc::clone(&picks));
    let mut fx = Fixture::new(move |ui| {
        let (mut family, mut style) = (shown.borrow_mut(), shown_style.borrow_mut());
        let out = GlyphsPanel::new("Glyphs", &Plain, Bind::bound(&mut *family), Bind::bound(&mut *style), Bind::bound(&mut start))
            .can_insert(true)
            .show(ui);
        picked.borrow_mut().extend(out.alternate.map(|pick| (pick.glyph, out.font.clone(), out.recent)));
        if let Some(menu) = out.menu {
            seen.borrow_mut().push((menu.font.clone(), menu.recent));
            Menu::context("Glyph", &menu.opener).show(ui, |ui, _| {
                MenuItem::new("Insert Glyph").show(ui);
            });
        }
    });
    fx.in_room(Room::Window).settle();
    // The row's cell and, below it, the grid's.
    let row = fx.by_label(&label).expect("the row's cell");
    let role = fx.tree().role_of(row.node).expect("its role");
    let named = |target: &craft_ui::testing::Target| fx.tree().name_of(target.node) == Some(label.as_str());
    let cell = fx.by_role(role).into_iter().rfind(named).expect("the grid's cell");

    fx.frame(vec![Event::PointerMoved(cell.center())]).settle();
    let action = fx.by_label("Show Alternates").expect("the corner action");
    fx.click(&action).settle();
    let second = fx.by_label(&name('Ⓑ')).expect("the second alternate");
    fx.click(&second).settle();
    assert_eq!(*picks.borrow(), [(GlyphCell::Char('Ⓑ'), Some(bold.clone()), true)], "the alternate is picked in the glyph's own font");

    let at = cell.center();
    fx.frame(vec![pointer::moved(at), pointer::secondary(at, true)]).frame(vec![pointer::secondary(at, false)]).settle();
    assert_eq!(menus.borrow().last(), Some(&(bold.clone(), true)), "the menu names the glyph's own font");
    menus.borrow_mut().clear();
    *family.borrow_mut() = "Other".to_owned();
    fx.frame(Vec::new()).settle();
    assert_eq!(menus.borrow().last(), Some(&(bold.clone(), true)), "the open menu keeps the glyph when the panel's font changes");
    menus.borrow_mut().clear();
    (*family.borrow_mut(), *style.borrow_mut()) = ("One".to_owned(), "Bold".to_owned());
    fx.frame(Vec::new()).settle();
    assert_eq!(menus.borrow().last(), Some(&(bold, true)), "and says that the font is its own where the panel shows the same");
}

/// The host's mark names a character only, and the recents can hold it in several fonts.
#[trial]
fn a_host_mark_leaves_the_selection_on_the_recent_glyph_in_its_font() {
    use std::cell::Cell;

    let label = |font: &str| format!("{}, {font} Regular", name('€'));
    let is_selected = |fx: &Fixture, label: &str| {
        let role = fx.by_label(label).and_then(|cell| fx.tree().role_of(cell.node)).expect("a cell");
        let named = |target: &craft_ui::testing::Target| fx.tree().name_of(target.node) == Some(label);
        let cell = fx.by_role(role).into_iter().rfind(named).expect("the grid's cell");
        fx.tree().selected_of(cell.node).unwrap_or(false)
    };
    let mut settings = GlyphsPanelSettings::default();
    settings.recent = ["One", "Two"].map(|family| RecentGlyph::new('€', GlyphFont::new(family, "Regular"))).to_vec();
    settings.recent.push(RecentGlyph::new('→', GlyphFont::new("Three", "Regular")));
    settings.category = "Recently Used".to_owned();
    let family = Rc::new(RefCell::new("One".to_owned()));
    let mark = Rc::new(Cell::new(None));
    let (shown, held) = (Rc::clone(&family), Rc::clone(&mark));
    let mut style = "Regular".to_owned();
    let mut fx = Fixture::new(move |ui| {
        let mut family = shown.borrow_mut();
        let panel = GlyphsPanel::new("Glyphs", &Plain, Bind::bound(&mut *family), Bind::bound(&mut style), Bind::bound(&mut settings));
        match held.get() {
            Some(cell) => panel.marked(cell).show(ui),
            None => panel.show(ui),
        };
    });
    fx.in_room(Room::Window).settle();
    let (role, two) = (fx.by_label(&label("Two")).and_then(|cell| fx.tree().role_of(cell.node)).expect("a cell"), label("Two"));
    let named = |target: &craft_ui::testing::Target| fx.tree().name_of(target.node) == Some(two.as_str());
    let cell = fx.by_role(role).into_iter().rfind(named).expect("the grid's cell");
    fx.click(&cell).settle();

    mark.set(Some(GlyphCell::Char('€')));
    fx.frame(Vec::new()).settle();
    assert!(is_selected(&fx, &two), "a mark on the selected character keeps the entry, also with one in the panel's font");
    *family.borrow_mut() = "Plain".to_owned();
    fx.frame(Vec::new()).settle();
    assert!(is_selected(&fx, &two), "and so does another panel font");

    let three = format!("{}, Three Regular", name('→'));
    let named = |target: &craft_ui::testing::Target| fx.tree().name_of(target.node) == Some(three.as_str());
    let arrow = fx.by_role(role).into_iter().rfind(named).expect("the grid's cell");
    fx.click(&arrow).settle();
    *family.borrow_mut() = "Two".to_owned();
    fx.frame(Vec::new()).settle();
    assert!(is_selected(&fx, &three), "the unchanged mark, now in the panel's font, does not take the selection");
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

    settings.borrow_mut().recent = vec![saved(RECENT)];
    fx.frame(Vec::new());
    fx.settle();
    let (row, cell) = (rect(&fx, "Recently Used"), rect(&fx, &name(RECENT)));
    assert!(row.contains_rect(cell), "the cell {cell:?} fits in the row {row:?}");
    assert!(row.bottom() <= rect(&fx, "Font").top(), "the row {row:?} stands over the pickers");
    assert_eq!(rect(&fx, &name(FIRST)), first, "the first glyph used does not move the grid");
    assert_eq!(cell.size(), first.size(), "a recent cell is as large as a grid cell at the default zoom");

    settings.borrow_mut().recent = std::iter::once(RECENT).chain('①'..='⑳').map(saved).collect();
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
    assert_eq!(settings.borrow().recent[0].glyph, USED.to_string(), "the glyph is used");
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
    settings.recent = vec![saved('€')];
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

/// The cells of [`Plain`], each with a picture. The ones in `colored` have their own colors once `on` is set; the
/// revision stays the same. `drawn` counts the pictures made of [`FIRST`].
struct Colored {
    colored: &'static [char],
    on: Arc<AtomicBool>,
    drawn: Arc<AtomicU64>,
}

impl GlyphSource for Colored {
    fn cells(&self, family: &str, style: &str, category: &str) -> Vec<GlyphCell> {
        Plain.cells(family, style, category)
    }

    fn glyph(&self, family: &str, style: &str, cell: GlyphCell, px: u32) -> Option<ColorImage> {
        if cell == GlyphCell::Char(FIRST) {
            self.drawn.fetch_add(1, Ordering::Relaxed);
        }
        let color = if self.own_colors(family, style, cell) { egui::Color32::RED } else { egui::Color32::WHITE };
        Some(ColorImage::filled([px as usize; 2], color))
    }

    fn own_colors(&self, _: &str, _: &str, cell: GlyphCell) -> bool {
        self.on.load(Ordering::Relaxed) && matches!(cell, GlyphCell::Char(c) if self.colored.contains(&c))
    }

    fn describe(&self, family: &str, style: &str, cell: GlyphCell) -> CellInfo {
        Plain.describe(family, style, cell)
    }

    fn alternates(&self, family: &str, style: &str, cell: GlyphCell) -> Vec<GlyphCell> {
        Plain.alternates(family, style, cell)
    }
}

/// A panel over `source` with the recent glyphs `recent`.
fn colored_rig(source: Colored, recent: &[char]) -> Fixture {
    let (mut family, mut style, mut settings) = ("Colored".to_owned(), "Regular".to_owned(), GlyphsPanelSettings::default());
    settings.recent = recent.iter().map(|c| saved(*c)).collect();
    let mut fx = Fixture::new(move |ui| {
        GlyphsPanel::new("Glyphs", &source, Bind::bound(&mut family), Bind::bound(&mut style), Bind::bound(&mut settings)).show(ui);
    });
    fx.in_room(Room::Window);
    fx.settle();
    fx
}

/// The color that multiplies the picture in the cell of `c`.
fn picture_tint(fx: &mut Fixture, c: char) -> egui::Color32 {
    let cell = fx.by_label(&name(c)).unwrap_or_else(|| panic!("no cell {c}")).rect;
    let tints = fx.frame_shapes().into_iter().filter_map(|shape| {
        let inside = shape.texture_id() != egui::TextureId::default() && cell.expand(0.5).contains_rect(shape.visual_bounding_rect());
        match shape {
            Shape::Mesh(mesh) if inside => mesh.vertices.first().map(|vertex| vertex.color),
            Shape::Rect(rect) if inside => Some(rect.fill),
            _ => None,
        }
    });
    let tints: Vec<_> = tints.collect();
    assert_eq!(tints.len(), 1, "one picture in the cell {c}");
    tints[0]
}

/// A glyph with its own colors is painted untinted in the grid, among the recent glyphs and in the popup of alternates;
/// the glyphs beside it take the text color.
#[trial]
fn a_glyph_with_its_own_colors_is_painted_without_the_text_colors_tint() {
    let source = Colored { colored: &[FIRST, '€', 'Ⓑ'], on: Arc::new(AtomicBool::new(true)), drawn: Arc::default() };
    let mut fx = colored_rig(source, &['€', 'ß']);
    let ink = picture_tint(&mut fx, 'ā');
    assert_ne!(ink, egui::Color32::WHITE, "a plain glyph takes the text color");
    assert_eq!(picture_tint(&mut fx, FIRST), egui::Color32::WHITE, "a colored glyph of the grid");
    assert_eq!(picture_tint(&mut fx, '€'), egui::Color32::WHITE, "a colored recent glyph");
    assert_eq!(picture_tint(&mut fx, 'ß'), ink, "a plain recent glyph");

    let cell = fx.by_label(&name(FIRST)).expect("the first cell");
    fx.frame(vec![Event::PointerMoved(cell.center())]);
    fx.settle();
    let action = fx.by_label("Show Alternates").expect("the corner action shows while the pointer is over the cell");
    fx.click(&action).settle();
    assert_eq!(picture_tint(&mut fx, 'Ⓑ'), egui::Color32::WHITE, "a colored alternate");
    assert_ne!(picture_tint(&mut fx, 'Ⓒ'), egui::Color32::WHITE, "a plain alternate");
}

/// A picture made for the tint is not shown untinted when the source starts to give the cell its own colors: the
/// glyph is drawn again, once.
#[trial]
fn a_glyph_that_gets_its_own_colors_is_drawn_again() {
    let (on, drawn) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU64::new(0)));
    let mut fx = colored_rig(Colored { colored: &[FIRST], on: Arc::clone(&on), drawn: Arc::clone(&drawn) }, &[]);
    assert_ne!(picture_tint(&mut fx, FIRST), egui::Color32::WHITE, "the glyph takes the text color");
    drawn.store(0, Ordering::Relaxed);
    on.store(true, Ordering::Relaxed);
    fx.settle();
    assert_eq!(picture_tint(&mut fx, FIRST), egui::Color32::WHITE, "the glyph keeps its own colors");
    fx.settle();
    assert_eq!(drawn.load(Ordering::Relaxed), 1, "one new picture, which later passes keep");
}

/// storytold/photocraft#30332: the two buttons resize the glyphs of the grid, not its cells and not the recent glyphs.
#[trial]
fn the_scale_buttons_resize_only_the_glyphs_of_the_grid() {
    const RECENT: char = '€';
    let mut start = GlyphsPanelSettings::default();
    start.recent = vec![saved(RECENT)];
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

#[trial]
fn the_font_and_style_lists_fill_the_panels_width() {
    let [font, style, start, end] = font_line(274.0, ControlSize::Md, true, true, ("Plain", "Regular"));
    assert!(font.bottom() <= style.top(), "no room for both: {font:?} {style:?}");
    for list in [font, style] {
        assert!(near(list.left(), start.left()) && near(list.right(), end.right()), "{list:?} between {start:?} and {end:?}");
    }

    let [font, style, start, end] = font_line(700.0, ControlSize::Md, true, true, ("Plain", "Regular"));
    assert!(beside(font, style), "one line: {font:?} {style:?}");
    assert!(near(font.left(), start.left()) && near(style.right(), end.right()), "the whole width: {font:?} {style:?}");
    assert!(near(font.width(), style.width()), "equal shares: {font:?} {style:?}");
}

#[trial]
fn small_font_and_style_lists_share_a_narrower_line_than_standard_ones() {
    // Halfway between the widths at which two small lists and two standard ones fit.
    let fit = Rc::new(Cell::new(0.0));
    let seen = Rc::clone(&fit);
    let mut fx = Fixture::new(move |ui| {
        let env = Env::of(ui);
        let field = env.tokens.size.length.field;
        seen.set(field.sm + field.md + env.tokens.space.gap.row);
    });
    fx.in_room(Room::Window).settle();
    let width = fit.get();
    let [font, style, ..] = font_line(width, ControlSize::Sm, true, true, ("Plain", "Regular"));
    assert!(beside(font, style), "small lists in {width}: {font:?} {style:?}");
    let [font, style, ..] = font_line(width, ControlSize::Md, true, true, ("Plain", "Regular"));
    assert!(font.bottom() <= style.top(), "standard lists in {width}: {font:?} {style:?}");
}

#[trial]
fn a_font_or_style_without_a_list_takes_only_the_width_of_its_name() {
    // Two names stay on a line where a standard list alone would not fit.
    let [font, style, ..] = font_line(150.0, ControlSize::Md, false, false, ("Plain", "Regular"));
    assert!(beside(font, style), "two names: {font:?} {style:?}");
    let [font, style, start, end] = font_line(400.0, ControlSize::Md, true, false, ("Plain", "Regular"));
    assert!(beside(font, style) && near(font.left(), start.left()) && near(style.right(), end.right()), "{font:?} {style:?}");
    assert!(font.width() > 2.0 * style.width(), "the font list takes the rest: {font:?} {style:?}");
    let [font, style, start, end] = font_line(400.0, ControlSize::Md, false, true, ("Plain", "Regular"));
    assert!(beside(font, style) && near(font.left(), start.left()) && near(style.right(), end.right()), "{font:?} {style:?}");
    assert!(style.width() > 2.0 * font.width(), "the style list takes the rest: {font:?} {style:?}");

    let [font, style, start, end] = font_line(250.0, ControlSize::Md, true, false, ("Plain", "Extra Bold Extended Italic"));
    assert!(font.bottom() <= style.top(), "the style name goes below the font list: {font:?} {style:?}");
    assert!(near(font.left(), start.left()) && near(font.right(), end.right()), "the font list fills its row: {font:?}");

    let [font, style, start, end] = font_line(250.0, ControlSize::Md, false, true, ("A particularly long font family name", "Regular"));
    assert!(font.bottom() <= style.top(), "the style list goes below the font name: {font:?} {style:?}");
    assert!(near(style.left(), start.left()) && near(style.right(), end.right()), "the style list fills its row: {style:?}");
}

/// Where a panel in a room of `width` with controls of `size` shows the font, the style, the category's caption and the
/// category list. The caption starts at the panel's start edge and the list ends at its end edge. The font and the style
/// are lists where `families` and `styles` are set, else names.
fn font_line(width: f32, size: ControlSize, families: bool, styles: bool, names: (&str, &str)) -> [egui::Rect; 4] {
    let (family_name, style_name) = names;
    let family_list = [family_name.to_owned(), "Other".to_owned()];
    let style_list = [style_name.to_owned(), "Bold".to_owned()];
    let (mut family, mut style, mut settings) = (family_name.to_owned(), style_name.to_owned(), GlyphsPanelSettings::default());
    let mut fx = Fixture::new(move |ui| {
        with_env(
            ui,
            |scope| scope.size = Some(size),
            |ui| {
                GlyphsPanel::new("Glyphs", &Plain, Bind::bound(&mut family), Bind::bound(&mut style), Bind::bound(&mut settings))
                    .families(if families { &family_list } else { &[] })
                    .styles(if styles { &style_list } else { &[] })
                    .show(ui);
            },
        );
    });
    fx.room(egui::vec2(width, 520.0)).settle();
    let (font, style) = (if families { "Font" } else { family_name }, if styles { "Style" } else { style_name });
    [font, style, "Show:", "Category"].map(|label| fx.by_label(label).unwrap_or_else(|| panic!("missing {label}")).rect)
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1.0
}

/// Whether `a` stands before `b` on one line.
fn beside(a: egui::Rect, b: egui::Rect) -> bool {
    a.right() < b.left() && a.y_range().intersects(b.y_range())
}

#[trial]
fn held_font_lists_are_greyed_and_the_rest_of_the_panel_stays_live() {
    let families = ["Plain".to_owned(), "Other".to_owned()];
    let styles = ["Regular".to_owned(), "Bold".to_owned()];
    let (mut family, mut style, mut settings) = ("Plain".to_owned(), "Regular".to_owned(), GlyphsPanelSettings::default());
    let mut fx = Fixture::new(move |ui| {
        GlyphsPanel::new("Glyphs", &Plain, Bind::bound(&mut family), Bind::bound(&mut style), Bind::bound(&mut settings))
            .families(&families)
            .styles(&styles)
            .font_lists_enabled(false)
            .show(ui);
    });
    fx.room(egui::vec2(480.0, 520.0)).settle();
    for (label, greyed) in [("Font", true), ("Style", true), ("Category", false)] {
        let list = fx.by_label(label).unwrap_or_else(|| panic!("missing {label}"));
        assert_eq!(fx.tree().is_disabled_key(list.node), greyed, "{label}");
    }
    assert!(visible(&fx, FIRST), "the grid stays");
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

/// storytold/photocraft#30334: the font list shows and says each family's type.
#[trial]
fn the_font_list_shows_and_says_each_familys_type() {
    let families = ["Still", "Unknown", "Sliding", "Served"].map(str::to_owned);
    let types = [Some(FontType::OpenType), None, Some(FontType::Variable), Some(FontType::Online)];
    let (mut family, mut style, mut settings) = ("Sliding".to_owned(), "Regular".to_owned(), GlyphsPanelSettings::default());
    let mut fx = Fixture::new(move |ui| {
        GlyphsPanel::new("Glyphs", &Plain, Bind::bound(&mut family), Bind::bound(&mut style), Bind::bound(&mut settings))
            .families(&families)
            .family_types(&types)
            .show(ui);
    });
    fx.in_room(Room::Window);
    fx.settle();
    let says = |fx: &Fixture, label: &str| {
        let node = fx.by_label(label).unwrap_or_else(|| panic!("missing {label}")).node;
        fx.tree().description_of(node).unwrap_or_default().to_string()
    };
    assert_eq!(says(&fx, "Font"), "Variable font", "the closed list says the shown family's type");
    let font = fx.by_label("Font").expect("the Font picker");
    fx.click(&font).settle();
    assert_eq!(says(&fx, "Still"), "OpenType font");
    assert_eq!(says(&fx, "Sliding"), "Variable font");
    assert_eq!(says(&fx, "Served"), "Online font");
    assert!(!says(&fx, "Unknown").contains("font"), "a family without a type says none");
    let shapes = fx.frame_shapes();
    let icon = |label: &str| {
        let row = fx.by_label(label).expect("the row").rect;
        shapes.iter().any(|shape| matches!(shape, Shape::Mesh(_)) && row.contains_rect(shape.visual_bounding_rect()))
    };
    assert_eq!(["Still", "Unknown", "Sliding", "Served"].map(icon), [true, false, true, true], "only a family with a type shows an icon");
    let untyped = fx.by_label("Unknown").expect("the row");
    fx.click(&untyped).settle();
    assert_eq!(says(&fx, "Font"), "Set font family", "a family without a type leaves the closed list its description");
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

/// A `Plain` that knows a glyph id for every cell and a name for every character.
struct Named;

impl GlyphSource for Named {
    fn cells(&self, _: &str, _: &str, _: &str) -> Vec<GlyphCell> {
        vec![GlyphCell::Char(FIRST), GlyphCell::Glyph(1)]
    }

    fn glyph(&self, _: &str, _: &str, _: GlyphCell, _: u32) -> Option<ColorImage> {
        None
    }

    fn describe(&self, _: &str, _: &str, cell: GlyphCell) -> CellInfo {
        let mut info = CellInfo::default();
        match cell {
            GlyphCell::Glyph(id) => info.gid = Some(id),
            // A recent glyph whose font has gone.
            GlyphCell::Char('→') => info.name = Some("AN ARROW".to_owned()),
            _ => (info.gid, info.name) = (Some(7), Some("A LETTER".to_owned())),
        }
        info
    }
}

/// The tooltip at `at`: what the panel adds while the pointer rests there, a line per run.
fn tooltip(fx: &mut Fixture, at: egui::Pos2) -> String {
    fx.frame(vec![pointer::gone()]).settle();
    let before: Vec<String> = fx.texts().iter().map(|run| run.text.clone()).collect();
    fx.frame(vec![pointer::moved(at)]);
    fx.advance(craft_ui::contract::tooltip::DELAY).settle();
    fx.texts().iter().map(|run| run.text.clone()).filter(|text| !before.contains(text)).collect::<Vec<_>>().join("\n")
}

/// storytold/photocraft#30330.
#[trial]
fn glyph_cells_and_the_panels_controls_have_tooltips() {
    let (mut family, mut style) = ("Plain".to_owned(), "Regular".to_owned());
    // Neither recent glyph is in the grid, so a label names the recent cell only.
    let mut settings = GlyphsPanelSettings::default();
    settings.recent = ["€", "→"].map(|c| RecentGlyph::new(c, GlyphFont::new("Other", "Bold"))).to_vec();
    // The largest cells: the button for larger ones is unavailable and still says what it is.
    settings.zoom = f32::MAX;
    let lists = ["Plain".to_owned(), "Regular".to_owned()];
    let mut fx = Fixture::new(move |ui| {
        GlyphsPanel::new("Glyphs", &Named, Bind::bound(&mut family), Bind::bound(&mut style), Bind::bound(&mut settings))
            .families(&lists)
            .styles(&lists)
            .show(ui);
    });
    fx.in_room(Room::Window).settle();

    let expected = [
        (name(FIRST), "GID: 7\nUnicode: 0100\nName: A LETTER"),
        ("1, glyph 1".to_owned(), "GID: 1\nName: NULL"),
        ("€, U+20AC, Other Bold".to_owned(), "GID: 7\nUnicode: 20AC\nName: A LETTER\nFont Name: Other"),
        ("→, U+2192, Other Bold".to_owned(), "Unicode: 2192\nName: AN ARROW\nFont Name: Other"),
        ("Font".to_owned(), "Set font family"),
        ("Style".to_owned(), "Set font style"),
        ("Category".to_owned(), "Set font category"),
        ("Smaller Thumbnails".to_owned(), "Zoom out"),
        ("Zoom".to_owned(), "Zoom slider"),
        ("Larger Thumbnails".to_owned(), "Zoom in"),
    ];
    for (label, text) in expected {
        let at = fx.by_label(&label).unwrap_or_else(|| panic!("no {label}")).rect.center();
        assert_eq!(tooltip(&mut fx, at), text, "{label}");
    }
}
