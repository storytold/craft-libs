//! Requests to the enclosing scroll owner: reveals and the page and end moves a component left untaken.

use crate::contract::cx::CxCore;
use crate::runtime::egui::repaint;
use crate::runtime::frame::{self, PassFacts, PerViewport, Stamped, Stored};
use crate::runtime::memory::{MemoryStage, sub, with_session};
use crate::runtime::moment::Moment;
use crate::runtime::pass_state;
use craft_behavior::{MoveMods, NavMove};
use egui::{Context, Id, IdSet, Pos2, Rect, Vec2};

use crate::runtime::egui::LayerId;

/// What the component left untaken that a scroll region serves: page and end moves go to the innermost scroll
/// owner around the component (a body in flow whose content fits its room passes them to the one around it), and an AccessKit request to show the component, or one of its parts, reveals the
/// bounds of its strip row on axes where the row fits, and its own bounds elsewhere. The owner applies both
/// kinds of request at step 4 of the next pass. Both came with the pass's input, so an owner reset in the pass takes
/// neither, and the reveal keeps its age for the owners around (`input_moment`).
pub(super) fn route_to_scroll_owner(core: &mut CxCore<'_>) {
    let scrolls = |mv: NavMove, _| matches!(mv, NavMove::PageUp | NavMove::PageDown | NavMove::Start | NavMove::End);
    let mut moves = Vec::new();
    if let Some(collection) = core.env.fallback_collection().filter(|id| *id != core.id) {
        while let Some(mv) = core.intents.take_move() {
            moves.push(mv);
        }
        if !moves.is_empty() && !reset_in_pass(&core.ctx, collection) {
            pass_state::with::<ScrollMoves, _>(&core.ctx, |queue| queue.0.extend(moves.drain(..).map(|(mv, mods)| (collection, mv, mods, true))));
            repaint::request(&core.ctx);
        }
        moves.clear();
    }
    while let Some(mv) = core.intents.take_move_where(scrolls) {
        moves.push(mv);
    }
    // Home and End belong to the caret of the text field that received them.
    if !moves.is_empty() && crate::runtime::keys::routed_to_text_field(&core.ctx, core.id) {
        moves.retain(|(mv, _)| !matches!(mv, NavMove::Start | NavMove::End));
    }
    let reveal = match core.intents.take_scroll_access(true) {
        Some(_) => Some(core.rect),
        None => {
            // A part's Scroll Into View: a part the component declared this pass shows its own rect.
            let results = &core.results;
            let shows_part = |request: &craft_behavior::AccessRequest| {
                request.action == craft_behavior::AccessAction::ScrollIntoView
                    && request.target.is_some_and(|part| results.contains_key(&(part.key, part.index)))
            };
            core.intents
                .take_access_where(shows_part)
                .and_then(|request| request.target)
                .and_then(|part| results.get(&(part.key, part.index)))
                .map(|result| result.rect)
        }
    };
    if moves.is_empty() && reveal.is_none() {
        return;
    }
    let Some(target) = core.env.page_keys() else { return };
    let moves = if reset_in_pass(&core.ctx, target) { Vec::new() } else { moves };
    let asked = input_moment(&core.ctx);
    let reveal = reveal.zip(core.env.scroll_owner()).filter(|(_, owner)| !reset_since(&core.ctx, *owner, asked));
    if moves.is_empty() && reveal.is_none() {
        return;
    }
    pass_state::with::<ScrollMoves, _>(&core.ctx, |queue| queue.0.extend(moves.into_iter().map(|(mv, mods)| (target, mv, mods, false))));
    if let Some((rect, owner)) = reveal {
        let (rect, layer) = strip_reveal_target(core, rect);
        push_reveal(&core.ctx, Reveal::rect(&core.ctx, owner, rect, Some(layer), asked).below(core.env.scroll_covered()));
    }
    repaint::request(&core.ctx);
}

/// Reveal the enclosing strip row even inside a nested layout room. When the row is too wide, use the requested
/// horizontal bounds, so a control at its far end can still scroll into view.
pub(super) fn strip_reveal_target(core: &CxCore<'_>, target: Rect) -> (Rect, LayerId) {
    let from = core.response.layer_id;
    let Some(crate::runtime::lazy::StripRow { rect: mut row, layer, fits_width, .. }) = core.strip_row else { return (target, from) };
    if !fits_width {
        let target = if from == layer { target } else { crate::runtime::egui::areas::between_layers(&core.ctx, from, layer, target) };
        (row.min.x, row.max.x) = (target.min.x, target.max.x);
    }
    (row, layer)
}

/// A request to bring something into view, read by the scroll owner that step 4 of its next pass names.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Reveal {
    pub owner: Id,
    pub to: RevealTo,
    /// The layer the rect is in, when it is not the owner's: a component in a transformed body (a zoomed canvas) lays
    /// out in its layer's points, which the owner maps into its own before it moves its view.
    pub from: Option<LayerId>,
    /// When it was asked. A scroll owner that passes it on to the one around keeps this, so a reset of the owner around
    /// made since then drops it (`reset_since`).
    pub asked: Moment,
    /// Where the owner's content started when the rect was measured (`note_content_start`).
    content_start: Option<Pos2>,
    /// The height at the top of the owner's view that covers what is asked for (`ScrollOwner::covered`).
    covered: f32,
}

impl Reveal {
    /// A request of `owner` to show `rect`, as it stands in the owner's content now.
    pub(super) fn rect(ctx: &Context, owner: Id, rect: Rect, from: Option<LayerId>, asked: Moment) -> Self {
        Reveal { owner, to: RevealTo::Rect(rect), from, asked, content_start: body_scroll(ctx, owner).content_start, covered: 0.0 }
    }

    /// The request to show the rect below the height `covered` at the top of the owner's view.
    pub(super) fn below(self, covered: f32) -> Self {
        Reveal { covered, ..self }
    }
}

/// A rect a scroll owner is asked to show, and when it was asked ([`Reveal::asked`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct AskedRect {
    pub rect: Rect,
    pub asked: Moment,
}

impl AskedRect {
    /// `rect`, asked for now.
    pub(crate) fn now(rect: Rect) -> Self {
        AskedRect { rect, asked: Moment::now() }
    }
}

/// What a reveal brings into view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum RevealTo {
    /// A rect, by the least move that shows it, at once: a focused or AccessKit-shown component.
    Rect(Rect),
    /// A `Lazy` child of the owner's body, by its id: the body glides until the child starts at the view's start.
    Child(Id),
}

#[derive(Default)]
pub(crate) struct Reveals(Vec<Reveal>);

/// Queues `reveal` for its owner's next pass.
pub(super) fn push_reveal(ctx: &Context, reveal: Reveal) {
    pass_state::with::<Reveals, _>(ctx, |reveals| reveals.0.push(reveal));
}

/// The rect reveal addressed to `owner`, once, in the points of the owner's layer `into` (`None`: as it was queued).
pub(crate) fn take_reveal(ctx: &Context, owner: Id, into: Option<LayerId>) -> Option<AskedRect> {
    let reveal = pass_state::with::<Reveals, _>(ctx, |reveals| {
        let at = reveals.0.iter().position(|reveal| reveal.owner == owner && matches!(reveal.to, RevealTo::Rect(_)))?;
        Some(reveals.0.remove(at))
    })?;
    in_layer(ctx, reveal, into)
}

/// The rect reveal addressed to the collection `owner` that scrolls its rows, in the points of its layer `into`, and the
/// height its frozen rows cover over what is asked for, in the rows' space. Taken, or left queued when `quiet`.
pub(crate) fn row_reveal(ctx: &Context, owner: Id, into: LayerId, quiet: bool) -> Option<(AskedRect, f32)> {
    let reveal = pass_state::with::<Reveals, _>(ctx, |reveals| {
        let at = reveals.0.iter().position(|reveal| reveal.owner == owner && matches!(reveal.to, RevealTo::Rect(_)))?;
        Some(if quiet { reveals.0[at] } else { reveals.0.remove(at) })
    })?;
    Some((in_layer(ctx, reveal, Some(into))?, reveal.covered))
}

/// How many rect reveals are queued for `owner`. An owner that shows a body of its own reads it before the body runs,
/// so that it can take the reveals the body's controls asked for (`take_rect_reveals_from`).
pub(crate) fn rect_reveal_count(ctx: &Context, owner: Id) -> usize {
    pass_state::with::<Reveals, _>(ctx, |reveals| {
        reveals.0.iter().filter(|reveal| reveal.owner == owner && matches!(reveal.to, RevealTo::Rect(_))).count()
    })
}

/// The rect reveals queued for `owner` past the first `from` of them, taken, in the order they came, as they were
/// queued (in their own layer's points).
pub(crate) fn take_rect_reveals_from(ctx: &Context, owner: Id, from: usize) -> Vec<AskedRect> {
    pass_state::with::<Reveals, _>(ctx, |reveals| {
        let (mut seen, mut taken) = (0, Vec::new());
        reveals.0.retain(|reveal| {
            let RevealTo::Rect(rect) = reveal.to else { return true };
            if reveal.owner != owner {
                return true;
            }
            seen += 1;
            if seen <= from {
                return true;
            }
            taken.push(AskedRect { rect, asked: reveal.asked });
            false
        });
        taken
    })
}

/// The rect of `reveal` in the points of the layer `into`: a rect from another layer goes through both layers'
/// transforms, so a row in a zoomed body reveals where it shows, not where it was laid out.
fn in_layer(ctx: &Context, reveal: Reveal, into: Option<LayerId>) -> Option<AskedRect> {
    let RevealTo::Rect(rect) = reveal.to else { return None };
    let rect = match (reveal.from, into) {
        (Some(from), Some(into)) if from != into => crate::runtime::egui::areas::between_layers(ctx, from, into, rect),
        _ => rect,
    };
    // The owner's content may have moved since the rect was measured: a reset of the owner, or of a body around it, in
    // the pass of the request moves it.
    let moved = body_scroll(ctx, reveal.owner).content_start.zip(reveal.content_start).map_or(Vec2::ZERO, |(now, then)| now - then);
    Some(AskedRect { rect: rect.translate(moved), asked: reveal.asked })
}

/// Steps the scrolling body `owner` by one of its units: toward the right of the screen (`right`) or the left. `view`
/// is the rect the body shows this pass and `units` the rects of the units its content is made of (a ribbon's groups),
/// in any order. The step brings the nearest unit that lies past the view's edge on that side whole into view, by the
/// least move that shows it, at the owner's next pass, as a reveal does. Returns whether there was such a unit: at the
/// end of the content nothing moves. Half a point past the edge counts as inside: less than a pixel shows at any scale.
pub fn scroll_step(ctx: &Context, owner: Id, view: Rect, units: &[Rect], right: bool) -> bool {
    let past = |unit: &&Rect| if right { unit.max.x > view.max.x + 0.5 } else { unit.min.x < view.min.x - 0.5 };
    let nearest = if right {
        units.iter().filter(past).min_by(|a, b| a.min.x.total_cmp(&b.min.x))
    } else {
        units.iter().filter(past).max_by(|a, b| a.max.x.total_cmp(&b.max.x))
    };
    let Some(unit) = nearest else { return false };
    push_reveal(ctx, Reveal::rect(ctx, owner, *unit, None, Moment::now()));
    repaint::request(ctx);
    true
}

/// Queues a native widget rect in the points of its own layer. The widget answers the pass's input, such as a Tab that
/// focused it, so an owner reset in the pass does not take it.
pub(crate) fn queue_native_reveal(ctx: &Context, owner: Id, response: &egui::Response) {
    let asked = input_moment(ctx);
    if !reset_since(ctx, owner, asked) {
        push_reveal(ctx, Reveal::rect(ctx, owner, response.rect, Some(response.layer_id), asked));
    }
}

/// Queues a reveal request for `owner`.
#[cfg(feature = "testing")]
pub(crate) fn queue_reveal(ctx: &Context, owner: Id, rect: Rect) {
    push_reveal(ctx, Reveal::rect(ctx, owner, rect, None, Moment::now()));
}

/// The rect reveal addressed to `owner`, left queued, in the points of the owner's layer `into`.
pub(crate) fn peek_reveal(ctx: &Context, owner: Id, into: Option<LayerId>) -> Option<AskedRect> {
    let reveal = pass_state::with::<Reveals, _>(ctx, |reveals| {
        reveals.0.iter().find(|reveal| reveal.owner == owner && matches!(reveal.to, RevealTo::Rect(_))).copied()
    })?;
    in_layer(ctx, reveal, into)
}

/// Asks the scroll body `owner` to bring its `Lazy` child `child` to the view's start; a later request replaces it.
pub(crate) fn queue_child_reveal(ctx: &Context, owner: Id, child: Id) {
    pass_state::with::<Reveals, _>(ctx, |reveals| {
        reveals.0.retain(|reveal| !(reveal.owner == owner && matches!(reveal.to, RevealTo::Child(_))));
        reveals.0.push(Reveal { owner, to: RevealTo::Child(child), from: None, asked: Moment::now(), content_start: None, covered: 0.0 });
    });
    repaint::request(ctx);
}

/// Whether a child reveal addressed to `owner` waits for its next pass.
pub(crate) fn child_reveal_queued(ctx: &Context, owner: Id) -> bool {
    pass_state::with::<Reveals, _>(ctx, |reveals| reveals.0.iter().any(|reveal| reveal.owner == owner && matches!(reveal.to, RevealTo::Child(_))))
}

/// The child reveal addressed to `owner`: taken, or left queued when `quiet`.
pub(crate) fn child_reveal(ctx: &Context, owner: Id, quiet: bool) -> Option<Id> {
    pass_state::with::<Reveals, _>(ctx, |reveals| {
        let at = reveals.0.iter().position(|reveal| reveal.owner == owner && matches!(reveal.to, RevealTo::Child(_)))?;
        let reveal = if quiet { reveals.0[at] } else { reveals.0.remove(at) };
        match reveal.to {
            RevealTo::Child(child) => Some(child),
            RevealTo::Rect(_) => None,
        }
    })
}

/// A page or end move a focused component left untaken, with its modifiers, addressed to the scroll owner around it
/// (9.2 rule 5).
#[derive(Default)]
/// Each move carries whether it came through a region's fallback collection (`ContainerProps::fallback_collection`).
pub(crate) struct ScrollMoves(Vec<(Id, NavMove, MoveMods, bool)>);

/// Scroll bodies reset during the current pass. Children can still forward input from the start of that pass.
#[derive(Default)]
struct ResetOwners {
    owners: IdSet,
    /// When the first of them was reset.
    first: Option<Moment>,
}

impl Stored for ResetOwners {}

fn with_reset_owners<R>(ctx: &Context, pass: PassFacts, f: impl FnOnce(&mut ResetOwners) -> R) -> R {
    let clear = |resets: &mut ResetOwners, _| {
        resets.owners.clear();
        resets.first = None;
    };
    PerViewport::<Stamped<ResetOwners>>::with_pass(ctx, pass.viewport, pass.pass_nr, clear, f)
}

fn reset_in_pass(ctx: &Context, owner: Id) -> bool {
    with_reset_owners(ctx, frame::facts(ctx), |resets| resets.owners.contains(&owner))
}

/// When what this pass's input asks for was asked: before every reset made in the pass, whichever step reads the input.
pub(crate) fn input_moment(ctx: &Context) -> Moment {
    with_reset_owners(ctx, frame::facts(ctx), |resets| resets.first).unwrap_or_else(Moment::now)
}

/// What a request to move a scroll body is held against, kept for the session as the body's offset is: a reveal can
/// reach the body passes after it was asked.
#[derive(Clone, Copy, Default)]
struct BodyScroll {
    /// When the body was last reset.
    reset_at: Moment,
    /// Where the body's content starts in the pass that shows it, in the points of the body's layer: above the view for
    /// a scrolled body. `None` for an owner that is not a scroll body.
    content_start: Option<Pos2>,
}

fn body_scroll(ctx: &Context, owner: Id) -> BodyScroll {
    MemoryStage::peek_session(ctx, sub(owner, "body_scroll"))
}

/// Records where the content of the scroll body `owner` starts in this pass, before its children are shown and before it
/// takes its reveals: a reveal is measured against it (`Reveal::rect`), and taken against the one of the pass that takes
/// it.
pub(crate) fn note_content_start(ctx: &Context, owner: Id, at: Pos2) {
    if body_scroll(ctx, owner).content_start != Some(at) {
        with_session::<BodyScroll, _>(ctx, sub(owner, "body_scroll"), |body| body.content_start = Some(at));
    }
}

/// Whether the scroll body `owner` was reset after `asked`, the moment of a request to move it: the reset is the newer
/// of the two, so the request is dropped.
pub(super) fn reset_since(ctx: &Context, owner: Id, asked: Moment) -> bool {
    body_scroll(ctx, owner).reset_at >= asked
}

/// Cancels the input and reveals queued for a resetting scroll body, and those asked before now that reach it later
/// (`reset_since`).
pub(crate) fn clear_scroll_requests(ctx: &Context, owner: Id) {
    let now = Moment::now();
    with_session::<BodyScroll, _>(ctx, sub(owner, "body_scroll"), |body| body.reset_at = now);
    for pass in pass_state::active_passes(ctx) {
        with_reset_owners(ctx, pass, |resets| {
            resets.owners.insert(owner);
            resets.first.get_or_insert(now);
        });
    }
    crate::runtime::wheel::reset_scroll_owner(ctx, owner);
    crate::runtime::keys::discard_scroll_access(ctx, owner);
    pass_state::with::<Reveals, _>(ctx, |reveals| reveals.0.retain(|reveal| reveal.owner != owner));
    pass_state::with::<ScrollMoves, _>(ctx, |moves| moves.0.retain(|(id, ..)| *id != owner));
}

#[cfg(all(feature = "testing", any(test, feature = "suite")))]
pub(crate) mod reset_tests {
    use super::{ScrollMoves, scroll_and_fallback_moves, scroll_moves};
    use crate::contract::reset_scroll;
    use crate::runtime::{memory::unique, pass_state};
    use crate::testing::trial;
    use craft_behavior::{MoveMods, NavMove};
    use egui::Context;

    #[trial]
    fn resetting_a_scroll_body_cancels_queued_keyboard_and_fallback_moves() {
        let ctx = Context::default();
        let owner = unique("reset keyboard queue");
        let other = unique("keep keyboard queue");
        let moves = [(NavMove::PageDown, MoveMods::PLAIN), (NavMove::End, MoveMods::PLAIN)];
        pass_state::with::<ScrollMoves, _>(&ctx, |queue| {
            for id in [owner, other] {
                for fallback in [false, true] {
                    queue.0.extend(moves.map(|(mv, mods)| (id, mv, mods, fallback)));
                }
            }
        });
        reset_scroll(&ctx, unique("unshown keyboard queue"));
        assert_eq!(scroll_and_fallback_moves(&ctx, owner, true), (moves.to_vec(), moves.to_vec()), "an unrelated reset preserves pending moves");
        reset_scroll(&ctx, owner);
        let (scrolls, fallback) = scroll_and_fallback_moves(&ctx, owner, false);
        assert!(scrolls.is_empty() && fallback.is_empty(), "the reset cancels every queued keyboard and fallback move");
        assert_eq!(
            scroll_and_fallback_moves(&ctx, other, false),
            (moves.to_vec(), moves.to_vec()),
            "another owner's moves keep their order and routing"
        );
        pass_state::with::<ScrollMoves, _>(&ctx, |queue| queue.0.push((owner, NavMove::PageDown, MoveMods::PLAIN, false)));
        assert_eq!(scroll_moves(&ctx, owner, false), vec![moves[0]], "new keyboard moves still arrive after the reset");
    }
}

/// Whether a key move waits for the scroll body `owner`.
pub(crate) fn moves_queued(ctx: &Context, owner: Id) -> bool {
    pass_state::with::<ScrollMoves, _>(ctx, |moves| moves.0.iter().any(|(id, ..)| *id == owner))
}

/// The scroll moves addressed to `owner`, in the order they arrived: taken, or left queued when `quiet`.
pub(crate) fn scroll_moves(ctx: &Context, owner: Id, quiet: bool) -> Vec<(NavMove, MoveMods)> {
    pass_state::with::<ScrollMoves, _>(ctx, |moves| {
        let mine = moves.0.iter().filter(|(id, ..)| *id == owner).map(|(_, mv, mods, _)| (*mv, *mods)).collect();
        if !quiet {
            moves.0.retain(|(id, ..)| *id != owner);
        }
        mine
    })
}

/// Queues the page and end `moves` for `owner`, which applies them in its next pass; a body reset in this pass takes
/// none.
pub(crate) fn queue_moves(ctx: &Context, owner: Id, moves: Vec<(NavMove, MoveMods)>) {
    if reset_in_pass(ctx, owner) {
        return;
    }
    pass_state::with::<ScrollMoves, _>(ctx, |queue| queue.0.extend(moves.into_iter().map(|(mv, mods)| (owner, mv, mods, false))));
    repaint::request(ctx);
}

/// Moves with their modifiers, in the order they came.
type Moves = Vec<(NavMove, MoveMods)>;

/// [`scroll_moves`] apart: the page and end moves a component inside left for its scroll owner, and the moves a
/// region's fallback collection takes as its own keys (every move, page and end included, L-319).
pub(crate) fn scroll_and_fallback_moves(ctx: &Context, owner: Id, quiet: bool) -> (Moves, Moves) {
    pass_state::with::<ScrollMoves, _>(ctx, |moves| {
        let (mut scrolls, mut fallback) = (Vec::new(), Vec::new());
        for &(id, mv, mods, through_fallback) in &moves.0 {
            if id == owner {
                if through_fallback { fallback.push((mv, mods)) } else { scrolls.push((mv, mods)) }
            }
        }
        if !quiet {
            moves.0.retain(|(id, ..)| *id != owner);
        }
        (scrolls, fallback)
    })
}

/// Targets with queued moves, to wake settled regions containing them.
pub(crate) fn move_targets(ctx: &Context) -> Vec<Id> {
    pass_state::with::<ScrollMoves, _>(ctx, |moves| moves.0.iter().map(|(id, ..)| *id).collect())
}

/// The smallest move of `view` that shows `rect`, per axis in screen points (positive: toward larger coordinates), and
/// the part of `rect` the moved view shows: what a scroll owner moves for a reveal and passes on to the scroll owner
/// around it. Along an axis the view has no extent on it moves nothing, and along an axis `rect` spans the view on
/// it already shows all it can: a canvas control laid over the whole canvas, rulers included, moves no view inside them.
pub(crate) fn reveal_move(rect: Rect, view: Rect) -> (Vec2, Rect) {
    let into = |low: f32, high: f32, view_low: f32, view_high: f32| {
        if view_high <= view_low || (low <= view_low && high >= view_high) {
            0.0
        } else if low < view_low {
            low - view_low
        } else if high > view_high {
            high - view_high
        } else {
            0.0
        }
    };
    let by = Vec2::new(into(rect.min.x, rect.max.x, view.min.x, view.max.x), into(rect.min.y, rect.max.y, view.min.y, view.max.y));
    (by, rect.translate(-by).intersect(view))
}
