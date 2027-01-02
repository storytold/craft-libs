//! `Bar`: a body too wide for the bar shrinks its members before it scrolls, a captioned field among them too; a
//! bar gives way from its end, a status bar's trailing group keeps its width, and a row of labelled controls in it
//! lays out under right-to-left.

use craft_behavior::IconId;
use craft_behavior::kurbo::Size;
use craft_host::target::Os;
use craft_theme::ControlSize;
use craft_theme::variant::Tone;
use craft_ui::bars::{
    Bar, BarGroup, BarKind, BarTool, BreadcrumbBar, StatusItem, StatusMessage, StatusMessageLook, StatusProgress, StatusReadout, StatusValues,
    path_crumbs,
};
use craft_ui::buttons::{Button, IconButton, Link};
use craft_ui::choice::{Checkbox, Segmented};
use craft_ui::contract::{Bind, Entry, Pad, Props as _, Role, Scroll, Show as _, ShowContainer as _, Sizing, clicked};
use craft_ui::display::Text;
use craft_ui::form::Field;
use craft_ui::layout::RowUnitCount;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::menu::bar::{MenuBar, MenuTitle};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::pickers::Select;
use craft_ui::runtime::commands::EditCommands;
use craft_ui::runtime::env::LayerSize;
use craft_ui::runtime::env::with_env;
use craft_ui::style::GlyphRole;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::layout::Block;
use craft_ui::testing::pointer::{moved, secondary};
use craft_ui::testing::{Fixture, shrink_least_runs, trial};
use craft_ui::text::TextField;
use egui::{Event, Key, Modifiers, Rect, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const SLACK: f32 = 0.5;

/// A click on a segment of a tool bar, by the pointer or by its accessibility action, picks the tool and leaves the
/// keyboard where it was, as production's buttons did, so Space after a tool pick still plays (L-205); a segment in an
/// options bar takes the focus on its accessibility click.
#[trial]
fn a_click_on_a_tool_bar_segment_leaves_the_focus_where_it_was() {
    let run = |kind: BarKind| {
        let picked = Rc::new(Cell::new(0u8));
        let seen = picked.clone();
        let mut fixture = Fixture::new(move |ui| {
            Button::new("Play").show(ui);
            Bar::new("Tools", kind).show(ui, |ui, _| {
                let entries = [Entry::new(0u8, "Draw"), Entry::new(1u8, "Paint")];
                let mut tool = seen.get();
                Segmented::new("Tool", Bind::bound(&mut tool), &entries).show(ui);
                seen.set(tool);
            });
        });
        fixture.settle();
        let play = fixture.by_label("Play").expect("the Play button");
        fixture.access(AccessActionKind::Focus, &play).settle();
        let before = fixture.focused_stop().map(|(id, _)| id);
        assert!(before.is_some(), "Play holds the focus");
        let paint = fixture.by_label("Paint").expect("the Paint segment");
        fixture.click(&paint).settle();
        assert_eq!(picked.get(), 1, "the click picks the tool");
        assert_eq!(fixture.focused_stop().map(|(id, _)| id), before, "a pointer click leaves the focus on Play");
        let draw = fixture.by_label("Draw").expect("the Draw segment");
        fixture.access(AccessActionKind::Click, &draw).settle();
        assert_eq!(picked.get(), 0, "the accessibility click picks the tool");
        fixture.focused_stop().map(|(id, _)| id) == before
    };
    assert!(run(BarKind::Tool), "an accessibility click on a tool bar's segment leaves the focus on Play");
    assert!(!run(BarKind::Options), "an options bar's segment takes it");
}

/// Regression (L-207): a menu bar inside a tool bar took the tool bar's leave-the-focus press, so a click by its
/// accessibility action no longer opened the menu. A pointer press and an accessibility click both open it.
#[trial]
fn a_menu_bar_in_a_tool_bar_opens_on_a_pointer_press_and_on_an_accessibility_click() {
    let open = |by_access: bool| {
        let mut fixture = Fixture::new(|ui| {
            Button::new("Play").show(ui);
            Bar::new("Tools", BarKind::Tool).show(ui, |ui, _| {
                let titles = vec![MenuTitle::new("&File", |ui| {
                    MenuItem::new("&Save").show(ui);
                })];
                MenuBar::new("Main menu", titles).show(ui);
            });
        });
        fixture.os(Os::Linux);
        fixture.settle();
        let play = fixture.by_label("Play").expect("the Play button");
        fixture.access(AccessActionKind::Focus, &play).settle();
        let file = fixture.by_label("File").expect("the File title");
        if by_access {
            fixture.access(AccessActionKind::Click, &file).settle();
        } else {
            fixture.click(&file).settle();
        }
        fixture.by_label("Save").is_some()
    };
    assert!(open(false), "a pointer press on File opens its menu");
    assert!(open(true), "an accessibility click on File opens its menu");
}

/// The picker shares one focus and anchor across both glyphs, while the same response still opens Reset on right-click.
#[trial]
fn a_tool_picker_uses_one_named_button_for_its_icon_and_arrow() {
    let open = Rc::new(Cell::new(false));
    let shown_open = Rc::clone(&open);
    let mut fixture = Fixture::new(move |ui| {
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            let tool = BarTool::new(IconId::new("crop"), "Crop Tool").preset_picker(shown_open.get()).show(ui);
            if clicked(&tool.response) {
                shown_open.set(!shown_open.get());
            }
            Menu::context("Tool options", &tool.response).show(ui, |ui, _| {
                MenuItem::new("Reset Tool").show(ui);
            });
        });
    });
    fixture.settle();
    let tool = fixture.by_label("Crop Tool").expect("the accessible picker button");
    assert_eq!(fixture.by_role(Role::BUTTON).len(), 1);
    assert_eq!(fixture.tree().expanded_of(tool.node), Some(false));
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    fixture.key(Key::Space, Modifiers::NONE).settle();
    assert_eq!(fixture.tree().expanded_of(tool.node), Some(true), "Tab reaches the picker and Space opens it");
    fixture.key(Key::Space, Modifiers::NONE).settle();
    assert_eq!(fixture.tree().expanded_of(tool.node), Some(false), "Space closes the picker again");

    let icon = egui::pos2(tool.rect.left() + tool.rect.width() * 0.25, tool.rect.center().y);
    let arrow = egui::pos2(tool.rect.right() - tool.rect.width() * 0.15, tool.rect.center().y);

    for (point, expanded) in [(icon, true), (arrow, false)] {
        fixture.frame(vec![moved(point)]);
        fixture.advance(craft_ui::contract::tooltip::DELAY).settle();
        assert!(fixture.by_role(Role::TOOLTIP).is_empty(), "hover must not show a tooltip, even an empty one");
        fixture.click_at(point).settle();
        assert_eq!(fixture.tree().expanded_of(tool.node), Some(expanded), "both glyphs dispatch through the picker button");
    }
    fixture.frame(vec![moved(icon)]);
    fixture.frame(vec![secondary(icon, true)]);
    fixture.frame(vec![secondary(icon, false)]);
    fixture.settle();
    assert!(fixture.by_label("Reset Tool").is_some(), "right-click still opens the host's context menu");
    assert!(!open.get(), "opening Reset does not also open the picker");
}

/// Both dropdown glyphs fit the arrow side of an icon button placed in a narrower slot.
#[trial]
fn a_tool_picker_arrow_fits_its_narrow_button() {
    use craft_ui::buttons::PopupMark;
    use craft_ui::contract::PopupKind;
    use craft_ui::controls::disclosure::DropdownArrow;

    for (look, filled) in [(DropdownArrow::Chevron, false), (DropdownArrow::Triangle, true)] {
        let mut fixture = Fixture::new(|ui| {
            let rect = Rect::from_min_size(ui.cursor().min + Vec2::splat(8.0), Vec2::new(12.0, 24.0));
            IconButton::new(IconId::new("crop")).label("Crop Tool").popup(PopupKind::Dialog).popup_mark(PopupMark::Beside).show_at(ui, rect);
        });
        // Keep the triangle's three corners directly observable by omitting its feathering ring.
        fixture.ctx().tessellation_options_mut(|options| options.feathering = false);
        fixture.root_value(look).settle();
        let button = fixture.by_label("Crop Tool").expect("the narrow picker button");
        let in_arrow_half = |point| button.rect.contains(point) && point.x > button.rect.center().x;
        let painted = fixture.frame_shapes().iter().any(|shape| match shape {
            egui::Shape::Path(path) if !filled => !path.closed && path.points.len() == 3 && path.points.iter().copied().all(in_arrow_half),
            egui::Shape::Mesh(mesh) if filled => {
                mesh.texture_id == egui::TextureId::default()
                    && mesh.indices.len() == 3
                    && mesh.vertices.len() == 3
                    && mesh.vertices.iter().all(|vertex| in_arrow_half(vertex.pos))
            }
            _ => false,
        });
        assert!(painted, "{look:?} is painted inside the arrow side of the narrow picker");
    }
}

/// Painted hints and over-picture bars must resolve one surface in the current theme, rather than maintaining two
/// scrim recipes which can drift when the theme changes. Chrome bars keep their existing props surface.
#[trial]
fn an_over_picture_bar_and_a_painted_hint_share_their_surface() {
    use craft_theme::{Contrast, Mode};
    use craft_ui::primitives::ContentPainterCx;
    use craft_ui::runtime::env::Env;
    use craft_ui::style::{Ink, StateSet};
    use std::cell::RefCell;

    let hint_look = Rc::new(RefCell::new(None));
    let shown_hint = Rc::clone(&hint_look);
    let mut fixture = Fixture::new(move |ui| {
        Bar::new("Chrome tools", BarKind::Tool).show(ui, |ui, _| {
            Button::new("Chrome action").show(ui);
        });
        let bar = Bar::new("Picture tools", BarKind::Tool).over_picture().show(ui, |ui, _| {
            Button::new("Picture action").show(ui);
        });
        let env = Env::of(ui);
        let content = ContentPainterCx::new(ui.painter().clone(), &env, Ink::OnDark);
        let look = content.style_cx().over_picture_surface();
        let hint = bar.response.rect.translate(egui::vec2(0.0, bar.response.rect.height()));
        content.with_draw(|draw| draw.surface_look(hint, &look, &StateSet::default()));
        *shown_hint.borrow_mut() = Some(look);
    });
    for mode in [Mode::Light, Mode::Dark] {
        fixture.theme(mode, Contrast::Standard).settle();
        let styles = fixture.styles_of(std::any::type_name::<Bar<'static>>());
        let hint = hint_look.borrow();
        let hint = hint.as_ref().expect("the hint resolved its surface");
        // The record holds the bar's style under every theme shown so far; one of them is this theme's.
        assert!(styles.iter().any(|style| style.looks.surface.as_ref() == Some(hint)), "bars and painted hints use the same current surface");
        assert!(styles.iter().any(|style| style.looks.surface.is_none()), "Chrome keeps its existing props surface");
        assert!(hint.radius.nw > egui::CornerRadius::ZERO.nw, "a painted hint keeps the rounded pill surface");
    }
}

/// A seek track over a picture fills in the accent, as a player's progress does; the same track on a chrome bar keeps
/// the muted fill.
#[trial]
fn an_over_picture_bars_track_fills_in_the_accent() {
    use craft_theme::{Contrast, Mode};
    use craft_ui::testing::style::tokens;
    use craft_ui::value_drag::Slider;

    fn fills(shapes: impl IntoIterator<Item = egui::Shape>, out: &mut Vec<egui::Color32>) {
        for shape in shapes {
            match shape {
                egui::Shape::Vec(nested) => fills(nested, out),
                egui::Shape::Rect(rect) => out.push(rect.fill),
                egui::Shape::Path(path) => out.push(path.fill),
                egui::Shape::Circle(circle) => out.push(circle.fill),
                egui::Shape::Mesh(mesh) => out.extend(mesh.vertices.iter().map(|vertex| vertex.color)),
                _ => {}
            }
        }
    }
    let [r, g, b, a] = tokens(Mode::Light, Contrast::Standard).color.accent.indicator.0;
    let accent = egui::Color32::from_rgba_unmultiplied(r, g, b, a);
    for over_picture in [false, true] {
        let mut fixture = Fixture::new(move |ui| {
            let bar = Bar::new("Media", BarKind::Tool);
            let bar = if over_picture { bar.over_picture() } else { bar };
            bar.show(ui, |ui, _| {
                Slider::new(Bind::given(5.0), 0.0..=10.0).sizing(Sizing::FillWidth).label("Seek").show(ui);
            });
        });
        fixture.theme(Mode::Light, Contrast::Standard).settle();
        fixture.record_paint().settle();
        let output = fixture.take_paint().expect("the pass was recorded");
        let mut painted = Vec::new();
        fills(output.shapes.into_iter().map(|clipped| clipped.shape), &mut painted);
        assert_eq!(painted.contains(&accent), over_picture, "the track's fill is the accent only over a picture");
    }
}

/// The members of an over-picture bar read on its scrim: their labels and glyphs take the scrim's ink, not the
/// panel's, which is dark on a light theme and vanished into the dark pill.
#[trial]
fn an_over_picture_bars_members_read_on_its_scrim() {
    use craft_theme::{Contrast, Mode, Rgba, contrast_ratio, non_text_contrast_min, text_contrast_min};
    use craft_ui::buttons::ToggleButton;
    use craft_ui::testing::style::tokens;

    let mut fixture = Fixture::new(|ui| {
        Bar::new("Picture tools", BarKind::Tool).over_picture().show(ui, |ui, _| {
            IconButton::new(IconId::new("chevron_left")).label("Previous").show(ui);
            ToggleButton::new("Pen", Bind::given(false)).icon(IconId::new("pencil")).icon_only().show(ui);
            ToggleButton::new("Black", Bind::given(false)).show(ui);
            Button::new("End").show(ui);
        });
    });
    let rest = |color: &craft_theme::Stateful<craft_ui::style::StyleColor>| Rgba(color.off.rest.egui().to_array());
    for mode in [Mode::Light, Mode::Dark] {
        fixture.theme(mode, Contrast::Standard).settle();
        let scrim = tokens(mode, Contrast::Standard).color.surface.scrim;
        for member in
            [std::any::type_name::<IconButton<'static>>(), std::any::type_name::<ToggleButton<'static>>(), std::any::type_name::<Button<'static>>()]
        {
            for seen in fixture.styles_of(member) {
                for text in seen.looks.texts.iter().take(1) {
                    let ratio = contrast_ratio(rest(&text.color), scrim);
                    assert!(ratio >= text_contrast_min(Contrast::Standard), "{member} label at {ratio:.2} on the scrim in {mode:?}");
                }
                for icon in seen.looks.icons.iter().take(1) {
                    let ratio = contrast_ratio(rest(&icon.color), scrim);
                    assert!(ratio >= non_text_contrast_min(Contrast::Standard), "{member} glyph at {ratio:.2} on the scrim in {mode:?}");
                }
            }
        }
    }
}

/// The rects of a select and of the last of `buttons` buttons after it, in an options bar `width` wide.
fn bar(width: f32, buttons: usize) -> (Rect, Rect) {
    let seen = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING)));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(0u8, "Current and Below, No Adjustments"), Entry::new(1, "All Layers")];
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            let select = Select::new("Sample", Bind::given(1u8), &entries).sizing(Sizing::Content).show(ui).response.rect;
            let mut last = Rect::NOTHING;
            for at in 0..buttons {
                last = Button::new(format!("Button {at}")).show(ui).rect;
            }
            out.set((select, last));
        });
    });
    fixture.room(Vec2::new(width, 80.0)).settle();
    seen.get()
}

/// The bar and its first two icon buttons, in a tool bar whose members are at `size`.
fn tool_bar(size: Option<ControlSize>) -> (Rect, [Rect; 2]) {
    let seen = Rc::new(Cell::new((Rect::NOTHING, [Rect::NOTHING; 2])));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let mut bar = Bar::new("Tools", BarKind::Tool);
        if let Some(size) = size {
            bar = bar.control_size(size);
        }
        let mut buttons = [Rect::NOTHING; 2];
        let shown = bar.show(ui, |ui, _| {
            for (at, name) in ["frame", "grid"].into_iter().enumerate() {
                buttons[at] = IconButton::new(IconId::new(name)).label(name).show(ui).rect;
            }
        });
        out.set((shown.output.response.rect, buttons));
    });
    fixture.room(Vec2::new(400.0, 80.0)).settle();
    seen.get()
}

/// A tool bar given the small control size sets its buttons at a shorter pitch in a lower bar, each button whole inside it.
#[trial]
fn a_bar_of_small_controls_sets_its_buttons_closer_in_a_lower_bar() {
    let (standard, [a, b]) = tool_bar(None);
    let (small, [c, d]) = tool_bar(Some(ControlSize::Sm));
    assert!(d.min.x - c.min.x + SLACK < b.min.x - a.min.x, "the small buttons sit closer: {c:?} {d:?} against {a:?} {b:?}");
    assert!(small.height() + SLACK < standard.height(), "the bar is lower: {small:?} against {standard:?}");
    for button in [c, d] {
        assert!(button.is_positive() && small.expand(SLACK).contains_rect(button), "each button shows whole in {small:?}: {button:?}");
    }
}

#[trial]
fn a_bar_too_narrow_for_its_members_elides_a_select_before_it_scrolls() {
    let (wide, _) = bar(900.0, 1);
    let (select, button) = bar(200.0, 1);
    assert!(select.width() < wide.width() - SLACK, "the select kept its width {} in a narrow bar", select.width());
    assert!(button.max.x <= 200.0 + SLACK, "the last member ends at {} past the bar's end", button.max.x);
    // Buttons do not shrink: when even the select's least leaves no room for them, the select keeps its width (at most
    // the bar's room) and the rest scrolls.
    let (crowded, button) = bar(200.0, 6);
    assert!(button.max.x > 200.0, "six buttons fit a 200-point bar: {button:?}");
    assert!(crowded.width() > select.width() + SLACK, "the select narrowed to {} in a bar that scrolls anyway", crowded.width());
}

/// What a captioned select in an options bar `width` wide shows, with `buttons` buttons after it.
struct Captioned {
    select: Rect,
    caption: Rect,
    last: Rect,
    /// Whether a row asked its body units for their least widths.
    probed: bool,
}

fn captioned(width: f32, buttons: usize) -> Captioned {
    let seen = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING)));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(0u8, "Current and Below, No Adjustments"), Entry::new(1, "All Layers")];
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            let select = Field::new("Sample").show(ui, |ui, _| Select::new("Sample", Bind::given(0u8), &entries).show(ui).response.rect);
            let mut last = Rect::NOTHING;
            for at in 0..buttons {
                last = Button::new(format!("Button {at}")).show(ui).rect;
            }
            out.set((select.inner.unwrap_or(Rect::NOTHING), last));
        });
    });
    fixture.room(Vec2::new(width, 80.0)).settle();
    let (select, last) = seen.get();
    let caption = fixture.texts().iter().find(|text| text.text == "Sample").map_or(Rect::NOTHING, |text| text.rect);
    Captioned { select, caption, last, probed: !shrink_least_runs(fixture.ctx()).is_empty() }
}

#[trial]
fn a_captioned_select_in_a_narrow_bar_narrows_with_its_caption_beside_it_before_the_bar_scrolls() {
    let wide = captioned(900.0, 1);
    assert!(!wide.probed, "a bar its members fit asked a body for its least width");
    let narrow = captioned(260.0, 1);
    assert!(narrow.select.width() < wide.select.width() - SLACK, "the select kept its width {} in a narrow bar", narrow.select.width());
    assert!(narrow.last.max.x <= 260.0 + SLACK, "the last member ends at {} past the bar's end", narrow.last.max.x);
    assert!(
        narrow.caption.max.x <= narrow.select.min.x + SLACK && narrow.caption.center().y > narrow.select.min.y,
        "the caption {:?} is not beside the select {:?}",
        narrow.caption,
        narrow.select
    );
    // Once the field is at its least, the rest scrolls.
    let crowded = captioned(260.0, 6);
    assert!(crowded.last.max.x > 260.0, "six buttons fit a 260-point bar: {:?}", crowded.last);
}

/// The rects of an up button, a path, a search field and a count, in that order, in a tool bar `width` wide.
fn header(width: f32) -> Vec<Rect> {
    let seen = Rc::new(std::cell::RefCell::new(Vec::new()));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let crumbs = path_crumbs("Project");
        let mut search = String::new();
        Bar::new("Header", BarKind::Tool).show(ui, |ui, _| {
            let up = IconButton::new(IconId::new("chevron_up")).label("Up").show(ui).rect;
            let path = BreadcrumbBar::new("Path", &crumbs).show(ui).response.rect;
            let field = TextField::search("Search", Bind::bound(&mut search)).show(ui).response.rect;
            let count = Text::new("1 of 9 items selected").show(ui).rect;
            *out.borrow_mut() = vec![up, path, field, count];
        });
    });
    fixture.room(Vec2::new(width, 80.0)).settle();
    seen.borrow().clone()
}

/// A row that fills a bar of two rows spans the bar, so its members spread to both edges: a bin header's count sits at
/// the end edge after a search field at the field length.
#[trial]
fn a_row_that_fills_a_two_row_bar_spans_it() {
    let seen = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING, Rect::NOTHING)));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let bar = Bar::new("Header", BarKind::Tool).rows(std::num::NonZeroU8::MIN.saturating_add(1)).show(ui, |ui, _| {
            Text::new("Path").show(ui);
            Row::new().fill_width().align(craft_ui::contract::RowAlign::SpaceBetween).show(ui, |ui, _| {
                let mut search = String::new();
                let field = TextField::search("Search", Bind::bound(&mut search)).show(ui).response.rect;
                let count = Text::new("12 items").show(ui).rect;
                (field, count)
            })
        });
        if let Some((field, count)) = bar.inner.and_then(|row| row.inner) {
            out.set((bar.output.response.rect, field, count));
        }
    });
    fixture.room(Vec2::new(600.0, 120.0)).settle();
    let (bar, field, count) = seen.get();
    assert!(
        count.max.x > bar.center().x && count.min.x > field.max.x + field.width(),
        "the count stays beside the field: {field:?} {count:?} in {bar:?}"
    );
}

#[trial]
fn the_members_of_a_tool_bar_never_overlap_as_it_narrows() {
    for width in [900.0, 342.0, 260.0] {
        let rects = header(width);
        for pair in rects.windows(2) {
            assert!(pair[0].max.x <= pair[1].min.x + SLACK, "at {width} points {:?} runs into {:?}", pair[0], pair[1]);
        }
    }
}

/// What a select in an options bar `width` wide shows, with three buttons after it: its rect and whether its text
/// was elided.
fn select_in(width: f32) -> (Rect, bool) {
    let seen = Rc::new(Cell::new(Rect::NOTHING));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(0u8, "Point Sample"), Entry::new(1, "5 by 5 Average")];
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            out.set(Select::new("Sample Size", Bind::given(0u8), &entries).sizing(Sizing::Content).show(ui).response.rect);
            for at in 0..3 {
                Button::new(format!("Button {at}")).show(ui);
            }
        });
    });
    fixture.room(Vec2::new(width, 80.0)).settle();
    let elided = fixture.texts().iter().any(|text| text.text == "Point Sample" && text.elided);
    (seen.get(), elided)
}

#[trial]
fn a_select_in_a_short_bar_narrows_past_a_fields_own_least_and_elides() {
    let (wide, _) = select_in(900.0);
    // The widths at which the buttons after it, at their least, leave the select less than a field's own least.
    let narrowed = (200..=400).step_by(10).map(|width| select_in(width as f32)).find(|(rect, _)| rect.width() < 96.0);
    let Some((narrow, elided)) = narrowed else { panic!("the select stayed at least 96 wide at every width") };
    assert!(narrow.width() < wide.width() - SLACK && elided, "the select {narrow:?} did not elide its pick");
}

/// What a status bar shows: the message's rect (none when it shows nothing), the readout before it, and the trailing
/// group's progress and render-path link.
struct Status {
    message: Option<Rect>,
    readout: Rect,
    progress: Rect,
    link: Rect,
}

impl Default for Status {
    fn default() -> Self {
        Status { message: None, readout: Rect::NOTHING, progress: Rect::NOTHING, link: Rect::NOTHING }
    }
}

fn status_fixture(message: &'static str, seen: Rc<Cell<Status>>) -> Fixture {
    Fixture::new(move |ui| {
        let (mut progress, mut link) = (Rect::NOTHING, Rect::NOTHING);
        let shown = Bar::new("Status", BarKind::Status)
            .trailing(|ui, _| {
                let output = StatusProgress::new("Blur", Some(0.45)).cancel("Cancel").show(ui);
                progress = output.response.rect;
                link = Link::new("CPU Rendering").tone(Tone::Warn).show(ui).rect;
            })
            .show(ui, |ui, _| {
                let readout = Text::new("1200 px x 800 px (72 ppi)").show(ui).rect;
                (readout, StatusMessage::new(message).tone(Tone::Bad).show(ui).map(|shown| shown.rect))
            });
        if let Some((readout, message)) = shown.inner {
            seen.set(Status { message, readout, progress, link });
        }
    })
}

fn status(width: f32, message: &'static str) -> Status {
    let seen = Rc::new(Cell::new(Status::default()));
    status_fixture(message, Rc::clone(&seen)).room(Vec2::new(width, 80.0)).settle();
    seen.take()
}

#[trial]
fn a_narrow_status_bar_cuts_its_message_and_keeps_its_trailing_group_whole() {
    const LONG: &str = "Exported 14 layers to the folder Documents/Exports/2026";
    let wide = status(1200.0, LONG);
    let narrow = status(520.0, LONG);
    let (wide_message, narrow_message) = (wide.message.expect("a message shows"), narrow.message.expect("a cut message shows"));
    assert!(narrow_message.width() < wide_message.width() - SLACK, "the message kept its width {} in a narrow bar", narrow_message.width());
    assert!(narrow_message.max.x <= narrow.progress.min.x + SLACK, "the message runs under the trailing group: {narrow_message:?}");
    assert!((narrow.progress.width() - wide.progress.width()).abs() < SLACK, "the progress narrowed with the bar");
    assert!((narrow.link.width() - wide.link.width()).abs() < SLACK, "the render-path label narrowed with the bar");
    assert!(narrow.link.max.x <= 520.0 + SLACK, "the trailing group ends past the bar at {}", narrow.link.max.x);
    let empty = status(1200.0, "");
    assert!(empty.message.is_none(), "an empty message shows");
    assert!((empty.readout.width() - wide.readout.width()).abs() < SLACK, "an empty message changed the members before it");
}

/// What a tool bar of two search fields and a button shows: the bar's rect and the parts of the fields and the button its view
/// shows.
#[derive(Clone, Copy)]
struct Filling {
    bar: Rect,
    fields: [Rect; 2],
    button: Rect,
}

/// A content-sized column `room` wide holding a block `column` wide and a tool bar of two search fields sized
/// `fields` and a button, after `pages` pages of the bar toward its end.
fn filling_bar(room: f32, column: f32, fields: Sizing, pages: usize) -> Filling {
    let empty = Filling { bar: Rect::NOTHING, fields: [Rect::NOTHING; 2], button: Rect::NOTHING };
    let seen = Rc::new(Cell::new(empty));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let (mut name, mut kind) = (String::new(), String::new());
        Stack::new().show(ui, |ui, _| {
            Block::new(Vec2::new(column, 20.0)).show(ui);
            let mut shown = empty;
            let bar = Bar::new("Filters", BarKind::Tool).show(ui, |ui, _| {
                shown.fields[0] = TextField::search("Name", Bind::bound(&mut name)).sizing(fields).show(ui).response.interact_rect;
                shown.fields[1] = TextField::search("Kind", Bind::bound(&mut kind)).sizing(fields).show(ui).response.interact_rect;
                shown.button = Button::new("Apply").show(ui).interact_rect;
            });
            shown.bar = bar.output.response.rect;
            out.set(shown);
        });
    });
    fixture.room(Vec2::new(room, 200.0)).settle();
    for _ in 0..pages {
        let target = fixture.by_label("Filters").expect("the bar is in the tree");
        fixture.access(AccessActionKind::ScrollRight, &target).settle();
    }
    seen.get()
}

#[trial]
fn filling_bar_members_keep_their_natural_width_and_the_bar_scrolls() {
    // A bar's row scrolls along x, so a content-sized field there measures at its natural width.
    let natural = filling_bar(1400.0, 1000.0, Sizing::Content, 0).fields;
    let held = filling_bar(1400.0, 1000.0, Sizing::FillWidth, 0);
    let dump = format!("bar {:?}, fields {:?}, button {:?}", held.bar, held.fields, held.button);
    assert!(held.bar.width() >= 1000.0 - SLACK, "the bar is held across its column: {dump}");
    assert!(held.fields[0].width() > natural[0].width() + SLACK, "the fields fill the bar held at the column's width: {dump}");
    let (lead, trail) = (held.fields[0].min.x - held.bar.min.x, held.bar.max.x - held.button.max.x);
    assert!((lead - trail).abs() < 1.0, "the button reaches the bar's end, as the first field its start: {dump}");
    // Narrowed, the members keep their widths and the bar scrolls. A member's shown rect is the part the bar's view
    // shows (its interact rect), so the bar is paged toward its end: on some page each field shows at least its natural width and the
    // button shows whole, and on no page do two members overlap.
    let button = held.button.width();
    let (mut widest, mut button_whole) = ([0.0_f32; 2], Vec::new());
    for pages in 0..=12 {
        let page = filling_bar(200.0, 100.0, Sizing::FillWidth, pages);
        let dump = format!("page {pages}: bar {:?}, fields {:?}, button {:?}", page.bar, page.fields, page.button);
        let shown: Vec<Rect> = page.fields.iter().chain([&page.button]).copied().filter(|rect| rect.is_positive()).collect();
        for (at, first) in shown.iter().enumerate() {
            for second in &shown[at + 1..] {
                assert!(first.intersect(*second).width() <= SLACK, "two members overlap: {dump}");
            }
        }
        for (widest, field) in widest.iter_mut().zip(page.fields) {
            if field.is_positive() {
                *widest = widest.max(field.width());
            }
        }
        button_whole.push(page.button.is_positive() && (page.button.width() - button).abs() < SLACK);
    }
    for (widest, natural) in widest.iter().zip(natural) {
        assert!(*widest >= natural.width() - SLACK, "a field never showed its natural width {}: at most {widest}", natural.width());
    }
    assert!(!button_whole[0], "the members fit the narrow bar unscrolled");
    assert!(button_whole.contains(&true), "the bar does not scroll to show its last member whole: {button_whole:?}");
}

/// A tool bar `width` wide with ten plain egui buttons, and what the presses on it did.
struct EguiKeys {
    fixture: Fixture,
    /// The rect of each button and how often it was clicked.
    keys: Rc<RefCell<Vec<(Rect, u32)>>>,
    bar: Rc<Cell<Rect>>,
}

fn egui_keys(width: f32) -> EguiKeys {
    let keys = Rc::new(RefCell::new(vec![(Rect::NOTHING, 0); 10]));
    let bar = Rc::new(Cell::new(Rect::NOTHING));
    let (seen, shown) = (Rc::clone(&keys), Rc::clone(&bar));
    let mut fixture = Fixture::new(move |ui| {
        let out = Bar::new("Tools", BarKind::Tool).show(ui, |ui, _| {
            for (at, key) in seen.borrow_mut().iter_mut().enumerate() {
                let response = ui.add(egui::Button::new(at.to_string()).min_size(Vec2::new(20.0, 12.0)).small());
                *key = (response.rect, key.1 + u32::from(response.clicked()));
            }
        });
        shown.set(out.response.rect);
    });
    // The bar's own height, so its scroll bar shows.
    fixture.room(Vec2::new(width, 28.0)).settle();
    EguiKeys { fixture, keys, bar }
}

/// A press just above a plain egui button in a tool bar reaches the button, as it does in egui alone, whether the bar's
/// row fits or scrolls; a drag of the scroll bar still scrolls the row, and a press on it reaches no button.
#[trial]
fn a_bar_leaves_a_press_beside_an_egui_button_to_the_button() {
    for (width, scrolls) in [(600.0, false), (120.0, true)] {
        let EguiKeys { mut fixture, keys, bar } = egui_keys(width);
        let clicks = |keys: &RefCell<Vec<(Rect, u32)>>| keys.borrow().iter().map(|key| key.1).collect::<Vec<_>>();
        let (first, last) = (keys.borrow()[1].0, keys.borrow()[9].0);
        assert_eq!(last.max.x > width, scrolls, "the row at {width}: {last:?}");
        fixture.click_at(egui::pos2(first.center().x, first.min.y - 2.0));
        let mut expected = vec![0; 10];
        expected[1] = 1;
        assert_eq!(clicks(&keys), expected, "a near miss at {width}");
        if scrolls {
            let thumb = egui::pos2(bar.get().min.x + 20.0, bar.get().max.y - 2.0);
            fixture.drag_at(thumb, Vec2::new(40.0, 0.0)).settle();
            assert!(keys.borrow()[1].0.min.x < first.min.x, "the bar's thumb scrolls the row: {:?}", keys.borrow()[1].0);
            assert_eq!(clicks(&keys), expected, "the press on the scroll bar reaches no button");
        }
    }
}

/// A drag that starts on a container's scroll bar, on its thumb or its track, reaches no egui widget behind the
/// container; a click just outside the container does, though the bar is close.
#[trial]
fn a_scroll_bar_keeps_its_own_presses_from_an_egui_widget_behind_the_container() {
    let behind = Rc::new(Cell::new((0, 0)));
    let seen = Rc::clone(&behind);
    let container = Rect::from_min_size(egui::pos2(20.0, 20.0), Vec2::new(200.0, 150.0));
    let mut fixture = Fixture::new(move |ui| {
        let response = ui.interact(ui.max_rect(), ui.scope_id().with("behind"), egui::Sense::click_and_drag());
        let (drags, clicks) = seen.get();
        seen.set((drags + u32::from(response.drag_started()), clicks + u32::from(response.clicked())));
        Stack::new().label("Rows").fill().scroll(Scroll::vertical()).show_at(ui, container, |ui, _| {
            for row in 0..40 {
                ui.label(format!("Row {row}"));
            }
        });
    });
    fixture.room(Vec2::new(400.0, 300.0)).settle();
    let on_bar = container.max.x - 4.0;
    for (part, y) in [("thumb", container.min.y + 10.0), ("track", container.max.y - 6.0)] {
        fixture.advance(1.0).drag_at(egui::pos2(on_bar, y), Vec2::new(0.0, 30.0)).settle();
        assert_eq!(behind.get(), (0, 0), "a drag from the {part}");
    }
    fixture.advance(1.0).click_at(egui::pos2(container.max.x + 1.0, container.max.y - 6.0)).settle();
    assert_eq!(behind.get(), (0, 1), "a click beside the container");
}

/// A container shown through a transform: its scroll bar scrolls it, and a press just beside a plain egui button in it
/// reaches the button.
#[trial]
fn a_scroll_bar_of_a_transformed_container_takes_its_own_presses_only() {
    let container = Rect::from_min_size(egui::pos2(20.0, 20.0), Vec2::new(200.0, 150.0));
    for scroll in [Scroll::vertical(), Scroll::vertical().overlay().at_rest()] {
        let id = egui::Id::unique("transformed rows");
        let button = Rc::new(Cell::new((Rect::NOTHING, 0)));
        let seen = Rc::clone(&button);
        let mut fixture = Fixture::new(move |ui| {
            let transform = craft_behavior::CanvasTransform::new(1.0, Vec2::ZERO);
            Stack::new().label("Rows").fill().scroll(scroll).transform(transform).id(id).show_at(ui, container, |ui, _| {
                let response = ui.add(egui::Button::new("Go").min_size(Vec2::new(20.0, 12.0)).small());
                seen.set((response.rect, seen.get().1 + u32::from(response.clicked())));
                for row in 0..40 {
                    ui.label(format!("Row {row}"));
                }
            });
        });
        fixture.room(Vec2::new(400.0, 300.0)).settle();
        let rect = button.get().0;
        fixture.click_at(egui::pos2(rect.max.x + 2.0, rect.center().y)).settle();
        assert_eq!(button.get().1, 1, "{scroll:?}: a press beside the button");
        fixture.advance(1.0).drag_at(egui::pos2(container.max.x - 3.0, container.min.y + 10.0), Vec2::new(0.0, 30.0)).settle();
        assert!(craft_ui::contract::scroll_position(fixture.ctx(), id).y > 0.0, "{scroll:?}: a drag of the thumb");
        assert_eq!(button.get().1, 1, "{scroll:?}: the press on the bar reaches no button");
    }
}

/// The rects of `count` buttons in a tool bar `width` wide that wraps or scrolls.
fn tools(width: f32, wrap: bool, count: usize) -> Vec<Rect> {
    let seen = Rc::new(std::cell::RefCell::new(Vec::new()));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let bar = Bar::new("Tools", BarKind::Tool);
        let bar = if wrap { bar.wrap() } else { bar };
        bar.show(ui, |ui, _| {
            *out.borrow_mut() = (0..count).map(|at| Button::new(format!("Tool {at}")).show(ui).rect).collect();
        });
    });
    fixture.room(Vec2::new(width, 300.0)).settle();
    seen.borrow().clone()
}

/// The rect of a select with a long entry in a tool bar `width` wide that wraps.
fn wide_member(width: f32) -> Rect {
    let seen = Rc::new(Cell::new(Rect::NOTHING));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(0u8, "Current and Below, No Adjustments"), Entry::new(1, "All Layers")];
        Bar::new("Tools", BarKind::Tool).wrap().show(ui, |ui, _| {
            out.set(Select::new("Sample", Bind::given(0u8), &entries).sizing(Sizing::Content).show(ui).response.rect);
        });
    });
    fixture.room(Vec2::new(width, 300.0)).settle();
    seen.get()
}

#[trial]
fn a_wrapping_bar_continues_on_a_new_line() {
    let plain = tools(200.0, false, 6);
    assert!(plain.last().is_some_and(|last| last.max.x > 200.0), "six tools fit a 200-point bar that scrolls: {plain:?}");
    let wrapped = tools(200.0, true, 6);
    assert_eq!(wrapped.len(), 6, "every member shows");
    for rect in &wrapped {
        assert!(rect.min.x >= -SLACK && rect.max.x <= 200.0 + SLACK, "{rect:?} lies past the bar's edge");
    }
    let first_line = wrapped[0].center().y;
    assert!(wrapped.iter().any(|rect| rect.center().y > first_line + SLACK), "no member continued on a new line: {wrapped:?}");
    for pair in wrapped.windows(2) {
        let (before, after) = (pair[0], pair[1]);
        let same_line = (before.center().y - after.center().y).abs() < SLACK;
        assert!(
            (same_line && before.max.x <= after.min.x + SLACK) || after.center().y > before.center().y + SLACK,
            "{after:?} is out of reading order after {before:?}"
        );
    }
    let select = wide_member(120.0);
    assert!(select.max.x <= 120.0 + SLACK, "a member wider than the bar kept its width: {select:?}");
}

/// The rects of two buttons, a select showing its short entry beside a long one and a last button in a tool bar
/// `width` wide that wraps.
fn select_among_tools(width: f32) -> [Rect; 4] {
    let seen = Rc::new(Cell::new([Rect::NOTHING; 4]));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(0u8, "Current and Below, No Adjustments"), Entry::new(1, "All Layers")];
        Bar::new("Tools", BarKind::Tool).wrap().show(ui, |ui, _| {
            let first = Button::new("Create Outlines").show(ui).rect;
            let second = Button::new("Duplicate").show(ui).rect;
            let select = Select::new("Sample", Bind::given(1u8), &entries).show(ui).response.rect;
            let last = IconButton::new(IconId::new("more")).label("More").show(ui).rect;
            out.set([first, second, select, last]);
        });
    });
    fixture.room(Vec2::new(width, 300.0)).settle();
    seen.get()
}

#[trial]
fn a_wrapping_bar_narrows_its_select_to_one_line_before_it_wraps() {
    let natural = select_among_tools(2000.0);
    let line = natural[0].center().y;
    assert!(natural.iter().all(|rect| (rect.center().y - line).abs() < SLACK), "a wide bar holds its members on one line: {natural:?}");
    let width = natural[3].max.x - natural[2].width() / 4.0;
    let narrowed = select_among_tools(width);
    for rect in narrowed {
        assert!((rect.center().y - narrowed[0].center().y).abs() < SLACK, "{rect:?} went on a new line in a bar {width} wide: {narrowed:?}");
        assert!(rect.max.x <= width + SLACK, "{rect:?} lies past the bar's edge at {width}");
    }
    assert!(narrowed[2].width() + SLACK < natural[2].width(), "the select narrows: {:?} against {:?}", narrowed[2], natural[2]);
    let wrapped = select_among_tools(natural[1].max.x);
    assert!(wrapped[3].center().y > wrapped[0].center().y + SLACK, "a bar too narrow for its members at their least wraps: {wrapped:?}");
}

/// Whether a ranked row's button shows in a tool bar `width` wide that wraps, beside a select it can narrow, with the
/// select's rect.
fn ranked_beside_select(width: f32) -> (bool, Rect) {
    let seen = Rc::new(Cell::new(Rect::NOTHING));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(0u8, "Current and Below, No Adjustments"), Entry::new(1, "All Layers")];
        Bar::new("Tools", BarKind::Tool).wrap().show(ui, |ui, _| {
            Row::new().fit_rank(1).show(ui, |ui, _| {
                Button::new("Low").show(ui);
            });
            out.set(Select::new("Sample", Bind::given(1u8), &entries).show(ui).response.rect);
        });
    });
    fixture.room(Vec2::new(width, 300.0)).settle();
    (fixture.by_label("Low").is_some(), seen.get())
}

#[trial]
fn a_wrapping_bar_keeps_a_ranked_member_while_its_select_narrows() {
    let (shown, select) = ranked_beside_select(2000.0);
    assert!(shown, "a wide bar shows the ranked button");
    let width = select.max.x - select.width() / 4.0;
    let (shown, narrowed) = ranked_beside_select(width);
    assert!(narrowed.width() + SLACK < select.width(), "the select narrows: {narrowed:?} against {select:?}");
    assert!(shown, "the ranked button left a wrapping bar {width} wide");
}

/// What a bar of three rows, ranked 1 and 2 and unranked, `width` wide shows: whether each of their buttons is there.
fn ranked(width: f32) -> [bool; 3] {
    let mut fixture = Fixture::new(|ui| {
        Bar::new("Tools", BarKind::Tool).show(ui, |ui, _| {
            Row::new().fit_rank(1).show(ui, |ui, _| {
                Button::new("Low").show(ui);
            });
            Row::new().fit_rank(2).show(ui, |ui, _| {
                Button::new("Mid").show(ui);
            });
            Row::new().show(ui, |ui, _| {
                Button::new("Keep").show(ui);
            });
        });
    });
    fixture.room(Vec2::new(width, 80.0)).settle();
    ["Low", "Mid", "Keep"].map(|label| fixture.by_label(label).is_some())
}

#[trial]
fn ranked_rows_leave_a_narrow_bar_by_rank_and_take_their_rule() {
    let widths: Vec<f32> = (60..=600).step_by(20).map(|width| width as f32).collect();
    let shown: Vec<[bool; 3]> = widths.iter().map(|width| ranked(*width)).collect();
    assert_eq!(shown[shown.len() - 1], [true; 3], "a wide bar shows every row");
    assert!(!shown[0][0], "the lowest rank is still there in the narrowest bar");
    for (width, [low, mid, keep]) in widths.iter().zip(&shown) {
        assert!(*keep, "the unranked row left a bar {width} wide");
        assert!(!(*low && !*mid), "the higher rank left before the lower at {width}");
    }
    assert!(shown.iter().any(|[low, mid, _]| !low && *mid), "the lowest rank never left alone: {shown:?}");
}

/// A bar's ranked members by what is there in a frame: a ranked part (rank 1) inside a ranked group (rank 3), the
/// group's own member, a ranked row (rank 2) and an unranked row.
#[derive(Clone, Copy, Debug)]
struct NestedShown {
    part: bool,
    group: bool,
    row: bool,
    unranked: bool,
}

/// A fixture of a tool bar holding a ranked group with a ranked part, a ranked row and an unranked row; `nested`
/// false builds the same bar with the part as a plain member of the group, so it has no nested rank.
fn nested_bar(nested: bool) -> Fixture {
    Fixture::new(move |ui| {
        Bar::new("Transport", BarKind::Tool).show(ui, |ui, _| {
            Row::new().fit_rank(3).show(ui, |ui, _| {
                Button::new("Volume").show(ui);
                if nested {
                    Row::new().fit_rank(1).show(ui, |ui, _| {
                        Button::new("Pitch").show(ui);
                    });
                } else {
                    Button::new("Pitch").show(ui);
                }
            });
            Row::new().fit_rank(2).show(ui, |ui, _| {
                Button::new("Seek through the song").show(ui);
            });
            Row::new().show(ui, |ui, _| {
                Button::new("Play").show(ui);
            });
        });
    })
}

/// The passes of the first frame after each narrowing of `fixture` through `widths`, and what it shows once settled.
fn narrow_through(fixture: &mut Fixture, widths: &[f32]) -> (Vec<usize>, Vec<NestedShown>) {
    let mut passes = Vec::new();
    let mut shown = Vec::new();
    for width in widths {
        fixture.room(Vec2::new(*width, 80.0)).frame(vec![]);
        passes.push(fixture.passes());
        fixture.settle();
        shown.push(NestedShown {
            part: fixture.by_label("Pitch").is_some(),
            group: fixture.by_label("Volume").is_some(),
            row: fixture.by_label("Seek through the song").is_some(),
            unranked: fixture.by_label("Play").is_some(),
        });
    }
    (passes, shown)
}

#[trial]
fn a_ranked_part_leaves_before_its_ranked_group() {
    let widths: Vec<f32> = (40..=800).rev().step_by(20).map(|width| width as f32).collect();
    let mut nested = nested_bar(true);
    nested.room(Vec2::new(widths[0], 80.0)).settle();
    let (nested_passes, shown) = narrow_through(&mut nested, &widths);
    let first = shown[0];
    assert!(first.part && first.group && first.row && first.unranked, "a wide bar shows every member: {first:?}");
    for (width, seen) in widths.iter().zip(&shown) {
        assert!(seen.unranked, "the unranked row left a bar {width} wide");
        assert!(!(seen.part && !seen.row), "the ranked row left before the nested part ranked below it at {width}: {seen:?}");
        assert!(!(seen.row && !seen.group), "the group left before the row ranked below it at {width}: {seen:?}");
        assert!(!(seen.part && !seen.group), "the group left without its nested part at {width}: {seen:?}");
    }
    // The three steps of giving way: the part alone, then the row, then the group.
    assert!(shown.iter().any(|seen| !seen.part && seen.row && seen.group), "the nested part never left alone: {shown:?}");
    assert!(shown.iter().any(|seen| !seen.row && seen.group), "the ranked row never left before the group: {shown:?}");
    assert!(shown.iter().any(|seen| !seen.group), "the group never left the narrowest bar: {shown:?}");

    // A nested rank costs no measuring pass: each narrowing frame runs no more passes than the same bar without it.
    let mut flat = nested_bar(false);
    flat.room(Vec2::new(widths[0], 80.0)).settle();
    let (flat_passes, _) = narrow_through(&mut flat, &widths);
    for ((width, nested), flat) in widths.iter().zip(&nested_passes).zip(&flat_passes) {
        assert!(nested <= flat, "narrowing to {width} ran {nested} passes with a nested rank against {flat} without");
    }
}

/// A bar in a `Stack` measures its ranked group in the bar's own room, where the part ranked inside the group leaves
/// before the group reports its width. The bar takes that part's width out once: a bar too narrow for the group leaves
/// it out whole, and no width keeps it as a sliver with its button cut away.
#[trial]
fn a_ranked_group_leaves_a_bar_in_a_stack_whole() {
    let mut shown = Vec::new();
    for width in (60..=480).step_by(12) {
        let texts = shown_in_group_bar(true, false, width as f32);
        let cut = texts.iter().find(|(text, _)| text == "Volume").map(|(_, cut)| *cut);
        assert_ne!(cut, Some(true), "a stacked bar {width} wide keeps its group cut short");
        assert!(texts.iter().any(|(text, _)| text == "Play"), "the unranked button left a stacked bar {width} wide");
        shown.push(cut.is_some());
    }
    let first = shown.iter().position(|shown| *shown).expect("a wide bar shows the group");
    assert!(first > 0, "the narrowest bar leaves the group out");
    assert!(shown[first..].iter().all(|shown| *shown), "the group stays once it fits: {shown:?}");
}

/// A bar in a `Stack` shows what the bar alone shows at every width, with the group's ranked part a direct member of the
/// group or in a row of its own inside it.
#[trial]
fn a_bar_in_a_stack_shows_what_the_bar_alone_shows() {
    for deep in [false, true] {
        for width in (60..=480).step_by(12) {
            let [stacked, alone] = [true, false].map(|stacked| shown_in_group_bar(stacked, deep, width as f32));
            assert_eq!(stacked, alone, "a bar {width} wide (ranked part in its own row: {deep})");
        }
    }
}

/// The texts a bar `width` wide paints, each with whether it was cut: a ranked group of the button "Volume" and a ranked
/// part, then the unranked button "Play". `deep` puts the part in a row at the group's start, after the button "Key", so
/// the group's own step drops it once "Volume" has no room. `stacked` shows the bar in a `Stack`.
fn shown_in_group_bar(stacked: bool, deep: bool, width: f32) -> Vec<(String, bool)> {
    let bar = move |ui: &mut egui::Ui| {
        let pitch = |ui: &mut egui::Ui| {
            Row::new().fit_rank(1).show(ui, |ui, _| {
                Button::new("Pitch").show(ui);
            });
        };
        Bar::new("Transport", BarKind::Tool).show(ui, |ui, _| {
            Row::new().fit_rank(3).show(ui, |ui, _| {
                if deep {
                    Row::new().show(ui, |ui, _| {
                        Button::new("Key").show(ui);
                        pitch(ui);
                    });
                }
                Button::new("Volume").show(ui);
                if !deep {
                    pitch(ui);
                }
            });
            Button::new("Play").show(ui);
        });
    };
    let mut fixture = Fixture::new(move |ui| {
        if stacked {
            Stack::new().show(ui, |ui, _| bar(ui));
        } else {
            bar(ui);
        }
    });
    fixture.room(Vec2::new(width, 80.0)).settle();
    fixture.texts().iter().map(|text| (text.text.clone(), text.elided)).collect()
}

/// The texts a bar `width` wide paints, each with whether it was cut: a short text, a ranked row of one button, then a
/// row of two that leaves first. The two stand in a row of their own when `nested`.
fn ranked_texts(width: f32, nested: bool, counted: RowUnitCount) -> Vec<(String, bool)> {
    let mut fixture = Fixture::new(move |ui| {
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            Text::new("Name").show(ui);
            Row::new().fit_rank(2).show(ui, |ui, _| {
                Button::new("Preferences").show(ui);
            });
            Row::new().fit_rank(1).show(ui, |ui, _| {
                let pair = |ui: &mut egui::Ui| {
                    Button::new("Document Setup").show(ui);
                    Button::new("Artboards").show(ui);
                };
                if nested {
                    Row::new().show(ui, |ui, _| pair(ui));
                } else {
                    pair(ui);
                }
            });
        });
    });
    fixture.root_value(counted);
    fixture.room(Vec2::new(width, 80.0)).settle();
    fixture.texts().iter().map(|text| (text.text.clone(), text.elided)).collect()
}

/// A ranked row whose buttons can elide leaves a bar too narrow for it whole: no width shows one of its buttons cut
/// short, whether the row is the last member or another follows it.
#[trial]
fn a_ranked_row_leaves_a_bar_before_its_buttons_elide() {
    for (nested, counted) in [(false, RowUnitCount::Room), (true, RowUnitCount::Room), (false, RowUnitCount::Asked)] {
        let mut sets = Vec::new();
        for width in (40..=480).step_by(4) {
            let texts = ranked_texts(width as f32, nested, counted);
            assert!(texts.iter().all(|(_, cut)| !cut), "a bar {width} wide, nested {nested}, {counted:?}: {texts:?}");
            if sets.last() != Some(&texts.len()) {
                sets.push(texts.len());
            }
        }
        assert_eq!(sets, [1, 2, 4], "nested {nested}, {counted:?}: the rows come back one at a time, each whole");
    }
}

/// The texts a status bar `width` wide paints, each with whether it was cut: the readout of the document sizes, a long
/// message and the render-path link in its trailing group.
fn readout_texts(width: f32) -> Vec<(String, bool)> {
    let mut fixture = Fixture::new(|ui| {
        let mut values = StatusValues::default();
        values.document_sizes = Some((26_100_000, 31_400_000));
        Bar::new("Status", BarKind::Status)
            .trailing(|ui, _| {
                Link::new("CPU Rendering").tone(Tone::Warn).show(ui);
            })
            .show(ui, |ui, _| {
                StatusReadout::new(Bind::given(0.6667), Size::new(2000.0, 1500.0), StatusItem::DocumentSizes, &values).show(ui);
                StatusMessage::new("Exported 14 layers to the folder Documents/Exports/2026").show(ui);
            });
    });
    fixture.room(Vec2::new(width, 80.0)).settle();
    fixture.texts().iter().map(|text| (text.text.clone(), text.elided)).collect()
}

#[trial]
fn a_narrow_bar_gives_way_from_its_end_so_the_message_elides_before_the_readout() {
    let cut = |texts: &[(String, bool)], start: &str| texts.iter().find(|(text, _)| text.starts_with(start)).expect(start).1;
    let wide = readout_texts(1200.0);
    assert!(!cut(&wide, "Doc") && !cut(&wide, "Exported"), "a wide bar cuts nothing");
    let narrow = readout_texts(480.0);
    assert!(cut(&narrow, "Exported"), "the message kept its whole text in a 480-point bar");
    assert!(!cut(&narrow, "Doc"), "the readout's text was cut while the message after it could still give way");
}

fn status_zoom(zoom: f64, comma: bool) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        let size = Size::new(2000.0, 1500.0);
        let scale = craft_ui::runtime::env::Env::of(ui).scale.0;
        let zoom = zoom / f64::from(scale);
        Bar::new("Status", BarKind::Status).show(ui, |ui, _| {
            StatusReadout::new(Bind::given(zoom), size, StatusItem::DocumentSizes, &StatusValues::default()).show(ui);
        });
    });
    if comma {
        use craft_host::{AppInfo, Host};
        use std::sync::Arc;
        let (i18n, problems) = craft_i18n::I18n::from_owned([("de".to_owned(), String::new(), String::new())], &["de"]);
        assert!(problems.is_empty(), "{problems:?}");
        i18n.set_format(craft_i18n::Format::from_tag("de"));
        fixture.host(Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).build()));
    }
    fixture.room(Vec2::new(600.0, 80.0)).settle();
    fixture
}

#[trial]
fn the_status_zoom_shows_its_complete_value_and_percent() {
    for (zoom, comma, expected) in [(0.7969, false, "79.69%"), (0.7969, true, "79,69%"), (32.0, false, "3200%"), (31.9999, false, "3199.99%")] {
        let fixture = status_zoom(zoom, comma);
        let number = fixture.texts().iter().find(|text| text.text == expected).expect(expected);
        assert!(
            !number.elided && number.rect.min.x + SLACK >= number.clip.min.x && number.rect.max.x <= number.clip.max.x + SLACK,
            "{expected} is clipped: {:?} outside {:?}",
            number.rect,
            number.clip,
        );
    }
}

#[trial]
fn the_status_zoom_shows_the_complete_dash_without_a_view() {
    use craft_behavior::Mixed;
    use craft_ui::runtime::env::Scale;

    let mut fixture = Fixture::new(|ui| {
        let mut values = StatusValues::default();
        values.document_sizes = Some((1024, 4096));
        Bar::new("Status", BarKind::Status).show(ui, |ui, _| {
            StatusReadout::new(Bind::given(Mixed::<f64>::Mixed), Size::new(2000.0, 1500.0), StatusItem::DocumentSizes, &values).show(ui);
        });
    });
    fixture.scale(Scale::new(1.25)).room(Vec2::new(600.0, 80.0)).settle();

    let zoom = fixture.by_label("Zoom").expect("the status zoom field");
    assert!(fixture.tree().is_disabled_key(zoom.node));
    let dash = fixture.texts().iter().find(|text| text.text == "—" && zoom.rect.contains(text.rect.center())).expect("a dash inside the zoom field");
    assert!(
        !dash.elided && dash.rect.min.x + SLACK >= dash.clip.min.x && dash.rect.max.x <= dash.clip.max.x + SLACK,
        "the empty zoom dash is clipped: {:?} outside {:?}",
        dash.rect,
        dash.clip,
    );
}

#[trial]
fn the_status_zoom_still_scrubs_and_applies_edited_text() {
    use egui::{Event, Key, Modifiers};

    let held = Rc::new(Cell::new(1.0_f64));
    let shown = held.clone();
    let committed = Rc::new(Cell::new(None));
    let seen = committed.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut value = shown.get();
        Bar::new("Status", BarKind::Status).show(ui, |ui, _| {
            let output =
                StatusReadout::new(Bind::bound(&mut value), Size::new(2000.0, 1500.0), StatusItem::DocumentSizes, &StatusValues::default()).show(ui);
            if let Some(zoom) = output.zoom_edits.committed() {
                seen.set(Some(*zoom));
            }
        });
        shown.set(value);
    });
    fixture.room(Vec2::new(600.0, 80.0)).settle();
    let zoom = fixture.by_label("Zoom").expect("the status zoom field");
    fixture.drag(&zoom, Vec2::new(12.0, 0.0)).settle();
    let scrubbed = held.get();
    assert!(scrubbed > 1.0, "the status bar still scrubs the zoom to the right");

    fixture.click(&zoom).settle();
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.frame(vec![Event::Paste("079.69%".to_owned())]).settle();
    let before_tab = held.get();
    committed.set(None);
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(held.get(), before_tab, "Tab does not change the current zoom");
    assert_eq!(committed.get(), None, "Tab does not commit the draft");
    let zoom = fixture.by_label("Zoom").expect("the status zoom field");
    assert_eq!(fixture.tree().value_of(zoom.node), Some("79.69%"), "Tab rewrites the draft with its suffix");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(committed.get().is_some_and(|value| (value - 0.7969).abs() < 1e-7), "Enter commits the percent-bearing zoom");
}

/// A Row in a Bar under right-to-left measures in a room unbounded at its start edge, the left one: a labelled check
/// box there lays out with finite rects inside the bar, after the button before it in reading order. Guards against a
/// label row built from the room's start and width, which was NaN there.
#[trial]
fn a_labelled_check_box_in_a_row_in_a_bar_lays_out_under_rtl() {
    let seen = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING)));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let mut alpha = Rect::NOTHING;
        let bar = Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            Row::new().show(ui, |ui, _| {
                alpha = Button::new("Alpha").show(ui).rect;
                Checkbox::new(Bind::given(true)).label("Delete Cropped Pixels").show(ui);
            });
        });
        out.set((bar.output.response.rect, alpha));
    });
    fixture.direction(craft_i18n::Direction::Rtl).room(Vec2::new(400.0, 80.0)).settle();
    let (bar, alpha) = seen.get();
    let label = fixture.texts().iter().find(|text| text.text == "Delete Cropped Pixels").map(|text| text.rect).expect("the label is painted");
    let control = fixture.by_label("Delete Cropped Pixels").expect("the check box is in the tree").rect;
    for rect in [label, control] {
        assert!(rect.is_finite() && bar.contains_rect(rect), "{rect:?} lies outside the bar {bar:?}");
    }
    assert!(label.max.x <= alpha.min.x + SLACK, "the check box {label:?} follows Alpha {alpha:?} from the right");
}

/// A text tab strip in a tool bar's row, as a window's mode strip: the row gives it unbounded room, so it measures
/// the natural length of its tabs and every tab shows, none in the overflow menu, and the strip ends before the
/// bar's trailing group.
#[trial]
fn a_tab_strip_in_a_bar_row_takes_its_tabs_natural_length() {
    use craft_behavior::keyed;
    use craft_ui::contract::ShowCollection as _;
    use craft_ui::tabs::{Tab, TabKind, TabStrip};
    const MODES: [&str; 4] = ["All tools", "Edit", "Convert", "E-Sign"];
    let seen = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING)));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        Row::new().show(ui, |ui, _| {
            let mut trailing = Rect::NOTHING;
            let mut strip = Rect::NOTHING;
            Bar::new("Modes", BarKind::Tool)
                .trailing(|ui, _| {
                    trailing = IconButton::new(IconId::new("printer")).label("Print").show(ui).rect;
                })
                .show(ui, |ui, _| {
                    let keys = [0_usize, 1, 2, 3];
                    let source = keyed(&keys, |key: &usize| *key);
                    let tabs = TabStrip::new("Modes").kind(TabKind::Text).natural_height(true).shown(1);
                    strip = tabs.show_items(ui, &source, &mut |key, _| Tab::new(MODES[*key])).response.response.rect;
                });
            out.set((strip, trailing));
        });
    });
    fixture.room(Vec2::new(1274.0, 200.0)).settle();
    let (strip, trailing) = seen.get();
    let shown: Vec<Rect> = MODES.iter().filter_map(|title| fixture.by_label(title)).map(|tab| tab.rect).collect();
    let dump = format!("strip {strip:?}, trailing {trailing:?}, tabs {shown:?}");
    assert_eq!(shown.len(), MODES.len(), "every tab shows: {dump}");
    let length: f32 = shown.iter().map(Rect::width).sum();
    assert!(strip.width() >= length - SLACK, "the strip is as long as its tabs: {dump}");
    assert!(strip.max.x <= trailing.min.x + SLACK, "and ends before the trailing group: {dump}");
}

/// An icon-only button in an options bar draws its icon at the tool size, as the align strip's buttons do.
#[trial]
fn an_icon_button_in_an_options_bar_draws_its_icon_at_the_tool_size() {
    let mut fixture = Fixture::new(|ui| {
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            IconButton::new(IconId::new("settings")).label("Plain").show(ui);
            IconButton::new(IconId::new("settings")).label("Tool").glyphs(GlyphRole::Tool).show(ui);
        });
    });
    fixture.room(Vec2::new(400.0, 80.0)).settle();
    let sides: Vec<f32> = fixture
        .styles_of(std::any::type_name::<IconButton<'static>>())
        .iter()
        .flat_map(|seen| seen.looks.icons.iter().map(|icon| icon.side))
        .collect();
    // Buttons that resolve the same looks share one recorded style, so a single side means they agree.
    assert!(!sides.is_empty(), "the buttons resolved a style");
    assert!(sides.iter().all(|side| (side - sides[0]).abs() <= 0.01), "the options bar's button and the tool button differ: {sides:?}");
}

/// Each pass's stops, each with the roving group it registered in.
type StopGroups = Rc<std::cell::RefCell<Vec<Vec<(egui::Id, Option<egui::Id>)>>>>;

/// A tool bar's buttons are members of its roving group from the first pass that shows them: that pass registers the
/// stops in the groups every later pass registers them in.
#[trial]
fn a_tool_bar_is_one_roving_group_from_its_first_pass() {
    let seen: StopGroups = Rc::default();
    let passes = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        Button::new("Before").show(ui);
        Bar::new("Tools", BarKind::Tool).show(ui, |ui, _| {
            IconButton::new(IconId::new("brush")).label("Brush").show(ui);
            IconButton::new(IconId::new("eraser")).label("Eraser").show(ui);
        });
        passes.borrow_mut().push(craft_ui::testing::focus::pass_stop_groups(ui.ctx()));
    });
    fixture.settle();
    let seen = seen.borrow();
    let (first, settled) = (seen.first().expect("a pass ran"), seen.last().expect("a pass ran"));
    let grouped = settled.iter().filter(|(_, group)| group.is_some()).count();
    assert!(grouped >= 2, "the tools are in the bar's roving group: {settled:?}");
    assert_eq!(first, settled, "the first pass registers the stops as a settled pass does");
}

/// A tool bar's tools report their place in the set from the pass's members: in the first frame, and in the frame a
/// tool joins the bar.
#[trial]
fn a_tool_bar_reports_set_positions_from_its_first_pass() {
    const TOOLS: [&str; 4] = ["Brush", "Eraser", "Smudge", "Blur"];
    let count = Rc::new(Cell::new(3_usize));
    let ids: Rc<std::cell::RefCell<Vec<egui::Id>>> = Rc::default();
    let (shown, seen) = (count.clone(), ids.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut now = Vec::new();
        Bar::new("Tools", BarKind::Tool).show(ui, |ui, _| {
            for name in &TOOLS[..shown.get()] {
                // The bar's body runs in its measuring run and its real run: each tool once.
                let id = IconButton::new(IconId::new("brush")).label(*name).show(ui).id;
                if !now.contains(&id) {
                    now.push(id);
                }
            }
        });
        *seen.borrow_mut() = now;
    });
    let places = |fixture: &Fixture| -> Vec<(usize, usize)> {
        ids.borrow().iter().map(|id| fixture.tree().position(*id).expect("a tool's place in the set")).collect()
    };
    fixture.idle(1);
    let first = places(&fixture);
    let size = first[0].1;
    assert!(size >= 3, "the set holds the three tools: {first:?}");
    assert!(first.windows(2).all(|pair| pair[1].0 == pair[0].0 + 1 && pair[1].1 == size), "the tools follow each other in one set: {first:?}");
    count.set(4);
    fixture.idle(1);
    let joined = places(&fixture);
    assert!(joined.len() == 4 && joined.iter().all(|(_, held)| *held == size + 1), "the set counts the new tool in the frame it joins: {joined:?}");
}

/// The painted rects of a status bar `width` wide that ends as production's did: the zoom and the message in the body,
/// then the pointer's position (rank 2) and the timings (rank 1) in the trailing group. In that order, `None` for one
/// not shown, and the bar's rect last.
fn end_group(width: f32) -> ([Option<Rect>; 4], Rect) {
    const TEXTS: [&str; 4] = ["93.5 %", "Saved recovery data for Untitled-1", "X: 120 pt  Y: 48 pt", "render 0.6 ms"];
    let seen = Rc::new(Cell::new((None, Rect::NOTHING)));
    let shown = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let bar = Bar::new("Status", BarKind::Status)
            .trailing(|ui, _| {
                Row::new().fit_rank(2).show(ui, |ui, _| {
                    Text::new(TEXTS[2]).show(ui);
                });
                Row::new().fit_rank(1).show(ui, |ui, _| {
                    Text::new(TEXTS[3]).show(ui);
                });
            })
            .show(ui, |ui, _| {
                Text::new(TEXTS[0]).show(ui);
                StatusMessage::new(TEXTS[1]).show(ui).map(|message| message.rect)
            });
        shown.set((bar.inner.flatten(), bar.output.response.rect));
    });
    fixture.room(Vec2::new(width, 80.0)).settle();
    let rect_of = |text: &str| fixture.texts().iter().find(|run| run.text == text).map(|run| run.rect);
    let (message, bar) = seen.get();
    ([rect_of(TEXTS[0]), message.filter(|rect| rect.width() > 0.0), rect_of(TEXTS[2]), rect_of(TEXTS[3])], bar)
}

/// A status bar's trailing group joins the body's fit: on a wide bar the timings end at the bar's end with the position
/// before them; a narrowing bar drops the timings first, then the position, while the message keeps its whole width,
/// and only then cuts the message.
#[trial]
fn a_narrow_status_bar_drops_its_ranked_trailing_members_before_it_cuts_its_message() {
    let ([zoom, message, position, timings], bar) = end_group(1200.0);
    let [zoom, message, position, timings] = [zoom, message, position, timings].map(|rect| rect.expect("a wide bar shows every member"));
    assert!(bar.right() - timings.right() < bar.width() / 20.0, "the timings end at the bar's end: {timings:?} in {bar:?}");
    assert!(position.right() <= timings.left() && message.right() <= position.left() && zoom.right() <= message.left(), "in reading order");
    let whole = message.width();
    let shown: Vec<(u32, [Option<Rect>; 4])> = (150..=1200).step_by(10).map(|width| (width, end_group(width as f32).0)).collect();
    for (width, [zoom, message, position, timings]) in &shown {
        assert!(zoom.is_some() && message.is_some(), "the body's members stay at {width}: {zoom:?} {message:?}");
        assert!(!(timings.is_some() && position.is_none()), "the timings leave before the position at {width}");
        if position.is_some() || timings.is_some() {
            let message = message.expect("the message shows");
            assert!(message.width() > whole - SLACK, "the message is cut to {} of {whole} at {width} while a ranked member stays", message.width());
        }
    }
    assert!(shown.iter().any(|(_, [.., position, timings])| position.is_some() && timings.is_none()), "the timings leave alone first");
    assert!(
        shown.iter().any(|(_, [_, message, position, _])| position.is_none() && message.is_some_and(|rect| rect.width() < whole - SLACK)),
        "a narrow bar drops the position, then cuts the message"
    );
}

/// A status bar `width` wide whose trailing group shows an export's progress with the time `left` holds; `bar` gets
/// the progress bar's rect.
fn time_left_fixture(left: Rc<Cell<Duration>>, bar: Rc<Cell<Rect>>) -> Fixture {
    Fixture::new(move |ui| {
        Bar::new("Status", BarKind::Status)
            .trailing(|ui, _| {
                let output = StatusProgress::new("Exporting", Some(0.46)).remaining(Some(left.get())).cancel("Cancel").show(ui);
                bar.set(output.response.rect);
            })
            .show(ui, |ui, _| {
                Text::new("Ready").show(ui);
            });
    })
}

/// A keyed task keys its bar and its cancel button under its key, and a click on the keyed cancel reports the cancel.
#[trial]
fn a_keyed_task_keys_its_bar_and_cancel_under_its_key() {
    let cancelled = Rc::new(Cell::new(false));
    let seen = Rc::clone(&cancelled);
    let mut fixture = Fixture::new(move |ui| {
        Bar::new("Status", BarKind::Status)
            .trailing(|ui, _| {
                let output = StatusProgress::new("Exporting", Some(0.46)).cancel("Cancel").automation_key("status.job").show(ui);
                seen.set(seen.get() || output.cancelled);
            })
            .show(ui, |ui, _| {
                Text::new("Ready").show(ui);
            });
    });
    fixture.settle();
    let one = |fixture: &Fixture, key: &str| {
        let keyed = fixture.tree().find_key(key);
        let [node] = keyed.as_slice() else { panic!("{key} names one node, not {}", keyed.len()) };
        fixture.target(*node).unwrap_or_else(|| panic!("{key} is on screen"))
    };
    let bar = one(&fixture, "status.job.progress");
    let cancel = one(&fixture, "status.job.cancel");
    assert!(craft_ui::testing::relations::left_of(bar.rect, cancel.rect), "the bar leads, the cancel follows: {:?} {:?}", bar.rect, cancel.rect);
    fixture.click(&cancel).settle();
    assert!(cancelled.get(), "the keyed cancel cancels the task");
}

/// The time left after an export's percentage goes from hours to seconds while the bar's start stays where it was, so
/// the progress does not jump as its estimate shortens (production reserved the longest clock's room).
#[trial]
fn status_progress_start_holds_while_the_time_left_changes() {
    let (left, bar) = (Rc::new(Cell::new(Duration::from_secs(9 * 3600 + 59 * 60 + 59))), Rc::new(Cell::new(Rect::NOTHING)));
    let mut fixture = time_left_fixture(Rc::clone(&left), Rc::clone(&bar));
    fixture.room(Vec2::new(900.0, 80.0)).settle();
    let (long, long_texts) = (bar.get(), fixture.texts().iter().map(|run| run.text.clone()).collect::<Vec<_>>());
    left.set(Duration::from_secs(1));
    fixture.settle();
    let short_texts: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).collect();
    assert!(short_texts.iter().any(|text| !long_texts.contains(text)), "the time left did not change its text: {short_texts:?}");
    let short = bar.get();
    assert!(long.width() > 0.0, "the progress bar shows");
    assert!((short.left() - long.left()).abs() < SLACK, "the bar's start moved from {} to {} as the time left shortened", long.left(), short.left());
}

/// A status bar `width` wide showing `message` after a readout.
fn message_fixture(message: StatusMessage, width: f32) -> Fixture {
    message_fixture_in(StatusMessageLook::Body, message, width)
}

/// [`message_fixture`] in an app whose status messages read in `look`.
fn message_fixture_in(look: StatusMessageLook, message: StatusMessage, width: f32) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(look);
            },
            |ui| {
                Bar::new("Status", BarKind::Status).show(ui, |ui, _| {
                    Text::new("Doc: 25M/30M").show(ui);
                    message.show(ui);
                });
            },
        );
    });
    fixture.room(Vec2::new(width, 80.0)).settle();
    fixture
}

/// A message that starts its status bar has no member before it for its rule to separate: it starts where any first
/// member starts, at the bar's padding, and keeps that place while the trailing group or the width changes.
#[trial]
fn a_status_message_that_starts_the_bar_drops_its_rule_and_its_room() {
    const MESSAGE: &str = "Rendering on the CPU";
    let start = |first_is_message: bool, width: f32| {
        let mut fixture = Fixture::new(move |ui| {
            Bar::new("Status", BarKind::Status).show(ui, |ui, _| {
                if first_is_message {
                    StatusMessage::new(MESSAGE).show(ui);
                } else {
                    Text::new(MESSAGE).show(ui);
                }
            });
        });
        fixture.room(Vec2::new(width, 80.0)).settle();
        fixture.texts().iter().find(|run| run.text == MESSAGE).map(|run| run.rect.left()).expect("the first member is painted")
    };
    let (message, text) = (start(true, 600.0), start(false, 600.0));
    assert!((message - text).abs() < SLACK, "a leading message starts at {message}, a leading text at {text}: the rule kept its room");
    assert!((start(true, 300.0) - message).abs() < SLACK, "the leading message moved with the bar's width");

    // After a member, the message keeps its rule's room: it starts farther past the readout than members spaced
    // without a rule.
    let after = message_fixture(StatusMessage::new(MESSAGE), 600.0);
    let shown = |fixture: &Fixture, text: &str| fixture.texts().iter().find(|run| run.text == text).map(|run| run.rect).expect("painted");
    let gap_with_rule = shown(&after, MESSAGE).left() - shown(&after, "Doc: 25M/30M").right();
    let mut plain = Fixture::new(|ui| {
        Bar::new("Status", BarKind::Status).show(ui, |ui, _| {
            Text::new("Doc: 25M/30M").show(ui);
            Text::new(MESSAGE).show(ui);
        });
    });
    plain.room(Vec2::new(600.0, 80.0)).settle();
    let gap_plain = shown(&plain, MESSAGE).left() - shown(&plain, "Doc: 25M/30M").right();
    assert!(gap_with_rule > gap_plain + SLACK, "the rule after a readout lost its room: {gap_with_rule} against {gap_plain}");
}

/// In the Caption look, a message too long for its status bar ends in an ellipsis, shows whole in its tooltip, and a
/// press, Select All and Copy copy it whole; a message with a command is a link, which offers no text to select. In the
/// default Body look the message is plain text, as it always was: there is nothing to select.
#[trial]
fn a_status_message_selects_and_copies_its_whole_text() {
    const LONG: &str = "Couldn't save /projects/2026/posters/summer-festival/poster-final-v12.indd: the disk is full";
    let mut plain = message_fixture(StatusMessage::new(LONG).tone(Tone::Bad), 360.0);
    let at = plain.texts().iter().find(|run| run.text == LONG).map(|run| run.rect).expect("the message is painted");
    plain.click_at(at.center());
    plain.key(Key::A, Modifiers::COMMAND);
    plain.frame(vec![Event::Copy]);
    assert!(plain.copied().is_empty(), "the default look's message copied {:?}: it is no selectable text", plain.copied());

    let mut fixture = message_fixture_in(StatusMessageLook::Caption, StatusMessage::new(LONG).tone(Tone::Bad), 360.0);
    let cut = fixture.texts().iter().find(|run| run.text == LONG).cloned().expect("the message is painted");
    assert!(cut.elided, "the message fits a 360-point bar: the trial needs it cut");

    fixture.frame(vec![moved(cut.rect.center())]);
    fixture.advance(craft_ui::contract::tooltip::DELAY);
    fixture.settle();
    assert!(fixture.texts().iter().any(|run| run.text == LONG && !run.elided), "the cut message does not show whole in a tooltip");

    fixture.click_at(cut.rect.center());
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.frame(vec![Event::Copy]);
    assert_eq!(fixture.copied(), [LONG], "Select All and Copy did not copy the whole message");

    let mut link = message_fixture_in(StatusMessageLook::Caption, StatusMessage::new("Rendering on the CPU").command(EditCommands::Undo), 900.0);
    assert!(link.press_only_stops().is_empty(), "the link form offers text to select");
    let shown = link.texts().iter().find(|run| run.text == "Rendering on the CPU").map(|run| run.rect).expect("the link is painted");
    link.click_at(shown.center());
    link.key(Key::A, Modifiers::COMMAND);
    link.frame(vec![Event::Copy]);
    assert!(link.copied().is_empty(), "the link form copied {:?}", link.copied());
}

/// A message that fits its bar is painted whole, in either look, also after a shorter message stood in its place: it
/// is cut only where the bar runs out of room.
#[trial]
fn a_message_that_fits_its_bar_is_not_cut() {
    const LONG: &str = "8 media file(s) are missing; File > Link Media… reconnects them";
    // A much shorter message, and one a hair narrower than the next.
    for before in ["Ready", "3 media file(s) are missing; File > Link Media… reconnects them"] {
        for look in [StatusMessageLook::Body, StatusMessageLook::Caption] {
            for job in [true, false] {
                let message = Rc::new(Cell::new(before));
                let shown = Rc::clone(&message);
                let mut fixture = Fixture::new(move |ui| {
                    let text = shown.get();
                    with_env(
                        ui,
                        |overrides| {
                            overrides.values.set(look);
                        },
                        |ui| {
                            Bar::new("Status", BarKind::Status)
                                .trailing(|ui, _| {
                                    if job {
                                        StatusProgress::new("Exporting…", Some(0.4)).cancel("Cancel").show(ui);
                                    }
                                })
                                .show(ui, |ui, _| {
                                    StatusMessage::new(text).show(ui);
                                });
                        },
                    );
                });
                fixture.room(Vec2::new(1440.0, 80.0)).settle();
                message.set(LONG);
                fixture.settle();
                let painted = fixture.texts().iter().find(|run| run.text == LONG).cloned().expect("the message is painted");
                assert!(
                    !painted.elided,
                    "{look:?}, job {job}, after {before:?}: the message was cut at {} in a 1440-point bar",
                    painted.rect.width()
                );
            }
        }
    }
}

/// The rects of a start readout, two middle buttons and an end readout in a bar `width` wide whose middle drops.
fn middle_drops(width: f32) -> [Rect; 4] {
    let seen = Rc::new(Cell::new([Rect::NOTHING; 4]));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let mut rects = [Rect::NOTHING; 4];
        Bar::new("Monitor controls", BarKind::Options).show_middle_drops(ui, |ui, group| match group {
            BarGroup::Start => rects[0] = Text::new("00:00:01:12").show(ui).rect,
            BarGroup::Middle => {
                rects[1] = Button::new("Fit").show(ui).rect;
                rects[2] = Button::new("Settings").show(ui).rect;
            }
            _ => rects[3] = Text::new("00:00:30:00").show(ui).rect,
        });
        out.set(rects);
    });
    fixture.room(Vec2::new(width, 300.0)).settle();
    seen.get()
}

/// The bar and its button after applying the requested insets.
fn bar_and_member(configure: impl Fn(Bar<'static>) -> Bar<'static> + 'static) -> (Rect, Rect) {
    let seen = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING)));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let mut member = Rect::NOTHING;
        let bar = Bar::new("Monitor controls", BarKind::Options);
        let bar = configure(bar);
        let shown = bar.show(ui, |ui, _| member = Button::new("Fit").show(ui).rect);
        out.set((shown.response.rect, member));
    });
    fixture.room(Vec2::new(600.0, 300.0)).settle();
    seen.get()
}

#[trial]
fn a_smaller_bar_inset_keeps_the_button_at_its_original_size() {
    let (bar, button) = bar_and_member(|bar| bar);
    let (slim, target) = bar_and_member(|bar| bar.pad(Pad::Chip));
    assert!(slim.height() < bar.height());
    assert!(target.left() - slim.left() < button.left() - bar.left());
    assert!((target.size() - button.size()).length() < SLACK);
}

#[trial]
fn a_bar_under_a_picture_keeps_its_side_pad_and_drops_the_pad_above_and_below() {
    let (bar, member) = bar_and_member(|bar| bar);
    let (under, under_member) = bar_and_member(Bar::under_picture);
    assert!(under.height() < bar.height(), "a bar under a picture ({under:?}) is no shorter than a standard bar ({bar:?})");
    assert!(under_member.height() >= member.height() - SLACK, "its member shrank: {under_member:?} against {member:?}");
    assert!(under_member.min.y - under.min.y < member.min.y - bar.min.y, "its member stands as far below its top: {under:?} {under_member:?}");
    assert!(
        (under_member.min.x - under.min.x - (member.min.x - bar.min.x)).abs() < SLACK,
        "its side pad changed: {under:?} {under_member:?} against {bar:?} {member:?}"
    );
}

#[trial]
fn a_bar_whose_middle_drops_keeps_one_line_while_it_fits_and_centres_the_middle_below_when_not() {
    let wide = middle_drops(900.0);
    let line = wide[0].center().y;
    assert!(wide.iter().all(|rect| (rect.center().y - line).abs() < SLACK), "a wide bar holds its groups on one line: {wide:?}");
    assert!(wide[0].max.x <= wide[1].min.x && wide[2].max.x <= wide[3].min.x, "the groups are out of reading order: {wide:?}");
    // Narrower than the three groups side by side, wider than the readouts.
    let width = (wide[3].width() + wide[0].width()) + (wide[2].max.x - wide[1].min.x) / 2.0 + 40.0;
    let narrow = middle_drops(width);
    let (start, end) = (narrow[0], narrow[3]);
    assert!((start.center().y - end.center().y).abs() < SLACK, "the start and end groups left the first line: {narrow:?}");
    assert!(start.max.x <= end.min.x, "the start and end groups overlap: {narrow:?}");
    let middle = narrow[1].union(narrow[2]);
    assert!(middle.min.y >= start.max.y.max(end.max.y), "the middle group did not move under the first line: {narrow:?}");
    assert!((middle.center().x - width / 2.0).abs() < 2.0, "the middle line is not centred in {width}: {middle:?}");
    for rect in narrow {
        assert!(rect.min.x >= -SLACK && rect.max.x <= width + SLACK, "{rect:?} lies past the bar's edge at {width}");
    }
    // At the narrowest width the groups still never overlap.
    let tightest = middle_drops(start.width() + end.width() + 8.0);
    for (at, a) in tightest.iter().enumerate() {
        for b in &tightest[at + 1..] {
            assert!(!a.shrink(0.5).intersects(b.shrink(0.5)), "{a:?} overlaps {b:?} at the narrowest width");
        }
    }
}

/// The height of each option row of the open list of a select over three scales, shown in a status bar or not, with
/// the app's `LayerSize` when `layer` names one.
fn scale_rows(in_status_bar: bool, layer: Option<LayerSize>) -> Vec<f32> {
    let select = |ui: &mut egui::Ui| {
        let entries = [Entry::new(0u8, "8 Bit"), Entry::new(1u8, "Float"), Entry::new(2u8, "HDR")];
        Select::new("Signal scale", Bind::given(0u8), &entries).show(ui);
    };
    let mut fixture = Fixture::new(move |ui| {
        if in_status_bar {
            Bar::new("Status", BarKind::Status).trailing(|ui, _| select(ui)).show(ui, |ui, _| Text::new("Ready").show(ui));
        } else {
            select(ui);
        }
    });
    if let Some(layer) = layer {
        fixture.root_value(layer);
    }
    fixture.room(Vec2::new(480.0, 400.0)).settle();
    let field = *fixture.by_role(Role::COMBO_BOX).first().expect("the select");
    fixture.click(&field).settle();
    fixture.by_role(Role::LIST_BOX_OPTION).iter().map(|option| option.rect.height()).collect()
}

/// By default a pick list opened from a status bar's small controls stands at the bar's small size: its rows are
/// shorter than those of the same list opened outside any bar, as before apps could start layers at the root size.
#[trial]
fn a_select_in_a_status_bar_opens_its_list_at_the_bars_size() {
    let plain = scale_rows(false, None);
    let in_bar = scale_rows(true, None);
    assert_eq!(in_bar.len(), 3, "the bar's list shows its three options: {in_bar:?}");
    assert_eq!(plain.len(), 3, "the plain list shows its three options: {plain:?}");
    for (bar, standard) in in_bar.iter().zip(&plain) {
        assert!(*bar < standard - SLACK, "a row of the status bar's list is {bar} tall, the standard list's {standard}");
    }
}

/// Under `LayerSize::Root` a pick list opened from a status bar's small controls is a layer of its own: its rows stand
/// as tall as those of the same list opened outside any bar, not at the bar's small size.
#[trial]
fn under_a_root_layer_size_a_status_bar_select_opens_its_list_at_the_standard_row_height() {
    let plain = scale_rows(false, Some(LayerSize::Root));
    let in_bar = scale_rows(true, Some(LayerSize::Root));
    assert_eq!(in_bar.len(), 3, "the bar's list shows its three options: {in_bar:?}");
    assert_eq!(plain.len(), 3, "the plain list shows its three options: {plain:?}");
    for (bar, standard) in in_bar.iter().zip(&plain) {
        assert!((bar - standard).abs() < SLACK, "a row of the status bar's list is {bar} tall, the standard list's {standard}");
    }
}

/// A press on a bar's bare surface, held and then released: whether the held press counted as captured (Escape goes
/// to it and tooltips wait for it), and whether the bar reported the click as `surface_clicked`.
fn surface_press(press: craft_ui::bars::BarBackgroundPress) -> (bool, bool) {
    use craft_ui::testing::pointer::{self, release};
    let shown = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING, false)));
    let out = Rc::clone(&shown);
    let mut fixture = Fixture::new(move |ui| {
        let mut button = Rect::NOTHING;
        let bar = Bar::new("Status", BarKind::Status).background_press(press).show(ui, |ui, _| {
            button = Button::new("Open").show(ui).rect;
        });
        let clicked = out.get().2 || bar.output.surface_clicked;
        out.set((bar.output.response.rect, button, clicked));
    });
    fixture.room(Vec2::new(400.0, 80.0)).settle();
    let (bar, button, _) = shown.get();
    let at = egui::pos2(bar.right() - 8.0, bar.center().y);
    assert!(bar.contains(at) && !button.contains(at), "the press lands on the bar's bare surface: {at:?} in {bar:?}, past {button:?}");
    fixture.frame(vec![moved(at), pointer::press(at)]).settle();
    let captured = pointer::press_captured(fixture.ctx());
    fixture.frame(vec![release(at)]).settle();
    (captured, shown.get().2)
}

/// A bar that lets background presses pass through holds none of a press on its bare surface and reports no click
/// there; one that takes surface clicks reports it.
#[trial]
fn a_pass_through_bar_holds_no_surface_press_and_a_click_bar_reports_its_click() {
    use craft_ui::bars::BarBackgroundPress;
    assert_eq!(surface_press(BarBackgroundPress::PassThrough), (false, false), "the press passes through the bar");
    let (_, clicked) = surface_press(BarBackgroundPress::Click);
    assert!(clicked, "a bar that takes surface clicks reports one");
}

/// A neutral status message reads in the faint ink by default, quieter than the bar's other text, and in the muted ink
/// under `StatusMessageLook::Caption` (FilmCraft's).
#[trial]
fn a_neutral_status_message_reads_faint_by_default_and_muted_in_the_caption_look() {
    use craft_ui::display::Shade;
    use craft_ui::text::SelectableText;
    fn ink(show: impl Fn(&mut egui::Ui) + 'static) -> craft_ui::style::TextLook {
        let mut fixture = Fixture::new(show);
        fixture.settle();
        // The default look shows plain text; the Caption look selectable text.
        let style = [std::any::type_name::<SelectableText<'static>>(), std::any::type_name::<craft_ui::display::Text>()]
            .into_iter()
            .find_map(|name| fixture.styles_of(name).into_iter().next())
            .expect("the text resolved its style");
        style.looks.texts.first().cloned().expect("the text has a text look")
    }
    let message = |look: Option<StatusMessageLook>| {
        ink(move |ui| {
            with_env(
                ui,
                |overrides| {
                    if let Some(look) = look {
                        overrides.values.set(look);
                    }
                },
                |ui| {
                    Bar::new("Status", BarKind::Status).show(ui, |ui, _| {
                        StatusMessage::new("Ready").show(ui);
                    });
                },
            );
        })
    };
    let shaded = |shade: Shade| {
        ink(move |ui| {
            SelectableText::new("Ready", "Ready").shade(shade).show(ui);
        })
    };
    let (faint, muted, normal) = (shaded(Shade::Faint), shaded(Shade::Muted), shaded(Shade::Normal));
    assert_ne!(faint.color, normal.color, "the theme tells the faint ink from the normal one");
    let default = message(None);
    assert_eq!(default.color, faint.color, "a neutral message reads faint by default");
    assert_eq!(message(Some(StatusMessageLook::Body)).color, faint.color, "the Body look is the default");
    assert_eq!(message(Some(StatusMessageLook::Caption)).color, muted.color, "the Caption look reads muted");
}
