//! Scene C, the ribbon document (WordCraft, GridCraft, DeckCraft): one window with the shared ribbon over three
//! documents, each in its own tab: a page, a sheet with its formula bar and sheet tabs, a deck with its slide strip.

mod groups;
mod work;

use craft_behavior::IconId;
use craft_menu::{Ribbon, RibbonTab};
use craft_ui::bars::{Bar, BarKind, StatusMessage};
use craft_ui::buttons::{Button, IconButton};
use craft_ui::contract::{Bind, Gap, Props as _, Remember as _, Show as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::tabs::{DocumentTab, DocumentTabs, DocumentTabsEvent};
use egui::Ui;

/// The kind of the shown document, which sets the ribbon's groups, the work area, the task pane and the status text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::contract::MemoProps)]
pub(super) enum Kind {
    /// A page of text.
    #[default]
    Word,
    /// A sheet.
    Grid,
    /// A deck of slides.
    Deck,
}

impl Kind {
    const ALL: [Kind; 3] = [Kind::Word, Kind::Grid, Kind::Deck];

    fn document(self) -> &'static str {
        match self {
            Kind::Word => "Report.docx",
            Kind::Grid => "Budget.xlsx",
            Kind::Deck => "Pitch.pptx",
        }
    }
}

/// What the mock changes: the ribbon tab, the document and the slide.
#[derive(Clone, Default)]
struct State {
    tab: usize,
    kind: Kind,
    slide: usize,
}

/// The ribbon tabs of every document.
const TABS: [&str; 5] = ["Home", "Insert", "Layout", "Review", "View"];

/// Shows the scene in the room `ui` gives it.
pub fn show(ui: &mut Ui) {
    Stack::new().fill().gap(Gap::None).show(ui, |ui, cx| {
        let mut state = cx.keep::<State>().clone();
        quick_access(ui, state.kind);
        let tabs: Vec<_> = TABS.iter().enumerate().map(|(at, name)| RibbonTab::new(at, *name)).collect();
        let kind = state.kind;
        let out = Ribbon::new("Ribbon", &tabs, Bind::given(state.tab)).show(ui, |row, tab| groups::show(row, kind, *tab));
        if let Some(next) = out.shown {
            state.tab = next;
        }
        let documents: Vec<_> = Kind::ALL.iter().map(|kind| DocumentTab::new(*kind, kind.document()).closable(false)).collect();
        for event in DocumentTabs::new("Documents", &documents).selected(state.kind).show(ui).events {
            if let DocumentTabsEvent::Selected(next) = event {
                state.kind = next;
            }
        }
        Row::new().fill().gap(Gap::None).show(ui, |ui, _| {
            if state.kind == Kind::Deck {
                work::slide_strip(ui, &mut state.slide);
            }
            work::area(ui, state.kind, state.slide);
            work::task_pane(ui, state.kind);
        });
        status_bar(ui, state.kind, state.slide);
        *cx.keep::<State>() = state;
    });
}

/// The title row: the quick-access buttons, the document's name and Share.
fn quick_access(ui: &mut Ui, kind: Kind) {
    Bar::new("Quick access", BarKind::Tool)
        .trailing(|ui, _| {
            Button::new("Share").icon(IconId::new("link")).show(ui);
        })
        .show(ui, |ui, _| {
            IconButton::new(IconId::new("save")).label("Save").show(ui);
            IconButton::new(IconId::new("undo")).label("Undo").show(ui);
            IconButton::new(IconId::new("rotate_cw")).label("Redo").show(ui);
            Text::new(format!("{} - Saved", kind.document())).show(ui);
        });
}

/// The status bar: where the cursor is in the document.
fn status_bar(ui: &mut Ui, kind: Kind, slide: usize) {
    let message = match kind {
        Kind::Word => "Page 1 of 3   412 words".to_owned(),
        Kind::Grid => "Ready   Sum: 3,180".to_owned(),
        Kind::Deck => format!("Slide {} of {}", slide + 1, work::SLIDES),
    };
    Bar::new("Status", BarKind::Status).show(ui, |ui, _| {
        StatusMessage::new(message.clone()).show(ui);
    });
}
