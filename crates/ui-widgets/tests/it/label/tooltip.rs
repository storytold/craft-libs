//! The tooltip of a control that paints no label: its own label shows there, inside a field or not; a control named
//! only by its field label shows none, and the field's label stays where it was. A bound command's hint is the
//! tooltip's second line, and makes a disabled control a focus stop that shows it. A label the layout cut shows its full
//! text as its tooltip. An info mark at a label's start shows its own tip beside the label's.

use super::kit::PlainStyle;
use craft_behavior::{MotionMode, Sense};
use craft_ui::buttons::Button;
use craft_ui::contract::tooltip::{DELAY, GRACE};
use craft_ui::contract::{
    Bind, CommandSet, Common, Component, Cx, GlyphLabel, LabelKind, LabelScheme, MeasureCx, Props as _, Role, Show as _, ShowContainer as _,
    SideLabel, TooltipSpec, Validity,
};
use craft_ui::form::{Field, FieldGroup};
use craft_ui::pickers::ComboBox;
use craft_ui::runtime::commands::CommandState;
use craft_ui::runtime::env::Message;
use craft_ui::style::StyleCx;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{NumberField, TextField};
use craft_ui::tile_grid::{CaptionPlace, Tile};
use egui::{Id, Key, Modifiers, Pos2, Rect, Response, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// A mark that paints no text.
#[derive(craft_ui::contract::Component)]
struct Mark {
    #[common]
    common: Common,
}

impl Component for Mark {
    const ROLE: Role = Role::IMAGE;
    const SHOWS_LABEL: bool = false;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: MarkStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::splat(24.0)
    }

    fn sense(&self) -> Sense {
        Sense::HOVER
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// The texts the pointer's rest on what `show` shows (it returns its rect) adds after the tooltip delay.
fn texts_added_by_hover(show: impl Fn(&mut Ui) -> Rect + 'static) -> Vec<String> {
    texts_added_by_hover_in(show, |_| {})
}

/// [`texts_added_by_hover`] in a fixture `prepare` sets up first (the state of a command).
fn texts_added_by_hover_in(show: impl Fn(&mut Ui) -> Rect + 'static, prepare: impl FnOnce(&mut Fixture)) -> Vec<String> {
    let at = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&at);
    let mut fixture = Fixture::new(move |ui| seen.set(show(ui)));
    prepare(&mut fixture);
    fixture.settle();
    // A cut run carries its full text too: runs are told apart by whether they are cut.
    let before: Vec<(String, bool)> = fixture.texts().iter().map(|run| (run.text.clone(), run.elided)).collect();
    let placed: Vec<(String, Rect)> = fixture.texts().iter().map(|run| (run.text.clone(), run.rect)).collect();
    fixture.frame(vec![moved(at.get().center())]);
    fixture.advance(DELAY);
    fixture.settle();
    // The tooltip shows on its own layer: every text shown before stays where it was, a field's label included.
    for shown in &placed {
        assert!(
            fixture.texts().iter().any(|run| run.text == shown.0 && run.rect == shown.1),
            "{:?} stays at {:?} under the tooltip",
            shown.0,
            shown.1
        );
    }
    let after = fixture.texts().iter().map(|run| (run.text.clone(), run.elided));
    after.filter(|run| !before.contains(run)).map(|(text, _)| text).collect()
}

/// A mark in the field "Layer", with `own` as its own label.
fn mark_in_field(own: Option<&'static str>) -> Vec<String> {
    texts_added_by_hover(move |ui| {
        let shown = Field::new("Layer").show(ui, |ui, _| {
            let mark = Mark { common: Common::new() };
            let mark = match own {
                Some(label) => mark.label(label),
                None => mark,
            };
            mark.show(ui).rect
        });
        shown.inner.unwrap_or(Rect::NOTHING)
    })
}

/// A mark in the field "Leading", whose label shows as a glyph at the row's start, with `hint` as its tooltip.
fn glyph_label(hint: Option<&'static str>) -> Vec<String> {
    texts_added_by_hover(move |ui| {
        let side = SideLabel::new().kind(LabelKind::Glyph(GlyphLabel::text("A")));
        let side = match hint {
            Some(hint) => side.tooltip(hint),
            None => side,
        };
        Field::new("Leading").side(side).show(ui, |ui, _| Mark { common: Common::new() }.show(ui));
        // The glyph sits at the start of the row.
        Rect::from_min_size(Pos2::ZERO, Vec2::new(8.0, 24.0))
    })
}

#[trial]
fn a_control_that_paints_no_label_shows_its_own_label_as_tooltip() {
    assert_eq!(mark_in_field(Some("Lock")), ["Lock"], "a mark with its own label shows it inside a field");
    assert!(mark_in_field(None).is_empty(), "a mark the field names shows no tooltip");

    let tile = texts_added_by_hover(|ui| {
        let rect = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::splat(96.0));
        Tile::new("Harbour at dusk").caption(CaptionPlace::None).show_at(ui, rect);
        rect
    });
    assert_eq!(tile, ["Harbour at dusk"], "a tile with no caption shows its name");

    let long = "Harbour at dusk, seen from the lighthouse on the northern breakwater";
    let cut = texts_added_by_hover(move |ui| {
        let rect = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(96.0, 128.0));
        Tile::new(long).show_at(ui, rect);
        rect
    });
    assert_eq!(cut, [long], "a tile whose caption is cut shows its whole name");

    assert_eq!(glyph_label(None), ["Leading"], "a glyph label shows its name");
    assert_eq!(glyph_label(Some("Leading (1/1000 em)")), ["Leading (1/1000 em)"], "a glyph label's tooltip replaces its name");
}

/// The control inside a field, with no tooltip of its own, reports the field's tooltip as its hint; a control after the
/// field does not. A rest shows the tooltip once, whether the field or the control is what the pointer hovers.
#[trial]
fn a_control_in_a_field_reports_the_fields_tooltip_as_its_hint() {
    const TIP: &str = "How far the layer moves";
    let mut fixture = Fixture::new(|ui| {
        Field::new("Offset").tooltip(TIP.to_owned()).show(ui, |ui, _| Mark { common: Common::new() }.automation_key("inside").show(ui));
        Mark { common: Common::new() }.automation_key("outside").show(ui);
    });
    fixture.settle();
    let tree = fixture.tree();
    let node = |key: &str| *tree.find_key(key).first().unwrap_or_else(|| panic!("{key} is reported"));
    assert!(tree.hinted(node("inside")), "the control in the field is hinted");
    assert!(tree.description_of(node("inside")).is_some_and(|text| text.contains(TIP)), "it describes itself by the field's tooltip");
    assert!(!tree.hinted(node("outside")), "a control after the field is not");

    // The field is hovered through a control that takes no press, and shows its tooltip there itself.
    let shown = texts_added_by_hover(|ui| {
        let shown = Field::new("Offset").tooltip(TIP.to_owned()).show(ui, |ui, _| Mark { common: Common::new() }.show(ui).rect);
        shown.inner.unwrap_or(Rect::NOTHING)
    });
    assert_eq!(shown, [TIP], "a rest on a control that takes no press shows the field's tooltip once");
}

/// A label the layout cut shows its full text as the tooltip of a rest on it.
#[trial]
fn an_elided_label_shows_its_full_text_as_its_tooltip() {
    let long = "Harbour at dusk, seen from the lighthouse on the northern breakwater";
    let shown = texts_added_by_hover(move |ui| ui.allocate_ui(Vec2::new(72.0, 32.0), |ui| Button::new(long).show(ui).rect).inner);
    assert_eq!(shown, [long], "the cut label's tooltip is its whole text, shown once");
}

const CLIP: craft_behavior::PartKey = craft_behavior::PartKey::new("clip");
const CLIP_NAME: &str = "Harbour at dusk, seen from the lighthouse on the northern breakwater";

/// A track row: a label it paints nowhere, and a clip part, with no tooltip, whose name the row's paint cuts.
#[derive(craft_ui::contract::Component)]
struct Track {
    #[common]
    common: Common,
}

impl Track {
    fn clip(rect: Rect) -> Rect {
        Rect::from_min_size(rect.min, Vec2::new(rect.width() / 3.0, rect.height()))
    }
}

impl Component for Track {
    const ROLE: Role = Role::ROW;
    const SHOWS_LABEL: bool = false;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: TrackStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(240.0, 32.0)
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS
    }

    fn parts(&mut self, rect: Rect, cx: &mut craft_ui::contract::PartsCx<'_, Self>) {
        let _ = cx.part(CLIP, Self::clip(rect)).sense(Sense::CLICK).pointer_only("the row's keys reach its clips");
    }

    fn paint(&mut self, ui: &mut craft_ui::contract::PaintUi<'_>, cx: &Cx<'_, Self>) {
        ui.draw_part(CLIP).text(Self::clip(cx.rect), &craft_ui::primitives::TextRun::new(CLIP_NAME).elide());
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// The texts a tooltip adds once Tab brings the keyboard to what `show` shows, after the tooltip delay.
fn texts_added_by_tab(show: impl Fn(&mut Ui) + 'static) -> Vec<String> {
    let mut fixture = Fixture::new(show);
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.settle();
    assert!(fixture.focused().is_some(), "Tab reaches the control");
    let before: Vec<(String, bool)> = fixture.texts().iter().map(|run| (run.text.clone(), run.elided)).collect();
    fixture.advance(DELAY);
    fixture.settle();
    let after = fixture.texts().iter().map(|run| (run.text.clone(), run.elided));
    after.filter(|run| !before.contains(run)).map(|(text, _)| text).collect()
}

/// A component does not take a part's cut text as its own tooltip: a rest on the row away from the clip does not show
/// the clip's name, and the keyboard on the root of a component with parts shows no tooltip, neither the clip's name
/// nor the row's label hung under the whole row. A single control whose label is cut still shows it whole, on a
/// rest and on the keyboard.
#[trial]
fn a_component_with_parts_takes_no_parts_cut_text_as_its_tooltip() {
    let track =
        |ui: &mut Ui| Track { common: Common::new() }.label("A1").show_at(ui, Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(240.0, 32.0)));
    let rested = texts_added_by_hover(move |ui| {
        let rect = track(ui).rect;
        Rect::from_min_max(Pos2::new(rect.center().x + rect.width() / 6.0, rect.top()), rect.max)
    });
    assert!(!rested.iter().any(|text| text == CLIP_NAME), "a rest on the row shows no clip's name: {rested:?}");

    let keyed = texts_added_by_tab(move |ui| {
        track(ui);
    });
    assert!(keyed.is_empty(), "the keyboard on the row shows no tooltip: {keyed:?}");

    let button = |ui: &mut Ui| ui.allocate_ui(Vec2::new(72.0, 32.0), |ui| Button::new(CLIP_NAME).show(ui).rect).inner;
    assert_eq!(texts_added_by_hover(button), [CLIP_NAME], "a rest on a cut button shows its whole label");
    let keyed = texts_added_by_tab(move |ui| {
        button(ui);
    });
    assert_eq!(keyed, [CLIP_NAME], "the keyboard on a cut button shows its whole label");
}

/// A select narrower than its picked entry shows the entry whole as its tooltip, on a rest and on the keyboard; a
/// select with a tooltip of its own shows that tooltip instead, and one whose entry fits shows none.
#[trial]
fn a_select_too_narrow_for_its_entry_shows_the_entry_whole() {
    const SHORT: &str = "CMYK";
    let select = |tooltip: Option<&'static str>, picked: u8| {
        move |ui: &mut Ui| {
            let entries = [craft_ui::contract::Entry::new(0u8, CLIP_NAME), craft_ui::contract::Entry::new(1u8, SHORT)];
            let select = craft_ui::pickers::Select::new("Profile", craft_ui::contract::Bind::given(picked), &entries);
            let select = match tooltip {
                Some(tip) => select.tooltip(tip),
                None => select,
            };
            select.show_at(ui, Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(96.0, 24.0))).response.rect
        }
    };
    assert_eq!(texts_added_by_hover(select(None, 0)), [CLIP_NAME], "a rest on a cut select shows its whole entry");
    let keyed = texts_added_by_tab(move |ui| {
        select(None, 0)(ui);
    });
    assert_eq!(keyed, [CLIP_NAME], "the keyboard on a cut select shows its whole entry");
    assert_eq!(texts_added_by_hover(select(Some("Working space"), 0)), ["Working space"], "a select's own tooltip shows in place of the entry");
    assert!(texts_added_by_hover(select(None, 1)).is_empty(), "a select whose entry fits shows no tooltip");
}

const SPOT: craft_behavior::PartKey = craft_behavior::PartKey::new("spot");

#[derive(craft_ui::contract::Component)]
struct CutAndKeyed {
    #[common]
    common: Common,
    face_tip: bool,
}

impl Component for CutAndKeyed {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: CutAndKeyedStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(192.0, 32.0)
    }

    fn parts(&mut self, rect: Rect, cx: &mut craft_ui::contract::PartsCx<'_, Self>) {
        let left = Rect::from_min_size(rect.min, Vec2::new(96.0, rect.height()));
        let right = left.translate(Vec2::new(96.0, 0.0));
        let _ = cx.part(SPOT, left).sense(Sense::CLICK).focusable().tooltip("Keyboard action");
        let part = cx.part(CLIP, right).sense(Sense::CLICK).focusable();
        if self.face_tip {
            let _ = part.tooltip("Face action");
        }
    }

    fn paint(&mut self, ui: &mut craft_ui::contract::PaintUi<'_>, _: &Cx<'_, Self>) {
        ui.face(CLIP, craft_ui::pickers::SelectFace::new(CLIP_NAME));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

#[trial]
fn a_single_parts_explicit_tooltip_blocks_cut_text_on_root_focus() {
    for face_tip in [false, true] {
        let mut fixture = Fixture::new(move |ui| {
            RootCut { common: Common::new(), face_tip }.show_at(ui, Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(96.0, 32.0)));
        });
        fixture.settle();
        fixture.key(Key::Tab, Modifiers::NONE);
        fixture.settle();
        let (_, part) = fixture.focused_stop().expect("Tab focuses the root");
        assert!(part.is_none(), "the pointer-only part is not the keyboard stop");
        fixture.advance(DELAY);
        fixture.settle();
        let whole = fixture.texts().iter().any(|run| run.text == CLIP_NAME && !run.elided);
        assert_eq!(whole, !face_tip, "root focus uses cut text only when its single part has no explicit tooltip");
        if face_tip {
            assert!(fixture.by_role(Role::TOOLTIP).is_empty(), "root focus does not take the pointer-only part's tooltip");
        }
        fixture.frame(vec![moved(Pos2::new(68.0, 36.0))]);
        fixture.advance(DELAY);
        fixture.settle();
        let expected = if face_tip { "Face action" } else { CLIP_NAME };
        assert!(fixture.texts().iter().any(|run| run.text == expected && !run.elided), "hover shows the part's explicit tooltip or full cut text");
    }
}

#[derive(craft_ui::contract::Component)]
struct RootCut {
    #[common]
    common: Common,
    face_tip: bool,
}

impl Component for RootCut {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: RootCutStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(96.0, 32.0)
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS
    }

    fn parts(&mut self, rect: Rect, cx: &mut craft_ui::contract::PartsCx<'_, Self>) {
        let part = cx.part(CLIP, rect).sense(Sense::CLICK).pointer_only("The root handles keyboard input.");
        if self.face_tip {
            let _ = part.tooltip("Face action");
        }
    }

    fn paint(&mut self, ui: &mut craft_ui::contract::PaintUi<'_>, _: &Cx<'_, Self>) {
        ui.face(CLIP, craft_ui::pickers::SelectFace::new(CLIP_NAME));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

#[trial]
fn a_hovered_cut_face_precedes_another_parts_keyboard_tooltip() {
    for face_tip in [false, true] {
        let mut fixture = Fixture::new(move |ui| {
            CutAndKeyed { common: Common::new(), face_tip }.show_at(ui, Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(192.0, 32.0)));
        });
        fixture.settle();
        for _ in 0..3 {
            fixture.key(Key::Tab, Modifiers::NONE);
            fixture.settle();
            if fixture.focused_stop().is_some_and(|(_, part)| part.is_some_and(|part| part.key == SPOT)) {
                break;
            }
        }
        assert_eq!(fixture.focused_stop().and_then(|(_, part)| part).map(|part| part.key), Some(SPOT), "Tab reaches the explicit-tooltip part");
        fixture.advance(DELAY);
        fixture.settle();
        assert!(fixture.texts().iter().any(|run| run.text == "Keyboard action"), "Tab shows the first part's explicit tooltip");
        let focus = fixture.focused_stop();
        assert_eq!(focus.and_then(|(_, part)| part).map(|part| part.key), Some(SPOT));
        fixture.frame(vec![moved(Pos2::new(164.0, 36.0))]);
        fixture.advance(DELAY);
        fixture.settle();
        let expected = if face_tip { "Face action" } else { CLIP_NAME };
        assert!(fixture.texts().iter().any(|run| run.text == expected && !run.elided), "the hovered face shows its whole text or own tooltip");
        assert_eq!(fixture.focused_stop(), focus, "hover preserves keyboard focus");
        fixture.frame(vec![moved(Pos2::new(300.0, 300.0))]);
        fixture.advance(DELAY);
        fixture.settle();
        assert!(fixture.texts().iter().any(|run| run.text == "Keyboard action"), "leaving the face restores the keyboard tooltip");
        fixture.key(Key::Tab, Modifiers::NONE);
        fixture.settle();
        fixture.advance(DELAY);
        fixture.settle();
        assert_eq!(fixture.focused_stop().and_then(|(_, part)| part).map(|part| part.key), Some(CLIP), "Tab moves focus to the face part");
        assert!(fixture.texts().iter().any(|run| run.text == expected && !run.elided), "the newly focused face shows its tooltip");
    }
}

#[trial]
fn a_pressed_parts_explicit_tooltip_stays_dismissed() {
    let mut fixture = Fixture::new(|ui| {
        CutAndKeyed { common: Common::new(), face_tip: true }.show_at(ui, Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(192.0, 32.0)));
    });
    fixture.settle();
    let at = Pos2::new(164.0, 36.0);
    let shows = |fixture: &Fixture| fixture.texts().iter().any(|run| run.text == "Face action");
    fixture.frame(vec![moved(at)]);
    fixture.advance(DELAY);
    fixture.settle();
    assert!(shows(&fixture), "hover shows the part's explicit tooltip");
    fixture.click_at(at);
    fixture.advance(DELAY);
    fixture.settle();
    assert!(!shows(&fixture), "a press keeps the part's explicit tooltip dismissed");
    fixture.frame(vec![moved(Pos2::new(300.0, 300.0))]);
    fixture.advance(DELAY);
    fixture.settle();
    fixture.frame(vec![moved(at)]);
    fixture.advance(DELAY);
    fixture.settle();
    assert!(shows(&fixture), "leaving and returning restores the part's explicit tooltip");
}

#[trial]
fn a_pressed_cut_face_stays_dismissed_after_its_select_closes() {
    let rect = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(96.0, 24.0));
    let mut fixture = Fixture::new(move |ui| {
        let entries = [craft_ui::contract::Entry::new(0u8, CLIP_NAME)];
        craft_ui::pickers::Select::new("Profile", craft_ui::contract::Bind::given(0u8), &entries).show_at(ui, rect);
        Button::new("Next").show_at(ui, rect.translate(Vec2::new(160.0, 0.0)));
    });
    fixture.settle();
    let shows = |fixture: &Fixture| fixture.texts().iter().any(|run| run.text == CLIP_NAME && !run.elided);
    fixture.frame(vec![moved(rect.center())]);
    fixture.advance(DELAY);
    fixture.settle();
    assert!(shows(&fixture), "hover shows the full picked entry");
    fixture.click_at(rect.center());
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.advance(DELAY);
    fixture.settle();
    assert!(fixture.by_role(Role::LIST_BOX).is_empty(), "Escape closes the list before tooltip dismissal is checked");
    assert!(!shows(&fixture), "closing the list leaves its pressed face tooltip dismissed");
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.frame(vec![moved(Pos2::new(300.0, 300.0))]);
    fixture.advance(DELAY);
    fixture.settle();
    fixture.frame(vec![moved(rect.center())]);
    fixture.advance(DELAY);
    fixture.settle();
    assert!(shows(&fixture), "leaving and returning restores the full entry tooltip");
}

/// A layer of pointer-only spots over content it does not paint (comments over a page): it takes no room of its own,
/// is shown at a rect, and each spot carries a tip.
#[derive(craft_ui::contract::Component)]
struct Spots {
    #[common]
    common: Common,
    spots: Vec<Rect>,
    at: craft_ui::contract::TooltipAt,
}

impl Component for Spots {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: SpotsStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::ZERO
    }

    fn parts(&mut self, _: Rect, cx: &mut craft_ui::contract::PartsCx<'_, Self>) {
        for (index, spot) in (0..).zip(&self.spots) {
            let text = match index {
                0 => "Alpha\nUnchecked comment",
                1 => "Beta\nA comment nobody has checked yet",
                _ => "Gamma",
            };
            let tip = craft_ui::contract::TooltipSpec::new(craft_ui::runtime::env::Label::from(text)).at(self.at);
            let part = cx.part(SPOT.at(index), *spot).sense(Sense::CLICK | Sense::CONTEXT_CLICK | Sense::DRAG);
            let _ = part.tooltip(tip).pointer_only("a panel reaches the spots");
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// A part's tip shows when the pointer rests on the part, hung from the part or from the pointer, also on a component
/// that takes no room of its own and is shown at a rect.
#[trial]
fn a_part_tip_shows_on_a_rest_on_the_part() {
    use craft_ui::contract::TooltipAt;
    for at in [TooltipAt::Pointer, TooltipAt::Control] {
        let spot = Rect::from_min_size(Pos2::new(60.0, 60.0), Vec2::splat(30.0));
        let added = texts_added_by_hover(move |ui| {
            Spots { common: Common::new(), spots: vec![spot], at }.show_at(ui, Rect::from_min_size(Pos2::ZERO, Vec2::splat(200.0)));
            spot
        });
        assert!(added.iter().any(|text| text.contains("Alpha")), "the spot's tip shows ({at:?}): {added:?}");
    }
}

/// The tip of the part the pointer goes to is placed by its own size and side from the first frame: the first part's
/// shorter tip opened above its part at the window's bottom, and the second one, at the window's end, opens below its
/// part and whole inside the window.
#[trial]
fn a_part_tip_takes_no_place_from_another_parts_tip() {
    use craft_ui::contract::TooltipAt;
    let window = Rect::from_min_size(Pos2::ZERO, Vec2::splat(300.0));
    let first = Rect::from_min_size(Pos2::new(20.0, 265.0), Vec2::splat(30.0));
    let second = Rect::from_min_size(Pos2::new(265.0, 60.0), Vec2::splat(30.0));
    for at in [TooltipAt::Pointer, TooltipAt::Control] {
        let mut fixture = Fixture::new(move |ui| {
            Spots { common: Common::new(), spots: vec![first, second], at }.show_at(ui, window);
        });
        fixture.window(window.size()).settle();
        let tip = |fixture: &Fixture| fixture.by_role(Role::TOOLTIP).first().map(|tip| tip.rect);
        fixture.frame(vec![moved(first.center())]);
        fixture.advance(DELAY).settle();
        let above = tip(&fixture).expect("premise: a rest shows the first tip");
        assert!(above.bottom() <= first.center().y, "premise: the first tip opens above ({at:?}): {above:?}");
        fixture.frame(vec![moved(second.center())]);
        let shown = tip(&fixture).expect("the second tip shows at once");
        assert!(shown.top() >= second.center().y, "the second tip opens below ({at:?}): {shown:?}");
        assert!(window.contains_rect(shown), "the second tip is whole inside the window ({at:?}): {shown:?}");
        assert!(fixture.texts().iter().any(|run| run.text.contains("Beta")), "the second part's text shows ({at:?})");

        let mut fresh = Fixture::new(move |ui| {
            Spots { common: Common::new(), spots: vec![first, second], at }.show_at(ui, window);
        });
        fresh.window(window.size()).settle();
        fresh.frame(vec![moved(second.center())]);
        fresh.advance(DELAY).settle();
        assert_eq!(Some(shown), tip(&fresh), "the second tip shows where it does with no tip before it ({at:?})");
    }
}

/// A part that moves under a resting pointer, as a scrolled row does, shows its tip only after the delay, also when the
/// pointer had just gone from one part's tip to another's.
#[trial]
fn a_part_that_moves_under_a_resting_pointer_waits_for_its_tip() {
    let first = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::splat(30.0));
    let step = Vec2::new(0.0, 40.0);
    for (went_on, next) in [(false, "Beta"), (true, "Gamma")] {
        let scrolled = std::rc::Rc::new(std::cell::Cell::new(false));
        let by = scrolled.clone();
        let mut fixture = Fixture::new(move |ui| {
            let top = if by.get() { first.translate(-step) } else { first };
            let spots = vec![top, top.translate(step), top.translate(step * 2.0)];
            let at = craft_ui::contract::TooltipAt::Control;
            Spots { common: Common::new(), spots, at }.show_at(ui, Rect::from_min_size(Pos2::ZERO, Vec2::splat(200.0)));
        });
        fixture.settle();
        let shows = |fixture: &Fixture, text: &str| fixture.texts().iter().any(|run| run.text.contains(text));
        fixture.frame(vec![moved(first.center())]);
        fixture.advance(DELAY).settle();
        assert!(shows(&fixture, "Alpha"), "premise: a rest shows the first tip");
        if went_on {
            fixture.frame(vec![moved(first.center() + step)]);
            assert!(shows(&fixture, "Beta"), "premise: the next tip shows at once");
        }
        scrolled.set(true);
        for frame in 0..4 {
            fixture.idle(1);
            assert!(!shows(&fixture, next), "{next} waits, frame {frame}");
        }
        fixture.advance(DELAY - 0.1).idle(1);
        assert!(!shows(&fixture, next), "{next} waits for the whole delay");
        fixture.advance(0.1).settle();
        assert!(shows(&fixture, next), "{next} shows after its delay");
    }
}

/// The tooltip of a control shows at once when the pointer comes from a neighbor whose tooltip was up, also when the
/// control ran before the neighbor in the pass, and with motion off, where no fade runs another frame. It stays while
/// the pointer rests, also between the end of the grace and the end of its own delay.
#[trial]
fn a_neighbors_tooltip_shows_at_once_and_stays() {
    for motion in [MotionMode::Full, MotionMode::Off] {
        let first = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::splat(30.0));
        let second = first.translate(Vec2::new(60.0, 0.0));
        let mut fixture = Fixture::new(move |ui| {
            Button::new("One").tooltip("First hint").show_at(ui, first);
            Button::new("Two").tooltip("Second hint").show_at(ui, second);
        });
        fixture.motion(motion).settle();
        let shows = |fixture: &Fixture, text: &str| fixture.texts().iter().any(|run| run.text == text);
        fixture.frame(vec![moved(second.center())]);
        fixture.advance(DELAY).settle();
        assert!(shows(&fixture, "Second hint"), "premise: a rest shows the tooltip ({motion:?})");
        fixture.frame(vec![moved(first.center())]);
        assert!(fixture.next_frame_asked(), "the frame that hides a tooltip asks for the next ({motion:?})");
        fixture.idle(1);
        assert!(shows(&fixture, "First hint"), "the neighbor's tooltip shows at once ({motion:?})");
        fixture.advance((GRACE + DELAY) / 2.0).idle(1);
        assert!(shows(&fixture, "First hint"), "it stays when the grace ends ({motion:?})");
    }
}

/// What the info mark on the "Opacity" row explains.
const INFO_TIP: &str = "Lower values let the layers underneath show through";

/// The "Opacity" label's own tooltip.
const OWN_TIP: &str = "How much of the layer shows";

/// Two inspector rows, each with a button: "Opacity" (its own tooltip `OWN_TIP`, and an info mark explaining
/// `INFO_TIP` when `info`) and the shorter "Size", so "Opacity" sets the shared label column. Returns the buttons'
/// rects.
fn info_rows(ui: &mut Ui, info: bool) -> [Rect; 2] {
    let rows = FieldGroup::new("Layer").labels(LabelScheme::Inspector).show(ui, |ui, _| {
        let side = SideLabel::new().tooltip(OWN_TIP);
        let side = if info { side.info(INFO_TIP) } else { side };
        let apply = Field::new("Opacity").side(side).show(ui, |ui, _| Button::new("Apply").show(ui).rect);
        let reset = Field::new("Size").show(ui, |ui, _| Button::new("Reset").show(ui).rect);
        [apply.inner.unwrap_or(Rect::NOTHING), reset.inner.unwrap_or(Rect::NOTHING)]
    });
    rows.inner.unwrap_or([Rect::NOTHING; 2])
}

/// The stops Tab reaches over `info_rows`, in order.
fn info_row_stops(info: bool) -> Vec<(Id, Option<craft_behavior::PartRef>)> {
    let mut fixture = Fixture::new(move |ui| {
        let _ = info_rows(ui, info);
    });
    fixture.settle();
    let mut stops = Vec::new();
    for _ in 0..4 {
        fixture.key(Key::Tab, Modifiers::NONE);
        fixture.settle();
        stops.extend(fixture.focused_stop());
    }
    stops
}

/// An info mark at a label's start shows what it explains on a rest on the mark, under the row, while a rest on the
/// name still shows the label's own tooltip. The mark takes no Tab stop, and counts in the shared label column: the
/// name it pushes along still ends before the control, whose start edge the other row shares.
#[trial]
fn an_info_mark_explains_its_row_without_replacing_the_labels_tooltip() {
    let buttons = Rc::new(Cell::new([Rect::NOTHING; 2]));
    let seen = Rc::clone(&buttons);
    let mut fixture = Fixture::new(move |ui| seen.set(info_rows(ui, true)));
    fixture.settle();
    let [apply, reset] = buttons.get();
    let run = |text: &str| fixture.texts().iter().find(|run| run.text == text).map(|run| (run.rect, run.elided));
    let (Some((opacity, cut)), Some((size, _))) = (run("Opacity"), run("Size")) else { panic!("both labels show") };
    assert!((apply.left() - reset.left()).abs() < 0.5, "both rows' controls start on one edge: {apply:?} vs {reset:?}");
    assert!(opacity.left() > size.left() + 0.5, "the mark sits before the name, at the row's start: {opacity:?} vs {size:?}");
    assert!(!cut && opacity.right() <= apply.left() + 0.5, "the column counts the mark, so the name is whole before its control");

    // The mark spans the label's start, where the plain row's name starts, up to the gap before the name it leads.
    let mark = Pos2::new((size.left() + opacity.left()) / 2.0, opacity.center().y);
    fixture.frame(vec![moved(mark)]);
    fixture.advance(DELAY);
    fixture.settle();
    assert!(fixture.texts().iter().any(|run| run.text.contains(INFO_TIP)), "a rest on the mark shows what it explains");
    let tip = fixture.by_role(Role::TOOLTIP).first().map(|tip| tip.rect).expect("the mark's tooltip shows");
    assert!(tip.top() >= opacity.bottom() - 0.5, "the mark's tooltip hangs under the row: {tip:?} vs {opacity:?}");

    let on_name = texts_added_by_hover(move |ui| {
        let _ = info_rows(ui, true);
        Rect::from_center_size(opacity.center(), Vec2::splat(2.0))
    });
    let on_name = lines(&on_name);
    assert!(on_name.iter().any(|line| line.contains(OWN_TIP)), "a rest on the name shows the label's own tooltip: {on_name:?}");
    assert!(!on_name.iter().any(|line| line.contains(INFO_TIP)), "and not the mark's: {on_name:?}");

    let (marked, plain) = (info_row_stops(true), info_row_stops(false));
    assert!(!plain.is_empty(), "Tab reaches the rows' buttons");
    assert_eq!(marked, plain, "the mark adds no Tab stop");
}

/// The command the hint trials bind: an app command with a chord.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "tooltipHintTrial")]
#[non_exhaustive]
enum HintCommand {
    #[command(label = "Bold", default = "Cmd+B", modal = "always")]
    Bold,
}

const HINT: &str = "Make the selected text heavier";

/// The lines of the texts `added` holds, in order: a run with a line break counts as its lines.
fn lines(added: &[String]) -> Vec<String> {
    added.iter().flat_map(|text| text.lines().map(str::to_owned)).filter(|line| !line.is_empty()).collect()
}

#[trial]
fn a_command_hint_is_the_tooltips_second_line() {
    let button = || {
        |ui: &mut Ui| {
            ui.add_space(20.0);
            Button::command(HintCommand::Bold).show(ui).rect
        }
    };
    let hinted = texts_added_by_hover_in(button(), |fixture| {
        fixture.command_state(HintCommand::Bold, CommandState::new().hint(HINT));
    });
    let shown = lines(&hinted);
    assert_eq!(shown.len(), 2, "the tooltip has two lines: {shown:?}");
    assert!(shown[0].contains("Bold") && shown[0] != "Bold", "the first is the label with its chord added: {shown:?}");
    assert!(shown[1].contains(HINT), "the second is the hint: {shown:?}");

    let plain = texts_added_by_hover_in(button(), |fixture| {
        fixture.command_state(HintCommand::Bold, CommandState::new());
    });
    assert!(plain.is_empty(), "with no hint a button that paints its label shows no tooltip: {plain:?}");
}

/// The stops Tab reaches, in order, among the buttons Before, Bold (disabled, bound to `HintCommand::Bold`) and After,
/// and the texts the tooltip adds once the keyboard rests on Bold.
fn tab_through_disabled(hint: Option<&'static str>) -> (Vec<&'static str>, Vec<String>) {
    let ids = Rc::new(Cell::new([Id::NULL; 3]));
    let seen = Rc::clone(&ids);
    let mut fixture = Fixture::new(move |ui| {
        let before = Button::new("Before").show(ui).id;
        let bold = Button::command(HintCommand::Bold).show(ui).id;
        let after = Button::new("After").show(ui).id;
        seen.set([before, bold, after]);
    });
    let state = CommandState::new().enabled(false);
    fixture.command_state(HintCommand::Bold, hint.map_or(state.clone(), |hint| state.hint(hint)));
    fixture.settle();
    let names = ["Before", "Bold", "After"];
    let mut reached = Vec::new();
    let mut added = Vec::new();
    for _ in 0..3 {
        fixture.key(Key::Tab, Modifiers::NONE);
        fixture.settle();
        let Some(at) = fixture.focused().and_then(|focused| ids.get().iter().position(|id| *id == focused)) else { continue };
        reached.push(names[at]);
        if at == 1 {
            let before: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).collect();
            fixture.advance(DELAY);
            fixture.settle();
            added = fixture.texts().iter().map(|run| run.text.clone()).filter(|text| !before.contains(text)).collect();
        }
    }
    (reached, added)
}

#[trial]
fn a_disabled_command_with_a_hint_is_a_tab_stop_that_shows_its_reason() {
    let (reached, added) = tab_through_disabled(Some(HINT));
    assert_eq!(reached, ["Before", "Bold", "After"], "Tab reaches the disabled button with a hint");
    assert!(lines(&added).iter().any(|line| line == HINT), "and its tooltip shows the hint on keyboard focus: {added:?}");

    let (reached, _) = tab_through_disabled(None);
    assert_eq!(&reached[..2], ["Before", "After"], "without a hint Tab skips the disabled button");
}

/// The tooltip of a control inside a body (a canvas control over a page body, its tip kept at the screen's bottom
/// edge): its layer is not part of the body's flow, so the body's kept transcript does not check the tip's text. Once
/// it shows, it keeps one rect and every frame runs one pass, none a discard pass for a tip that measured another
/// size.
#[trial]
fn a_tooltip_shown_from_inside_a_body_keeps_its_rect_frame_to_frame() {
    let mut fixture = Fixture::new(|ui| {
        craft_ui::layout_components::Stack::new().show(ui, |ui, _| {
            Mark { common: Common::new() }.label("Lock").show_at(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 380.0)));
        });
    });
    fixture.room(Vec2::new(600.0, 400.0));
    fixture.settle();
    fixture.frame(vec![moved(Pos2::new(300.0, 200.0))]);
    fixture.advance(DELAY);
    fixture.settle();
    assert!(fixture.texts().iter().any(|run| run.text == "Lock"), "the tooltip shows");
    let mut frames = Vec::new();
    for _ in 0..6 {
        fixture.frame(Vec::new());
        frames.push((fixture.passes(), fixture.texts().iter().find(|run| run.text == "Lock").map(|run| run.rect)));
    }
    let first = frames[0].1;
    assert!(first.is_some() && frames.iter().all(|(passes, rect)| *passes == 1 && *rect == first), "one pass a frame and one rect: {frames:?}");
}

/// A tooltip longer than a mark's cell and far shorter than the layer's cap.
const STROKE_TIP: &str = "Set shape stroke type";

/// The width of the tooltip a rest on a mark labelled `STROKE_TIP` shows in a wide window, with `inspector` in an
/// inspector's field, whose control fills the cell its label leaves; and the window's width.
fn stroke_tip_width(inspector: bool) -> (f32, f32) {
    let at = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&at);
    let mut fixture = Fixture::new(move |ui| {
        let field = |ui: &mut Ui| {
            Field::new("Stroke").show(ui, |ui, _| seen.set(Mark { common: Common::new() }.label(STROKE_TIP).show(ui).rect));
        };
        if inspector {
            FieldGroup::new("Shape").labels(LabelScheme::Inspector).show(ui, |ui, _| field(ui));
        } else {
            field(ui);
        }
    });
    let room = Vec2::new(1600.0, 600.0);
    fixture.room(room);
    fixture.settle();
    fixture.frame(vec![moved(at.get().center())]);
    fixture.advance(DELAY);
    fixture.settle();
    let tip = fixture.by_role(Role::TOOLTIP).first().map(|tip| tip.rect).expect("the tooltip shows");
    (tip.width(), room.x)
}

/// A control beside an inspector label fills its cell, its tooltip does not: the tooltip layer takes its text's width,
/// as it does outside an inspector, not the layer's cap of the window (photocraft#16593).
#[trial]
fn a_tooltip_of_a_control_in_an_inspector_cell_keeps_its_text_width() {
    let (plain, _) = stroke_tip_width(false);
    let (inspector, room) = stroke_tip_width(true);
    assert!(inspector <= plain + 0.5, "the tooltip in an inspector cell is as wide as outside one: {inspector} vs {plain}");
    assert!(inspector < room / 4.0, "the tooltip does not span the window: {inspector} of {room}");
}

/// The lower button contains the pointer but cannot start a tooltip through the control on top.
#[trial]
fn a_covered_enabled_button_does_not_show_its_tooltip() {
    let rect = Rect::from_min_size(Pos2::new(30.0, 50.0), Vec2::new(120.0, 36.0));
    let hit = Rc::new(Cell::new((false, false, false)));
    let seen = Rc::clone(&hit);
    let mut fixture = Fixture::new(move |ui| {
        let under = Button::new("Under").id_salt("under").tooltip(STROKE_TIP.to_owned()).show_at(ui, rect);
        let over = Button::new("Over").id_salt("over").show_at(ui, rect);
        seen.set((under.response.contains_pointer(), under.response.hovered(), over.response.hovered()));
    });
    fixture.settle();
    fixture.frame(vec![moved(rect.center())]);
    fixture.advance(DELAY);
    fixture.settle();
    assert_eq!(hit.get(), (true, false, true), "the pointer is inside both buttons but only the upper one wins hover");
    assert!(!fixture.texts().iter().any(|run| run.text == STROKE_TIP), "the covered button's tooltip stays hidden");
}

/// A press on a control hides its tooltip until the pointer leaves the control, so what the press opens (a popover
/// under a swatch) is not covered; a rest after the pointer came back shows it again.
#[trial]
fn a_press_on_a_control_hides_its_tooltip_until_the_pointer_leaves() {
    let at = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&at);
    let mut fixture = Fixture::new(move |ui| {
        ui.add_space(20.0);
        seen.set(Button::new("Stroke").tooltip(STROKE_TIP.to_owned()).show(ui).rect);
    });
    fixture.settle();
    let shows = |fixture: &Fixture| fixture.texts().iter().any(|run| run.text == STROKE_TIP);
    let center = at.get().center();
    fixture.frame(vec![moved(center)]);
    fixture.advance(DELAY);
    fixture.settle();
    assert!(shows(&fixture), "a rest on the button shows its tooltip");

    fixture.click_at(center);
    fixture.advance(DELAY);
    fixture.settle();
    assert!(!shows(&fixture), "after a press on the button its tooltip stays hidden while the pointer rests there");

    fixture.frame(vec![moved(at.get().right_bottom() + Vec2::splat(200.0))]);
    fixture.advance(DELAY);
    fixture.settle();
    fixture.frame(vec![moved(center)]);
    fixture.advance(DELAY);
    fixture.settle();
    assert!(shows(&fixture), "once the pointer left and came back, a rest shows the tooltip again");
}

/// Typing hides the tooltip a field lends its control, also when Tab brought the keyboard there or the pointer went away
/// after the click, and leaves it hidden once Enter ended the typing. A rest of the pointer that comes back shows it.
#[trial]
fn typing_into_a_control_hides_its_tooltip() {
    const TIP: &str = "Space before the paragraph";
    let build = || {
        let at = Rc::new(Cell::new(Rect::NOTHING));
        let seen = Rc::clone(&at);
        let value = Cell::new(Some(1.0));
        let mut fixture = Fixture::new(move |ui| {
            let mut held = value.get();
            let shown = Field::new("Before")
                .tooltip(TIP.to_owned())
                .show(ui, |ui, _| NumberField::new("Before", Bind::bound(&mut held)).show(ui).edit.response.rect);
            seen.set(shown.inner.unwrap_or(Rect::NOTHING));
            value.set(held);
        });
        fixture.settle();
        (fixture, at.get().center())
    };
    let rest = |fixture: &mut Fixture| {
        fixture.advance(DELAY);
        fixture.settle();
        fixture.texts().iter().any(|run| run.text == TIP)
    };

    let (mut tabbed, center) = build();
    tabbed.key(Key::Tab, Modifiers::NONE);
    assert!(rest(&mut tabbed), "the keyboard on the control shows the tooltip");
    tabbed.type_text("5");
    assert!(!rest(&mut tabbed), "typing hides it");
    tabbed.key(Key::Enter, Modifiers::NONE);
    assert!(!rest(&mut tabbed), "it does not come up over the finished edit");
    tabbed.frame(vec![moved(center)]);
    assert!(rest(&mut tabbed), "the pointer that comes to the control shows it again");

    let (mut left, center) = build();
    left.click_at(center);
    left.frame(vec![moved(center + Vec2::splat(300.0))]);
    left.type_text("5");
    assert!(!rest(&mut left), "typing with the pointer elsewhere shows no tooltip");
}

/// The fields that take typed text.
#[derive(Clone, Copy, Debug)]
enum Typed {
    Number,
    Text,
    Search,
    Combo,
}

/// Keys sent to a focused field that takes no text open no typing, so its tooltip stays under the resting pointer: the
/// one that says why a dimmed field is dimmed, and the one of a read-only field. The same keys hide the tooltip of a
/// field that takes them.
#[trial]
fn keys_hide_the_tooltip_only_of_a_field_that_takes_text() {
    const TIP: &str = "The angle of each copy";
    const REASON: &str = "Turn on Rotate to use this option";
    for kind in [Typed::Number, Typed::Text, Typed::Search, Typed::Combo] {
        for (enabled, read_only, shown) in [(false, false, REASON), (true, true, TIP), (true, false, TIP)] {
            let at = Rc::new(Cell::new(Rect::NOTHING));
            let seen = Rc::clone(&at);
            let (number, text) = (Cell::new(Some(1.0)), RefCell::new(String::from("1")));
            let mut fixture = Fixture::new(move |ui| {
                let tip = TooltipSpec::new(TIP).disabled_text(REASON);
                let (mut held, mut text) = (number.get(), text.borrow_mut());
                let bind = Bind::bound(&mut *text);
                let rect = match kind {
                    Typed::Number => {
                        let field = NumberField::new("Angle", Bind::bound(&mut held)).tooltip(tip);
                        field.enabled(enabled).read_only(read_only).show(ui).edit.response.rect
                    }
                    Typed::Text => TextField::new("Angle", bind).tooltip(tip).enabled(enabled).read_only(read_only).show(ui).response.rect,
                    Typed::Search => TextField::search("Angle", bind).tooltip(tip).enabled(enabled).read_only(read_only).show(ui).response.rect,
                    Typed::Combo => {
                        let field = ComboBox::new("Angle", bind, &[]).tooltip(tip);
                        field.enabled(enabled).read_only(read_only).show(ui).edit.response.rect
                    }
                };
                seen.set(rect);
                number.set(held);
            });
            let rest = |fixture: &mut Fixture| {
                fixture.advance(DELAY);
                fixture.settle();
                fixture.texts().iter().any(|run| run.text == shown)
            };
            let case = format!("{kind:?}, enabled {enabled}, read-only {read_only}");
            fixture.settle();
            // Tab passes over a read-only field, so a click brings the keyboard. The pointer then leaves and comes back,
            // because the press hides the tooltip.
            let center = at.get().center();
            fixture.click_at(center);
            fixture.frame(vec![moved(center + Vec2::splat(300.0))]);
            fixture.settle();
            assert!(fixture.focused_stop().is_some(), "{case}: the field has the keyboard");
            fixture.frame(vec![moved(center)]);
            assert!(rest(&mut fixture), "{case}: the resting pointer shows the tooltip");
            fixture.type_text("5");
            let takes_text = enabled && !read_only;
            assert_eq!(rest(&mut fixture), !takes_text, "{case}: while typing");
            fixture.key(Key::Enter, Modifiers::NONE);
            assert_eq!(rest(&mut fixture), !takes_text, "{case}: after Enter");
        }
    }
}

/// The reason typed text is refused shows while it is typed, though typing hid the control's tooltip before.
#[trial]
fn typing_leaves_the_validity_message_shown() {
    const WRONG: &str = "Digits only";
    const CONTROL_TIP: &str = "The code of the page";
    let text = RefCell::new(String::new());
    let mut fixture = Fixture::new(move |ui| {
        let mut text = text.borrow_mut();
        let check = |text: &String| if text.contains('x') { Validity::Error(Message::new(WRONG)) } else { Validity::Ok };
        TextField::new("Code", Bind::bound(&mut *text).check(check)).tooltip(CONTROL_TIP).show(ui);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    let shows = |fixture: &mut Fixture, text: &str| {
        fixture.advance(DELAY);
        fixture.settle();
        fixture.texts().iter().any(|run| run.text == text)
    };
    assert!(shows(&mut fixture, CONTROL_TIP), "the keyboard on the control shows its tooltip");
    fixture.type_text("5");
    assert!(!shows(&mut fixture, CONTROL_TIP), "typing hides the control's tooltip");
    assert!(!shows(&mut fixture, WRONG), "nothing is wrong yet");
    fixture.type_text("x");
    assert!(shows(&mut fixture, WRONG), "the message shows while the text is typed");
}

/// The tooltip that typing hid stays hidden once the reason the typed text was refused goes, while the keyboard is still
/// on the field: after Escape puts the text back, and after a key takes the wrong letter away.
#[trial]
fn a_validity_message_that_goes_does_not_bring_the_controls_tooltip_back() {
    const WRONG: &str = "Digits only";
    const CONTROL_TIP: &str = "The code of the page";
    for undo in [Key::Escape, Key::Backspace] {
        let (text, at) = (RefCell::new(String::from("1")), Rc::new(Cell::new(Rect::NOTHING)));
        let seen = Rc::clone(&at);
        let mut fixture = Fixture::new(move |ui| {
            let mut text = text.borrow_mut();
            let check = |text: &String| if text.contains('x') { Validity::Error(Message::new(WRONG)) } else { Validity::Ok };
            seen.set(TextField::new("Code", Bind::bound(&mut *text).check(check)).tooltip(CONTROL_TIP).show(ui).response.rect);
        });
        fixture.settle();
        fixture.key(Key::Tab, Modifiers::NONE);
        let shows = |fixture: &mut Fixture, text: &str| {
            fixture.advance(DELAY);
            fixture.settle();
            fixture.texts().iter().any(|run| run.text == text)
        };
        fixture.type_text("5");
        assert!(!shows(&mut fixture, CONTROL_TIP), "{undo:?}: typing hides the control's tooltip");
        fixture.type_text("x");
        assert!(shows(&mut fixture, WRONG), "{undo:?}: the message shows");
        fixture.key(undo, Modifiers::NONE);
        assert!(!fixture.texts().iter().any(|run| run.text == CONTROL_TIP), "{undo:?}: the message does not fade out as the tooltip");
        assert!(!shows(&mut fixture, WRONG), "{undo:?}: the message goes with the wrong text");
        assert!(fixture.focused_stop().is_some(), "{undo:?}: the field keeps the keyboard");
        assert!(!shows(&mut fixture, CONTROL_TIP), "{undo:?}: the control's tooltip stays hidden");
        // The typing has ended, so a rest of the pointer that comes to the field shows the tooltip again.
        fixture.key(Key::Enter, Modifiers::NONE);
        fixture.frame(vec![moved(at.get().center())]);
        assert!(shows(&mut fixture, CONTROL_TIP), "{undo:?}: the pointer that comes to the field shows the tooltip");
    }
}

/// A select's own tooltip, shown under the face part its list opens from.
const PROFILE_TIP: &str = "Variable width profile";

/// Shows a select with a tooltip of its own; its face is a part that toggles the list.
fn profile_select(ui: &mut Ui) {
    let entries = [craft_ui::contract::Entry::new(0u8, "Uniform"), craft_ui::contract::Entry::new(1u8, "Taper")];
    craft_ui::pickers::Select::new("Profile", craft_ui::contract::Bind::given(0u8), &entries)
        .tooltip(PROFILE_TIP)
        .show_at(ui, Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(120.0, 24.0)));
}

/// A click on a select's face, a part of the select, opens its list and hides the select's own tooltip, which would
/// lie over the list's first entry; it stays hidden while the pointer rests on the face after the click, and after
/// Escape closes the list, until the pointer leaves the select.
#[trial]
fn a_click_on_a_selects_face_hides_its_tooltip_over_the_open_list() {
    let mut fixture = Fixture::new(profile_select);
    fixture.settle();
    let shows = |fixture: &Fixture| fixture.texts().iter().any(|run| run.text == PROFILE_TIP);
    let center = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(120.0, 24.0)).center();
    fixture.frame(vec![moved(center)]);
    fixture.advance(DELAY);
    fixture.settle();
    assert!(shows(&fixture), "a rest on the select shows its tooltip");

    fixture.click_at(center);
    fixture.advance(DELAY);
    fixture.settle();
    assert!(!fixture.by_role(Role::LIST_BOX).is_empty(), "the click opens the list");
    assert!(!shows(&fixture), "the select's tooltip stays hidden over its open list while the pointer rests on the face");

    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.advance(DELAY);
    fixture.settle();
    assert!(fixture.by_role(Role::LIST_BOX).is_empty(), "Escape closes the list");
    assert!(!shows(&fixture), "the press keeps the tooltip hidden after the list closes, until the pointer leaves the select");
}

/// A list opened with the keyboard hides the select's tooltip too: the keyboard's tooltip shows on the focused select,
/// and goes when Space opens the list under it.
#[trial]
fn a_list_opened_with_the_keyboard_hides_its_selects_tooltip() {
    let mut fixture = Fixture::new(profile_select);
    fixture.settle();
    let shows = |fixture: &Fixture| fixture.texts().iter().any(|run| run.text == PROFILE_TIP);
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.advance(DELAY);
    fixture.settle();
    assert!(shows(&fixture), "the keyboard on the select shows its tooltip");

    fixture.key(Key::Space, Modifiers::NONE);
    fixture.advance(DELAY);
    fixture.settle();
    assert!(!fixture.by_role(Role::LIST_BOX).is_empty(), "Space opens the list");
    assert!(!shows(&fixture), "the select's tooltip hides while its list is open");
}

/// The tooltip card a rest on a mark with the tooltip `spec` shows, and the rect of each of `texts` painted on it.
fn tip_card(spec: TooltipSpec, texts: &[&str]) -> (Rect, Vec<Rect>) {
    let (fixture, card) = resting_tip(spec, true, |_| {});
    let rect = |text: &&str| fixture.texts().iter().find(|run| run.text == *text).map(|run| run.rect);
    (card, texts.iter().map(|text| rect(text).unwrap_or_else(|| panic!("{text:?} is painted"))).collect())
}

/// A fixture `setup` prepared, with the pointer at rest on a mark with the tooltip `spec`, and the tooltip's card.
fn resting_tip(spec: TooltipSpec, enabled: bool, setup: impl FnOnce(&mut Fixture)) -> (Fixture, Rect) {
    let at = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&at);
    let mut fixture = Fixture::new(move |ui| seen.set(Mark { common: Common::new() }.tooltip(spec.clone()).enabled(enabled).show(ui).rect));
    setup(&mut fixture);
    fixture.settle();
    fixture.frame(vec![moved(at.get().center())]);
    fixture.advance(DELAY);
    fixture.settle();
    let card = fixture.by_role(Role::TOOLTIP).first().map(|tip| tip.rect).expect("the tooltip shows");
    (fixture, card)
}

/// A text long enough to set a card's width, and a hint that is longer still.
const LINK_TIP: &str = "https://example.org/a";
const LINK_HINT: &str = "Hold the Control key and click to follow this link in a browser";
/// A hint that fits on one line of a card.
const FOLLOW_HINT: &str = "Ctrl+Click to follow link";

/// A tooltip with no hint is the card it was: a hint that resolves to nothing adds no row and no gap, and a hint row
/// adds to the card's height.
#[trial]
fn a_tooltip_without_a_hint_keeps_its_card_size() {
    let (plain, plain_text) = tip_card(TooltipSpec::new(LINK_TIP), &[LINK_TIP]);
    let (empty, empty_text) = tip_card(TooltipSpec::new(LINK_TIP).hint(""), &[LINK_TIP]);
    assert_eq!((empty.size(), empty_text[0]), (plain.size(), plain_text[0]), "an empty hint leaves the card as it is with none");
    let (hinted, runs) = tip_card(TooltipSpec::new(LINK_TIP).hint("Ctrl+Click"), &[LINK_TIP, "Ctrl+Click"]);
    assert!(hinted.height() > plain.height(), "a hint row makes the card taller: {hinted:?} over {plain:?}");
    assert!(hinted.height() > runs[0].height() + runs[1].height(), "the card holds both rows and a gap between them: {hinted:?} for {runs:?}");
    assert_eq!(runs[0].min.x - hinted.min.x, plain_text[0].min.x - plain.min.x, "the text starts where it does with no hint");
}

/// The card is as wide as the wider of the text and the hint, each wrapped at the width a text alone wraps at: a hint
/// that fits stays on one line under a short text, a longer one wraps at the cap, and under a text that fills the cap
/// a hint adds no width.
#[trial]
fn a_tooltip_with_a_hint_keeps_its_card_width() {
    // A text of several lines makes the card as wide as a card gets.
    let long = [LINK_HINT; 4].join(" ");
    let (cap, _) = tip_card(TooltipSpec::new(long.clone()), &[long.as_str()]);
    let (line, line_text) = tip_card(TooltipSpec::new(FOLLOW_HINT), &[FOLLOW_HINT]);
    assert!(line.width() < cap.width(), "the short hint fits a card on one line: {line:?} in {cap:?}");

    for text in ["#a", "Current Document"] {
        let (card, runs) = tip_card(TooltipSpec::new(text).hint(FOLLOW_HINT), &[text, FOLLOW_HINT]);
        assert!(runs[1].width() > runs[0].width(), "{text}: the hint is the wider row: {runs:?}");
        assert!(
            (runs[1].height() - line_text[0].height()).abs() < 0.5,
            "{text}: a hint that fits is on one line: {:?} against {line_text:?}",
            runs[1]
        );
        assert!(card.contains_rect(runs[1]), "{text}: the card is wide enough for its hint: {:?} in {card:?}", runs[1]);
        assert!(card.width() <= cap.width() + 0.5, "{text}: the card is no wider than the cap: {card:?} in {cap:?}");
    }

    let (wrapped, runs) = tip_card(TooltipSpec::new("#a").hint(long.clone()), &["#a", long.as_str()]);
    assert!(wrapped.width() <= cap.width() + 0.5, "a long hint wraps at the cap: {wrapped:?} in {cap:?}");
    assert!(wrapped.contains_rect(runs[1]) && runs[1].height() > runs[0].height(), "the long hint wraps inside the card: {runs:?} in {wrapped:?}");

    let (hinted, _) = tip_card(TooltipSpec::new(long.clone()).hint(LINK_HINT), &[long.as_str(), LINK_HINT]);
    assert!(hinted.width() <= cap.width() + 0.5, "a long text's card is no wider with a hint: {hinted:?} and {cap:?}");
}

/// The hint row belongs to the tooltip's text: a disabled mark shows its disabled text alone, and the reason a field
/// refuses its text shows without the hint of the field's tooltip.
#[trial]
fn the_disabled_text_and_a_validity_message_show_no_hint_row() {
    const REASON: &str = "Select a link to follow it";
    let spec = TooltipSpec::new(LINK_TIP).disabled_text(REASON).hint(FOLLOW_HINT);
    let shows = |fixture: &Fixture, text: &str| fixture.texts().iter().any(|run| run.text == text);
    let (enabled, _) = resting_tip(spec.clone(), true, |_| {});
    assert!(shows(&enabled, LINK_TIP) && shows(&enabled, FOLLOW_HINT), "the enabled mark shows its text and its hint");
    let (disabled, _) = resting_tip(spec, false, |_| {});
    assert!(shows(&disabled, REASON), "the disabled mark shows its disabled text");
    assert!(!shows(&disabled, FOLLOW_HINT) && !shows(&disabled, LINK_TIP), "and neither the text nor its hint");

    const WRONG: &str = "Digits only";
    let text = RefCell::new(String::new());
    let mut fixture = Fixture::new(move |ui| {
        let mut text = text.borrow_mut();
        let check = |text: &String| if text.contains('x') { Validity::Error(Message::new(WRONG)) } else { Validity::Ok };
        TextField::new("Code", Bind::bound(&mut *text).check(check)).tooltip(TooltipSpec::new(LINK_TIP).hint(FOLLOW_HINT)).show(ui);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.advance(DELAY);
    fixture.settle();
    assert!(shows(&fixture, LINK_TIP) && shows(&fixture, FOLLOW_HINT), "the keyboard on the field shows its tooltip with the hint");
    fixture.type_text("x");
    fixture.advance(DELAY);
    fixture.settle();
    assert!(shows(&fixture, WRONG), "the message shows while the text is typed");
    assert!(!shows(&fixture, FOLLOW_HINT), "the message has no hint row");
}

/// The hint reads as text on the card in a theme whose muted ink is too faint there, and keeps the muted ink where
/// that reads.
#[trial]
fn a_hint_keeps_text_contrast_on_the_card() {
    for (alpha, reads) in [(0x40, false), (0xe0, true)] {
        let mut theme = craft_theme::builtins().iter().find(|theme| theme.id.as_str() == "craft.graphite").expect("a built-in theme").clone();
        theme.id = craft_theme::ThemeId::parse("test.translucent-muted").expect("a theme id");
        theme.pins.dark.colors.insert(craft_theme::ColorToken::TextMuted, craft_theme::Rgba::WHITE.with_alpha(alpha));
        let colors = Rc::new(Cell::new(None));
        let held = Rc::clone(&colors);
        let at = Rc::new(Cell::new(Rect::NOTHING));
        let seen = Rc::clone(&at);
        let mut fixture = Fixture::new(move |ui| {
            let color = craft_ui::runtime::env::Env::of(ui).tokens.tokens().color;
            held.set(Some((color.text.muted, color.surface.panel)));
            seen.set(Mark { common: Common::new() }.tooltip(TooltipSpec::new(LINK_TIP).hint(FOLLOW_HINT)).show(ui).rect);
        });
        let root = craft_ui::runtime::env::RootEnv::new().library_theme(std::sync::Arc::new(theme));
        fixture.root(root).theme(craft_theme::Mode::Dark, craft_theme::Contrast::Standard).settle();
        fixture.frame(vec![moved(at.get().center())]);
        fixture.advance(DELAY);
        fixture.settle();
        let (muted, card) = colors.get().expect("the mark is shown");
        assert_eq!(muted.a(), alpha, "the theme keeps its pinned muted ink");
        let ink = fixture
            .frame_shapes()
            .iter()
            .find_map(|shape| match shape {
                egui::Shape::Text(text) if text.galley.text() == FOLLOW_HINT => {
                    text.galley.rows.iter().flat_map(|row| &row.row.visuals.mesh.vertices).map(|vertex| vertex.color).find(|color| color.a() > 0)
                }
                _ => None,
            })
            .expect("the hint is painted");
        let ink = craft_theme::Rgba::from(ink);
        let ratio = craft_theme::contrast_ratio(craft_theme::over(ink, card), card);
        let least = craft_theme::text_contrast_min(craft_theme::Contrast::Standard);
        assert!(ratio >= least, "alpha {alpha:#x}: the hint reads on the card: {ratio} of {least}");
        assert_eq!(ink == muted, reads, "alpha {alpha:#x}: the hint keeps the muted ink only where it reads: {ink:?} for {muted:?}");
    }
}
