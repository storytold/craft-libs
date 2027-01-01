//! A link opens its URL in the same tab on a plain click and in a new tab on a click with a modifier held, as a
//! middle click does.

use craft_behavior::ColumnKey;
use craft_theme::variant::Tone;
use craft_theme::{Contrast, Mode};
use craft_ui::buttons::{Link, LinkLook};
use craft_ui::contract::{Entry, LinkLabelLook, PopupKind, Props as _, Role, Show as _, ShowContainer as _, TooltipSpec, Trigger};
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::Stack;
use craft_ui::list::{CellStatus, ListRow};
use craft_ui::menu::{Menu, MenuRow, menu_rows};
use craft_ui::notices::{Notice, NoticeAction};
use craft_ui::testing::focus::{AccessActionKind, egui_focused, focus_visible, key_release};
use craft_ui::testing::layout::in_region;
use craft_ui::testing::{Fixture, Frames, Target, input, pointer, trial};
use egui::{Key, Modifiers, Pos2, Rect, Shape, pos2, vec2};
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

/// The underlined text in the galley containing `label` and where the next frame of `fixture` paints that galley.
fn line_of(fixture: &mut Fixture, label: &str) -> (String, Pos2) {
    let painted = fixture.frame_clipped_shapes().into_iter().find_map(|(_, shape)| match shape {
        Shape::Text(text) if text.galley.text().contains(label) => {
            let job = &text.galley.job;
            let lined = job
                .sections
                .iter()
                .filter(|section| section.format.underline.width > 0.0)
                .map(|section| &job.text[section.byte_range.start.0..section.byte_range.end.0])
                .collect();
            Some((lined, text.pos))
        }
        _ => None,
    });
    painted.unwrap_or_else(|| panic!("the link {label} paints its text"))
}

/// An ordinary link under `LinkLook::Hovered` and a link labeling a control under `LinkLabelLook::Hovered` show
/// their line only under the pointer or with the focus ring. Their text and bounds match the default look.
#[trial]
fn a_hovered_look_underlines_a_link_under_the_pointer_and_with_the_focus_ring() {
    for as_label in [false, true] {
        let mut fixture = Fixture::new(move |ui| {
            let link = Link::new(LABEL);
            let link = if as_label { link.as_label() } else { link };
            link.show(ui);
        });
        fixture.settle();
        let (lined, at) = line_of(&mut fixture, LABEL);
        let link = fixture.by_label(LABEL).expect("the link is in the access tree");
        let bounds = link.rect;
        assert_eq!(lined, LABEL, "the default look underlines the link at rest");

        if as_label {
            fixture.root_value(LinkLabelLook::Hovered);
        } else {
            fixture.root_value(LinkLook::Hovered);
        }
        fixture.settle();
        let line = |fixture: &mut Fixture| {
            let (lined, pos) = line_of(fixture, LABEL);
            assert_eq!(pos, at, "the text stays put with or without its line");
            lined
        };
        assert_eq!(line(&mut fixture), "", "at rest the link has no line");
        assert_eq!(fixture.by_label(LABEL).map(|link| link.rect), Some(bounds), "the link keeps its bounds");

        fixture.frame(vec![pointer::moved(bounds.center())]);
        assert_eq!(line(&mut fixture), LABEL, "the line shows under the pointer");
        fixture.frame(vec![pointer::gone()]);
        assert_eq!(line(&mut fixture), "", "the line goes with the pointer");

        fixture.press(&link);
        assert_eq!(line(&mut fixture), LABEL, "the line shows while pressed under the pointer");
        let outside = bounds.center_bottom() + vec2(0.0, 20.0);
        fixture.frame(vec![pointer::moved(outside)]);
        assert_eq!(line(&mut fixture), "", "the line goes when the pointer leaves while pressed");
        fixture.release_at(outside);

        fixture.key(Key::Tab, Modifiers::NONE);
        assert_eq!(line(&mut fixture), LABEL, "the line shows with the focus ring");
    }
}

/// A link that another component paints for its own action follows `LinkLook::Hovered` as well: the action of a notice and
/// that of a status in a row have their line only while the pointer is over them.
#[trial]
fn a_hovered_look_underlines_the_action_of_a_notice_and_of_a_row_under_the_pointer() {
    const NAME: ColumnKey = ColumnKey::new("name");
    const STATE: ColumnKey = ColumnKey::new("state");
    const ROW: Rect = Rect { min: pos2(0.0, 0.0), max: pos2(600.0, 30.0) };
    let hosts: [fn(&mut egui::Ui); 2] = [
        |ui| {
            let _ = Notice::new(Tone::Info, "This document is secured.").action(NoticeAction::new(LABEL)).show(ui);
        },
        |ui| {
            let (name, state) = ROW.split_left_right_at_fraction(0.3);
            let status = CellStatus::new(Tone::Warn, "Late").action(LABEL);
            let _ = ListRow::new("Page").cells(&[(NAME, name), (STATE, state)]).cell_status(STATE, status).show_at(ui, ROW);
        },
    ];
    for show in hosts {
        let mut fixture = Fixture::new(show);
        fixture.room(vec2(600.0, 200.0)).root_value(LinkLook::Hovered).settle();
        let action = fixture.by_label(LABEL).expect("the action is in the access tree").center();
        assert_eq!(line_of(&mut fixture, LABEL).0, "", "at rest the action has no line");
        fixture.frame(vec![pointer::moved(action)]);
        assert_eq!(line_of(&mut fixture, LABEL).0, LABEL, "the line shows under the pointer");
        fixture.frame(vec![pointer::gone()]);
        assert_eq!(line_of(&mut fixture, LABEL).0, "", "and goes with it");
    }
}

/// Under `LinkLook::Hovered` the popup a link opened does not keep the link's line once the pointer has left the link.
#[trial]
fn a_hovered_look_leaves_a_link_with_an_open_popup_its_look_at_rest() {
    let mut fixture = Fixture::new(|ui| {
        let link = Link::new(LABEL).show(ui);
        let rows = [MenuRow::Entry(Entry::new(1_u8, "Reset"))];
        Menu::new("Options").opened_by(&link, Trigger::Click).show(ui, |ui, _| menu_rows(ui, &rows));
    });
    fixture.root_value(LinkLook::Hovered).settle();
    let link = fixture.by_label(LABEL).expect("the link is in the access tree");
    fixture.click(&link);
    assert_eq!(line_of(&mut fixture, LABEL).0, LABEL, "the line shows under the pointer that opened the menu");
    fixture.frame(vec![pointer::gone()]);
    assert_eq!(line_of(&mut fixture, LABEL).0, "", "and goes with the pointer");
    assert!(fixture.by_label("Reset").is_some(), "the menu is still open");
}

/// A disabled link has no line under `LinkLook::Hovered`, at rest and under the pointer.
#[trial]
fn a_hovered_look_underlines_no_disabled_link() {
    for contrast in [Contrast::Standard, Contrast::High] {
        let mut fixture = Fixture::new(|ui| {
            Link::new(LABEL).enabled(false).show(ui);
        });
        fixture.theme(Mode::Dark, contrast).root_value(LinkLook::Hovered).settle();
        assert_eq!(line_of(&mut fixture, LABEL).0, "", "{contrast:?}: at rest");
        let link = fixture.by_label(LABEL).expect("the link is in the access tree").center();
        fixture.frame(vec![pointer::moved(link)]);
        assert_eq!(line_of(&mut fixture, LABEL).0, "", "{contrast:?}: under the pointer");
    }
}

/// A disabled link that can explain why it is unavailable takes visible keyboard focus and stays unlined.
#[trial]
fn a_hovered_look_leaves_a_keyboard_focused_disabled_link_unlined() {
    let mut fixture = Fixture::new(|ui| {
        let tip = TooltipSpec::new("Show the tool").disabled_text("Select a tool first");
        Link::new(LABEL).enabled(false).tooltip(tip).show(ui);
    });
    fixture.theme(Mode::Dark, Contrast::Standard).root_value(LinkLook::Hovered).settle();
    let link = fixture.by_label(LABEL).expect("the link is in the access tree");
    fixture.key(Key::Tab, Modifiers::NONE);
    let focused = fixture.focused().expect("Tab gives keyboard focus");
    assert_eq!(fixture.node_of(focused).map(|target| target.node), Some(link.node), "Tab focuses the disabled link");
    assert!(focus_visible(fixture.ctx(), focused), "keyboard focus is visible");
    assert_eq!(line_of(&mut fixture, LABEL).0, "", "the disabled link stays unlined with visible focus");
}

/// Under the hovered look, links keep their line at rest in a sentence and on the inverse surface.
/// The line covers only the link's own words. At high contrast it appears only on enabled links.
#[trial]
fn a_hovered_look_keeps_the_line_in_a_sentence_on_the_inverse_surface_and_at_high_contrast() {
    /// Where a link stands, whether it keeps its line there at standard contrast, and what makes it.
    type Place = (&'static str, bool, fn() -> Link);
    let links: [Place; 3] = [
        ("alone", false, || Link::new(LABEL)),
        ("in a sentence", true, || Link::new(LABEL).in_sentence(BEFORE, AFTER)),
        ("on the inverse surface", true, || Link::new(LABEL).on_inverse()),
    ];
    for (place, keeps, link) in links {
        for (as_label, enabled) in [(false, true), (false, false), (true, true), (true, false)] {
            let mut fixture = Fixture::new(move |ui| {
                let link = if as_label { link().as_label() } else { link() };
                link.enabled(enabled).show(ui);
            });
            fixture.root_value(LinkLook::Hovered).root_value(LinkLabelLook::Hovered);
            for (contrast, lined) in [(Contrast::Standard, keeps), (Contrast::High, enabled)] {
                fixture.theme(Mode::Dark, contrast).settle();
                let case = format!("{place}, {contrast:?}, as a label: {as_label}, enabled: {enabled}");
                assert_eq!(line_of(&mut fixture, LABEL).0, if lined { LABEL } else { "" }, "{case}");
            }
        }
    }
}

/// A link that labels a control follows the app's `LinkLabelLook`, and every other link its `LinkLook`.
#[trial]
fn a_link_that_labels_a_control_follows_the_label_look() {
    const OPTIONS: &str = "Stroke:";
    let lines = |labels: LinkLabelLook, links: LinkLook| {
        let mut fixture = Fixture::new(|ui| {
            Stack::new().show(ui, |ui, _| {
                Link::new(OPTIONS).as_label().show(ui);
                Link::new(LABEL).show(ui);
            });
        });
        fixture.root_value(labels).root_value(links).settle();
        [OPTIONS, LABEL].map(|label| !line_of(&mut fixture, label).0.is_empty())
    };
    let (underlined, hovered) = (LinkLabelLook::Underlined, LinkLabelLook::Hovered);
    assert_eq!(lines(underlined, LinkLook::Underlined), [true, true], "by default both have their line at rest");
    assert_eq!(lines(hovered, LinkLook::Underlined), [false, true], "the label look leaves the other link its line");
    assert_eq!(lines(underlined, LinkLook::Hovered), [true, false], "the link look leaves the label its line");
    assert_eq!(lines(LinkLabelLook::Underlined, LinkLook::Plain), [true, false], "and so does the plain one");
}

/// A plain look leaves the underline of an enabled link on the inverse surface or in a sentence.
#[trial]
fn a_plain_look_keeps_the_line_in_a_sentence_and_on_the_inverse_surface() {
    let cases: [fn(Link) -> Link; 2] = [Link::on_inverse, |link| link.in_sentence(BEFORE, AFTER)];
    for link in cases {
        let mut fixture = Fixture::new(move |ui| {
            link(Link::new(LABEL)).show(ui);
        });
        fixture.root_value(LinkLook::Plain).settle();
        assert_eq!(line_of(&mut fixture, LABEL).0, LABEL, "the link keeps its underline");
    }
}

/// A paragraph with the link in it, `width` wide: 100 is narrow enough that the sentence and the link wrap.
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
    #[expect(clippy::while_float, reason = "one turn for each 6 points of a paragraph's height")]
    while y < paragraph.max.y {
        let mut x = paragraph.min.x + 2.0;
        #[expect(clippy::while_float, reason = "one turn for each 6 points of a paragraph's width")]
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

/// `spoken` names a link whose text is a value; a link in a sentence keeps the words the reader sees.
#[trial]
fn a_spoken_name_stands_for_the_links_text() {
    let mut fx = Fixture::new(|ui| {
        Link::new("https://example.com/index.json").id_salt("alone").spoken("Edit address").show(ui);
        Link::new(LABEL).in_sentence(BEFORE, AFTER).id_salt("in a sentence").spoken("Not this").show(ui);
    });
    fx.settle();
    let names: Vec<_> = fx.by_role(Role::LINK).iter().map(|link| fx.tree().name_of(link.node).map(str::to_owned)).collect();
    assert_eq!(names, [Some("Edit address".to_owned()), Some(LABEL.to_owned())]);
    assert!(fx.texts().iter().any(|painted| painted.text == "https://example.com/index.json"), "the text on screen stays");
}

/// The rows the link "Agent Settings" of a sentence takes in a panel `width` wide, each as its node's name and width.
fn link_rows(width: f32, keep_together: bool) -> Vec<(String, f32)> {
    let mut fixture = Fixture::new(move |ui| {
        let link = Link::new("Agent Settings").in_sentence("To let agents use this window, see ", ".");
        if keep_together {
            link.keep_together().show(ui)
        } else {
            link.show(ui)
        };
    });
    fixture.room(vec2(width, 200.0)).settle();
    let tree = fixture.tree();
    let links = tree.with_role(Role::LINK).into_iter();
    links.map(|link| (tree.name_of(link).unwrap_or_default().to_owned(), tree.bounds_of(link).map_or(0.0, |bounds| bounds.width()))).collect()
}

/// A link kept together moves to the next line whole, at every width that holds it, and is named by its words with
/// their own space.
#[trial]
fn a_link_kept_together_breaks_before_its_words_and_not_between_them() {
    let whole = link_rows(1000.0, true)[0].1;
    let widths = || (0..40).map(|step| whole + 12.0 + 6.0 * step as f32);
    assert!(widths().any(|width| link_rows(width, false).len() > 1), "a plain link breaks between its words at some of these widths");
    for width in widths() {
        let rows: Vec<String> = link_rows(width, true).into_iter().map(|(name, _)| name).collect();
        assert_eq!(rows, ["Agent Settings"], "{width} points wide");
    }
}

/// The muted sentence keeps the link's own ink.
#[trial]
fn a_muted_sentence_leaves_the_link_its_ink() {
    let inks = |muted: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let link = Link::new("Agent Settings").in_sentence("To let agents use this window, see ", ".");
            if muted {
                link.muted_sentence().show(ui)
            } else {
                link.show(ui)
            };
        });
        fixture.settle();
        let galley = fixture.frame_shapes().into_iter().find_map(|shape| match shape {
            egui::Shape::Text(text) => Some(text.galley),
            _ => None,
        });
        galley.expect("the sentence").job.sections.iter().map(|section| section.format.color).collect::<Vec<_>>()
    };
    let (plain, muted) = (inks(false), inks(true));
    assert_eq!((plain.len(), muted.len()), (3, 3), "before, the link, after");
    assert_ne!(plain[0], muted[0], "the words around the link are muted");
    assert_eq!(muted[0], muted[2]);
    assert_eq!(plain[1], muted[1], "the link is not");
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

/// In a sentence each row of the link's own `Link` node, not the paragraph, reports the popup it opens and whether it
/// is open. AccessKit's Expand and Collapse on any row open and close it, as a click there does.
#[trial]
fn a_link_in_a_sentence_opens_and_closes_its_popup_from_every_row() {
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
        assert_eq!(tree.expanded_of(row), Some(false), "each row of the link reports that the popup is closed");
    }
    let row = |fixture: &Fixture, at: usize| {
        let node = rows(fixture)[at];
        Target { node, rect: fixture.tree().bounds_of(node).expect("the row's bounds") }
    };
    for at in [0, links.len() - 1] {
        let target = row(&fixture, at);
        fixture.access(AccessActionKind::Expand, &target).settle();
        assert!(open.get(), "Expand on row {at} opens the popup");
        for shown in 0..links.len() {
            assert_eq!(fixture.tree().expanded_of(row(&fixture, shown).node), Some(true), "row {shown} reports the popup open");
        }
        let target = row(&fixture, at);
        fixture.access(AccessActionKind::Collapse, &target).settle();
        assert!(!open.get(), "Collapse on row {at} closes the popup");
    }
    let last = row(&fixture, links.len() - 1);
    fixture.access(AccessActionKind::Click, &last).settle();
    assert!(open.get(), "a click on a later row opens the popup");
}
