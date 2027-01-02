//! The tab strip's keys, drags and drops, and a tab's close button, which the tab declares as a part while it is a
//! member of the strip's run.

use craft_behavior::{SelectionChange, keyed};
use craft_ui::contract::{CollectionEvent, Props as _, Role, ShowCollection as _};
use craft_ui::runtime::egui::access::AccessTree;
use craft_ui::runtime::env::with_env;
use craft_ui::style::Adjust;
use craft_ui::tabs::{DocumentTabLook, Tab, TabKind, TabRole, TabStrip, TabStyle};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::input::key_press;
use craft_ui::testing::pointer::{moved, press, release, secondary};
use craft_ui::testing::{Fixture, Frames, trial};
use egui::{Key, Modifiers, Pos2, Rect, Ui};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TITLES: [&str; 3] = ["One", "Two", "Three"];

/// Frames a rest of the tooltip delay takes: every frame adds 1/60 s.
const REST_FRAMES: usize = (craft_ui::contract::tooltip::DELAY * 60.0) as usize + 2;

#[trial]
fn overflowing_document_tabs_remain_readable_and_list_every_document() {
    use craft_ui::contract::PopupKind;
    use craft_ui::tabs::{DocumentTab, DocumentTabs};
    let mut reference = Fixture::new(|ui| {
        let tabs = [DocumentTab::new(0, "Document num")];
        let _ = DocumentTabs::new("Reference", &tabs).selected(0).show(ui);
    });
    reference.root_value(DocumentTabLook::Shrinking);
    reference.room(egui::vec2(600.0, 100.0)).settle();
    let minimum = reference.by_label("Document num").expect("reference tab").rect.width();
    let mut fixture = Fixture::new(|ui| {
        let tabs: Vec<_> = (0..12).map(|i| DocumentTab::new(i, format!("Document number {i}, scanned.pdf"))).collect();
        let _ = DocumentTabs::new("Documents", &tabs).selected(0).show(ui);
    });
    fixture.root_value(DocumentTabLook::Shrinking);
    fixture.room(egui::vec2(600.0, 100.0)).settle();
    let shown: Vec<_> = (0..12).filter_map(|i| fixture.by_label(&format!("Document number {i}, scanned.pdf")).map(|node| node.rect)).collect();
    assert!(shown.len() > 1, "more than one tab remains visible: {shown:?}");
    assert!(
        shown.iter().all(|tab| tab.width() + 0.5 >= minimum),
        "tabs fit their first 12 characters and close button: {shown:?}, minimum {minimum}"
    );
    let more = fixture.by_label("More tabs").expect("overflow button");
    assert_eq!(fixture.tree().has_popup_of(more.node), Some(PopupKind::Menu), "More tabs announces that it opens a menu");
    assert_eq!(fixture.tree().expanded_of(more.node), Some(false), "More tabs starts collapsed");
    fixture.click(&more).settle();
    assert_eq!(fixture.tree().expanded_of(more.node), Some(true), "More tabs is expanded while the menu is open");
    for i in 0..12 {
        let name = format!("Document number {i}, scanned.pdf");
        let tree = fixture.tree();
        assert!(
            [Role::MENU_ITEM, Role::MENU_ITEM_CHECK_BOX, Role::MENU_ITEM_RADIO]
                .into_iter()
                .flat_map(|role| tree.with_role(role))
                .any(|key| tree.name_of(key) == Some(name.as_str())),
            "overflow menu lists {name}"
        );
    }
}

/// A document tab with a list text is listed by it and keeps its own label; one without is listed by its label.
#[trial]
fn the_overflow_list_names_a_document_by_its_list_text() {
    use craft_ui::tabs::{DocumentTab, DocumentTabs};
    let title = |i: usize| format!("Document {i} @ 100% (RGB/8)");
    let mut fixture = Fixture::new(move |ui| {
        let tabs: Vec<_> = (0..12)
            .map(|i| {
                let tab = DocumentTab::new(i, title(i));
                if i == 3 { tab } else { tab.list_label(format!("Document {i}")) }
            })
            .collect();
        let _ = DocumentTabs::new("Documents", &tabs).selected(0).show(ui);
    });
    fixture.room(egui::vec2(600.0, 100.0)).settle();
    assert!(fixture.by_label(&title(0)).is_some(), "the tab keeps its label");
    let more = fixture.by_label("More tabs").expect("overflow button");
    fixture.click(&more).settle();
    let tree = fixture.tree();
    let listed: Vec<String> = [Role::MENU_ITEM, Role::MENU_ITEM_CHECK_BOX, Role::MENU_ITEM_RADIO]
        .into_iter()
        .flat_map(|role| tree.with_role(role))
        .filter_map(|key| tree.name_of(key).map(str::to_owned))
        .collect();
    for i in 0..12 {
        let name = if i == 3 { title(i) } else { format!("Document {i}") };
        assert!(listed.contains(&name), "the list has {name}: {listed:?}");
    }
    assert_eq!(listed.len(), 12, "one entry per document: {listed:?}");
}

#[trial]
fn a_document_status_icon_precedes_the_title_and_describes_the_tab_while_present() {
    use craft_ui::primitives::IconSpec;
    use craft_ui::tabs::{DocumentTab, DocumentTabs};

    let marked = Rc::new(Cell::new(true));
    let show = Rc::clone(&marked);
    let mut fixture = Fixture::new(move |ui| {
        let mut doc = DocumentTab::new(0, "Photo").closable(false);
        let mut with_tip = DocumentTab::new(1, "Other Photo").closable(false).tooltip("Photo from Downloads");
        if show.get() {
            doc = doc.leading_icon(IconSpec::disc(), "Verified source");
            with_tip = with_tip.leading_icon(IconSpec::disc(), "Verified source");
        }
        let _ = DocumentTabs::new("Documents", &[doc, with_tip]).selected(0).show(ui);
    });
    fixture.settle();
    let leading_disc = |fixture: &mut Fixture| {
        let shapes = fixture.frame_shapes();
        let doc = fixture.by_label("Photo").expect("the tab keeps its title");
        let title = fixture.texts().iter().find(|run| run.text == "Photo").expect("the title is painted").rect;
        shapes.iter().any(|shape| {
            matches!(shape, egui::Shape::Circle(circle)
                if doc.rect.contains(circle.center) && circle.center.x + circle.radius <= title.left())
        })
    };
    assert!(leading_disc(&mut fixture), "the icon is painted inside the tab before the title");
    let doc = fixture.by_label("Photo").expect("the marked tab");
    assert_eq!(fixture.tree().description_of(doc.node), Some("Verified source"));
    let doc = fixture.by_label("Other Photo").expect("the marked tab with a tooltip");
    assert_eq!(fixture.tree().description_of(doc.node), Some("Photo from Downloads\nVerified source"));

    marked.set(false);
    fixture.settle();
    assert!(!leading_disc(&mut fixture), "the icon is gone when the status is removed");
    let doc = fixture.by_label("Photo").expect("the unmarked tab");
    assert_eq!(fixture.tree().description_of(doc.node), None);
    let doc = fixture.by_label("Other Photo").expect("the unmarked tab with a tooltip");
    assert_eq!(fixture.tree().description_of(doc.node), Some("Photo from Downloads"));
}

/// The strip's layout of the last pass stays in the context's memory, so it holds no handle to the context: a context
/// that showed document tabs is freed when the app drops it.
#[trial]
fn a_context_that_showed_document_tabs_is_freed_when_dropped() {
    use craft_ui::tabs::{DocumentTab, DocumentTabs};
    let mut frames = Frames::new();
    let mark = std::sync::Arc::new(());
    let watch = std::sync::Arc::downgrade(&mark);
    frames.ctx.data_mut(|data| data.insert_temp(egui::Id::unique("freed watch"), mark));
    let tabs = [DocumentTab::new(0_usize, "One"), DocumentTab::new(1, "Two")];
    frames.idle(3, |ui| {
        let _ = DocumentTabs::new("Documents", &tabs).selected(0).show(ui);
    });
    drop(frames);
    assert!(watch.upgrade().is_none(), "the context is freed");
}

/// The tabs' rects and the overflow button's in a 600-point room, aligned to `align`, with `count` tabs named `name`.
fn aligned_tabs(align: craft_ui::tabs::TabAlign, count: usize, name: &'static str, shown: usize) -> (Vec<(usize, Rect)>, Option<Rect>, Rect) {
    use craft_ui::tabs::{DocumentTab, DocumentTabs};
    let mut fixture = Fixture::new(move |ui| {
        let tabs: Vec<_> = (0..count).map(|i| DocumentTab::new(i, format!("{name} {i}"))).collect();
        let _ = DocumentTabs::new("Documents", &tabs).selected(shown).align(align).show(ui);
    });
    fixture.room(egui::vec2(600.0, 100.0)).settle();
    let tabs = (0..count).filter_map(|i| fixture.by_label(&format!("{name} {i}")).map(|node| (i, node.rect))).collect();
    let more = fixture.by_label("More tabs").map(|node| node.rect);
    let strip = fixture.by_label("Documents").expect("the strip").rect;
    (tabs, more, strip)
}

#[trial]
fn end_aligned_tabs_with_room_sit_against_the_strips_end() {
    use craft_ui::tabs::TabAlign;
    let (start, _, _) = aligned_tabs(TabAlign::Start, 2, "Cut", 0);
    let (end, more, strip) = aligned_tabs(TabAlign::End, 2, "Cut", 0);
    assert_eq!(end.len(), 2, "both tabs show: {end:?}");
    assert!(more.is_none(), "tabs with room show no overflow button");
    let (first, last) = (end[0].1, end[1].1);
    assert!(
        first.left() > start[0].1.left() && last.right() > start[1].1.right(),
        "end-aligned tabs sit after start-aligned ones: {end:?} {start:?}"
    );
    assert!(
        last.right() <= strip.right() + 0.5 && strip.right() - last.right() < first.left() - strip.left(),
        "the tabs lie at the strip's end: {end:?} in {strip:?}"
    );
    assert!(first.right() <= last.left() + 0.5, "the tabs keep their order and do not overlap: {end:?}");
}

#[trial]
fn end_aligned_tabs_that_overflow_keep_the_shown_tab_and_the_menu() {
    use craft_ui::tabs::TabAlign;
    let (tabs, more, strip) = aligned_tabs(TabAlign::End, 12, "Director's extended cut, reel", 11);
    let more = more.expect("the overflow button");
    assert!(tabs.len() < 12, "some tabs go to the menu: {tabs:?}");
    assert!(tabs.iter().any(|(at, _)| *at == 11), "the shown tab stays in the strip: {tabs:?}");
    assert!(tabs.iter().all(|(_, tab)| strip.contains_rect(*tab)), "every shown tab lies inside the strip: {tabs:?} in {strip:?}");
    assert!(tabs.iter().all(|(_, tab)| tab.right() <= more.left() + 0.5), "the overflow button follows the tabs: {tabs:?} {more:?}");
    assert!(more.right() <= strip.right() + 0.5, "the overflow button stays inside the strip: {more:?} {strip:?}");
}

#[trial]
fn document_tabs_leave_space_between_neighbours() {
    use craft_ui::tabs::{DocumentTab, DocumentTabs};
    let mut fixture = Fixture::new(|ui| {
        let tabs = [DocumentTab::new(1, "One"), DocumentTab::new(2, "Two")];
        let _ = DocumentTabs::new("Documents", &tabs).selected(1).show(ui);
    });
    fixture.root_value(DocumentTabLook::Shrinking);
    fixture.settle();
    let first = fixture.by_label("One").expect("first tab").rect;
    let second = fixture.by_label("Two").expect("second tab").rect;
    assert!(first.right() < second.left(), "neighbouring document tabs have a visible gap: {first:?}, {second:?}");
}

#[trial]
fn document_tabs_shrink_before_overflow() {
    let fit = TabKind::Document.fit_mode_in(DocumentTabLook::Shrinking).fit(&[100.0, 100.0, 100.0], 0, &[], 240.0, 50.0, 20.0);
    assert!(fit.overflow.is_empty(), "tabs that can shrink into the strip remain visible");
    assert!(fit.shown.iter().all(|(_, width)| *width < 100.0));
}

#[trial]
fn document_tabs_with_trailing_control_fill_their_parent_row() {
    use craft_ui::buttons::Button;
    use craft_ui::contract::{Props as _, Show as _, ShowContainer as _, Sizing};
    use craft_ui::layout_components::Row;
    use craft_ui::tabs::{DocumentTab, DocumentTabs};
    let mut fixture = Fixture::new(|ui| {
        let tabs: Vec<_> = (0..5).map(|i| DocumentTab::new(i, format!("Document number {i}, scanned.pdf"))).collect();
        Row::new().sizing(Sizing::FillWidth).show(ui, |ui, _| {
            Button::new("Home").show(ui);
            let _ = DocumentTabs::new("Documents", &tabs)
                .trailing(|ui| {
                    Button::new("Open").show(ui);
                })
                .show(ui);
            Button::new("Settings").show(ui);
        });
    });
    fixture.root_value(DocumentTabLook::Shrinking);
    fixture.room(egui::vec2(1000.0, 100.0)).settle();
    let visible = (0..5).filter(|i| fixture.by_label(&format!("Document number {i}, scanned.pdf")).is_some()).count();
    assert!(visible > 1, "the strip uses the available width: {visible} tab visible");
}

#[trial]
fn document_tabs_reserve_space_for_the_trailing_control() {
    use craft_ui::buttons::Button;
    use craft_ui::contract::Show as _;
    use craft_ui::tabs::{DocumentTab, DocumentTabs};
    let trailing_rect = Rc::new(Cell::new(Rect::NOTHING));
    let seen = trailing_rect.clone();
    let mut fixture = Fixture::new(move |ui| {
        let tabs: Vec<_> = (0..5).map(|i| DocumentTab::new(i, format!("Long document number {i}, scanned.pdf")).closable(true)).collect();
        let _ = DocumentTabs::new("Documents", &tabs)
            .selected(4)
            .trailing(|ui| {
                seen.set(Button::new("Open").show(ui).rect);
            })
            .show(ui);
    });
    fixture.root_value(DocumentTabLook::Shrinking);
    fixture.room(egui::vec2(1000.0, 100.0)).settle();
    let open = fixture.by_label("Open").unwrap_or_else(|| panic!("trailing button: {:?}", trailing_rect.get())).rect;
    for i in 0..5 {
        let tab = fixture.by_label(&format!("Long document number {i}, scanned.pdf")).expect("each tab is visible").rect;
        assert!(tab.right() <= open.left() + 0.5, "tab {i} overlaps the trailing button: {tab:?}, {open:?}");
    }
}

/// Production's Open button follows the last tab; it does not wait at the far end of the row. With tabs that overflow
/// it is still the strip's last item (the reserve trials above).
#[trial]
fn the_trailing_control_follows_the_last_tab_when_they_fit() {
    use craft_ui::buttons::Button;
    use craft_ui::contract::Show as _;
    use craft_ui::tabs::{DocumentTab, DocumentTabs};
    let mut fixture = Fixture::new(|ui| {
        let tabs: Vec<_> = (0..2).map(|i| DocumentTab::new(i, format!("Doc {i}.pdf")).closable(true)).collect();
        let _ = DocumentTabs::new("Documents", &tabs)
            .selected(1)
            .trailing(|ui| {
                Button::new("Open").show(ui);
            })
            .show(ui);
    });
    fixture.root_value(DocumentTabLook::Shrinking);
    fixture.room(egui::vec2(1000.0, 100.0)).settle();
    let open = fixture.by_label("Open").expect("trailing button").rect;
    let last = fixture.by_label("Doc 1.pdf").expect("last tab").rect;
    assert!(open.left() >= last.right() - 0.5, "the button is not over the tab: {open:?}, {last:?}");
    assert!(open.left() - last.right() < 80.0, "the button sits by the last tab, not at the row's end: {open:?}, {last:?}");
}

#[trial]
fn nested_document_tabs_reserve_space_for_the_trailing_control() {
    use craft_ui::buttons::Button;
    use craft_ui::contract::{Props as _, Show as _, ShowContainer as _, Sizing};
    use craft_ui::layout_components::Row;
    use craft_ui::tabs::{DocumentTab, DocumentTabs};
    let mut fixture = Fixture::new(|ui| {
        let tabs: Vec<_> = (0..5).map(|i| DocumentTab::new(i, format!("Long document number {i}, scanned.pdf")).closable(true)).collect();
        Row::new().sizing(Sizing::FillWidth).show(ui, |ui, _| {
            Button::new("Home").show(ui);
            let _ = DocumentTabs::new("Documents", &tabs)
                .selected(4)
                .trailing(|ui| {
                    Button::new("Open").show(ui);
                })
                .show(ui);
            Button::new("Settings").show(ui);
        });
    });
    fixture.root_value(DocumentTabLook::Shrinking);
    fixture.room(egui::vec2(1000.0, 100.0)).settle();
    let open = fixture.by_label("Open").expect("trailing button").rect;
    for i in 0..5 {
        let tab = fixture.by_label(&format!("Long document number {i}, scanned.pdf")).expect("each tab is visible").rect;
        assert!(tab.right() <= open.left() + 0.5, "tab {i} overlaps the trailing button: {tab:?}, {open:?}");
    }
}

/// An arrow moves the focus to the next tab without showing it; Enter shows it.
#[trial]
fn an_arrow_moves_the_focus_and_enter_shows_the_tab() {
    let shown = Rc::new(Cell::new(0_usize));
    let picked = Rc::new(RefCell::new(Vec::new()));
    let (now, seen) = (shown.clone(), picked.clone());
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key);
        let out = TabStrip::new("Documents").shown(now.get()).show_items(ui, &source, &mut |key, _| Tab::new(TITLES[*key]));
        for event in &out.response.events {
            if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
                && let Some(key) = keys.last()
            {
                seen.borrow_mut().push(*key);
                now.set(*key);
            }
        }
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.idle(2);
    fixture.key(Key::ArrowRight, Modifiers::NONE);
    fixture.idle(2);
    assert_eq!((shown.get(), picked.borrow().clone()), (0, Vec::new()), "the arrow shows no other tab");
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.idle(2);
    assert_eq!(shown.get(), 1, "Enter shows the focused tab");
}

/// An AccessKit Focus on a tab moves the focus lead to that tab without picking it, and an AccessKit Click on a tab
/// picks that tab.
#[trial]
fn an_access_focus_moves_the_lead_and_click_picks_a_tab() {
    let shown = Rc::new(Cell::new(0_usize));
    let now = shown.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key);
        let out = TabStrip::new("Documents").shown(now.get()).show_items(ui, &source, &mut |key, _| Tab::new(TITLES[*key]));
        for event in &out.response.events {
            if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
                && let Some(key) = keys.last()
            {
                now.set(*key);
            }
        }
    });
    fixture.settle();
    let two = fixture.by_label("Two").expect("second tab");
    fixture.access(AccessActionKind::Focus, &two).settle();
    assert_eq!(shown.get(), 0, "AccessKit Focus moves the lead without picking the tab");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(shown.get(), 1, "Enter after AccessKit Focus shows the focused tab");
    let three = fixture.by_label("Three").expect("third tab");
    fixture.access(AccessActionKind::Click, &three).settle();
    assert_eq!(shown.get(), 2, "AccessKit Click picks the clicked tab");
}

/// The rects of the focus rings in `shapes`: rect strokes and closed outlines at least two points wide.
fn rings(shapes: &[egui::Shape]) -> Vec<Rect> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(rect) if rect.stroke.width >= 2.0 => Some(rect.rect),
            egui::Shape::Path(path) if path.closed && path.stroke.width >= 2.0 => Some(Rect::from_points(&path.points)),
            _ => None,
        })
        .collect()
}

/// Whether a ring in `rings` goes around `target` and no other tab: it holds the target and is not much wider.
fn ringed(rings: &[Rect], target: Rect) -> bool {
    rings.iter().any(|ring| ring.expand(1.0).contains_rect(target) && ring.width() < target.width() * 1.5)
}

/// Tab to a strip rings its lead tab, not the whole strip, whether or not a press on a tab takes the focus; an arrow
/// moves the ring with the lead and leaves the shown tab as it is.
#[trial]
fn the_focused_strip_rings_its_lead_tab() {
    for keeps in [false, true] {
        let mut fixture = Fixture::new(move |ui| {
            let keys = [0_usize, 1, 2];
            let source = keyed(&keys, |key: &usize| *key);
            let strip = TabStrip::new("Documents").shown(0);
            let strip = if keeps { strip.keeps_focus() } else { strip };
            let _ = strip.show_items(ui, &source, &mut |key, _| Tab::new(TITLES[*key]));
        });
        fixture.settle();
        let rect = |fixture: &Fixture, label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("the tab {label}")).rect;
        let (one, two) = (rect(&fixture, "One"), rect(&fixture, "Two"));
        let strip = fixture.by_role(Role::TAB_LIST).first().map(|node| node.rect).expect("the strip's node");
        assert!(rings(&fixture.frame_shapes()).is_empty(), "no ring before the keyboard reaches the strip (keeps_focus {keeps})");
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        let shown = rings(&fixture.frame_shapes());
        assert!(ringed(&shown, one), "Tab rings the lead tab (keeps_focus {keeps}): {shown:?}, tab {one:?}");
        assert!(!ringed(&shown, two), "the other tabs are not ringed (keeps_focus {keeps}): {shown:?}");
        assert!(!shown.iter().any(|ring| ring.expand(1.0).contains_rect(strip)), "no ring goes around the strip (keeps_focus {keeps}): {shown:?}");
        fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
        let moved = rings(&fixture.frame_shapes());
        assert!(ringed(&moved, two) && !ringed(&moved, one), "the ring follows the lead (keeps_focus {keeps}): {moved:?}");
    }
}

/// `TextTabLook::Accent` set around one strip of text tabs (`with_env`, as an app scopes it to some strips): the shown
/// tab's label paints wider than in a plain strip (the semibold type), the other labels as in a plain strip, and
/// showing another tab moves no tab (each measures at the semibold type).
#[trial]
fn a_semibold_shown_text_tab_is_the_only_wider_label_and_moves_no_tab() {
    use craft_ui::tabs::TextTabLook;
    let painted = |look: TextTabLook, shown: usize| {
        let mut fixture = Fixture::new(move |ui| {
            craft_ui::runtime::env::with_env(
                ui,
                |overrides| {
                    overrides.values.set(look);
                },
                |ui| {
                    let keys = [0_usize, 1, 2];
                    let source = keyed(&keys, |key: &usize| *key);
                    let strip = TabStrip::new("Views").kind(TabKind::Text).shown(shown);
                    let _ = strip.show_items(ui, &source, &mut |key, _| Tab::new(TITLES[*key]));
                },
            );
        });
        // Loaded as an app loads them, so the semibold family exists and a semibold run paints wider.
        craft_ui::fonts::load(fixture.ctx(), craft_ui::fonts::deflated_default_definitions());
        fixture.room(egui::vec2(600.0, 100.0)).settle();
        let width = |title: &str| fixture.texts().iter().find(|run| run.text == title).map_or(f32::NAN, |run| run.rect.width());
        let tabs: Vec<Rect> = TITLES.iter().filter_map(|title| fixture.by_label(title)).map(|tab| tab.rect).collect();
        (width(TITLES[0]), width(TITLES[1]), tabs)
    };
    let (regular_shown, regular_idle, _) = painted(TextTabLook::Plain, 0);
    // Both semibold looks: the accent one and the strong one, which differ only in the underline's colour.
    for look in [TextTabLook::Accent, TextTabLook::Strong] {
        let (strong_shown, strong_idle, tabs) = painted(look, 0);
        assert!(strong_shown > regular_shown + 0.1, "the shown label is semibold ({look:?}): {strong_shown} vs {regular_shown}");
        assert!((strong_idle - regular_idle).abs() < 0.01, "a label not shown keeps the regular type ({look:?}): {strong_idle} vs {regular_idle}");
        let (_, _, moved) = painted(look, 1);
        assert_eq!(tabs.len(), 3, "the three tabs show");
        for (before, after) in tabs.iter().zip(&moved) {
            assert!(
                (before.left() - after.left()).abs() < 0.5 && (before.width() - after.width()).abs() < 0.5,
                "showing a tab moves none ({look:?}): {before:?} vs {after:?}"
            );
        }
    }
}

/// `TabSpacing::Wide` on a strip of text tabs: each label stands further from the next than in a standard strip, and
/// the labels keep their widths.
#[trial]
fn a_wide_text_strip_stands_its_labels_further_apart() {
    use craft_ui::tabs::TabSpacing;
    let painted = |spacing: TabSpacing| {
        let mut fixture = Fixture::new(move |ui| {
            let keys = [0_usize, 1, 2];
            let source = keyed(&keys, |key: &usize| *key);
            let strip = TabStrip::new("Views").kind(TabKind::Text).spacing(spacing).shown(0);
            let _ = strip.show_items(ui, &source, &mut |key, _| Tab::new(TITLES[*key]));
        });
        fixture.room(egui::vec2(600.0, 100.0)).settle();
        let run = |title: &str| fixture.texts().iter().find(|run| run.text == title).map(|run| run.rect).expect("the label");
        (run(TITLES[0]), run(TITLES[1]))
    };
    let (standard_first, standard_next) = painted(TabSpacing::Standard);
    let (wide_first, wide_next) = painted(TabSpacing::Wide);
    let gap = |first: egui::Rect, next: egui::Rect| next.left() - first.right();
    assert!(
        gap(wide_first, wide_next) > gap(standard_first, standard_next) + 1.0,
        "a wide strip stands its labels further apart: {} vs {}",
        gap(wide_first, wide_next),
        gap(standard_first, standard_next)
    );
    assert!((wide_first.width() - standard_first.width()).abs() < 0.5, "the label keeps its width");
}

/// `TabWidth::Even` on a strip of text tabs of unequal labels: the tabs are equally wide, each label stands in the
/// middle of its tab, and the first tab is set in from the strip's start where a natural strip's is not.
#[trial]
fn an_even_text_strip_gives_its_tabs_one_width_with_centred_labels() {
    use craft_ui::tabs::TabWidth;
    let painted = |width: TabWidth| {
        let mut fixture = Fixture::new(move |ui| {
            let keys = [0_usize, 2];
            let source = keyed(&keys, |key: &usize| *key);
            let strip = TabStrip::new("Views").kind(TabKind::Text).width(width).shown(0);
            let _ = strip.show_items(ui, &source, &mut |key, _| Tab::new(TITLES[*key]));
        });
        fixture.room(egui::vec2(600.0, 100.0)).settle();
        let mut tabs: Vec<egui::Rect> = fixture.by_role(Role::TAB).iter().map(|tab| tab.rect).collect();
        tabs.sort_by(|a, b| a.left().total_cmp(&b.left()));
        let strip = fixture.by_role(Role::TAB_LIST).first().map(|node| node.rect).expect("the strip's node");
        let run = |title: &str| fixture.texts().iter().find(|run| run.text == title).map(|run| run.rect).expect("the label");
        (strip, tabs, run(TITLES[0]), run(TITLES[2]))
    };
    let (_, natural_tabs, natural_short, natural_long) = painted(TabWidth::Natural);
    assert!(natural_long.width() > natural_short.width() + 1.0, "the labels differ in width");
    let (strip, tabs, short, long) = painted(TabWidth::Even);
    let [first, second] = tabs[..] else { panic!("two tabs: {tabs:?}") };
    assert!((first.width() - second.width()).abs() < 0.5, "the tabs are equally wide: {first:?} vs {second:?}");
    for (tab, label) in [(first, short), (second, long)] {
        assert!((tab.center().x - label.center().x).abs() < 1.0, "the label stands in the middle of its tab: {tab:?} {label:?}");
    }
    assert!(
        first.left() > strip.left() + 1.0 && first.left() > natural_tabs[0].left() + 1.0,
        "the first tab is set in from the strip's start: {first:?} in {strip:?}"
    );
}

/// An even strip in a host sized from its content (journey 10's editor window) asks for every tab at the widest tab's
/// width with the gaps between them, so all its pages show and none goes to the overflow menu (L-216).
#[trial]
fn an_even_strip_in_a_content_sized_host_shows_every_tab() {
    use craft_ui::contract::{Props as _, ShowContainer as _, Sizing};
    use craft_ui::layout_components::Row;
    use craft_ui::tabs::TabWidth;
    const PAGES: [&str; 5] = ["General", "Audio", "Recording and monitoring", "Files", "Keys"];
    let mut fixture = Fixture::new(|ui| {
        Row::new().sizing(Sizing::Content).show(ui, |ui, _| {
            let keys = [0_usize, 1, 2, 3, 4];
            let source = keyed(&keys, |key: &usize| *key);
            let strip = TabStrip::new("Pages").kind(TabKind::Text).width(TabWidth::Even).shown(0);
            let _ = strip.show_items(ui, &source, &mut |key, _| Tab::new(PAGES[*key]));
        });
    });
    fixture.room(egui::vec2(1200.0, 100.0)).settle();
    let strip = fixture.by_role(Role::TAB_LIST).first().map(|node| node.rect).expect("the strip's node");
    assert!(strip.width() < 1200.0 - 1.0, "the host takes its width from the strip, not the room: {strip:?}");
    assert!(fixture.by_label("More tabs").is_none(), "no tab goes to the overflow menu");
    for page in PAGES {
        let tab = fixture.by_label(page).unwrap_or_else(|| panic!("the tab {page:?} shows")).rect;
        assert!(strip.expand(0.5).contains_rect(tab), "the tab {page:?} lies whole inside the strip: {tab:?} in {strip:?}");
    }
}

/// A focused strip whose lead tab the overflow menu holds rings the strip, so the focus still shows.
#[trial]
fn a_focused_strip_whose_lead_tab_is_hidden_rings_the_strip() {
    let mut fixture = Fixture::new(|ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key);
        let _ = TabStrip::new("Documents").shown(0).show_items(ui, &source, &mut |key, _| Tab::new(TITLES[*key]));
    });
    fixture.room(egui::vec2(600.0, 100.0)).settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    let three = fixture.by_label("Three").expect("the tab Three").rect;
    assert!(ringed(&rings(&fixture.frame_shapes()), three), "the lead tab is ringed while it is shown");
    fixture.room(egui::vec2(120.0, 100.0)).settle();
    let strip = fixture.by_role(Role::TAB_LIST).first().map(|node| node.rect).expect("the strip's node");
    assert!(
        fixture.by_label("More tabs").is_some() && fixture.by_label("Three").is_none_or(|node| !strip.contains_rect(node.rect)),
        "the narrow strip sends the lead tab to the overflow menu"
    );
    let shown = rings(&fixture.frame_shapes());
    assert!(
        shown.iter().any(|ring| ring.expand(1.0).contains_rect(strip)),
        "the strip is ringed while its lead is hidden: {shown:?}, strip {strip:?}"
    );
}

/// A click on a tab's close button closes the tab, and the close button is a node under its tab's node that an
/// AccessKit Click closes.
#[trial]
fn the_close_button_and_its_node_close_a_tab() {
    let closed = Rc::new(RefCell::new(Vec::new()));
    let seen = closed.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key);
        let out = TabStrip::new("Documents").shown(0).show_items(ui, &source, &mut |key, _| Tab::new(TITLES[*key]));
        seen.borrow_mut().extend(out.closed);
    });
    fixture.settle();
    let tab = fixture.by_label("Two").expect("the tab's node");
    let close = fixture.by_label("Close Two").expect("the close button's node");
    assert_eq!(fixture.tree().parent_of_key(close.node), Some(tab.node), "the close button's node is under its tab's");
    fixture.click(&close);
    assert_eq!(closed.borrow().clone(), vec![1], "the close button closes its tab");
    let first = fixture.by_label("Close One").expect("the close button's node");
    fixture.access(AccessActionKind::Click, &first).idle(1);
    assert_eq!(closed.borrow().clone(), vec![1, 0], "an AccessKit Click on the close node closes its tab");
}

/// Scrolling the strip exposes hidden tabs while its selection and the collection's source order stay put.
#[trial]
fn vertical_and_horizontal_wheels_browse_overflow_without_selecting_a_document() {
    use craft_ui::testing::pointer;
    let visible = Rc::new(RefCell::new(Vec::new()));
    let seen = visible.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<usize> = (0..20).collect();
        let source = keyed(&keys, |key: &usize| *key);
        let id = ui.scope_id().with("tab viewport");
        let out = TabStrip::new("Documents")
            .shown(0)
            .wheel_browse(id)
            .show_items(ui, &source, &mut |key, _| Tab::new(format!("Document number {key}.pdf")));
        assert!(!out.response.events.iter().any(|e| matches!(e, CollectionEvent::Selection { .. } | CollectionEvent::Activate(_))));
        *seen.borrow_mut() = out.tab_rects.iter().map(|(key, _)| *key).collect();
    });
    fixture.root_value(DocumentTabLook::Shrinking);
    fixture.room(egui::vec2(520.0, 100.0)).settle();
    let before = visible.borrow().clone();
    assert!(before.len() > 1 && before.len() < 20);
    assert_eq!(before[0], 0);
    let at = fixture.by_label("Document number 0.pdf").unwrap().center();
    fixture.frame(vec![pointer::moved(at)]).idle(1);
    fixture.frame(vec![pointer::wheel_lines(-1.0)]).idle(2);
    assert_eq!(visible.borrow()[0], 1);
    let mut horizontal = pointer::wheel_lines(1.0);
    if let egui::Event::MouseWheel { delta, .. } = &mut horizontal {
        *delta = egui::vec2(1.0, 0.0);
    }
    fixture.frame(vec![horizontal]).idle(2);
    assert_eq!(*visible.borrow(), before);
}

/// With just one slot, the active last tab is the initial visible anchor and browsing can reach index zero.
#[trial]
fn a_backward_wheel_from_the_only_visible_last_tab_reaches_the_first() {
    use craft_ui::testing::pointer;
    let visible = Rc::new(RefCell::new(Vec::new()));
    let seen = visible.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key);
        let id = ui.scope_id().with("narrow tab viewport");
        let out = TabStrip::new("Documents")
            .shown(2)
            .wheel_browse(id)
            .show_items(ui, &source, &mut |key, _| Tab::new(format!("Office document number {key}.pdf")));
        assert!(!out.response.events.iter().any(|e| matches!(e, CollectionEvent::Selection { .. })));
        *seen.borrow_mut() = out.tab_rects.iter().map(|(key, _)| *key).collect();
    });
    fixture.root_value(DocumentTabLook::Shrinking);
    fixture.room(egui::vec2(125.0, 100.0)).settle();
    assert_eq!(visible.borrow().as_slice(), &[2]);
    let at = fixture.by_label("Office document number 2.pdf").unwrap().center();
    fixture.frame(vec![pointer::moved(at)]).idle(1);
    for expected in [1, 0, 0] {
        fixture.frame(vec![pointer::wheel_lines(1.0)]).idle(2);
        assert_eq!(visible.borrow().as_slice(), &[expected]);
    }
    fixture.frame(vec![pointer::wheel_lines(-1.0)]).idle(2);
    assert_eq!(visible.borrow().as_slice(), &[1]);
}

/// A tab is a member of the strip's run, reported as a sub-node of the strip's node: that node offers the context menu,
/// and AccessKit's `ShowContextMenu` on it asks for the menu of that tab, not of the shown one.
#[trial]
fn a_tabs_node_offers_its_context_menu() {
    use craft_ui::testing::access::Declared;
    let menus = Rc::new(RefCell::new(Vec::new()));
    let seen = menus.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key);
        let out = TabStrip::new("Documents").shown(0).show_items(ui, &source, &mut |key, _| Tab::new(TITLES[*key]));
        seen.borrow_mut().extend(out.menu.map(|request| request.key));
    });
    fixture.settle();
    let tab = fixture.by_label("Two").expect("the tab's node");
    assert!(fixture.tree().declares_key(tab.node, Declared::ContextMenu), "the tab's node offers its context menu");
    fixture.access(AccessActionKind::ShowContextMenu, &tab).idle(1);
    assert_eq!(menus.borrow().clone(), vec![1], "the request is for the tab it names");
}

/// A strip of the three titles showing tab 0 that applies its selection changes, with or without `wheel_selects`;
/// returns the fixture and the tab it shows.
fn wheel_rig(wheel_selects: bool) -> (Fixture, Rc<Cell<usize>>) {
    let shown = Rc::new(Cell::new(0_usize));
    let now = shown.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key);
        let strip = TabStrip::new("Documents").shown(now.get());
        let strip = if wheel_selects { strip.wheel_selects() } else { strip };
        let out = strip.show_items(ui, &source, &mut |key, _| Tab::new(TITLES[*key]));
        for event in &out.response.events {
            if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
                && let Some(key) = keys.last()
            {
                now.set(*key);
            }
        }
    });
    fixture.settle();
    (fixture, shown)
}

/// With `wheel_selects`, a wheel notch down over the strip shows the next tab and a notch up the previous one; without
/// it the wheel shows no other tab.
#[trial]
fn the_wheel_steps_the_shown_tab_only_where_the_strip_asks_for_it() {
    use craft_ui::testing::pointer;
    for wheel_selects in [true, false] {
        let (mut fixture, shown) = wheel_rig(wheel_selects);
        let over = fixture.by_label("Two").expect("the tab's node").center();
        fixture.frame(vec![pointer::moved(over)]).idle(1);
        fixture.frame(vec![pointer::wheel_lines(-1.0)]).idle(2);
        assert_eq!(shown.get(), usize::from(wheel_selects), "a notch down, wheel_selects {wheel_selects}");
        if wheel_selects {
            fixture.frame(vec![pointer::wheel_lines(1.0)]).idle(2);
            assert_eq!(shown.get(), 0, "a notch up shows the previous tab");
        }
    }
}

/// A notch of wheel scroll that arrives in four quarter-notch passes shows one tab step, as a whole notch in one pass
/// does: a trackpad's small deltas add up instead of being dropped.
#[trial]
fn small_wheel_deltas_add_up_to_one_tab_step() {
    use craft_ui::testing::pointer;
    for parts in [4_u32, 1] {
        let (mut fixture, shown) = wheel_rig(true);
        let over = fixture.by_label("Two").expect("the tab's node").center();
        fixture.frame(vec![pointer::moved(over)]).idle(1);
        for _ in 0..parts {
            fixture.frame(vec![pointer::wheel_lines(-1.0 / parts as f32)]).idle(2);
        }
        assert_eq!(shown.get(), 1, "a notch in {parts} passes shows exactly the next tab");
    }
}

/// A double click on the empty room after the last document tab asks for a new document; a double click on a tab
/// activates it and asks for none.
#[trial]
fn a_double_click_on_the_empty_strip_asks_for_a_new_document() {
    use craft_ui::tabs::{DocumentTab, DocumentTabs, DocumentTabsEvent};
    let seen = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let tabs = [DocumentTab::new(0_usize, "One"), DocumentTab::new(1, "Two")];
        let out = DocumentTabs::new("Documents", &tabs).selected(0).show(ui);
        held.borrow_mut().extend(out.events);
    });
    fixture.room(egui::Vec2::new(640.0, 120.0)).settle();
    let last = fixture.by_label("Two").expect("the tab's node").rect;
    let empty = egui::Pos2::new(last.right() + 60.0, last.center().y);
    fixture.click_at(empty).click_at(empty).settle();
    assert!(seen.borrow().contains(&DocumentTabsEvent::EmptyDoubleClick), "{:?}", seen.borrow());
    seen.borrow_mut().clear();
    fixture.advance(1.0).idle(1);
    fixture.click_at(last.center()).click_at(last.center()).settle();
    let seen = seen.borrow();
    assert!(seen.contains(&DocumentTabsEvent::Activated(1)), "{seen:?}");
    assert!(!seen.contains(&DocumentTabsEvent::EmptyDoubleClick), "{seen:?}");
}

/// A component with one part that fills it and takes drags but no clicks.
#[derive(craft_ui::contract::Component)]
#[component(unregistered)]
struct DragOnlyCover {
    #[common]
    common: craft_ui::contract::Common,
}

impl craft_ui::contract::Component for DragOnlyCover {
    const ROLE: Role = Role::GROUP;
    type Style = craft_ui_test_kit::contract::PlainStyle;
    type Output = egui::Response;

    fn style(_: &craft_ui::style::StyleCx<'_>, _: DragOnlyCoverStyleKey) -> Self::Style {
        Self::Style::default()
    }

    fn sense(&self) -> craft_behavior::Sense {
        craft_behavior::Sense::empty()
    }

    fn parts(&mut self, rect: Rect, cx: &mut craft_ui::contract::PartsCx<'_, Self>) {
        cx.part(craft_behavior::PartKey::new("handle"), rect).sense(craft_behavior::Sense::DRAG).exact_hit().pointer_only("a test drag handle");
    }

    fn finish(self, cx: craft_ui::contract::Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

/// A part that only drags and lies over the strip's empty room leaves the strip the click of a press on it. Such a press
/// and one in the room beside the part are no double click of the room and ask for no new document.
#[trial]
fn a_drag_only_part_cannot_start_a_double_click_in_the_empty_strip() {
    use craft_ui::contract::Show as _;
    use craft_ui::tabs::{DocumentTab, DocumentTabs, DocumentTabsEvent};

    let seen = Rc::new(RefCell::new(Vec::new()));
    let events = Rc::clone(&seen);
    let edge = Rc::new(Cell::new(Pos2::ZERO));
    let cover_edge = Rc::clone(&edge);
    let mut fixture = Fixture::new(move |ui| {
        let tabs = [DocumentTab::new(0_usize, "One")];
        let out = DocumentTabs::new("Documents", &tabs).selected(0).show(ui);
        let at = out.response.rect.center();
        cover_edge.set(at);
        let cover = Rect::from_min_size(at - egui::vec2(0.0, 10.0), egui::vec2(60.0, 20.0));
        DragOnlyCover { common: craft_ui::contract::Common::new() }.show_at(ui, cover);
        events.borrow_mut().extend(out.events);
    });
    fixture.room(egui::vec2(640.0, 120.0)).settle();
    let at = edge.get();
    let (covered, beside) = (at + egui::Vec2::X, at - egui::Vec2::X);
    let tab = fixture.by_label("One").expect("the tab is visible").rect;
    assert!(beside.x > tab.right(), "the handle overlaps empty room");
    fixture.click_at(covered).click_at(beside).settle();
    assert!(!seen.borrow().contains(&DocumentTabsEvent::EmptyDoubleClick), "the press on the handle does not start a double click");
    fixture.advance(1.0).idle(1).click_at(beside).click_at(beside).settle();
    assert!(seen.borrow().contains(&DocumentTabsEvent::EmptyDoubleClick), "the space beside the handle takes a double click");
}

/// The second press of a double click on the last document tab's close button goes down in the empty room that the
/// closed tab leaves. It is no double click of that room and asks for no new document.
#[trial]
fn a_double_click_on_the_last_tabs_close_button_asks_for_no_new_document() {
    use craft_ui::tabs::{DocumentTab, DocumentTabs, DocumentTabsEvent};
    let seen = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut names = vec!["One", "Two"];
    let mut fixture = Fixture::new(move |ui| {
        let tabs: Vec<_> = names.iter().map(|name| DocumentTab::new(*name, *name)).collect();
        let out = DocumentTabs::new("Documents", &tabs).selected("One").show(ui);
        names.retain(|name| !out.events.contains(&DocumentTabsEvent::CloseRequested(*name)));
        held.borrow_mut().extend(out.events);
    });
    fixture.room(egui::Vec2::new(640.0, 120.0)).settle();
    let close = fixture.by_label("Close Two").expect("the last tab's close button").center();
    fixture.click_at(close).click_at(close).settle();
    assert!(seen.borrow().contains(&DocumentTabsEvent::CloseRequested("Two")), "the first click closes the tab: {:?}", seen.borrow());
    assert!(!seen.borrow().contains(&DocumentTabsEvent::EmptyDoubleClick), "the second press is no double click: {:?}", seen.borrow());
    fixture.advance(1.0).idle(1);
    fixture.click_at(close).click_at(close).settle();
    assert!(seen.borrow().contains(&DocumentTabsEvent::EmptyDoubleClick), "the closed tab leaves empty room there: {:?}", seen.borrow());
}

#[trial]
fn document_tabs_classify_an_empty_context_release_before_a_later_move() {
    use craft_ui::tabs::{DocumentTab, DocumentTabs};
    let seen = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let tabs = [DocumentTab::new(0_usize, "First"), DocumentTab::new(1, "Second")];
        let out = DocumentTabs::new("Documents", &tabs)
            .selected(0)
            .trailing(|ui| {
                use craft_ui::contract::Show as _;
                let _ = craft_ui::buttons::Button::new("New File").show(ui);
            })
            .show(ui);
        if let Some(at) = out.empty_context_release {
            held.borrow_mut().push(at);
        }
    });
    fixture.room(egui::Vec2::new(640.0, 120.0)).settle();
    let last = fixture.by_label("Second").expect("the tab's node").rect;
    let tab = last.center();
    let control = fixture.by_label("New File").expect("the trailing action was drawn").rect;
    let empty = Pos2::new(control.right() + 60.0, tab.y);

    fixture.frame(vec![moved(empty), secondary(empty, true)]);
    fixture.frame(vec![secondary(empty, false), moved(tab)]);
    assert_eq!(*seen.borrow(), [empty], "the release beside a tab opens at its recorded point");
    seen.borrow_mut().clear();

    fixture.frame(vec![moved(tab), secondary(tab, true)]);
    fixture.frame(vec![secondary(tab, false), moved(empty)]);
    assert!(seen.borrow().is_empty(), "a release over a tab never opens the empty-strip menu");

    fixture.frame(vec![moved(empty), secondary(empty, true)]);
    fixture.frame(vec![press(empty)]);
    fixture.frame(vec![secondary(empty, false), release(empty)]);
    assert_eq!(*seen.borrow(), [empty], "a later primary release must not hide the secondary release");
    seen.borrow_mut().clear();

    let button = control.center();
    fixture.frame(vec![moved(button), secondary(button, true)]);
    fixture.frame(vec![secondary(button, false), moved(empty)]);
    assert!(seen.borrow().is_empty(), "a release over the trailing control never opens the empty-strip menu");
}

/// A tab that shows the name alone gives its whole title as its tooltip, also when the strip cuts its name.
#[trial]
fn a_document_tab_shows_its_own_tooltip() {
    use craft_ui::contract::tooltip::DELAY;
    use craft_ui::tabs::{DocumentTab, DocumentTabs};
    const WHOLE: &str = "Poster.vc @ 50% (CMYK/Preview)";
    for width in [640.0, 60.0] {
        let mut fixture = Fixture::new(|ui| {
            let tabs = [DocumentTab::new(0_usize, "Poster.vc").tooltip(WHOLE)];
            let _ = DocumentTabs::new("Documents", &tabs).show(ui);
        });
        fixture.room(egui::Vec2::new(width, 120.0)).settle();
        let tab = tab_rect(fixture.tree(), "Poster.vc");
        // Cut means the name is not painted whole: elided to an ellipsis, or, below its least letters, not painted.
        let cut = !fixture.texts().iter().any(|run| run.text == "Poster.vc" && !run.elided);
        assert_eq!(cut, width < 100.0, "the strip cuts the name at {width} pt only");
        fixture.frame(vec![moved(tab.center())]).advance(DELAY).settle();
        let texts: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).collect();
        assert!(texts.iter().any(|text| text == WHOLE), "the whole title shows over the tab at {width} pt: {texts:?}");
        assert!(!fixture.texts().iter().any(|run| run.text == "Poster.vc" && !run.elided && cut), "and not the name alone: {texts:?}");
    }
}

/// A tab whose tooltip is its own title shows the title once, also when the strip cuts it, and publishes no description
/// that repeats its name, also while it is modified.
#[trial]
fn a_document_tabs_tooltip_that_is_its_title_shows_once() {
    use craft_ui::contract::tooltip::DELAY;
    use craft_ui::tabs::{DocumentTab, DocumentTabs};
    const TITLE: &str = "Poster.vc @ 50% (CMYK/Preview)";
    for width in [640.0, 100.0] {
        let mut fixture = Fixture::new(|ui| {
            let tabs = [DocumentTab::new(0_usize, TITLE).tooltip(TITLE).modified(true)];
            let _ = DocumentTabs::new("Documents", &tabs).show(ui);
        });
        fixture.room(egui::Vec2::new(width, 120.0)).settle();
        let whole = |fixture: &Fixture| fixture.texts().iter().filter(|run| run.text == TITLE && !run.elided).count();
        let resting = whole(&fixture);
        assert_eq!(resting == 0, width < 200.0, "the strip cuts the title at {width} pt only");
        let tab = fixture.by_role(Role::TAB).first().cloned().expect("the tab");
        assert_eq!(fixture.tree().description_of(tab.node), None, "the title is not described again at {width} pt");
        fixture.frame(vec![moved(tab.rect.center())]).advance(DELAY).settle();
        let texts: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).collect();
        assert_eq!(whole(&fixture), resting + 1, "the tooltip shows the title at {width} pt: {texts:?}");
        assert!(!texts.iter().any(|text| text.matches(TITLE).count() > 1), "and shows it once: {texts:?}");
    }
}

/// A modified document tab with a name part shows the `*` right after the name, inside its text, and takes the mark's
/// room once, as the same tab whose `*` follows the whole label does.
#[trial]
fn a_modified_tab_shows_its_mark_after_the_name_part() {
    use craft_ui::tabs::{DocumentTab, DocumentTabs};
    const NAME: &str = "Untitled-1";
    const LABEL: &str = "Untitled-1 @ 93.5 % (RGB/Preview)";
    let shown = |name_len: Option<usize>| {
        let mut fixture = Fixture::new(move |ui| {
            let mut tab = DocumentTab::new(0_usize, LABEL).modified(true);
            if let Some(len) = name_len {
                tab = tab.name_len(len);
            }
            let _ = DocumentTabs::new("Documents", &[tab]).show(ui);
        });
        fixture.room(egui::Vec2::new(640.0, 120.0)).settle();
        let texts: Vec<(String, Rect)> = fixture.texts().iter().map(|run| (run.text.clone(), run.rect)).collect();
        (texts, tab_rects(fixture.tree(), &format!("{LABEL}, modified")).first().copied())
    };
    let (named, named_tab) = shown(Some(NAME.len()));
    let (whole, whole_tab) = shown(None);
    assert!(named.iter().any(|(text, _)| text == "Untitled-1* @ 93.5 % (RGB/Preview)"), "the mark follows the name: {named:?}");
    assert!(!named.iter().any(|(text, _)| text == "*"), "and is not drawn again after the label: {named:?}");
    let star = whole.iter().find(|(text, _)| text == "*").map(|(_, rect)| *rect).expect("without a name part the mark follows the label");
    assert!(whole.iter().any(|(text, _)| text == LABEL), "and the label is drawn whole: {whole:?}");
    let (named_tab, whole_tab) = (named_tab.expect("the named tab's node"), whole_tab.expect("the whole tab's node"));
    let apart = (named_tab.width() - whole_tab.width()).abs();
    assert!(apart < star.width() / 2.0, "the mark takes its room once: {named_tab:?} against {whole_tab:?}, the mark {star:?}");
}

/// A document tab with the spaced mark sets its `*` off from the title by a space, as `Title (RGB/8) *`, and takes the
/// space's room; an unmodified tab shows no mark and no trailing space, and a tab without the option keeps `Title*`.
#[trial]
fn a_spaced_mark_sits_one_space_after_the_title() {
    use craft_ui::tabs::{DocumentTab, DocumentTabs};
    const LABEL: &str = "Hello.psd @ 100% (Hello, RGB/8)";
    let shown = |modified: bool, spaced: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let tabs = [DocumentTab::new(0_usize, LABEL).modified(modified).spaced_mark(spaced)];
            let _ = DocumentTabs::new("Documents", &tabs).show(ui);
        });
        fixture.room(egui::Vec2::new(640.0, 120.0)).settle();
        let label = fixture.texts().iter().find(|run| run.text == LABEL).map(|run| run.rect).expect("the title is drawn whole");
        let mark = fixture.texts().iter().find(|run| run.text.contains('*')).map(|run| (run.text.clone(), run.rect));
        let tab = fixture.by_role(Role::TAB).first().map(|tab| tab.rect).expect("the tab");
        (label, mark, tab)
    };
    let (_, spaced_mark, spaced_tab) = shown(true, true);
    let (_, tight_mark, tight_tab) = shown(true, false);
    let (spaced_mark, tight_mark) = (spaced_mark.expect("the spaced mark is drawn"), tight_mark.expect("the plain mark is drawn"));
    let before_star = |text: &str| text.split('*').next().map(str::to_owned).unwrap_or_default();
    assert!(before_star(&spaced_mark.0).ends_with(' '), "a space comes before the spaced `*`: {:?}", spaced_mark.0);
    assert!(!before_star(&tight_mark.0).ends_with(' '), "without the option the `*` follows the title directly: {:?}", tight_mark.0);
    assert!(spaced_mark.1.width() > tight_mark.1.width(), "the space takes room: {:?} against {:?}", spaced_mark.1, tight_mark.1);
    assert!(spaced_tab.width() > tight_tab.width(), "the spaced tab is wider: {spaced_tab:?} against {tight_tab:?}");
    let (_, clean_mark, clean_tab) = shown(false, true);
    let (_, _, plain_tab) = shown(false, false);
    assert!(clean_mark.is_none(), "an unmodified tab shows no mark: {clean_mark:?}");
    assert!((clean_tab.width() - plain_tab.width()).abs() < 0.5, "and no trailing space: {clean_tab:?} against {plain_tab:?}");
}

/// A middle click on a document tab asks to close it, unless the tab cannot close; it does not show the tab. One on the
/// tab's close button asks once, as one on the name does.
#[trial]
fn a_middle_click_closes_a_closable_document_tab() {
    use craft_ui::tabs::{DocumentTab, DocumentTabs, DocumentTabsEvent};
    use craft_ui::testing::pointer::middle;
    let seen = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let tabs = [DocumentTab::new(0_usize, "One"), DocumentTab::new(1, "Two"), DocumentTab::new(2, "Combine").closable(false)];
        let out = DocumentTabs::new("Documents", &tabs).selected(0).show(ui);
        held.borrow_mut().extend(out.events);
    });
    fixture.room(egui::Vec2::new(640.0, 120.0)).settle();
    let middle_click = |fixture: &mut Fixture, name: &str| {
        let at = fixture.by_label(name).expect("the tab's node").rect.center();
        fixture.frame(vec![moved(at), middle(at, true)]).frame(vec![middle(at, false)]).settle();
    };
    middle_click(&mut fixture, "Two");
    assert_eq!(*seen.borrow(), [DocumentTabsEvent::CloseRequested(1)], "the middle-clicked tab closes and is not shown");
    seen.borrow_mut().clear();
    for (name, document) in [("Close Two", 1), ("Close One", 0)] {
        middle_click(&mut fixture, name);
        assert_eq!(*seen.borrow(), [DocumentTabsEvent::CloseRequested(document)], "a middle click on the button {name}");
        seen.borrow_mut().clear();
    }
    middle_click(&mut fixture, "Combine");
    assert!(!seen.borrow().iter().any(|event| matches!(event, DocumentTabsEvent::CloseRequested(_))), "{:?}", seen.borrow());
}

/// The bounds of every tab node named `name`, from the reading start.
fn tab_rects(tree: &AccessTree, name: &str) -> Vec<Rect> {
    let mut rects: Vec<Rect> =
        tree.with_role(Role::TAB).into_iter().filter(|key| tree.name_of(*key) == Some(name)).filter_map(|key| tree.bounds_of(key)).collect();
    rects.sort_by(|a, b| a.left().total_cmp(&b.left()));
    rects
}

/// The bounds of the tab node named `name`.
fn tab_rect(tree: &AccessTree, name: &str) -> Rect {
    tab_rects(tree, name).first().copied().expect("the tab's node")
}

/// The bounds of the close button of the tab named `name`.
fn close_rect(tree: &AccessTree, name: &str) -> Rect {
    let label = format!("Close {name}");
    tree.with_role(Role::BUTTON)
        .into_iter()
        .find(|key| tree.name_of(*key) == Some(label.as_str()))
        .and_then(|key| tree.bounds_of(key))
        .expect("the close button's node")
}

/// Files from the operating system, a drag that did not start in the strip, rest over `at` for the tooltip delay and
/// then leave the window.
fn rest_files_over(frames: &mut Frames, at: Pos2, show: &mut impl FnMut(&mut Ui)) {
    frames.hover_files(&["a.png"]);
    frames.frame(vec![moved(at)], &mut *show);
    frames.idle(REST_FRAMES, &mut *show);
    frames.leave_files();
    frames.frame(vec![moved(at)], &mut *show);
}

/// Files from the operating system hover over `at` and drop there.
fn drop_files_at(frames: &mut Frames, at: Pos2, show: &mut impl FnMut(&mut Ui)) {
    frames.hover_files(&["a.png"]);
    frames.frame(vec![moved(at)], &mut *show);
    frames.idle(1, &mut *show);
    frames.drop_files(&["a.png"]);
    frames.frame(vec![moved(at)], &mut *show);
    frames.idle(1, &mut *show);
}

/// Where the last `FilesDropped` of `events` puts the files: before a tab, or last.
fn files_before(events: &[craft_ui::tabs::DocumentTabsEvent<usize>]) -> Option<Option<usize>> {
    use craft_ui::tabs::DocumentTabsEvent;
    events.iter().rev().find_map(|event| match event {
        DocumentTabsEvent::FilesDropped { before, .. } => Some(*before),
        _ => None,
    })
}

/// A drag that did not start in the strip, resting over an unselected document tab, selects it after the rest delay and
/// not before; a drag of the strip's own tab (a reorder) selects nothing it crosses, and a panel strip selects nothing
/// under a drag.
/// `Fixture` cannot hover files from the OS, so these trials drive `Frames`.
#[trial]
fn a_drag_resting_over_a_tab_selects_it_unless_it_is_the_strips_own() {
    use craft_ui::tabs::{DocumentTab, DocumentTabs, DocumentTabsEvent};
    let seen = RefCell::new(Vec::new());
    let tabs = [DocumentTab::new(0_usize, "One"), DocumentTab::new(1, "Two"), DocumentTab::new(2, "Three")];
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let out = DocumentTabs::new("Documents", &tabs).selected(0).reorderable(true).show(ui);
        seen.borrow_mut().extend(out.events);
    };
    frames.idle(2, &mut show);
    let tree = frames.tree();
    let (one, two, three) = (tab_rect(&tree, "One"), tab_rect(&tree, "Two"), tab_rect(&tree, "Three"));
    frames.hover_files(&["a.png"]);
    frames.frame(vec![moved(two.center())], &mut show);
    assert!(!seen.borrow().contains(&DocumentTabsEvent::Selected(1)), "files select no tab in the pass they arrive in: {:?}", seen.borrow());
    frames.idle(REST_FRAMES / 2, &mut show);
    assert!(!seen.borrow().contains(&DocumentTabsEvent::Selected(1)), "files select no tab before the rest delay: {:?}", seen.borrow());
    frames.idle(REST_FRAMES, &mut show);
    assert!(seen.borrow().contains(&DocumentTabsEvent::Selected(1)), "files resting over a tab select it: {:?}", seen.borrow());
    frames.leave_files();
    frames.frame(vec![moved(two.center())], &mut show);

    seen.borrow_mut().clear();
    frames.frame(vec![moved(one.center())], &mut show);
    frames.frame(vec![press(one.center())], &mut show);
    for step in 1..=4 {
        frames.frame(vec![moved(one.center().lerp(three.center(), step as f32 / 4.0))], &mut show);
    }
    frames.idle(REST_FRAMES, &mut show);
    let crossed = seen.borrow().iter().any(|event| matches!(event, DocumentTabsEvent::Selected(1 | 2)));
    assert!(!crossed, "the strip's own drag selects no tab it rests over: {:?}", seen.borrow());
    frames.frame(vec![moved(one.center())], &mut show);
    frames.frame(vec![release(one.center())], &mut show);
    frames.idle(1, &mut show);

    let picked = RefCell::new(Vec::new());
    let mut frames = Frames::new();
    let mut panel = |ui: &mut Ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key);
        let out = TabStrip::new("Panels").kind(TabKind::Panel).shown(0).show_items(ui, &source, &mut |key, _| Tab::new(TITLES[*key]));
        for event in &out.response.events {
            if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event {
                picked.borrow_mut().extend(keys.iter().copied());
            }
        }
    };
    frames.idle(2, &mut panel);
    let two = tab_rect(&frames.tree(), "Two");
    rest_files_over(&mut frames, two.center(), &mut panel);
    assert!(!picked.borrow().contains(&1), "a panel strip selects nothing under a drag: {:?}", picked.borrow());
}

/// Leaving a tab restarts the rest wait, and a rest over a tab's close button selects nothing. The strip scrolled under
/// a still pointer is not covered here.
#[trial]
fn a_drag_leaving_a_tab_restarts_the_wait_and_a_rest_on_the_close_button_selects_nothing() {
    use craft_ui::tabs::{DocumentTab, DocumentTabs, DocumentTabsEvent};
    let seen = RefCell::new(Vec::new());
    let tabs = [DocumentTab::new(0_usize, "One"), DocumentTab::new(1, "Two"), DocumentTab::new(2, "Three")];
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let out = DocumentTabs::new("Documents", &tabs).selected(0).show(ui);
        seen.borrow_mut().extend(out.events);
    };
    frames.idle(2, &mut show);
    let tree = frames.tree();
    let (one, two, three) = (tab_rect(&tree, "One"), tab_rect(&tree, "Two"), tab_rect(&tree, "Three"));
    let close = close_rect(&tree, "Two");
    let selected = |key: usize| seen.borrow().contains(&DocumentTabsEvent::Selected(key));

    frames.hover_files(&["a.png"]);
    frames.frame(vec![moved(two.center())], &mut show);
    frames.idle(REST_FRAMES / 2, &mut show);
    frames.frame(vec![moved(three.center())], &mut show);
    frames.idle(REST_FRAMES / 2, &mut show);
    assert!(!selected(1) && !selected(2), "half a delay on each of two tabs selects neither: {:?}", seen.borrow());
    frames.idle(REST_FRAMES, &mut show);
    assert!(selected(2) && !selected(1), "the tab the pointer rests on selects, the one it left does not: {:?}", seen.borrow());

    frames.leave_files();
    frames.frame(vec![moved(one.center())], &mut show);
    seen.borrow_mut().clear();
    frames.hover_files(&["a.png"]);
    frames.frame(vec![moved(close.center())], &mut show);
    frames.idle(REST_FRAMES * 2, &mut show);
    assert!(!selected(1), "a rest over the close button selects nothing: {:?}", seen.borrow());
}

/// Files from the operating system dropped in the gap before the second of three document tabs go before it, and past
/// the last tab go last; a reorder drag in the same strip still reorders.
#[trial]
fn files_dropped_between_tabs_land_before_the_tab_after_the_gap() {
    use craft_ui::tabs::{DocumentTab, DocumentTabs, DocumentTabsEvent};
    let seen = RefCell::new(Vec::new());
    let tabs = [DocumentTab::new(0_usize, "One"), DocumentTab::new(1, "Two"), DocumentTab::new(2, "Three")];
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let out = DocumentTabs::new("Documents", &tabs).selected(0).reorderable(true).takes_files(true).show(ui);
        seen.borrow_mut().extend(out.events);
    };
    frames.idle(2, &mut show);
    let tree = frames.tree();
    let (one, two, three) = (tab_rect(&tree, "One"), tab_rect(&tree, "Two"), tab_rect(&tree, "Three"));

    drop_files_at(&mut frames, Pos2::new((one.right() + two.left()) / 2.0, two.center().y), &mut show);
    assert_eq!(files_before(&seen.borrow()), Some(Some(1)), "files in the gap go before the tab after it: {:?}", seen.borrow());

    seen.borrow_mut().clear();
    drop_files_at(&mut frames, Pos2::new(three.right() + 40.0, three.center().y), &mut show);
    assert_eq!(files_before(&seen.borrow()), Some(None), "files past the last tab go last: {:?}", seen.borrow());

    seen.borrow_mut().clear();
    let end = Pos2::new(three.right() - 2.0, three.center().y);
    frames.frame(vec![moved(one.center())], &mut show);
    frames.frame(vec![press(one.center())], &mut show);
    for step in 1..=4 {
        frames.frame(vec![moved(one.center().lerp(end, step as f32 / 4.0))], &mut show);
    }
    frames.frame(vec![release(end)], &mut show);
    frames.idle(1, &mut show);
    let seen = seen.borrow();
    assert!(
        seen.iter().any(|event| matches!(event, DocumentTabsEvent::Reordered { documents, .. } if documents.as_slice() == [0])),
        "the strip's own drag still reorders: {seen:?}"
    );
    assert_eq!(files_before(&seen), None, "a reorder drops no files: {seen:?}");
}

/// A pointer drag from `from` to `to` in a few steps, released at `to`.
fn drag(frames: &mut Frames, from: Pos2, to: Pos2, show: &mut impl FnMut(&mut Ui)) {
    frames.frame(vec![moved(from)], &mut *show);
    frames.frame(vec![press(from)], &mut *show);
    for step in 1..=4 {
        frames.frame(vec![moved(from.lerp(to, step as f32 / 4.0))], &mut *show);
    }
    frames.frame(vec![release(to)], &mut *show);
    frames.idle(1, &mut *show);
}

/// The close button keeps clicks while passing a drag to the tab strip.
#[trial]
fn dragging_a_tab_from_its_close_button_reorders_without_closing() {
    use craft_ui::tabs::{DocumentTab, DocumentTabs, DocumentTabsEvent};
    let seen = RefCell::new(Vec::new());
    let tabs = [DocumentTab::new(0_usize, "One"), DocumentTab::new(1, "Two")];
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let out = DocumentTabs::new("Documents", &tabs).selected(0).reorderable(true).show(ui);
        seen.borrow_mut().extend(out.events);
    };
    frames.idle(2, &mut show);
    let tree = frames.tree();
    let from = close_rect(&tree, "One").center();
    let last = tab_rect(&tree, "Two");
    let to = Pos2::new(last.right() - 2.0, last.center().y);
    frames.frame(vec![moved(from)], &mut show);
    frames.frame(vec![press(from)], &mut show);
    frames.frame(vec![moved(from.lerp(to, 0.5))], &mut show);
    assert!(seen.borrow().contains(&DocumentTabsEvent::DragStarted(0)), "drag start reports the grabbed document");
    frames.frame(vec![moved(to)], &mut show);
    frames.frame(vec![release(to)], &mut show);
    frames.idle(1, &mut show);
    assert!(
        seen.borrow().iter().any(|event| matches!(event, DocumentTabsEvent::Reordered { documents, .. } if documents == &[0])),
        "the drag reorders the tab: {:?}",
        seen.borrow()
    );
    assert!(!seen.borrow().iter().any(|event| matches!(event, DocumentTabsEvent::CloseRequested(_))), "a drag does not close the tab");
}

/// A document tab that does not move keeps its place: a drag of it reorders nothing, a drag of another tab past it
/// reorders nothing, and a drag of another tab that leaves it where it is still reorders.
#[trial]
fn a_tab_that_does_not_move_keeps_its_place() {
    use craft_ui::tabs::{DocumentTab, DocumentTabs, DocumentTabsEvent};
    let seen = RefCell::new(Vec::new());
    let tabs =
        [DocumentTab::new(0_usize, "One"), DocumentTab::new(1, "Two").movable(false), DocumentTab::new(2, "Three"), DocumentTab::new(3, "Four")];
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let out = DocumentTabs::new("Documents", &tabs).selected(0).reorderable(true).show(ui);
        seen.borrow_mut().extend(out.events);
    };
    frames.idle(2, &mut show);
    let tree = frames.tree();
    let (one, two, three, four) = (tab_rect(&tree, "One"), tab_rect(&tree, "Two"), tab_rect(&tree, "Three"), tab_rect(&tree, "Four"));
    let reordered = |seen: &RefCell<Vec<DocumentTabsEvent<usize>>>| -> Vec<(Vec<usize>, Option<usize>)> {
        seen.borrow()
            .iter()
            .filter_map(|event| match event {
                DocumentTabsEvent::Reordered { documents, before, .. } => Some((documents.clone(), *before)),
                _ => None,
            })
            .collect()
    };

    drag(&mut frames, two.center(), Pos2::new(four.right() - 2.0, four.center().y), &mut show);
    assert!(reordered(&seen).is_empty(), "the fixed tab does not move: {:?}", seen.borrow());

    seen.borrow_mut().clear();
    drag(&mut frames, three.center(), Pos2::new(one.left() + 2.0, one.center().y), &mut show);
    assert!(reordered(&seen).is_empty(), "no tab passes the fixed one: {:?}", seen.borrow());

    seen.borrow_mut().clear();
    drag(&mut frames, four.center(), Pos2::new(three.left() + 2.0, three.center().y), &mut show);
    assert_eq!(reordered(&seen), vec![(vec![3_usize], Some(2_usize))], "a move that leaves the fixed tab in place reorders: {:?}", seen.borrow());
}

/// A stacking key moves a tab as a drag does: it does not pass a tab that does not move, and a move that leaves that
/// tab in place still reorders.
#[trial]
fn a_stacking_key_does_not_move_a_tab_past_a_fixed_one() {
    use craft_ui::tabs::{DocumentTab, DocumentTabs, DocumentTabsEvent};
    let seen = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let tabs =
            [DocumentTab::new(0_usize, "One"), DocumentTab::new(1, "Two").movable(false), DocumentTab::new(2, "Three"), DocumentTab::new(3, "Four")];
        let out = DocumentTabs::new("Documents", &tabs).selected(0).reorderable(true).show(ui);
        held.borrow_mut().extend(out.events);
    });
    fixture.room(egui::Vec2::new(640.0, 120.0)).settle();
    let reordered = |seen: &RefCell<Vec<DocumentTabsEvent<usize>>>| -> Vec<(Vec<usize>, Option<usize>)> {
        seen.borrow()
            .iter()
            .filter_map(|event| match event {
                DocumentTabsEvent::Reordered { documents, before, .. } => Some((documents.clone(), *before)),
                _ => None,
            })
            .collect()
    };

    let three = fixture.by_label("Three").expect("the tab's node").rect;
    fixture.click_at(three.center()).settle();
    seen.borrow_mut().clear();
    fixture.key(Key::OpenBracket, Modifiers::COMMAND).settle();
    assert!(reordered(&seen).is_empty(), "no tab passes the fixed one by key: {:?}", seen.borrow());

    let four = fixture.by_label("Four").expect("the tab's node").rect;
    fixture.click_at(four.center()).settle();
    seen.borrow_mut().clear();
    fixture.key(Key::OpenBracket, Modifiers::COMMAND).settle();
    assert_eq!(reordered(&seen), vec![(vec![3_usize], Some(2_usize))], "a key move that leaves the fixed tab in place reorders: {:?}", seen.borrow());
}

/// Two text tabs both labelled "Options" have a node each, and a click on the second shows the second: the keys, not
/// the labels, give each tab its identity.
#[trial]
fn tabs_with_the_same_label_keep_their_own_selection_and_click() {
    let shown = Rc::new(Cell::new(0_usize));
    let now = shown.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1];
        let source = keyed(&keys, |key: &usize| *key);
        let out = TabStrip::new("Settings").kind(TabKind::Text).shown(now.get()).show_items(ui, &source, &mut |_, _| Tab::new("Options"));
        for event in &out.response.events {
            if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
                && let Some(key) = keys.last()
            {
                now.set(*key);
            }
        }
    });
    fixture.settle();
    let rects = tab_rects(fixture.tree(), "Options");
    assert_eq!(rects.len(), 2, "each tab has its own node: {rects:?}");
    fixture.click_at(rects[1].center()).settle();
    assert_eq!(shown.get(), 1, "a click on the second tab shows the second");
    assert_eq!(tab_rects(fixture.tree(), "Options").len(), 2, "both tabs keep their nodes after the click");
    fixture.click_at(rects[0].center()).settle();
    assert_eq!(shown.get(), 0, "a click on the first tab shows the first");
}

/// Two tabs with the same label but different descriptions each report their own description on the node named by
/// the label, so a reader can tell them apart.
#[trial]
fn tabs_in_a_strip_report_their_own_descriptions() {
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1];
        let source = keyed(&keys, |key: &usize| *key);
        let paths = ["Folder/Alpha.md", "Other/Alpha.md"];
        let _ = TabStrip::new("Notes").kind(TabKind::Text).shown(0).show_items(ui, &source, &mut |key, _| Tab::new("Alpha").description(paths[*key]));
    });
    fixture.settle();
    let tree = fixture.tree();
    let mut tabs: Vec<_> = tree.with_role(Role::TAB).into_iter().filter(|key| tree.name_of(*key) == Some("Alpha")).collect();
    tabs.sort_by(|a, b| tree.bounds_of(*a).map(|r| r.left()).unwrap_or(0.0).total_cmp(&tree.bounds_of(*b).map(|r| r.left()).unwrap_or(0.0)));
    let descriptions: Vec<_> = tabs.iter().map(|key| tree.description_of(*key)).collect();
    assert_eq!(
        descriptions,
        [Some("Folder/Alpha.md"), Some("Other/Alpha.md")],
        "each tab keeps its label as its name and reports its own description"
    );
}

/// The strip reports the tab under the pointer, also while a press held on another component is dragged over it, and
/// none over the empty room.
#[trial]
fn the_strip_reports_the_tab_under_the_pointer_while_another_root_holds_the_press() {
    use craft_ui::buttons::Button;
    use craft_ui::contract::Show as _;
    use craft_ui::tabs::{DocumentTab, DocumentTabs};
    let seen = Rc::new(RefCell::new(None));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let tabs = [DocumentTab::new(0_usize, "One"), DocumentTab::new(1, "Two")];
        let out = DocumentTabs::new("Documents", &tabs).selected(0).show(ui);
        *held.borrow_mut() = out.hovered;
        Button::new("Canvas").show(ui);
    });
    fixture.room(egui::Vec2::new(640.0, 120.0)).settle();
    let second = fixture.by_label("Two").expect("the tab's node").rect;
    let canvas = fixture.by_label("Canvas").expect("the button's node").center();
    let empty = egui::Pos2::new(second.right() + 60.0, second.center().y);
    fixture.frame(vec![craft_ui::testing::pointer::moved(canvas)]);
    fixture.frame(vec![craft_ui::testing::pointer::press(canvas)]);
    fixture.frame(vec![craft_ui::testing::pointer::moved(second.center())]);
    fixture.frame(vec![]);
    assert_eq!(*seen.borrow(), Some(1), "the second tab is under the pointer");
    fixture.frame(vec![craft_ui::testing::pointer::moved(empty)]);
    fixture.frame(vec![]);
    assert_eq!(*seen.borrow(), None, "the empty room has no tab");
}

/// A secondary click on a document tab asks for the tab's menu without showing the tab.
#[trial]
fn a_secondary_click_on_a_document_tab_asks_for_its_menu_without_showing_it() {
    let shown = Rc::new(Cell::new(0_usize));
    let menus = Rc::new(Cell::new(0_usize));
    let (now, asked) = (shown.clone(), menus.clone());
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key);
        let out = TabStrip::new("Documents").shown(now.get()).show_items(ui, &source, &mut |key, _| Tab::new(TITLES[*key]));
        for event in &out.response.events {
            if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
                && let Some(key) = keys.last()
            {
                now.set(*key);
            }
        }
        if out.menu.is_some() {
            asked.set(asked.get() + 1);
        }
    });
    fixture.settle();
    let two = tab_rect(fixture.tree(), "Two").center();
    fixture.frame(vec![moved(two)]);
    fixture.frame(vec![secondary(two, true)]);
    fixture.frame(vec![secondary(two, false)]);
    fixture.settle();
    assert!(menus.get() > 0, "the secondary click asks for the tab's menu");
    assert_eq!(shown.get(), 0, "the secondary click does not show the tab");
}

/// A modified document tab marks itself with the suite's dot, not an asterisk after its name: no `*` is painted and the
/// tab is as wide as an unmodified one plus the dot's room.
#[trial]
fn a_modified_document_tab_shows_a_dot_and_no_asterisk() {
    use craft_ui::tabs::{DocumentTab, DocumentTabs};
    let look = DocumentTabLook::Shrinking;
    let tab = |modified: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let tabs = [DocumentTab::new(0, "Report.pdf").modified(modified)];
            let _ = DocumentTabs::new("Docs", &tabs).selected(0).show(ui);
        });
        fixture.root_value(look);
        fixture.room(egui::vec2(600.0, 100.0)).settle();
        let stars = fixture.texts().iter().filter(|run| run.text.contains('*')).count();
        let width = fixture.by_role(Role::TAB).first().map_or(0.0, |tab| tab.rect.width());
        (stars, width)
    };
    let (plain, modified) = (tab(false), tab(true));
    assert_eq!(modified.0, 0, "no asterisk is painted");
    assert!(modified.1 > plain.1, "the dot takes room beside the name: {} vs {}", modified.1, plain.1);
}

/// Upstream's document tabs by default (no `DocumentTabLook` set): whole titles fitted with no shrink, neighbours
/// touching, and a `*` after a modified tab's name with no dot.
#[trial]
fn document_tabs_keep_whole_touching_titles_and_an_asterisk_by_default() {
    use craft_ui::tabs::{DocumentTab, DocumentTabs, FitMode};
    assert_eq!(TabKind::Document.fit_mode(), FitMode::Whole);
    assert_eq!(TabKind::Document.fit_mode_in(DocumentTabLook::default()), FitMode::Whole);
    let mut fixture = Fixture::new(|ui| {
        let tabs = [DocumentTab::new(1, "One"), DocumentTab::new(2, "Two").modified(true)];
        let _ = DocumentTabs::new("Documents", &tabs).selected(1).show(ui);
    });
    fixture.room(egui::vec2(600.0, 100.0)).settle();
    let first = fixture.by_label("One").expect("first tab").rect;
    let second = fixture.by_role(Role::TAB).get(1).map(|tab| tab.rect).expect("second tab");
    assert!((second.left() - first.right()).abs() < 0.5, "neighbouring document tabs touch: {first:?}, {second:?}");
    let stars = fixture.texts().iter().filter(|run| run.text.contains('*')).count();
    assert_eq!(stars, 1, "the modified tab shows its asterisk");
}

/// A semibold document tab's title draws in the font stack's tab-title family when the app embeds the tab-title face,
/// so its width follows that face; a tab in the default look keeps its label's face. The stand-in face is Abel, a
/// condensed face, which the stack scales to the semibold face's x-height.
#[trial]
fn a_semibold_document_tab_title_draws_in_the_tab_title_face() {
    use craft_ui::fonts::{EmbeddedFace, I18nScripts, SystemFonts, UiFonts};
    use craft_ui::tabs::{DocumentTab, DocumentTabs};
    const TAB: EmbeddedFace = EmbeddedFace {
        family: "Abel",
        style: "Regular",
        scripts: &["Latn"],
        bytes: include_bytes!("../../../font-subset/tests/data/abel/Abel-Regular.ttf"),
        index: 0,
        // craft-fonts-build's `TAB_ROLE`.
        role: Some("tab"),
    };
    let title = "Poster draft one";
    let width = |look: DocumentTabLook, faces: &'static [EmbeddedFace]| {
        let mut fixture = Fixture::new(move |ui| {
            let tabs = [DocumentTab::new(0, title)];
            let _ = DocumentTabs::new("Documents", &tabs).selected(0).show(ui);
        });
        fixture.root_value(look);
        fixture.room(egui::vec2(600.0, 100.0)).settle();
        UiFonts::new(&I18nScripts).craft_faces(faces).languages(&["en"]).ui_language("en").system_fonts(SystemFonts::Off).install(fixture.ctx());
        fixture.settle();
        fixture.texts().iter().find(|run| run.text == title).map_or(f32::NAN, |run| run.rect.width())
    };
    let (plain, condensed) = (width(DocumentTabLook::Semibold, &[]), width(DocumentTabLook::Semibold, &[TAB]));
    assert!(plain.is_finite() && condensed.is_finite(), "the title is painted: {plain} {condensed}");
    assert!(condensed < plain - 2.0, "the semibold tab's title draws in the condensed tab-title face: {plain} vs {condensed}");
    let (whole, whole_with) = (width(DocumentTabLook::Whole, &[]), width(DocumentTabLook::Whole, &[TAB]));
    assert!((whole - whole_with).abs() < 0.01, "a default tab's title keeps its face: {whole} vs {whole_with}");
}

/// A document-only compact height refits mounted tabs, keeps their width, and leaves Large Tabs and panel tabs alone.
#[trial]
fn compact_document_height_keeps_large_and_panel_tabs_unchanged() {
    use craft_ui::tabs::{DocumentTab, DocumentTabHeight, DocumentTabs};
    let mut fixture = Fixture::new(|ui| {
        let tabs = [DocumentTab::new(0, "Standard document")];
        let _ = DocumentTabs::new("Documents", &tabs).selected(0).show(ui);
        let large = [DocumentTab::new(1, "Large document")];
        let _ = DocumentTabs::new("Large Documents", &large).selected(1).large(true).show(ui);
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        let _ = TabStrip::new("Panels").kind(TabKind::Panel).shown(0).show_items(ui, &source, &mut |_, _| Tab::new("Panel heading"));
    });
    fixture.root_value(DocumentTabLook::Semibold).room(egui::vec2(600.0, 200.0)).settle();
    let rects =
        |fixture: &Fixture| ["Standard document", "Large document", "Panel heading"].map(|label| fixture.by_label(label).expect("tab").rect.size());
    let standard = rects(&fixture);
    fixture.root_value(DocumentTabHeight::Compact).settle();
    let compact = rects(&fixture);
    assert!(compact[0].y < standard[0].y, "standard document tab becomes shorter: {standard:?} -> {compact:?}");
    assert_eq!(compact[0].x, standard[0].x, "compact height keeps the title and close button width");
    assert_eq!(compact[1..], standard[1..], "Large Tabs and panel tabs keep their original dimensions");
    fixture.root_value(DocumentTabHeight::Standard).settle();
    assert_eq!(rects(&fixture), standard, "turning compact height off restores the original document tabs");
}

/// Large Tabs makes a document tab taller and nothing else: in every look its title and the tab keep their widths.
#[trial]
fn large_document_tabs_only_grow_taller() {
    use craft_ui::tabs::{DocumentTab, DocumentTabs};
    const TITLE: &str = "Poster draft one";
    for look in [DocumentTabLook::Whole, DocumentTabLook::Shrinking, DocumentTabLook::Semibold, DocumentTabLook::Underline] {
        let [standard, large] = [false, true].map(|large| {
            let mut fixture = Fixture::new(move |ui| {
                let tabs = [DocumentTab::new(0, TITLE), DocumentTab::new(1, "Second sheet")];
                let _ = DocumentTabs::new("Documents", &tabs).selected(0).large(large).show(ui);
            });
            fixture.root_value(look).room(egui::vec2(800.0, 100.0)).settle();
            let title = fixture.texts().iter().find(|run| run.text == TITLE).expect("the title is painted whole").rect.size();
            (title, fixture.by_label(TITLE).expect("document tab").rect.size())
        });
        assert_eq!(large.0, standard.0, "{look:?}: a large tab's title keeps its size");
        assert_eq!(large.1.x, standard.1.x, "{look:?}: a large tab keeps its width");
        assert!(large.1.y > standard.1.y, "{look:?}: a large tab is taller: {standard:?} -> {large:?}");
    }
}

#[trial]
fn an_overflowed_document_tab_does_not_restore_standard_height_in_compact_mode() {
    use craft_ui::tabs::{DocumentTab, DocumentTabHeight, DocumentTabs};
    let mut fixture = Fixture::new(|ui| {
        let tabs = [
            DocumentTab::new(0, "Selected document"),
            DocumentTab::new(1, "Second document"),
            DocumentTab::new(2, "Third document"),
            DocumentTab::new(3, "Overflow document"),
        ];
        let _ = DocumentTabs::new("Documents", &tabs).selected(0).show(ui);
    });
    fixture.root_value(DocumentTabLook::Semibold).room(egui::vec2(800.0, 100.0)).settle();
    assert!(fixture.by_label("Overflow document").is_some(), "the last tab is measured before it overflows");
    fixture.room(egui::vec2(155.0, 100.0)).settle();
    assert!(fixture.by_label("Overflow document").is_none(), "the last tab overflows the narrow strip");
    let selected_height = |fixture: &Fixture| fixture.by_label("Selected document").expect("the selected document tab stays visible").rect.height();
    let standard = selected_height(&fixture);
    fixture.root_value(DocumentTabHeight::Compact).settle();
    let compact = selected_height(&fixture);
    assert!(compact < standard, "the visible tab shrinks: {standard} -> {compact}");
    fixture.frame(Vec::new()).settle();
    assert_eq!(selected_height(&fixture), compact, "the overflowed tab does not restore its old height in later frames");
}

#[trial]
fn a_compact_icon_only_document_tab_keeps_its_width() {
    use craft_ui::primitives::IconSpec;
    use craft_ui::tabs::{DocumentTabHeight, TabShows};

    let mut fixture = Fixture::new(|ui| {
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        let _ = TabStrip::new("Documents")
            .shown(0)
            .show_items(ui, &source, &mut |_, _| Tab::new("Icon document").closable(false).icon(IconSpec::disc()).shows(TabShows::Icon));
    });
    let size = |fixture: &Fixture| fixture.by_label("Icon document").expect("document tab").rect.size();
    fixture.settle();
    let standard = size(&fixture);
    fixture.root_value(DocumentTabHeight::Compact).settle();
    let compact = size(&fixture);
    assert!(compact.y < standard.y, "compact mode shortens the tab");
    assert_eq!(compact.x, standard.x, "compact mode preserves the icon button width");
}

/// Compact underlined document tabs retain room below a large title for the underline stroke.
#[trial]
fn a_compact_underlined_document_tab_keeps_its_underline_inside() {
    use craft_theme::TextSize;
    use craft_ui::tabs::{DocumentTab, DocumentTabHeight, DocumentTabs};
    let mut fixture = Fixture::new(|ui| {
        let tabs = [DocumentTab::new(0, "Document with an underline")];
        let _ = DocumentTabs::new("Documents", &tabs).selected(0).show(ui);
    });
    fixture
        .root_value(DocumentTabLook::Underline)
        .root_value(DocumentTabHeight::Compact)
        .text_size(TextSize::Large)
        .room(egui::vec2(600.0, 100.0))
        .settle();
    let rect = fixture.by_label("Document with an underline").expect("document tab").rect;
    let shapes = fixture.frame_shapes();
    let underline = shapes
        .iter()
        .find_map(|shape| match shape {
            egui::Shape::Path(path) if path.points.len() == 2 => {
                let (left, right) = (path.points[0], path.points[1]);
                (left.y == right.y && left.y > rect.center().y && left.x >= rect.left() && right.x <= rect.right())
                    .then_some(left.y + path.stroke.width / 2.0)
            }
            _ => None,
        })
        .expect("the selected document's underline is painted");
    assert!(underline <= rect.bottom() + 0.5, "underline {underline} fits within tab {rect:?}");
}

/// Under `TabTitleWidth::Regular` a semibold document tab's title, standard-size or large, draws in the label's semibold
/// face even where the app embeds the tab-title face: the shown title and an unselected modified one are as wide, and
/// their tabs as wide, as where the stack has no tab-title family. With the value unset the titles keep the condensed
/// face. Switching the value on a mounted strip refits its tabs both ways. Tabs in another look keep their widths. The
/// stand-in condensed face is Abel, as above.
#[trial]
fn a_regular_width_semibold_document_tab_title_leaves_the_tab_title_face() {
    use craft_ui::fonts::{EmbeddedFace, I18nScripts, SystemFonts, UiFonts};
    use craft_ui::tabs::{DocumentTab, DocumentTabs, TabTitleWidth};
    const TAB: EmbeddedFace = EmbeddedFace {
        family: "Abel",
        style: "Regular",
        scripts: &["Latn"],
        bytes: include_bytes!("../../../font-subset/tests/data/abel/Abel-Regular.ttf"),
        index: 0,
        // craft-fonts-build's `TAB_ROLE`.
        role: Some("tab"),
    };
    const TITLES: [&str; 2] = ["Poster draft one", "Second sheet"];
    let mount = |look: DocumentTabLook, large: bool, faces: &'static [EmbeddedFace]| {
        let mut fixture = Fixture::new(move |ui| {
            let tabs = [DocumentTab::new(0, TITLES[0]), DocumentTab::new(1, TITLES[1]).modified(true)];
            let _ = DocumentTabs::new("Documents", &tabs).selected(0).large(large).show(ui);
        });
        fixture.root_value(look);
        fixture.room(egui::vec2(800.0, 100.0)).settle();
        UiFonts::new(&I18nScripts).craft_faces(faces).languages(&["en"]).ui_language("en").system_fonts(SystemFonts::Off).install(fixture.ctx());
        fixture.settle();
        fixture
    };
    // Each tab's (title width, tab width), the shown tab first; NaN where the title is not painted whole.
    let read = |fixture: &Fixture| -> [(f32, f32); 2] {
        let tabs: Vec<f32> = fixture.by_role(Role::TAB).iter().map(|tab| tab.rect.width()).collect();
        [0, 1].map(|at| {
            let text = fixture.texts().iter().find(|run| run.text.starts_with(TITLES[at]) && !run.elided).map_or(f32::NAN, |run| run.rect.width());
            (text, tabs.get(at).copied().unwrap_or(f32::NAN))
        })
    };
    // The width of the modified tab's `*`, painted as its own run; NaN where it is not painted.
    let mark = |fixture: &Fixture| fixture.texts().iter().find(|run| run.text.trim() == "*").map_or(f32::NAN, |run| run.rect.width());
    let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01;
    for large in [false, true] {
        let plain_fixture = mount(DocumentTabLook::Semibold, large, &[]);
        let (plain, plain_mark) = (read(&plain_fixture), mark(&plain_fixture));
        let mut fixture = mount(DocumentTabLook::Semibold, large, &[TAB]);
        let (condensed, condensed_mark) = (read(&fixture), mark(&fixture));
        fixture.root_value(TabTitleWidth::Regular).settle();
        let (regular, regular_mark) = (read(&fixture), mark(&fixture));
        fixture.root_value(TabTitleWidth::Condensed).settle();
        let back = read(&fixture);
        assert!(condensed_mark.is_finite() && regular_mark.is_finite(), "the modified tab's * is painted: {condensed_mark} {regular_mark}");
        assert!((regular_mark - plain_mark).abs() < 0.01, "a regular-width * is in the label's semibold face: {regular_mark} vs {plain_mark}");
        for at in 0..2 {
            let (c, r, p, b) = (condensed[at], regular[at], plain[at], back[at]);
            assert!([c, r, p, b].iter().all(|w| w.0.is_finite() && w.1.is_finite()), "tab {at} is painted whole: {c:?} {r:?} {p:?} {b:?}");
            assert!(c.0 < r.0 - 2.0, "unset, tab {at}'s title draws in the condensed face: {c:?} vs {r:?}");
            assert!(c.1 < r.1 - 2.0, "the strip widens tab {at} for its regular-width title: {c:?} vs {r:?}");
            assert!(near(r, p), "tab {at}'s regular-width title is in the label's semibold face: {r:?} vs {p:?}");
            assert!(near(b, c), "setting Condensed again narrows tab {at} back: {b:?} vs {c:?}");
        }
    }
    for large in [false, true] {
        let look = DocumentTabLook::Whole;
        let mut fixture = mount(look, large, &[TAB]);
        let before = read(&fixture);
        fixture.root_value(TabTitleWidth::Regular).settle();
        let after = read(&fixture);
        assert!(before.iter().all(|w| w.0.is_finite()), "{look:?} large={large}: the titles are painted whole: {before:?}");
        assert!(near(before[0], after[0]) && near(before[1], after[1]), "{look:?} large={large} keeps its widths: {before:?} vs {after:?}");
    }
}

/// Production shows the held tab in the strip and no filename badge by the pointer: while a document tab is dragged, its
/// name is painted once.
#[trial]
fn a_dragged_document_tab_shows_no_badge() {
    use craft_ui::tabs::{DocumentTab, DocumentTabs};
    let tabs = [DocumentTab::new(0_usize, "Quarterly"), DocumentTab::new(1, "Other")];
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let _ = DocumentTabs::new("Documents", &tabs).selected(0).reorderable(true).show(ui);
    };
    frames.idle(2, &mut show);
    let tree = frames.tree();
    let one = tab_rect(&tree, "Quarterly");
    let to = Pos2::new(one.center().x, one.center().y + 60.0);
    frames.frame(vec![moved(one.center())], &mut show);
    frames.frame(vec![press(one.center())], &mut show);
    for step in 1..=4 {
        frames.frame(vec![moved(one.center().lerp(to, step as f32 / 4.0))], &mut show);
    }
    frames.idle(2, &mut show);
    let shown = frames.texts().iter().filter(|text| text.text == "Quarterly").count();
    assert_eq!(shown, 1, "the name is painted once, by the held tab, with no badge beside the pointer");
}

/// Under `DocumentTabLook::Shrinking` (PdfCraft's tabs) a very long document name does not stretch its tab across the
/// strip: the tab stays near 22 characters wide and the next tab keeps its room.
#[trial]
fn a_very_long_document_name_is_cut_to_a_compact_tab() {
    use craft_ui::tabs::{DocumentTab, DocumentTabs};
    let long = "a-very-long-synthetic-document-file-name-for-truncation-test-1234567890.pdf";
    let tabs = [DocumentTab::new(0_usize, long), DocumentTab::new(1, "Short")];
    let mut fixture = Fixture::new(move |ui| {
        let _ = DocumentTabs::new("Documents", &tabs).selected(0).show(ui);
    });
    fixture.root_value(DocumentTabLook::Shrinking);
    fixture.idle(6);
    let tab = fixture.by_label(long).expect("the long tab").rect;
    let short = fixture.by_label("Short").expect("the next tab").rect;
    assert!(tab.width() < 320.0, "the long name is cut short, got {}", tab.width());
    assert!(short.left() >= tab.right(), "the next tab follows it");
}

const PANELS: [&str; 6] = ["Layers", "Channels", "Properties", "Adjustments", "History", "Navigator"];

/// The widths of the panel tabs a strip shows in a room `room` wide, by title, with the second panel shown.
fn panel_widths(room: f32) -> Vec<(&'static str, f32)> {
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        ui.set_max_width(room);
        let keys = [0_usize, 1, 2, 3, 4, 5];
        let source = keyed(&keys, |key: &usize| *key);
        let _ = TabStrip::new("Panels").kind(TabKind::Panel).shown(1).show_items(ui, &source, &mut |key, _| Tab::new(PANELS[*key]));
    };
    frames.idle(3, &mut show);
    let tree = frames.tree();
    PANELS.iter().filter_map(|name| tab_rects(&tree, name).first().map(|rect| (*name, rect.width()))).collect()
}

/// Panel tabs shrink around the shown tab: it keeps its whole title while the others keep their first letters, and
/// tabs overflow from the end only when even those do not fit.
#[trial]
fn panel_tabs_keep_the_shown_tab_whole_and_overflow_from_the_end() {
    let wide = panel_widths(2000.0);
    assert_eq!(wide.len(), PANELS.len(), "every tab fits in a wide room");
    let natural_shown = wide[1].1;
    let mut fewer = wide.len();
    for room in [700.0, 500.0, 400.0, 300.0, 220.0] {
        let shown = panel_widths(room);
        assert!(!shown.is_empty() && shown.len() <= fewer, "rooms below shrink tabs, never add them: {room} {shown:?}");
        fewer = shown.len();
        let active = shown.iter().find(|(name, _)| *name == PANELS[1]).expect("the shown tab stays");
        assert!((active.1 - natural_shown).abs() < 1.0, "the shown tab keeps its width in {room}: {shown:?}");
        let others: Vec<f32> = shown.iter().filter(|(name, _)| *name != PANELS[1]).map(|&(_, w)| w).collect();
        let least = others.iter().copied().fold(f32::INFINITY, f32::min);
        assert!(least > 0.0, "every shown tab keeps room for letters in {room}: {shown:?}");
        let hidden: Vec<&str> = PANELS.iter().copied().filter(|name| shown.iter().all(|(shown, _)| shown != name)).collect();
        let first = PANELS.iter().position(|name| hidden.contains(name));
        if let Some(first) = first {
            let after = PANELS[first..].iter().filter(|name| **name != PANELS[1]);
            assert!(after.into_iter().all(|name| hidden.contains(name)), "overflow takes the last tabs: {hidden:?}");
        }
    }
    assert!(fewer < PANELS.len(), "the narrowest room overflows");
}

/// A strip places its tabs by their measure in its first frame: a panel strip too narrow for its tabs fits them by
/// their measured widths and takes their measured height, in a frame that runs once and measures each tab's height
/// at most twice (at its ideal width, and at the width the fit shrinks it to), and the strip and every tab have the
/// rects they have once the strip settles.
#[trial]
fn a_tab_strip_takes_its_measured_extents_in_its_first_frame() {
    let mut fixture = Fixture::new(|ui| {
        ui.set_max_width(300.0);
        let keys = [0_usize, 1, 2, 3, 4, 5];
        let source = keyed(&keys, |key: &usize| *key);
        let strip = TabStrip::new("Panels").kind(TabKind::Panel).natural_height(true).shown(1);
        let _ = strip.show_items(ui, &source, &mut |key, _| Tab::new(PANELS[*key]));
    });
    let rects = |fixture: &Fixture| {
        let strip = fixture.by_label("Panels").expect("the strip's node").rect;
        (strip, PANELS.map(|name| tab_rects(fixture.tree(), name).first().copied()))
    };
    fixture.idle(1);
    assert_eq!(fixture.passes(), 1, "the first frame runs once");
    let measures = craft_ui::testing::row_measures(fixture.ctx());
    assert!(measures.len() == PANELS.len() && measures.iter().all(|(_, count)| *count <= 2), "each tab is measured at most twice: {measures:?}");
    let first = rects(&fixture);
    fixture.idle(3);
    assert_eq!(first, rects(&fixture), "the first frame places the strip and its tabs as the settled strip does");
}

/// A strip reports the rects of the tabs it places (`tab_rects`, where a dock registers its insertion spots) as it
/// places them, in the frame a tab's title changes.
#[trial]
fn a_strip_reports_its_tab_rects_in_the_frame_a_title_changes() {
    let titles = Rc::new(RefCell::new(TITLES.map(str::to_owned)));
    let reported = Rc::new(RefCell::new(Vec::new()));
    let (now, seen) = (titles.clone(), reported.clone());
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key);
        let names = now.borrow().clone();
        let out = TabStrip::new("Documents").shown(0).show_items(ui, &source, &mut |key, _| Tab::new(names[*key].clone()));
        *seen.borrow_mut() = out.tab_rects;
    });
    fixture.settle();
    titles.borrow_mut()[0] = "A much longer first title".to_owned();
    fixture.idle(1);
    let placed: Vec<(usize, Rect)> = titles.borrow().iter().enumerate().map(|(key, name)| (key, tab_rect(fixture.tree(), name))).collect();
    assert_eq!(*reported.borrow(), placed, "the strip reports the tabs where it places them");
}

/// The ribbon's tab names; the last is the contextual tab.
const RIBBON: [&str; 6] = ["File", "Home", "Insert", "Layout", "Review", "Table Design"];

/// The key of the contextual tab.
const TABLE: usize = 5;

/// The role of a ribbon trial's tab: the last one is contextual.
fn ribbon_role(key: &usize) -> TabRole {
    if *key == TABLE { TabRole::Contextual } else { TabRole::Standard }
}

/// The sliding underline a frame painted in the tab row `row`: the horizontal two-point line in its band, as its left
/// and right x. Ribbon tabs paint no line of their own.
fn underline(shapes: &[egui::Shape], row: Rect) -> Option<(f32, f32)> {
    shapes.iter().find_map(|shape| match shape {
        egui::Shape::Path(path) if !path.closed && path.points.len() == 2 => {
            let (a, b) = (path.points[0], path.points[1]);
            let flat = (a.y - b.y).abs() < 0.01;
            (flat && a.y >= row.top() && a.y <= row.bottom()).then(|| (a.x.min(b.x), a.x.max(b.x)))
        }
        _ => None,
    })
}

/// A ribbon strip's one underline runs to a newly shown tab, and a tab shown while it runs turns it where it is: at the
/// reversal it lies between the two tabs, and it comes back to rest under the first tab without a jump. The wheel
/// shows the tabs, one frame per change.
#[trial]
fn the_ribbon_underline_retargets_from_its_shown_position_mid_motion() {
    use craft_ui::testing::pointer;
    let shown = Rc::new(Cell::new(0_usize));
    let now = shown.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key);
        let strip = TabStrip::new("Ribbon").kind(TabKind::Ribbon).wheel_selects().shown(now.get());
        let out = strip.show_items(ui, &source, &mut |key, _| Tab::new(RIBBON[*key]));
        for event in &out.response.events {
            if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
                && let Some(key) = keys.last()
            {
                now.set(*key);
            }
        }
    });
    fixture.room(egui::Vec2::new(640.0, 120.0)).settle();
    let (first, third) = (tab_rect(fixture.tree(), RIBBON[0]), tab_rect(fixture.tree(), RIBBON[2]));
    let row = first.union(third);
    let rest = underline(&fixture.frame_shapes(), row).expect("the shown tab's underline");
    // It runs under the first tab label, inset from both sides of the tab by the same amount (the tab padding less
    // half the stroke), as the old ribbon drew it.
    let inset = rest.0 - first.left();
    assert!(inset > 0.5 && (first.right() - rest.1 - inset).abs() < 0.5, "at rest it lies under the first tab label: {rest:?} {first:?}");

    fixture.frame(vec![pointer::moved(row.center())]).idle(1);
    fixture.frame(vec![pointer::wheel_lines(-2.0)]);
    assert_eq!(shown.get(), 2, "two notches down show the third tab");
    let going: Vec<f32> = (0..2).filter_map(|_| underline(&fixture.frame_shapes(), row)).map(|line| line.0).collect();
    assert!(
        going.len() == 2 && going[1] > first.left() + 0.5 && going[1] < third.left() - 0.5,
        "the underline is on its way to the third tab: {going:?} {first:?} {third:?}"
    );

    fixture.frame(vec![pointer::wheel_lines(2.0)]);
    assert_eq!(shown.get(), 0, "two notches up show the first tab again");
    let distance = third.left() - first.left();
    let turned = underline(&fixture.frame_shapes(), row).expect("the underline at the reversal").0;
    assert!(
        turned > first.left() + 0.5 && turned < third.left() - 0.5,
        "at the reversal the underline lies between the two tabs, not at either target: {turned} {first:?} {third:?}"
    );
    assert!((turned - going[1]).abs() < distance / 2.0, "the reversal starts where the underline was: {going:?} then {turned}");
    let mut last = turned;
    for _ in 0..30 {
        let at = underline(&fixture.frame_shapes(), row).expect("the underline while it returns").0;
        assert!(at <= last + 0.5, "the underline only moves back toward the first tab: {last} then {at}");
        assert!((last - at).abs() < distance / 2.0, "the underline does not jump: {last} then {at}");
        last = at;
    }
    assert!((last - rest.0).abs() < 0.5, "the underline comes to rest under the first tab: {last} {rest:?}");
}

/// What a ribbon strip of the six tabs with two end items shows in a room `room` wide: the tabs on the strip with their
/// widths, whether each end item paints its label, each end item's width, and whether the overflow button is there.
struct EndView {
    tabs: Vec<(&'static str, f32)>,
    share_label: bool,
    comments_label: bool,
    share: f32,
    comments: f32,
    overflow: bool,
}

impl EndView {
    fn shows(&self, name: &str) -> bool {
        self.tabs.iter().any(|(shown, _)| *shown == name)
    }
}

fn end_view(room: f32) -> EndView {
    use craft_behavior::IconId;
    use craft_ui::contract::Entry;
    use craft_ui::runtime::commands::{CommandRef, EditCommands};
    use craft_ui::tabs::StripEnd;
    let rows: [Entry<CommandRef>; 1] = [Entry::new(EditCommands::Paste.into(), "Show comments")];
    let items =
        [StripEnd::command("Share", IconId::new("link").into(), EditCommands::Copy), StripEnd::menu("Comments", IconId::new("list").into(), &rows)];
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        ui.set_max_width(room);
        let keys: Vec<usize> = (0..RIBBON.len()).collect();
        let source = keyed(&keys, |key: &usize| *key);
        let strip = TabStrip::new("Ribbon").kind(TabKind::Ribbon).shown(1).roles(ribbon_role).trailing(&items);
        let _ = strip.show_items(ui, &source, &mut |key, _| Tab::new(RIBBON[*key]).role(ribbon_role(key)));
    };
    frames.idle(3, &mut show);
    let tree = frames.tree();
    let painted = |name: &str| frames.texts().iter().any(|text| text.text == name);
    let buttons = tree.with_role(Role::BUTTON);
    let width = |name: &str| {
        buttons.iter().find(|key| tree.name_of(**key) == Some(name)).and_then(|key| tree.bounds_of(*key)).map_or(0.0, |rect| rect.width())
    };
    EndView {
        tabs: RIBBON.iter().filter_map(|name| tab_rects(&tree, name).first().map(|rect| (*name, rect.width()))).collect(),
        share_label: painted("Share"),
        comments_label: painted("Comments"),
        share: width("Share"),
        comments: width("Comments"),
        overflow: buttons.iter().any(|key| !matches!(tree.name_of(*key), Some("Share" | "Comments"))),
    }
}

/// As the room narrows, the end items drop their labels, the last one first, before any tab overflows; then the tabs
/// overflow while the items keep their icons. The shown tab and the contextual tab stay on the strip while a plain tab
/// overflows, and the contextual tab gives way only to plain tabs narrower than itself.
#[trial]
fn end_items_drop_their_labels_before_a_tab_overflows() {
    let wide = end_view(2000.0);
    assert_eq!(wide.tabs.len(), RIBBON.len(), "every tab fits a wide room");
    assert!(wide.share_label && wide.comments_label && !wide.overflow, "a wide room shows both labels and no overflow");
    let table = wide.tabs.iter().find(|(name, _)| *name == RIBBON[TABLE]).map_or(0.0, |&(_, width)| width);
    let (mut comments_only, mut all_short, mut kept) = (false, false, false);
    // A coarse sweep from the width that holds every tab and both labels down to a room that overflows most tabs;
    // each stage of the order lasts for several steps.
    const STEP: f32 = 16.0;
    const FLOOR: f32 = 200.0;
    let top = wide.tabs.iter().map(|&(_, width)| width).sum::<f32>() + wide.share + wide.comments;
    for step in 0..=((top + STEP - FLOOR) / STEP) as usize {
        let room = top + STEP - step as f32 * STEP;
        let view = end_view(room);
        assert!(view.share_label || !view.comments_label, "Comments drops its label before Share in {room}");
        assert!(view.share > 0.0 && view.comments > 0.0, "the end items stay in {room}");
        if !view.comments_label {
            assert!(view.comments < wide.comments - 0.5, "an item without its label is narrower in {room}");
        }
        let all_tabs = view.tabs.len() == RIBBON.len();
        assert_eq!(view.overflow, !all_tabs, "the overflow button is there only while a tab overflows in {room}");
        if all_tabs {
            comments_only |= view.share_label && !view.comments_label;
            all_short |= !view.share_label && !view.comments_label;
            continue;
        }
        assert!(!view.share_label && !view.comments_label, "both items are icon only before a tab overflows in {room}");
        assert!(view.shows(RIBBON[1]), "the shown tab stays in {room}");
        if view.shows(RIBBON[TABLE]) {
            kept = true;
        } else {
            let wider = view.tabs.iter().filter(|(name, _)| *name != RIBBON[1]).find(|&&(_, width)| width >= table);
            assert!(wider.is_none(), "the contextual tab gives way only to narrower plain tabs in {room}: {:?}", view.tabs);
        }
    }
    assert!(comments_only, "a room shows Share whole and Comments icon only with every tab");
    assert!(all_short, "a room shows both items icon only with every tab");
    assert!(kept, "a room keeps the contextual tab while a plain tab overflows");
}

/// A ribbon strip leaves the room after its last end item that it leaves before its first tab, so an end item does not
/// touch the strip's end edge, in a wide room and a narrow one (storytold/wordcraft#7164).
#[trial]
fn the_last_end_item_keeps_an_inset_from_the_strip_end() {
    use craft_behavior::IconId;
    use craft_ui::runtime::commands::EditCommands;
    use craft_ui::tabs::StripEnd;
    for room in [2000.0, 600.0, 300.0] {
        let items = [StripEnd::command("Share", IconId::new("link").into(), EditCommands::Copy)];
        let edges = Cell::new((0.0, 0.0));
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| {
            ui.set_max_width(room);
            edges.set((ui.max_rect().left(), ui.max_rect().right()));
            let keys: Vec<usize> = (0..RIBBON.len()).collect();
            let source = keyed(&keys, |key: &usize| *key);
            let strip = TabStrip::new("Ribbon").kind(TabKind::Ribbon).shown(1).roles(ribbon_role).trailing(&items);
            let _ = strip.show_items(ui, &source, &mut |key, _| Tab::new(RIBBON[*key]).role(ribbon_role(key)));
        };
        frames.idle(3, &mut show);
        let tree = frames.tree();
        let (left, right) = edges.get();
        let share = tree
            .with_role(Role::BUTTON)
            .iter()
            .find(|key| tree.name_of(**key) == Some("Share"))
            .and_then(|key| tree.bounds_of(*key))
            .expect("the Share item is on the strip");
        let lead = tab_rects(&tree, RIBBON[0]).first().expect("the first tab is on the strip").left() - left;
        assert!(lead > 0.5, "the strip leads in {room}: {lead}");
        assert!(
            right - share.right() >= lead - 0.5,
            "the end item keeps the lead's inset at the end in {room}: {} against {lead}",
            right - share.right()
        );
    }
}

/// The overflow button of a ribbon strip ends before its first end item, so the two hit areas do not overlap
/// (storytold/wordcraft#7164).
#[trial]
fn the_overflow_button_ends_before_the_first_end_item() {
    use craft_behavior::IconId;
    use craft_ui::runtime::commands::EditCommands;
    use craft_ui::tabs::StripEnd;
    let mut overflowed = false;
    for room in [300.0, 400.0, 500.0] {
        let items = [StripEnd::command("Share", IconId::new("link").into(), EditCommands::Copy)];
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| {
            ui.set_max_width(room);
            let keys: Vec<usize> = (0..RIBBON.len()).collect();
            let source = keyed(&keys, |key: &usize| *key);
            let strip = TabStrip::new("Ribbon").kind(TabKind::Ribbon).shown(1).roles(ribbon_role).trailing(&items);
            let _ = strip.show_items(ui, &source, &mut |key, _| Tab::new(RIBBON[*key]).role(ribbon_role(key)));
        };
        frames.idle(3, &mut show);
        let tree = frames.tree();
        let bounds =
            |name: &str| tree.with_role(Role::BUTTON).iter().find(|key| tree.name_of(**key) == Some(name)).and_then(|key| tree.bounds_of(*key));
        let Some(more) = bounds("More tabs") else { continue };
        overflowed = true;
        let share = bounds("Share").expect("the Share item is on the strip");
        assert!(more.right() <= share.left() + 0.01, "More tabs ends before Share in {room}: {} against {}", more.right(), share.left());
    }
    assert!(overflowed, "a narrow room overflows the tabs");
}

/// The width of the one end item, named "Comments", of a ribbon strip in a wide room: a menu item when `menu`, else a
/// command item with the same label and icon.
fn comments_width(menu: bool) -> f32 {
    use craft_behavior::IconId;
    use craft_ui::contract::Entry;
    use craft_ui::runtime::commands::{CommandRef, EditCommands};
    use craft_ui::tabs::StripEnd;
    let rows: [Entry<CommandRef>; 1] = [Entry::new(EditCommands::Paste.into(), "Show comments")];
    let item = if menu {
        StripEnd::menu("Comments", IconId::new("list").into(), &rows)
    } else {
        StripEnd::command("Comments", IconId::new("list").into(), EditCommands::Copy)
    };
    let items = [item];
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        ui.set_max_width(2000.0);
        let keys: Vec<usize> = (0..RIBBON.len()).collect();
        let source = keyed(&keys, |key: &usize| *key);
        let strip = TabStrip::new("Ribbon").kind(TabKind::Ribbon).shown(1).roles(ribbon_role).trailing(&items);
        let _ = strip.show_items(ui, &source, &mut |key, _| Tab::new(RIBBON[*key]).role(ribbon_role(key)));
    };
    frames.idle(3, &mut show);
    let tree = frames.tree();
    let buttons = tree.with_role(Role::BUTTON);
    buttons.iter().find(|key| tree.name_of(**key) == Some("Comments")).and_then(|key| tree.bounds_of(*key)).map_or(0.0, |rect| rect.width())
}

/// An end item that opens a menu shows the chevron of a menu button after its label, as every button that opens a
/// menu does; an item that runs a command shows none, so the menu item is wider by the chevron.
#[trial]
fn a_menu_end_item_shows_the_menu_chevron() {
    let (menu, command) = (comments_width(true), comments_width(false));
    assert!(command > 0.0, "the command item shows");
    assert!(menu > command + 4.0, "the menu item is wider by its chevron: {menu} against {command}");
}

#[trial]
fn alt_down_on_an_overflowing_tab_opens_more_tabs_beside_an_end_menu() {
    use craft_behavior::IconId;
    use craft_ui::contract::Entry;
    use craft_ui::runtime::commands::{CommandRef, EditCommands};
    use craft_ui::tabs::StripEnd;
    use craft_ui::testing::access::focused_key;

    let mut fixture = Fixture::new(|ui| {
        let rows: [Entry<CommandRef>; 1] = [Entry::new(EditCommands::Paste.into(), "Show comments")];
        let items = [StripEnd::menu("Comments", IconId::new("list").into(), &rows)];
        let keys: Vec<_> = (0..RIBBON.len()).collect();
        let source = keyed(&keys, |key: &usize| *key).with_text(|key| std::borrow::Cow::Borrowed(RIBBON[*key]));
        let strip = TabStrip::new("Ribbon").kind(TabKind::Ribbon).shown(1).trailing(&items);
        let _ = strip.show_items(ui, &source, &mut |key, _| Tab::new(RIBBON[*key]));
    });
    fixture.room(egui::vec2(240.0, 120.0)).settle();
    let hidden = RIBBON.iter().copied().find(|name| fixture.by_label(name).is_none()).expect("a tab needs the overflow menu");
    let comments = fixture.by_label("Comments").expect("the trailing menu button");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let tab_focus = fixture.focused_stop().expect("the tab strip has keyboard focus");
    let menu_has_focus = |fixture: &Fixture| {
        matches!(
            fixture.tree().role_of(focused_key(fixture.tree())),
            Some(Role::MENU | Role::MENU_ITEM | Role::MENU_ITEM_CHECK_BOX | Role::MENU_ITEM_RADIO)
        )
    };

    fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
    assert!(fixture.by_label(hidden).is_some(), "Alt+Down on the tabs opens the overflow menu");
    assert!(fixture.by_label("Show comments").is_none(), "the trailing menu stays closed");
    assert!(menu_has_focus(&fixture), "focus enters the overflow menu");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(fixture.by_label(hidden).is_none(), "Escape closes the overflow menu");
    assert_eq!(fixture.focused_stop(), Some(tab_focus), "Escape restores focus to the tabs");

    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(focused_key(fixture.tree()), comments.node, "Tab reaches the trailing menu button");
    fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
    assert!(fixture.by_label("Show comments").is_some(), "Alt+Down opens the trailing menu when its button has focus");
    assert!(menu_has_focus(&fixture), "focus enters the trailing menu");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(fixture.by_label("Show comments").is_none(), "Escape closes the trailing menu");
    assert_eq!(focused_key(fixture.tree()), comments.node, "Escape restores focus to the trailing menu button");
}

/// The lead moves a strip reported, in order.
type Moves = Rc<RefCell<Vec<usize>>>;

/// A strip of `kind` over `names` that lists the keys `listed` holds and shows the tab `shown` holds, applying its
/// selection changes and its overflow picks to `shown` as a host does; returns the fixture and the lead moves it reports.
fn host_rig(kind: TabKind, names: &'static [&'static str], listed: Rc<RefCell<Vec<usize>>>, shown: Rc<Cell<usize>>) -> (Fixture, Moves) {
    host_rig_with(kind, names, listed, shown, None)
}

/// `host_rig` whose host, when `deferred` is given, records the overflow picks there instead of applying them.
fn host_rig_with(
    kind: TabKind,
    names: &'static [&'static str],
    listed: Rc<RefCell<Vec<usize>>>,
    shown: Rc<Cell<usize>>,
    deferred: Option<Moves>,
) -> (Fixture, Moves) {
    let moves = Moves::default();
    let seen = moves.clone();
    let fixture = Fixture::new(move |ui| {
        let keys = listed.borrow().clone();
        let source = keyed(&keys, |key: &usize| *key).with_text(|key| std::borrow::Cow::Borrowed(names[*key]));
        let out = TabStrip::new("Panels").kind(kind).shown(shown.get()).show_items(ui, &source, &mut |key, _| Tab::new(names[*key]));
        for event in &out.response.events {
            match event {
                CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } => {
                    if let Some(key) = keys.last() {
                        shown.set(*key);
                    }
                }
                CollectionEvent::LeadMoved { key, .. } => seen.borrow_mut().push(*key),
                _ => {}
            }
        }
        if let Some(key) = out.picked {
            match &deferred {
                Some(picks) => picks.borrow_mut().push(key),
                None => shown.set(key),
            }
        }
    });
    (fixture, moves)
}

/// A tab picked from the overflow menu with the keyboard takes the keyboard and the accessibility focus, as a click
/// on a tab does: Space then keeps it shown. Escape from the menu leaves the keyboard on the tab it was on.
#[trial]
fn a_tab_picked_from_the_overflow_menu_takes_the_keyboard() {
    use craft_ui::testing::access::focused_key;
    let (listed, shown) = (Rc::new(RefCell::new((0..PANELS.len()).collect::<Vec<_>>())), Rc::new(Cell::new(1_usize)));
    let (mut fixture, _) = host_rig(TabKind::Panel, &PANELS, listed, shown.clone());
    fixture.room(egui::vec2(200.0, 120.0)).settle();
    assert!(PANELS.iter().any(|name| fixture.by_label(name).is_none()), "a tab needs the overflow menu");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let tab = |fixture: &Fixture, at: usize| fixture.by_label(PANELS[at]).unwrap_or_else(|| panic!("the tab {}", PANELS[at])).node;
    assert_eq!(focused_key(fixture.tree()), tab(&fixture, 1), "Tab puts the accessibility focus on the shown tab");

    fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(focused_key(fixture.tree()), tab(&fixture, 1), "Escape leaves the accessibility focus on the tab it was on");

    fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    let picked = shown.get();
    assert_ne!(picked, 1, "Enter in the overflow menu shows the tab it picks");
    assert_eq!(focused_key(fixture.tree()), tab(&fixture, picked), "the picked tab takes the accessibility focus");
    fixture.key(Key::Space, Modifiers::NONE).settle();
    assert_eq!(shown.get(), picked, "Space on the strip keeps the picked tab shown");
}

/// Picking the checked tab in More tabs moves the keyboard back from another tab without changing the shown tab:
/// Space on the strip keeps the picked tab shown.
#[trial]
fn the_shown_tab_picked_from_the_overflow_menu_takes_the_keyboard() {
    use craft_ui::testing::access::focused_key;
    let (listed, shown) = (Rc::new(RefCell::new((0..PANELS.len()).collect::<Vec<_>>())), Rc::new(Cell::new(1_usize)));
    let (mut fixture, moves) = host_rig(TabKind::Document, &PANELS, listed, shown.clone());
    fixture.room(egui::vec2(240.0, 120.0)).settle();
    assert!(PANELS.iter().any(|name| fixture.by_label(name).is_none()), "a tab needs the overflow menu");
    let other = fixture.by_label(PANELS[0]).expect("another visible tab").node;
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    fixture.key(Key::ArrowLeft, Modifiers::NONE).settle();
    assert_eq!(focused_key(fixture.tree()), other, "the arrow moves the keyboard to another visible tab");
    assert_eq!(moves.borrow().last(), Some(&0), "the strip reports the arrow's lead move");
    assert_eq!(shown.get(), 1, "the arrow keeps the shown tab");

    fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
    fixture.key(Key::Home, Modifiers::NONE).settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    let row = focused_key(fixture.tree());
    assert_eq!(fixture.tree().name_of(row), Some(PANELS[1]), "the keyboard reaches the shown tab's menu row");
    assert_eq!(fixture.tree().toggled_of(row), Some(craft_behavior::Mixed::Same(true)), "the shown tab's menu row is checked");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(shown.get(), 1, "picking the checked row keeps its tab shown");
    fixture.key(Key::Space, Modifiers::NONE).settle();
    assert_eq!(shown.get(), 1, "Space keeps the tab picked from the checked row shown");
}

/// A host that defers a pick of another overflow tab keeps its shown tab and the keyboard lead the arrows leave.
#[trial]
fn a_deferred_overflow_pick_keeps_the_keyboard_lead() {
    use craft_ui::testing::access::focused_key;
    let (listed, shown) = (Rc::new(RefCell::new((0..PANELS.len()).collect::<Vec<_>>())), Rc::new(Cell::new(1_usize)));
    let picks = Moves::default();
    let (mut fixture, moves) = host_rig_with(TabKind::Document, &PANELS, listed, shown.clone(), Some(picks.clone()));
    fixture.room(egui::vec2(240.0, 120.0)).settle();
    assert!(PANELS.iter().any(|name| fixture.by_label(name).is_none()), "a tab needs the overflow menu");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    fixture.key(Key::ArrowLeft, Modifiers::NONE).settle();
    assert_eq!(moves.borrow().last(), Some(&0), "the arrow moves the lead to another tab");
    assert_eq!(shown.get(), 1, "the arrow keeps the shown tab");
    moves.borrow_mut().clear();

    fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
    fixture.key(Key::Home, Modifiers::NONE).settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(fixture.tree().name_of(focused_key(fixture.tree())), Some(PANELS[2]), "the menu focuses a third tab");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*picks.borrow(), [2], "Enter in the menu picks the third tab");
    assert_eq!(shown.get(), 1, "the host defers the overflow pick");
    assert!(moves.borrow().is_empty(), "the deferred pick moves no lead: {:?}", moves.borrow());
    assert_eq!(focused_key(fixture.tree()), fixture.by_label(PANELS[0]).expect("the arrow's tab").node, "focus stays on the arrow's tab");
    fixture.key(Key::Space, Modifiers::NONE).settle();
    assert_eq!(shown.get(), 0, "Space shows the tab the arrow leaves as the lead");
}

/// A tab the host shows before the source lists it takes the keyboard when it enters the source, and again when it
/// leaves the source and comes back: Space keeps it shown.
#[trial]
fn a_shown_tab_takes_the_keyboard_when_the_source_lists_it() {
    let (listed, shown) = (Rc::new(RefCell::new(vec![0_usize, 1])), Rc::new(Cell::new(0_usize)));
    let (mut fixture, _) = host_rig(TabKind::Document, &TITLES, listed.clone(), shown.clone());
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();

    shown.set(2);
    fixture.frame(Vec::new());
    assert!(fixture.by_label(TITLES[2]).is_none(), "the shown tab is not listed yet");
    listed.borrow_mut().push(2);
    fixture.frame(Vec::new());
    assert!(fixture.by_label(TITLES[2]).is_some(), "the source lists the shown tab in the next frame");
    fixture.key(Key::Space, Modifiers::NONE).settle();
    assert_eq!(shown.get(), 2, "Space keeps the shown tab that enters the source");

    listed.borrow_mut().retain(|&key| key != 2);
    fixture.frame(Vec::new());
    listed.borrow_mut().push(2);
    fixture.frame(Vec::new());
    fixture.key(Key::Space, Modifiers::NONE).settle();
    assert_eq!(shown.get(), 2, "Space keeps the shown tab that leaves the source and comes back");
}

/// A tab the host shows by other means than the strip (a shortcut or a command) takes the keyboard, from the frame it is
/// shown in, so Space on the strip keeps it shown; the arrows still move the keyboard alone.
#[trial]
fn a_tab_the_host_shows_takes_the_keyboard() {
    let (listed, shown) = (Rc::new(RefCell::new(vec![0_usize, 1, 2])), Rc::new(Cell::new(0_usize)));
    let (mut fixture, _) = host_rig(TabKind::Document, &TITLES, listed, shown.clone());
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();

    // The key comes in the same frame as the host's change.
    shown.set(2);
    fixture.key(Key::Space, Modifiers::NONE).settle();
    assert_eq!(shown.get(), 2, "Space keeps the tab a command showed");

    fixture.key(Key::ArrowLeft, Modifiers::NONE).settle();
    assert_eq!(shown.get(), 2, "an arrow shows no other tab");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(shown.get(), 1, "Enter shows the tab the arrow moved to");
}

/// Hiding the strip preserves the keyboard lead while the host keeps the same tab shown.
#[trial]
fn a_hidden_strip_keeps_the_keyboard_lead_when_it_returns() {
    use craft_ui::testing::access::focused_key;
    let visible = Rc::new(Cell::new(true));
    let shown = Rc::new(Cell::new(0_usize));
    let showing = visible.clone();
    let now = shown.clone();
    let mut fixture = Fixture::new(move |ui| {
        if !showing.get() {
            return;
        }
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key).with_text(|key| std::borrow::Cow::Borrowed(TITLES[*key]));
        let out = TabStrip::new("Documents").kind(TabKind::Document).shown(now.get()).show_items(ui, &source, &mut |key, _| Tab::new(TITLES[*key]));
        for event in &out.response.events {
            if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
                && let Some(key) = keys.last()
            {
                now.set(*key);
            }
        }
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(focused_key(fixture.tree()), fixture.by_label(TITLES[0]).expect("the shown tab").node);
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    assert_eq!(focused_key(fixture.tree()), fixture.by_label(TITLES[1]).expect("the arrow's tab").node);
    assert_eq!(shown.get(), 0, "the arrow keeps the shown tab");

    visible.set(false);
    // Sixty frames exceed the shown slots' three-pass and half-second eviction grace.
    fixture.idle(60);
    assert!(fixture.by_label("Documents").is_none(), "the strip is hidden");
    visible.set(true);
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(shown.get(), 1, "Enter shows the tab the arrow moves to before the strip is hidden");
}

/// A disabled tab the host shows takes the keyboard and accessibility focus once it is enabled; Space keeps it shown.
#[trial]
fn a_disabled_tab_the_host_shows_takes_the_keyboard_once_enabled() {
    use craft_behavior::{DisplayOrder, ItemSource};
    use craft_ui::testing::access::focused_key;
    use std::borrow::Cow;
    struct Source(Rc<Cell<bool>>);
    impl DisplayOrder<usize> for Source {
        fn len(&self) -> usize {
            TITLES.len()
        }
        fn key(&self, at: usize) -> usize {
            at
        }
        fn enabled(&self, at: usize) -> bool {
            at != 2 || self.0.get()
        }
        fn text(&self, at: usize) -> Option<Cow<'_, str>> {
            Some(Cow::Borrowed(TITLES[at]))
        }
    }
    impl ItemSource<usize> for Source {}
    let enabled = Rc::new(Cell::new(false));
    let source = Source(enabled.clone());
    let shown = Rc::new(Cell::new(0_usize));
    let now = shown.clone();
    let mut fixture = Fixture::new(move |ui| {
        let out = TabStrip::new("Documents").kind(TabKind::Document).shown(now.get()).show_items(ui, &source, &mut |key, _| Tab::new(TITLES[*key]));
        for event in &out.response.events {
            if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
                && let Some(key) = keys.last()
            {
                now.set(*key);
            }
        }
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let first = fixture.by_label(TITLES[0]).expect("the first tab").node;
    assert_eq!(focused_key(fixture.tree()), first, "Tab puts the accessibility focus on the shown tab");
    shown.set(2);
    fixture.settle();
    assert_eq!(focused_key(fixture.tree()), first, "the disabled tab does not take the accessibility focus");
    enabled.set(true);
    fixture.settle();
    let enabled_tab = fixture.by_label(TITLES[2]).expect("the enabled tab").node;
    assert_eq!(focused_key(fixture.tree()), enabled_tab, "the enabled shown tab takes the accessibility focus");
    fixture.key(Key::Space, Modifiers::NONE).settle();
    assert_eq!(shown.get(), 2, "Space keeps the shown tab once it is enabled");
}

/// A section header the host shows takes the keyboard and accessibility focus once it is a tab; Space keeps it shown.
#[trial]
fn a_section_header_the_host_shows_takes_the_keyboard_once_it_is_a_tab() {
    use craft_behavior::{DisplayOrder, ItemSource};
    use craft_ui::testing::access::focused_key;
    use std::borrow::Cow;
    struct Source(Rc<Cell<bool>>);
    impl DisplayOrder<usize> for Source {
        fn len(&self) -> usize {
            TITLES.len()
        }
        fn key(&self, at: usize) -> usize {
            at
        }
        fn is_section(&self, at: usize) -> bool {
            at == 2 && self.0.get()
        }
        fn text(&self, at: usize) -> Option<Cow<'_, str>> {
            Some(Cow::Borrowed(TITLES[at]))
        }
    }
    impl ItemSource<usize> for Source {}
    let header = Rc::new(Cell::new(true));
    let source = Source(header.clone());
    let shown = Rc::new(Cell::new(0_usize));
    let now = shown.clone();
    let mut fixture = Fixture::new(move |ui| {
        let out = TabStrip::new("Documents").kind(TabKind::Document).shown(now.get()).show_items(ui, &source, &mut |key, _| Tab::new(TITLES[*key]));
        for event in &out.response.events {
            if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
                && let Some(key) = keys.last()
            {
                now.set(*key);
            }
        }
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let first = fixture.by_label(TITLES[0]).expect("the first tab").node;
    assert_eq!(focused_key(fixture.tree()), first, "Tab puts the accessibility focus on the shown tab");
    shown.set(2);
    fixture.settle();
    assert_eq!(focused_key(fixture.tree()), first, "the section header does not take the accessibility focus");
    header.set(false);
    fixture.settle();
    let tab = fixture.by_label(TITLES[2]).expect("the regular tab").node;
    assert_eq!(focused_key(fixture.tree()), tab, "the shown key takes the accessibility focus once it is a tab");
    fixture.key(Key::Space, Modifiers::NONE).settle();
    assert_eq!(shown.get(), 2, "Space keeps the shown key once it is a tab");
}

/// When the shown tab closes and the host shows another tab than the one now in its place, that tab takes the
/// keyboard, so Enter on the strip keeps it shown; the strip reports no keyboard move to the tab in the closed one's
/// place.
#[trial]
fn the_tab_the_host_shows_when_the_shown_tab_closes_takes_the_keyboard() {
    let (listed, shown) = (Rc::new(RefCell::new(vec![0_usize, 1, 2])), Rc::new(Cell::new(0_usize)));
    let (mut fixture, moves) = host_rig(TabKind::Document, &TITLES, listed.clone(), shown.clone());
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(shown.get(), 2, "Enter shows the tab the arrows moved to");

    moves.borrow_mut().clear();
    listed.borrow_mut().retain(|&key| key != 2);
    shown.set(0);
    fixture.settle();
    assert!(!moves.borrow().contains(&1), "no keyboard move to the tab in the closed tab's place is reported: {:?}", moves.borrow());
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(shown.get(), 0, "Enter keeps the tab the host showed when the shown tab closed");
}

/// A contextual tab the source drops fades out at its slot: while it fades it has no node, a click on its slot
/// selects nothing and the overflow menu does not list it; once the fade ends it is not painted. A frame of two
/// passes paints the fade as one does. A contextual tab that comes back is hit from its first frame.
#[trial]
fn a_contextual_tab_that_leaves_is_not_hit_or_listed_while_it_fades() {
    let (listed, discard) = (Rc::new(Cell::new(true)), Rc::new(Cell::new(false)));
    let picked = Rc::new(RefCell::new(Vec::new()));
    let shown = Rc::new(Cell::new(1_usize));
    let (lists, asks, seen, now) = (listed.clone(), discard.clone(), picked.clone(), shown.clone());
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<usize> = (0..RIBBON.len()).filter(|&key| key != TABLE || lists.get()).collect();
        // The strip names its overflow entries and its fading tabs by the source's text.
        let source = keyed(&keys, |key: &usize| *key).with_text(|key| std::borrow::Cow::Borrowed(RIBBON[*key]));
        let strip = TabStrip::new("Ribbon").kind(TabKind::Ribbon).shown(now.get()).roles(ribbon_role);
        let out = strip.show_items(ui, &source, &mut |key, _| Tab::new(RIBBON[*key]).role(ribbon_role(key)));
        for event in &out.response.events {
            if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
                && let Some(key) = keys.last()
            {
                seen.borrow_mut().push(*key);
                now.set(*key);
            }
        }
        if asks.get() && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the trial runs the frame twice");
        }
    });
    fixture.room(egui::Vec2::new(640.0, 120.0)).settle();
    let home = fixture.by_label(RIBBON[1]).expect("the shown tab's node").rect;
    let table = fixture.by_label(RIBBON[TABLE]).expect("the contextual tab's node").rect;
    // A room for the shown tab, the contextual tab and the overflow button: plain tabs overflow.
    let room = home.width() + table.width() + 2.0 * home.height();
    fixture.room(egui::Vec2::new(room, 120.0)).settle();
    let hidden: Vec<&str> = RIBBON.iter().copied().filter(|name| tab_rects(fixture.tree(), name).is_empty()).collect();
    assert!(!hidden.is_empty(), "a plain tab overflows in {room}");
    let table = tab_rect(fixture.tree(), RIBBON[TABLE]);
    fixture.key(Key::Tab, Modifiers::NONE);

    listed.set(false);
    discard.set(true);
    fixture.frame(Vec::new());
    discard.set(false);
    assert_eq!(fixture.passes(), 2, "the frame the tab leaves in runs two passes");
    let painted = |fixture: &Fixture| fixture.texts().iter().any(|text| text.text == RIBBON[TABLE]);
    // Checked only in frames that paint the fade: the fade is the Open motion, so the clicks below may outlast it.
    let still = |fixture: &Fixture| hidden.iter().all(|name| tab_rects(fixture.tree(), name).is_empty());
    assert!(painted(&fixture), "the departed tab fades at its slot after a frame of two passes");
    assert!(fixture.by_label(RIBBON[TABLE]).is_none(), "the departed tab has no node");
    assert!(still(&fixture), "no plain tab moves into the slot while the departed tab fades: {hidden:?}");

    fixture.key(Key::ArrowDown, Modifiers::ALT);
    assert!(hidden.iter().all(|name| fixture.by_label(name).is_some()), "the overflow menu is open and lists the plain tabs: {hidden:?}");
    assert!(fixture.by_label(RIBBON[TABLE]).is_none(), "the overflow menu does not list the departed tab");
    assert!(painted(&fixture), "the departed tab is still fading");
    fixture.key(Key::Escape, Modifiers::NONE);
    assert!(painted(&fixture) && still(&fixture), "no plain tab moves into the slot while the departed tab fades: {hidden:?}");

    picked.borrow_mut().clear();
    fixture.click_at(table.center());
    assert!(picked.borrow().is_empty(), "a click on the departed tab's slot selects nothing: {:?}", picked.borrow());
    fixture.idle(30);
    assert!(!painted(&fixture), "the departed tab is gone once the fade ends");
    assert!(hidden.iter().any(|name| !tab_rects(fixture.tree(), name).is_empty()), "the strip refits once the exit ends: {hidden:?}");

    listed.set(true);
    fixture.frame(Vec::new());
    let back = fixture.by_label(RIBBON[TABLE]).expect("a contextual tab that enters has a node once listed");
    fixture.click(&back);
    assert_eq!(shown.get(), TABLE, "a click on the entering tab shows it");
}

/// A document tab dragged from one strip onto another strip's tab, or onto a strip with no tabs at all (every document
/// in windows of its own), is dropped into that strip: the drop says which tab it landed on, none on an empty strip.
#[trial]
fn a_tab_dropped_on_another_strip_lands_there_even_with_no_tabs() {
    use craft_ui::tabs::{DocumentTab, DocumentTabs, DocumentTabsEvent};
    for others in [vec![DocumentTab::new(2_usize, "Three")], Vec::new()] {
        let tabs = [DocumentTab::new(0_usize, "One"), DocumentTab::new(1, "Two")];
        let (seen, strip) = (RefCell::new(Vec::new()), Cell::new(Rect::NOTHING));
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| {
            let _ = DocumentTabs::new("Main", &tabs).selected(0).reorderable(true).show(ui);
            ui.add_space(40.0);
            let out = DocumentTabs::new("Window", &others).reorderable(true).show(ui);
            strip.set(out.response.rect);
            seen.borrow_mut().extend(out.events);
        };
        frames.idle(2, &mut show);
        let tree = frames.tree();
        let from = tab_rect(&tree, "One").center();
        let to = if others.is_empty() { strip.get().center() } else { tab_rect(&tree, "Three").center() };
        frames.frame(vec![moved(from)], &mut show);
        frames.frame(vec![press(from)], &mut show);
        for step in 1..=6 {
            frames.frame(vec![moved(from.lerp(to, step as f32 / 6.0))], &mut show);
        }
        frames.frame(vec![release(to)], &mut show);
        frames.idle(1, &mut show);
        let over = seen.borrow().iter().find_map(|event| match event {
            DocumentTabsEvent::DroppedInto { documents, over, .. } if documents.as_slice() == [0] => Some(*over),
            _ => None,
        });
        let wanted = others.first().map(|tab| tab.id);
        assert_eq!(over, Some(wanted), "the tab dropped on {wanted:?} lands in the other strip: {:?}", seen.borrow());
    }
}

/// Whether a frame filled a rect as wide as `tab` over its middle: the fill of a tab's surface.
fn filled_over(shapes: &[egui::Shape], tab: Rect) -> bool {
    shapes.iter().any(|shape| match shape {
        egui::Shape::Rect(rect) => rect.fill.a() > 0 && rect.rect.contains(tab.center()) && (rect.rect.width() - tab.width()).abs() <= 1.0,
        _ => false,
    })
}

/// The horizontal lines a frame drew across `tab`, as their left and right x.
fn lines_over(shapes: &[egui::Shape], tab: Rect) -> Vec<(f32, f32)> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Path(path) if !path.closed && path.points.len() == 2 => {
                let (a, b) = (path.points[0], path.points[1]);
                let (left, right) = (a.x.min(b.x), a.x.max(b.x));
                let across = (a.y - b.y).abs() < 0.01 && tab.y_range().contains(a.y) && left < tab.right() && right > tab.left();
                across.then_some((left, right))
            }
            _ => None,
        })
        .collect()
}

/// Panel tabs in the underline look (FilmCraft's) mark the shown tab by an underline under its label, with no fill: a
/// plain panel strip fills the shown tab, an underlined one lines the shown tab alone and fills neither tab.
#[trial]
fn underlined_panel_tabs_underline_the_shown_label_and_fill_no_tab() {
    use craft_ui::tabs::PanelTabLook;
    let frame = |look: PanelTabLook| {
        let mut fixture = Fixture::new(move |ui| {
            let keys = [0_usize, 1];
            let source = keyed(&keys, |key: &usize| *key);
            let strip = TabStrip::new("Panels").kind(TabKind::Panel).panel_look(look).shown(1);
            let _ = strip.show_items(ui, &source, &mut |key, _| Tab::new(TITLES[*key]));
        });
        fixture.room(egui::Vec2::new(480.0, 120.0)).settle();
        let (idle, shown) = (tab_rect(fixture.tree(), TITLES[0]), tab_rect(fixture.tree(), TITLES[1]));
        (fixture.frame_shapes(), idle, shown)
    };
    let (plain, _, plain_shown) = frame(PanelTabLook::Plain);
    assert!(filled_over(&plain, plain_shown), "a plain strip fills its shown tab {plain_shown:?}");
    let (shapes, idle, shown) = frame(PanelTabLook::Underline);
    assert!(!filled_over(&shapes, shown) && !filled_over(&shapes, idle), "an underlined strip fills no tab: {idle:?} {shown:?}");
    let lines = lines_over(&shapes, shown);
    let inside = |(left, right): &(f32, f32)| *left >= shown.left() && *right <= shown.right() && right > left;
    assert!(lines.len() == 1 && lines.iter().all(inside), "one underline lies under the shown tab {shown:?}: {lines:?}");
    let idle_lines = lines_over(&shapes, idle);
    assert!(idle_lines.is_empty(), "the tab that is not shown has no underline: {idle_lines:?} under {idle:?}");
}

/// Short of room, underlined panel tabs (FilmCraft's) end a cut label in an ellipsis and shrink the shown tab with the
/// others, where plain panel tabs clip their labels and keep the shown tab's whole title.
#[trial]
fn underlined_panel_tabs_short_of_room_elide_and_shrink_the_shown_tab() {
    use craft_ui::tabs::PanelTabLook;
    const LONG: [&str; 4] = ["Project", "Media Browser", "Libraries", "Effects"];
    let frame = |look: PanelTabLook| {
        let mut fixture = Fixture::new(move |ui| {
            let keys = [0_usize, 1, 2, 3];
            let source = keyed(&keys, |key: &usize| *key);
            // The shown tab is the widest, the first a shrinking strip narrows.
            let strip = TabStrip::new("Panels").kind(TabKind::Panel).panel_look(look).shown(1);
            let _ = strip.show_items(ui, &source, &mut |key, _| Tab::new(LONG[*key]));
        });
        fixture.room(egui::Vec2::new(220.0, 120.0)).settle();
        let shown = tab_rect(fixture.tree(), LONG[1]);
        let elided =
            fixture.frame_shapes().iter().any(|shape| matches!(shape, egui::Shape::Text(text) if text.galley.job.text.ends_with('\u{2026}')));
        (shown, elided)
    };
    let (plain_shown, plain_elided) = frame(PanelTabLook::Plain);
    let (shown, elided) = frame(PanelTabLook::Underline);
    assert!(!plain_elided, "plain panel tabs clip their labels with no ellipsis");
    assert!(elided, "an underlined panel tab cut short ends its label in an ellipsis");
    assert!(shown.width() < plain_shown.width(), "the shown underlined tab {shown:?} shrinks where a plain one keeps its title {plain_shown:?}");
}

/// The panel names of a block strip short of room: the shown tab ([`BLOCK_SHOWN`]) fits, the others shrink.
const BLOCK_NAMES: [&str; 4] = ["Transform", "Pathfinder", "Align", "Navigator"];
const BLOCK_SHOWN: usize = 2;

/// A strip of `look` panel tabs named [`BLOCK_NAMES`] in a room `width` points wide, at `scale` and in `direction`.
fn block_strip(look: craft_ui::tabs::PanelTabLook, width: f32, scale: f32, direction: craft_ui::runtime::env::Direction) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2, 3];
        let source = keyed(&keys, |key: &usize| *key);
        let strip = TabStrip::new("Panels").kind(TabKind::Panel).panel_look(look).shown(BLOCK_SHOWN);
        let _ = strip.show_items(ui, &source, &mut |key, _| Tab::new(BLOCK_NAMES[*key]));
    });
    fixture.scale(craft_ui::runtime::env::Scale::new(scale)).direction(direction);
    fixture.room(egui::Vec2::new(width, 120.0)).settle();
    fixture
}

/// Short of room, block panel tabs (VectorCraft's) end a cut label in an ellipsis inside the tab, where plain panel
/// tabs clip it mid-letter, and lay their tabs out as plain tabs do; a name that fits is painted whole. At every scale
/// and in both directions.
#[trial]
fn block_panel_tabs_short_of_room_end_a_cut_name_in_an_ellipsis() {
    use craft_ui::runtime::env::Direction;
    use craft_ui::tabs::PanelTabLook;
    for direction in [Direction::Ltr, Direction::Rtl] {
        for scale in [1.0_f32, 1.5, 2.0] {
            let mut block = block_strip(PanelTabLook::Block, 200.0, scale, direction);
            let plain = block_strip(PanelTabLook::Plain, 200.0, scale, direction);
            let shapes = block.frame_shapes();
            let case = format!("{direction:?} at scale {scale}");
            for name in BLOCK_NAMES {
                let (rects, plain_rects) = (tab_rects(block.tree(), name), tab_rects(plain.tree(), name));
                assert_eq!(rects, plain_rects, "{case}: the block tab {name} lies where the plain one does");
            }
            let shown = BLOCK_NAMES[BLOCK_SHOWN];
            assert!(
                block.texts().iter().any(|run| run.text == shown && !run.elided),
                "{case}: the shown tab {shown}, which fits, is painted whole: {:?}",
                block.texts()
            );
            let mut cut = 0;
            for name in BLOCK_NAMES.iter().filter(|name| **name != shown) {
                let Some(tab) = tab_rects(block.tree(), name).first().copied() else { continue };
                let Some(run) = block.texts().iter().find(|run| run.text == *name) else { continue };
                if !run.elided {
                    continue;
                }
                cut += 1;
                let painted = shapes.iter().any(|shape| {
                    matches!(shape, egui::Shape::Text(text)
                        if text.galley.job.text.strip_suffix('\u{2026}').is_some_and(|kept| !kept.is_empty() && name.starts_with(kept))
                            && tab.expand(0.5).contains_rect(text.visual_bounding_rect()))
                });
                assert!(painted, "{case}: the cut name {name} ends in an ellipsis inside its tab {tab:?}");
            }
            assert!(cut > 0, "{case}: a 200-point room cuts a name: {:?}", block.texts());
        }
    }
}

/// Hovering a block panel tab whose name is cut shows the whole name as a tooltip; a tab whose name fits shows none.
#[trial]
fn hovering_a_cut_block_tab_shows_its_whole_name() {
    use craft_ui::contract::tooltip::DELAY;
    use craft_ui::runtime::env::Direction;
    use craft_ui::tabs::PanelTabLook;
    for direction in [Direction::Ltr, Direction::Rtl] {
        let mut fixture = block_strip(PanelTabLook::Block, 200.0, 1.0, direction);
        let cut = *BLOCK_NAMES
            .iter()
            .find(|name| fixture.texts().iter().any(|run| run.text == **name && run.elided))
            .expect("a 200-point room cuts a name");
        let tab = tab_rect(fixture.tree(), cut);
        fixture.frame(vec![moved(tab.center())]).advance(DELAY).settle();
        assert!(
            fixture.texts().iter().any(|run| run.text == cut && !run.elided),
            "{direction:?}: hovering the cut tab {cut} shows its whole name: {:?}",
            fixture.texts()
        );
        let mut fixture = block_strip(PanelTabLook::Block, 200.0, 1.0, direction);
        let whole = BLOCK_NAMES[BLOCK_SHOWN];
        let tab = tab_rect(fixture.tree(), whole);
        fixture.frame(vec![moved(tab.center())]).advance(DELAY).settle();
        let count = fixture.texts().iter().filter(|run| run.text == whole).count();
        assert_eq!(count, 1, "{direction:?}: hovering the tab {whole}, which fits, shows no tooltip: {:?}", fixture.texts());
    }
}

/// Underlined panel tabs share a narrowing strip down to two letters and the ellipsis before one of them goes to the
/// overflow, as FilmCraft's crowded groups did ("Me…").
#[trial]
fn underlined_panel_tabs_shrink_to_two_letters_before_they_overflow() {
    use craft_ui::tabs::PanelTabLook;
    const LONG: [&str; 6] = ["Project", "Media Browser", "Libraries", "Info", "Effects", "Markers"];
    // Whether every tab is shown in a room `width` wide, and whether a label shows two letters and the ellipsis.
    let at = |width: f32| {
        let mut fixture = Fixture::new(move |ui| {
            let keys = [0_usize, 1, 2, 3, 4, 5];
            let source = keyed(&keys, |key: &usize| *key);
            let strip = TabStrip::new("Panels").kind(TabKind::Panel).panel_look(PanelTabLook::Underline).shown(0);
            let _ = strip.show_items(ui, &source, &mut |key, _| Tab::new(LONG[*key]));
        });
        fixture.room(egui::Vec2::new(width, 120.0)).settle();
        let all = LONG.iter().all(|title| !tab_rects(fixture.tree(), title).is_empty());
        let two = fixture.frame_shapes().iter().any(|shape| {
            matches!(shape, egui::Shape::Text(text) if text.galley.job.text.ends_with('\u{2026}') && text.galley.job.text.chars().count() == 3)
        });
        (all, two)
    };
    let narrowest = (100..=600).step_by(4).map(|width| width as f32).find(|&width| at(width).0).expect("a wide strip shows every tab");
    let (all, two) = at(narrowest);
    assert!(all && two, "at the narrowest room that shows every tab ({narrowest}) a label is down to two letters and the ellipsis");
}

/// A lone underlined panel tab in a room too narrow for its least letters paints no text at all: no ellipsis clipped to
/// a stray dot (FilmCraft's Tools panel at its narrowest).
#[trial]
fn a_panel_tab_with_no_room_for_its_least_letters_paints_no_text() {
    use craft_ui::tabs::PanelTabLook;
    let texts = |width: f32| {
        let mut fixture = Fixture::new(move |ui| {
            let keys = [0_usize];
            let source = keyed(&keys, |key: &usize| *key);
            let strip = TabStrip::new("Panels").kind(TabKind::Panel).panel_look(PanelTabLook::Underline).shown(0);
            let _ = strip.show_items(ui, &source, &mut |_, _| Tab::new("Tools"));
        });
        fixture.room(egui::Vec2::new(width, 120.0)).settle();
        fixture.frame_shapes().iter().filter(|shape| matches!(shape, egui::Shape::Text(_))).count()
    };
    assert!(texts(200.0) > 0, "a tab with room shows its label");
    assert_eq!(texts(14.0), 0, "a tab with no room for its least letters paints no text");
}

/// Document tabs in the underline look (FilmCraft's sequence tabs) mark the shown tab as underlined panel tabs do:
/// whole-title document tabs fill the shown tab, underlined ones fill neither tab and line the shown tab's label alone.
#[trial]
fn underlined_document_tabs_underline_the_shown_label_and_fill_no_tab() {
    let frame = |look: DocumentTabLook| {
        let mut fixture = Fixture::new(move |ui| {
            let keys = [0_usize, 1];
            let source = keyed(&keys, |key: &usize| *key);
            let strip = TabStrip::new("Sequences").kind(TabKind::Document).shown(1);
            let _ = strip.show_items(ui, &source, &mut |key, _| Tab::new(TITLES[*key]).closable(false));
        });
        fixture.root_value(look);
        fixture.room(egui::Vec2::new(480.0, 120.0)).settle();
        let (idle, shown) = (tab_rect(fixture.tree(), TITLES[0]), tab_rect(fixture.tree(), TITLES[1]));
        (fixture.frame_shapes(), idle, shown)
    };
    let (whole, _, whole_shown) = frame(DocumentTabLook::Whole);
    assert!(filled_over(&whole, whole_shown), "whole-title document tabs fill the shown tab {whole_shown:?}");
    let (shapes, idle, shown) = frame(DocumentTabLook::Underline);
    assert!(!filled_over(&shapes, shown) && !filled_over(&shapes, idle), "underlined document tabs fill no tab: {idle:?} {shown:?}");
    let inside = |(left, right): &(f32, f32)| *left >= shown.left() && *right <= shown.right() && right > left;
    let lines = lines_over(&shapes, shown);
    assert!(lines.len() == 1 && lines.iter().all(inside), "one underline lies under the shown tab {shown:?}: {lines:?}");
    assert!(lines_over(&shapes, idle).is_empty(), "the tab that is not shown has no underline under {idle:?}");
}

/// Large text tabs (a dialog's categories) set their labels in the strong body type and stand further apart than text tabs
/// of the strip's usual size.
#[trial]
fn large_text_tabs_have_bigger_labels_and_a_wider_gap() {
    let strip = |large: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let keys = [0_usize, 1];
            let source = keyed(&keys, |key: &usize| *key);
            let strip = TabStrip::new("Categories").kind(TabKind::Text).shown(0);
            let strip = if large { strip.large() } else { strip };
            let _ = strip.show_items(ui, &source, &mut |key, _| Tab::new(TITLES[*key]));
        });
        // A fixture's context is given its fonts without the facts text layout reads of them, so a semibold role
        // draws in the regular face there and the strong body type paints as wide as the body type. Loading the
        // suite's fonts as an app does (`fonts::load`) records that the semibold family exists, so the strong
        // labels paint in Inter SemiBold and the trial can see the stronger type.
        craft_ui::fonts::load(fixture.ctx(), craft_ui::fonts::deflated_default_definitions());
        fixture.settle();
        // Text tabs touch (the strip puts no gap between their rects); the room between them is each tab's tail
        // after its label, so the gap is measured between the painted labels, from the end of one to the start of
        // the next.
        let label = |name: &str| fixture.texts().iter().find(|line| line.text == name).expect("the label is painted").rect;
        let (first, second) = (label("One"), label("Two"));
        (second.left() - first.right(), first.width())
    };
    let ((gap, width), (large_gap, large_width)) = (strip(false), strip(true));
    assert!(large_gap > gap, "the large tabs stand further apart: {large_gap} against {gap}");
    assert!(large_width > width, "the large labels are set larger or stronger: {large_width} against {width}");
}

/// A strip of text tabs as wide as its labels shows them all, whole: the room after the last label counts for nothing.
/// A narrower strip sends a tab to the overflow menu.
#[trial]
fn text_tabs_whose_labels_fit_all_show() {
    let mut fixture = Fixture::new(|ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key);
        let _ = TabStrip::new("Views").kind(TabKind::Text).shown(0).show_items(ui, &source, &mut |key, _| Tab::new(TITLES[*key]));
    });
    fixture.room(egui::vec2(600.0, 100.0)).settle();
    let label = |fixture: &Fixture, title: &str| fixture.texts().iter().find(|run| run.text == title).map(|run| run.rect);
    let first = label(&fixture, TITLES[0]).expect("the first label shows");
    let last = label(&fixture, TITLES[2]).expect("the last label shows");
    let (start, end) = (fixture.by_label(TITLES[0]).expect("the first tab").rect.left(), last.right());

    fixture.room(egui::vec2((end - start).ceil() + 1.0, 100.0)).settle();
    assert_eq!(label(&fixture, TITLES[0]).map(|rect| rect.width()), Some(first.width()));
    assert_eq!(label(&fixture, TITLES[2]).map(|rect| rect.width()), Some(last.width()), "the last label is whole");
    let tab = fixture.by_label(TITLES[2]).expect("the last tab").rect;
    assert!(tab.right() <= start + (end - start).ceil() + 1.5, "the last tab stays inside the strip: {tab:?}");

    fixture.room(egui::vec2(end - start - last.width() / 2.0, 100.0)).settle();
    assert_eq!(label(&fixture, TITLES[2]), None, "a tab whose label does not fit goes to the menu");
}

/// A text tab that shows its icon alone keeps the room after it, so the icon stands before the middle of the tab. In a
/// strip too narrow for that room the icon stays inside the tab.
#[trial]
fn an_icon_only_text_tab_keeps_the_room_after_its_icon() {
    use craft_ui::primitives::IconSpec;
    use craft_ui::tabs::TabShows;
    let mut fixture = Fixture::new(|ui| {
        let source = keyed(&[0_usize], |key: &usize| *key);
        let _ = TabStrip::new("Views")
            .kind(TabKind::Text)
            .show_items(ui, &source, &mut |_, _| Tab::new("All the fonts").icon(IconSpec::disc()).shows(TabShows::Icon));
    });
    let shown = |fixture: &mut Fixture, room: f32| {
        fixture.room(egui::vec2(room, 100.0)).settle();
        let icon = fixture.frame_shapes().iter().find_map(|shape| match shape {
            egui::Shape::Circle(circle) => Some(circle.visual_bounding_rect()),
            _ => None,
        });
        (fixture.by_label("All the fonts").expect("the tab").rect, icon.expect("the icon is painted"))
    };
    let (tab, icon) = shown(&mut fixture, 600.0);
    assert!(icon.center().x < tab.center().x - 1.0, "{icon:?} in {tab:?}");
    let (narrow, held) = shown(&mut fixture, icon.width() + 2.0);
    assert!(narrow.width() < tab.width() && narrow.expand(0.5).contains_rect(held), "{held:?} in {narrow:?}");
}

/// A strip whose text tabs become shorter shrinks to them while a tab is in the overflow menu.
#[trial]
fn an_overflowed_text_tab_does_not_keep_the_taller_height() {
    use craft_ui::tabs::TextTabHeight;
    let mut fixture = Fixture::new(|ui| {
        let source = keyed(&[0_usize, 1, 2], |key: &usize| *key);
        let _ = TabStrip::new("Views").kind(TabKind::Text).shown(0).show_items(ui, &source, &mut |key, _| Tab::new(TITLES[*key]));
    });
    let height = |fixture: &Fixture| fixture.by_label(TITLES[0]).expect("the first tab").rect.height();
    fixture.root_value(TextTabHeight::Row).room(egui::vec2(600.0, 100.0)).settle();
    let row = height(&fixture);
    fixture.root_value(TextTabHeight::Toolbar).settle();
    assert!(height(&fixture) > row, "a toolbar's tabs are taller");
    let first = fixture.by_label(TITLES[0]).expect("the first tab").rect.width();
    fixture.room(egui::vec2(first * 2.0, 100.0)).settle();
    assert!(fixture.by_label(TITLES[2]).is_none(), "the last tab is in the menu");
    fixture.root_value(TextTabHeight::Row).settle();
    fixture.frame(Vec::new()).settle();
    assert_eq!(height(&fixture), row);
}

static LARGE_LABEL: Adjust<TabStyle> = Adjust::new("test.large-tab-label", |style, _| style.label.scale = 3.0);

/// A text tab taller than its line keeps the underline's room under a label an app made larger, as one of its line's
/// height does.
#[trial]
fn a_tall_text_tab_keeps_the_underlines_room_under_a_larger_label() {
    use craft_ui::tabs::TextTabHeight;
    let mut fixture = Fixture::new(|ui| {
        with_env(
            ui,
            |scope| _ = scope.adjust(&LARGE_LABEL),
            |ui| {
                let source = keyed(&[0_usize, 1], |key: &usize| *key);
                let _ = TabStrip::new("Views").kind(TabKind::Text).shown(0).show_items(ui, &source, &mut |key, _| Tab::new(TITLES[*key]));
            },
        );
    });
    let mut height = |tall: TextTabHeight| {
        fixture.root_value(tall).room(egui::vec2(900.0, 200.0)).settle();
        fixture.by_label(TITLES[0]).expect("the first tab").rect.height()
    };
    let line = height(TextTabHeight::Line);
    let tall = [TextTabHeight::Row, TextTabHeight::Toolbar].map(&mut height);
    assert!(tall.iter().all(|tall| *tall >= line - 0.01), "{tall:?} against {line}");
}

/// The icon trials' tabs: each tab's name and its icon.
const ICON_TABS: [(&str, &str); 5] =
    [("Folders", "folder"), ("Images", "image"), ("Search", "search"), ("Layers", "layers"), ("Settings", "settings")];

/// A strip of the five icon tabs in a room `width` wide that shows the tab a click picks.
fn icon_rig(width: f32) -> Fixture {
    let shown = Rc::new(Cell::new(0_usize));
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2, 3, 4];
        let source = keyed(&keys, |key: &usize| *key);
        let strip = TabStrip::new("Views").kind(TabKind::Icon).shown(shown.get());
        let out = strip.show_items(ui, &source, &mut |key, _| Tab::new(ICON_TABS[*key].0).icon(craft_behavior::IconId::new(ICON_TABS[*key].1)));
        for event in &out.response.events {
            if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
                && let Some(key) = keys.last()
            {
                shown.set(*key);
            }
        }
    });
    fixture.room(egui::vec2(width, 100.0)).settle();
    fixture
}

/// The icon tabs' rects, in the order the source lists them.
fn icon_pitches(fixture: &Fixture) -> Vec<Rect> {
    ICON_TABS.iter().map(|(name, _)| tab_rect(fixture.tree(), name)).collect()
}

/// The stroked outlines a frame drew inside `tab` about as high as it: an icon tab's selection edge, which goes around
/// the face that fills the tab's height, not the smaller glyph's strokes.
fn edges_in(shapes: &[egui::Shape], tab: Rect) -> Vec<Rect> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(rect) if rect.stroke.width > 0.0 => Some(rect.rect),
            egui::Shape::Path(path) if path.closed && path.stroke.width > 0.0 => Some(Rect::from_points(&path.points)),
            _ => None,
        })
        .filter(|edge| tab.expand(1.0).contains_rect(*edge) && edge.height() > tab.height() * 0.8)
        .collect()
}

/// Whether the tabs keep their order side by side with no overlap.
fn side_by_side(tabs: &[Rect]) -> bool {
    tabs.windows(2).all(|pair| pair[0].right() <= pair[1].left() + 0.5)
}

/// Icon tabs share the strip in equal pitches: in a wide strip each pitch stops at its cap (a wider strip gives the same
/// pitch and leaves room over); in a strip short of five pitches the pitch shrinks and every tab still shows, none
/// overlapping. A click shows a tab, and the shown tab alone carries the selection edge, its face centred in its pitch.
#[trial]
fn icon_tabs_share_the_strip_in_equal_pitches_capped_at_the_face_and_centred() {
    let mut wide = icon_rig(600.0);
    let tabs = icon_pitches(&wide);
    let pitch = tabs[0].width();
    assert!(tabs.iter().all(|tab| (tab.width() - pitch).abs() < 0.5), "a wide strip's pitches are equal: {tabs:?}");
    assert!(side_by_side(&tabs), "the tabs keep their order and do not overlap: {tabs:?}");
    assert!(pitch * 5.0 < 600.0 - 1.0, "a wide strip's pitches stop at their cap and leave room over: {pitch}");
    let wider = icon_pitches(&icon_rig(800.0));
    assert!(wider.iter().all(|tab| (tab.width() - pitch).abs() < 0.5), "a wider strip keeps the capped pitch {pitch}: {wider:?}");

    for (at, (name, _)) in ICON_TABS.iter().enumerate() {
        let target = wide.by_label(name).unwrap_or_else(|| panic!("the tab {name}"));
        wide.click(&target).settle();
        let shapes = wide.frame_shapes();
        for (other, tab) in tabs.iter().enumerate() {
            let edges = edges_in(&shapes, *tab);
            if other == at {
                assert!(edges.len() == 1, "the shown tab {name} carries one selection edge: {edges:?} in {tab:?}");
                let edge = edges[0];
                assert!(
                    (edge.center().x - tab.center().x).abs() < 0.5 && edge.width() < tab.width(),
                    "the shown face stands in the middle of its pitch, narrower than it: {edge:?} in {tab:?}"
                );
            } else {
                assert!(edges.is_empty(), "a tab not shown carries no edge while {name} is shown: {edges:?} in {tab:?}");
            }
        }
    }

    let room = pitch * 5.0 * 0.6;
    let narrow = icon_rig(room);
    let shrunk = icon_pitches(&narrow);
    let each = shrunk[0].width();
    assert!(each < pitch - 1.0, "short of room the pitch shrinks: {each} against {pitch}");
    assert!(shrunk.iter().all(|tab| (tab.width() - each).abs() < 0.5), "the shrunk pitches are equal: {shrunk:?}");
    assert!(side_by_side(&shrunk), "shrunk tabs do not overlap: {shrunk:?}");
    assert!(narrow.by_label("More tabs").is_none(), "icon tabs never overflow to a menu");
}

/// The tabs of a fill strip of the labels `names` in a room `width` wide with tabs `width_rule`, from the reading start,
/// and the strip's rect.
fn fill_tabs(names: [&'static str; 5], width_rule: craft_ui::tabs::TabWidth, width: f32) -> (Vec<Rect>, Rect) {
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2, 3, 4];
        let source = keyed(&keys, |key: &usize| *key);
        let strip = TabStrip::new("Views").kind(TabKind::Text).width(width_rule).shown(0);
        let _ = strip.show_items(ui, &source, &mut |key, _| Tab::new(names[*key]));
    });
    fixture.room(egui::vec2(width, 100.0)).settle();
    let mut tabs: Vec<Rect> = fixture.by_role(Role::TAB).iter().map(|tab| tab.rect).collect();
    tabs.sort_by(|a, b| a.left().total_cmp(&b.left()));
    let strip = fixture.by_role(Role::TAB_LIST).first().map(|node| node.rect).expect("the strip's node");
    (tabs, strip)
}

/// Fill text tabs whose labels fit share the strip's whole width in equal pitches, from its start to its end; one label
/// too long for its pitch sends the strip to the even fit, every tab as wide as an even strip's.
#[trial]
fn fill_tabs_share_the_whole_strip_and_fall_back_to_even_when_a_label_does_not_fit() {
    use craft_ui::tabs::TabWidth;
    const ROOM: f32 = 600.0;
    let (tabs, strip) = fill_tabs(["One", "Two", "Three", "Four", "Five"], TabWidth::Fill, ROOM);
    assert_eq!(tabs.len(), 5, "every fill tab shows: {tabs:?}");
    let each = tabs[0].width();
    assert!(tabs.iter().all(|tab| (tab.width() - each).abs() < 0.5), "the pitches are equal: {tabs:?}");
    let sum: f32 = tabs.iter().map(Rect::width).sum();
    assert!((sum - strip.width()).abs() < 1.0, "the pitches add up to the strip's width {}: {sum}", strip.width());
    assert!(
        (tabs[0].left() - strip.left()).abs() < 0.5 && (tabs[4].right() - strip.right()).abs() < 0.5,
        "the tabs run from the strip's start to its end: {tabs:?} in {strip:?}"
    );
    assert!(side_by_side(&tabs), "the tabs keep their order and do not overlap: {tabs:?}");

    const LONG: [&str; 5] = ["General", "Interface", "Performance, memory and the disk cache", "Files", "Keys"];
    let (fallen, _) = fill_tabs(LONG, TabWidth::Fill, ROOM);
    let (even, _) = fill_tabs(LONG, TabWidth::Even, ROOM);
    let wide = fallen.first().map_or(0.0, |tab| tab.width());
    assert!(wide > ROOM / 5.0 + 1.0, "a label too long for its pitch takes the strip off the equal pitches: {fallen:?}");
    assert!(fallen.iter().all(|tab| (tab.width() - wide).abs() < 0.5), "the fallen-back tabs are equally wide: {fallen:?}");
    assert!(
        even.first().is_some_and(|tab| (tab.width() - wide).abs() < 0.5),
        "the fallen-back tabs are as wide as an even strip's: {fallen:?} against {even:?}"
    );
}

/// A PhotoCraft title: a document's name, then its view.
fn view_title(document: usize) -> String {
    format!("IMG_{document:04}.psd @ 55% (Curves 1, RGB/8)")
}

/// How a fitted strip of `count` documents titled by `view_title` lies: each shown tab by document, the overflow
/// button, the strip, and the painted runs.
struct Fitted {
    tabs: Vec<(usize, Rect)>,
    more: Option<Rect>,
    strip: Rect,
    texts: Vec<Run>,
}

/// A painted run: its text, where it lies, whether the layout cut it, and the clip it was painted under.
#[derive(Clone, Debug)]
struct Run {
    text: String,
    rect: Rect,
    elided: bool,
    clip: Rect,
}

impl Fitted {
    fn tab(&self, document: usize) -> Option<Rect> {
        self.tabs.iter().find(|(at, _)| *at == document).map(|(_, rect)| *rect)
    }

    fn painted(&self, text: &str) -> Option<&Run> {
        self.texts.iter().find(|run| run.text == text)
    }
}

/// A strip of `count` documents titled by `view_title` under `DocumentTabLook::Fitting`, `strip` points wide, showing
/// `shown`, with the documents in `modified` unsaved (the first, `IMG_0000`-long part of each title its name); the
/// documents picked on it go to `picked`.
fn fitting_rig(count: usize, shown: usize, strip: f32, modified: &'static [usize], picked: Rc<RefCell<Vec<usize>>>) -> Fixture {
    use craft_ui::tabs::{DocumentTab, DocumentTabs, DocumentTabsEvent};
    let mut fixture = Fixture::new(move |ui| {
        ui.set_max_width(strip);
        let tabs: Vec<_> = (0..count)
            .map(|at| {
                let tab = DocumentTab::new(at, view_title(at));
                if modified.contains(&at) { tab.modified(true).name_len("IMG_0000".len()) } else { tab }
            })
            .collect();
        let out = DocumentTabs::new("Documents", &tabs).selected(shown).show(ui);
        picked.borrow_mut().extend(out.events.into_iter().filter_map(|event| match event {
            DocumentTabsEvent::Picked(document) => Some(document),
            _ => None,
        }));
    });
    fixture.root_value(DocumentTabLook::Fitting);
    fixture.room(egui::vec2(strip + 200.0, 100.0)).settle();
    fixture
}

fn fitted(fixture: &Fixture, count: usize, modified: &[usize]) -> Fitted {
    let tree = fixture.tree();
    let tabs = (0..count)
        .filter_map(|at| {
            let name = if modified.contains(&at) { format!("{}, modified", view_title(at)) } else { view_title(at) };
            tab_rects(tree, &name).first().map(|rect| (at, *rect))
        })
        .collect();
    Fitted {
        tabs,
        more: fixture.by_label("More tabs").map(|node| node.rect),
        strip: fixture.by_label("Documents").expect("the strip").rect,
        texts: fixture.texts().iter().map(|run| Run { text: run.text.clone(), rect: run.rect, elided: run.elided, clip: run.clip }).collect(),
    }
}

/// Each tab's whole width in a strip with room for every title, by document.
fn natural_widths(count: usize) -> Vec<f32> {
    let fixture = fitting_rig(count, 0, 6000.0, &[], Rc::default());
    let wide = fitted(&fixture, count, &[]);
    assert_eq!(wide.tabs.len(), count, "every tab fits a wide strip");
    wide.tabs.iter().map(|(_, rect)| rect.width()).collect()
}

/// The width of a tab whose whole title is a view title's first three letters and the ellipsis: the narrowest a tab
/// shrinks to.
fn readable_width() -> f32 {
    use craft_ui::tabs::{DocumentTab, DocumentTabs};
    let mut fixture = Fixture::new(|ui| {
        let tabs = [DocumentTab::new(0_usize, "IMG…")];
        let _ = DocumentTabs::new("Reference", &tabs).selected(0).show(ui);
    });
    fixture.root_value(DocumentTabLook::Fitting);
    fixture.room(egui::vec2(800.0, 100.0)).settle();
    fixture.by_label("IMG…").expect("the reference tab").rect.width()
}

/// Under `DocumentTabLook::Fitting` titles stay whole while they fit: no tab is cut and no overflow button shows.
#[trial]
fn fitting_document_tabs_keep_whole_titles_while_they_fit() {
    let natural = natural_widths(3);
    let room = natural.iter().sum::<f32>() + 8.0;
    let strip = fitted(&fitting_rig(3, 0, room, &[], Rc::default()), 3, &[]);
    assert!(strip.more.is_none(), "every tab fits: {:?}", strip.tabs);
    for (at, whole) in natural.iter().enumerate() {
        let width = strip.tab(at).map_or(0.0, |tab| tab.width());
        assert!((width - whole).abs() < 0.5, "tab {at} keeps its whole width: {width} against {whole}");
        assert!(strip.painted(&view_title(at)).is_some_and(|run| !run.elided), "tab {at}'s title is painted whole");
    }
}

/// Short of room the tabs shrink before any overflows: the shown tab keeps its whole title, the others are cut with an
/// ellipsis, and every tab stays in the strip.
#[trial]
fn fitting_document_tabs_shrink_with_an_ellipsis_before_any_overflows() {
    let natural = natural_widths(6);
    let room = natural.iter().sum::<f32>() * 0.6;
    let strip = fitted(&fitting_rig(6, 1, room, &[], Rc::default()), 6, &[]);
    assert!(strip.more.is_none(), "no tab overflows while the tabs can shrink: {:?}", strip.tabs);
    assert_eq!(strip.tabs.len(), 6, "every tab shows: {:?}", strip.tabs);
    assert!(strip.tabs.iter().all(|(_, tab)| strip.strip.contains_rect(*tab)), "inside the strip: {:?} in {:?}", strip.tabs, strip.strip);
    let shown = strip.tab(1).expect("the shown tab");
    assert!((shown.width() - natural[1]).abs() < 0.5, "the shown tab keeps its width: {shown:?} against {}", natural[1]);
    for at in [0, 2, 3, 4, 5] {
        let width = strip.tab(at).map_or(f32::INFINITY, |tab| tab.width());
        assert!(width < natural[at] - 1.0, "tab {at} shrinks: {width} against {}", natural[at]);
        assert!(strip.painted(&view_title(at)).is_some_and(|run| run.elided), "tab {at}'s title ends in an ellipsis");
    }
}

/// Tabs go to the overflow menu only once they cannot shrink further: with room for the shown tab and every other at
/// its first letters all tabs show, and an overflowing strip shrinks no shown tab below them.
#[trial]
fn fitting_document_tabs_overflow_only_once_shrunk_to_their_first_letters() {
    let natural = natural_widths(8);
    let least = readable_width();
    let room = natural[0] + 7.0 * least + 2.0;
    let roomy = fitted(&fitting_rig(8, 0, room, &[], Rc::default()), 8, &[]);
    assert!(roomy.more.is_none() && roomy.tabs.len() == 8, "the tabs shrink to their least before any overflows: {:?}", roomy.tabs);
    let crowded = fitted(&fitting_rig(8, 0, room - least, &[], Rc::default()), 8, &[]);
    assert!(crowded.more.is_some() && crowded.tabs.len() < 8, "below that some tabs overflow: {:?}", crowded.tabs);
    for (at, tab) in &crowded.tabs {
        assert!(tab.width() + 0.5 >= least, "tab {at} keeps its first letters: {tab:?}, least {least}");
    }
}

/// An overflowing strip shows the first hidden tab peeking out between the shown tabs and the overflow button, cut off
/// by the button, and a click on it shows that tab as a pick from the overflow menu does.
#[trial]
fn the_first_hidden_fitting_tab_peeks_out_before_the_overflow_button() {
    let picked = Rc::new(RefCell::new(Vec::new()));
    let mut fixture = fitting_rig(12, 0, 900.0, &[], picked.clone());
    let strip = fitted(&fixture, 12, &[]);
    let more = strip.more.expect("the tabs overflow");
    let last = strip.tabs.iter().map(|(at, _)| *at).max().expect("some tabs show");
    let hidden = last + 1;
    assert!(strip.tab(hidden).is_none(), "the tab after the shown ones is hidden: {:?}", strip.tabs);
    let peek = fixture
        .by_role(Role::BUTTON)
        .into_iter()
        .find(|node| fixture.tree().name_of(node.node) == Some(view_title(hidden).as_str()))
        .expect("the hidden tab peeks out as a button named by it");
    let end = strip.tabs.iter().map(|(_, tab)| tab.right()).fold(f32::MIN, f32::max);
    assert!(peek.rect.left() >= end - 0.5 && peek.rect.right() <= more.left() + 0.5, "it lies between the tabs and the button: {peek:?}");
    assert!(peek.rect.width() > 4.0, "a part of it is in sight: {peek:?}");
    let run = strip.painted(&view_title(hidden)).expect("its title is painted");
    assert!(run.clip.right() <= more.left() + 0.5, "cut off at the overflow button: {run:?} {more:?}");
    fixture.click(&peek).settle();
    assert_eq!(picked.borrow().clone(), vec![hidden], "a click on it picks it");
}

/// A modified tab cut short keeps its `*` after the cut title, also with a name part, which a whole title carries the
/// mark after.
#[trial]
fn a_cut_fitting_tab_keeps_its_modified_mark() {
    let natural = natural_widths(6);
    let room = natural.iter().sum::<f32>() * 0.6;
    let strip = fitted(&fitting_rig(6, 0, room, &[2], Rc::default()), 6, &[2]);
    let tab = strip.tab(2).expect("the modified tab shows");
    assert!(strip.painted(&view_title(2)).is_some_and(|run| run.elided), "its title is cut");
    let marks: Vec<Rect> = strip.texts.iter().filter(|run| run.text == "*").map(|run| run.rect).collect();
    assert!(marks.iter().any(|mark| tab.contains_rect(*mark)), "the mark is painted in the tab: {marks:?} in {tab:?}");
    assert!(!strip.texts.iter().any(|run| run.text.contains("IMG_0002*")), "and not inside the cut title");
}

/// The shown tab is always whole and inside the strip: the last of many when the tabs before it overflow, and in a strip
/// with no more room than it and the overflow button take, where the tab that would peek out gives way to it.
#[trial]
fn an_overflowing_fitting_strip_shows_the_shown_tab_whole() {
    let natural = natural_widths(12);
    for room in [900.0, natural[11] + 40.0] {
        let strip = fitted(&fitting_rig(12, 11, room, &[], Rc::default()), 12, &[]);
        let more = strip.more.expect("the tabs overflow");
        let shown = strip.tab(11).expect("the shown tab stays in the strip");
        assert!((shown.width() - natural[11]).abs() < 0.5, "at its whole width in {room}: {shown:?} against {}", natural[11]);
        assert!(strip.strip.contains_rect(shown) && shown.right() <= more.left() + 0.5, "before the overflow button: {shown:?} {more:?}");
    }
}

/// A disabled tab that peeks out takes no click, as a disabled tab in the strip takes none; an enabled one is picked. A
/// tab that is disabled while a secondary press is down on it asks for no menu, and neither does one in a strip that is
/// disabled before the press comes up on the tab.
#[trial]
fn a_disabled_tab_that_peeks_out_takes_no_click() {
    use craft_behavior::{DisplayOrder, ItemSource};
    use std::borrow::Cow;
    struct Source {
        titles: Vec<String>,
        enabled: Rc<Cell<bool>>,
    }
    impl DisplayOrder<usize> for Source {
        fn len(&self) -> usize {
            self.titles.len()
        }
        fn key(&self, at: usize) -> usize {
            at
        }
        fn enabled(&self, at: usize) -> bool {
            at == 0 || self.enabled.get()
        }
        fn text(&self, at: usize) -> Option<Cow<'_, str>> {
            Some(Cow::Borrowed(self.titles[at].as_str()))
        }
    }
    impl ItemSource<usize> for Source {}
    let enabled = Rc::new(Cell::new(false));
    let picked = Rc::new(Cell::new(None));
    let source = Source { titles: (0..12).map(view_title).collect(), enabled: enabled.clone() };
    let (menus, strip_on) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(true)));
    let (seen, asked, on) = (picked.clone(), menus.clone(), strip_on.clone());
    let mut fixture = Fixture::new(move |ui| {
        ui.set_max_width(700.0);
        let strip = TabStrip::new("Documents").kind(TabKind::Document).shown(0).enabled(on.get());
        let out = strip.show_items(ui, &source, &mut |key, _| Tab::new(view_title(*key)));
        if out.picked.is_some() {
            seen.set(out.picked);
        }
        asked.set(asked.get() + usize::from(out.menu.is_some()));
    });
    fixture.root_value(DocumentTabLook::Fitting);
    fixture.room(egui::vec2(900.0, 100.0)).settle();
    let peek = |fixture: &Fixture| {
        fixture
            .by_role(Role::BUTTON)
            .into_iter()
            .find(|node| fixture.tree().name_of(node.node).is_some_and(|name| name.starts_with("IMG_")))
            .expect("a hidden tab peeks out")
    };
    let at = peek(&fixture);
    fixture.click(&at).settle();
    assert_eq!(picked.get(), None, "the disabled tab is not picked");
    enabled.set(true);
    fixture.settle();
    let at = peek(&fixture);
    fixture.click(&at).settle();
    assert!(picked.get().is_some_and(|key: usize| key > 0), "the enabled tab is picked: {:?}", picked.get());

    let at = peek(&fixture).center();
    for (stays, requests) in [(true, 1), (false, 0)] {
        enabled.set(true);
        fixture.advance(1.0).frame(vec![moved(at)]).settle();
        menus.set(0);
        fixture.frame(vec![secondary(at, true)]);
        enabled.set(stays);
        fixture.frame(vec![]);
        fixture.frame(vec![secondary(at, false)]).settle();
        assert_eq!(menus.get(), requests, "the tab stays enabled: {stays}");
    }

    enabled.set(true);
    fixture.settle();
    let start = peek(&fixture).rect.left_center();
    let (beside, inside) = (start - egui::vec2(1.0, 0.0), start + egui::vec2(1.0, 0.0));
    for (stays, requests) in [(true, 1), (false, 0)] {
        fixture.advance(1.0).frame(vec![moved(beside)]).settle();
        menus.set(0);
        fixture.frame(vec![secondary(beside, true)]);
        strip_on.set(stays);
        fixture.frame(vec![secondary(inside, false)]).settle();
        assert_eq!(menus.get(), requests, "the strip stays enabled: {stays}");
    }
}

/// A tab dragged onto the tab that peeks out drops before it, as on any tab of the row; it is not torn off.
#[trial]
fn a_tab_dropped_on_the_tab_that_peeks_out_goes_before_it() {
    use craft_ui::tabs::{DocumentTab, DocumentTabs, DocumentTabsEvent};
    let seen = Rc::new(RefCell::new(Vec::new()));
    let events = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        ui.set_max_width(900.0);
        let tabs: Vec<_> = (0..12_usize).map(|at| DocumentTab::new(at, view_title(at))).collect();
        let out = DocumentTabs::new("Documents", &tabs).selected(0).reorderable(true).tear_off(true).show(ui);
        events.borrow_mut().extend(out.events);
    });
    fixture.root_value(DocumentTabLook::Fitting);
    fixture.room(egui::vec2(1100.0, 300.0)).settle();
    let strip = fitted(&fixture, 12, &[]);
    let hidden = strip.tabs.iter().map(|(at, _)| *at).max().expect("some tabs show") + 1;
    let peek = fixture
        .by_role(Role::BUTTON)
        .into_iter()
        .find(|node| fixture.tree().name_of(node.node) == Some(view_title(hidden).as_str()))
        .expect("the hidden tab peeks out");
    let from = strip.tab(1).expect("the second tab shows").center();
    let to = Pos2::new(peek.rect.left() + 3.0, peek.rect.center().y);
    fixture.drag_at(from, to - from).settle();
    let seen = seen.borrow();
    assert!(
        seen.iter()
            .any(|event| matches!(event, DocumentTabsEvent::Reordered { documents, before, .. } if documents == &[1] && *before == Some(hidden))),
        "the tab goes before {hidden}: {seen:?}"
    );
    assert!(!seen.iter().any(|event| matches!(event, DocumentTabsEvent::TornOff { .. })), "it stays in the strip: {seen:?}");
}

/// The hidden tab that peeks out keeps its modified mark, painted after its title and told in its name.
#[trial]
fn a_modified_tab_that_peeks_out_keeps_its_mark() {
    let peek_of = |modified: &'static [usize]| {
        let fixture = fitting_rig(12, 0, 700.0, modified, Rc::default());
        let strip = fitted(&fixture, 12, modified);
        let hidden = strip.tabs.iter().map(|(at, _)| *at).max().expect("some tabs show") + 1;
        let title = view_title(hidden);
        let peek = fixture
            .by_role(Role::BUTTON)
            .into_iter()
            .filter_map(|node| fixture.tree().name_of(node.node).map(str::to_owned))
            .find(|name| name.starts_with(&title))
            .expect("the first hidden tab peeks out");
        (peek == title, strip.texts.iter().filter(|run| run.text == "*").count(), hidden)
    };
    let (plain, marks, hidden) = peek_of(&[]);
    assert!(plain && marks == 0, "an unmodified tab peeks out under its title alone");
    // Every document from the first hidden one on is modified, so the only mark painted is the peek's.
    const LATER: [usize; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
    let (plain, marks, still) = peek_of(&LATER[hidden..]);
    assert_eq!(still, hidden, "the same tab peeks out");
    assert!(!plain, "its name says it is modified");
    assert_eq!(marks, 1, "its mark is painted");
}

/// Tabs a source gives no text for shrink each to its own least width too; only the tab that peeks out is left out,
/// having no title.
#[trial]
fn fitting_tabs_without_source_text_shrink_to_their_own_leasts() {
    const NAMES: [&str; 3] =
        ["WWWWWWWWWWWWWWWWWWWWWWWW", "iiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiii", "llllllllllllllllllllllllllllllllllllllllllllllll"];
    let lay = |names: &'static [&'static str], room: f32| {
        let mut fixture = Fixture::new(move |ui| {
            ui.set_max_width(room);
            let keys: Vec<usize> = (0..names.len()).collect();
            let source = keyed(&keys, |key: &usize| *key);
            let strip = TabStrip::new("Documents").kind(TabKind::Document).shown(0);
            let _ = strip.show_items(ui, &source, &mut |key, _| Tab::new(names[*key]));
        });
        fixture.root_value(DocumentTabLook::Fitting);
        fixture.room(egui::vec2(room + 100.0, 100.0)).settle();
        let widths: Vec<f32> = fixture.by_role(Role::TAB).iter().map(|tab| tab.rect.width()).collect();
        (widths, fixture.by_label("More tabs").is_some())
    };
    let whole = |name: &'static [&'static str]| lay(name, 4000.0).0[0];
    let (shown, wide, narrow) = (whole(&NAMES[..1]), whole(&["WWW…"]), whole(&["iii…"]));
    assert!(wide > narrow + 4.0, "the first letters make different leasts: {wide} against {narrow}");
    // Room for the two narrow tabs at their own leasts, but not at the shown tab's.
    let (widths, more) = lay(&NAMES, shown + narrow * 2.0 + 6.0);
    assert!(!more && widths.len() == 3, "every tab stays in the strip: {widths:?}");
    let (widths, more) = lay(&NAMES, shown + narrow * 1.2);
    assert!(more && widths.len() < 3, "with less room a tab overflows, and none peeks out unnamed: {widths:?}");
}

/// The tab that peeks out gives up its room before the shown title loses any of its own, however little that is.
#[trial]
fn the_shown_fitting_title_never_gives_way_to_the_peek() {
    let natural = natural_widths(12)[11];
    for step in 0..264 {
        let room = natural + 30.0 + step as f32 * 0.25;
        let strip = fitted(&fitting_rig(12, 11, room, &[], Rc::default()), 12, &[]);
        let shown = strip.tab(11).expect("the shown tab stays in the strip");
        assert!(shown.width() > natural - 0.1, "whole in {room}: {} against {natural}", shown.width());
    }
}

/// The button of the hidden tab that peeks out of a fitting strip of documents titled by `view_title`: its node.
fn peek_node(fixture: &Fixture, hidden: usize) -> Rect {
    fixture
        .by_role(Role::BUTTON)
        .into_iter()
        .find(|node| fixture.tree().name_of(node.node) == Some(view_title(hidden).as_str()))
        .expect("the hidden tab peeks out")
        .rect
}

/// The tab that peeks out is the tab under the pointer where the pointer is over its part in sight, also while a press
/// held on another component is dragged over it, as for a tab of the row.
#[trial]
fn the_strip_reports_the_tab_that_peeks_out_under_the_pointer() {
    use craft_ui::buttons::Button;
    use craft_ui::contract::Show as _;
    use craft_ui::tabs::{DocumentTab, DocumentTabs};
    let seen = Rc::new(RefCell::new(None));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        ui.set_max_width(900.0);
        let tabs: Vec<_> = (0..12_usize).map(|at| DocumentTab::new(at, view_title(at))).collect();
        let out = DocumentTabs::new("Documents", &tabs).selected(0).show(ui);
        *held.borrow_mut() = out.hovered;
        Button::new("Canvas").show(ui);
    });
    fixture.root_value(DocumentTabLook::Fitting);
    fixture.room(egui::vec2(1100.0, 300.0)).settle();
    let strip = fitted(&fixture, 12, &[]);
    let hidden = strip.tabs.iter().map(|(at, _)| *at).max().expect("some tabs show") + 1;
    let peek = peek_node(&fixture, hidden);
    let canvas = fixture.by_label("Canvas").expect("the button's node").center();
    fixture.frame(vec![moved(canvas)]);
    fixture.frame(vec![press(canvas)]);
    fixture.frame(vec![moved(peek.center())]);
    fixture.frame(vec![]);
    assert_eq!(*seen.borrow(), Some(hidden), "the tab that peeks out is under the pointer");
    fixture.frame(vec![moved(canvas)]);
    fixture.frame(vec![]);
    assert_eq!(*seen.borrow(), None, "and none away from it");
}

/// A secondary release over the tab that peeks out is no release in the strip's empty room.
#[trial]
fn a_secondary_release_over_the_tab_that_peeks_out_is_not_in_the_empty_room() {
    use craft_ui::tabs::{DocumentTab, DocumentTabs};
    let seen = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        ui.set_max_width(900.0);
        let tabs: Vec<_> = (0..12_usize).map(|at| DocumentTab::new(at, view_title(at))).collect();
        let out = DocumentTabs::new("Documents", &tabs).selected(0).show(ui);
        if let Some(at) = out.empty_context_release {
            held.borrow_mut().push(at);
        }
    });
    fixture.root_value(DocumentTabLook::Fitting);
    fixture.room(egui::vec2(1100.0, 300.0)).settle();
    let strip = fitted(&fixture, 12, &[]);
    let hidden = strip.tabs.iter().map(|(at, _)| *at).max().expect("some tabs show") + 1;
    let at = peek_node(&fixture, hidden).center();
    fixture.frame(vec![moved(at), secondary(at, true)]);
    fixture.frame(vec![secondary(at, false)]);
    fixture.settle();
    assert!(seen.borrow().is_empty(), "a release over the tab that peeks out opens no empty-strip menu: {:?}", seen.borrow());
}

/// A secondary click on the tab that peeks out asks for its menu at the pointer and picks nothing. Where another tab has
/// taken its place by the release, the request names that one and is no click on it.
#[trial]
fn a_secondary_click_on_the_tab_that_peeks_out_asks_for_its_menu() {
    use craft_ui::tabs::{DocumentTab, DocumentTabs, DocumentTabsEvent};
    let menus = Rc::new(RefCell::new(Vec::new()));
    let picked = Rc::new(Cell::new(false));
    let swapped = Rc::new(Cell::new(None::<usize>));
    let width = Rc::new(Cell::new(900.0));
    let (seen, picks, swap, wide) = (menus.clone(), picked.clone(), swapped.clone(), width.clone());
    let mut fixture = Fixture::new(move |ui| {
        ui.set_max_width(wide.get());
        let mut tabs: Vec<_> = (0..12_usize).map(|at| DocumentTab::new(at, view_title(at))).collect();
        if let Some(at) = swap.get() {
            tabs.swap(at, at + 1);
        }
        let out = DocumentTabs::new("Documents", &tabs).selected(0).show(ui);
        for event in out.events {
            match event {
                DocumentTabsEvent::ContextMenu(request) => seen.borrow_mut().push((request.key, request.click, request.pointer)),
                DocumentTabsEvent::Picked(_) => picks.set(true),
                _ => {}
            }
        }
    });
    fixture.root_value(DocumentTabLook::Fitting);
    fixture.room(egui::vec2(1100.0, 300.0)).settle();
    let strip = fitted(&fixture, 12, &[]);
    let hidden = strip.tabs.iter().map(|(at, _)| *at).max().expect("some tabs show") + 1;
    let at = peek_node(&fixture, hidden).center();
    fixture.frame(vec![moved(at)]).frame(vec![secondary(at, true)]);
    assert!(menus.borrow().is_empty(), "the press alone asks for no menu");
    fixture.frame(vec![secondary(at, false)]).settle();
    assert_eq!(menus.take(), [(hidden, true, Some(at))], "the click asks once for the menu of the tab that peeks out");

    let end = peek_node(&fixture, hidden).right_center();
    let (inside, past) = (end - egui::vec2(1.5, 0.0), end + egui::vec2(1.5, 0.0));
    fixture.advance(1.0).frame(vec![moved(inside)]).frame(vec![secondary(inside, true)]);
    fixture.frame(vec![secondary(past, false)]).settle();
    assert_eq!(menus.take(), [], "a release past the tab that peeks out asks for no menu of it");

    let start = peek_node(&fixture, hidden).left_center();
    let (before, inside) = (start - egui::vec2(1.0, 0.0), start + egui::vec2(1.0, 0.0));
    fixture.advance(1.0).frame(vec![moved(before)]).frame(vec![secondary(before, true)]);
    fixture.frame(vec![secondary(inside, false)]).settle();
    assert_eq!(menus.take(), [(hidden, false, Some(inside))], "a press beside the tab that is released on it asks for its menu");
    let far = start - egui::vec2(40.0, 0.0);
    fixture.advance(1.0).frame(vec![moved(far)]).frame(vec![secondary(far, true)]);
    fixture.frame(vec![moved(inside), secondary(inside, false)]).settle();
    assert_eq!(menus.take(), [], "a release farther away than a click may move asks for none");
    fixture.advance(1.0).frame(vec![moved(at)]).frame(vec![secondary(at, true), secondary(at, false)]).settle();
    assert_eq!(menus.take(), [(hidden, true, Some(at))], "a click within one frame asks once");
    fixture.advance(1.0).frame(vec![moved(at)]).frame(vec![secondary(at, true)]);
    fixture.key(Key::Escape, Modifiers::NONE).frame(vec![secondary(at, false)]).settle();
    assert_eq!(menus.take(), [], "Escape ends the press, so its release asks for no menu");
    // Nothing takes a secondary press on the overflow button beside the tab: Escape ends that press, too.
    let (edge, beside) = (end - egui::vec2(1.0, 0.0), end + egui::vec2(1.0, 0.0));
    for (escape, asked) in [(false, vec![(hidden, false, Some(edge))]), (true, vec![])] {
        fixture.advance(1.0).frame(vec![moved(beside)]).frame(vec![secondary(beside, true)]);
        if escape {
            fixture.key(Key::Escape, Modifiers::NONE);
        }
        fixture.frame(vec![secondary(edge, false)]).settle();
        assert_eq!(menus.take(), asked, "a press on the overflow button, ended by Escape: {escape}");
    }
    // So it does in the frame that the next press goes down in, whose own release asks for the menu.
    fixture.advance(1.0).frame(vec![moved(beside)]).frame(vec![secondary(beside, true)]);
    fixture.frame(vec![key_press(Key::Escape, Modifiers::NONE), secondary(edge, false), secondary(beside, true)]);
    assert_eq!(menus.take(), [], "the release of the press that Escape ended");
    fixture.frame(vec![secondary(edge, false)]).settle();
    assert_eq!(menus.take(), [(hidden, false, Some(edge))], "the release of the next press");
    // In a strip 2 px narrower that button is where the tab was clicked before: a press there is none on the tab.
    fixture.advance(1.0).frame(vec![moved(edge)]).frame(vec![secondary(edge, true)]).frame(vec![secondary(edge, false)]);
    width.set(898.0);
    fixture.advance(1.0).settle();
    assert_eq!(menus.take(), [(hidden, true, Some(edge))], "a click at the end of the tab");
    let inner = peek_node(&fixture, hidden).right_center() - egui::vec2(1.0, 0.0);
    fixture.frame(vec![secondary(edge, true)]).frame(vec![secondary(inner, false)]).settle();
    assert_eq!(menus.take(), [(hidden, false, Some(inner))], "a press beside the tab, where it was clicked before");
    width.set(900.0);
    fixture.advance(1.0).frame(vec![moved(at)]);

    fixture.frame(vec![secondary(at, true)]);
    swapped.set(Some(hidden));
    fixture.frame(vec![]);
    fixture.frame(vec![secondary(at, false)]).settle();
    assert_eq!(menus.take(), [(hidden + 1, false, Some(at))], "the tab under the release is another than the one pressed");
    assert!(!picked.get(), "a secondary click shows no tab");

    // While the primary button is down on the tab, too, only a secondary press on the tab itself is a click on it.
    swapped.set(None);
    fixture.settle();
    for (from, click) in [(before, false), (inside, true)] {
        fixture.advance(1.0).frame(vec![moved(inside)]).frame(vec![press(inside)]);
        fixture.frame(vec![moved(from), secondary(from, true)]);
        fixture.frame(vec![moved(inside), release(inside), secondary(inside, false)]).settle();
        assert_eq!(menus.take(), [(hidden, click, Some(inside))], "the secondary press went down on the tab: {click}");
    }

    // A secondary press that moves farther on the tab than a click may still asks for the menu there, and is no click.
    assert!(inside.distance(edge) > 10.0, "the part in sight is wide enough for a drag: {inside:?} to {edge:?}");
    fixture.advance(1.0).frame(vec![moved(inside)]).frame(vec![press(inside)]).frame(vec![secondary(inside, true)]);
    fixture.frame(vec![moved(edge), secondary(edge, false)]);
    assert_eq!(menus.take(), [(hidden, false, Some(edge))], "a secondary drag on the tab during a primary press");
    fixture.frame(vec![release(edge)]).settle();

    // The tab under the secondary press counts, not the one that peeked out where the primary button went down.
    for (at_release, under, click) in [(None, hidden, false), (Some(hidden), hidden + 1, true)] {
        swapped.set(None);
        fixture.advance(1.0).settle();
        fixture.frame(vec![moved(inside)]).frame(vec![press(inside)]);
        swapped.set(Some(hidden));
        fixture.frame(vec![]).frame(vec![secondary(inside, true)]);
        swapped.set(at_release);
        fixture.frame(vec![]).frame(vec![release(inside), secondary(inside, false)]).settle();
        assert_eq!(menus.take(), [(under, click, Some(inside))], "the tab under the release is the one under the secondary press: {click}");
    }
}

/// A secondary press on the tab that peeks out asks for no menu where the tab is clipped away by the release, or where the
/// host ended the press before it. Both hold with and without the primary button down on the tab.
#[trial]
fn a_secondary_press_on_the_tab_that_peeks_out_asks_for_no_menu_once_the_tab_is_clipped_or_the_press_ended() {
    use craft_ui::tabs::{DocumentTab, DocumentTabs, DocumentTabsEvent};
    let menus = Rc::new(Cell::new(0));
    let clip_end = Rc::new(Cell::new(f32::INFINITY));
    let cancel = Rc::new(Cell::new(false));
    let (asked, clip, ends) = (menus.clone(), clip_end.clone(), cancel.clone());
    let mut fixture = Fixture::new(move |ui| {
        ui.set_max_width(900.0);
        let mut shown = ui.clip_rect();
        shown.max.x = shown.max.x.min(clip.get());
        ui.set_clip_rect(shown);
        let tabs: Vec<_> = (0..12_usize).map(|at| DocumentTab::new(at, view_title(at))).collect();
        let out = DocumentTabs::new("Documents", &tabs).selected(0).show(ui);
        if ends.take() {
            craft_ui::primitives::cancel_press_of(ui.ctx(), out.response.id);
        }
        asked.set(asked.get() + out.events.iter().filter(|event| matches!(event, DocumentTabsEvent::ContextMenu(_))).count());
    });
    fixture.root_value(DocumentTabLook::Fitting);
    fixture.room(egui::vec2(1100.0, 300.0)).settle();
    let strip = fitted(&fixture, 12, &[]);
    let hidden = strip.tabs.iter().map(|(at, _)| *at).max().expect("some tabs show") + 1;
    let peek = peek_node(&fixture, hidden);
    let at = peek.center();
    for primary in [false, true] {
        // Whether the tab is clipped away in the frame before the release, or in the release's own frame.
        let cases = [(false, false, false, 1), (true, false, false, 0), (false, true, false, 0), (false, false, true, 0)];
        for (clipped_before, clipped_with, cancelled, expected) in cases {
            fixture.advance(1.0).frame(vec![moved(at)]);
            if primary {
                fixture.frame(vec![press(at)]);
            }
            fixture.frame(vec![secondary(at, true)]);
            if clipped_before {
                clip_end.set(peek.left() - 10.0);
            }
            cancel.set(cancelled);
            fixture.frame(vec![]).frame(vec![]);
            if clipped_with {
                clip_end.set(peek.left() - 10.0);
            }
            fixture.frame(vec![secondary(at, false)]);
            if primary {
                fixture.frame(vec![release(at)]);
            }
            fixture.settle();
            let clipped = clipped_before || clipped_with;
            assert_eq!(
                menus.take(),
                expected,
                "primary button down: {primary}, clipped: {clipped} (with the release: {clipped_with}), ended by the host: {cancelled}"
            );
            clip_end.set(f32::INFINITY);
            fixture.settle();
        }
    }
}

/// A secondary press on the tab that peeks out whose release the window never got is no click on the tab: the host ends the
/// press when it finds the button up. That holds also for a press that came in one frame with the release before it, whose
/// own release the tab hears of a pass after the host added it.
#[trial]
fn a_lost_secondary_release_is_no_click_on_the_tab_that_peeks_out() {
    use craft_host::target::ShellInfo;
    use craft_ui::runtime::InstallSpec;
    use craft_ui::tabs::{DocumentTab, DocumentTabs, DocumentTabsEvent};
    use craft_ui::testing::windows::{FakeSystem, HeldButtons};
    use std::sync::Arc;
    for (lost, again, expected) in [(false, false, vec![true]), (true, false, vec![false]), (true, true, vec![true, false])] {
        let system = Arc::new(FakeSystem::new());
        let mut frames = Frames::uninstalled();
        craft_ui::install(&frames.ctx, InstallSpec::new(ShellInfo::default(), system.clone())).unwrap();
        // The whole strip is inside the window, so a press at its end lands on it.
        frames.screen(egui::vec2(1100.0, 600.0));
        let (strip, hovered) = (Cell::new(Rect::NOTHING), Cell::new(None));
        let clicks = RefCell::new(Vec::new());
        let mut show = |ui: &mut Ui| {
            ui.set_max_width(900.0);
            let tabs: Vec<_> = (0..12_usize).map(|at| DocumentTab::new(at, view_title(at))).collect();
            let out =
                with_env(ui, |env| _ = env.values.set(DocumentTabLook::Fitting), |ui| DocumentTabs::new("Documents", &tabs).selected(0).show(ui));
            strip.set(out.response.rect);
            hovered.set(out.hovered);
            clicks.borrow_mut().extend(
                out.events.iter().filter_map(|event| if let DocumentTabsEvent::ContextMenu(request) = event { Some(request.click) } else { None }),
            );
        };
        frames.idle(3, &mut show);
        // The tab that peeks out is the last one before the overflow button: the first tab found from the strip's end.
        let mut at = strip.get().right_center();
        while hovered.get().is_none() {
            at.x -= 4.0;
            assert!(at.x > strip.get().left(), "some tab is under the pointer");
            frames.frame(vec![moved(at)], &mut show);
        }
        system.set_buttons_held(Some(HeldButtons::SECONDARY));
        frames.frame(vec![secondary(at, true)], &mut show);
        if again {
            frames.frame(vec![secondary(at, false), secondary(at, true)], &mut show);
        }
        let events = if lost {
            system.set_buttons_held(Some(HeldButtons::NONE));
            vec![]
        } else {
            vec![secondary(at, false)]
        };
        frames.frame(events, &mut show);
        frames.idle(2, &mut show);
        assert_eq!(*clicks.borrow(), expected, "lost: {lost}, a second press: {again}");
    }
}

/// A click on the tab that peeks out picks the tab the press went down on: where another tab has taken its place by the
/// release, nothing is picked.
#[trial]
fn a_click_on_the_tab_that_peeks_out_picks_the_tab_it_went_down_on() {
    use craft_ui::tabs::{DocumentTab, DocumentTabs, DocumentTabsEvent};
    let picked = Rc::new(RefCell::new(Vec::new()));
    let swapped = Rc::new(Cell::new(None::<usize>));
    let (seen, swap) = (picked.clone(), swapped.clone());
    let mut fixture = Fixture::new(move |ui| {
        ui.set_max_width(900.0);
        let mut tabs: Vec<_> = (0..12_usize).map(|at| DocumentTab::new(at, view_title(at))).collect();
        if let Some(at) = swap.get() {
            tabs.swap(at, at + 1);
        }
        let out = DocumentTabs::new("Documents", &tabs).selected(0).show(ui);
        seen.borrow_mut().extend(out.events.into_iter().filter_map(|event| match event {
            DocumentTabsEvent::Picked(document) => Some(document),
            _ => None,
        }));
    });
    fixture.root_value(DocumentTabLook::Fitting);
    fixture.room(egui::vec2(1100.0, 300.0)).settle();
    let strip = fitted(&fixture, 12, &[]);
    let hidden = strip.tabs.iter().map(|(at, _)| *at).max().expect("some tabs show") + 1;
    let at = peek_node(&fixture, hidden).center();
    fixture.frame(vec![moved(at)]);
    fixture.frame(vec![press(at)]);
    swapped.set(Some(hidden));
    fixture.frame(vec![]);
    fixture.frame(vec![release(at)]);
    fixture.settle();
    assert!(picked.borrow().is_empty(), "the tab that peeks out now is not the one pressed: {:?}", picked.borrow());
    fixture.frame(vec![press(at)]);
    fixture.frame(vec![release(at)]);
    fixture.settle();
    assert_eq!(picked.borrow().len(), 1, "a whole click on the tab that peeks out picks it: {:?}", picked.borrow());
}

/// The least width a fitting strip takes to show every tab shrinks each tab to its own least, as the fit does.
#[trial]
fn the_shrunk_width_of_fitting_tabs_uses_each_tabs_own_least() {
    const NAMES: [&str; 3] =
        ["WWWWWWWWWWWWWWWWWWWWWWWW", "iiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiii", "llllllllllllllllllllllllllllllllllllllllllllllll"];
    let least = Rc::new(Cell::new(0.0_f32));
    let measured = least.clone();
    let mut fixture = Fixture::new(move |ui| {
        let strip = TabStrip::new("Documents").kind(TabKind::Document).shown(0);
        measured.set(strip.shrunk_width(ui, NAMES.iter().map(|name| Tab::new(*name)), Some(0)));
    });
    fixture.root_value(DocumentTabLook::Fitting);
    fixture.room(egui::vec2(400.0, 100.0)).settle();
    let lay = |room: f32| {
        let mut fixture = Fixture::new(move |ui| {
            ui.set_max_width(room);
            let keys = [0_usize, 1, 2];
            let source = keyed(&keys, |key: &usize| *key);
            let strip = TabStrip::new("Documents").kind(TabKind::Document).shown(0);
            let _ = strip.show_items(ui, &source, &mut |key, _| Tab::new(NAMES[*key]));
        });
        fixture.root_value(DocumentTabLook::Fitting);
        fixture.room(egui::vec2(room + 100.0, 100.0)).settle();
        (fixture.by_role(Role::TAB).len(), fixture.by_label("More tabs").is_some())
    };
    let width = least.get().ceil();
    assert!(width > 0.0, "the strip measured: {width}");
    assert_eq!(lay(width), (3, false), "every tab shows in the width measured");
    assert!(lay(width - 8.0).1, "a little less sends a tab to the overflow menu: {width}");
}

/// With no tab shown, or an index past the last tab, the fit keeps the last tab whole: the shrunk width holds its whole
/// width too, so the room it reports is enough for every tab.
#[trial]
fn the_shrunk_width_of_fitting_tabs_keeps_the_last_tab_whole_where_none_is_shown() {
    const NAME: &str = "WWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWW";
    let measure = |shown: Option<usize>| {
        let least = Rc::new(Cell::new(0.0_f32));
        let measured = least.clone();
        let mut fixture = Fixture::new(move |ui| {
            let strip = TabStrip::<usize>::new("Documents").kind(TabKind::Document);
            measured.set(strip.shrunk_width(ui, (0..3).map(|_| Tab::new(NAME)), shown));
        });
        fixture.root_value(DocumentTabLook::Fitting);
        fixture.room(egui::vec2(400.0, 100.0)).settle();
        least.get().ceil()
    };
    let lay = |room: f32| {
        let mut fixture = Fixture::new(move |ui| {
            ui.set_max_width(room);
            let keys = [0_usize, 1, 2];
            let source = keyed(&keys, |key: &usize| *key);
            let strip = TabStrip::new("Documents").kind(TabKind::Document);
            let _ = strip.show_items(ui, &source, &mut |_, _| Tab::new(NAME));
        });
        fixture.root_value(DocumentTabLook::Fitting);
        fixture.room(egui::vec2(room + 100.0, 100.0)).settle();
        (fixture.by_role(Role::TAB).len(), fixture.by_label("More tabs").is_some())
    };
    let last = measure(Some(2));
    for shown in [None, Some(7)] {
        let width = measure(shown);
        assert!((width - last).abs() < 1.0, "{shown:?} measures as the last tab shown: {width} against {last}");
    }
    assert_eq!(lay(last), (3, false), "every tab shows in the width measured");
}

#[trial]
fn profile_click_does_not_move_the_keyboard_ring_to_the_clicked_tab() {
    use craft_ui::runtime::motion::{ControlMotion, Transition};
    static PROFILE: ControlMotion = ControlMotion::new(Transition::new(100, [20, 0, 80, 100]), Transition::new(800, [20, 0, 80, 100]));
    let mut root = craft_ui::runtime::env::RootEnv::default().motion(craft_behavior::MotionMode::Full);
    root.control_motion = Some(&PROFILE);
    let mut fixture = Fixture::new(|ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key);
        let _ = TabStrip::new("Documents").shown(0).show_items(ui, &source, &mut |key, _| Tab::new(TITLES[*key]));
    });
    fixture.root(root).settle();
    let one = fixture.by_label("One").expect("first tab").rect;
    let two = fixture.by_label("Two").expect("second tab").rect;
    fixture.key(Key::Tab, Modifiers::NONE).advance(0.2);
    assert!(ringed(&rings(&fixture.frame_shapes()), one));
    fixture.frame(vec![moved(two.center())]);
    for event in [press(two.center()), release(two.center())] {
        let shown = rings(&fixture.frame_shapes_with(vec![event]));
        assert!(!ringed(&shown, two), "the clicked tab acquired the keyboard ring: {shown:?}");
    }
}
