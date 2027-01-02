//! At high contrast a button shows its bounds: one whose fill does not stand out from the panel has an edge.

use craft_behavior::{IconId, Mixed};
use craft_theme::variant::{Emphasis, Tone};
use craft_theme::{
    ColorToken, Contrast, CustomVariant, Mode, Rgba, States, ThemeId, Tokens, Variant, VariantLook, builtins, contrast_ratio, non_text_contrast_min,
    over,
};
use craft_ui::buttons::{ActiveLook, Arrangement, Button, ControlPlace, IconButton, SplitButton, SwitchMeaning, SwitchTones, ToggleButton};
use craft_ui::contract::{Bind, Entry, PopupKind, Props as _, Show as _};
use craft_ui::runtime::env::{Env, RootEnv};
use craft_ui::style::{StyleCx, SurfaceKind};
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, trial};
use egui::epaint::RectShape;
use egui::{CornerRadius, Rect, Shape, Ui};
use std::sync::Arc;

const NAME: &str = "Export";
const FILLED: Variant = Variant::look(Emphasis::Filled, Tone::Neutral);

fn fixture(mode: Mode, contrast: Contrast, show: impl FnMut(&mut Ui) + 'static) -> Fixture {
    let mut fixture = Fixture::new(show);
    fixture.theme(mode, contrast).settle();
    fixture
}

fn button(variant: Variant, enabled: bool, mode: Mode, contrast: Contrast) -> Fixture {
    fixture(mode, contrast, move |ui| {
        let _ = Button::new(NAME).variant(variant).enabled(enabled).show(ui);
    })
}

/// The rectangles of the latest frame on the control named `NAME`, in paint order, and the control's bounds.
fn rects(fixture: &mut Fixture) -> (Vec<RectShape>, Rect) {
    let bounds = fixture.by_label(NAME).expect("the control shows").rect;
    let shapes = fixture.frame_shapes();
    let rects = shapes.into_iter().filter_map(|shape| match shape {
        Shape::Rect(rect) if bounds.expand(1.0).contains_rect(rect.rect) => Some(rect),
        _ => None,
    });
    (rects.collect(), bounds)
}

/// Where among `rects` the edge around `bounds` is: a line that is not clear and goes around the control.
fn edge(rects: &[RectShape], bounds: Rect) -> Option<usize> {
    let around = |rect: &RectShape| (rect.rect.size() - bounds.size()).length() < 2.0;
    rects.iter().position(|rect| rect.stroke.width > 0.0 && rect.stroke.color.a() > 0 && around(rect))
}

/// Whether `color` shows on every ground a button stands on.
fn shows(fixture: &Fixture, color: Rgba) -> bool {
    let surface = Env::of_root(fixture.ctx()).tokens.color.surface;
    [surface.panel, surface.raised].into_iter().all(|ground| contrast_ratio(color, ground) >= non_text_contrast_min(Contrast::High))
}

/// In Pro Medium Gray, whose panel is close to all three fills. On ArtCraft's darker panel the danger fill stands out by
/// itself.
#[trial]
fn a_button_whose_fill_is_close_to_the_panel_has_an_edge() {
    let gray = ThemeId::parse("craft.pro-medium-gray").expect("a theme id");
    for variant in [Variant::PRIMARY, Variant::DANGER, FILLED] {
        let mut high = button(variant, true, Mode::Dark, Contrast::High);
        high.theme_id(gray.clone()).settle();
        let (rects_on, bounds) = rects(&mut high);
        let at = edge(&rects_on, bounds).unwrap_or_else(|| panic!("{variant:?}: an edge: {rects_on:?}"));
        assert!(shows(&high, Rgba::from(rects_on[at].stroke.color)), "{variant:?}: {:?}", rects_on[at]);

        // Disabled it has the broken outline alone, and at standard contrast the variant's own look.
        for (enabled, contrast) in [(false, Contrast::High), (true, Contrast::Standard)] {
            let mut plain = button(variant, enabled, Mode::Dark, contrast);
            plain.theme_id(gray.clone()).settle();
            let (rects, bounds) = rects(&mut plain);
            assert_eq!(edge(&rects, bounds), None, "{variant:?} enabled {enabled} at {contrast:?}");
        }
    }
}

/// The added edge shows in a theme whose own button edge is too faint on its panel.
#[trial]
fn the_edge_shows_in_a_theme_with_faint_button_edges() {
    for variant in [Variant::PRIMARY, FILLED] {
        let mut faint = Fixture::new(move |ui| {
            let _ = Button::new(NAME).variant(variant).show(ui);
        });
        faint.theme_id(ThemeId::parse("craft.vectorcraft-modern").expect("a theme id")).theme(Mode::Dark, Contrast::High).settle();
        assert!(!shows(&faint, Env::of_root(faint.ctx()).tokens.color.line.button_edge), "the theme's own edge is faint");
        let (rects, bounds) = rects(&mut faint);
        let at = edge(&rects, bounds).unwrap_or_else(|| panic!("{variant:?}: an edge: {rects:?}"));
        assert!(shows(&faint, Rgba::from(rects[at].stroke.color)), "{variant:?}: {:?}", rects[at]);
    }
}

/// A theme's translucent button edge is judged by the color it makes on the panel.
#[trial]
fn the_edge_shows_in_a_theme_with_translucent_button_edges() {
    let mut theme = builtins().iter().find(|theme| theme.id.as_str() == "craft.vectorcraft-modern").expect("a built-in theme").clone();
    theme.id = ThemeId::parse("test.translucent-edge").expect("a theme id");
    let edge_color = Rgba([255, 255, 255, 0x40]);
    theme.pins.dark.colors.insert(ColorToken::LineButtonEdge, edge_color);
    let mut own = Fixture::new(|ui| {
        let _ = Button::new(NAME).variant(Variant::PRIMARY).show(ui);
    });
    own.root(RootEnv::new().library_theme(Arc::new(theme))).theme(Mode::Dark, Contrast::High).settle();
    let color = Env::of_root(own.ctx()).tokens.color;
    assert_eq!(color.line.button_edge, edge_color, "the theme's own edge is translucent");
    let (rects, bounds) = rects(&mut own);
    let at = edge(&rects, bounds).unwrap_or_else(|| panic!("an edge: {rects:?}"));
    let line = Rgba::from(rects[at].stroke.color);
    for ground in [color.surface.panel, color.surface.raised] {
        let ratio = contrast_ratio(over(line, ground), ground);
        assert!(ratio >= non_text_contrast_min(Contrast::High), "{line:?} on {ground:?}: {ratio}");
    }
}

/// A look with white at `alpha` for its fill, and no edge.
fn white_look(tokens: &Tokens, alpha: u8) -> VariantLook {
    let (fill, text) = (Rgba([255, 255, 255, alpha]), tokens.color.text.normal);
    VariantLook::new(States::new(fill, fill, fill, fill), States::new(text, text, text, tokens.color.text.disabled))
}

/// Whether white at `alpha` shows on every ground a button stands on, as the color it makes there.
fn white_shows(fixture: &Fixture, alpha: u8) -> bool {
    let surface = Env::of_root(fixture.ctx()).tokens.color.surface;
    let ratio = |ground| contrast_ratio(over(Rgba([255, 255, 255, alpha]), ground), ground);
    [surface.panel, surface.raised].into_iter().all(|ground| ratio(ground) >= non_text_contrast_min(Contrast::High))
}

/// A translucent fill is judged by the color it makes on the panel: a faint one gets an edge on every kind of button, and
/// one that stands out gets none.
#[trial]
fn a_translucent_fill_that_does_not_show_on_the_panel_has_an_edge() {
    const FAINT: u8 = 40;
    const STRONG: u8 = 220;
    fn looks<K: 'static>() -> [(u8, Variant); 2] {
        [
            (FAINT, Variant::Custom(CustomVariant::new::<K>("test.faint", |tokens| white_look(tokens, FAINT)))),
            (STRONG, Variant::Custom(CustomVariant::new::<K>("test.strong", |tokens| white_look(tokens, STRONG)))),
        ]
    }
    /// A kind of button: its name, the two looks for it, and how it shows in one of them.
    type Kind = (&'static str, [(u8, Variant); 2], fn(&mut Ui, Variant));
    let kinds: [Kind; 4] = [
        ("push", looks::<craft_ui::buttons::button::ButtonStyleKey>(), |ui, variant| drop(Button::new(NAME).variant(variant).show(ui))),
        ("toggle", looks::<craft_ui::buttons::toggle_button::ToggleButtonStyleKey>(), |ui, variant| {
            drop(ToggleButton::new(NAME, Bind::given(false)).variant(variant).show(ui));
        }),
        ("icon", looks::<craft_ui::buttons::icon_button::IconButtonStyleKey>(), |ui, variant| {
            drop(IconButton::new(IconId::new("copy")).label(NAME).variant(variant).show(ui));
        }),
        ("split", looks::<craft_ui::buttons::split_button::SplitButtonStyleKey<u8>>(), |ui, variant| {
            let entries = [Entry::new(0_u8, "PNG"), Entry::new(1_u8, "SVG")];
            drop(SplitButton::new(NAME, &entries).variant(variant).show(ui));
        }),
    ];
    for (kind, looks, show) in kinds {
        for (alpha, variant) in looks {
            let mut shown = fixture(Mode::Dark, Contrast::High, move |ui| show(ui, variant));
            assert_eq!(white_shows(&shown, alpha), alpha == STRONG, "white at {alpha} on the panel");
            let (rects, bounds) = rects(&mut shown);
            let at = edge(&rects, bounds);
            assert_eq!(at.is_some(), alpha == FAINT, "{kind}, white at {alpha}: {rects:?}");
            assert!(at.is_none_or(|at| shows(&shown, Rgba::from(rects[at].stroke.color))), "{kind}: {rects:?}");
        }
    }
}

/// A tint that does not show on the panel, and the overlay over it, lie inside an edge that does: in place of the edge
/// the variant has none of, or has too faint, and whatever the arrangement.
#[trial]
fn a_tint_close_to_the_panel_leaves_the_edge() {
    let tint = Rgba::rgb(84, 56, 42);
    for theme in ["craft.artcraft", "craft.vectorcraft-modern"] {
        for variant in [Variant::PRIMARY, Variant::SECONDARY, Variant::GHOST, FILLED] {
            for arrangement in [Arrangement::Inline, Arrangement::Stacked] {
                let who = format!("{theme} {variant:?} {arrangement:?}");
                let mut tinted = Fixture::new(move |ui| {
                    let _ = Button::new(NAME).variant(variant).arrangement(arrangement).tint(tint).show(ui);
                });
                tinted.theme_id(ThemeId::parse(theme).expect("a theme id")).theme(Mode::Dark, Contrast::High).settle();
                assert!(!shows(&tinted, tint), "{who}: the tint is close to the panel");
                let at = tinted.by_label(NAME).expect("the button shows").rect;
                for hovered in [false, true] {
                    if hovered {
                        tinted.frame(vec![moved(at.center())]).advance(1.0).settle();
                    }
                    let (rects, bounds) = rects(&mut tinted);
                    let edge = edge(&rects, bounds).unwrap_or_else(|| panic!("{who}: an edge: {rects:?}"));
                    let outline = &rects[edge];
                    assert!(shows(&tinted, Rgba::from(outline.stroke.color)), "{who}: {outline:?}");
                    let over_edge = &rects[edge + 1..];
                    assert_inside(over_edge, (outline.rect, outline.corner_radius), outline.stroke.width, &who);
                    let inside = outline.rect.shrink(outline.stroke.width).expand(0.01);
                    let mut fills = over_edge.iter().filter(|rect| rect.fill.a() > 0);
                    assert!(fills.all(|fill| inside.contains_rect(fill.rect)), "{who}: {over_edge:?} in {inside:?}");
                }
            }
        }
    }
}

/// A tint is judged by its own color: one that stands out fills the whole button, whose variant alone would get an edge.
#[trial]
fn a_tint_that_stands_out_fills_the_button() {
    let tint = Rgba::rgb(240, 220, 120);
    let mut tinted = fixture(Mode::Dark, Contrast::High, move |ui| {
        let _ = Button::new(NAME).variant(Variant::PRIMARY).tint(tint).show(ui);
    });
    assert!(shows(&tinted, tint), "the tint stands out from the panel");
    let (rects, bounds) = rects(&mut tinted);
    assert_eq!(edge(&rects, bounds), None, "{rects:?}");
    let face = rects.iter().find(|rect| Rgba::from(rect.fill) == tint).expect("the tint");
    assert_eq!(face.rect, bounds);
}

/// A tint close to the panel leaves the bevel that shows the button's bounds, and takes no line over it.
#[trial]
fn a_tint_close_to_the_panel_leaves_the_bevel() {
    let tint = Rgba::rgb(200, 200, 190);
    let mut tinted = Fixture::new(move |ui| {
        let _ = Button::new(NAME).tint(tint).show(ui);
    });
    tinted.theme_id(ThemeId::parse("craft.classic").expect("a theme id")).theme(Mode::Light, Contrast::High).settle();
    assert!(!shows(&tinted, tint), "the tint is close to the panel");
    let bevel = StyleCx::with_root(tinted.ctx(), |cx| cx.surface(SurfaceKind::Raised).edge).thickness(tinted.ctx().pixels_per_point());
    let (rects, bounds) = rects(&mut tinted);
    assert_eq!(edge(&rects, bounds), None, "{rects:?}");
    // The button's own face is the first rectangle; the tint is over it.
    assert_inside(&rects[1..], (bounds, rects[0].corner_radius), bevel, "Classic");
}

/// A button whose look has a translucent fill that stands out and no edge shows the on look's edge once it is on, and
/// none before.
#[trial]
fn a_translucent_button_shows_the_on_looks_edge_only_while_on() {
    const PALE: CustomVariant = CustomVariant::new::<craft_ui::buttons::button::ButtonStyleKey>("test.pale", |tokens| white_look(tokens, 220));
    for selected in [true, false] {
        let mut pale = Fixture::new(move |ui| {
            let _ = Button::new(NAME).variant(Variant::Custom(PALE)).popup(PopupKind::Menu).selected(selected).show(ui);
        });
        pale.theme_id(ThemeId::parse("craft.vectorcraft-modern").expect("a theme id")).theme(Mode::Dark, Contrast::High).settle();
        assert!(white_shows(&pale, 220), "the fill stands out");
        let (rects, bounds) = rects(&mut pale);
        assert_eq!(edge(&rects, bounds).is_some(), selected, "selected {selected}: {rects:?}");
    }
}

/// An icon-only ghost toggle that is on shows its bounds at high contrast, and has no edge at standard contrast.
#[trial]
fn an_icon_only_ghost_toggle_has_an_edge_at_high_contrast_alone() {
    for (contrast, shown) in [(Contrast::High, true), (Contrast::Standard, false)] {
        let mut on = fixture(Mode::Dark, contrast, |ui| {
            let toggle = ToggleButton::new(NAME, Bind::given(true)).icon(IconId::new("copy")).icon_only();
            let _ = toggle.variant(Variant::GHOST).active_look(ActiveLook::Solid).show(ui);
        });
        let (rects, bounds) = rects(&mut on);
        let at = edge(&rects, bounds);
        assert_eq!(at.is_some(), shown, "{contrast:?}: {rects:?}");
        assert!(at.is_none_or(|at| shows(&on, Rgba::from(rects[at].stroke.color))), "{contrast:?}: {rects:?}");
    }
}

/// A button whose fill stands out while off shows the on look's edge once it is on.
#[trial]
fn a_bare_button_that_is_on_shows_the_on_looks_edge() {
    let mut on = Fixture::new(|ui| {
        let _ = Button::new(NAME).variant(Variant::DANGER).popup(PopupKind::Menu).selected(true).show(ui);
    });
    on.theme_id(ThemeId::parse("craft.vectorcraft-modern").expect("a theme id")).theme(Mode::Dark, Contrast::High).settle();
    let (rects, bounds) = rects(&mut on);
    let at = edge(&rects, bounds).unwrap_or_else(|| panic!("an edge: {rects:?}"));
    assert!(shows(&on, Rgba::from(rects[at].stroke.color)), "{:?}", rects[at]);
}

/// A side menu's row has no fill at rest and stands on the menu's surface, so it gets no edge, whatever its variant.
#[trial]
fn a_side_menus_row_has_no_edge() {
    let show: [fn(&mut Ui, Variant); 2] = [
        |ui, variant| drop(Button::new(NAME).variant(variant).show(ui)),
        |ui, variant| drop(IconButton::new(IconId::new("copy")).label(NAME).variant(variant).show(ui)),
    ];
    for (kind, variant) in [(0, Variant::PRIMARY), (0, FILLED), (1, FILLED)] {
        let mut row = Fixture::new(move |ui| show[kind](ui, variant));
        row.root_value(ControlPlace::SideMenu);
        row.theme(Mode::Dark, Contrast::High).settle();
        let (rects, bounds) = rects(&mut row);
        assert_eq!(edge(&rects, bounds), None, "{variant:?}");
    }
}

/// A fill that stands out from the panel by itself gets no edge.
#[trial]
fn a_button_that_stands_out_keeps_its_bare_fill() {
    let mut light = button(Variant::PRIMARY, true, Mode::Light, Contrast::High);
    let (rects, bounds) = rects(&mut light);
    let fill = Rgba::from(rects.first().expect("a fill").fill);
    assert!(shows(&light, fill), "{fill:?} stands out from the panel");
    assert_eq!(edge(&rects, bounds), None);
}

/// A toggle that is on under a filled look has the edge, its on fill being as close to the panel as a button's.
#[trial]
fn a_toggle_that_is_on_keeps_its_bounds() {
    for look in [ActiveLook::Solid, ActiveLook::Pressed] {
        let mut on = fixture(Mode::Dark, Contrast::High, move |ui| {
            let _ = ToggleButton::new(NAME, Bind::given(true)).active_look(look).show(ui);
        });
        let (rects, bounds) = rects(&mut on);
        let at = edge(&rects, bounds).unwrap_or_else(|| panic!("{look:?}: an edge: {rects:?}"));
        assert!(shows(&on, Rgba::from(rects[at].stroke.color)), "{look:?}: {:?}", rects[at]);
    }
}

/// The hover fill of a split button's part lies inside the button's edge.
#[trial]
fn a_split_buttons_hovered_part_leaves_the_edge() {
    for arrangement in [Arrangement::Inline, Arrangement::Stacked] {
        let entries = [Entry::new(0_u8, "PNG"), Entry::new(1_u8, "SVG")];
        let mut split = fixture(Mode::Dark, Contrast::High, move |ui| {
            let _ = SplitButton::new(NAME, &entries).variant(Variant::PRIMARY).arrangement(arrangement).show(ui);
        });
        let at = split.by_label(NAME).expect("the button shows").rect;
        split.frame(vec![moved(at.left_top() + egui::vec2(6.0, 6.0))]).advance(1.0).settle();
        let (rects, bounds) = rects(&mut split);
        let edge = edge(&rects, bounds).unwrap_or_else(|| panic!("{arrangement:?}: an edge: {rects:?}"));
        let outline = &rects[edge];
        assert_inside(&rects[edge + 1..], (outline.rect, outline.corner_radius), outline.stroke.width, &format!("{arrangement:?}"));
    }
}

/// The added edge does not become the line between a split button's parts: that line stays in the text's color on a
/// solid fill, and hidden at rest on a filled neutral button, as it is without the edge.
#[trial]
fn a_split_buttons_divider_is_not_the_added_edge() {
    for (variant, shown) in [(Variant::DANGER, true), (FILLED, false)] {
        let entries = [Entry::new(0_u8, "PNG"), Entry::new(1_u8, "SVG")];
        let mut split = fixture(Mode::Dark, Contrast::High, move |ui| {
            let _ = SplitButton::new(NAME, &entries).variant(variant).show(ui);
        });
        let bounds = split.by_label(NAME).expect("the button shows").rect;
        let lines: Vec<_> = split
            .frame_shapes()
            .into_iter()
            .filter_map(|shape| match shape {
                Shape::LineSegment { points: [from, to], stroke }
                    if from.x == to.x && (to.y - from.y).abs() > bounds.height() / 2.0 && bounds.contains(from) && stroke.color.a() > 0 =>
                {
                    Some(stroke.color)
                }
                _ => None,
            })
            .collect();
        let ink = StyleCx::with_root(split.ctx(), |cx| cx.with_variant(variant).variant_look().text.off.rest);
        assert_eq!(lines, if shown { vec![ink.egui()] } else { vec![] }, "{variant:?}");
    }
}

/// Asserts that the opaque fills of `parts`, at least one, lie inside an edge `depth` points deep around the rectangle
/// and corners `outer`, and that a fill in a corner of the edge follows its inner curve to within a point.
#[track_caller]
fn assert_inside(parts: &[RectShape], (outer, corners): (Rect, CornerRadius), depth: f32, who: &str) {
    let inside = outer.shrink(depth);
    let fills: Vec<_> = parts.iter().filter(|rect| rect.fill.a() == u8::MAX).collect();
    assert!(!fills.is_empty(), "{who}: the hovered part has a fill");
    assert!(fills.iter().all(|fill| inside.expand(0.01).contains_rect(fill.rect)), "{who}: {fills:?} in {inside:?}");
    let mut in_corners = 0;
    for fill in fills {
        let (rect, own) = (fill.rect, fill.corner_radius);
        for (at, corner, own, whole) in [
            (rect.left_top(), inside.left_top(), own.nw, corners.nw),
            (rect.right_top(), inside.right_top(), own.ne, corners.ne),
            (rect.left_bottom(), inside.left_bottom(), own.sw, corners.sw),
            (rect.right_bottom(), inside.right_bottom(), own.se, corners.se),
        ] {
            if at.distance(corner) < 0.5 {
                in_corners += 1;
                let inner = (f32::from(whole) - depth).max(0.0);
                assert!((inner - 0.02..=inner + 1.0).contains(&f32::from(own)), "{who}: radius {own} beside an inner curve of {inner}: {fill:?}");
            }
        }
    }
    assert!(in_corners > 0, "{who}: a fill reaches a corner of {inside:?}");
}

/// A bevel shows a button's bounds, so no line covers it: not on a plain button, one that opens a popup or a toggle
/// with a mixed value.
#[trial]
fn a_bevelled_button_keeps_its_bevel() {
    type Show = fn(&mut Ui);
    let kinds: [(&str, Show); 3] = [
        ("plain", |ui| drop(Button::new(NAME).variant(Variant::PRIMARY).show(ui))),
        ("popup", |ui| drop(Button::new(NAME).variant(Variant::PRIMARY).popup(PopupKind::Menu).show(ui))),
        ("mixed", |ui| drop(ToggleButton::new(NAME, Bind::given(Mixed::<bool>::Mixed)).meaning(SwitchMeaning::Record).show(ui))),
    ];
    for (kind, show) in kinds {
        let mut button = Fixture::new(show);
        button.root_value(SwitchTones::Status);
        button.theme_id(ThemeId::parse("craft.classic").expect("a theme id")).theme(Mode::Light, Contrast::High).settle();
        let (rects, bounds) = rects(&mut button);
        assert_eq!(edge(&rects, bounds), None, "{kind}");
    }
}

/// An outline toggle that is on keeps its pressed bevel too: the line in place of its outer ring stays in its fill's
/// color.
#[trial]
fn a_bevelled_toggle_that_is_on_has_no_line_over_its_bevel() {
    let mut on = Fixture::new(|ui| {
        let _ = ToggleButton::new(NAME, Bind::given(true)).active_look(ActiveLook::Pressed).show(ui);
    });
    on.theme_id(ThemeId::parse("craft.classic").expect("a theme id")).theme(Mode::Light, Contrast::High).settle();
    let (rects, _) = rects(&mut on);
    let fill = Env::of_root(on.ctx()).tokens.color.state.pressed;
    assert!(!shows(&on, fill), "the fill is close to the panel");
    let lines: Vec<_> = rects.iter().filter(|rect| rect.stroke.width > 0.0 && rect.stroke.color.a() > 0).collect();
    assert!(lines.iter().all(|line| Rgba::from(line.stroke.color) == fill), "{lines:?}");
}

/// An icon-only toggle is flat, with no bevel at any time, so while it is on the added edge shows its bounds.
#[trial]
fn a_flat_toggle_that_is_on_has_an_edge_in_a_bevel_theme() {
    let mut on = Fixture::new(|ui| {
        let _ = ToggleButton::new(NAME, Bind::given(true)).icon(IconId::new("copy")).icon_only().active_look(ActiveLook::Pressed).show(ui);
    });
    on.theme_id(ThemeId::parse("craft.classic").expect("a theme id")).theme(Mode::Light, Contrast::High).settle();
    let (rects, bounds) = rects(&mut on);
    let at = edge(&rects, bounds).unwrap_or_else(|| panic!("an edge: {rects:?}"));
    assert!(shows(&on, Rgba::from(rects[at].stroke.color)), "{:?}", rects[at]);
}

/// A bevel is deeper than a line: the hover fill lies inside the face it frames.
#[trial]
fn a_bevelled_split_buttons_hovered_part_leaves_the_bevel() {
    let entries = [Entry::new(0_u8, "PNG"), Entry::new(1_u8, "SVG")];
    let mut split = Fixture::new(move |ui| {
        let _ = SplitButton::new(NAME, &entries).variant(Variant::PRIMARY).show(ui);
    });
    split.theme_id(ThemeId::parse("craft.classic").expect("a theme id")).theme(Mode::Light, Contrast::High).settle();
    let bounds = split.by_label(NAME).expect("the button shows").rect;
    let raised = StyleCx::with_root(split.ctx(), |cx| cx.surface(SurfaceKind::Raised).edge);
    let bevel = raised.thickness(split.ctx().pixels_per_point());
    assert!(bevel > Env::of_root(split.ctx()).tokens.stroke.thin, "the bevel is deeper than a line");
    split.frame(vec![moved(bounds.left_top() + egui::vec2(6.0, 6.0))]).advance(1.0).settle();
    let (rects, bounds) = rects(&mut split);
    // The button's own face is the first rectangle; the parts' fills are over it.
    assert_inside(&rects[1..], (bounds, rects[0].corner_radius), bevel, "Classic");
}
