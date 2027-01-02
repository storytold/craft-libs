//! Where windows go on the desktop: where a saved window opens ([`place`]), which monitor a window is on, and where
//! the next window of a cascade opens.
//!
//! Units. Sizes and `NormalRect`s are logical points at interface zoom 1, so a window saved while the user ran the
//! interface at 150 % does not open smaller each launch. Positions are physical pixels in the desktop's coordinate
//! space, as [`Monitor`]s are. Cascades work in the points of one window.

use craft_host::target::Os;
use emath::{Rect, Vec2, pos2, vec2};
use serde::{Deserialize, Serialize};

use crate::monitor::{Monitor, MonitorKey};

/// How much of the window's top strip must lie on one monitor, in points on each axis, for the
/// user to still be able to grab it.
const BAR: f32 = 64.0;
const MAX_POINTS: f32 = 100_000.0;

/// Points a monitor without a known work area loses to the taskbar, Dock or menu bar, per axis.
const SCREEN_ROOM: [f32; 2] = [0.0, 48.0];

/// A rectangle in logical points at zoom 1: top-left corner and size.
///
/// `pos` is `Placement::position_px` divided by `Placement::scale`; it is informational, and
/// `[0, 0]` when the position is unknown.
#[derive(Clone, Copy, Debug, PartialEq, Default, Serialize, Deserialize)]
#[non_exhaustive]
pub struct NormalRect {
    /// Top-left corner in points.
    pub pos: [f32; 2],
    /// Width and height in points.
    pub size: [f32; 2],
}

/// What to remember about a window, and what [`place`] returns for the app to open it with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Placement {
    /// The last window state that was neither maximized nor full screen.
    pub normal: NormalRect,
    /// Outer top-left corner in physical pixels; `None` where the platform does not tell (Wayland).
    #[serde(default)]
    pub position_px: Option<[i32; 2]>,
    /// Physical pixels per point of the monitor the window was on, without interface zoom.
    #[serde(default = "one")]
    pub scale: f32,
    /// The interface zoom factor while saving. Informational: `normal` is already at zoom 1.
    #[serde(default = "one")]
    pub zoom: f32,
    /// The window was maximized.
    #[serde(default)]
    pub maximized: bool,
    /// The window was full screen.
    #[serde(default)]
    pub fullscreen: bool,
    /// The monitor the window was on, if known.
    #[serde(default)]
    pub monitor: Option<MonitorKey>,
}

impl Placement {
    /// A window of `size` points, position unknown, on a monitor of `scale`, not maximized.
    pub fn new(size: [f32; 2], scale: f32) -> Self {
        make(size, None, scale, 1.0, None)
    }

    /// The record with out-of-range numbers repaired, or `None` when its size is no size.
    pub fn repaired(&self) -> Option<Placement> {
        if !self.normal.size.iter().all(|v| in_points(*v)) {
            return None;
        }
        let mut s = self.clone();
        if !s.normal.pos.iter().all(|v| v.is_finite()) {
            s.normal.pos = [0.0; 2];
        }
        if !(s.scale.is_finite() && s.scale > 0.0 && s.scale <= 16.0) {
            s.scale = 1.0;
        }
        if !(s.zoom.is_finite() && (0.1..=10.0).contains(&s.zoom)) {
            s.zoom = 1.0;
        }
        Some(s)
    }

    /// The outer top-left corner in desktop points at the saved scale, where the position is known.
    pub fn position(&self) -> Option<[f32; 2]> {
        let scale = self.scale.max(f32::EPSILON);
        self.position_px.map(|p| p.map(|v| v as f32 / scale))
    }

    /// The saved outer top-left corner to move the opened window to on `os`, where the position is known.
    ///
    /// On macOS it is in desktop points ([`position`](Self::position)): AppKit lays out every display in points, and
    /// winit converts a position in pixels at the scale of the display the window is on when it moves, so a window
    /// saved on a scale 1 display beside a scale 2 one would land at half its position. Elsewhere it is the saved
    /// desktop pixels.
    pub fn outer_position(&self, os: Os) -> Option<OuterPosition> {
        match os {
            Os::Mac => self.position().map(OuterPosition::Points),
            _ => self.position_px.map(OuterPosition::Pixels),
        }
    }

    /// The record as if it was saved on a display of `scale`: the desktop point the saved position is at stays, so
    /// the pixel position and the scale change. For macOS, where a listing of monitors that all have one scale holds
    /// their positions in pixels at that scale, while a position saved on a display of another scale is in pixels at
    /// that one. A `scale` or a saved scale that is no scale (as [`repaired`](Self::repaired) reads it) leaves the record
    /// as it is.
    pub fn at_scale(&self, scale: f32) -> Placement {
        let valid = |scale: f32| scale.is_finite() && scale > 0.0 && scale <= 16.0;
        if !(valid(scale) && valid(self.scale)) {
            return self.clone();
        }
        let factor = f64::from(scale) / f64::from(self.scale);
        let position_px = self.position_px.map(|p| p.map(|v| (f64::from(v) * factor).round() as i32));
        Placement { position_px, scale, ..self.clone() }
    }
}

/// A window's outer top-left corner in the space the platform moves windows in ([`Placement::outer_position`]).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum OuterPosition {
    /// Desktop points (macOS).
    Points([f32; 2]),
    /// Desktop physical pixels.
    Pixels([i32; 2]),
}

fn one() -> f32 {
    1.0
}

/// What the app wants when nothing (usable) is saved, and how the platform behaves.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Defaults {
    /// Size of a first window, in points.
    pub size: [f32; 2],
    /// The smallest window, in points. Yields to a monitor smaller than this.
    pub min: [f32; 2],
    /// Points a monitor loses to the taskbar, Dock or menu bar, per axis.
    pub screen_room: [f32; 2],
    /// Restore full screen. Off by default: most apps open as a window.
    pub restore_fullscreen: bool,
    /// The platform hides window positions (Wayland): none is applied or returned.
    pub no_position: bool,
}

impl Defaults {
    /// Defaults for a first window of `size` points and a minimum of `min` points.
    pub fn new(size: [f32; 2], min: [f32; 2]) -> Self {
        Self { size, min, screen_room: SCREEN_ROOM, restore_fullscreen: false, no_position: false }
    }

    /// Set the room a monitor loses to the taskbar, Dock or menu bar.
    pub fn with_screen_room(mut self, room: [f32; 2]) -> Self {
        self.screen_room = room;
        self
    }

    /// Set whether full screen is restored.
    pub fn with_restore_fullscreen(mut self, on: bool) -> Self {
        self.restore_fullscreen = on;
        self
    }

    /// Set whether the platform hides window positions.
    pub fn with_no_position(mut self, on: bool) -> Self {
        self.no_position = on;
        self
    }
}

impl Monitor {
    fn safe_scale(&self) -> f32 {
        if self.scale.is_finite() && self.scale > 0.0 { self.scale } else { 1.0 }
    }

    fn points(&self) -> [f32; 2] {
        self.size_px.map(|s| s as f32 / self.safe_scale())
    }

    /// Position and size in pixels of the area windows may use.
    fn bounds(&self) -> ([i32; 2], [u32; 2]) {
        self.work_px.unwrap_or((self.pos_px, self.size_px))
    }

    /// Size in points of the area windows may use: the work area, else the monitor less `room`.
    fn usable(&self, room: [f32; 2]) -> [f32; 2] {
        let s = self.safe_scale();
        match self.work_px {
            Some((_, size)) => size.map(|v| (v as f32 / s).max(1.0)),
            None => {
                let p = self.points();
                std::array::from_fn(|i| (p[i] - room[i].max(0.0)).max(1.0))
            }
        }
    }

    /// `pos` moved the least that puts a window of `size` points fully in the usable area.
    fn keep_on(&self, pos: [i32; 2], size: [f32; 2]) -> [i32; 2] {
        let (bpos, bsize) = self.bounds();
        std::array::from_fn(|i| {
            let lo = i64::from(bpos[i]);
            let win = (f64::from(size[i]) * f64::from(self.safe_scale())).round() as i64;
            let hi = (lo + i64::from(bsize[i]) - win).max(lo);
            i32::try_from(i64::from(pos[i]).clamp(lo, hi)).unwrap_or(bpos[i])
        })
    }

    /// Area in points of the window's top strip (full width, up to 64 pt tall) lying on this
    /// monitor, if at least min(width, 64) × min(height, 64) pt of it does. A few pixels of slack
    /// absorb Windows' snapped offset of about -7 px.
    fn bar_overlap(&self, pos: [i32; 2], size: [f32; 2]) -> Option<f32> {
        const SLACK_PX: f64 = 8.0;
        let s = f64::from(self.safe_scale());
        let strip = [size[0], size[1].min(BAR)];
        let need = [size[0].min(BAR), size[1].min(BAR)];
        let mut got = [0.0f64; 2];
        for i in 0..2 {
            let a0 = f64::from(pos[i]);
            let a1 = a0 + f64::from(strip[i]) * s;
            let b0 = f64::from(self.pos_px[i]);
            let b1 = b0 + f64::from(self.size_px[i]);
            got[i] = (a1.min(b1) - a0.max(b0)).max(0.0);
        }
        (0..2).all(|i| got[i] + SLACK_PX >= f64::from(need[i]) * s).then(|| (got[0] / s * got[1] / s) as f32)
    }
}

/// Size no bigger than `room` and no smaller than `min` unless `room` is.
fn fit(size: [f32; 2], room: [f32; 2], min: [f32; 2]) -> [f32; 2] {
    std::array::from_fn(|i| size[i].min(room[i]).max(min[i].min(room[i])).max(1.0))
}

/// `size` at least `min` and at most the monitor's usable area less `frame`; the cap wins over the minimum.
/// All in points; `frame` is the window's decoration around the size.
pub fn capped(size: Vec2, monitor: &Monitor, frame: Vec2, min: Vec2) -> Vec2 {
    let usable = monitor.usable(SCREEN_ROOM);
    let room = [usable[0] - frame.x.max(0.0), usable[1] - frame.y.max(0.0)];
    let [x, y] = fit([size.x, size.y], room, [min.x, min.y]);
    vec2(x, y)
}

fn in_points(v: f32) -> bool {
    v.is_finite() && (1.0..=MAX_POINTS).contains(&v)
}

fn make(size: [f32; 2], pos_px: Option<[i32; 2]>, scale: f32, zoom: f32, monitor: Option<MonitorKey>) -> Placement {
    let pos = pos_px.map_or([0.0, 0.0], |p| p.map(|v| v as f32 / scale));
    Placement { normal: NormalRect { pos, size }, position_px: pos_px, scale, zoom, maximized: false, fullscreen: false, monitor }
}

/// Where a window opens: `saved` kept on a connected monitor, else the default size on `home`
/// (index into `monitors` of the monitor the system opens it on; the one at the origin, else the
/// first, when `None`).
///
/// - Nothing saved, or a saved size that is no size: [`Defaults::size`] fitted to the usable area of `home`;
///   maximized when the monitor is too small for it. The position is left to the system.
/// - The saved size is points at zoom 1 and is not scaled by `zoom`.
/// - `normal` is kept as saved while `maximized`; only the flag says it was maximized.
/// - Off screen: when less than 64×64 pt of the window's top strip lies on any one monitor, the
///   window moves to its saved monitor, else the one [`monitor_of`] finds for it, else the primary.
/// - The size is clamped to the usable area of the monitor it lands on and to `min`. A window laid across two or
///   more monitors that cover all of it between them (a few pixels of slack aside) keeps its saved place instead,
///   with its size raised to `min` and, on each axis it lies inside a monitor on, clamped to that monitor's usable
///   size.
/// - A different `scale` than saved is taken from the monitor; the size stays in points.
/// - [`Defaults::no_position`]: no position in, none out.
/// - Full screen comes back only with [`Defaults::restore_fullscreen`].
/// - Without monitors (the platform lists none) nothing can be checked: the saved geometry is kept,
///   with the size raised to `min`.
pub fn place(saved: Option<&Placement>, monitors: &[Monitor], home: Option<usize>, d: &Defaults) -> Placement {
    place_with_monitor(saved, monitors, home, d).0
}

/// [`place`], with the monitor of `monitors` that the window lands on: `None` where the platform lists none.
pub fn place_with_monitor<'m>(
    saved: Option<&Placement>,
    monitors: &'m [Monitor],
    home: Option<usize>,
    d: &Defaults,
) -> (Placement, Option<&'m Monitor>) {
    let saved = saved.and_then(Placement::repaired);
    let primary = monitors.iter().find(|m| m.pos_px == [0, 0]).or(monitors.first());
    let home = home.and_then(|i| monitors.get(i)).or(primary);
    match (saved, home) {
        (None, None) => (make(fit(d.size, [MAX_POINTS; 2], d.min), None, 1.0, 1.0, None), None),
        (None, Some(h)) => (first_launch(h, d), Some(h)),
        (Some(s), None) => {
            let size = fit(s.normal.size, [MAX_POINTS; 2], d.min);
            let pos = if d.no_position { None } else { s.position_px };
            (
                Placement { maximized: s.maximized, fullscreen: s.fullscreen && d.restore_fullscreen, ..make(size, pos, s.scale, s.zoom, s.monitor) },
                None,
            )
        }
        (Some(s), Some(h)) => {
            let (placement, monitor) = restore(&s, monitors, h, primary.unwrap_or(h), d);
            (placement, Some(monitor))
        }
    }
}

fn first_launch(home: &Monitor, d: &Defaults) -> Placement {
    let usable = home.usable(d.screen_room);
    let too_small = (0..2).any(|i| d.size[i] > usable[i]);
    let size = fit(d.size, usable, d.min);
    Placement { maximized: too_small, ..make(size, None, home.safe_scale(), 1.0, Some(home.key.clone())) }
}

fn restore<'m>(s: &Placement, monitors: &'m [Monitor], home: &'m Monitor, primary: &'m Monitor, d: &Defaults) -> (Placement, &'m Monitor) {
    let size = s.normal.size;
    let saved_pos = if d.no_position { None } else { s.position_px };
    let by_key = || s.monitor.as_ref().and_then(|k| monitors.iter().find(|m| &m.key == k));

    let mut visible = false;
    let target = match saved_pos {
        Some(p) => {
            // On mixed-DPI desktops pixel ranges overlap; the saved monitor decides first.
            let shown = monitors
                .iter()
                .filter_map(|m| m.bar_overlap(p, size).map(|a| (a, m)))
                .max_by(|a, b| {
                    let key = |m: &Monitor| s.monitor.as_ref() == Some(&m.key);
                    key(a.1).cmp(&key(b.1)).then(a.0.total_cmp(&b.0))
                })
                .map(|(_, m)| m);
            visible = shown.is_some();
            let window_px = Rect::from_min_size(pos2(p[0] as f32, p[1] as f32), vec2(size[0], size[1]) * s.scale);
            shown.or_else(by_key).unwrap_or_else(|| monitor_of(monitors, window_px).unwrap_or(primary))
        }
        None => by_key().unwrap_or(home),
    };

    // A window laid across two or more monitors that cover it between them keeps its place, and its size within the
    // room of each monitor it lies inside on an axis. It is measured at its size raised to `min` and at the scale it
    // opens at.
    let on_saved = s.monitor.as_ref() == Some(&target.key);
    let raised = fit(size, [MAX_POINTS; 2], d.min);
    let opens_at = if on_saved { s.scale } else { target.safe_scale() };
    let across = saved_pos.filter(|_| visible).and_then(|p| room_across(monitors, p, raised, opens_at, d.screen_room));
    let fitted = match across {
        Some(room) => fit(raised, room, d.min),
        None => fit(size, target.usable(d.screen_room), d.min),
    };
    let kept = visible && (across.is_some() || fitted == size);
    let pos = saved_pos.map(|p| if kept { p } else { target.keep_on(p, fitted) });
    // A kept position on the saved monitor keeps its saved scale: the pixel ranges of mixed-DPI
    // monitors overlap, and the position was measured at that scale.
    let scale = if kept && on_saved { s.scale } else { target.safe_scale() };
    let placed = Placement {
        maximized: s.maximized,
        fullscreen: s.fullscreen && d.restore_fullscreen,
        ..make(fitted, pos, scale, s.zoom, Some(target.key.clone()))
    };
    (placed, target)
}

/// The room in points at `scale` of the window at `pos` (desktop pixels) of `size` points at `scale`, when it lies on
/// two or more monitors that cover all of it between them, up to 8 px of slack on each side aside (Windows' snapped offset);
/// `None` otherwise. On each axis the room is the least usable size (the work area, else the monitor less `room`) of
/// the monitors the window lies inside on that axis, and unbounded where it crosses every one. Mirrored displays,
/// which list the same area twice, count as one.
fn room_across(monitors: &[Monitor], pos: [i32; 2], size: [f32; 2], scale: f32, room: [f32; 2]) -> Option<[f32; 2]> {
    const SLACK_PX: f32 = 8.0;
    let window = Rect::from_min_size(pos2(pos[0] as f32, pos[1] as f32), vec2(size[0], size[1]) * scale);
    let inset = |extent: f32| SLACK_PX.min((extent - 1.0).max(0.0) * 0.5);
    let slack = vec2(inset(window.width()), inset(window.height()));
    let window = Rect::from_min_max(window.min + slack, window.max - slack);
    if !window.is_positive() {
        return None;
    }
    let mut areas: Vec<Rect> = Vec::new();
    let mut fits = [MAX_POINTS; 2];
    for monitor in monitors.iter().filter(|monitor| monitor.size_px.iter().all(|v| *v > 0)) {
        let area = monitor.rect_px();
        if !area.intersect(window).is_positive() || areas.contains(&area) {
            continue;
        }
        let usable = monitor.usable(room);
        for (i, (low, high)) in [(area.min.x, area.max.x), (area.min.y, area.max.y)].into_iter().enumerate() {
            let (start, end) = if i == 0 { (window.min.x, window.max.x) } else { (window.min.y, window.max.y) };
            if low <= start && end <= high {
                fits[i] = fits[i].min(usable[i] * monitor.safe_scale() / scale);
            }
        }
        areas.push(area);
    }
    if areas.len() < 2 {
        return None;
    }
    // The cells between every edge of the window and of the areas inside it: each is wholly on an area or wholly off
    // every one, so its center tells.
    let edges = |low: f32, high: f32, of: fn(&Rect) -> [f32; 2]| {
        let mut edges: Vec<f32> = areas.iter().flat_map(of).map(|v| v.clamp(low, high)).chain([low, high]).collect();
        edges.sort_by(f32::total_cmp);
        edges.dedup();
        edges
    };
    let xs = edges(window.min.x, window.max.x, |area| [area.min.x, area.max.x]);
    let ys = edges(window.min.y, window.max.y, |area| [area.min.y, area.max.y]);
    let covered = xs.windows(2).all(|x| {
        ys.windows(2).all(|y| {
            let center = pos2((x[0] + x[1]) / 2.0, (y[0] + y[1]) / 2.0);
            areas.iter().any(|area| area.contains(center))
        })
    });
    covered.then_some(fits)
}

/// The monitor the window at `window_px` (desktop pixels) is on: the one showing most of it or, when none shows it,
/// the nearest. By area, not by a corner or the centre: on Windows a maximized window overhangs its monitor on every
/// side. Monitors of no size are skipped. `None` only when there is no such monitor.
pub fn monitor_of(monitors: &[Monitor], window_px: Rect) -> Option<&Monitor> {
    nearest(monitors, window_px, Monitor::rect_px)
}

/// [`monitor_of`] for the window at `window` in desktop points that every window shares, as on macOS: each monitor is
/// compared in points at its own scale, and an invalid scale counts as 1.
pub fn monitor_of_points(monitors: &[Monitor], window: Rect) -> Option<&Monitor> {
    nearest(monitors, window, |monitor| monitor.points_at(monitor.safe_scale()))
}

/// The monitor whose `area` shows most of `window` or, when none shows it, is nearest to it.
fn nearest(monitors: &[Monitor], window: Rect, area: impl Fn(&Monitor) -> Rect) -> Option<&Monitor> {
    let shown = |monitor: &Monitor| {
        let overlap = window.intersect(area(monitor));
        overlap.width().max(0.0) * overlap.height().max(0.0)
    };
    let gap = |monitor: &Monitor| {
        let m = area(monitor);
        let across = (m.min.x - window.max.x).max(window.min.x - m.max.x).max(0.0);
        let down = (m.min.y - window.max.y).max(window.min.y - m.max.y).max(0.0);
        across * across + down * down
    };
    monitors
        .iter()
        .filter(|monitor| monitor.size_px.iter().all(|v| *v > 0))
        .max_by(|a, b| shown(a).total_cmp(&shown(b)).then_with(|| gap(b).total_cmp(&gap(a))))
}

/// Where a window of `size` opens after the one at `previous`: one `step` right and down. An axis on which that
/// would leave `bounds` starts again at the edge of `bounds`, so a long run of windows walks down the screen and
/// wraps back to the top left. A window larger than `bounds` goes to the corner of `bounds`; its size never
/// changes.
pub fn cascade(previous: Rect, size: Vec2, bounds: Rect, step: f32) -> Rect {
    let axis = |previous: f32, length: f32, low: f32, high: f32| {
        let at = previous + step;
        if at < low || at + length > high { low } else { at }
    };
    let at = pos2(axis(previous.min.x, size.x, bounds.min.x, bounds.max.x), axis(previous.min.y, size.y, bounds.min.y, bounds.max.y));
    Rect::from_min_size(at, size)
}

/// `n` windows of `size` in a cascade inside `area`: the first at its top left, each next one [`cascade`]d from the
/// one before. The host passes its cascade step (`size.window.cascade`).
pub fn cascade_rects(area: Rect, size: Vec2, n: usize, step: f32) -> Vec<Rect> {
    let mut rects: Vec<Rect> = Vec::with_capacity(n);
    for _ in 0..n {
        let next = rects.last().map_or_else(|| Rect::from_min_size(area.min, size), |last| cascade(*last, size, area, step));
        rects.push(next);
    }
    rects
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mon(name: &str, pos: [i32; 2], size: [u32; 2], scale: f32) -> Monitor {
        Monitor::new(MonitorKey::new(name, size), pos, size, scale)
    }

    /// A 1920×1080 primary whose bottom 40 px belong to the taskbar.
    fn primary() -> Monitor {
        mon("A", [0, 0], [1920, 1080], 1.0).with_work_px([0, 0], [1920, 1040])
    }

    fn defaults() -> Defaults {
        Defaults::new([1200.0, 800.0], [400.0, 300.0])
    }

    fn saved(pos: [i32; 2], size: [f32; 2], scale: f32, m: &Monitor) -> Placement {
        make(size, Some(pos), scale, 1.0, Some(m.key.clone()))
    }

    /// Whether the window `p` lies wholly in the work area of `m`.
    fn in_work_area(p: &Placement, m: &Monitor) -> bool {
        let (pos, size) = m.bounds();
        let Some(at) = p.position_px else { return false };
        (0..2).all(|i| {
            let end = i64::from(at[i]) + (f64::from(p.normal.size[i]) * f64::from(p.scale)).round() as i64;
            at[i] >= pos[i] && end <= i64::from(pos[i]) + i64::from(size[i])
        })
    }

    #[test]
    fn a_window_saved_at_scale_1_beside_a_scale_2_display_stays_on_the_one_left_when_taken_to_its_scale() {
        let built_in = mon("B", [0, 0], [3024, 1964], 2.0);
        let gone = mon("G", [1512, 0], [1920, 1080], 1.0);
        for at in [1700, 2800] {
            let s = saved([at, 100], [1200.0, 800.0], 1.0, &gone);
            let p = place(Some(&s.at_scale(2.0)), std::slice::from_ref(&built_in), None, &defaults());
            let Some(OuterPosition::Points([x, y])) = p.outer_position(Os::Mac) else { panic!("no position: {p:?}") };
            assert!(x >= 0.0 && x + 1200.0 <= 1512.0 && y >= 0.0 && y + 800.0 <= 982.0, "from {at}: {p:?}");
        }
        let same = saved([300, 100], [800.0, 600.0], 2.0, &built_in);
        assert_eq!(same.at_scale(2.0).position_px, same.position_px);
        assert_eq!(saved([1700, 0], [800.0, 600.0], 1.0, &gone).at_scale(2.0).position(), Some([1700.0, 0.0]));
    }

    #[test]
    fn a_window_on_a_monitor_that_is_gone_lands_in_the_primary_work_area() {
        let left = mon("L", [-1920, 0], [1920, 1080], 1.0);
        let right = mon("R", [1920, 0], [2560, 1440], 1.0);
        let s = saved([-1500, 700], [800.0, 600.0], 1.0, &left);
        let p = place(Some(&s), &[right, primary()], None, &defaults());
        assert_eq!(p.monitor, Some(primary().key));
        assert!(in_work_area(&p, &primary()), "{p:?}");
    }

    #[test]
    fn a_window_whose_bar_cannot_be_grabbed_comes_fully_into_the_work_area_and_a_grabbable_one_stays() {
        let m = primary();
        for at in [[1900, 100], [500, 1070], [-790, 300]] {
            let p = place(Some(&saved(at, [800.0, 600.0], 1.0, &m)), std::slice::from_ref(&m), None, &defaults());
            assert!(in_work_area(&p, &m), "from {at:?}: {p:?}");
        }
        for at in [[1820, 100], [500, 1000], [-700, 300]] {
            let p = place(Some(&saved(at, [800.0, 600.0], 1.0, &m)), std::slice::from_ref(&m), None, &defaults());
            assert_eq!(p.position_px, Some(at), "a grabbable bar stays");
        }
    }

    #[test]
    fn mixed_dpi_prefers_the_saved_monitor_and_keeps_its_scale() {
        let mac = mon("Mac", [0, 0], [3024, 1964], 2.0);
        let ext = mon("Ext", [1512, 0], [1920, 1080], 1.0);
        let s = saved([2000, 100], [800.0, 600.0], 2.0, &mac);
        let p = place(Some(&s), &[mac.clone(), ext], Some(0), &defaults());
        assert_eq!((p.monitor, p.scale, p.position_px), (Some(mac.key), 2.0, Some([2000, 100])));
    }

    /// A 2048×1152 primary with a 1920×1200 display on its right, as a desktop of one Space across both.
    fn side_by_side() -> [Monitor; 2] {
        [mon("Main", [0, 0], [2048, 1152], 1.0), mon("Side", [2048, 0], [1920, 1200], 1.0)]
    }

    #[test]
    fn a_window_laid_across_two_monitors_keeps_its_place_and_size() {
        let [main, side] = side_by_side();
        let s = saved([0, 25], [3968.0, 1100.0], 1.0, &main);
        let p = place(Some(&s), &[main.clone(), side], Some(0), &defaults());
        assert_eq!((p.position_px, p.normal.size, p.monitor), (Some([0, 25]), [3968.0, 1100.0], Some(main.key)));
        // The second display on the left, at negative pixels, and a few pixels of a snapped frame past the edges.
        let left = mon("Left", [-1920, 0], [1920, 1200], 1.0);
        let primary = mon("Main", [0, 0], [2048, 1152], 1.0).with_work_px([0, 0], [2048, 1112]);
        let s = saved([-1925, -5], [3970.0, 1110.0], 1.0, &primary);
        let p = place(Some(&s), &[primary, left], None, &defaults());
        assert_eq!((p.position_px, p.normal.size), (Some([-1925, -5]), [3970.0, 1110.0]));
    }

    #[test]
    fn placement_returns_the_monitor_showing_the_title_when_displays_share_a_key() {
        let monitors = [mon("Display", [0, 0], [1600, 900], 1.0), mon("Display", [0, 900], [1600, 900], 1.0)];
        let s = saved([200, 835], [300.0, 150.0], 1.0, &monitors[0]);
        let (placed, monitor) = place_with_monitor(Some(&s), &monitors, None, &Defaults::new(s.normal.size, [1.0; 2]));
        assert_eq!(placed.position_px, s.position_px);
        assert!(monitor.is_some_and(|monitor| std::ptr::eq(monitor, &monitors[0])));
    }

    #[test]
    fn thin_windows_across_monitors_keep_both_axes_and_restore_again() {
        for vertical in [false, true] {
            for scale in [0.5, 1.0, 2.0] {
                for thin in [1.0, 8.0, 16.0, 17.0, 32.0] {
                    let mut monitors = side_by_side();
                    let (pos, size) = if vertical {
                        for monitor in &mut monitors {
                            monitor.pos_px.swap(0, 1);
                            monitor.size_px.swap(0, 1);
                            monitor.key.size_px.swap(0, 1);
                        }
                        ([25, 0], [thin, 3968.0 / scale])
                    } else {
                        ([0, 25], [3968.0 / scale, thin])
                    };
                    let mut d = defaults();
                    d.min = [1.0; 2];
                    let s = saved(pos, size, scale, &monitors[0]);
                    let p = place(Some(&s), &monitors, Some(0), &d);
                    assert_eq!((p.position_px, p.normal.size, p.scale), (Some(pos), size, scale), "vertical={vertical}, thin={thin}, scale={scale}");
                    let again: Placement = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
                    let restored = place(Some(&again), &monitors, Some(0), &d);
                    assert_eq!((restored.position_px, restored.normal.size, restored.scale), (Some(pos), size, scale));
                }
            }
        }
    }

    #[test]
    fn a_window_across_two_monitors_that_runs_off_both_is_fitted_to_one() {
        let [main, side] = side_by_side();
        // Below the primary's 1152 pixels the left part of the window is on no display.
        let s = saved([100, 0], [3800.0, 1190.0], 1.0, &main);
        let p = place(Some(&s), &[main.clone(), side.clone()], Some(0), &defaults());
        assert!(in_work_area(&p, &main), "{p:?}");
        // The display on the right is gone.
        let s = saved([0, 25], [3968.0, 1100.0], 1.0, &main);
        let p = place(Some(&s), std::slice::from_ref(&main), Some(0), &defaults());
        assert!(in_work_area(&p, &main), "{p:?}");
        // A mirrored display lists the primary's area again; together they cover no more of the window.
        let mirror = mon("Mirror", [0, 0], [2048, 1152], 1.0);
        let s = saved([0, 0], [3000.0, 1000.0], 1.0, &main);
        let p = place(Some(&s), &[main.clone(), mirror.clone()], Some(0), &defaults());
        assert!(in_work_area(&p, &main), "{p:?}");
        // On one display and its mirror, a window taller than the usable height (the display less 48 pt) is fitted as
        // it is on one display.
        let s = saved([0, 0], [1600.0, 1150.0], 1.0, &main);
        let p = place(Some(&s), &[main.clone(), mirror], Some(0), &defaults());
        assert_eq!(p.normal.size, [1600.0, 1104.0]);
    }

    #[test]
    fn a_window_across_two_monitors_is_measured_at_the_size_and_scale_it_opens_at() {
        let [main, side] = side_by_side();
        // 40 pt tall across the seam near the foot: raised to the 300 pt minimum it would run below both displays.
        let s = saved([1800, 1100], [600.0, 40.0], 1.0, &main);
        let p = place(Some(&s), &[main.clone(), side], Some(0), &defaults());
        assert_eq!(p.normal.size, [600.0, 300.0]);
        assert!(in_work_area(&p, &main), "{p:?}");
        // Saved at scale 1 on a display that is gone; the displays there now are at scale 2, where the window is
        // twice as many pixels as the two of them.
        let dense = [mon("Dense", [0, 0], [2048, 1152], 2.0), mon("Dense side", [2048, 0], [1920, 1200], 2.0)];
        let gone = mon("Gone", [0, 0], [4096, 1200], 1.0);
        let s = saved([0, 25], [3968.0, 1100.0], 1.0, &gone);
        let p = place(Some(&s), &dense, Some(0), &defaults());
        assert_eq!(p.scale, 2.0);
        assert!(in_work_area(&p, &dense[0]), "{p:?}");
    }

    #[test]
    fn a_window_across_two_monitors_keeps_within_the_room_each_leaves_on_the_axis_it_lies_inside_it() {
        let [main, side] = side_by_side();
        // Neither display tells a work area: each loses 48 pt of height, the primary's leaving 1104.
        let s = saved([0, 0], [3968.0, 1150.0], 1.0, &main);
        let p = place(Some(&s), &[main.clone(), side.clone()], Some(0), &defaults());
        assert_eq!((p.position_px, p.normal.size), (Some([0, 0]), [3968.0, 1104.0]));
        // With work areas, the smaller one of the two bounds the height.
        let main = main.with_work_px([0, 0], [2048, 1112]);
        let side = side.with_work_px([2048, 0], [1920, 1120]);
        let s = saved([0, 0], [3968.0, 1150.0], 1.0, &main);
        let p = place(Some(&s), &[main.clone(), side], Some(0), &defaults());
        assert_eq!((p.position_px, p.normal.size), (Some([0, 0]), [3968.0, 1112.0]));
        // A mirror whose work area differs is still the same display.
        let mirror = mon("Mirror", [0, 0], [2048, 1152], 1.0);
        let s = saved([0, 0], [1600.0, 1150.0], 1.0, &main);
        let p = place(Some(&s), &[main, mirror], Some(0), &defaults());
        assert_eq!(p.normal.size, [1600.0, 1112.0]);
    }

    #[test]
    fn a_window_on_the_second_monitor_opens_there_and_one_whose_monitor_is_gone_opens_on_the_primary() {
        let [main, side] = side_by_side();
        let s = saved([2400, 300], [400.0, 600.0], 1.0, &side);
        let p = place(Some(&s), &[main.clone(), side.clone()], Some(0), &defaults());
        assert_eq!((p.position_px, p.normal.size, p.monitor), (Some([2400, 300]), [400.0, 600.0], Some(side.key)));
        let p = place(Some(&s), std::slice::from_ref(&main), Some(0), &defaults());
        assert_eq!(p.monitor, Some(main.key.clone()));
        assert!(in_work_area(&p, &main), "{p:?}");
    }

    /// A 1800 × 1169 pt primary at scale 2 and a 1920 × 1080 display at scale 1 beside it, in desktop pixels, with the
    /// second display to the right, to the left or above.
    fn mixed_scales() -> [(&'static str, [Monitor; 2]); 3] {
        let main = || mon("Built-in", [0, 0], [3600, 2338], 2.0);
        let side = |pos| mon("HDMI", pos, [1920, 1080], 1.0);
        [("right", [main(), side([3600, 0])]), ("left", [main(), side([-1920, 0])]), ("above", [main(), side([0, -1080])])]
    }

    #[test]
    fn a_window_on_a_scale_1_display_beside_a_scale_2_one_reopens_there_whether_on_it_or_across_the_seam() {
        for (side_at, monitors) in mixed_scales() {
            let side = &monitors[1];
            let [x, y] = side.pos_px;
            let on_side = if side_at == "above" { [200, y + 180] } else { [x + 400, 100] };
            let across = match side_at {
                "right" => [x - 600, 100],
                "left" => [-800, 100],
                _ => [100, -600],
            };
            for (what, at, size) in [("on it", on_side, [1200.0, 800.0]), ("across the seam", across, [1200.0, 1000.0])] {
                let s = saved(at, size, 1.0, side);
                let p = place(Some(&s), &monitors, Some(0), &defaults());
                assert_eq!((p.position_px, p.normal.size, p.scale), (Some(at), size, 1.0), "{what}, display {side_at}");
                assert_eq!(p.monitor.as_ref(), Some(&side.key), "{what}, display {side_at}");
            }
        }
    }

    #[test]
    fn the_position_to_move_to_is_in_points_on_macos_and_in_pixels_elsewhere() {
        // macOS lists no monitors while the displays have different scales, so the saved position comes back as saved.
        // On the scale 1 display right of the scale 2 one, across the seam at scale 2, and on the scale 2 display.
        for (at, scale, points) in [([2200, 100], 1.0, [2200.0, 100.0]), ([2400, 100], 2.0, [1200.0, 50.0]), ([400, 200], 2.0, [200.0, 100.0])] {
            let s = make([1200.0, 800.0], Some(at), scale, 1.0, None);
            let p = place(Some(&s), &[], None, &defaults());
            assert_eq!(p.outer_position(Os::Mac), Some(OuterPosition::Points(points)), "saved at {at:?} at scale {scale}");
            assert_eq!(p.outer_position(Os::Windows), Some(OuterPosition::Pixels(at)));
            assert_eq!(p.outer_position(Os::Linux), Some(OuterPosition::Pixels(at)));
        }
        let unknown = Placement::new([1200.0, 800.0], 2.0);
        assert_eq!((unknown.outer_position(Os::Mac), unknown.outer_position(Os::Windows)), (None, None));
    }

    #[test]
    fn a_window_is_on_the_monitor_showing_most_of_it() {
        let rect = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(pos2(x, y), vec2(w, h));
        let left = mon("left", [-1920, 200], [1920, 1080], 1.0);
        let main = mon("main", [0, 0], [3840, 1600], 1.0);
        let below = mon("below", [718, 1600], [1280, 720], 1.0);
        let desktop = [left.clone(), main.clone(), below.clone()];
        assert_eq!(monitor_of(&desktop, rect(-8.0, -8.0, 3856.0, 1576.0)), Some(&main), "maximized, its corner outside");
        assert_eq!(monitor_of(&desktop, rect(-1928.0, 192.0, 1936.0, 1056.0)), Some(&left), "maximized, on the left");
        assert_eq!(monitor_of(&desktop, rect(800.0, 1700.0, 400.0, 300.0)), Some(&below), "offset and smaller");
        assert_eq!(monitor_of(&desktop, rect(-100.0, 300.0, 1000.0, 500.0)), Some(&main), "across two, mostly on one");
        assert_eq!(monitor_of(std::slice::from_ref(&main), rect(3400.0, 100.0, 800.0, 600.0)), Some(&main), "past the right edge");
    }

    /// In shared points the first monitor is 0 to 1000 across and the second 1200 to 2200, whatever their pixels are.
    #[test]
    fn a_window_in_shared_points_is_on_the_monitor_showing_most_of_it_or_the_nearest() {
        let dense = mon("dense", [0, 0], [2000, 1000], 2.0);
        let plain = mon("plain", [1200, 0], [1000, 1000], 1.0);
        let desktop = [dense.clone(), plain.clone()];
        let on = |left: f32, width: f32| monitor_of_points(&desktop, Rect::from_min_size(pos2(left, 10.0), vec2(width, 50.0)));
        assert_eq!(on(800.0, 100.0), Some(&dense), "inside the dense one");
        assert_eq!(on(900.0, 500.0), Some(&plain), "across both, 100 points on the dense one and 200 on the other");
        assert_eq!(on(1180.0, 10.0), Some(&plain), "in the gap, 10 points from the plain one");
        assert_eq!(on(1010.0, 10.0), Some(&dense), "in the gap, 10 points from the dense one");
    }
}
