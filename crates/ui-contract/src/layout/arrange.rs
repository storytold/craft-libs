//! `Arrangement` and `arrange`: a custom placement of keyed children measured with `measure_in` and shown once.

use crate::contract::{BodyCx, Outcome, Props, Show, ShowContainer, change_kept, measure_under};
use crate::runtime::egui::{alloc, response};
use crate::runtime::env::Env;
use crate::runtime::memory::sub;
use craft_behavior::{Arrangement, Flow, Proposal};
use egui::{Id, Rect, Response, Ui, Vec2};
use std::fmt::Debug;
use std::hash::Hash;

/// What `arrange` needs of a child: its size under an id, and a show at a rect under the same id. The contract's
/// `Show` is not object safe, so each child sits behind this.
trait Arranged {
    fn measure_in(&mut self, ui: &mut Ui, id: Id, proposal: Proposal) -> Vec2;

    /// The child takes the changes of `env` (`Change`), before it is measured.
    fn change(&mut self, env: &Env);

    fn show_at(&mut self, ui: &mut Ui, id: Id, rect: Rect) -> Response;
}

/// A child shown once: `show_at` takes the component, and puts its output in `out` when the caller keeps one.
struct Child<'c, C: Show> {
    child: Option<C>,
    out: Option<&'c mut Option<C::Output>>,
}

impl<C: Show> Arranged for Child<'_, C> {
    fn measure_in(&mut self, ui: &mut Ui, id: Id, proposal: Proposal) -> Vec2 {
        match self.child.as_mut() {
            Some(child) => measure_under(child, ui, Some(id), proposal, None),
            None => Vec2::ZERO,
        }
    }

    fn change(&mut self, env: &Env) {
        change_kept(&mut self.child, env);
    }

    fn show_at(&mut self, ui: &mut Ui, id: Id, rect: Rect) -> Response {
        let Some(child) = self.child.take() else { return response::inert(ui, id) };
        let output = Props::id(child, id).show_at(ui, rect);
        let response = Outcome::response(&output).clone();
        if let Some(out) = self.out.as_deref_mut() {
            *out = Some(output);
        }
        response
    }
}

/// A container shown once with its body: the sizing run's result is dropped, and `show_at` puts the real run's
/// result in `out` when the caller keeps one.
struct Contained<'c, C, B, R> {
    container: Option<C>,
    body: B,
    out: Option<&'c mut Option<R>>,
}

impl<C, B, R> Arranged for Contained<'_, C, B, R>
where
    C: ShowContainer,
    B: FnMut(&mut Ui, &mut BodyCx<'_>) -> Option<R>,
{
    fn measure_in(&mut self, ui: &mut Ui, id: Id, proposal: Proposal) -> Vec2 {
        // The container measures under the id it shows under, as a leaf child does (`measure_under` with `id`).
        let Some(container) = self.container.take() else { return Vec2::ZERO };
        let container = self.container.insert(Props::id(container, id));
        container.measure_in(ui, proposal, &mut self.body)
    }

    fn change(&mut self, env: &Env) {
        change_kept(&mut self.container, env);
    }

    fn show_at(&mut self, ui: &mut Ui, id: Id, rect: Rect) -> Response {
        let Some(container) = self.container.take() else { return response::inert(ui, id) };
        // `Inner::settle` is not kept: the caller applies the body's result after `arrange`.
        let inner = Props::id(container, id).show_at(ui, rect, &mut self.body);
        let response = Outcome::response(&inner.output).clone();
        if let Some(out) = self.out.as_deref_mut() {
            *out = inner.inner.flatten();
        }
        response
    }
}

/// A keyed child for `arrange`; shown once, under the id derived from the key.
pub struct Placed<'c> {
    id: Box<dyn Fn(Id) -> Id + 'c>,
    child: Box<dyn Arranged + 'c>,
    response: Option<Response>,
}

impl<'c> Placed<'c> {
    /// A child shown under the id `key` derives from the arranging `Ui`.
    pub fn new<C: Show + 'c>(key: impl Hash + Debug + 'c, child: C) -> Self {
        Placed { id: Box::new(move |base| sub(base, &key)), child: Box::new(Child { child: Some(child), out: None }), response: None }
    }

    /// A keyed child for `arrange` whose typed output the caller reads from `out` after `arrange` returns: the
    /// component's `Show::show_at` output. A child that never shows leaves `out` as it was.
    pub fn with_output<C: Show + 'c>(key: impl Hash + Debug + 'c, child: C, out: &'c mut Option<C::Output>) -> Self {
        Placed { id: Box::new(move |base| sub(base, &key)), child: Box::new(Child { child: Some(child), out: Some(out) }), response: None }
    }

    /// A keyed container child for `arrange`, shown with `body`: a memoized view or a group of children placed as one.
    /// The body runs for the sizing, once or more (again for a room smaller than it measured), and once for the real
    /// show, so it never acts on the app itself; a body with a result uses
    /// [`container_with_output`](Self::container_with_output).
    pub fn container<C: ShowContainer + 'c>(key: impl Hash + Debug + 'c, container: C, mut body: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'c) -> Self {
        let body = move |ui: &mut Ui, cx: &mut BodyCx<'_>| -> Option<()> {
            body(ui, cx);
            None
        };
        let child = Contained { container: Some(container), body, out: None::<&mut Option<()>> };
        Placed { id: Box::new(move |base| sub(base, &key)), child: Box::new(child), response: None }
    }

    /// A keyed container child for `arrange` whose body's result the caller reads from `out` after `arrange` returns.
    /// The body runs for the sizing, once or more (again for a room smaller than it measured), and once for the real
    /// show; `out` holds the real run's result, and is `None` when the body returned `None` or did not run. A container that never shows leaves `out` as it was.
    ///
    /// The body is a `move` closure that owns what it binds (the caller's copies), since a borrow of a caller's local
    /// cannot live as long as the `Placed`. It reports through its result, which the caller applies after `arrange`,
    /// never from inside the body: each sizing run would apply it again.
    pub fn container_with_output<C: ShowContainer + 'c, R: 'c>(
        key: impl Hash + Debug + 'c,
        container: C,
        body: impl FnMut(&mut Ui, &mut BodyCx<'_>) -> Option<R> + 'c,
        out: &'c mut Option<R>,
    ) -> Self {
        let child = Contained { container: Some(container), body, out: Some(out) };
        Placed { id: Box::new(move |base| sub(base, &key)), child: Box::new(child), response: None }
    }

    /// The child's response after `arrange` showed it.
    pub fn response(&self) -> Option<&Response> {
        self.response.as_ref()
    }
}

/// Places `children` by `layout` in the rest of `ui` and shows each once, at its rect: a child the layout gives less
/// room than it measured (`Arrangement::place_fitting`) shows in that room, so one that scrolls scrolls there. The
/// placement is logical; its output
/// is mirrored through the env's direction when the layout mirrors, so no arrangement reads the direction.
/// Returns the rect the placement took.
pub fn arrange(ui: &mut Ui, layout: &dyn Arrangement, children: &mut [Placed<'_>]) -> Rect {
    let env = Env::of(ui);
    let rtl = env.direction.is_rtl();
    let rest = ui.available_rect_before_wrap();
    // A right-to-left probe's room is open to the left (`GridCursor::region`): the layout places from its right edge on,
    // and the placement is mirrored about that edge.
    let open_left = !rest.min.x.is_finite();
    let room = if open_left { Rect::from_x_y_ranges(rest.max.x..=f32::INFINITY, rest.y_range()) } else { rest };
    let base = ui.scope_id();
    let ids: Vec<Id> = children.iter().map(|placed| (placed.id)(base)).collect();
    children.iter_mut().for_each(|placed| placed.child.change(&env));
    let sizes: Vec<Vec2> = children.iter_mut().zip(&ids).map(|(placed, id)| placed.child.measure_in(ui, *id, Proposal::Ideal)).collect();
    let mut rects = Vec::with_capacity(sizes.len());
    // A child the layout offers less room than it measured is measured again as shown in that room.
    let mut fit = |at: usize, within: Vec2| match (children.get_mut(at), ids.get(at)) {
        (Some(placed), Some(id)) => placed.child.measure_in(ui, *id, Proposal::Size(within)),
        _ => Vec2::ZERO,
    };
    let taken = layout.place_fitting(room, &sizes, &mut fit, &mut rects);
    let about = if open_left { Rect::from_x_y_ranges(rest.max.x..=rest.max.x, rest.y_range()) } else { rest };
    let flow = Flow::new(about, layout.mirrors() && rtl);
    for ((placed, id), rect) in children.iter_mut().zip(&ids).zip(&rects) {
        placed.response = Some(placed.child.show_at(ui, *id, flow.to_physical(*rect)));
    }
    let whole = flow.to_physical(Rect::from_min_size(room.min, taken));
    super::close_flow_start(ui.ctx(), &env);
    alloc::advance_past(ui, whole);
    whole
}
