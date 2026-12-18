//! An outline being drawn by a selection or freeform tool, and how it closes: [`OutlineDraft`].
//!
//! The Lasso, the Polygonal Lasso and the Freeform Pen, Select and Mask's Polygonal Lasso, and
//! Content-Aware Fill's and Liquify's lassos share this one state machine. It takes plain input
//! (document points, the modifiers, the zoom), so a canvas tool feeds it from its pointer and key
//! calls and paints [`points`](OutlineDraft::points) itself.

use craft_keymap::Mods;
use kurbo::{Point, Vec2};

use super::lock::{Directions, polygon_step, round_to_direction};

/// Screen points a ⇧ freehand drag travels before it locks its direction.
const LOCK_DISTANCE: f64 = 3.0;

/// The most points [`OutlineDraft`]'s close reach measures the outline's box from.
const BOX_SAMPLES: usize = 64;

/// Which tool's rules an [`OutlineDraft`] follows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DraftKind {
    /// A drag draws and the release closes; there are no straight segments and ⌥ changes nothing
    /// (Content-Aware Fill's and Liquify's Freeze lassos).
    Freehand,
    /// The Lasso and the Freeform Pen (Photoshop's): a drag draws freehand; ⌥ held after the press
    /// switches to straight segments, where each click adds a vertex and a drag draws freehand
    /// again; releasing ⌥ with the button up closes. ⌥ held at the press means subtract (the
    /// tool's operation), not straight segments, until it is released and pressed again; with
    /// nothing selected it starts straight segments at once. ⇧ puts each clicked vertex on the
    /// horizontal, vertical or 45° line through the previous one, and a draft built with
    /// [`locking_shift_drags`](OutlineDraft::locking_shift_drags) (the Freeform Pen) holds a freehand drag to one such line.
    #[default]
    Mixed,
    /// The Polygonal Lasso: each click adds a vertex, ⇧ (without ⌥) puts it in the nearest of
    /// eight directions from the last vertex, and a drag with ⌥ held draws freehand. A vertex is
    /// set where the button goes up: a drag without ⌥ carries the pressed vertex to the release,
    /// and after an ⌥ part the release sets the next vertex. ⇧ or ⌥ held at the first press sets
    /// the operation only: until it is released and pressed again it neither snaps nor draws
    /// freehand.
    Polygonal,
}

/// How near a press must be to close an outline, in screen points. The caller passes the hit
/// tokens: `size.hit.target` for `close` and `size.hit.slop` for `same_point`; a tool with its own
/// reach (Select and Mask's Polygonal Lasso closes within 6) passes its own numbers. The draft
/// divides them by [`DraftPoint::zoom`].
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct DraftReach {
    /// A press this near the first vertex closes an outline of 3 or more points (a grab: the
    /// user aims at the start).
    pub close: f64,
    /// A press this near the last vertex is the same click again and closes (a hand's jitter, not
    /// an aiming radius: a vertex placed further away is the next vertex, however short the
    /// segment).
    pub same_point: f64,
    /// `close` is a square around the first vertex, up to and including `close` on each axis,
    /// instead of a circle (the Polygonal Lasso's 7 x 7 pixel zone). See [`square`](Self::square).
    pub square: bool,
}

impl DraftReach {
    /// A reach closing within `close` screen points of the first vertex and treating a press
    /// within `same_point` of the last vertex as the same click.
    pub const fn new(close: f64, same_point: f64) -> Self {
        Self { close, same_point, square: false }
    }

    /// The same reach with the first vertex's zone a square: a press up to `close` screen points
    /// off it on both axes closes. As the round zone, the square shrinks to a quarter of the
    /// outline's narrower side on screen when that is smaller, so a small outline's corners stay
    /// vertices.
    pub const fn square(self) -> Self {
        Self { square: true, ..self }
    }
}

/// One pointer sample for an [`OutlineDraft`].
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct DraftPoint {
    /// The pointer in document units .
    pub at: Point,
    /// The modifiers held at this sample.
    pub mods: Mods,
    /// Screen points per document unit: the
    /// [`DraftReach`] radii are divided by it.
    pub zoom: f64,
}

impl DraftPoint {
    /// A sample at `at` (document units) with `mods` held, at `zoom` screen points per unit.
    pub fn new(at: Point, mods: Mods, zoom: f64) -> Self {
        Self { at, mods, zoom }
    }
}

/// What a call on an [`OutlineDraft`] did. Calls that change nothing return `None`.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum DraftEvent {
    /// A press began an outline. `intent` is the modifiers the tool resolves its operation from
    /// ([`SelectionOperation::resolve`](super::selection_op::SelectionOperation::resolve)): the press's own,
    /// with ⌥ dropped when ⌥ started straight segments because nothing was selected.
    #[non_exhaustive]
    Started {
        /// The modifiers the tool resolves its operation from.
        intent: Mods,
    },
    /// The outline or its rubber band changed: a vertex added or retracted, freehand points
    /// added, the pointer moved. The tool repaints.
    Changed,
    /// The outline is done and the draft is empty again. `points` has 3 or more points (an
    /// outline with fewer gives [`Cancelled`](Self::Cancelled) or [`ClosedLine`](Self::ClosedLine)); `straight` holds the indices of
    /// the points whose incoming segment is straight (an ⌥-click or a polygon vertex), for a path
    /// that keeps them straight (the Freeform Pen).
    #[non_exhaustive]
    Closed {
        /// The outline's points, at least 3.
        points: Vec<Point>,
        /// Indices of the points whose incoming segment is straight.
        straight: Vec<usize>,
    },
    /// A [`DraftKind::Polygonal`] outline of exactly 2 points closed (Enter, a double-click): a
    /// line that encloses no area. The Polygonal Lasso commits it as an empty selection, as the
    /// reference does; the other kinds report [`Cancelled`](Self::Cancelled) for it.
    #[non_exhaustive]
    ClosedLine {
        /// The outline's 2 points.
        points: Vec<Point>,
        /// Indices of the points whose incoming segment is straight (`[1]`, or empty for an ⌥-drag).
        straight: Vec<usize>,
    },
    /// The outline was dropped: Esc, the last vertex retracted, a document change, or a close
    /// with fewer than 3 points (2 for [`DraftKind::Polygonal`] give
    /// [`ClosedLine`](Self::ClosedLine)). The tool reports nothing to the app.
    Cancelled,
}

/// The pointer state machine of an outline being drawn, shared by every lasso.
///
/// The tool calls, per pass, in order:
/// - [`for_document`](Self::for_document) with the active document's key, before any input (an
///   outline survives neither a document change nor, through the tool's
///   [`cancel`](Self::cancel), a tool change);
/// - [`press`](Self::press), [`drag`](Self::drag) (button down), [`hover`](Self::hover) (button
///   up) and [`release`](Self::release) from the host's pointer calls, and
///   [`mods_changed`](Self::mods_changed) whenever the held modifiers change (between
///   two samples);
/// - [`close`](Self::close) on Enter or a double-click
///   (a click count of 2);
/// - [`retract`](Self::retract) on Backspace or Delete with no modifier, and on a secondary click
///   for [`DraftKind::Polygonal`], only while [`takes_retract`](Self::takes_retract) (the tool
///   keeps those keys from Edit › Clear then); the Lasso calls
///   [`retract_clicked`](Self::retract_clicked), which keeps the freehand part;
/// - [`cancel`](Self::cancel) on Esc, a tool change or the window losing focus.
///
/// Every input is in document units; the close radii are screen points ([`DraftReach`]) over the
/// sample's zoom. A point equal to the last one is not added. The draft reports what happened
/// ([`DraftEvent`]) and never touches the document: the tool turns a [`DraftEvent::Closed`] into
/// its own event (`SelectEvent::Commit`).
#[derive(Clone, Debug)]
pub struct OutlineDraft {
    kind: DraftKind,
    reach: DraftReach,
    /// The outline's points; the first is the press that began it.
    points: Vec<Point>,
    /// Indices into `points` whose incoming segment is straight.
    straight: Vec<usize>,
    /// Indices into `points` placed by a click in straight-segment mode or where ⌥ went down with the button held:
    /// the corners [`retract_clicked`](Self::retract_clicked) removes.
    clicked: Vec<usize>,
    /// Where the button last went up in straight-segment mode.
    last_release: Option<Point>,
    /// Mixed: [`retract_clicked`](Self::retract_clicked) has removed corners since the last release, so releasing ⌥
    /// closes the outline through [`last_release`](Self::last_release), as the reference application does.
    retracted: bool,
    /// The pointer's last sample: the rubber band's free end.
    cursor: Option<Point>,
    /// The primary button is down.
    down: bool,
    /// Straight segments are on (Mixed: ⌥ latched; Polygonal: always, except during an ⌥-drag).
    polygonal: bool,
    /// ⌥ was held at the press that began the outline (as the operation's key) and has not been released since.
    alt_from_press: bool,
    /// Polygonal: ⇧ was held at the press that began the outline (as the operation's key) and has not been released
    /// since, so it doesn't snap.
    shift_from_press: bool,
    /// The document key the outline began under.
    document: Option<u64>,
    /// A ⇧ freehand drag's line: where it began and the unit direction it locked to (the nearest of eight).
    lock: Option<(Point, Vec2)>,
    /// Whether ⇧ holds a freehand drag to one line (the Freeform Pen); the Lasso's ⇧ at the press adds to the
    /// selection and its drag stays free.
    locks_shift_drag: bool,
    /// Polygonal, button down: the index of the last point, the vertex that follows the pointer until the release
    /// sets it (`None` after an ⌥ part and with the button up).
    following: Option<usize>,
}

impl OutlineDraft {
    /// An empty draft following `kind`'s rules, closing within `reach`.
    pub fn new(kind: DraftKind, reach: DraftReach) -> Self {
        Self {
            kind,
            reach,
            points: Vec::new(),
            straight: Vec::new(),
            clicked: Vec::new(),
            last_release: None,
            retracted: false,
            cursor: None,
            down: false,
            polygonal: false,
            alt_from_press: false,
            shift_from_press: false,
            document: None,
            lock: None,
            locks_shift_drag: false,
            following: None,
        }
    }

    /// This draft with ⇧ holding a freehand drag to one of eight directions (see [`DraftKind::Mixed`]).
    pub fn locking_shift_drags(mut self) -> Self {
        self.locks_shift_drag = true;
        self
    }

    /// The rules this draft follows.
    pub fn kind(&self) -> DraftKind {
        self.kind
    }

    /// Changes the close radii; an open outline keeps its points.
    pub fn set_reach(&mut self, reach: DraftReach) {
        self.reach = reach;
    }

    /// Records `key` as the active document's. An open outline begun under another key is
    /// dropped ([`DraftEvent::Cancelled`]); an empty draft forgets the key it had.
    pub fn for_document(&mut self, key: u64) -> Option<DraftEvent> {
        let stale = self.is_open() && self.document.is_some_and(|d| d != key);
        self.document = Some(key);
        if stale {
            self.reset();
            return Some(DraftEvent::Cancelled);
        }
        None
    }

    /// The primary button went down at `at`; `has_selection` is whether the document has a
    /// selection (a path tool passes false: it has nothing to subtract from).
    ///
    /// - No outline: one begins at `at` ([`DraftEvent::Started`]). [`DraftKind::Mixed`]: ⌥ held
    ///   with `has_selection` false starts straight segments and drops ⌥ from the intent; ⌥ held
    ///   with a selection stays in the intent (subtract) and the outline is freehand.
    ///   [`DraftKind::Polygonal`]: the press is the first vertex (the release may carry it,
    ///   [`release`](Self::release)), and ⌥ with `has_selection` false is dropped from the intent too.
    /// - An open outline of 3 or more points: a press near the first point, or within
    ///   `reach.same_point / zoom` of the last, closes it ([`DraftEvent::Closed`]). Near the first
    ///   point is within a quarter of the narrower side of the outline's box on screen, at least 1
    ///   and at most `reach.close` screen points, so a small outline's corners stay vertices
    ///   ([`near_start`](Self::near_start): on both axes with [`DraftReach::square`]).
    /// - Otherwise, in straight-segment mode (Mixed with ⌥ latched, Polygonal): the press adds a
    ///   vertex and its index goes into [`straight`](Self::straight) ([`DraftEvent::Changed`]).
    ///   With ⇧ (Polygonal: without ⌥) the vertex goes to the nearest of eight directions from the
    ///   last vertex ([`polygon_step`]; in document space, so view rotation and mirroring do not
    ///   skew it); the first vertex is never moved. A Mixed draft's freehand points follow the same
    ///   ⇧ rule ([`drag`](Self::drag)).
    ///
    /// A point that isn't finite is ignored (`None`).
    pub fn press(&mut self, at: DraftPoint, has_selection: bool) -> Option<DraftEvent> {
        if !at.at.x.is_finite() || !at.at.y.is_finite() {
            return None;
        }
        if !self.is_open() {
            let alt_starts_straight = at.mods.alt && !has_selection;
            let intent = if alt_starts_straight { Mods { alt: false, ..at.mods } } else { at.mods };
            self.points.push(at.at);
            self.cursor = Some(at.at);
            self.down = true;
            self.polygonal = match self.kind {
                DraftKind::Freehand => false,
                DraftKind::Mixed => alt_starts_straight,
                DraftKind::Polygonal => true,
            };
            self.alt_from_press = matches!(self.kind, DraftKind::Mixed | DraftKind::Polygonal) && intent.alt;
            self.shift_from_press = self.kind == DraftKind::Polygonal && intent.shift;
            self.following = (self.kind == DraftKind::Polygonal).then_some(0);
            return Some(DraftEvent::Started { intent });
        }
        if self.kind == DraftKind::Mixed
            && let Some(closed @ DraftEvent::Closed { .. }) = self.mods_changed(at.mods)
        {
            return Some(closed);
        }
        let at = self.held(at);
        if self.hits_start(at) {
            return self.close();
        }
        if !self.polygonal {
            return None;
        }
        let vertex = self.shift_step(at);
        self.cursor = Some(vertex);
        self.down = true;
        self.following = None;
        if self.append(vertex) {
            self.straight.push(self.points.len() - 1);
            self.clicked.push(self.points.len() - 1);
            self.following = (self.kind == DraftKind::Polygonal).then(|| self.points.len() - 1);
        }
        Some(DraftEvent::Changed)
    }

    /// The pointer moved to `at` with the button down. Freehand and Mixed: the point is added
    /// (a freehand point, not in [`straight`](Self::straight)); Mixed with ⇧ places it on the
    /// horizontal, vertical or 45° line through the previous point. Polygonal: added only while ⌥
    /// is held (an ⌥-drag draws freehand); otherwise the vertex the release will set follows the
    /// pointer ([`release`](Self::release)). Returns
    /// [`DraftEvent::Changed`] when the outline or the rubber band moved.
    pub fn drag(&mut self, at: DraftPoint) -> Option<DraftEvent> {
        if !self.down {
            return self.hover(at);
        }
        if !self.is_open() || !at.at.x.is_finite() || !at.at.y.is_finite() {
            return None;
        }
        let at = self.held(at);
        let point = if self.kind == DraftKind::Polygonal && !at.mods.alt {
            self.follow(at)
        } else {
            self.following = None;
            let point = self.drag_step(at);
            self.append(point);
            point
        };
        self.cursor = Some(point);
        Some(DraftEvent::Changed)
    }

    /// Where a freehand point of `at` goes. With ⇧ held a [`locking_shift_drags`](Self::locking_shift_drags) Mixed draft's drag follows one line: once the pointer has
    /// travelled [`LOCK_DISTANCE`] screen points from the last vertex, the nearest of eight directions from there
    /// is locked and every later point is the pointer's projection onto it, however the pointer wanders, until ⇧ is
    /// released. Before the lock the point stays at the vertex. A Mixed draft that doesn't lock keeps the pointer's path
    /// under ⇧. Otherwise [`shift_step`](Self::shift_step).
    fn drag_step(&mut self, at: DraftPoint) -> Point {
        if self.kind != DraftKind::Mixed || !at.mods.shift || self.polygonal {
            self.lock = None;
            return self.shift_step(at);
        }
        if !self.locks_shift_drag {
            self.lock = None;
            return at.at;
        }
        let Some(&last) = self.points.last() else { return at.at };
        let (origin, direction) = match self.lock {
            Some(lock) => lock,
            None => {
                let delta = at.at - last;
                if delta.hypot() * at.zoom < LOCK_DISTANCE {
                    return last;
                }
                let direction = Vec2::from_angle(round_to_direction(delta.atan2(), Directions::Eight));
                *self.lock.insert((last, direction))
            }
        };
        origin + direction * (at.at - origin).dot(direction)
    }

    /// The pointer moved to `at` with the button down while the reposition key is held: the whole outline moves by the
    /// pointer's step since its last sample instead of growing, and the rubber band's free end follows. Returns
    /// [`DraftEvent::Changed`] when the outline moved.
    pub fn move_to(&mut self, at: DraftPoint) -> Option<DraftEvent> {
        if !self.down || !self.is_open() || !at.at.x.is_finite() || !at.at.y.is_finite() {
            return None;
        }
        let last = self.cursor.or_else(|| self.points.last().copied())?;
        let by = at.at - last;
        for point in &mut self.points {
            *point += by;
        }
        if let Some((origin, _)) = &mut self.lock {
            *origin += by;
        }
        self.cursor = Some(at.at);
        Some(DraftEvent::Changed)
    }

    /// `at` with the Polygonal keys held since the first press taken out: ⇧ or ⌥ that set the operation there neither
    /// snaps nor draws freehand until it is released (which this sample may show) and pressed again.
    fn held(&mut self, at: DraftPoint) -> DraftPoint {
        if self.kind != DraftKind::Polygonal {
            return at;
        }
        self.shift_from_press &= at.mods.shift;
        self.alt_from_press &= at.mods.alt;
        let mods = Mods { shift: at.mods.shift && !self.shift_from_press, alt: at.mods.alt && !self.alt_from_press, ..at.mods };
        DraftPoint { mods, ..at }
    }

    /// Where a new point of `at` goes: with ⇧, on the horizontal, vertical or 45° line through the previous point
    /// ([`polygon_step`]), for a Mixed draft's every point and a Polygonal vertex placed without ⌥; `at` itself
    /// otherwise, and for the first point.
    fn shift_step(&self, at: DraftPoint) -> Point {
        let shifted = at.mods.shift
            && match self.kind {
                DraftKind::Freehand => false,
                DraftKind::Mixed => true,
                DraftKind::Polygonal => !at.mods.alt,
            };
        match self.points.last() {
            Some(&last) if shifted => polygon_step(last, at.at),
            _ => at.at,
        }
    }

    /// Moves the vertex the release will set to `at` ([`shift_step`](Self::shift_step) from the vertex before it), adding
    /// it first after an ⌥ part; a vertex that lands on the one before it is dropped. Returns where it went.
    fn follow(&mut self, at: DraftPoint) -> Point {
        let Some(index) = self.following.filter(|&i| i + 1 == self.points.len()) else {
            let vertex = self.shift_step(at);
            if self.append(vertex) {
                self.straight.push(self.points.len() - 1);
                self.clicked.push(self.points.len() - 1);
                self.following = Some(self.points.len() - 1);
            }
            return vertex;
        };
        self.points.pop();
        let vertex = self.shift_step(at);
        if self.points.last() == Some(&vertex) {
            self.straight.retain(|&i| i < index);
            self.clicked.retain(|&i| i < index);
            self.following = None;
        } else {
            self.points.push(vertex);
        }
        vertex
    }

    /// The pointer moved to `at` with the button up: only the rubber band follows, to where a click would place the
    /// point (`shift_step`); hover moves never become vertices. [`DraftEvent::Changed`] while an outline is open.
    pub fn hover(&mut self, at: DraftPoint) -> Option<DraftEvent> {
        if !self.is_open() || !at.at.x.is_finite() || !at.at.y.is_finite() {
            return None;
        }
        let at = self.held(at);
        self.cursor = Some(self.shift_step(at));
        Some(DraftEvent::Changed)
    }

    /// The primary button went up at `at`. Freehand: closes. Mixed: closes unless straight
    /// segments are on (then the outline waits for the next click). Polygonal: without ⌥ the
    /// release sets a vertex at `at` (the pressed one, carried there; after an ⌥ part a new one),
    /// so a click without movement keeps its vertex; then the outline waits. A release that
    /// closes an outline of fewer than 3 points cancels it.
    pub fn release(&mut self, at: DraftPoint) -> Option<DraftEvent> {
        if !self.is_open() || !self.down {
            return None;
        }
        let at = self.held(at);
        self.down = false;
        self.lock = None;
        let finite = at.at.x.is_finite() && at.at.y.is_finite();
        if finite {
            self.cursor = Some(at.at);
        }
        if self.kind == DraftKind::Polygonal && finite && !at.mods.alt {
            self.cursor = Some(self.follow(at));
        }
        self.following = None;
        if self.polygonal {
            self.retracted = false;
            self.last_release = finite.then_some(at.at);
            return Some(DraftEvent::Changed);
        }
        self.close()
    }

    /// The held modifiers changed. Mixed: ⌥ pressed after the press (or pressed again after
    /// being released, when it was held at the press) turns straight segments on; with the
    /// button down the pointer's position is first added as a vertex. ⌥ released with the button
    /// up closes the outline, after [`retract_clicked`](Self::retract_clicked) through the point of the last release
    /// (the reference application's close; Backspace took it off the drawn outline but not off the close); with the
    /// button down freehand drawing goes on. Polygonal: a release
    /// of ⇧ or ⌥ held since the first press gives the key its drawing role back; nothing is reported.
    pub fn mods_changed(&mut self, mods: Mods) -> Option<DraftEvent> {
        if self.kind == DraftKind::Polygonal {
            self.held(DraftPoint::new(Point::ZERO, mods, 1.0));
            return None;
        }
        if self.kind != DraftKind::Mixed || !self.is_open() {
            return None;
        }
        if self.alt_from_press && !mods.alt {
            self.alt_from_press = false;
        }
        let was = self.polygonal;
        let now = mods.alt && !self.alt_from_press;
        if was && !now && !self.down {
            if self.retracted
                && let Some(release) = self.last_release
                && self.append(release)
            {
                self.straight.push(self.points.len() - 1);
            }
            return self.close();
        }
        if !was
            && now
            && self.down
            && let Some(cursor) = self.cursor
            && self.append(cursor)
        {
            self.clicked.push(self.points.len() - 1);
        }
        self.polygonal = now;
        (was != now).then_some(DraftEvent::Changed)
    }

    /// Removes the last vertex while [`takes_retract`](Self::takes_retract); removing the only
    /// one cancels the outline. Indices in [`straight`](Self::straight) past the end go too.
    /// `None` when the outline doesn't take a retract (the button is down, or no outline).
    pub fn retract(&mut self) -> Option<DraftEvent> {
        if !self.takes_retract() {
            return None;
        }
        if self.points.len() <= 1 {
            self.reset();
            return Some(DraftEvent::Cancelled);
        }
        self.points.pop();
        let len = self.points.len();
        self.straight.retain(|&i| i < len);
        self.clicked.retain(|&i| i < len);
        Some(DraftEvent::Changed)
    }

    /// The Lasso's retract: as [`retract`](Self::retract), except that a [`DraftKind::Mixed`] outline loses only its
    /// clicked corners, newest first. The last one goes with the freehand points drawn after it (releasing ⌥ afterwards
    /// still closes through the last release: [`mods_changed`](Self::mods_changed)); once none is left,
    /// the freehand part and the start point stay and the call changes nothing (`None`), as in the reference
    /// application. An outline that is down to its start point alone (begun in straight-segment mode with ⌥ and nothing
    /// selected, or begun freehand with no freehand point drawn before its corners) has no freehand part to keep, so
    /// its start point still cancels. The other kinds retract as [`retract`](Self::retract) does.
    pub fn retract_clicked(&mut self) -> Option<DraftEvent> {
        if self.kind != DraftKind::Mixed || !self.takes_retract() || self.points.len() <= 1 {
            return self.retract();
        }
        let corner = self.clicked.last().copied().filter(|&i| i > 0 && i < self.points.len())?;
        self.points.truncate(corner);
        self.straight.retain(|&i| i < corner);
        self.clicked.retain(|&i| i < corner);
        self.retracted = true;
        Some(DraftEvent::Changed)
    }

    /// Closes an open outline (Enter, a double-click): [`DraftEvent::Closed`] with 3 or more
    /// points, [`DraftEvent::ClosedLine`] with 2 for [`DraftKind::Polygonal`], else
    /// [`DraftEvent::Cancelled`]. `None` with no outline.
    pub fn close(&mut self) -> Option<DraftEvent> {
        if !self.is_open() {
            return None;
        }
        let points = std::mem::take(&mut self.points);
        let straight = std::mem::take(&mut self.straight);
        self.clicked.clear();
        self.reset();
        Some(match points.len() {
            3.. => DraftEvent::Closed { points, straight },
            2 if self.kind == DraftKind::Polygonal => DraftEvent::ClosedLine { points, straight },
            _ => DraftEvent::Cancelled,
        })
    }

    /// A press at `at` that ends the outline with it (the Polygonal Lasso's ⌘-click): the press's vertex
    /// (where a plain click would place it) is added as the last one and the outline
    /// closes, as [`close`](Self::close) does. A press that would close anyway (on the first or the last point) adds
    /// nothing. `None` with no outline, with the button down or for a point that isn't finite.
    pub fn close_at(&mut self, at: DraftPoint) -> Option<DraftEvent> {
        if !self.is_open() || self.down || !at.at.x.is_finite() || !at.at.y.is_finite() {
            return None;
        }
        let at = self.held(at);
        if !self.hits_start(at) {
            let vertex = self.shift_step(at);
            if self.append(vertex) {
                self.straight.push(self.points.len() - 1);
                self.clicked.push(self.points.len() - 1);
            }
        }
        self.close()
    }

    /// Opens `points` again as an outline waiting for the next click, with `straight` as its
    /// [`straight`](Self::straight) indices (those past the end are dropped), when no outline is open: a
    /// tool's undo of a close. [`DraftKind::Polygonal`] only, the one kind whose outline between clicks
    /// has no button state to restore; the modifier latches start released (the keys that began the
    /// outline were let go long before). The rubber band starts at the last point; the document key
    /// stays. `None`, changing nothing, for another kind, with an outline already open, or with no
    /// points or a point that isn't finite.
    pub fn reopen(&mut self, points: Vec<Point>, mut straight: Vec<usize>) -> Option<DraftEvent> {
        if self.kind != DraftKind::Polygonal || self.is_open() || points.is_empty() || points.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
            return None;
        }
        self.reset();
        let len = points.len();
        straight.retain(|&i| i < len);
        self.cursor = points.last().copied();
        self.points = points;
        self.straight = straight;
        self.polygonal = true;
        Some(DraftEvent::Changed)
    }

    /// Puts back the vertex [`retract`](Self::retract) took, `point`, as the outline's last, its
    /// incoming segment straight when `straight`: a tool's redo of a retracted vertex. Everything
    /// else about the open outline stays as it is, the modifier latches included. The rubber band
    /// starts at `point`. [`DraftKind::Polygonal`] only; `None`, changing nothing, for another kind,
    /// unless [`takes_retract`](Self::takes_retract), or for a point that isn't finite.
    pub fn restore(&mut self, point: Point, straight: bool) -> Option<DraftEvent> {
        if self.kind != DraftKind::Polygonal || !self.takes_retract() || !point.x.is_finite() || !point.y.is_finite() {
            return None;
        }
        if straight {
            self.straight.push(self.points.len());
        }
        self.points.push(point);
        self.cursor = Some(point);
        Some(DraftEvent::Changed)
    }

    /// Drops an open outline: [`DraftEvent::Cancelled`]; `None` with no outline.
    pub fn cancel(&mut self) -> Option<DraftEvent> {
        if !self.is_open() {
            return None;
        }
        self.reset();
        Some(DraftEvent::Cancelled)
    }

    /// The outline's points so far, in document units; empty with no outline.
    pub fn points(&self) -> &[Point] {
        &self.points
    }

    /// Indices into [`points`](Self::points) whose incoming segment is straight.
    pub fn straight(&self) -> &[usize] {
        &self.straight
    }

    /// The rubber band from the last vertex to the pointer while straight segments are on and
    /// the button is up, for the tool to paint; `None` otherwise.
    pub fn rubber_band(&self) -> Option<[Point; 2]> {
        if !self.polygonal || self.down {
            return None;
        }
        Some([*self.points.last()?, self.cursor?])
    }

    /// Whether a press at `at` would close the outline: the same test as [`press`](Self::press).
    fn hits_start(&self, at: DraftPoint) -> bool {
        if self.points.len() < 3 {
            return false;
        }
        let zoom = at.zoom.max(0.01);
        self.near_start(at) || self.points.last().is_some_and(|&last| (last - at.at).hypot() < self.reach.same_point / zoom)
    }

    /// Whether `at` is near the first vertex of an outline of 3 or more points, where a press
    /// closes it (the tool's close cursor): within the close reach ([`press`](Self::press)), a
    /// circle or, with [`DraftReach::square`], a square.
    pub fn near_start(&self, at: DraftPoint) -> bool {
        if self.points.len() < 3 {
            return false;
        }
        let zoom = at.zoom.max(0.01);
        let reach = self.close_reach(zoom) / zoom;
        let off = at.at - self.points[0];
        if self.reach.square {
            // A thousandth of a screen point over the reach, so an offset of exactly the reach counts after the
            // screen-to-document round trip in `f32` screen points.
            let reach = reach + 1e-3 / zoom;
            off.x.abs() <= reach && off.y.abs() <= reach
        } else {
            off.hypot() < reach
        }
    }

    /// The reach of a press on the first point, in screen points: a quarter of the narrower side of the outline's
    /// box on screen, at least 1 and at most `reach.close`, so the corners of a small outline stay vertices. The box
    /// is measured from at most [`BOX_SAMPLES`] of the points.
    fn close_reach(&self, zoom: f64) -> f64 {
        let step = self.points.len().div_ceil(BOX_SAMPLES).max(1);
        let Some(&first) = self.points.first() else { return self.reach.close };
        let bounds = self.points.iter().step_by(step).fold(kurbo::Rect::from_points(first, first), |rect, &p| rect.union_pt(p));
        let narrow = bounds.width().min(bounds.height()) * zoom;
        // `max` then `min`, not `clamp`: a reach under 1 point would make `clamp` panic.
        (narrow / 4.0).max(1.0).min(self.reach.close)
    }

    /// Whether an outline is open.
    pub fn is_open(&self) -> bool {
        !self.points.is_empty()
    }

    /// Whether the primary button is down on an open outline.
    pub fn is_down(&self) -> bool {
        self.down && self.is_open()
    }

    /// Whether [`retract`](Self::retract) acts: an outline is open and the button is up (between
    /// clicks). A freehand stroke with the button held is never retracted.
    pub fn takes_retract(&self) -> bool {
        self.is_open() && !self.down
    }

    /// Adds `p` unless it equals the last point; whether it was added.
    fn append(&mut self, p: Point) -> bool {
        if self.points.last() == Some(&p) {
            return false;
        }
        self.points.push(p);
        true
    }

    /// Back to an empty draft (the document key stays).
    fn reset(&mut self) {
        self.points.clear();
        self.straight.clear();
        self.clicked.clear();
        self.last_release = None;
        self.retracted = false;
        self.cursor = None;
        self.down = false;
        self.polygonal = false;
        self.alt_from_press = false;
        self.shift_from_press = false;
        self.lock = None;
        self.following = None;
    }
}
