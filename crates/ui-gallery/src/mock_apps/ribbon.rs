//! Scene C, the ribbon document (WordCraft, GridCraft, DeckCraft): one window with the shared ribbon over three
//! documents, each in its own tab: a page, a sheet with its formula bar and sheet tabs, a deck with its slide strip.

mod groups;
mod work;

use craft_behavior::IconId;
use craft_menu::{Ribbon, RibbonTab};
use craft_ui::bars::{Bar, BarKind, StatusMessage};
use craft_ui::buttons::{Button, IconButton};
use craft_ui::contract::{Bind, Gap, MemoProps, MemoView, Outbox, Props as _, Remember as _, Show as _, ShowContainer as _};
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
        let mut shown = Vec::new();
        MemoView::new("ribbon-scene.tabs_view", TabsView { tab: state.tab, kind: state.kind, shown: Outbox::new(&mut shown) }, tabs_view).show(ui);
        if let Some(next) = shown.pop() {
            state.tab = next;
        }
        let documents: Vec<_> = Kind::ALL.iter().map(|kind| DocumentTab::new(*kind, kind.document()).closable(false)).collect();
        for event in DocumentTabs::new("Documents", &documents).selected(state.kind).show(ui).events {
            if let DocumentTabsEvent::Selected(next) = event {
                state.kind = next;
            }
        }
        Row::new().fill().gap(Gap::None).show(ui, |ui, _| {
            let mut picked = Vec::new();
            MemoView::new("ribbon-scene.work_view", WorkView { kind: state.kind, slide: state.slide, picked: Outbox::new(&mut picked) }, work_view)
                .show(ui);
            if let Some(next) = picked.pop() {
                state.slide = next;
            }
            MemoView::new("ribbon-scene.pane_view", PaneView { kind: state.kind }, pane_view).show(ui);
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

/// What the ribbon shows: its tab and the document's kind, and where a picked tab goes.
#[derive(MemoProps)]
struct TabsView<'a> {
    tab: usize,
    kind: Kind,
    shown: Outbox<'a, usize>,
}

fn tabs_view(props: &mut TabsView<'_>, ui: &mut Ui) {
    let TabsView { tab, kind, shown } = props;
    let tabs: Vec<_> = TABS.iter().enumerate().map(|(at, name)| RibbonTab::new(at, *name)).collect();
    let kind = *kind;
    let out = Ribbon::new("Ribbon", &tabs, Bind::given(*tab)).show(ui, |row, tab| groups::show(row, kind, *tab));
    if let Some(next) = out.picked {
        shown.send(next);
    }
}

/// What the work area shows: the document, and the slide strip's slide with where a picked slide goes.
#[derive(MemoProps)]
struct WorkView<'a> {
    kind: Kind,
    slide: usize,
    picked: Outbox<'a, usize>,
}

fn work_view(props: &mut WorkView<'_>, ui: &mut Ui) {
    let WorkView { kind, slide, picked } = props;
    if *kind == Kind::Deck {
        work::slide_strip(ui, *slide, picked);
    }
    work::area(ui, *kind, *slide);
}

/// What the task pane shows.
#[derive(MemoProps)]
struct PaneView {
    kind: Kind,
}

fn pane_view(props: &mut PaneView, ui: &mut Ui) {
    work::task_pane(ui, props.kind);
}
