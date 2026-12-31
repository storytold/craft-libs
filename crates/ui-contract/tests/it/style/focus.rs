//! A focus mark a component draws in its own paint comes back where an adjustment hides it, and stays as the app made it where
//! it shows.

use craft_ui::contract::{Common, Component, Cx, Props as _, Role, style_of};
use craft_ui::style::{Adjust, ComponentStyle, Flags, FocusLook, FocusMark as _, Metrics, State, StateMix, StateSet, Stateful, StyleColor, StyleCx};
use craft_ui::testing::{Frames, trial};
use egui::{Color32, Response, Stroke};

/// A component that draws its focus rings itself, which no field hands to the pipeline, and shows the focus in a colour.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct RingsStyle {
    pub first: FocusLook,
    pub second: Option<FocusLook>,
    #[style(focus)]
    pub ink: Stateful<StyleColor>,
    #[style(metrics)]
    pub metrics: Metrics,
}

/// A style that names its ring by another name.
type Ring = FocusLook;

/// A component whose ring the pipeline draws.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct NamedRingStyle {
    #[style(focus)]
    pub focus: Ring,
    #[style(metrics)]
    pub metrics: Metrics,
}

#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
struct Rings {
    #[common]
    common: Common,
}

const DRAWN: FocusLook = FocusLook::new(Stroke { width: 2.0, color: Color32::RED }, 1.0);
/// The ink at rest, with the focus, and the app's.
const REST: StyleColor = StyleColor(Color32::GRAY);
const FOCUS: StyleColor = StyleColor(Color32::RED);
const OWN: StyleColor = StyleColor(Color32::BLUE);
const THIRD: StyleColor = StyleColor(Color32::GREEN);
const APP: FocusLook = FocusLook::new(Stroke { width: 1.0, color: Color32::BLUE }, 3.0);

impl Component for Rings {
    const ROLE: Role = Role::GROUP;
    type Style = RingsStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: RingsStyleKey) -> RingsStyle {
        RingsStyle { first: DRAWN, second: Some(DRAWN), ink: Stateful::new(REST).when(Flags::FOCUSED, FOCUS), metrics: Metrics::new() }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

#[trial]
fn a_ring_a_component_draws_itself_comes_back_where_an_adjustment_hides_it() {
    static REMOVED: Adjust<RingsStyle> = Adjust::new("test.focus.removed", |style, _| (style.first.stroke, style.second) = (Stroke::NONE, None));
    static HIDDEN: Adjust<RingsStyle> = Adjust::new("test.focus.hidden", |style, _| {
        style.first.stroke.width = 0.1;
        style.second = Some(FocusLook::new(Stroke::new(2.0, Color32::TRANSPARENT), 0.0));
    });
    static RESTYLED: Adjust<RingsStyle> = Adjust::new("test.focus.restyled", |style, _| (style.first, style.second) = (APP, Some(APP)));
    let mut frames = Frames::new();
    frames.frame(vec![], |_| {});
    StyleCx::with_root(&frames.ctx, |cx| {
        for (name, adjust, ring) in [("removed", &REMOVED, DRAWN), ("hidden", &HIDDEN, DRAWN), ("restyled", &RESTYLED, APP)] {
            let style = style_of(cx, &Rings { common: Common::new() }.adjust(adjust));
            assert_eq!((style.first, style.second), (ring, Some(ring)), "{name}");
        }
    });
}

#[trial]
fn a_colour_by_state_tells_the_focus_after_every_adjustment() {
    static PLAIN: Adjust<RingsStyle> = Adjust::new("test.focus.plain", |style, _| style.ink = Stateful::new(OWN));
    static SAME: Adjust<RingsStyle> = Adjust::new("test.focus.same", |style, _| style.ink = Stateful::new(FOCUS));
    static OTHER: Adjust<RingsStyle> = Adjust::new("test.focus.other", |style, _| style.ink = Stateful::new(REST).when(Flags::SELECTED, FOCUS));
    static MOVED: Adjust<RingsStyle> = Adjust::new("test.focus.moved", |style, _| style.ink = Stateful::new(REST).when(Flags::FOCUS_VISIBLE, OWN));
    let mut frames = Frames::new();
    frames.frame(vec![], |_| {});
    StyleCx::with_root(&frames.ctx, |cx| {
        for (name, adjust, rest, focused) in
            [("plain", &PLAIN, OWN, FOCUS), ("same", &SAME, FOCUS, REST), ("other", &OTHER, REST, FOCUS), ("moved", &MOVED, REST, OWN)]
        {
            let ink = style_of(cx, &Rings { common: Common::new() }.adjust(adjust)).ink.clone();
            let at = |flags| StateSet::new(State::Rest, flags, StateMix::REST).resolve(&ink);
            assert_eq!((at(Flags::empty()), at(Flags::FOCUSED | Flags::FOCUS_VISIBLE)), (rest, focused), "{name}");
        }
    });
}

/// Every look of up to three entries an app can give a colour by state. A look that tells the focus stays. In any other the
/// focus shows in the old focus colour, or in the old resting colour where the app's look rests in that one, and nothing else
/// changes: neither the look without the focus nor what the app puts before a focus colour of its own.
#[trial]
fn a_focus_colour_that_comes_back_changes_nothing_else() {
    const KEYS: Flags = Flags::FOCUSED.union(Flags::FOCUS_VISIBLE);
    let masks = [Flags::empty(), Flags::SELECTED, Flags::OPEN, Flags::SELECTED | Flags::FOCUSED, Flags::FOCUSED, Flags::FOCUS_VISIBLE, KEYS];
    let entries: Vec<(Flags, StyleColor)> = masks.iter().flat_map(|&mask| [REST, FOCUS, OWN].map(|color| (mask, color))).collect();
    let mut looks: Vec<Stateful<StyleColor>> = [REST, FOCUS, OWN].map(Stateful::new).to_vec();
    let mut from = 0;
    for _ in 0..3 {
        let longer: Vec<_> = looks[from..].iter().flat_map(|look| entries.iter().map(|&(mask, color)| look.clone().when(mask, color))).collect();
        from = looks.len();
        looks.extend(longer);
    }
    let was = Stateful::new(REST).when(Flags::SELECTED, THIRD).when(Flags::FOCUSED, FOCUS);
    let at = |ink: &Stateful<StyleColor>, flags| StateSet::new(State::Rest, flags, StateMix::REST).resolve(ink);
    for app in looks {
        let mut ink = app.clone();
        ink.restore(&was);
        let rest = at(&app, Flags::empty());
        if at(&app, KEYS) != rest {
            assert_eq!(ink, app);
            continue;
        }
        let mark = if rest == FOCUS { REST } else { FOCUS };
        for beside in [Flags::empty(), Flags::SELECTED, Flags::OPEN, Flags::SELECTED | Flags::OPEN] {
            let first = app.when.iter().find(|(mask, _)| !mask.0.is_empty() && (beside | KEYS).contains(mask.0));
            let kept = first.filter(|(mask, _)| !KEYS.contains(mask.0)).map_or(mark, |(_, color)| *color);
            let shown = [beside, beside | Flags::FOCUSED, beside | KEYS].map(|flags| at(&ink, flags));
            assert_eq!(shown, [at(&app, beside), at(&app, beside | Flags::FOCUSED), kept], "{app:?} beside {beside:?}");
        }
    }
}

#[trial]
fn a_ring_named_by_an_alias_goes_to_the_pipeline() {
    let style = NamedRingStyle { focus: DRAWN, metrics: Metrics::new() };
    assert_eq!(style.focus(), Some(&DRAWN));
}
