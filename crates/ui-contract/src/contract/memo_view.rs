//! `MemoView`: a view the framework runs only when one of its inputs changed, and otherwise adds again as its last run
//! left it.

use super::lazy::{Lazy, Shown};
use super::memo::{MemoKey, MemoProps};
use crate::runtime::env::{Env, Shrink};
use crate::runtime::shift::Shift;
use egui::Ui;
use std::fmt;
use std::hash::Hash;
use std::sync::Arc;

/// A memoized view: its content is a `fn`, which captures nothing, and its props ([`MemoProps`]) are its only input
/// besides the `Ui`, so the framework sees every input it reads. While its props key equals the key of its last run,
/// it adds that run again (paint, widgets, accessibility nodes, focus stops and the other per-pass
/// registrations) and returns what that run returned. It runs in a pass where its key differs, or where any of these
/// holds:
/// - the pointer is over it or an overlay layer it shows, or was in its last run, a press started on either, or one of
///   its widgets is dragged, or was;
/// - the focus moved into, out of or within it, or, while the focus is in it, a key, text, IME, clipboard or AccessKit
///   event came or the window lost the focus;
/// - an intent of the pass is routed to a component in it (an AccessKit request on one of its nodes);
/// - an animation in it is not at its end, a texture it shows is still loading, something in it asked for a repaint
///   (`frame::request_repaint`), or a wake time it asked for came;
/// - a bound value, inspection record or command state it read changed;
/// - its place differs from its last run (see below), or the shown life of a component it showed ended;
/// - it shows an overlay layer and a press came anywhere, a close waits for the layer, or the layers or the window's
///   safe rect changed;
/// - its last run asked for a discard pass or did something a replay cannot repeat (paint on a layer that is neither
///   its own nor an overlay it shows, a window of another viewport).
///
/// An overlay it shows is part of its run: a replay shows the layer again, with its paint, widgets, nodes, focus scope
/// and layer stack entry, at the place of the run. A view that shows one replays only at the room and clip it ran in.
///
/// Input elsewhere in the window and repaint requests outside it do not run it: what they change in the data it shows
/// reaches it through its props.
///
/// A run that ran in an earlier pass of the same frame is replayed too, when nothing it read was edited after it
/// started and it asked for no discard pass: a discard pass that another view's new size asked for replays every view
/// that did not change.
///
/// The key is the props type, the `fn` and every input the props feed. What a run paints and returns comes from its
/// own state, the props as the run found them and wrote them on its way. A run that writes through its props (a
/// `&mut Tracked<T>` model, a [`Bind`](super::Bind)) moves its key: its record keeps the key from before the run, so the
/// view runs once more, reads the written value, and replays from then on. A write costs one more run, never a stale
/// replay.
///
/// Its other inputs are the framework's, and each reaches the key or the settled test:
/// - its place: the room it is given, the clip, the layer, the layout, the scale, the scope's style inputs (tokens,
///   theme, density, direction, language, window active) and the flow of the body around it (whether that body is a
///   content-sized or a given column, the axes it sizes from its content, the axis it shares among the children that
///   fill it, a least measure, the axes a scroll leaves unbounded, a beside label's cell, whether its leaves fit the
///   room, whether it starts that body's flow and the gap a `Stack` body leaves before it), compared for every view and
///   for each kind of run on its own;
/// - what the scope around it hands down beyond those (enabled, read-only, size, ink, the command chain, motion,
///   eagerly keyed app values, and the rest of `Scoped::memo_scope_key`), in the key. Resize geometry enters the key
///   when a real or sizing run read the corresponding value. Discovered reads complete the stored geometry key
///   without retaking the props key. Absent reads are retained too, so installing a value runs its readers;
/// - the framework inputs it reads outside its props (`runtime::inputs`: the modifiers, the pointer, the keys held, the
///   window facts, the keyboard layout, the keymap, a drag, the focus, the open layers, the requests to collections,
///   the scroll view of a nested `Lazy`): a change of one runs only the views that read it;
/// - the widths of the shared columns its content read (a `FieldGroup`'s label column, a number field's value column):
///   a column the pass measured at another width runs it;
/// - the clock, read through `frame::stepped_clock`: the view runs at the next step;
/// - commands sent to a command scope instance inside it: it runs while one waits;
/// - whether an inspected region is open around it (`runtime::inspect`), since only a run inside a region records
///   the steps a replay adds to it.
///
/// Its key is also its content's version: a container inside measures under it, so a run with a new key measures its
/// bodies afresh, in the first pass, instead of taking what they measured under the last key. A run with the same key
/// (input reached it) takes those measures. A key that holds an input it cannot follow (`changes_every_pass`) gives
/// no version: the containers inside measure as outside any view. A view whose content changes its values every pass
/// in a layout that stays (a bar's live number fields during a drag) gives its own content version instead
/// ([`layout_version`](Self::layout_version)).
///
/// Its content is a layout room of its own, as a pane's is: the flow of the body around it (a column's sweep, a grid's
/// cursor) does not reach in, so the room it is given reaches it only through its place. Its direct children go on with
/// the flow the view stands in: the first one starts that flow when the view does, and each one keeps the gap a `Stack`
/// body leaves before the view, so a section shown in the view stands where it stands shown without it. In a `Grid`
/// cell they take the cell's width, and the view sits at the middle of its cell under `CellAlign::Center`, by the whole
/// pixel, as a line shown there without the view does. In a wrapping `Row` the view goes on the next line when it does
/// not fit the rest of its line, and makes its line at least as tall as itself; while all its direct children stay on
/// the content's first line, they take the height of that line, at its middle when they are one line, as they do shown
/// in the row without the view. To the body around it the view is one unit, sized by its content's measure. In a
/// shrinking `Row` it is a unit the row narrows
/// as it narrows a body unit: from what its content takes in no room down to what it takes with every leaf at its
/// least. When the row narrows it, the width the row gives it is the room of its place; otherwise it shows as in no
/// room, in the row's flow region. Its leaves fit the view's room, as they fit the room of a `Stack` the view is shown
/// in. The shared columns of the body around it do reach in: its labelled rows read and widen them as rows shown
/// without the view do, and a measuring run that replays the view widens them again by what its run reported, so a
/// column is as wide as its widest row whichever rows run.
///
/// In a `Stack` or `Row` body that shares its height or width among the children that fill it, a view whose content
/// fills that axis (a direct child of the content given it to fill, as a fill-width bar in a shell slot) holds those
/// children: each such child is one of them, as shown without the view, which the body counts with its weight and gives
/// its share, so a new share runs the view. Which axis its content filled is kept with its measure, with the sum of
/// those children's weights. In a shrinking
/// `Row` that does not share its width, its content sizes from its content along x: a child that fills there takes its
/// measured width.
///
/// What `show` returns holds layout facts only (a size, a rect, which part took the room). A replay returns the kept
/// value again, moved with the record when the room moved (`Shift`), so an event returned through it would arrive once
/// per pass. Events leave a view through an [`Outbox`] in its
/// props (picks, closes, drags: what its components report in the pass), its bindings, its `Tracked` writes or
/// commands. A measuring pass that takes the kept extent returns the kept value of the real run.
///
/// `show` is a `fn`: a closure that captures does not build.
///
/// ```compile_fail,E0308
/// # extern crate craft_ui_contract as craft_ui;
/// use craft_ui::contract::MemoView;
/// fn view(ui: &mut egui::Ui, count: u32) {
///     MemoView::new("count", (), move |_: &mut (), ui: &mut egui::Ui| {
///         ui.label(count.to_string());
///     })
///     .show(ui);
/// }
/// ```
///
/// ```
/// # extern crate craft_ui_contract as craft_ui;
/// use craft_ui::contract::MemoView;
/// fn view(ui: &mut egui::Ui, count: u32) -> Option<f32> {
///     MemoView::new("count", count, |count: &mut u32, ui: &mut egui::Ui| ui.label(count.to_string()).rect.width()).show(ui)
/// }
/// ```
#[must_use]
pub struct MemoView<P, R> {
    lazy: Lazy,
    props: P,
    show: fn(&mut P, &mut Ui) -> R,
    /// The content version the bodies inside measure under, in place of the key ([`layout_version`](Self::layout_version)).
    layout: Option<u64>,
}

impl<P: MemoProps, R: Clone + PartialEq + Shift + Send + Sync + 'static> MemoView<P, R> {
    /// The view `id` showing `props` through `show`. The id is unique as a `Lazy` key is: among the memoized views and
    /// `Lazy` children of the scroll area the view is in, nested containers included, or among those of its parent `Ui`
    /// outside every scroll area. A second view with its id in one pass is reported (a debug assertion, as for other
    /// duplicate ids).
    pub fn new(id: impl Hash, props: P, show: fn(&mut P, &mut Ui) -> R) -> MemoView<P, R> {
        MemoView { lazy: Lazy::new(id, 0.0), props, show, layout: None }
    }

    /// The bodies inside measure under `version` instead of the view's key: a run with a new key and the same
    /// `version` takes what they measured in the last run instead of measuring them again first. It is for content
    /// whose values change while its layout stays, as a bar's live number fields during a drag: `version` holds what
    /// decides the layout (which controls show, and how), not the values. When a run with the same `version` lays out
    /// differently after all, its real run finds that and asks for the frame's discard pass, which measures it again.
    pub fn layout_version(mut self, version: u64) -> Self {
        self.layout = Some(version);
        self
    }

    /// Shows the view in a scroll area as outside one: out of view it still runs or replays, its focus stops and
    /// accessibility nodes stay registered, and `show` returns a value. A toolbar that scrolls shows each button's view
    /// this way.
    pub fn shown_out_of_view(mut self) -> Self {
        self.lazy.culls = false;
        self
    }

    /// Runs the view in a child `Ui` placed in flow in `ui`, or adds its last run again. Returns what the run returned,
    /// the kept value when it replayed; `None` only when it is out of view in a scroll area. A measuring run that
    /// replays returns the kept real run's value, laid out in that run's room and flow: code that measures sizes from
    /// the extent the view takes in `ui`, never from rects in the value.
    pub fn show(self, ui: &mut Ui) -> Option<R> {
        let ctx = ui.ctx().clone();
        crate::runtime::pass_state::in_tree(&ctx, || self.show_in_tree(ui))
    }

    fn show_in_tree(self, ui: &mut Ui) -> Option<R> {
        let MemoView { lazy, mut props, show, layout } = self;
        let ctx = ui.ctx().clone();
        // In the counting sweep of a shrinking row the view reports what it takes in no room, as a leaf there does. Once
        // the row knows the share of its children that fill it, those in the view measure in the room their share
        // leaves them, as shown without the view (`Scoped::start_view_room`).
        let env = Env::of(ui);
        let sharing = env.shares() == Some(craft_behavior::Axis::X) && env.fill_share.is_some();
        let (env, unbounded) = if matches!(env.shrink, Some(Shrink::Count(_))) && !sharing {
            let env = env.derive_local(|scoped| scoped.unbounded.0 = true);
            let installed = Env::install_for(ui, env.clone());
            (env, Some(installed))
        } else {
            (env, None)
        };
        let id = lazy.id(ui, &env);
        let reads = crate::runtime::lazy::app_value_reads(&ctx, id);
        let (key, geometry, follows) = Self::key(&ctx, &env, &reads, &props, show);
        let on_line = super::lazy::children_on_line(&ctx, &env, id, ui.is_sizing_pass());
        let wrap_line = crate::layout::view_line(ui, &env, id);
        let cell = crate::layout::view_cell(ui, &env, id);
        let shown = lazy.run_keyed((ui, env.clone()), std::any::type_name::<P>(), crate::runtime::lazy::Key::Memo(key, geometry), |ui, run| {
            // The content is a layout room of its own: the flow of the body around it does not reach in. It keeps how
            // that body sizes from its content, whether its leaves fit their room and which axis it shares among the
            // children that fill it (`Scoped::start_view_room`), so the view takes what its content used there, as the
            // same content shown without the view would.
            // Its direct children go on with the flow the view stands in (`layout::open_view_flow`), and take the width
            // of the `Grid` cell it takes (`layout::view_cell`). A filling child also takes the settled grid row.
            // While the children stay on their first line they take the wrapping row's line height (`layout::view_line`).
            // Its key is its content's version, or the layout version it was given: a body inside measures under it
            // (`Scoped::view_version`).
            let flow = crate::layout::open_view_flow(&ctx, &env, id);
            let installed = Env::install_for(
                ui,
                env.derive_local(|scoped| {
                    scoped.start_view_room(id, (flow, cell, wrap_line), crate::layout::view_fill_axis(&ctx, &env), on_line);
                    scoped.view_version = match layout {
                        Some(layout) => Some(u128::from(layout)),
                        None if env.values.has_read_keys() => {
                            let mut version = MemoKey::of_view(&ctx);
                            version.write(&key.to_le_bytes());
                            env.values.read_key(&mut version, None);
                            (follows && version.follows()).then(|| version.finish())
                        }
                        None => follows.then_some(key),
                    };
                }),
            );
            let out = show(&mut props, ui);
            Env::restore(&ctx, installed);
            run.output = Some(Arc::new(out.clone()));
            #[cfg(feature = "testing")]
            {
                run.same_output = Some(crate::runtime::audit::same::<R>);
            }
            out
        });
        if let Some(installed) = unbounded {
            Env::restore(&ctx, installed);
        }
        // The run around this view depends on the geometry the view's kept runs read. A run in this pass replaced the
        // last one, so what only that one read no longer counts.
        let reads = if matches!(shown, Shown::Ran(_)) { crate::runtime::lazy::app_value_reads(&ctx, id) } else { reads };
        crate::runtime::replay::note_app_values(&ctx, &reads);
        match shown {
            Shown::Ran(out) => Some(out),
            // A replay at another place moves what the run returned with its record.
            Shown::Replayed(kept, shift) => {
                kept.and_then(|kept| kept.downcast_ref::<R>().map(|out| if shift.is_none() { out.clone() } else { out.shifted(&shift) }))
            }
            Shown::OutOfView => None,
        }
    }

    /// The key of `props` shown through `show` in the scope `env`: the props type, the `fn`'s address, the props' inputs
    /// and what the scope hands down beyond its style inputs (`Scoped::memo_scope_key`), with a separate key for
    /// geometry its kept runs read (`reads`). Two `fn`s the compiler merged into one address differ in their props type
    /// or show the same. Returns those two keys and whether both follow every input they hold (`MemoKey::follows`).
    fn key(ctx: &egui::Context, env: &Env, reads: &[std::any::TypeId], props: &P, show: fn(&mut P, &mut Ui) -> R) -> (u128, u128, bool) {
        let mut key = MemoKey::of_view(ctx);
        key.feed_hash(&P::identity());
        key.write(&(show as usize).to_le_bytes());
        // A run inside an inspected region records the steps that a replay adds to the region.
        key.write(&[u8::from(crate::runtime::inspect::recording(ctx))]);
        let (scope, scope_follows) = env.memo_scope_key(ctx);
        key.write(&scope.to_le_bytes());
        let mut geometry = MemoKey::of_view(ctx);
        env.geometry_key(&mut geometry, reads);
        props.key(&mut key);
        #[cfg(feature = "testing")]
        crate::runtime::measure::count_memo_key_bytes(ctx, key.bytes() + geometry.bytes());
        (key.finish(), geometry.finish(), scope_follows && key.follows() && geometry.follows())
    }
}

/// The events a memoized view's run sends to the code around it, in the pass it runs: what its components reported (a
/// pick, a close, a drag that started). A run sends; a replay sends nothing. That is complete, because input reaches
/// only a view it engages (the pointer over it, focus in it, a held press, an intent routed to it), and an engaged view
/// runs. The view cannot read what it sent, so an outbox is no input and feeds nothing into the key.
///
/// ```
/// # extern crate craft_ui_contract as craft_ui;
/// use craft_ui::contract::{MemoProps, MemoView, Outbox};
/// #[derive(MemoProps)]
/// struct Row<'a> {
///     title: &'a str,
///     clicked: Outbox<'a, ()>,
/// }
/// fn row(props: &mut Row<'_>, ui: &mut egui::Ui) {
///     if ui.button(props.title).clicked() {
///         props.clicked.send(());
///     }
/// }
/// fn view(ui: &mut egui::Ui) -> bool {
///     let mut clicked = Vec::new();
///     let _ = MemoView::new("row", Row { title: "Open", clicked: Outbox::new(&mut clicked) }, row).show(ui);
///     !clicked.is_empty()
/// }
/// ```
pub struct Outbox<'a, E> {
    sent: &'a mut Vec<E>,
}

impl<'a, E> Outbox<'a, E> {
    /// An outbox whose events go into `sent`, after what it holds.
    pub fn new(sent: &'a mut Vec<E>) -> Outbox<'a, E> {
        Outbox { sent }
    }

    /// Sends `event`.
    pub fn send(&mut self, event: E) {
        self.sent.push(event);
    }
}

impl<E> fmt::Debug for Outbox<'_, E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Outbox").field("sent", &self.sent.len()).finish()
    }
}

/// An outbox feeds nothing: the view only writes it.
impl<E> MemoProps for Outbox<'_, E> {
    fn key(&self, _: &mut MemoKey) {}
}

#[cfg(all(feature = "testing", any(test, feature = "suite")))]
pub(crate) mod tests {
    use crate::contract::MemoView;
    use crate::runtime::lock_keys::{caps_lock, queried};
    use crate::runtime::windows::WindowHost;
    use crate::testing::{Frames, MemoRun, last_pass_memo_runs, trial};

    #[trial]
    fn pruning_closed_owners_keeps_another_windows_memo_invalidation() {
        use crate::runtime::memory::{end_and_prune_owner, register_owner, unique, with_shown};
        use crate::testing::{last_frame_memo_runs, layout};
        use egui::{Ui, Vec2};

        fn editor(_: &mut (), ui: &mut Ui) -> bool {
            let owner = unique("editor");
            register_owner(ui.ctx(), owner);
            let side = crate::runtime::env::Env::of(ui).tokens.size.control.md;
            layout::allocate(ui, Vec2::splat(side));
            with_shown(ui.ctx(), owner, owner, |draft: &mut bool| *draft)
        }

        let mut frames = Frames::new();
        let owner = unique("editor");
        let show = |ui: &mut Ui| MemoView::new("view", (), editor).show(ui);
        frames.frame(vec![], |ui| with_shown(ui.ctx(), owner, owner, |draft: &mut bool| *draft = true));
        frames.idle(3, |ui| assert_eq!(show(ui), Some(true)));
        assert!(last_frame_memo_runs(&frames.ctx).iter().any(|(_, _, run)| *run == MemoRun::Replayed));

        end_and_prune_owner(&mut frames, owner);
        frames.frame(vec![], |ui| assert_eq!(show(ui), Some(false), "reopening the editor must not replay the discarded draft"));
    }

    #[trial]
    fn memoized_key_readers_leave_caps_lock_unqueried() {
        let mut frames = Frames::new();
        for _ in 0..3 {
            frames.frame(vec![], |ui| {
                MemoView::new("key reader", (), |_, ui| crate::runtime::keys::keyed(ui.ctx())).show(ui);
            });
        }
        assert!(last_pass_memo_runs(&frames.ctx).iter().any(|(_, _, run)| *run == MemoRun::Replayed));
        assert!(!queried(&frames.ctx), "neither recording nor replaying needs the platform lock state");
    }

    #[trial]
    fn nested_lock_readers_replay_until_the_lock_changes() {
        let mut frames = Frames::new();
        let host = WindowHost::of(&frames.ctx);
        for on in [false, true, false] {
            host.set_caps_lock(Some(on));
            for _ in 0..3 {
                frames.frame(vec![], |ui| {
                    let lock = MemoView::new("outer", (), |_, ui| MemoView::new("inner", (), |_, ui| caps_lock(ui.ctx())).show(ui)).show(ui);
                    assert_eq!(lock.flatten(), Some(on));
                });
            }
            assert!(last_pass_memo_runs(&frames.ctx).iter().any(|(_, _, run)| *run == MemoRun::Replayed));
        }
    }
}
