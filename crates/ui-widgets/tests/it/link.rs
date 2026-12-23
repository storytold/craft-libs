//! A link opens its URL in the same tab on a plain click and in a new tab on a click with a modifier held, as a
//! middle click does.

use craft_ui::buttons::Link;
use craft_ui::contract::{PopupKind, Role, Show as _};
use craft_ui::display::{Shade, Text};
use craft_ui::testing::focus::{AccessActionKind, egui_focused, key_release};
use craft_ui::testing::layout::in_region;
use craft_ui::testing::{Fixture, Frames, Target, input, pointer, trial};
use egui::{Key, Modifiers, Rect, pos2, vec2};
use std::cell::Cell;
use std::rc::Rc;

#[trial]
fn a_modified_click_opens_the_link_in_a_new_tab() {
    let mut frames = Frames::new();
    let shown = Cell::new(Rect::NOTHING);
    let mut show = |ui: &mut egui::Ui| {
        let region = Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 40.0));
        shown.set(in_region(ui, region, |ui| Link::new("Shortcuts").url("https://example.com").show(ui).rect));
    };
    frames.frame(Vec::new(), &mut show);
    let at = shown.get().center();
    pointer::click(&mut frames, at, &mut show);
    frames.hold(Modifiers::COMMAND);
    pointer::click(&mut frames, at, &mut show);
    let tabs: Vec<bool> = frames
        .opened()
        .iter()
        .filter_map(|request| match request {
            craft_ui::runtime::open::OpenRequest::Url { new_tab, .. } => Some(*new_tab),
            _ => None,
        })
        .collect();
    assert_eq!(tabs, [false, true], "a plain click opens in the same tab, a Cmd/Ctrl click in a new one");
}

const BEFORE: &str = "Open the panel and press ";
const LABEL: &str = "Show where this tool is now";
const AFTER: &str = " to find it again later on.";

/// A paragraph with the link in it, `width` wide: 100 is narrow enough that the sentence and the link wrap.
/// A link in the muted shade reads in the muted text's ink, not the accent: the status bar's language readout sat in
/// the accent beside its muted slide counter.
#[trial]
fn a_link_in_the_muted_shade_reads_as_muted_text() {
    fn ink<C>(show: impl Fn(&mut egui::Ui) + 'static) -> craft_ui::style::TextLook {
        let mut fixture = craft_ui::testing::Fixture::new(show);
        fixture.settle();
        let style = fixture.styles_of(std::any::type_name::<C>()).into_iter().next().expect("the control resolved its style");
        style.looks.texts.first().cloned().expect("the control has a text look")
    }
    let muted = ink::<Link>(|ui| {
        Link::new("English").shade(Shade::Muted).show(ui);
    });
    let accent = ink::<Link>(|ui| {
        Link::new("English").show(ui);
    });
    let text = ink::<Text>(|ui| {
        Text::new("Slide 1 of 3").shade(Shade::Muted).show(ui);
    });
    assert_ne!(muted.color.off.rest, accent.color.off.rest, "the muted link leaves the accent");
    assert_eq!(muted.color.off.rest, text.color.off.rest, "the muted link reads in the muted text's ink");
}

fn sentence(frames: &mut Frames, width: f32) -> (Rect, impl FnMut(&mut egui::Ui) + use<>) {
    let shown = std::rc::Rc::new(Cell::new(Rect::NOTHING));
    let seen = shown.clone();
    let mut show = move |ui: &mut egui::Ui| {
        let region = Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 300.0));
        seen.set(in_region(ui, region, |ui| Link::new(LABEL).in_sentence(BEFORE, AFTER).url("https://example.com").show(ui).rect));
    };
    frames.idle(2, &mut show);
    (shown.get(), show)
}

/// Drives the link in a sentence by the pointer over the whole paragraph and by the keyboard: only its own words take a
/// press, on every row they wrap onto, and it is one Tab stop that Enter and Space activate.
#[trial]
fn a_link_in_a_sentence_takes_the_press_only_on_its_words() {
    let mut frames = Frames::new();
    let (paragraph, mut show) = sentence(&mut frames, 100.0);
    pointer::click(&mut frames, paragraph.min + vec2(2.0, 2.0), &mut show);
    assert!(frames.opened().is_empty(), "a press on the words before the link does nothing");
    assert_eq!(egui_focused(&frames.ctx), None, "and moves no focus");

    let mut hits = Vec::new();
    let mut y = paragraph.min.y + 2.0;
    while y < paragraph.max.y {
        let mut x = paragraph.min.x + 2.0;
        while x < paragraph.max.x {
            let before = frames.opened().len();
            pointer::click(&mut frames, pos2(x, y), &mut show);
            if frames.opened().len() > before {
                hits.push(pos2(x, y));
            }
            x += 6.0;
        }
        y += 6.0;
    }
    let (top, bottom) = hits.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(top, bottom), at| (top.min(at.y), bottom.max(at.y)));
    assert!(!hits.is_empty(), "the link's characters take the press");
    assert!(bottom - top > 14.0, "the link takes the press on each row it wraps onto: {top}..{bottom}");
    let area = ((paragraph.height() / 6.0) * (paragraph.width() / 6.0)) as usize;
    assert!(hits.len() < area / 2, "the sentence's other words take none: {} of {area} points", hits.len());

    let mut frames = Frames::new();
    let (_, mut show) = sentence(&mut frames, 100.0);
    for key in [Key::Tab, Key::Enter, Key::Space] {
        frames.frame(vec![input::key_press(key, Modifiers::NONE)], &mut show);
        frames.frame(vec![key_release(key, Modifiers::NONE)], &mut show);
    }
    assert!(egui_focused(&frames.ctx).is_some(), "Tab stops on the link");
    assert_eq!(frames.opened().len(), 2, "Enter and Space each activate it once");
}

/// A link in a sentence is one `Link` node, named and bounded by its own words inside the paragraph, and Tab gives that
/// node the focus: a screen reader meets the link once, as a link.
#[trial]
fn a_link_in_a_sentence_is_one_link_node_that_takes_the_focus() {
    let mut frames = Frames::new();
    let (paragraph, mut show) = sentence(&mut frames, 1000.0);
    frames.frame(vec![input::key_press(Key::Tab, Modifiers::NONE)], &mut show);
    frames.frame(vec![key_release(Key::Tab, Modifiers::NONE)], &mut show);
    let tree = frames.tree();
    let links = tree.with_role(Role::LINK);
    let [link] = links[..] else { panic!("one Link node, not {}", links.len()) };
    assert_eq!(tree.name_of(link), Some(LABEL), "named by the link's words");
    let bounds = tree.bounds_of(link).expect("the link's bounds");
    assert!(paragraph.contains_rect(bounds) && bounds.width() < paragraph.width() / 2.0, "the link's words, not the paragraph: {bounds:?}");
    assert_eq!(tree.focused_key(), link, "Tab focuses the link's node");
}

/// A link that opens a popup reports the popup's kind and whether it is open, as a button that opens one does; a plain
/// link reports neither.
#[trial]
fn a_link_reports_the_popup_it_opens_and_whether_it_is_open() {
    for open in [false, true] {
        let mut fixture = Fixture::new(move |ui| {
            Link::new("Style:").popup(PopupKind::Dialog).expanded(open).show(ui);
            Link::new("Shortcuts").url("https://example.com").show(ui);
        });
        fixture.settle();
        let opener = fixture.by_label("Style:").expect("the link that opens a popup");
        let plain = fixture.by_label("Shortcuts").expect("the plain link");
        let tree = fixture.tree();
        assert_eq!(tree.has_popup_of(opener.node), Some(PopupKind::Dialog), "the link reports the popup it opens");
        assert_eq!(tree.expanded_of(opener.node), Some(open), "the link reports whether its popup is open");
        assert_eq!(tree.has_popup_of(plain.node), None, "a plain link reports no popup");
        assert_eq!(tree.expanded_of(plain.node), None, "a plain link reports no open state");
    }
}

/// In a sentence each row of the link's own `Link` node, not the paragraph, reports the popup it opens. The first row,
/// which holds the Tab stop, also reports whether it is open, and AccessKit's Expand and Collapse there open and close
/// it; a click on a later row opens it too.
#[trial]
fn a_link_in_a_sentence_reports_its_popup_on_every_row_and_its_state_on_the_first() {
    let open = Rc::new(Cell::new(false));
    let state = open.clone();
    let mut fixture = Fixture::new(move |ui| {
        let region = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 300.0));
        let link = in_region(ui, region, |ui| Link::new(LABEL).in_sentence(BEFORE, AFTER).popup(PopupKind::Menu).expanded(state.get()).show(ui));
        if link.clicked() {
            state.set(!state.get());
        }
    });
    fixture.settle();
    let rows = |fixture: &Fixture| {
        let tree = fixture.tree();
        let mut links = tree.with_role(Role::LINK);
        links.sort_by(|a, b| {
            let top = |node| tree.bounds_of(node).map_or(f32::INFINITY, |bounds| bounds.top());
            top(*a).total_cmp(&top(*b))
        });
        links
    };
    let links = rows(&fixture);
    assert!(links.len() > 1, "the link wraps onto more than one row: {}", links.len());
    let tree = fixture.tree();
    for &row in &links {
        assert_eq!(tree.has_popup_of(row), Some(PopupKind::Menu), "each row of the link reports the popup it opens");
    }
    assert_eq!(tree.expanded_of(links[0]), Some(false), "the first row reports that the popup is closed");
    for &row in &links[1..] {
        assert_eq!(tree.expanded_of(row), None, "a later row, with no Expand or Collapse of its own, reports no open state");
    }
    let row = |fixture: &Fixture, at: usize| {
        let node = rows(fixture)[at];
        Target { node, rect: fixture.tree().bounds_of(node).expect("the row's bounds") }
    };
    let first = row(&fixture, 0);
    fixture.access(AccessActionKind::Expand, &first).settle();
    assert!(open.get(), "Expand on the first row opens the popup");
    assert_eq!(fixture.tree().expanded_of(row(&fixture, 0).node), Some(true), "the first row reports the popup open");
    let first = row(&fixture, 0);
    fixture.access(AccessActionKind::Collapse, &first).settle();
    assert!(!open.get(), "Collapse on the first row closes the popup");
    let last = row(&fixture, links.len() - 1);
    fixture.access(AccessActionKind::Click, &last).settle();
    assert!(open.get(), "a click on a later row opens the popup");
}
