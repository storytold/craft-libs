//! Every shared component measures and draws a text with its whole `TextLook`: an app that sets capitals and a larger
//! size on a component's style (`Adjust`) sees both, the text keeps its place in the component, and assistive technology
//! reads it as it is written.

use craft_ui::contract::Component;
use craft_ui::fonts::FontRef;
use craft_ui::primitives::HAlign;
use craft_ui::runtime::env::Overrides;
use craft_ui::style::{Adjust, LetterCase, TextLook};
use craft_ui::testing::{Fixture, Story, trial};
use craft_ui_gallery::viewer::display_name;
use egui::{FontData, FontFamily, Key, Modifiers, Rect, Shape, Vec2};
use std::sync::Arc;

type StyleOf<C> = <C as Component>::Style;

/// How much larger a loud text is set, and the least its line grows by: a line is a whole number of points high.
const LARGER: f32 = 1.5;
const LEAST_GROWTH: f32 = 1.35;

/// Capitals, and a size that no rounding hides.
fn loud(look: &mut TextLook) {
    look.case = Some(LetterCase::Upper);
    look.scale *= LARGER;
}

/// How much taller the lines of a typeset text are.
const SPACING: f32 = 1.5;

/// A family whose rows are taller than the line of every role: the monospace face with [`TALLER`] of its units more above
/// and below its letters.
const TALL: &str = "tall trial";
const TALLER: i16 = 600;

/// A strike, a family of the app's choice and taller lines.
fn typeset(look: &mut TextLook) {
    look.strike = true;
    look.font = Some(FontRef::named(TALL));
    look.line_spacing = Some(SPACING);
}

/// `fixture` with the family [`TALL`] in its fonts.
fn with_tall_family(mut fixture: Fixture) -> Fixture {
    fixture.settle();
    let mut definitions = fixture.ctx().fonts(|fonts| fonts.definitions().clone());
    let mut faces = definitions.families.get(&FontFamily::Monospace).cloned().expect("a monospace family");
    let mut face = definitions.font_data.get(&faces[0]).expect("its face").bytes().to_vec();
    // The table directory gives the place of `hhea`, whose ascender and descender stand 4 and 6 bytes into it.
    let record = face.windows(4).position(|tag| tag == b"hhea").expect("the table of the row's metrics");
    let table = u32::from_be_bytes(face[record + 8..record + 12].try_into().expect("four bytes")) as usize;
    for (at, by) in [(table + 4, TALLER), (table + 6, -TALLER)] {
        let metric = i16::from_be_bytes([face[at], face[at + 1]]) + by;
        face[at..at + 2].copy_from_slice(&metric.to_be_bytes());
    }
    definitions.font_data.insert(TALL.to_owned(), Arc::new(FontData::from_owned(face)));
    faces[0] = TALL.to_owned();
    definitions.families.insert(FontFamily::Name(TALL.into()), faces);
    craft_ui::fonts::load(fixture.ctx(), definitions);
    fixture.frame(Vec::new());
    fixture
}

/// A component, the scope that makes its texts loud, and the story that shows them.
struct Row {
    name: &'static str,
    scope: fn(&mut Overrides),
    /// The scope that strikes its texts and sets them in a tall family on taller lines.
    typeset: fn(&mut Overrides),
    /// The story, when it is not the component's first.
    story: Option<&'static str>,
    /// The texts are the user's: they grow and keep their letters.
    values: bool,
    /// An editor shows the texts, which takes no strike.
    edited: bool,
    /// Texts of the story that another look sets.
    other: &'static [&'static str],
    /// A ruler leaves out the labels that no longer fit.
    thins: bool,
    /// The host or the data places the texts (a button in a table's band, a note on a graph), not the component's
    /// layout: a larger text can pass its place's edge or meet the next one.
    fixed: bool,
    /// The texts are runs of document text, which take no line spacing.
    unspaced: bool,
    /// A word typed into the component's field before the check.
    typed: Option<&'static str>,
}

impl Row {
    fn story(self, name: &'static str) -> Self {
        Row { story: Some(name), ..self }
    }
    fn values(self) -> Self {
        Row { values: true, ..self }
    }
    fn edited(self) -> Self {
        Row { edited: true, ..self.values() }
    }
    fn other(self, other: &'static [&'static str]) -> Self {
        Row { other, ..self }
    }
    fn thins(self) -> Self {
        Row { thins: true, ..self }
    }
    fn fixed(self) -> Self {
        Row { fixed: true, ..self }
    }
    fn unspaced(self) -> Self {
        Row { unspaced: true, ..self }
    }
    fn typed(self, word: &'static str) -> Self {
        Row { typed: Some(word), ..self }
    }

    /// The row's story in `fixture`, settled, with the row's word typed.
    fn settled(&self, mut fixture: Fixture) -> Fixture {
        fixture.settle();
        if let Some(word) = self.typed {
            fixture.key(Key::Tab, Modifiers::NONE).type_text(word);
            fixture.settle();
        }
        fixture
    }
}

/// `row!("Name", ComponentType: [look, ..])`: each `look` is the path of a text look in the component's style.
macro_rules! row {
    ($name:literal, $component:ty: [$($($look:ident).+),+]) => {
        Row {
            name: $name,
            scope: |scope| {
                static LOUD: Adjust<StyleOf<$component>> = Adjust::new(concat!("test.loud.", $name), |style, _| {
                    $(loud(&mut style.$($look).+);)+
                });
                scope.adjust(&LOUD);
            },
            typeset: |scope| {
                static TYPESET: Adjust<StyleOf<$component>> = Adjust::new(concat!("test.typeset.", $name), |style, _| {
                    $(typeset(&mut style.$($look).+);)+
                });
                scope.adjust(&TYPESET);
            },
            story: None,
            values: false,
            edited: false,
            other: &[],
            thins: false,
            fixed: false,
            unspaced: false,
            typed: None,
        }
    };
}

/// Buttons and labels.
fn label_rows() -> Vec<Row> {
    vec![
        row!("Button", craft_ui::buttons::Button<'static>: [text]),
        row!("ToggleButton", craft_ui::buttons::ToggleButton<'static>: [text]),
        row!("SplitButton", craft_ui::buttons::SplitButton<'static, String>: [text]),
        row!("Link", craft_ui::buttons::Link: [text]),
        // The second shortcut is how macOS writes the first.
        row!("CommandSearch", craft_ui::buttons::CommandSearch: [text]).other(&["Ctrl+Shift+F", "⇧⌘F"]),
        row!("Badge", craft_ui::display::Badge: [text, muted]),
        row!("Kbd", craft_ui::display::Kbd: [text]),
        row!("Text", craft_ui::display::Text: [text]),
        row!("StatusCard", craft_ui::display::StatusCard: [text]),
        row!("DetailText", craft_ui::text::DetailText: [text]),
        row!("SelectableText", craft_ui::text::SelectableText<'static>: [text]).values(),
        row!("WordRun", craft_ui::text::WordRun<'static, usize>: [text, faint, accent]),
    ]
}

/// Fields and pickers.
fn field_rows() -> Vec<Row> {
    vec![
        // The `#` is the side label of the field's row.
        row!("TextField", craft_ui::text::TextField<'static>: [text]).edited().other(&["#"]),
        row!("NumberField", craft_ui::text::NumberField<'static>: [unit, text]).edited(),
        row!("NumberField", craft_ui::text::NumberField<'static>: [text, fraction]).story("number_field_split_fraction").values(),
        row!("NumberField", craft_ui::text::NumberField<'static>: [text]).story("number_field_readout").values(),
        row!("AltTextField", craft_ui::text::AltTextField<'static>: [text]).edited(),
        // The chips and the button are parts with looks of their own.
        row!("ChipField", craft_ui::text::ChipField<'static>: [text]).edited().other(&["kite", "red*", "beach", "Clear All"]).typed("sky"),
        row!("ComboBox", craft_ui::pickers::ComboBox<'static>: [text]).edited(),
        row!("DatePicker", craft_ui::pickers::DatePicker<'static>: [text]).edited(),
        row!("SelectFace", craft_ui::pickers::SelectFace<'static>: [text, placeholder, caption]),
        row!("Calendar", craft_ui::pickers::Calendar: [title, weekday, text, unavailable]),
    ]
}

/// Bars, lists, menus and sliders.
fn list_rows() -> Vec<Row> {
    vec![
        row!("BreadcrumbBar", craft_ui::bars::BreadcrumbBar<'static, u8>: [crumb, current]),
        row!("Tab", craft_ui::tabs::Tab<'static>: [label, detail]),
        row!("ListRow", craft_ui::list::ListRow<'static>: [text, detail, cell, cell_muted]),
        row!("FindingsSummary", craft_ui::list::FindingsSummary<'static>: [text]),
        row!("Tile", craft_ui::tile_grid::Tile<'static>: [name, glyph, name_failed, detail, band_text]),
        row!("MenuItem", craft_ui::menu::MenuItem<'static>: [text, detail, heading]).other(&["Ctrl+Alt+1", "Ctrl+Alt+2"]),
        row!("Slider", craft_ui::value_drag::Slider<'static>: [mark_text]),
        row!("RangeSlider", craft_ui::value_drag::RangeSlider<'static>: [mark_text]).story("range_slider_labelled_marks"),
    ]
}

/// Panels, and what is drawn over or beside a document.
fn canvas_rows() -> Vec<Row> {
    vec![
        // The nodes have their own style.
        row!("NodeGraph", craft_ui::graph::NodeGraph<'static>: [title, text, footer]).other(&["Step"]).fixed().unspaced(),
        // The panel's body is the story's own text.
        row!("TitleRow", craft_ui::sections::TitleRow<'static>: [text, subtitle]).other(&["drag the header to move the panel"]),
        row!("Rulers", craft_ui::canvas::Rulers<'static>: [label]).thins(),
        row!("OutlineBand", craft_table::ui::OutlineBand<'static>: [text]).fixed(),
        row!("Histogram", craft_imaging::ui::histogram::Histogram<'static>: [caption]).story("quarter_guides"),
        row!("TableSizePicker", craft_pages::ui::table::TableSizePicker: [label]),
        row!("VerticalRuler", craft_pages::ui::VerticalRuler<'static>: [label]).thins(),
        // The large timecodes and the offset are readouts in a role of their own.
        row!("SlipMonitor", craft_timeline::ui::SlipMonitor<'static>: [caption]).other(&["00:00:01:00", "+00:00:01:00", "Slip: +30 frames"]).fixed(),
        row!("WaveformStrip", craft_timeline::ui::WaveformStrip<'static>: [text]).story("waveform_silent"),
        row!("TimelineRuler", craft_timeline::ui::TimelineRuler<'static>: [label]).other(&["Check this cut", "Music swell"]).thins(),
        row!("TextRuler", craft_text::ui::ruler::TextRuler<'static>: [label]).story("text_box_document_numbers").thins().fixed(),
        row!("ResponsePlot", craft_audio::ui::response::ResponsePlot<'static>: [caption]).fixed(),
    ]
}

/// A text a fixture painted.
struct Painted {
    text: String,
    rect: Rect,
    clip: Rect,
}

fn painted(fixture: &Fixture) -> Vec<Painted> {
    fixture.texts().iter().map(|text| Painted { text: text.text.clone(), rect: text.rect, clip: text.clip }).collect()
}

/// The accessible names the fixture reports, in order.
fn names(fixture: &Fixture) -> Vec<String> {
    let tree = fixture.tree();
    let mut names: Vec<String> = tree.keys().into_iter().filter_map(|key| tree.name_of(key).map(str::to_owned)).collect();
    names.sort();
    names
}

/// The names, and the descriptions, which hold the whole of a cut text.
fn heard(fixture: &Fixture) -> Vec<String> {
    let tree = fixture.tree();
    names(fixture).into_iter().chain(tree.keys().into_iter().filter_map(|key| tree.description_of(key).map(str::to_owned))).collect()
}

/// The pairs of texts whose boxes overlap by more than a point each way.
fn overlaps(texts: &[Painted]) -> usize {
    let over = |a: &Painted, b: &Painted| {
        let both = a.rect.intersect(b.rect);
        both.width() > 1.0 && both.height() > 1.0
    };
    texts.iter().enumerate().map(|(at, a)| texts[at + 1..].iter().filter(|b| over(a, b)).count()).sum()
}

/// Whether `text` lies in its clip and in what the story allocated.
fn in_place(text: &Painted, fixture: &Fixture) -> bool {
    text.clip.intersect(fixture.shown()).expand(1.0).contains_rect(text.rect)
}

/// What is wrong with the loud texts of `row`.
fn faults(row: &Row, plain: &Fixture, big: &Fixture) -> Vec<String> {
    let mut faults = Vec::new();
    let (old, new) = (painted(plain), painted(big));
    let ours = |text: &&Painted| !text.text.is_empty() && !row.other.contains(&text.text.as_str());
    let written = |text: &str| if row.values { text.to_owned() } else { text.to_uppercase() };
    let tallest = old.iter().filter(ours).map(|text| text.rect.height()).fold(0.0, f32::max);
    let shown: Vec<&Painted> = new.iter().filter(ours).collect();
    if shown.is_empty() {
        faults.push("shows no text of its own".to_owned());
    }
    for text in &shown {
        let before = old.iter().find(|before| written(&before.text) == text.text);
        if text.text != written(&text.text) || (before.is_none() && !row.thins) {
            faults.push(format!("{:?} is not in the look's letter case", text.text));
        }
        let height = before.map_or(tallest, |before| before.rect.height());
        if text.rect.height() < LEAST_GROWTH * height {
            faults.push(format!("{:?} is {} high, from {height}", text.text, text.rect.height()));
        }
        if !row.fixed && !in_place(text, big) && before.is_none_or(|before| in_place(before, plain)) {
            faults.push(format!("{:?} at {} leaves {} in {}", text.text, text.rect, text.clip, big.shown()));
        }
    }
    let count = old.iter().filter(ours).count();
    if !row.thins && shown.len() != count {
        faults.push(format!("shows {} texts, from {count}", shown.len()));
    }
    let (before, after) = (overlaps(&old), overlaps(&new));
    if !row.fixed && after > before {
        faults.push(format!("{after} pairs of texts overlap, from {before}"));
    }
    if names(plain) != names(big) {
        faults.push(format!("its names changed: {:?}, from {:?}", names(big), names(plain)));
    }
    faults
}

/// Runs `check` on the story of each of `rows` and fails with all the faults it finds.
fn every_row(rows: Vec<Row>, check: impl Fn(&Row, &Story) -> Vec<String>) {
    let registry = craft_ui_gallery::registry();
    let mut wrong = String::new();
    for row in rows {
        let named = |story: &str| row.story.is_none_or(|name| name == story);
        let found = registry.stories().iter().find(|found| display_name((found.type_name)()) == row.name && named(found.story.name));
        let faults = found.map_or_else(|| vec!["no such story".to_owned()], |found| check(&row, &found.story));
        for fault in faults {
            wrong += &format!("{}: {fault}\n", row.name);
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

fn check_whole_look(rows: Vec<Row>) {
    every_row(rows, |row, story| faults(row, &row.settled(Fixture::story(story)), &row.settled(Fixture::story_scoped(story, row.scope))));
}

#[trial]
fn a_label_takes_its_whole_text_look() {
    check_whole_look(label_rows());
}

#[trial]
fn a_field_takes_its_whole_text_look() {
    check_whole_look(field_rows());
}

#[trial]
fn a_list_or_bar_takes_its_whole_text_look() {
    check_whole_look(list_rows());
}

#[trial]
fn a_canvas_or_panel_takes_its_whole_text_look() {
    check_whole_look(canvas_rows());
}

/// A room most texts are cut in.
const NARROW: Vec2 = Vec2::new(56.0, 300.0);

/// What assistive technology hears of a cut text is the text as it is written, never the capitals it is painted in.
fn check_names_of_cut_texts(rows: Vec<Row>) {
    every_row(rows, |row, story| {
        let written = heard(Fixture::story(story).room(NARROW).settle());
        let heard = heard(Fixture::story_scoped(story, row.scope).room(NARROW).settle());
        let shouted = |name: &&String| name.chars().any(char::is_alphabetic) && **name == name.to_uppercase() && !written.contains(name);
        heard.iter().filter(shouted).map(|name| format!("{name:?} is heard in capitals")).collect()
    });
}

#[trial]
fn a_label_names_a_cut_text_as_it_is_written() {
    check_names_of_cut_texts(label_rows());
}

#[trial]
fn a_field_names_a_cut_text_as_it_is_written() {
    check_names_of_cut_texts(field_rows());
}

#[trial]
fn a_list_or_bar_names_a_cut_text_as_it_is_written() {
    check_names_of_cut_texts(list_rows());
}

#[trial]
fn a_canvas_or_panel_names_a_cut_text_as_it_is_written() {
    check_names_of_cut_texts(canvas_rows());
}

/// What is wrong with the typeset texts of `row`: each of its own texts still shows, in the look's family, struck unless
/// an editor shows it, and taller, stays where it was drawn and covers no other text.
fn typeset_faults(row: &Row, plain: &mut Fixture, set: &mut Fixture) -> Vec<String> {
    let mut faults = Vec::new();
    let typeset = typeset_texts(&set.frame_shapes(), !row.edited);
    let (old, new) = (painted(plain), painted(set));
    let ours = |text: &&Painted| !text.text.is_empty() && !row.other.contains(&text.text.as_str());
    let tallest = old.iter().filter(ours).map(|text| text.rect.height()).fold(0.0, f32::max);
    if !new.iter().any(|text| ours(&text)) {
        faults.push("shows no text of its own".to_owned());
    }
    let count = |texts: &[Painted], text: &str| texts.iter().filter(|shown| shown.text == text).count();
    for text in old.iter().filter(ours).filter(|_| !row.thins) {
        let (before, after) = (count(&old, &text.text), count(&new, &text.text));
        if after != before {
            faults.push(format!("{:?} is painted {after} times, from {before}", text.text));
        }
    }
    for text in new.iter().filter(ours) {
        if !typeset.contains(&text.text) {
            faults.push(format!("{:?} is not set in the look's strike and face", text.text));
        }
        let before = old.iter().find(|before| before.text == text.text);
        let height = before.map_or(tallest, |before| before.rect.height());
        if !row.unspaced && text.rect.height() < LEAST_GROWTH * height {
            faults.push(format!("{:?} is {} high, from {height}", text.text, text.rect.height()));
        }
        if !row.fixed && !in_place(text, set) && before.is_none_or(|before| in_place(before, plain)) {
            faults.push(format!("{:?} at {} leaves {} in {}", text.text, text.rect, text.clip, set.shown()));
        }
    }
    let (before, after) = (overlaps(&old), overlaps(&new));
    if !row.fixed && after > before {
        faults.push(format!("{after} pairs of texts overlap, from {before}"));
    }
    if names(plain) != names(set) {
        faults.push(format!("its names changed: {:?}, from {:?}", names(set), names(plain)));
    }
    faults
}

/// The texts among `shapes` whose every section is in the family [`TALL`] and struck through, or not, as `struck` says.
fn typeset_texts(shapes: &[Shape], struck: bool) -> Vec<String> {
    let set = |shape: &Shape| {
        let Shape::Text(text) = shape else { return None };
        let job = &text.galley.job;
        let all = job
            .sections
            .iter()
            .all(|section| (section.format.strikethrough.width > 0.0) == struck && section.format.font_id.family == FontFamily::Name(TALL.into()));
        all.then(|| job.text.clone())
    };
    shapes.iter().filter_map(set).collect()
}

fn check_typeset(rows: Vec<Row>) {
    every_row(rows, |row, story| {
        let set = with_tall_family(Fixture::story_scoped(story, row.typeset));
        typeset_faults(row, &mut row.settled(Fixture::story(story)), &mut row.settled(set))
    });
}

#[trial]
fn a_label_takes_its_strike_face_and_line_spacing() {
    check_typeset(label_rows());
}

#[trial]
fn a_field_takes_its_strike_face_and_line_spacing() {
    check_typeset(field_rows());
}

#[trial]
fn a_list_or_bar_takes_its_strike_face_and_line_spacing() {
    check_typeset(list_rows());
}

#[trial]
fn a_canvas_or_panel_takes_its_strike_face_and_line_spacing() {
    check_typeset(canvas_rows());
}

/// A menu item with room to spare puts its label in the middle or at the end, as its look says: the end is twice as far
/// from the start as the middle.
#[trial]
fn a_text_with_room_follows_the_alignment() {
    static CENTER: Adjust<StyleOf<craft_ui::menu::MenuItem<'static>>> =
        Adjust::new("test.center", |style, _| style.text.align = Some(HAlign::Center));
    static END: Adjust<StyleOf<craft_ui::menu::MenuItem<'static>>> = Adjust::new("test.end", |style, _| style.text.align = Some(HAlign::End));
    let registry = craft_ui_gallery::registry();
    let story = registry.stories().iter().find(|found| display_name((found.type_name)()) == "MenuItem").map(|found| &found.story);
    let story = story.expect("a menu item story");
    let starts = |mut fixture: Fixture| {
        fixture.room(Vec2::new(480.0, 300.0)).settle();
        painted(&fixture).into_iter().map(|text| text.rect.left()).collect::<Vec<_>>()
    };
    let plain = starts(Fixture::story(story));
    let moved = |scope: fn(&mut Overrides)| {
        let starts = starts(Fixture::story_scoped(story, scope));
        assert_eq!(starts.len(), plain.len(), "every text still shows");
        starts.iter().zip(&plain).map(|(is, was)| is - was).collect::<Vec<_>>()
    };
    let centred = moved(|scope| {
        scope.adjust(&CENTER);
    });
    let ended = moved(|scope| {
        scope.adjust(&END);
    });
    // A place may be rounded to a pixel, which twice the middle doubles.
    assert!(centred.iter().any(|by| *by > 4.0), "a centred label leaves the start: {centred:?}");
    assert!(ended.iter().zip(&centred).all(|(end, middle)| (end - 2.0 * middle).abs() <= 2.0), "ended {ended:?}, centred {centred:?}");
}
