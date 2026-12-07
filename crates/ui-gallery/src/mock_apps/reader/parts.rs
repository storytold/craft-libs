//! The reader's toolbar and three columns, each a memoized view over the tracked values it reads.

use craft_behavior::Axis;
use craft_behavior::Selection;
use craft_behavior::dock::SplitSize;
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
use craft_ui::contract::{
    Bind, Entry, MemoProps, MemoView, Pad, PlainData, Props as _, Remember as _, Show as _, ShowContainer as _, SizeLimits, Sizing, Tracked,
};
use craft_ui::docking::tree::FrameRules;
use craft_ui::docking::{SplitArea, SplitFramesCx as _};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::pickers::Select;
use craft_ui::runtime::env::Env;
use craft_ui::style::SurfaceKind;
use craft_ui::text::TextField;
use egui::{Rect, Ui, Vec2};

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

/// What the scene keeps between frames: one tracked value per thing a column reads, so the toolbar and the page column
/// read the same Find state and a change reruns only the views that read it.
#[derive(Clone)]
struct Scene {
    find_open: Tracked<bool>,
    picked: Tracked<Selection<usize>>,
    page: Tracked<PageSession>,
    comments: Tracked<Panel>,
    /// The thumbnails' share against the page view and comments.
    left: SplitSize,
    /// The page view's share against the comments.
    right: SplitSize,
}

impl Default for Scene {
    fn default() -> Self {
        let mut comments = CommentsPanelState::default();
        comments.selected = Selection::single(ThreadId(2));
        Scene {
            find_open: Tracked::new(true),
            picked: Tracked::new(Selection::single(FORM_PAGE)),
            page: Tracked::new(PageSession::default()),
            comments: Tracked::new(Panel(comments)),
            left: SplitSize::Ratio(THUMBS_SHARE),
            right: SplitSize::Ratio(1.0 - COMMENTS_SHARE / (1.0 - THUMBS_SHARE)),
        }
    }
}

/// Two bodies along `axis` in `rect` with a divider whose drag moves `share`.
fn split(ui: &mut Ui, rect: Rect, salt: &'static str, share: &mut SplitSize, body: &mut dyn FnMut(&mut Ui, usize, Rect)) {
    let least = Env::of(ui).tokens.size.control.md * 4.0;
    let limits = move |_: &usize| SizeLimits::at_least(Vec2::splat(least));
    let area = SplitArea::pair(salt, Axis::X, (0usize, 1usize), *share, FrameRules::new(&limits), u128::from(least.to_bits()))
        .id_salt(("reader.scene", salt))
        .show_at(ui, rect, |ui, frames| {
            for (at, rect) in frames.group_frames::<usize>() {
                body(ui, at, rect);
            }
        });
    for event in area.output.pair_size() {
        if let Some(next) = event.value() {
            *share = *next;
        }
    }
}

/// Shows the toolbar, then the three columns below it.
pub(super) fn show(ui: &mut Ui) {
    Stack::new().fill().show(ui, |ui, cx| {
        let scene = cx.keep::<Scene>();
        let _ = MemoView::new("toolbar", ToolbarProps { find_open: &mut scene.find_open }, toolbar_view).show(ui);
        let room = ui.available_rect_before_wrap();
        let Scene { find_open, picked, page, comments, left, right } = scene;
        let mut outer = *left;
        split(ui, room, "left", &mut outer, &mut |ui, at, rect| {
            if at == 0 {
                Stack::new().fill().surface(SurfaceKind::Panel).show_at(ui, rect, |ui, _| {
                    let _ = MemoView::new("thumbs", ThumbsProps { picked }, thumbs_view).show(ui);
                });
            } else {
                let mut inner = *right;
                split(ui, rect, "right", &mut inner, &mut |ui, at, rect| {
                    if at == 0 {
                        Stack::new().fill().surface(SurfaceKind::Canvas).show_at(ui, rect, |ui, _| {
                            let _ = MemoView::new("page", PageProps { find_open, page }, page_view).show(ui);
                        });
                    } else {
                        Stack::new().fill().surface(SurfaceKind::Panel).show_at(ui, rect, |ui, _| {
                            let _ = MemoView::new("comments", CommentsProps { comments }, comments_view).show(ui);
                        });
                    }
                });
                *right = inner;
            }
        });
        *left = outer;
    });
}

#[derive(MemoProps)]
struct ToolbarProps<'a> {
    find_open: &'a mut Tracked<bool>,
}

/// The tool tabs of Acrobat's top bar and its Share button; it reads the Find toggle.
fn toolbar_view(props: &mut ToolbarProps<'_>, ui: &mut Ui) {
    let mut find_open = **props.find_open;
    Stack::new().fill_width().surface(SurfaceKind::Chrome).pad(Pad::Control).show(ui, |ui, _| {
        Row::new().show(ui, |ui, _| {
            for tool in ["All tools", "Edit", "Convert", "E-Sign"] {
                Button::new(tool).show(ui);
            }
            ToggleButton::new("Find text", Bind::bound(&mut find_open)).show(ui);
            Button::new("Share").variant(Variant::PRIMARY).show(ui);
        });
    });
    if find_open != **props.find_open {
        props.find_open.edit(|open| *open = find_open);
    }
}

#[derive(MemoProps)]
struct ThumbsProps<'a> {
    picked: &'a mut Tracked<Selection<usize>>,
}

/// The page thumbnails: the current page and one more picked; it reads the page selection.
fn thumbs_view(props: &mut ThumbsProps<'_>, ui: &mut Ui) {
    let pages = DemoPages::new(PAGES);
    let mut picked = (**props.picked).clone();
    let _ = PageThumbnails::new("Pages", &pages, &mut picked, FORM_PAGE, PAPER).show(ui);
    if picked != **props.picked {
        props.picked.edit(|selection| *selection = picked);
    }
}

#[derive(MemoProps)]
struct PageProps<'a> {
    find_open: &'a Tracked<bool>,
    page: &'a mut Tracked<PageSession>,
}

/// The page column; it reads the Find toggle and the page session.
fn page_view(props: &mut PageProps<'_>, ui: &mut Ui) {
    let mut session = (**props.page).clone();
    page_column(ui, **props.find_open, &mut session);
    if session != **props.page {
        props.page.edit(|page| *page = session);
    }
}

/// The find bar over the page view, the find mark and the form field on the current page.
fn page_column(ui: &mut Ui, find_open: bool, session: &mut PageSession) {
    if find_open {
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
}

/// The state of the page column.
#[derive(Clone, Debug, PartialEq, PlainData)]
struct PageSession {
    #[plain_data(assume = "scroll and zoom numbers and the current page: no interior mutability")]
    view: PageViewState,
    query: String,
    #[plain_data(assume = "the find options are flags")]
    options: FindOptions,
    form: FormValues,
}

impl Default for PageSession {
    fn default() -> Self {
        PageSession {
            view: {
                let mut view = PageViewState::default();
                view.go_to(FORM_PAGE);
                view
            },
            query: "flexibility".to_owned(),
            options: FindOptions::default(),
            form: FormValues::default(),
        }
    }
}

/// What the form field holds.
#[derive(Clone, Debug, Default, PartialEq, PlainData)]
struct FormValues {
    name: String,
    agree: bool,
    choice: usize,
}

/// The form field: a text field, a check box and a drop-down, laid over `page` where the form's box sits.
fn form_field(ui: &mut Ui, page: &craft_pages::ui::PlacedPage, form: &mut FormValues) {
    let choices = [Entry::new(0usize, "Monthly"), Entry::new(1, "Yearly")];
    let (width, height) = FORM_SIZE;
    // A control is at least a control row high whatever the page's zoom makes of the form box; the rows keep their
    // gap below the grown box.
    let least = Env::of(ui).tokens.size.control.md;
    let first = Rect::from_min_max(
        page.to_screen(craft_behavior::kurbo::Point::new(FORM_AT.0, FORM_AT.1)),
        page.to_screen(craft_behavior::kurbo::Point::new(FORM_AT.0 + width, FORM_AT.1 + height)),
    );
    let tall = first.height().max(least);
    let gap = FORM_GAP as f32 * first.height() / height as f32;
    let at = |row: usize| Rect::from_min_size(first.min + egui::vec2(0.0, row as f32 * (tall + gap)), egui::vec2(first.width(), tall));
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

/// The Comments panel's state as a tracked value.
#[derive(Clone, PartialEq, PlainData)]
struct Panel(#[plain_data(assume = "text, flags, a sort and a selection: no interior mutability")] CommentsPanelState);

#[derive(MemoProps)]
struct CommentsProps<'a> {
    comments: &'a mut Tracked<Panel>,
}

/// The Comments panel over a few threads: one selected, one resolved, one with a reviewer's status, one marked; it
/// reads the panel's state.
fn comments_view(props: &mut CommentsProps<'_>, ui: &mut Ui) {
    let threads = threads();
    let mut state = props.comments.0.clone();
    let _ = CommentsPanel::new("Comments", &threads, &mut state).now(NOW).show(ui);
    if state != props.comments.0 {
        props.comments.edit(|panel| panel.0 = state);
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
