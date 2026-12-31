//! The search field of the Glyphs panel.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use craft_font_manager::glyphs::{
    CellInfo, GlyphCell, GlyphFont, GlyphNames, GlyphSource, GlyphsPanel, GlyphsPanelSettings, GlyphsWords, ReadGlyphNames, RecentGlyph,
};
use craft_host::{AppInfo, Host, Jobs, ManualJobs};
use craft_ui::contract::Bind;
use craft_ui::testing::{Fixture, Room, Target, trial};
use egui::{ColorImage, Key, Modifiers};

/// A character, its glyph id and the glyph's name.
type Letter = (char, u32, &'static str);

/// The letters of the font `One`. No name has a digit, so a number finds only an id or a code point.
const ONE: &[Letter] = &[('6', 25, "six"), ('A', 36, "A"), ('a', 68, "a"), ('Á', 200, "Aacute"), ('α', 41, "alpha")];
/// The letters of any other font: the same characters with other ids and names.
const TWO: &[Letter] = &[('6', 1, "first"), ('A', 2, "second"), ('a', 3, "third")];
/// A glyph of `One` that no character maps.
const SMALL_CAP: (u32, &str) = (300, "a.sc");

/// Counts the faces whose names were asked for and the cells described.
#[derive(Clone, Default)]
struct Letters {
    asked: Arc<AtomicUsize>,
    described: Arc<AtomicUsize>,
    revision: Arc<AtomicU64>,
    /// Characters from U+4E00 on that `One` has besides its letters, each with a name.
    more: u32,
    /// The names of its faces can't be read.
    unreadable: Arc<AtomicBool>,
    panics: Arc<AtomicBool>,
}

fn letters(family: &str) -> &'static [Letter] {
    if family == "One" { ONE } else { TWO }
}

fn han(at: u32) -> Option<char> {
    char::from_u32(0x4E00 + at)
}

impl GlyphSource for Letters {
    fn cells(&self, family: &str, _: &str, category: &str) -> Vec<GlyphCell> {
        let numbers = category == "Numbers";
        let shown = letters(family).iter().filter(|(c, ..)| !numbers || c.is_numeric()).map(|(c, ..)| GlyphCell::Char(*c));
        let mut cells: Vec<GlyphCell> = shown.collect();
        if family == "One" && !numbers {
            cells.extend((0..self.more).filter_map(han).map(GlyphCell::Char));
            cells.push(GlyphCell::Glyph(SMALL_CAP.0));
        }
        cells
    }

    fn glyph(&self, _: &str, _: &str, _: GlyphCell, _: u32) -> Option<ColorImage> {
        None
    }

    fn revision(&self) -> u64 {
        self.revision.load(Ordering::Relaxed)
    }

    fn describe(&self, _: &str, _: &str, _: GlyphCell) -> CellInfo {
        self.described.fetch_add(1, Ordering::Relaxed);
        CellInfo::default()
    }

    fn names(&self, family: &str, _: &str) -> Option<ReadGlyphNames> {
        self.asked.fetch_add(1, Ordering::Relaxed);
        let (letters, more, own) = (letters(family), self.more, family == "One");
        let unreadable = self.unreadable.load(Ordering::Relaxed);
        let panics = self.panics.load(Ordering::Relaxed);
        Some(Box::new(move || {
            if panics {
                std::panic::resume_unwind(Box::new("the reader panicked"));
            }
            let mut names = GlyphNames::new();
            // The order is the source's: here the last character comes first.
            for (c, gid, name) in letters.iter().rev() {
                names.add_char(*c, *gid);
                names.add_name(*gid, name);
                match *c {
                    'A' => names.add_name(*gid, if own { "letter" } else { "letterform" }),
                    'a' => names.add_name(*gid, if own { "letterform" } else { "letter" }),
                    _ => {}
                }
            }
            if own {
                names.add_char('A', 37);
                names.add_name(SMALL_CAP.0, SMALL_CAP.1);
                for (at, c) in (0..more).filter_map(|at| han(at).map(|c| (at, c))) {
                    names.add_char(c, 1000 + at);
                    names.add_name(1000 + at, "han");
                }
            }
            (!unreadable).then_some(names)
        }))
    }
}

/// A source with no names of its own.
struct Nameless;

impl GlyphSource for Nameless {
    fn cells(&self, family: &str, style: &str, category: &str) -> Vec<GlyphCell> {
        Letters::default().cells(family, style, category)
    }

    fn glyph(&self, _: &str, _: &str, _: GlyphCell, _: u32) -> Option<ColorImage> {
        None
    }
}

/// What the host holds.
struct State {
    family: String,
    search: String,
    settings: GlyphsPanelSettings,
    inserted: Vec<GlyphCell>,
}

struct Rig {
    fx: Fixture,
    state: Rc<RefCell<State>>,
}

/// A host that runs its jobs with `jobs` and writes numbers in English, whatever the system's region.
fn host(jobs: Arc<dyn Jobs>) -> Arc<Host> {
    let (i18n, _) = craft_i18n::I18n::from_owned(Vec::new(), &[]);
    i18n.set_format(craft_i18n::Format::from_tag("en"));
    Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(jobs).i18n(Arc::new(i18n)).build())
}

/// The panel over the font `One` of `source` with a search field, in a host that runs its jobs with `jobs`.
fn rig(source: impl GlyphSource + 'static, jobs: Arc<dyn Jobs>) -> Rig {
    let state = Rc::new(RefCell::new(State {
        family: "One".to_owned(),
        search: String::new(),
        settings: GlyphsPanelSettings::default(),
        inserted: Vec::new(),
    }));
    let held = Rc::clone(&state);
    let mut style = "Regular".to_owned();
    let mut fx = Fixture::new(move |ui| {
        let State { family, search, settings, inserted } = &mut *held.borrow_mut();
        let panel = GlyphsPanel::new("Glyphs", &source, Bind::bound(family), Bind::bound(&mut style), Bind::bound(settings));
        inserted.extend(panel.can_insert(true).search(Bind::bound(search)).show(ui).activated);
    });
    fx.host(host(jobs));
    fx.in_room(Room::Window).settle();
    Rig { fx, state }
}

/// The name of a cell of the grid.
fn name(cell: GlyphCell) -> String {
    match cell {
        GlyphCell::Char(c) => format!("{c}, U+{:04X}", c as u32),
        GlyphCell::Glyph(id) => format!("{id}, glyph {id}"),
        _ => String::new(),
    }
}

impl Rig {
    fn new() -> Self {
        rig(Letters::default(), Arc::new(craft_host::InlineJobs))
    }

    /// The host sets the search text.
    fn search(&mut self, text: &str) {
        self.state.borrow_mut().search = text.to_owned();
        self.fx.frame(Vec::new()).settle();
    }

    fn field(&self) -> Target {
        self.fx.by_label(GlyphsWords::default().search.as_str()).expect("the search field")
    }

    fn field_has_focus(&self) -> bool {
        self.fx.tree().focused_key() == self.field().node
    }

    /// The letters of `One` and its small capital that the grid shows, in reading order.
    fn listed(&self) -> Vec<GlyphCell> {
        let cells = ONE.iter().map(|(c, ..)| GlyphCell::Char(*c)).chain([GlyphCell::Glyph(SMALL_CAP.0)]);
        let mut shown: Vec<(egui::Rect, GlyphCell)> =
            cells.filter_map(|cell| Some((self.fx.by_label(&name(cell))?.rect, cell))).filter(|(rect, _)| rect.is_positive()).collect();
        shown.sort_by(|(a, _), (b, _)| a.min.y.total_cmp(&b.min.y).then(a.min.x.total_cmp(&b.min.x)));
        shown.into_iter().map(|(_, cell)| cell).collect()
    }

    fn says(&self, text: &str) -> bool {
        self.fx.texts().iter().any(|run| run.text.contains(text))
    }

    /// How often `text` was announced in the latest frame.
    fn announced(&self, text: &str) -> usize {
        let said = craft_ui::runtime::frame::take_output(self.fx.ctx()).announcements;
        said.iter().filter(|said| said.trim_end_matches('\u{200b}') == text).count()
    }
}

#[trial]
fn a_glyph_is_found_by_its_character_code_point_id_and_name() {
    let mut rig = Rig::new();
    let c = GlyphCell::Char;
    let small_cap = GlyphCell::Glyph(SMALL_CAP.0);
    let whole = rig.listed();
    assert_eq!(whole.len(), ONE.len() + 1, "an empty search lists every glyph");
    let cases: &[(&str, &[GlyphCell])] = &[
        ("6", &[c('6')]),
        ("α", &[c('α')]),
        ("U+0041", &[c('A')]),
        ("u+41", &[c('A')]),
        ("0x41", &[c('A')]),
        // Not the glyph with the id 41, which a code point's leading zeros rule out.
        ("0041", &[c('A')]),
        ("36", &[c('A')]),
        ("gid 36", &[c('A')]),
        ("gid 37", &[]),
        ("GID: 36", &[c('A')]),
        ("glyph 300", &[small_cap]),
        ("300", &[small_cap]),
        ("acu", &[c('Á')]),
        ("ALPHA", &[c('α')]),
        ("  alpha ", &[c('α')]),
        // The character, then the whole name, the names it starts, in the order of the font, and the rest.
        ("a", &[c('a'), c('A'), c('Á'), c('α'), small_cap]),
        ("A", &[c('A'), c('a'), c('Á'), c('α'), small_cap]),
        ("   ", &whole),
        ("U+", &[]),
        ("U+110000", &[]),
        ("+36", &[]),
        ("99999999999", &[]),
    ];
    for (typed, expected) in cases {
        rig.search(typed);
        assert_eq!(rig.listed(), *expected, "{typed:?}");
    }
}

/// Without names from the source a character is found by itself and its code point, and an unencoded glyph by its id.
#[trial]
fn a_source_without_names_is_searched_by_character_code_point_and_unencoded_id() {
    let mut rig = rig(Nameless, Arc::new(craft_host::InlineJobs));
    for (typed, expected) in [("A", vec![GlyphCell::Char('A')]), ("U+0041", vec![GlyphCell::Char('A')]), ("300", vec![GlyphCell::Glyph(300)])] {
        rig.search(typed);
        assert_eq!(rig.listed(), expected, "{typed:?}");
    }
    rig.search("alpha");
    assert!(rig.says(GlyphsWords::default().not_found.as_str()));
}

#[trial]
fn enter_in_the_field_inserts_the_best_match_and_escape_empties_the_field() {
    let mut rig = Rig::new();
    // Another glyph that the search also finds is selected before.
    let other = rig.fx.by_label(&name(GlyphCell::Char('Á'))).expect("a cell");
    rig.fx.click(&other).settle();
    let field = rig.field();
    rig.fx.click(&field).type_text("a").settle();
    rig.fx.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(rig.state.borrow().inserted, [GlyphCell::Char('a')], "the best match, not the glyph selected before");
    // The same results in another category.
    rig.state.borrow_mut().settings.category = "Latin".to_owned();
    rig.fx.frame(Vec::new()).settle();
    rig.fx.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(rig.state.borrow().inserted, [GlyphCell::Char('a'); 2], "the best match is selected again");
    assert!(rig.field_has_focus(), "Enter leaves the keyboard in the field");

    rig.fx.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(rig.state.borrow().search, "");
    assert_eq!(rig.listed().len(), ONE.len() + 1, "the whole font is back");
}

#[trial]
fn enter_in_the_field_inserts_the_mark_changed_with_the_search() {
    let source = Letters::default();
    let (mut family, mut style) = ("One".to_owned(), "Regular".to_owned());
    let mut settings = GlyphsPanelSettings::default();
    let mut search = String::new();
    let mark = Rc::new(Cell::new(GlyphCell::Char('6')));
    let held_mark = Rc::clone(&mark);
    let inserted = Rc::new(RefCell::new(Vec::new()));
    let reported = Rc::clone(&inserted);
    let mut fx = Fixture::new(move |ui| {
        let out = GlyphsPanel::new("Glyphs", &source, Bind::bound(&mut family), Bind::bound(&mut style), Bind::bound(&mut settings))
            .can_insert(true)
            .search(Bind::bound(&mut search))
            .marked(held_mark.get())
            .show(ui);
        reported.borrow_mut().extend(out.activated);
    });
    fx.host(host(Arc::new(craft_host::InlineJobs)));
    fx.in_room(Room::Window).settle();
    let field = fx.by_label(GlyphsWords::default().search.as_str()).expect("the search field");
    fx.click(&field).settle();

    let marked = GlyphCell::Char('Á');
    mark.set(marked);
    fx.frame(vec![egui::Event::Text("a".to_owned())]).settle();
    assert_eq!(fx.tree().focused_key(), field.node);
    fx.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(inserted.borrow().as_slice(), &[marked]);
}

#[trial]
fn switching_between_cached_faces_selects_the_new_best_match() {
    let source = Letters::default();
    let asked = Arc::clone(&source.asked);
    let mut rig = rig(source, Arc::new(craft_host::InlineJobs));
    rig.state.borrow_mut().family = "Two".to_owned();
    rig.search("letter");
    assert_eq!(rig.listed(), [GlyphCell::Char('a'), GlyphCell::Char('A')]);
    rig.state.borrow_mut().family = "One".to_owned();
    rig.fx.frame(Vec::new()).settle();
    assert_eq!(rig.listed(), [GlyphCell::Char('A'), GlyphCell::Char('a')]);
    assert_eq!(asked.load(Ordering::Relaxed), 2);

    let field = rig.field();
    rig.fx.click(&field).settle();
    rig.fx.key(Key::Enter, Modifiers::NONE).settle();
    rig.state.borrow_mut().family = "Two".to_owned();
    rig.fx.frame(Vec::new()).settle();
    rig.fx.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(rig.state.borrow().inserted, [GlyphCell::Char('A'), GlyphCell::Char('a')], "the best match of each font");
    assert_eq!(asked.load(Ordering::Relaxed), 2);
}

#[trial]
fn down_in_the_field_moves_through_the_matches_without_moving_focus() {
    const MORE: u32 = 80;
    let mut rig = rig(Letters { more: MORE, ..Letters::default() }, Arc::new(craft_host::InlineJobs));
    rig.fx.in_room(Room::Panel).settle();
    let field = rig.field();
    rig.fx.click(&field).type_text("han").settle();
    rig.fx.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert!(rig.field_has_focus());
    rig.fx.key(Key::Enter, Modifiers::NONE).settle();
    let later_matches = han(1).unwrap()..=han(MORE - 1).unwrap();
    assert!(matches!(
        rig.state.borrow().inserted.as_slice(),
        [GlyphCell::Char(c)] if later_matches.contains(c)
    ));
    assert!(rig.field_has_focus());
}

#[trial]
fn a_given_search_keeps_its_results_when_the_field_is_edited() {
    let source = Letters::default();
    let mut settings = GlyphsPanelSettings::default();
    let mut fx = Fixture::new(move |ui| {
        GlyphsPanel::new("Glyphs", &source, Bind::given("One".to_owned()), Bind::given("Regular".to_owned()), Bind::bound(&mut settings))
            .search(Bind::given("A".to_owned()))
            .show(ui);
    });
    fx.host(host(Arc::new(craft_host::InlineJobs)));
    fx.in_room(Room::Window).settle();
    let field = fx.by_label(GlyphsWords::default().search.as_str()).expect("the search field");
    fx.click(&field).settle();
    fx.frame(vec![egui::Event::Text("z".to_owned())]);
    assert!(fx.by_label(&name(GlyphCell::Char('A'))).is_some());
    assert!(fx.by_label(&name(GlyphCell::Char('6'))).is_none());
}

#[trial]
fn a_search_that_finds_nothing_says_so_once_and_its_button_empties_the_field() {
    let words = GlyphsWords::default();
    let mut rig = Rig::new();
    rig.state.borrow_mut().search = "zzz".to_owned();
    rig.fx.frame(Vec::new());
    assert_eq!(rig.announced(words.not_found.as_str()), 1, "the empty result is announced");
    rig.fx.frame(Vec::new());
    assert_eq!(rig.announced(words.not_found.as_str()), 0, "and only once");
    rig.fx.settle();
    assert!(rig.says(words.not_found.as_str()));
    assert_eq!(rig.listed(), []);

    let clear = rig.fx.by_label(words.clear_search.as_str()).expect("the button");
    rig.fx.click(&clear).settle();
    assert_eq!(rig.state.borrow().search, "");
    assert_eq!(rig.listed().len(), ONE.len() + 1);
    assert!(rig.field_has_focus(), "the button is gone, so the field takes the keyboard");
}

#[trial]
fn clear_search_empties_a_kept_field() {
    let source = Letters::default();
    let mut family = "One".to_owned();
    let mut style = "Regular".to_owned();
    let mut settings = GlyphsPanelSettings::default();
    let mut fx = Fixture::new(move |ui| {
        GlyphsPanel::new("Glyphs", &source, Bind::bound(&mut family), Bind::bound(&mut style), Bind::bound(&mut settings))
            .search(Bind::kept())
            .show(ui);
    });
    fx.host(host(Arc::new(craft_host::InlineJobs)));
    fx.in_room(Room::Window).settle();

    let words = GlyphsWords::default();
    let field = fx.by_label(words.search.as_str()).expect("the search field");
    fx.click(&field).type_text("zzz").settle();
    assert_eq!(fx.tree().value_of(field.node), Some("zzz"));
    let clear = fx.by_label(words.clear_search.as_str()).expect("the button");
    fx.click(&clear).settle();
    assert_eq!(fx.tree().value_of(field.node).unwrap_or_default(), "");
    assert!(fx.by_label(words.clear_search.as_str()).is_none());
    assert!(fx.by_label(&name(GlyphCell::Char('A'))).is_some());
}

#[trial]
fn a_kept_search_and_style_leave_the_kept_family_alone() {
    let (source, families, styles) = (Letters::default(), ["One".to_owned(), "Two".to_owned()], ["Regular".to_owned(), "Bold".to_owned()]);
    let mut settings = GlyphsPanelSettings::default();
    let mut fx = Fixture::new(move |ui| {
        let (family, style) = (Bind::kept().reset("One".to_owned()), Bind::kept().reset("Regular".to_owned()));
        GlyphsPanel::new("Glyphs", &source, family, style, Bind::bound(&mut settings))
            .families(&families)
            .styles(&styles)
            .search(Bind::kept())
            .show(ui);
    });
    fx.host(host(Arc::new(craft_host::InlineJobs)));
    fx.in_room(Room::Window).settle();
    let shows = |fx: &Fixture, text: &str| fx.texts().iter().any(|run| run.text == text);

    let words = GlyphsWords::default();
    let style = fx.by_label(words.style.as_str()).expect("the style list");
    fx.click(&style).settle();
    let bold = fx.by_label("Bold").expect("the style in the open list");
    fx.click(&bold).settle();
    assert!(shows(&fx, "One") && shows(&fx, "Bold"), "a style was picked");

    let field = fx.by_label(words.search.as_str()).expect("the search field");
    fx.click(&field).type_text("alpha").settle();
    assert_eq!(fx.tree().value_of(field.node), Some("alpha"));
    assert!(shows(&fx, "One") && shows(&fx, "Bold"), "a text was searched");
}

#[trial]
fn a_name_match_takes_selection_from_the_recent_row_when_names_arrive() {
    let jobs = Arc::new(ManualJobs::new());
    let mut rig = rig(Letters::default(), jobs.clone());
    let arrow = name(GlyphCell::Char('→'));
    rig.state.borrow_mut().settings.recent = vec![RecentGlyph::from("→")];
    rig.fx.frame(Vec::new()).settle();
    let recent = rig.fx.by_label(&arrow).expect("the recent glyph");
    rig.fx.click(&recent).settle();
    assert_eq!(rig.fx.tree().selected_of(recent.node), Some(true));

    let field = rig.field();
    rig.fx.click(&field).type_text("alpha").settle();
    assert_eq!(jobs.waiting(), 1);
    assert!(rig.says(GlyphsWords::default().reading_names.as_str()));
    assert_eq!(rig.fx.tree().selected_of(recent.node), Some(true));
    assert!(jobs.run_next());
    rig.fx.advance(1.0).settle();
    rig.fx.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(rig.state.borrow().inserted, [GlyphCell::Char('α')]);

    let recent = rig.fx.by_label(&arrow).expect("the recent glyph");
    rig.fx.click(&recent).settle();
    assert_eq!(rig.fx.tree().selected_of(recent.node), Some(true), "a later pick keeps the selection");
}

#[trial]
fn the_names_of_a_font_are_read_once_by_a_job_and_the_search_goes_on_meanwhile() {
    let words = GlyphsWords::default();
    let (source, jobs) = (Letters::default(), Arc::new(ManualJobs::new()));
    let asked = Arc::clone(&source.asked);
    let mut rig = rig(source, jobs.clone());
    assert_eq!((asked.load(Ordering::Relaxed), jobs.waiting()), (0, 0), "without a search no names are read");

    rig.search("alpha");
    assert_eq!(jobs.waiting(), 1);
    assert!(rig.says(words.reading_names.as_str()) && !rig.says(words.not_found.as_str()), "the names can still hold it");
    rig.search("U+0041");
    assert_eq!(rig.listed(), [GlyphCell::Char('A')], "a code point needs no names");

    // Another font waits for the job that runs.
    rig.state.borrow_mut().family = "Two".to_owned();
    rig.search("second");
    assert_eq!((asked.load(Ordering::Relaxed), jobs.waiting()), (1, 1), "one job at a time");
    assert!(jobs.run_next());
    rig.fx.advance(1.0).settle();
    assert_eq!((asked.load(Ordering::Relaxed), jobs.waiting()), (2, 1), "then the job of the font shown");
    assert!(jobs.run_next());
    rig.fx.advance(1.0).settle();
    assert_eq!(rig.state.borrow().search, "second", "another font keeps the search");
    assert_eq!(rig.listed(), [GlyphCell::Char('A')], "the names of the font shown");
    let field = rig.field();
    rig.fx.click(&field).settle();
    rig.fx.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(rig.state.borrow().inserted, [GlyphCell::Char('A')], "Enter inserts a match that came with the names");

    rig.state.borrow_mut().family = "One".to_owned();
    for typed in ["al", "alp", "alpha"] {
        rig.search(typed);
    }
    assert_eq!(rig.listed(), [GlyphCell::Char('α')]);
    assert_eq!((asked.load(Ordering::Relaxed), jobs.waiting()), (2, 0), "the names of the first font are still held");
}

/// A panel too short for its controls measures itself before it shows. The measuring run starts no job.
#[trial]
fn a_short_panel_reads_the_names_with_one_job() {
    let jobs = Arc::new(ManualJobs::new());
    let mut rig = rig(Letters::default(), jobs.clone());
    // The new size has the panel measured in the frame that brings the search.
    rig.state.borrow_mut().search = "alpha".to_owned();
    rig.fx.room(egui::vec2(320.0, 200.0)).settle();
    assert_eq!(jobs.waiting(), 1);
}

#[trial]
fn names_are_read_again_for_a_new_revision_of_the_same_face() {
    let source = Letters::default();
    let (asked, revision) = (Arc::clone(&source.asked), Arc::clone(&source.revision));
    let mut rig = rig(source, Arc::new(craft_host::InlineJobs));
    let field = rig.field();
    rig.fx.click(&field).type_text("alp").settle();
    assert_eq!(asked.load(Ordering::Relaxed), 1);

    revision.fetch_add(1, Ordering::Relaxed);
    rig.fx.frame(Vec::new()).settle();
    assert_eq!(asked.load(Ordering::Relaxed), 2);
    rig.fx.type_text("h").type_text("a").settle();
    assert_eq!(rig.state.borrow().search, "alpha");
    assert_eq!(rig.listed(), [GlyphCell::Char('α')]);
    assert_eq!(asked.load(Ordering::Relaxed), 2);
}

#[trial]
fn searching_a_cached_face_keeps_it_ahead_of_the_least_recent_face() {
    let source = Letters::default();
    let asked = Arc::clone(&source.asked);
    let mut rig = rig(source, Arc::new(craft_host::InlineJobs));
    rig.search("A");
    for family in ["Two", "Three", "Four", "One", "Five", "One"] {
        rig.state.borrow_mut().family = family.to_owned();
        rig.fx.frame(Vec::new()).settle();
    }
    assert_eq!(asked.load(Ordering::Relaxed), 5, "the recently searched face stays cached");
    rig.state.borrow_mut().family = "Two".to_owned();
    rig.fx.frame(Vec::new()).settle();
    assert_eq!(asked.load(Ordering::Relaxed), 6, "the least recently searched face is read again");
}

/// Drops the jobs it is given while `refuses` is set.
struct Refusing {
    refuses: AtomicBool,
}

impl Jobs for Refusing {
    fn spawn(&self, _: &str, job: Box<dyn FnOnce() + Send>) {
        if !self.refuses.load(Ordering::Relaxed) {
            job();
        }
    }
}

#[trial]
fn names_that_could_not_be_read_are_named_and_read_again_for_the_next_text() {
    let words = GlyphsWords::default();
    let (source, jobs) = (Letters::default(), Arc::new(Refusing { refuses: true.into() }));
    let unreadable = Arc::clone(&source.unreadable);
    let panics = Arc::clone(&source.panics);
    let mut rig = rig(source, jobs.clone());
    rig.search("alp");
    assert!(rig.says(words.names_unread.as_str()), "the panel says why the name is not found: the host dropped the job");
    jobs.refuses.store(false, Ordering::Relaxed);
    unreadable.store(true, Ordering::Relaxed);
    rig.search("alph");
    assert!(rig.says(words.names_unread.as_str()), "and so where the source failed to read the face");
    unreadable.store(false, Ordering::Relaxed);
    panics.store(true, Ordering::Relaxed);
    rig.search("alphx");
    assert!(rig.says(words.names_unread.as_str()), "a reader panic also leaves the names unread");
    panics.store(false, Ordering::Relaxed);
    rig.search("alpha");
    assert_eq!(rig.listed(), [GlyphCell::Char('α')]);
    assert!(!rig.says(words.names_unread.as_str()));
}

#[trial]
fn a_search_stays_in_the_shown_category_and_finds_recent_glyphs_in_their_own_fonts() {
    let mut rig = Rig::new();
    rig.state.borrow_mut().settings.category = "Numbers".to_owned();
    rig.search("A");
    assert_eq!(rig.listed(), []);
    rig.search("six");
    assert_eq!(rig.listed(), [GlyphCell::Char('6')]);

    let recent = |c: char, family: &str| RecentGlyph::new(c, GlyphFont::new(family, "Regular"));
    {
        let mut state = rig.state.borrow_mut();
        state.settings.recent = vec![recent('6', "Two"), recent('A', "Two"), recent('A', "One")];
        state.settings.category = "Recently Used".to_owned();
    }
    rig.search("36");
    assert!(rig.says("1 glyph"), "the id is the one of the panel's font");
    rig.search("U+0041");
    assert!(rig.says("2 glyphs"), "the character is found in both fonts");
    // The best match is the first of them, in its own font.
    let field = rig.field();
    rig.fx.click(&field).settle();
    rig.fx.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(rig.state.borrow().inserted, [GlyphCell::Char('A')]);
    assert_eq!(rig.state.borrow().settings.recent.first(), Some(&recent('A', "Two")));
}

/// Typing over a large font asks for the names once and describes the cells in view, not one for each glyph.
#[trial]
fn typing_over_a_large_font_builds_only_the_tiles_in_view() {
    const MORE: u32 = 20_000;
    let source = Letters { more: MORE, ..Letters::default() };
    let (asked, described) = (Arc::clone(&source.asked), Arc::clone(&source.described));
    let mut rig = rig(source, Arc::new(craft_host::InlineJobs));
    described.store(0, Ordering::Relaxed);
    for typed in ["h", "ha", "han"] {
        rig.search(typed);
    }
    assert!(rig.says("20,000 glyphs"), "every glyph with the name is found");
    assert_eq!(asked.load(Ordering::Relaxed), 1);
    assert!(described.load(Ordering::Relaxed) < MORE as usize / 2, "{} cells described", described.load(Ordering::Relaxed));
}

/// A source whose names go past what is kept.
struct TooMany;

impl GlyphSource for TooMany {
    fn cells(&self, _: &str, _: &str, _: &str) -> Vec<GlyphCell> {
        vec![GlyphCell::Glyph(1), GlyphCell::Glyph(2)]
    }

    fn glyph(&self, _: &str, _: &str, _: GlyphCell, _: u32) -> Option<ColorImage> {
        None
    }

    fn names(&self, _: &str, _: &str) -> Option<ReadGlyphNames> {
        Some(Box::new(|| {
            let mut names = GlyphNames::new();
            names.add_name(1, &format!("{}tail", "é".repeat(200)));
            names.add_name(1, "two\nlines");
            names.add_name(1, "ΟΣ");
            for _ in 3..1 << 16 {
                names.add_name(3, "x");
            }
            names.add_name(2, "late");
            Some(names)
        }))
    }
}

#[trial]
fn names_past_the_limits_are_left_out() {
    let words = GlyphsWords::default();
    let mut rig = rig(TooMany, Arc::new(craft_host::InlineJobs));
    let shows = |rig: &Rig, id: u32| rig.fx.by_label(&name(GlyphCell::Glyph(id))).is_some();
    for typed in ["éé", "twolines", "ΟΣ"] {
        rig.search(typed);
        assert!(shows(&rig, 1) && !shows(&rig, 2), "{typed}");
    }
    for typed in ["tail", "late"] {
        rig.search(typed);
        assert!(rig.says(words.not_found.as_str()), "{typed}");
    }
}
