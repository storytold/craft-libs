//! The reader's three columns, each a memoized view over its own session state.

use craft_behavior::Selection;
use craft_behavior::kurbo::Rect as DocRect;
use craft_pages::layout::LayoutOptions;
use craft_pages::ui::fixtures::{DemoPages, PAPER};
use craft_pages::ui::{MarkArea, MarkKind, PageThumbnails, PageView, PageViewState, TextMarks};
use craft_review::annotate::AnnotationKind;
use craft_review::comments::{CommentAnchor, CommentMessage, CommentThread, ReviewStatus, ReviewerStatus, ThreadId};
use craft_review::ui::{CommentsPanel, CommentsPanelState};
use craft_text::find::{FindMatches, FindOptions, FindPattern, MAX_COUNT};
use craft_text::ui::find::FindBar;
use craft_theme::Variant;
use craft_ui::buttons::{Button, ToggleButton};
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, Entry, MemoView, Pad, Props as _, Remember as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::pickers::Select;
use craft_ui::style::SurfaceKind;
use craft_ui::text::TextField;
use egui::{Rect, Ui, pos2};

/// The document's page count.
const PAGES: usize = 6;
/// The page the view shows and the form field sits on, 0-based.
const FORM_PAGE: usize = 2;
/// The text the find bar searches, so its count readout has matches.
const FOUND_TEXT: &str = "Flexibility and freedom. Work on your desktop with the same flexibility on mobile.";
/// The columns' shares of the room: thumbnails, then comments; the page view takes the rest.
const THUMBS_SHARE: f32 = 0.18;
const COMMENTS_SHARE: f32 = 0.26;
/// The time the comment cards' ages count from.
const NOW: i64 = 90_000;
/// The area of the page the find mark covers, in page points.
const FIND_AREA: (f64, f64, f64, f64) = (72.0, 150.0, 300.0, 172.0);
/// The form field's box on the page, in page points: its origin and the width and height of one control.
const FORM_AT: (f64, f64) = (72.0, 520.0);
const FORM_SIZE: (f64, f64) = (240.0, 28.0);
/// The gap between the form field's controls, page points.
const FORM_GAP: f64 = 8.0;

/// Shows the toolbar, then the three columns below it.
pub(super) fn show(ui: &mut Ui) {
    Stack::new().fill().show(ui, |ui, _| {
        toolbar(ui);
        let room = ui.available_rect_before_wrap();
        let (thumbs_width, comments_width) = (room.width() * THUMBS_SHARE, room.width() * COMMENTS_SHARE);
        let thumbs = Rect::from_min_max(room.min, pos2(room.min.x + thumbs_width, room.max.y));
        let comments = Rect::from_min_max(pos2(room.max.x - comments_width, room.min.y), room.max);
        let page = Rect::from_min_max(pos2(thumbs.max.x, room.min.y), pos2(comments.min.x, room.max.y));
        Stack::new().fill().surface(SurfaceKind::Panel).id_salt("reader.thumbs").show_at(ui, thumbs, |ui, _| {
            let _ = MemoView::new("reader.thumbs", (), thumbs_view).show(ui);
        });
        Stack::new().fill().surface(SurfaceKind::Canvas).id_salt("reader.page").show_at(ui, page, |ui, _| {
            let _ = MemoView::new("reader.page", (), page_view).show(ui);
        });
        Stack::new().fill().surface(SurfaceKind::Panel).id_salt("reader.comments").show_at(ui, comments, |ui, _| {
            let _ = MemoView::new("reader.comments", (), comments_view).show(ui);
        });
    });
}

/// The tool tabs of Acrobat's top bar and its Share button.
fn toolbar(ui: &mut Ui) {
    Stack::new().fill_width().surface(SurfaceKind::Chrome).pad(Pad::Control).show(ui, |ui, cx| {
        let finding = cx.keep::<Finding>();
        Row::new().show(ui, |ui, _| {
            for tool in ["All tools", "Edit", "Convert", "E-Sign"] {
                Button::new(tool).show(ui);
            }
            ToggleButton::new("Find text", Bind::bound(&mut finding.open)).show(ui);
            Button::new("Share").variant(Variant::PRIMARY).show(ui);
        });
    });
}

/// Whether the find bar shows.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Finding {
    open: bool,
}

impl Default for Finding {
    fn default() -> Self {
        Finding { open: true }
    }
}

/// The page thumbnails: the current page and one more picked.
fn thumbs_view(_: &mut (), ui: &mut Ui) {
    Stack::new().fill().show(ui, |ui, cx| {
        let picked = cx.keep::<Picked>();
        let pages = DemoPages::new(PAGES);
        let _ = PageThumbnails::new("Pages", &pages, &mut picked.0, FORM_PAGE, PAPER).show(ui);
    });
}

/// The pages picked in the thumbnails.
#[derive(Clone, Debug, PartialEq)]
struct Picked(Selection<usize>);

impl Default for Picked {
    fn default() -> Self {
        Picked(Selection::single(FORM_PAGE))
    }
}

/// The find bar over the page view, the find mark and the form field on the current page.
fn page_view(_: &mut (), ui: &mut Ui) {
    Stack::new().fill().show(ui, |ui, cx| {
        let finding = cx.keep::<Finding>().clone();
        let session = cx.keep::<PageSession>();
        if finding.open {
            let mut found = FindMatches::new(0);
            if let Ok(pattern) = FindPattern::compile(&session.query, &session.options) {
                found.set_page(0, pattern.find_all(FOUND_TEXT, MAX_COUNT as usize));
            }
            FindBar::new(&mut session.query, &mut session.options, &mut found).show(ui);
        }
        let pages = DemoPages::new(PAGES);
        let PageSession { view, form, .. } = session;
        let (x0, y0, x1, y1) = FIND_AREA;
        let areas = [MarkArea::new(FORM_PAGE, DocRect::new(x0, y0, x1, y1), MarkKind::Current)];
        let _ = PageView::new("Page", &pages, view, PAPER).options(LayoutOptions::ACROBAT).show_with(
            ui,
            form,
            |_, _, _| None,
            |ui, body, form| {
                TextMarks::over(body.pages).areas(&areas).show_at(ui, body.rect);
                if let Some(page) = body.pages.iter().find(|placed| placed.page == FORM_PAGE) {
                    form_field(ui, page, form);
                }
            },
        );
    });
}

/// The state of the page column.
#[derive(Clone, Debug, PartialEq)]
struct PageSession {
    view: PageViewState,
    query: String,
    options: FindOptions,
    form: FormValues,
}

impl Default for PageSession {
    fn default() -> Self {
        PageSession {
            view: {
                let mut view = PageViewState::default();
                view.current = FORM_PAGE;
                view
            },
            query: "flexibility".to_owned(),
            options: FindOptions::default(),
            form: FormValues::default(),
        }
    }
}

/// What the form field holds.
#[derive(Clone, Debug, Default, PartialEq)]
struct FormValues {
    name: String,
    agree: bool,
    choice: usize,
}

/// The form field: a text field, a check box and a drop-down, laid over `page` where the form's box sits.
fn form_field(ui: &mut Ui, page: &craft_pages::ui::PlacedPage, form: &mut FormValues) {
    let choices = [Entry::new(0usize, "Monthly"), Entry::new(1, "Yearly")];
    let (width, height) = FORM_SIZE;
    let at = |row: usize| {
        let top = FORM_AT.1 + row as f64 * (height + FORM_GAP);
        Rect::from_min_max(
            page.to_screen(craft_behavior::kurbo::Point::new(FORM_AT.0, top)),
            page.to_screen(craft_behavior::kurbo::Point::new(FORM_AT.0 + width, top + height)),
        )
    };
    Stack::new().id_salt("reader.form.name").show_at(ui, at(0), |ui, _| {
        TextField::new("Name", Bind::bound(&mut form.name)).placeholder("Name").sizing(Sizing::Fill).show(ui);
    });
    Stack::new().id_salt("reader.form.agree").show_at(ui, at(1), |ui, _| {
        Checkbox::new(Bind::bound(&mut form.agree)).label("Agree").show(ui);
    });
    Stack::new().id_salt("reader.form.plan").show_at(ui, at(2), |ui, _| {
        Select::new("Plan", Bind::bound(&mut form.choice), &choices).sizing(Sizing::Fill).show(ui);
    });
}

/// The Comments panel over a few threads: one selected, one resolved, one with a reviewer's status, one marked.
fn comments_view(_: &mut (), ui: &mut Ui) {
    Stack::new().fill().show(ui, |ui, cx| {
        let state = cx.keep::<CommentsSession>();
        let threads = threads();
        let _ = CommentsPanel::new("Comments", &threads, &mut state.0).now(NOW).show(ui);
    });
}

/// The comments panel's state, with the second thread selected so its reply box shows.
#[derive(Clone, Debug, PartialEq)]
struct CommentsSession(CommentsPanelState);

impl Default for CommentsSession {
    fn default() -> Self {
        let mut state = CommentsPanelState::default();
        state.selected = Selection::single(ThreadId(2));
        CommentsSession(state)
    }
}

fn message(author: &str, text: &str, created: i64) -> CommentMessage {
    CommentMessage { author: author.into(), created, modified: None, text: text.into(), reactions: Vec::new(), read: true, deletable: true }
}

fn thread(id: u64, text: &str, replies: usize) -> CommentThread {
    let mut messages = vec![message("Ana", text, NOW - 3_600)];
    messages.extend((0..replies).map(|n| message("Bo", &format!("Reply {n}"), NOW - 600)));
    CommentThread {
        id: ThreadId(id),
        anchor: CommentAnchor::Page { page: FORM_PAGE, at: [0.0, id as f64] },
        kind: Some(AnnotationKind::Note),
        color: Some([255, 200, 0]),
        messages,
        statuses: if id == 1 {
            vec![ReviewerStatus { reviewer: "Bo".into(), status: ReviewStatus::Accepted, text: String::new() }]
        } else {
            Vec::new()
        },
        reply_statuses: Vec::new(),
        marked: id == 3,
        locked: false,
        resolved: id == 4,
    }
}

fn threads() -> Vec<CommentThread> {
    vec![thread(1, "Insert text", 0), thread(2, "Standardized", 1), thread(3, "Content needs to be optimized", 0), thread(4, "Fixed the spelling", 0)]
}
