//! `CanvasPanel`: a double click on the empty document area is the panel's `empty_double` (the host opens a file);
//! over a document whose canvas takes the press, it is never reported. The tab strip is as high as its tabs.

use craft_behavior::{HitLevel, HitPriority, PartKey, Sense};
use craft_theme::{AppSizes, SizeValue, TextSize};
use craft_ui::contract::{Common, Component, Cx, MeasureCx, PartsCx, Role, Show as _};
use craft_ui::runtime::env::{Env, RootEnv};
use craft_ui::shell::CanvasPanel;
use craft_ui::tabs::{DocumentTab, DocumentTabHeight, DocumentTabLook, DocumentTabs};
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::trial;
use craft_ui_test_kit::contract::PlainStyle;
use craft_ui_test_kit::windows::Windows;
use egui::{Event, Rect, Response, Vec2};
use std::sync::Arc;

const BACKGROUND: PartKey = PartKey::new("background");

/// A document's canvas as the panel sees it: one background part over its rect that takes presses, as a `Canvas`'s
/// background part does (ui-shell cannot reach ui-canvas).
#[derive(craft_ui::contract::Component)]
struct Document {
    #[common]
    common: Common,
}

impl Component for Document {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &craft_ui::style::StyleCx<'_>, _: DocumentStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::ZERO
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        cx.part(BACKGROUND, rect)
            .priority(HitPriority::new(HitLevel::Background, 0))
            .sense(Sense::CLICK | Sense::DRAG)
            .pointer_only("the document's tool takes the press");
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// Shows a panel with tabs; after two settling frames, moves to the document area's centre and clicks there `clicks`
/// times, one frame per press and per release. A document fills the area for the first `covered` clicks and closes at
/// the release of the last of them. Returns the steps (0 the move) in which the panel reported `empty_double`.
fn empty_doubles(covered: usize, clicks: usize) -> Vec<usize> {
    let windows = Windows::new();
    let mut document = Rect::NOTHING;
    let mut reported = false;
    let frame = |events: Vec<Event>, step: usize, document: &mut Rect, reported: &mut bool| {
        windows.frame(events, vec![], |ui| {
            let shown = CanvasPanel::new().tabs(|_, _| {}).show(ui, |ui, cx| {
                if step < 2 * covered {
                    Document { common: Common::new() }.show_at(ui, cx.rect);
                }
            });
            *document = shown.document;
            *reported |= shown.empty_double;
        });
    };
    for _ in 0..2 {
        frame(vec![], 0, &mut document, &mut reported);
    }
    assert!(document.is_positive(), "the panel has a document area");
    let at = document.center();
    let mut steps = vec![vec![moved(at)]];
    for _ in 0..clicks {
        steps.extend([vec![press(at)], vec![release(at)]]);
    }
    let mut frames = Vec::new();
    for (step, events) in steps.into_iter().enumerate() {
        reported = false;
        frame(events, step, &mut document, &mut reported);
        if reported {
            frames.push(step);
        }
    }
    frames
}

#[trial]
fn an_empty_canvas_panel_reports_a_double_click_on_its_room() {
    assert_eq!(empty_doubles(0, 1), Vec::<usize>::new(), "a single click on the empty room is no double click");
    // Steps: move, press, release, press (the second press of the double click), release.
    assert_eq!(empty_doubles(0, 2), vec![3], "the second press on the empty room reports once");
    assert_eq!(empty_doubles(2, 2), Vec::<usize>::new(), "a document that takes the press leaves the room's double click unreported");
    assert_eq!(empty_doubles(1, 2), Vec::<usize>::new(), "a click on a document that closes is not the room's first click");
    assert_eq!(empty_doubles(1, 3), vec![5], "two presses on the room after the document closed are a double click");
}

/// Regression: the tab pane had no extent, so it kept the height it first took (the strip before its tabs measured) and
/// cut the tabs of a taller `size.bar.tab`; large tabs took the title bar's height. Each form of the strip shows its
/// tabs whole in a pane at least as high as its own token, the large form above the regular.
#[trial]
fn the_tab_strip_is_as_high_as_its_tabs() {
    let tabs = [DocumentTab::new(0_usize, "One"), DocumentTab::new(1, "Two")];
    let shown = |large: bool, height: DocumentTabHeight, look: DocumentTabLook, tab_height, control_height: Option<f32>| {
        let windows = Windows::new();
        let mut root = RootEnv::default();
        let mut sizes = AppSizes::default();
        sizes.all.insert("size.bar.tab".to_owned(), SizeValue::Number(tab_height));
        sizes.all.insert("size.bar.tab_large".to_owned(), SizeValue::Number(60.0));
        root.sizes = Arc::new(sizes);
        root.text_size = TextSize::Large;
        root.values.set(height).set(look);
        windows.root_env(root);
        let (mut pane, mut strip, mut token) = (None, Rect::NOTHING, 0.0);
        let mut control = None;
        let mut document = Rect::NOTHING;
        let mut available = Rect::NOTHING;
        for _ in 0..3 {
            windows.frame(vec![], vec![], |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                available = ui.available_rect_before_wrap();
                let bar = Env::of(ui).tokens.size.bar;
                token = if large { bar.tab_large } else { bar.tab };
                let output = CanvasPanel::new()
                    .large_tabs(large)
                    .tabs(|ui, _| {
                        let documents = DocumentTabs::new("Documents", &tabs).large(large);
                        let documents = match control_height {
                            Some(height) => {
                                let control = &mut control;
                                documents.leading(move |ui| {
                                    *control = Some(ui.allocate_exact_size(Vec2::new(20.0, height), egui::Sense::hover()).0);
                                })
                            }
                            None => documents,
                        };
                        strip = documents.show(ui).response.rect;
                    })
                    .show(ui, |_, _| {});
                document = output.document;
                pane = output.tabs;
                assert!(ui.cursor().top() <= available.bottom() + 6.5, "the canvas panel stays in the available layout room");
                assert_eq!(ui.spacing().item_spacing.y, 6.0, "the canvas panel preserves later vertical spacing");
            });
        }
        let (pane, form) = (pane.expect("the panel shows its tab strip"), if large { "large" } else { "regular" });
        if large || height == DocumentTabHeight::Standard {
            assert!(pane.height() >= token, "the {form} strip's pane {pane:?} is as high as its token {token}");
        } else if let Some(control) = control {
            if control.height() <= available.height() {
                assert!(pane.contains_rect(control), "the compact pane {pane:?} shows its taller control {control:?}");
            }
        } else {
            assert!((pane.height() - strip.height()).abs() < 0.5, "the compact pane {pane:?} matches its strip {strip:?}");
        }
        if control.is_none_or(|control| control.height() <= available.height()) {
            assert!(strip.is_positive() && pane.contains_rect(strip), "the {form} strip's tabs {strip:?} lie whole in its pane {pane:?}");
        }
        assert!(pane.bottom() <= available.bottom() + 0.5, "the tab pane stays in the canvas room");
        if document.is_positive() {
            assert!((document.top() - pane.bottom()).abs() < 0.5, "the tab pane {pane:?} meets the document {document:?}");
        }
        pane.height()
    };
    let default_look = DocumentTabLook::Whole;
    let standard = shown(false, DocumentTabHeight::Standard, default_look, 44.0, None);
    let large = shown(true, DocumentTabHeight::Standard, default_look, 44.0, None);
    assert!(large > standard, "large tabs take the taller strip");
    let compact = shown(false, DocumentTabHeight::Compact, default_look, 44.0, None);
    assert!(compact < standard, "compact tabs take a shorter pane");
    assert_eq!(shown(true, DocumentTabHeight::Compact, default_look, 44.0, None), large, "large tabs keep their pane height in compact mode");
    assert!(shown(false, DocumentTabHeight::Compact, default_look, 44.0, Some(44.0)) > compact, "the compact pane grows for a taller control");
    assert!(
        shown(false, DocumentTabHeight::Compact, default_look, 44.0, Some(12000.0)) > compact,
        "an oversized control fills the available tab room"
    );
    assert!(
        shown(false, DocumentTabHeight::Compact, DocumentTabLook::Underline, 26.0, None)
            > shown(false, DocumentTabHeight::Compact, default_look, 26.0, None),
        "the compact pane reserves space for the underline beneath large text"
    );
}

#[trial]
fn compact_tabs_fit_a_theme_with_tall_captions() {
    let windows = Windows::new();
    let caption_height = 44.0;
    let mut sizes = AppSizes::default();
    sizes.all.insert("typography.caption.line_height".to_owned(), SizeValue::Number(caption_height));
    let mut root = RootEnv::default();
    root.sizes = Arc::new(sizes);
    root.values.set(DocumentTabHeight::Compact);
    windows.root_env(root);
    let tabs = [DocumentTab::new(0, "Document").detail("Opening")];
    let mut placed = None;
    for _ in 0..3 {
        windows.frame(vec![], vec![], |ui| {
            assert_eq!(Env::of(ui).tokens.typography.caption.line_height, caption_height);
            let mut strip = Rect::NOTHING;
            let output =
                CanvasPanel::new().tabs(|ui, _| strip = DocumentTabs::new("Documents", &tabs).selected(0).show(ui).response.rect).show(ui, |_, _| {});
            placed = output.tabs.map(|pane| (pane, strip));
        });
    }
    let (pane, strip) = placed.expect("the panel shows its tab strip");
    assert!(pane.contains_rect(strip), "the tab strip lies inside its pane");
    assert!(strip.height() >= caption_height, "the strip is tall enough for the caption: {strip:?}");
}

#[trial]
fn compact_tabs_stay_above_the_document_in_horizontal_and_justified_hosts() {
    let tabs = [DocumentTab::new(0, "Document")];
    let layouts = [egui::Layout::left_to_right(egui::Align::Min), egui::Layout::centered_and_justified(egui::Direction::TopDown)];
    for layout in layouts {
        let windows = Windows::new();
        let mut root = RootEnv::default();
        let mut placed = None;
        let mut ids = Vec::new();
        for mode in [DocumentTabHeight::Standard, DocumentTabHeight::Compact] {
            root.values.set(mode);
            windows.root_env(root.clone());
            for _ in 0..3 {
                windows.frame(vec![], vec![], |ui| {
                    ui.with_layout(layout, |ui| {
                        let output = CanvasPanel::new()
                            .tabs(|ui, _| {
                                let _ = DocumentTabs::new("Documents", &tabs).selected(0).show(ui);
                            })
                            .show(ui, |_, _| {});
                        placed = output.tabs.map(|pane| (pane, output.document, output.response.id));
                    });
                });
            }
            ids.push(placed.expect("the panel shows its tab strip").2);
        }
        assert_eq!(ids[0], ids[1], "changing tab height keeps the document's ID");
        let (pane, document, _) = placed.expect("the panel shows its tab strip");
        assert!(document.is_positive(), "the document remains visible below the tab pane");
        assert!((pane.bottom() - document.top()).abs() < 0.5, "the pane {pane:?} ends at the document {document:?}");
        assert!((pane.width() - document.width()).abs() < 0.5, "the pane and the document span the same width");
    }
}
