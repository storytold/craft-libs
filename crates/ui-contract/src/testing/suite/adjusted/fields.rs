//! The open fields of the styles a story uses, and the change the check makes to one of them.

use crate::style::{
    Adjust, AnyAdjust, ComponentStyle, FocusLook, HandleLook, IconLook, Insets, LetterCase, MarkerLook, Metrics, ResetMarkLook, ResizeLineLook,
    RuleLook, RuleWidth, ScrollBarLook, ScrollFadeLook, StyleColor, StyleCx, SurfaceLook, SurfaceStyle, TextLook, TextWeight, TrackLook, TypeRole,
};
use craft_theme::{Stateful, TypeTokens};
use egui::{Color32, CornerRadius, Vec2};
use std::any::{Any, TypeId};
use std::cell::{Cell, RefCell};

/// A member of an open field that the check knows how to change.
pub(super) enum Leaf<'a> {
    /// A length or another number.
    Size(&'a mut f32),
    /// The padding along one edge.
    Edge(&'a mut f32),
    /// The type role of a text.
    Role(&'a mut TypeRole),
    /// The letter case, the weight and the factor on the size of a text.
    Setting(&'a mut TextLook),
    /// Corners.
    Corners(&'a mut CornerRadius),
    /// A colour in every state.
    Ink(&'a mut dyn FnMut(Color32)),
    /// A switch.
    Switch(&'a mut bool),
}

/// What a [`Leaf`] is, which decides the changes the check makes to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Kind {
    Size,
    Edge,
    Role,
    Setting,
    Corners,
    Ink,
    Switch,
}

impl Leaf<'_> {
    fn kind(&self) -> Kind {
        match self {
            Leaf::Size(_) => Kind::Size,
            Leaf::Edge(_) => Kind::Edge,
            Leaf::Role(_) => Kind::Role,
            Leaf::Setting(_) => Kind::Setting,
            Leaf::Corners(_) => Kind::Corners,
            Leaf::Ink(_) => Kind::Ink,
            Leaf::Switch(_) => Kind::Switch,
        }
    }
}

type Visit<'v> = dyn FnMut(&'static str, Leaf<'_>) + 'v;

/// The type of a field, or of a member of one, whose own members the check knows.
trait Members: Any {
    /// Calls `visit` with each member by name.
    fn members(&mut self, visit: &mut Visit<'_>);
}

impl Members for f32 {
    fn members(&mut self, visit: &mut Visit<'_>) {
        visit("", Leaf::Size(self));
    }
}

impl Members for bool {
    fn members(&mut self, visit: &mut Visit<'_>) {
        visit("", Leaf::Switch(self));
    }
}

impl Members for TypeRole {
    fn members(&mut self, visit: &mut Visit<'_>) {
        visit("", Leaf::Role(self));
    }
}

impl Members for CornerRadius {
    fn members(&mut self, visit: &mut Visit<'_>) {
        visit("", Leaf::Corners(self));
    }
}

impl Members for Vec2 {
    fn members(&mut self, visit: &mut Visit<'_>) {
        visit("x", Leaf::Size(&mut self.x));
        visit("y", Leaf::Size(&mut self.y));
    }
}

impl Members for StyleColor {
    fn members(&mut self, visit: &mut Visit<'_>) {
        visit("", Leaf::Ink(&mut |ink| self.0 = ink));
    }
}

/// Every state's value of `look`.
fn each_state<T>(look: &mut Stateful<T>, mut change: impl FnMut(&mut T)) {
    for states in std::iter::once(&mut look.off).chain(&mut look.on) {
        [&mut states.rest, &mut states.hover, &mut states.pressed, &mut states.disabled].into_iter().for_each(&mut change);
    }
    look.when.iter_mut().for_each(|(_, value)| change(value));
}

impl Members for Stateful<StyleColor> {
    fn members(&mut self, visit: &mut Visit<'_>) {
        visit("", Leaf::Ink(&mut |ink| each_state(self, |color| color.0 = ink)));
    }
}

impl Members for Insets {
    fn members(&mut self, visit: &mut Visit<'_>) {
        visit("start", Leaf::Edge(&mut self.start));
        visit("end", Leaf::Edge(&mut self.end));
        visit("top", Leaf::Edge(&mut self.top));
        visit("bottom", Leaf::Edge(&mut self.bottom));
    }
}

/// None: a focus ring lies outside its component on purpose, and shows only with keyboard focus. [`wipe`] takes it away.
impl Members for FocusLook {
    fn members(&mut self, _: &mut Visit<'_>) {}
}

impl Members for Metrics {
    fn members(&mut self, visit: &mut Visit<'_>) {
        visit("padding.start", Leaf::Edge(&mut self.padding.start));
        visit("padding.end", Leaf::Edge(&mut self.padding.end));
        visit("padding.top", Leaf::Edge(&mut self.padding.top));
        visit("padding.bottom", Leaf::Edge(&mut self.padding.bottom));
        visit("min_size.x", Leaf::Size(&mut self.min_size.x));
        visit("min_size.y", Leaf::Size(&mut self.min_size.y));
        visit("gap", Leaf::Size(&mut self.gap));
        visit("ideal_width", Leaf::Size(&mut self.ideal_width));
    }
}

impl Members for TextLook {
    fn members(&mut self, visit: &mut Visit<'_>) {
        visit("role", Leaf::Role(&mut self.role));
        visit("setting", Leaf::Setting(self));
        visit("color", Leaf::Ink(&mut |ink| each_state(&mut self.color, |color| color.0 = ink)));
    }
}

impl Members for IconLook {
    fn members(&mut self, visit: &mut Visit<'_>) {
        visit("side", Leaf::Size(&mut self.side));
        visit("color", Leaf::Ink(&mut |ink| each_state(&mut self.color, |color| color.0 = ink)));
    }
}

impl Members for SurfaceLook {
    fn members(&mut self, visit: &mut Visit<'_>) {
        visit("fill", Leaf::Ink(&mut |ink| each_state(&mut self.fill, |color| color.0 = ink)));
        if self.border.is_some() {
            visit("border_width", Leaf::Size(&mut self.border_width));
        }
        if self.ring.is_some() {
            visit("ring_width", Leaf::Size(&mut self.ring_width));
        }
        visit("radius", Leaf::Corners(&mut self.radius));
    }
}

impl Members for SurfaceStyle {
    fn members(&mut self, visit: &mut Visit<'_>) {
        visit("fill", Leaf::Ink(&mut |ink| self.fill = ink));
        visit("radius", Leaf::Corners(&mut self.radius));
    }
}

impl Members for HandleLook {
    fn members(&mut self, visit: &mut Visit<'_>) {
        visit("side", Leaf::Size(&mut self.side));
        visit("stroke_width", Leaf::Size(&mut self.stroke_width));
        visit("fill", Leaf::Ink(&mut |ink| each_state(&mut self.fill, |color| color.0 = ink)));
        visit("stroke", Leaf::Ink(&mut |ink| self.stroke.0 = ink));
    }
}

impl Members for MarkerLook {
    fn members(&mut self, visit: &mut Visit<'_>) {
        visit("radius", Leaf::Size(&mut self.radius));
        visit("large", Leaf::Size(&mut self.large));
        visit("ring_width", Leaf::Size(&mut self.ring_width));
        visit("halo_width", Leaf::Size(&mut self.halo_width));
        visit("ring", Leaf::Ink(&mut |ink| self.ring.0 = ink));
        visit("selected", Leaf::Ink(&mut |ink| self.selected.0 = ink));
    }
}

impl Members for TrackLook {
    fn members(&mut self, visit: &mut Visit<'_>) {
        visit("thickness", Leaf::Size(&mut self.thickness));
        visit("ramp", Leaf::Size(&mut self.ramp));
        visit("mark_length", Leaf::Size(&mut self.mark_length));
        visit("mark_width", Leaf::Size(&mut self.mark_width));
        visit("snap", Leaf::Size(&mut self.snap));
        visit("radius", Leaf::Corners(&mut self.radius));
        visit("unfilled", Leaf::Ink(&mut |ink| each_state(&mut self.unfilled, |color| color.0 = ink)));
        visit("filled", Leaf::Ink(&mut |ink| each_state(&mut self.filled, |color| color.0 = ink)));
        visit("mark_color", Leaf::Ink(&mut |ink| each_state(&mut self.mark_color, |color| color.0 = ink)));
    }
}

impl Members for ScrollBarLook {
    fn members(&mut self, visit: &mut Visit<'_>) {
        visit("thickness", Leaf::Size(&mut self.thickness));
        visit("min_thumb", Leaf::Size(&mut self.min_thumb));
        visit("thumb_width.rest", Leaf::Size(&mut self.thumb_width.off.rest));
        visit("thumb_width.hover", Leaf::Size(&mut self.thumb_width.off.hover));
        visit("track", Leaf::Ink(&mut |ink| each_state(&mut self.track, |color| color.0 = ink)));
        visit("thumb", Leaf::Ink(&mut |ink| each_state(&mut self.thumb, |color| color.0 = ink)));
    }
}

impl Members for ScrollFadeLook {
    fn members(&mut self, visit: &mut Visit<'_>) {
        visit("opacity", Leaf::Size(&mut self.opacity));
        visit("length", Leaf::Size(&mut self.length));
        visit("line_width", Leaf::Size(&mut self.line_width));
    }
}

/// A dash and the gap after it.
impl Members for (f32, f32) {
    fn members(&mut self, visit: &mut Visit<'_>) {
        visit("0", Leaf::Size(&mut self.0));
        visit("1", Leaf::Size(&mut self.1));
    }
}

impl Members for ResetMarkLook {
    fn members(&mut self, visit: &mut Visit<'_>) {
        visit("ring_width", Leaf::Size(&mut self.ring_width));
        visit("diameter", Leaf::Size(&mut self.diameter));
        visit("color", Leaf::Ink(&mut |ink| self.color.0 = ink));
        visit("ring", Leaf::Ink(&mut |ink| self.ring.0 = ink));
    }
}

impl Members for ResizeLineLook {
    fn members(&mut self, visit: &mut Visit<'_>) {
        visit("focus_width", Leaf::Size(&mut self.focus_width));
        visit("line", Leaf::Ink(&mut |ink| each_state(&mut self.line, |color| color.0 = ink)));
    }
}

impl Members for RuleWidth {
    fn members(&mut self, visit: &mut Visit<'_>) {
        if let RuleWidth::Points(points) = self {
            visit("", Leaf::Size(points));
        }
    }
}

impl Members for RuleLook {
    fn members(&mut self, visit: &mut Visit<'_>) {
        visit("color", Leaf::Ink(&mut |ink| self.color = ink));
    }
}

/// Calls `visit` with the members of `field`, a `T` or an `Option<T>`; `false` for a field of another type.
fn visit_as<T: Members>(field: &mut dyn Any, visit: &mut Visit<'_>) -> bool {
    if let Some(value) = field.downcast_mut::<T>() {
        value.members(visit);
        return true;
    }
    field.downcast_mut::<Option<T>>().is_some_and(|value| {
        if let Some(value) = value {
            value.members(visit);
        }
        true
    })
}

/// The field types the check knows.
const KNOWN: &[fn(&mut dyn Any, &mut Visit<'_>) -> bool] = &[
    visit_as::<f32>,
    visit_as::<StyleColor>,
    visit_as::<Metrics>,
    visit_as::<TextLook>,
    visit_as::<Stateful<StyleColor>>,
    visit_as::<SurfaceLook>,
    visit_as::<IconLook>,
    visit_as::<CornerRadius>,
    visit_as::<Vec2>,
    visit_as::<bool>,
    visit_as::<FocusLook>,
    visit_as::<Insets>,
    visit_as::<TypeRole>,
    visit_as::<HandleLook>,
    visit_as::<MarkerLook>,
    visit_as::<TrackLook>,
    visit_as::<SurfaceStyle>,
    visit_as::<ScrollBarLook>,
    visit_as::<ScrollFadeLook>,
    visit_as::<(f32, f32)>,
    visit_as::<ResetMarkLook>,
    visit_as::<ResizeLineLook>,
    visit_as::<RuleLook>,
    visit_as::<RuleWidth>,
];

fn visit_field(field: &mut dyn Any, visit: &mut Visit<'_>) -> bool {
    KNOWN.iter().any(|as_type| as_type(field, visit))
}

/// A member of an open field of a style.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct Member {
    field: &'static str,
    /// The member's path in the field, empty for the field itself.
    member: &'static str,
    pub kind: Kind,
}

impl std::fmt::Display for Member {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let dot = if self.member.is_empty() { "" } else { "." };
        write!(f, "{}{dot}{}", self.field, self.member)
    }
}

/// How far the check raises the padding along one edge, in points.
const EDGE: f32 = 8.0;

/// The least the check enlarges the size of a part by, in points. What is under [`LINE`] is a line's width or a scale,
/// and grows by [`THICKER`]. With [`EDGE`] and the two roles of [`Kind::looks`] these are the changes under which
/// docs/authoring.md promises a whole look.
const TALLER: f32 = 8.0;
const LINE: f32 = 4.0;
const THICKER: f32 = 2.0;

/// How many times larger the check sets a text that it puts in semibold capitals: about what two roles up do.
const LOUDER: f32 = 1.15;

/// What the check does to a member.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum How {
    /// Sets a size.
    To(f32),
    /// Makes a size larger than what limits it, by [`Kind::extremes`].
    Huge,
    /// Doubles a size, or adds what shows of a small one ([`TALLER`]). A share of one goes up to one at most.
    Larger,
    /// Raises a padding edge by [`EDGE`].
    Wider,
    /// Sets a text in semibold capitals and [`LOUDER`].
    Loud,
    /// Sets a text in the regular weight, its letters as written.
    Plain,
    /// Takes a text role this many sizes up, at most to the largest.
    Up(usize),
    /// Changes what has no size: a colour, corners, a switch.
    Other,
}

impl std::fmt::Display for How {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            How::To(value) => write!(f, "= {value}"),
            How::Huge => write!(f, "huge"),
            How::Larger => write!(f, "enlarged"),
            How::Wider => write!(f, "+ {EDGE}"),
            How::Loud => write!(f, "in larger capitals"),
            How::Plain => write!(f, "in the regular weight as written"),
            How::Up(steps) => write!(f, "{steps} sizes up"),
            How::Other => write!(f, "changed"),
        }
    }
}

/// The huge padding: more than any room.
const WIDE: f32 = 4096.0;

/// The huge size: more than any limit of a part, and small enough to draw an icon at.
const HUGE: f32 = 512.0;

/// How many times larger a scale or a line width gets.
const TIMES: f32 = 16.0;

impl Kind {
    /// The changes under which a component keeps its drawing inside itself.
    pub(super) fn looks(self) -> &'static [How] {
        match self {
            Kind::Size => &[How::Larger],
            Kind::Edge => &[How::Wider],
            Kind::Role => &[How::Up(1), How::Up(2)],
            Kind::Setting => &[How::Loud, How::Plain],
            Kind::Corners | Kind::Ink | Kind::Switch => &[],
        }
    }

    /// The values that must neither panic nor loop. The largest raises a least size above its most, and zero lowers
    /// a most below its least. A NaN is not tried: egui itself stops on one in a debug build.
    pub(super) fn extremes(self) -> &'static [How] {
        match self {
            Kind::Size | Kind::Edge | Kind::Setting => &[How::To(0.0), How::To(-8.0), How::Huge],
            Kind::Role | Kind::Corners | Kind::Ink | Kind::Switch => &[],
        }
    }
}

/// The role `steps` sizes above `role` in `types`, or the largest.
fn role_above(types: &TypeTokens, role: TypeRole, steps: usize) -> TypeRole {
    const ROLES: [TypeRole; 9] = [
        TypeRole::Caption,
        TypeRole::Label,
        TypeRole::Body,
        TypeRole::Title,
        TypeRole::BodyLarge,
        TypeRole::Heading,
        TypeRole::MessageTitle,
        TypeRole::PageTitle,
        TypeRole::Display,
    ];
    let mut larger: Vec<TypeRole> = ROLES.into_iter().filter(|other| types.get(*other).size > types.get(role).size).collect();
    larger.sort_by(|a, b| types.get(*a).size.total_cmp(&types.get(*b).size));
    larger.dedup_by(|a, b| types.get(*a).size == types.get(*b).size);
    larger.get(steps.saturating_sub(1)).or(larger.last()).copied().unwrap_or(role)
}

impl How {
    fn run(self, leaf: Leaf<'_>, types: &TypeTokens) {
        match (leaf, self) {
            (Leaf::Size(size) | Leaf::Edge(size), How::To(value)) => *size = value,
            (Leaf::Edge(edge), How::Huge) => *edge = WIDE,
            (Leaf::Size(size), How::Huge) if *size > 0.0 && *size < 4.0 => *size *= TIMES,
            (Leaf::Size(size), How::Huge) => *size = HUGE.max(*size * 4.0),
            (Leaf::Size(size) | Leaf::Edge(size), How::Wider) => *size += EDGE,
            (Leaf::Size(size) | Leaf::Edge(size), _) if *size > 0.0 && *size < 1.0 => *size = (*size * 2.0).min(1.0),
            (Leaf::Size(size) | Leaf::Edge(size), _) => {
                let least = if *size > 0.0 && *size < LINE { THICKER } else { TALLER };
                *size = (*size * 2.0).max(*size + least);
            }
            (Leaf::Setting(look), How::To(value)) => look.scale = value,
            (Leaf::Setting(look), How::Huge) => look.scale *= TIMES,
            (Leaf::Setting(look), How::Plain) => (look.case, look.weight) = (Some(LetterCase::AsWritten), Some(TextWeight::Regular)),
            (Leaf::Setting(look), _) => {
                (look.case, look.weight) = (Some(LetterCase::Upper), Some(TextWeight::Semibold));
                look.scale *= LOUDER;
            }
            (Leaf::Role(role), How::Up(steps)) => *role = role_above(types, *role, steps),
            (Leaf::Role(role), _) => *role = role_above(types, *role, 1),
            (Leaf::Corners(corners), _) => *corners = if corners.nw > 4 { CornerRadius::ZERO } else { CornerRadius::same(12) },
            (Leaf::Ink(ink), _) => ink(Color32::from_rgb(255, 0, 255)),
            (Leaf::Switch(switch), _) => *switch = !*switch,
        }
    }
}

/// Takes away what `field` can show the focus or a state in: a focus ring, the lines of a surface, and every colour.
fn wipe(field: &mut dyn Any) {
    const CLEAR: StyleColor = StyleColor(Color32::TRANSPARENT);
    fn each<T: Any>(field: &mut dyn Any, change: impl FnOnce(&mut T)) {
        let look = if field.is::<T>() { field.downcast_mut::<T>() } else { field.downcast_mut::<Option<T>>().and_then(Option::as_mut) };
        if let Some(look) = look {
            change(look);
        }
    }
    each::<FocusLook>(field, |look| look.stroke = egui::Stroke::NONE);
    each::<SurfaceLook>(field, |look| (look.border, look.inner, look.ring) = (None, None, None));
    each::<ResizeLineLook>(field, |look| (look.focus, look.focus_width) = (CLEAR, 0.0));
    visit_field(field, &mut |_, leaf| {
        if let Leaf::Ink(ink) = leaf {
            ink(CLEAR.0);
        }
    });
}

/// What the check's adjustment does to a style.
#[derive(Clone, Copy)]
enum Change {
    /// Changes one member.
    One(Member, How),
    /// Takes away every cue ([`wipe`]).
    Wiped,
}

thread_local! {
    /// The change the check's adjustment makes.
    static CHANGE: Cell<Option<Change>> = const { Cell::new(None) };
    /// The styles seen since [`watch`], while the check watches.
    static SEEN: RefCell<Option<Vec<Seen>>> = const { RefCell::new(None) };
}

/// The function of the check's adjustments: the change in [`CHANGE`]. Each adjustment is made for one change and the
/// check sets it before it shows the story with it, so a cached style belongs to the change of its adjustment.
fn change<S: ComponentStyle>(style: &mut S, cx: &StyleCx<'_>) {
    let Some(change) = CHANGE.get() else { return };
    style.open_fields(&mut |field, value| match change {
        Change::Wiped => wipe(value),
        Change::One(wanted, how) if field == wanted.field => {
            visit_field(value, &mut |member, leaf| {
                if member == wanted.member {
                    how.run(leaf, &cx.tokens.typography);
                }
            });
        }
        Change::One(..) => {}
    });
}

/// A style type a story used, with the open fields its values had.
#[derive(Clone)]
pub(super) struct Seen {
    pub style: TypeId,
    pub name: &'static str,
    pub members: Vec<Member>,
    /// The open fields of a type the check doesn't know.
    pub skipped: Vec<&'static str>,
    adjust: fn(&'static str) -> &'static dyn AnyAdjust,
}

impl Seen {
    /// The style's name without its module path.
    pub(super) fn short(&self) -> &'static str {
        let path = self.name.split('<').next().unwrap_or(self.name);
        path.rsplit("::").next().unwrap_or(path)
    }

    /// The adjustment that changes `member` by `how`, for [`with`]. The styles it changes are cached by its id, so each
    /// change has an adjustment of its own, which lives as long as the test process.
    pub(super) fn adjustment(&self, member: Member, how: How) -> Changed {
        let id = format!("suite.{}.{member} {how}", self.short());
        Changed { change: Change::One(member, how), adjust: (self.adjust)(Box::leak(id.into_boxed_str())) }
    }

    /// The adjustment that takes away every cue of the style, for [`with`].
    pub(super) fn wiped(&self) -> Changed {
        let id = format!("suite.{} wiped", self.short());
        Changed { change: Change::Wiped, adjust: (self.adjust)(Box::leak(id.into_boxed_str())) }
    }
}

/// One change as an adjustment.
#[derive(Clone, Copy)]
pub(super) struct Changed {
    change: Change,
    adjust: &'static dyn AnyAdjust,
}

thread_local! {
    static ADJUST: Cell<Option<&'static dyn AnyAdjust>> = const { Cell::new(None) };
}

/// Runs `f` with the scope [`scope`] opens adjusted by `changed`.
pub(super) fn with<R>(changed: Option<Changed>, f: impl FnOnce() -> R) -> R {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            CHANGE.set(None);
            ADJUST.set(None);
        }
    }
    let _reset = Reset;
    CHANGE.set(changed.map(|changed| changed.change));
    ADJUST.set(changed.map(|changed| changed.adjust));
    f()
}

/// The env scope the check shows a story in.
pub(super) fn scope(overrides: &mut crate::runtime::env::Overrides) {
    if let Some(adjust) = ADJUST.get() {
        overrides.adjust(adjust);
    }
}

/// Runs `f` and returns the styles that got their adjustments in it.
pub(super) fn watch<R>(f: impl FnOnce() -> R) -> (R, Vec<Seen>) {
    struct Stop;
    impl Drop for Stop {
        fn drop(&mut self) {
            SEEN.with(|seen| seen.borrow_mut().take());
        }
    }
    let _stop = Stop;
    SEEN.with(|seen| *seen.borrow_mut() = Some(Vec::new()));
    let result = f();
    (result, SEEN.with(|seen| seen.borrow_mut().take()).unwrap_or_default())
}

/// Whether [`watch`] is running, so every style a story takes values from gets its adjustments.
pub(crate) fn watching() -> bool {
    SEEN.with(|seen| seen.borrow().is_some())
}

/// Notes `style`, which is getting its adjustments (`StyleCx::adjusted_style`).
pub(crate) fn saw<S: ComponentStyle>(style: &S) {
    SEEN.with(|seen| {
        let mut seen = seen.borrow_mut();
        let Some(seen) = seen.as_mut() else { return };
        let id = TypeId::of::<S>();
        let at = seen.iter().position(|known| known.style == id).unwrap_or_else(|| {
            let adjust = |id| -> &'static dyn AnyAdjust { Box::leak(Box::new(Adjust::<S>::new(id, change::<S>))) };
            seen.push(Seen { style: id, name: std::any::type_name::<S>(), members: Vec::new(), skipped: Vec::new(), adjust });
            seen.len() - 1
        });
        let known = &mut seen[at];
        style.clone().open_fields(&mut |field, value| {
            let types = visit_field(value, &mut |member, leaf| {
                let member = Member { field, member, kind: leaf.kind() };
                if !known.members.contains(&member) {
                    known.members.push(member);
                }
            });
            if !types && !known.skipped.contains(&field) {
                known.skipped.push(field);
            }
        });
    });
}
