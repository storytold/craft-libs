//! The platform-neutral part of [`crate::native::NativeWindow::keep_borderless`]: which styles come off an undecorated
//! window, and where a maximize of such a window goes so it stays clear of the taskbar. The Win32 calls are in
//! `win32.rs`.
//!
//! winit 0.30 gives an undecorated window the `WS_CAPTION | WS_BORDER` styles and hides the non-client area by
//! spreading the client rect over it (`WM_NCCALCSIZE`). On some systems (OpenGL surfaces without the flip model) the
//! desktop compositor still reserves that frame for the window surface: the content is drawn offset by the caption
//! and border while the pointer keeps the un-offset client coordinates (rust-windowing/winit#2419,
//! storytold/vectorcraft#1758, storytold/vectorcraft#10797). The guard takes the two styles off a window whose
//! renderer is unknown or uses OpenGL; winit puts them back whenever it changes the window flags, so it runs in every
//! pass.
//!
//! The desktop compositor animates minimize, maximize, restore, open and close only for a window that has a caption
//! (storytold/vectorcraft#11286). A window keeps its caption styles only when the app stated `Some(false)` with
//! [`crate::native::set_draws_through_opengl`] and its device context has no pixel format. winit's `WM_NCCALCSIZE`
//! still gives it the whole window as its client area.
//!
//! Windows sizes a maximize by the frame its styles describe, so a window maximized while its caption is gone covers
//! the whole monitor, taskbar included, and the shell reads it as a full-screen app (storytold/vectorcraft#1977).
//! [`clamped_rect`] moves such a rect back inside the work area plus its own frame on every edge. An auto-hidden
//! taskbar reserves no work area; [`short_of_autohide_taskbars`] stops the window one pixel short of each edge that
//! has one, so the taskbar still shows when the pointer reaches it (storytold/photocraft#6878).

/// `WS_BORDER`.
const WS_BORDER: u32 = 0x0080_0000;
/// `WS_CAPTION`: `WS_BORDER | WS_DLGFRAME`.
const WS_CAPTION: u32 = 0x00C0_0000;

/// Returns `style` without the caption and the thin border, or `None` when it has neither or `opengl` is false.
/// `opengl` is false only when the app stated `Some(false)` with [`crate::native::set_draws_through_opengl`] and the
/// window's device context has no pixel format. The sizing border (`WS_THICKFRAME`) and every other style stay, so
/// edge resizing and snapping keep working.
pub(crate) fn without_caption(style: u32, opengl: bool) -> Option<u32> {
    if !opengl {
        return None;
    }
    let without = style & !(WS_CAPTION | WS_BORDER);
    (without != style).then_some(without)
}

/// Returns `style` with the bits the guard took off this window (`removed`, from [`without_caption`]) put back, or
/// `None` when `opengl` is true, when the window is in full screen (`fullscreen`), where winit takes the caption off
/// itself, when the guard took nothing off, or when those bits are already on. This covers an app that states
/// `Some(false)` with [`crate::native::set_draws_through_opengl`] after the guard has stripped its windows under
/// `None` or `Some(true)`.
pub(crate) fn with_caption(style: u32, opengl: bool, removed: u32, fullscreen: bool) -> Option<u32> {
    if opengl || fullscreen {
        return None;
    }
    let with = style | (removed & (WS_CAPTION | WS_BORDER));
    (with != style).then_some(with)
}

/// How far, in physical pixels at 96 DPI (100 %), a parked maximize reaches past a monitor or work-area edge at most:
/// the resize border is about 8 px at 100 %. Past that, a maximized window's rect is not parked but being dragged or
/// snapped, and is left alone.
const FRAME_AT_96_DPI: i32 = 32;

/// [`FRAME_AT_96_DPI`] for a window at `dpi`, which the resize border grows with; never less than at 96 DPI.
pub(crate) fn frame_limit(dpi: u32) -> i32 {
    let scaled = i64::from(FRAME_AT_96_DPI) * i64::from(dpi) / 96;
    i32::try_from(scaled).unwrap_or(i32::MAX).max(FRAME_AT_96_DPI)
}

/// A rect in desktop pixels: `(left, top, right, bottom)`, right and bottom exclusive.
pub(crate) type Rect = (i32, i32, i32, i32);

/// A monitor edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    Left,
    Top,
    Right,
    Bottom,
}

/// The rect to move a maximize to so it stays inside the work area on every edge, plus the resize border it was
/// parked with, or `None` when it already does or `rect` is not parked at its maximize place. `monitor` is the
/// monitor's full rect and `work` its work area (the monitor less the taskbar); `frame` is the largest border a parked
/// maximize has ([`frame_limit`]). The border is read from the edges that have no taskbar, and every edge must sit
/// that far outside either the monitor (where Windows puts a caption-less maximize) or the work area (where the guard
/// puts it), so a rect already moved is left alone.
pub(crate) fn clamped_rect(rect: Rect, monitor: Rect, work: Rect, frame: i32) -> Option<Rect> {
    let (l, t, r, b) = rect;
    let (ml, mt, mr, mb) = monitor;
    let (wl, wt, wr, wb) = work;
    if ml >= mr || mt >= mb || wl < ml || wt < mt || wr > mr || wb > mb || wl >= wr || wt >= wb {
        return None;
    }
    // On an edge with a taskbar, the offsets from the monitor and from the work area can both look like a border, so
    // only the edges without one are read.
    let border = [
        (ml == wl).then(|| ml.checked_sub(l)).flatten(),
        (mt == wt).then(|| mt.checked_sub(t)).flatten(),
        (mr == wr).then(|| r.checked_sub(mr)).flatten(),
        (mb == wb).then(|| b.checked_sub(mb)).flatten(),
    ]
    .into_iter()
    .flatten()
    .filter(|n| (0..=frame).contains(n))
    .min()?;
    let parked = |monitor: Option<i32>, work: Option<i32>| monitor == Some(border) || work == Some(border);
    if !parked(ml.checked_sub(l), wl.checked_sub(l))
        || !parked(mt.checked_sub(t), wt.checked_sub(t))
        || !parked(r.checked_sub(mr), r.checked_sub(wr))
        || !parked(b.checked_sub(mb), b.checked_sub(wb))
    {
        return None;
    }
    let corrected = (wl.checked_sub(border)?, wt.checked_sub(border)?, wr.checked_add(border)?, wb.checked_add(border)?);
    (corrected != rect).then_some(corrected)
}

/// Whether `rect` reaches every edge of `monitor`, which the shell treats as a full-screen app.
pub(crate) fn covers(rect: Rect, monitor: Rect) -> bool {
    rect.0 <= monitor.0 && rect.1 <= monitor.1 && rect.2 >= monitor.2 && rect.3 >= monitor.3
}

/// The edge of `monitor` that a taskbar with the rect `taskbar` sits on: the edge nearest the taskbar's center, or
/// `None` when the taskbar is not this monitor's. A shown taskbar lies wholly on its monitor. An auto-hidden taskbar is
/// parked mostly past its edge with a sliver left on the monitor, so its center can lie outside the monitor; the part
/// past the edge can lie on a neighboring monitor, which a taskbar that is neither wholly on the monitor nor mostly
/// off it belongs to.
pub(crate) fn taskbar_edge(taskbar: Rect, monitor: Rect) -> Option<Side> {
    let (tl, tt, tr, tb) = (i64::from(taskbar.0), i64::from(taskbar.1), i64::from(taskbar.2), i64::from(taskbar.3));
    let (ml, mt, mr, mb) = (i64::from(monitor.0), i64::from(monitor.1), i64::from(monitor.2), i64::from(monitor.3));
    if tl >= tr || tt >= tb || ml >= mr || mt >= mb || tr <= ml || tl >= mr || tb <= mt || tt >= mb {
        return None;
    }
    let inside = tl >= ml && tt >= mt && tr <= mr && tb <= mb;
    let area = |l: i64, t: i64, r: i64, b: i64| i128::from(r - l) * i128::from(b - t);
    let on_monitor = area(tl.max(ml), tt.max(mt), tr.min(mr), tb.min(mb));
    if !inside && on_monitor * 2 >= area(tl, tt, tr, tb) {
        return None;
    }
    // The center and the distances are doubled, so nothing is rounded.
    let (cx, cy) = (tl + tr, tt + tb);
    [(Side::Left, cx - 2 * ml), (Side::Top, cy - 2 * mt), (Side::Right, 2 * mr - cx), (Side::Bottom, 2 * mb - cy)]
        .into_iter()
        .min_by_key(|&(_, distance)| distance)
        .map(|(side, _)| side)
}

/// A maximize that covers its monitor, trimmed to stop one pixel short of the monitor on each of the `taskbars` edges
/// where the work area reaches the monitor's edge (the taskbar there is auto-hidden). `None` when `rect` does not
/// cover the monitor or nothing is trimmed.
pub(crate) fn short_of_autohide_taskbars(rect: Rect, monitor: Rect, work: Rect, taskbars: &[Side]) -> Option<Rect> {
    if !covers(rect, monitor) {
        return None;
    }
    let (mut l, mut t, mut r, mut b) = rect;
    for side in taskbars {
        match side {
            Side::Left if work.0 == monitor.0 => l = monitor.0.checked_add(1)?,
            Side::Top if work.1 == monitor.1 => t = monitor.1.checked_add(1)?,
            Side::Right if work.2 == monitor.2 => r = monitor.2.checked_sub(1)?,
            Side::Bottom if work.3 == monitor.3 => b = monitor.3.checked_sub(1)?,
            _ => {}
        }
    }
    let trimmed = (l, t, r, b);
    (l < r && t < b && trimmed != rect).then_some(trimmed)
}

#[cfg(test)]
mod tests {
    use super::{Rect, Side, frame_limit, short_of_autohide_taskbars, taskbar_edge, with_caption, without_caption};

    /// [`super::clamped_rect`] for a window at 100 % (96 DPI).
    fn clamped_rect(rect: Rect, monitor: Rect, work: Rect) -> Option<Rect> {
        super::clamped_rect(rect, monitor, work, frame_limit(96))
    }

    /// `WS_OVERLAPPEDWINDOW` without the system menu and buttons: caption, sizing border, clip siblings.
    const UNDECORATED: u32 = 0x00C0_0000 | 0x0004_0000 | 0x0400_0000;

    #[test]
    fn the_caption_and_border_come_off_and_the_sizing_border_stays() {
        let stripped = without_caption(UNDECORATED | 0x0080_0000, true);
        assert_eq!(stripped, Some(0x0004_0000 | 0x0400_0000));
        assert_eq!(stripped.and_then(|style| without_caption(style, true)), None, "a stripped window is left alone");
        assert_eq!(without_caption(0x0080_0000, true), Some(0), "a thin border alone comes off");
    }

    #[test]
    fn a_window_not_drawn_through_opengl_keeps_its_caption_so_the_desktop_animates_it() {
        assert_eq!(without_caption(UNDECORATED | 0x0080_0000, false), None);
        assert_eq!(without_caption(0x0080_0000, false), None, "the thin border stays too");
    }

    #[test]
    fn a_window_stripped_before_the_app_stated_its_renderer_gets_its_caption_back() {
        let stripped = 0x0004_0000 | 0x0400_0000;
        let removed = UNDECORATED & !stripped;
        assert_eq!(with_caption(stripped, false, removed, false), Some(UNDECORATED), "caption and thin border return");
        assert_eq!(with_caption(UNDECORATED, false, removed, false), None, "a window with its caption is left alone");
        assert_eq!(with_caption(stripped, true, removed, false), None, "a window with a pixel format stays stripped");
        assert_eq!(with_caption(stripped, false, 0, false), None, "a window the guard did not strip is left alone");
        assert_eq!(with_caption(stripped, false, removed, true), None, "a window in full screen waits until it leaves it");
        assert_eq!(with_caption(0, false, 0x0080_0000, false), Some(0x0080_0000), "a thin border alone gets only the border back");
    }

    #[test]
    fn a_maximize_covering_the_taskbar_is_trimmed_to_the_work_area() {
        // 1920 × 1080 with a 34 px taskbar: a caption-less maximize covers the whole monitor, taskbar included.
        let monitor = (0, 0, 1920, 1080);
        let work = (0, 0, 1920, 1046);
        assert_eq!(clamped_rect((-7, -7, 1927, 1087), monitor, work), Some((-7, -7, 1927, 1046 + 7)));
    }

    #[test]
    fn a_maximize_already_clear_of_the_taskbar_is_left_alone() {
        // What Windows sizes a framed maximize to: the work area plus the frame.
        assert_eq!(clamped_rect((-8, -8, 1928, 1054), (0, 0, 1920, 1080), (0, 0, 1920, 1046)), None);
    }

    #[test]
    fn a_maximize_stays_clear_of_a_taskbar_on_any_edge() {
        // The rect moves inside the work area on the taskbar's edge and keeps its frame on the other edges. Once
        // moved, it is left alone.
        let monitor = (0, 0, 1920, 1080);
        let rect = (-8, -8, 1928, 1088);
        for (work, expected) in [
            ((0, 0, 1920, 1046), (-8, -8, 1928, 1054)),
            ((0, 48, 1920, 1080), (-8, 40, 1928, 1088)),
            // Work areas a few pixels in from the monitor edge, thinner than the frame.
            ((0, 2, 1920, 1080), (-8, -6, 1928, 1088)),
            ((0, 0, 1920, 1078), (-8, -8, 1928, 1086)),
            ((48, 0, 1920, 1080), (40, -8, 1928, 1088)),
            ((0, 0, 1872, 1080), (-8, -8, 1880, 1088)),
        ] {
            assert_eq!(clamped_rect(rect, monitor, work), Some(expected), "work area {work:?}");
            assert_eq!(clamped_rect(expected, monitor, work), None, "already moved, work area {work:?}");
        }
    }

    #[test]
    fn a_top_taskbar_is_cleared_on_a_monitor_left_of_and_above_the_primary() {
        let monitor = (-1920, -1080, 0, 0);
        let work = (-1920, -1032, 0, 0);
        for border in [0, 8, 16, 32] {
            let rect = (-1920 - border, -1080 - border, border, border);
            let expected = (-1920 - border, -1032 - border, border, border);
            assert_eq!(clamped_rect(rect, monitor, work), Some(expected), "border {border}");
            assert_eq!(clamped_rect(expected, monitor, work), None, "border {border}");
        }
    }

    #[test]
    fn the_frame_limit_grows_with_the_monitor_dpi() {
        // At 500 % (480 DPI) the resize border is about 40 px, past the limit at 100 %.
        let (monitor, work) = ((0, 0, 3840, 2160), (0, 0, 3840, 2000));
        let rect = (-40, -40, 3880, 2200);
        assert_eq!(clamped_rect(rect, monitor, work), None, "100 %");
        assert_eq!(super::clamped_rect(rect, monitor, work, frame_limit(480)), Some((-40, -40, 3880, 2040)), "500 %");
        assert_eq!(frame_limit(0), frame_limit(96), "an unknown DPI counts as 100 %");
        assert_eq!(frame_limit(u32::MAX), (u64::from(u32::MAX) * 32 / 96) as i32, "no overflow");
    }

    #[test]
    fn a_maximize_without_a_reserved_taskbar_or_being_dragged_is_left_alone() {
        let monitor = (0, 0, 1920, 1080);
        assert_eq!(clamped_rect((-8, -8, 1928, 1088), monitor, monitor), None, "no reserved taskbar");
        let work = (0, 0, 1920, 1046);
        assert_eq!(clamped_rect((100, 200, 1100, 900), monitor, work), None, "moved");
        assert_eq!(clamped_rect((-500, -7, 1427, 1087), monitor, work), None, "resized");
        assert_eq!(clamped_rect((-8, -8, 1928 + 40, 1088), monitor, work), None, "past the frame limit");
        assert_eq!(clamped_rect((-500, -8, 1428, 1088), monitor, (0, 48, 1920, 1080)), None, "resized under a top taskbar");
        assert_eq!(clamped_rect((0, 48, 960, 1080), monitor, (0, 48, 1920, 1080)), None, "snapped to half the screen");
    }

    #[test]
    fn a_maximize_stops_a_pixel_short_of_an_auto_hidden_taskbar_edge() {
        // An auto-hidden taskbar reserves no work area, so the work area is the whole monitor.
        let monitor = (0, 0, 1920, 1080);
        let rect = (-8, -8, 1928, 1088);
        for (side, expected) in [
            (Side::Bottom, (-8, -8, 1928, 1079)),
            (Side::Top, (-8, 1, 1928, 1088)),
            (Side::Left, (1, -8, 1928, 1088)),
            (Side::Right, (-8, -8, 1919, 1088)),
        ] {
            assert_eq!(short_of_autohide_taskbars(rect, monitor, monitor, &[side]), Some(expected), "{side:?}");
            assert_eq!(short_of_autohide_taskbars(expected, monitor, monitor, &[side]), None, "already trimmed, {side:?}");
            assert_eq!(clamped_rect(expected, monitor, monitor), None, "left alone in the next pass, {side:?}");
        }
        assert_eq!(short_of_autohide_taskbars(rect, monitor, monitor, &[]), None, "no taskbar");
        // A taskbar that reserves its work area is cleared by `clamped_rect` instead.
        assert_eq!(short_of_autohide_taskbars(rect, monitor, (0, 0, 1920, 1032), &[Side::Bottom]), None, "shown taskbar");
        assert_eq!(short_of_autohide_taskbars((0, 0, 960, 1080), monitor, monitor, &[Side::Bottom]), None, "half-screen");
        // A monitor above and left of the primary one.
        let monitor = (-1920, -1080, 0, 0);
        assert_eq!(short_of_autohide_taskbars((-1928, -1088, 8, 8), monitor, monitor, &[Side::Top]), Some((-1928, -1079, 8, 8)));
    }

    #[test]
    fn a_taskbar_sits_on_the_monitor_edge_nearest_its_center() {
        let monitor = (0, 0, 1920, 1080);
        assert_eq!(taskbar_edge((0, 1032, 1920, 1080), monitor), Some(Side::Bottom), "shown");
        assert_eq!(taskbar_edge((0, 1078, 1920, 1126), monitor), Some(Side::Bottom), "auto-hidden");
        assert_eq!(taskbar_edge((0, -46, 1920, 2), monitor), Some(Side::Top));
        assert_eq!(taskbar_edge((-60, 0, 2, 1080), monitor), Some(Side::Left));
        assert_eq!(taskbar_edge((1918, 0, 1980, 1080), monitor), Some(Side::Right));
        assert_eq!(taskbar_edge((1920, 1032, 3840, 1080), monitor), None, "other monitor");
        // The monitor below has the part of the auto-hidden taskbar parked past the upper monitor's bottom edge.
        let below = (0, 1080, 1920, 2160);
        assert_eq!(taskbar_edge((0, 1078, 1920, 1126), below), None, "neighbor's auto-hidden taskbar");
        assert_eq!(taskbar_edge((0, 2158, 1920, 2206), below), Some(Side::Bottom), "its own auto-hidden taskbar");
        assert_eq!(taskbar_edge((0, 1080, 1920, 1128), below), Some(Side::Top), "its own shown top taskbar");
        assert!(taskbar_edge((i32::MIN, i32::MIN, i32::MAX, i32::MAX), monitor).is_some(), "no overflow");
    }
}
