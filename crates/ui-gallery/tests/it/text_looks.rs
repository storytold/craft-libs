//! Every shared component measures and draws a text with its whole `TextLook`: an app that sets capitals and a larger
//! size on a component's style (`Adjust`) sees both, the text keeps its place in the component, and assistive technology
//! reads it as it is written.

use craft_ui::contract::Component;
use craft_ui::runtime::env::Overrides;
use craft_ui::style::{Adjust, LetterCase, TextLook};
use craft_ui::testing::{Fixture, Story, trial};
use craft_ui_gallery::viewer::display_name;
use egui::{Key, Modifiers, Rect, Vec2};

type StyleOf<C> = <C as Component>::Style;

/// How much larger a loud text is set, and the least its line grows by: a line is a whole number of points high.
const LARGER: f32 = 1.5;
const LEAST_GROWTH: f32 = 1.35;

/// Capitals, and a size that no rounding hides.
fn loud(look: &mut TextLook) {
    look.case = Some(LetterCase::Upper);
    look.scale *= LARGER;
}

/// A component, the scope that makes its texts loud, and the story that shows them.
struct Row {
    name: &'static str,
    scope: fn(&mut Overrides),
    /// The story, when it is not the component's first.
    story: Option<&'static str>,
    /// The texts are the user's: they grow and keep their letters.
    values: bool,
    /// Texts of the story that another look sets.
    other: &'static [&'static str],
    /// A ruler leaves out the labels that no longer fit.
    thins: bool,
    /// The host or the data places the texts (a button in a table's band, a note on a graph), not the component's
    /// layout: a larger text can pass its place's edge or meet the next one.
    fixed: bool,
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
    fn other(self, other: &'static [&'static str]) -> Self {
        Row { other, ..self }
    }
    fn thins(self) -> Self {
        Row { thins: true, ..self }
    }
    fn fixed(self) -> Self {
        Row { fixed: true, ..self }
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
            story: None,
            values: false,
            other: &[],
            thins: false,
            fixed: false,
            typed: None,
        }
    };
}

fn rows() -> Vec<Row> {
    vec![
        row!("Button", craft_ui::buttons::Button<'static>: [text]),
        row!("ToggleButton", craft_ui::buttons::ToggleButton<'static>: [text]),
        row!("SplitButton", craft_ui::buttons::SplitButton<'static, String>: [text]),
        row!("Link", craft_ui::buttons::Link: [text]),
        row!("CommandSearch", craft_ui::buttons::CommandSearch: [text]).other(&["Ctrl+Shift+F"]),
        row!("Badge", craft_ui::display::Badge: [text, muted]),
        row!("Kbd", craft_ui::display::Kbd: [text]),
        row!("Text", craft_ui::display::Text: [text]),
        row!("StatusCard", craft_ui::display::StatusCard: [text]),
        row!("DetailText", craft_ui::text::DetailText: [text]),
        row!("SelectableText", craft_ui::text::SelectableText<'static>: [text]).values(),
        row!("WordRun", craft_ui::text::WordRun<'static, usize>: [text, faint, accent]),
        // The `#` is the side label of the field's row.
        row!("TextField", craft_ui::text::TextField<'static>: [text]).values().other(&["#"]),
        row!("NumberField", craft_ui::text::NumberField<'static>: [unit, text]).values(),
        row!("NumberField", craft_ui::text::NumberField<'static>: [text, fraction]).story("number_field_split_fraction").values(),
        row!("NumberField", craft_ui::text::NumberField<'static>: [text]).story("number_field_readout").values(),
        row!("AltTextField", craft_ui::text::AltTextField<'static>: [text]).values(),
        // The chips and the button are parts with looks of their own.
        row!("ChipField", craft_ui::text::ChipField<'static>: [text]).values().other(&["kite", "red*", "beach", "Clear All"]).typed("sky"),
        row!("ComboBox", craft_ui::pickers::ComboBox<'static>: [text]).values(),
        row!("DatePicker", craft_ui::pickers::DatePicker<'static>: [text]).values(),
        row!("SelectFace", craft_ui::pickers::SelectFace<'static>: [text, placeholder, caption]),
        row!("Calendar", craft_ui::pickers::Calendar: [title, weekday, text, unavailable]),
        row!("BreadcrumbBar", craft_ui::bars::BreadcrumbBar<'static, u8>: [crumb, current]),
        row!("Tab", craft_ui::tabs::Tab<'static>: [label, detail]),
        row!("ListRow", craft_ui::list::ListRow<'static>: [text, detail, cell, cell_muted]),
        row!("FindingsSummary", craft_ui::list::FindingsSummary<'static>: [text]),
        row!("Tile", craft_ui::tile_grid::Tile<'static>: [name, glyph, name_failed, detail, band_text]),
        row!("MenuItem", craft_ui::menu::MenuItem<'static>: [text, detail, heading]).other(&["Ctrl+Alt+1", "Ctrl+Alt+2"]),
        row!("Slider", craft_ui::value_drag::Slider<'static>: [mark_text]),
        row!("RangeSlider", craft_ui::value_drag::RangeSlider<'static>: [mark_text]).story("range_slider_labelled_marks"),
        // The nodes have their own style.
        row!("NodeGraph", craft_ui::graph::NodeGraph<'static>: [title, text, footer]).other(&["Step"]).fixed(),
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

/// Runs `check` on the story of every row and fails with all the faults it finds.
fn every_row(check: impl Fn(&Row, &Story) -> Vec<String>) {
    let registry = craft_ui_gallery::registry();
    let mut wrong = String::new();
    for row in rows() {
        let named = |story: &str| row.story.is_none_or(|name| name == story);
        let found = registry.stories().iter().find(|found| display_name((found.type_name)()) == row.name && named(found.story.name));
        let faults = found.map_or_else(|| vec!["no such story".to_owned()], |found| check(&row, &found.story));
        for fault in faults {
            wrong += &format!("{}: {fault}\n", row.name);
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

#[trial]
fn a_text_takes_its_whole_look() {
    every_row(|row, story| faults(row, &row.settled(Fixture::story(story)), &row.settled(Fixture::story_scoped(story, row.scope))));
}

/// A room most texts are cut in.
const NARROW: Vec2 = Vec2::new(56.0, 300.0);

/// What assistive technology hears of a cut text is the text as it is written, never the capitals it is painted in.
#[trial]
fn a_cut_text_is_named_as_it_is_written() {
    every_row(|row, story| {
        let written = heard(Fixture::story(story).room(NARROW).settle());
        let heard = heard(Fixture::story_scoped(story, row.scope).room(NARROW).settle());
        let shouted = |name: &&String| name.chars().any(char::is_alphabetic) && **name == name.to_uppercase() && !written.contains(name);
        heard.iter().filter(shouted).map(|name| format!("{name:?} is heard in capitals")).collect()
    });
}
