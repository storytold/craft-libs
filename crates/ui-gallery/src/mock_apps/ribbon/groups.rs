//! The ribbon's groups: the same kinds of control for each document, differing in what the buttons name.

use craft_behavior::IconId;
use craft_menu::{Gallery, GalleryFace, GalleryItem, RibbonGroup, RibbonRow};
use craft_ui::buttons::{Arrangement, Button, SplitButton, ToggleButton};
use craft_ui::choice::Segmented;
use craft_ui::contract::{Bind, Entry, Gap, Show as _, ShowContainer as _};
use craft_ui::layout_components::Stack;
use craft_ui::list::ThumbAspect;
use craft_ui::pickers::Select;
use craft_ui::runtime::env::Label;
use craft_ui::tile_grid::CaptionPlace;
use egui::Ui;

use super::Kind;

/// The groups of ribbon tab `tab` for `kind`.
pub(super) fn show(row: &mut RibbonRow<'_>, kind: Kind, tab: usize) {
    match tab {
        0 => home(row, kind),
        1 => insert(row, kind),
        _ => other(row, tab),
    }
}

/// A large button over its label.
fn large(ui: &mut Ui, label: &'static str, icon: &'static str) {
    Button::new(label).icon(IconId::new(icon)).arrangement(Arrangement::Stacked).show(ui);
}

/// A column of small buttons.
fn small(ui: &mut Ui, buttons: &[(&'static str, &'static str)]) {
    Stack::new().gap(Gap::Tight).show(ui, |ui, _| {
        for (label, icon) in buttons {
            Button::new(*label).icon(IconId::new(icon)).show(ui);
        }
    });
}

fn group(row: &mut RibbonRow<'_>, key: u8, title: &'static str, icon: &'static str, body: impl FnMut(&mut Ui)) {
    row.group(RibbonGroup::new(key, title, IconId::new(icon).into()), body);
}

fn home(row: &mut RibbonRow<'_>, kind: Kind) {
    let paste = [Entry::new(0_u8, "Paste"), Entry::new(1, "Paste Special")];
    group(row, 0, "Clipboard", "copy", |ui| {
        SplitButton::new("Paste", &paste).icon(IconId::new("file")).arrangement(Arrangement::Stacked).show(ui);
        small(ui, &[("Cut", "scissors"), ("Copy", "copy")]);
    });
    let fonts = [Entry::new(0_u8, "Aptos"), Entry::new(1, "Georgia"), Entry::new(2, "Menlo")];
    let sizes = [Entry::new(0_u8, "11"), Entry::new(1, "12"), Entry::new(2, "14")];
    group(row, 1, "Font", "pencil", |ui| {
        Stack::new().gap(Gap::Tight).show(ui, |ui, _| {
            Select::new("Font", Bind::given(0_u8), &fonts).show(ui);
            Select::new("Size", Bind::given(0_u8), &sizes).show(ui);
            for (label, on) in [("Bold", true), ("Italic", false), ("Underline", false)] {
                ToggleButton::new(label, Bind::given(on)).show(ui);
            }
        });
    });
    match kind {
        Kind::Word => {
            let align = [
                Entry::new(0_u8, "Left").icon(IconId::new("align_edge_left")),
                Entry::new(1, "Center").icon(IconId::new("align_edge_hcenter")),
                Entry::new(2, "Right").icon(IconId::new("align_edge_right")),
            ];
            group(row, 2, "Paragraph", "list", |ui| {
                Stack::new().gap(Gap::Tight).show(ui, |ui, _| {
                    ToggleButton::new("Bullets", Bind::given(true)).icon(IconId::new("list")).show(ui);
                    Segmented::new("Alignment", Bind::given(0_u8), &align).show(ui);
                });
            });
            styles(row);
        }
        Kind::Grid => {
            let formats = [Entry::new(0_u8, "General"), Entry::new(1, "Number"), Entry::new(2, "Currency"), Entry::new(3, "Percent")];
            let merge = [Entry::new(0_u8, "Merge and Center"), Entry::new(1, "Unmerge")];
            group(row, 2, "Number", "layout_grid", |ui| {
                Stack::new().gap(Gap::Tight).show(ui, |ui, _| {
                    Select::new("Number format", Bind::given(1_u8), &formats).show(ui);
                    SplitButton::new("Merge", &merge).icon(IconId::new("layout_grid")).show(ui);
                });
            });
            group(row, 3, "Cells", "plus", |ui| small(ui, &[("Insert", "plus"), ("Delete", "trash")]));
        }
        Kind::Deck => {
            let layouts = [Entry::new(0_u8, "Title Slide"), Entry::new(1, "Title and Content"), Entry::new(2, "Two Content")];
            let new = [Entry::new(0_u8, "New Slide"), Entry::new(1, "Duplicate Slide")];
            group(row, 2, "Slides", "plus", |ui| {
                SplitButton::new("New Slide", &new).icon(IconId::new("plus")).arrangement(Arrangement::Stacked).show(ui);
                Select::new("Layout", Bind::given(1_u8), &layouts).show(ui);
            });
        }
    }
    group(row, 9, "Editing", "search", |ui| small(ui, &[("Find", "search"), ("Replace", "swap_horizontal")]));
}

/// Draws one style sample into a rect.
type StylePaint = Box<dyn Fn(&craft_ui::primitives::ContentPainterCx, egui::Rect)>;

/// The styles gallery of the Word ribbon: wide samples named under their pictures.
fn styles(row: &mut RibbonRow<'_>) {
    const NAMES: [&str; 6] = ["Normal", "Heading 1", "Heading 2", "Title", "Quote", "Caption"];
    let paints: Vec<StylePaint> = (0..NAMES.len())
        .map(|at| Box::new(move |cx: &craft_ui::primitives::ContentPainterCx, rect| super::work::style_sample(cx, rect, at)) as _)
        .collect();
    let items: Vec<GalleryItem<'_, usize>> = paints
        .iter()
        .enumerate()
        .map(|(at, paint)| GalleryItem { key: at, label: Label::from(NAMES[at]), face: GalleryFace::Paint(&**paint) })
        .collect();
    let current = 0;
    group(row, 4, "Styles", "list", |ui| {
        Gallery::new("Styles", &items, Some(&current)).tiles(5, 3).aspect(ThumbAspect::new(2, 1)).caption(CaptionPlace::Below).show(ui);
    });
}

fn insert(row: &mut RibbonRow<'_>, kind: Kind) {
    group(row, 10, "Pages", "new_file", |ui| {
        large(ui, if kind == Kind::Deck { "New Slide" } else { "Blank Page" }, "new_file");
    });
    group(row, 11, "Tables", "layout_grid", |ui| large(ui, "Table", "layout_grid"));
    group(row, 12, "Illustrations", "image", |ui| {
        large(ui, "Pictures", "image");
        small(ui, &[("Shapes", "marquee_rect"), ("Icons", "star_filled")]);
    });
    group(row, 13, "Links", "link", |ui| small(ui, &[("Link", "link"), ("Bookmark", "bookmark")]));
}

fn other(row: &mut RibbonRow<'_>, tab: usize) {
    let titles = [["Margins", "Orientation"], ["Spelling", "Comments"], ["Zoom", "Window"]];
    for (at, title) in titles[tab.saturating_sub(2).min(2)].into_iter().enumerate() {
        group(row, 20 + at as u8, title, "settings", |ui| large(ui, title, "settings"));
    }
}
