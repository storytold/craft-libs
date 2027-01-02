//! The Win32 side of [`crate::native`]: a window procedure that answers `WM_NCHITTEST` from the app's frame parts and
//! reports the maximize button's pointer events, finding an app window among the thread's windows, layered-window
//! opacity, rounded corners, the borderless guard of an undecorated window, the Z order of the app's windows, and the window of [`RectsWindow`].
//!
//! No `unsafe` here: craft-win32 holds the subclassing and handle calls, and winsafe wraps the rest.

use crate::Button;
use crate::native::{CaptionEvent, Corners, Hits, ORIGIN_SLOP, hit_code, near_origin};
use crate::system::{FilledRect, RectsWindow, ShownRects};
use std::collections::{HashMap, HashSet, hash_map::Entry};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use winsafe::{self as w, co, prelude::Handle as _};

/// `HTMAXBUTTON`, the hit-test result and the `wParam` of the non-client messages over the maximize button.
const HT_MAX_BUTTON: usize = 9;
/// `HTCAPTION`, the `wParam` of the non-client messages over the drag area.
const HT_CAPTION: usize = 2;
/// `MA_NOACTIVATE`, the `WM_MOUSEACTIVATE` result that delivers the press and leaves the window inactive.
const MA_NO_ACTIVATE: isize = 3;

/// A window of this process by its handle value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Hwnd(isize);

impl Hwnd {
    pub(crate) fn new(raw: isize) -> Self {
        Hwnd(raw)
    }

    pub(crate) fn raw(self) -> isize {
        self.0
    }

    fn of(window: &w::HWND) -> Self {
        Hwnd(window.ptr() as isize)
    }

    fn handle(self) -> w::HWND {
        craft_win32::handle(self.0)
    }
}

/// A routed window: where the hit test goes, and what the pointer on the maximize button did so far.
struct Routed {
    hits: Arc<dyn Hits>,
    /// `TrackMouseEvent` is armed for the non-client leave.
    tracking: bool,
    /// The pointer is over the maximize button.
    over: bool,
    /// The primary button went down on the maximize button.
    pressed: bool,
}

static ROUTED: LazyLock<Mutex<HashMap<isize, Routed>>> = LazyLock::new(Default::default);

fn routed<R>(f: impl FnOnce(&mut HashMap<isize, Routed>) -> R) -> R {
    f(&mut ROUTED.lock().unwrap_or_else(PoisonError::into_inner))
}

/// The title of `window`, `None` when it cannot be read. An empty title is told from a failure by the thread's last
/// error, which an earlier call can have set, so this clears it first.
fn title_of(window: &w::HWND) -> Option<String> {
    w::SetLastError(co::ERROR::SUCCESS);
    window.GetWindowText().ok()
}

/// The window of this thread titled `title` that is not routed yet. With `client_origin` (physical screen pixels) it
/// must be the only such window whose client area starts within [`ORIGIN_SLOP`] of it; without, the only one. `None`
/// when that is not exactly one window, so two windows with one title are never told apart by guessing.
pub(crate) fn find(title: &str, client_origin: Option<[i32; 2]>) -> Option<Hwnd> {
    let mut candidates = Vec::new();
    let listed = w::EnumThreadWindows(w::GetCurrentThreadId(), |window: w::HWND| {
        let here = Hwnd::of(&window);
        if title_of(&window).is_some_and(|text| text == title) && !routed(|routed| routed.contains_key(&here.0)) {
            let near = client_origin.is_none_or(|reported| {
                window.ClientToScreen(w::POINT::with(0, 0)).is_ok_and(|origin| near_origin([origin.x, origin.y], reported, ORIGIN_SLOP))
            });
            if near {
                candidates.push(here);
            }
        }
        true
    });
    listed.ok()?;
    match candidates.as_slice() {
        [only] => Some(*only),
        _ => None,
    }
}

/// The most windows [`met_from_the_top`] walks past. The Z order can change under the walk, which may then never end.
const WALKED_MOST: usize = 10_000;

/// Those of `windows` that are open, as the Z order has them from the top. A window met twice, since the order changed
/// under the walk, counts where it was met first.
pub(crate) fn met_from_the_top(windows: &[Hwnd]) -> Vec<Hwnd> {
    let mut met = Vec::with_capacity(windows.len());
    let mut next = w::HWND::NULL.GetTopWindow().ok().flatten();
    for _ in 0..WALKED_MOST {
        let Some(window) = next.filter(|_| met.len() < windows.len()) else { break };
        let here = Hwnd::of(&window);
        if windows.contains(&here) && !met.contains(&here) {
            met.push(here);
        }
        next = window.GetWindow(co::GW::HWNDNEXT).ok();
    }
    met
}

/// Whether the window in front, which has the keyboard, is one of this thread's and titled `title`. `None` while Windows
/// names no window in front or this thread's one does not tell its title.
pub(crate) fn is_foreground(title: &str) -> Option<bool> {
    let front = w::HWND::GetForegroundWindow()?;
    if front.GetWindowThreadProcessId().0 != w::GetCurrentThreadId() {
        return Some(false);
    }
    title_of(&front).map(|text| text == title)
}

/// The windows whose layered style this module added, so that making one opaque again removes only that.
static LAYERED_BY_US: LazyLock<Mutex<HashSet<isize>>> = LazyLock::new(Default::default);

fn layered_by_us<R>(f: impl FnOnce(&mut HashSet<isize>) -> R) -> R {
    f(&mut LAYERED_BY_US.lock().unwrap_or_else(PoisonError::into_inner))
}

/// Sets the window's opacity through a layered window, and sets it again on every call: the window system's own
/// style changes can drop the layered style, so a caller that keeps a window faded calls this each pass. Fully opaque
/// takes the layered style off again when this module added it.
pub(crate) fn set_opacity(hwnd: Hwnd, opacity: f32) -> bool {
    let window = hwnd.handle();
    let layered = window.style_ex().has(co::WS_EX::LAYERED);
    if opacity >= 1.0 {
        if layered && layered_by_us(|ours| ours.remove(&hwnd.0)) {
            window.set_style_ex(window.style_ex() & !co::WS_EX::LAYERED);
        }
        return true;
    }
    if !layered {
        window.set_style_ex(window.style_ex() | co::WS_EX::LAYERED);
        layered_by_us(|ours| ours.insert(hwnd.0));
    }
    let alpha = (opacity.max(0.0) * 255.0).round() as u8;
    window.SetLayeredWindowAttributes(w::COLORREF::from_rgb(0, 0, 0), alpha, co::LWA::ALPHA).is_ok()
}

/// Asks the window manager to round the window's corners as `corners` says. Windows 10 and older know no such attribute.
pub(crate) fn round_corners(hwnd: Hwnd, corners: Corners) -> bool {
    let preference = match corners {
        Corners::Square => co::DWMWCP::DONOTROUND,
        Corners::Small => co::DWMWCP::ROUNDSMALL,
        Corners::Round => co::DWMWCP::ROUND,
    };
    hwnd.handle().DwmSetWindowAttribute(w::DwmAttr::WindowCornerPreference(preference)).is_ok()
}

/// Owned snapshot of the window's baseline `ICON_SMALL` before custom icons were applied.
enum BaselineIcon {
    /// The window had no `ICON_SMALL` (`0`).
    None,
    /// An independent `CopyIcon` duplicate kept alive while saved and while restored onto the window.
    Owned(craft_win32::OwnedIcon),
}

impl BaselineIcon {
    /// Captures an owned baseline snapshot from `raw`. Returns `Some(BaselineIcon::None)` for `0`,
    /// `Some(BaselineIcon::Owned(_))` when `CopyIcon` succeeds on a non-zero handle, and `None`
    /// when `CopyIcon` fails on a non-zero handle.
    fn try_from_raw(raw: isize) -> Option<Self> {
        if raw == 0 { Some(Self::None) } else { craft_win32::OwnedIcon::clone_hicon(raw).map(Self::Owned) }
    }
}

/// Per-window ownership state for custom title-bar icons.
#[derive(Default)]
struct TitleBarIconState {
    /// The window's baseline `ICON_SMALL` before this crate replaced it (independently owned via
    /// `CopyIcon` when non-zero so it stays valid even if the windowing framework destroys its copy).
    baseline: Option<BaselineIcon>,
    /// The custom `HICON` currently assigned to `ICON_SMALL`, destroyed when replaced or on `WM_NCDESTROY`.
    custom_icon: Option<craft_win32::OwnedIcon>,
    /// Owned baseline copy currently assigned to `ICON_SMALL` after `TitleBarIcon::Default` restored
    /// it, kept alive until replaced or `WM_NCDESTROY`.
    restored_baseline: Option<craft_win32::OwnedIcon>,
    /// Custom `HICON` handles whose rollback was not confirmed on a live window, kept alive until
    /// a later confirmed `WM_SETICON` switches away from them or `WM_NCDESTROY` runs.
    retained_icons: Vec<craft_win32::OwnedIcon>,
}

static TITLE_BAR_ICONS: LazyLock<Mutex<HashMap<isize, TitleBarIconState>>> = LazyLock::new(Default::default);
static ACTIVE_ICON_OPS: LazyLock<Mutex<HashSet<isize>>> = LazyLock::new(Default::default);

/// Serializes icon operations per window across synchronous `SendMessageW(WM_SETICON)` dispatch so
/// a reentrant window procedure cannot mutate baseline or handle ownership under an outer call.
struct IconOpGuard(isize);

impl IconOpGuard {
    fn acquire(key: isize) -> Option<Self> {
        let inserted = ACTIVE_ICON_OPS.lock().unwrap_or_else(PoisonError::into_inner).insert(key);
        inserted.then(|| Self(key))
    }
}

impl Drop for IconOpGuard {
    fn drop(&mut self) {
        ACTIVE_ICON_OPS.lock().unwrap_or_else(PoisonError::into_inner).remove(&self.0);
    }
}

/// Upper bound on per-window unconfirmed custom `HICON` handles retained until a confirmed switch
/// or `WM_NCDESTROY`, preventing unbounded USER-object growth if a window consumes `WM_SETICON`.
const MAX_RETAINED_ICONS: usize = 8;

fn title_bar_icons<R>(f: impl FnOnce(&mut HashMap<isize, TitleBarIconState>) -> R) -> R {
    f(&mut TITLE_BAR_ICONS.lock().unwrap_or_else(PoisonError::into_inner))
}

/// Releases any `HICON` handles owned for `key` when the window receives `WM_NCDESTROY`.
fn forget_title_bar_icon(key: isize) {
    let removed = title_bar_icons(|icons| icons.remove(&key));
    drop(removed);
}

fn notify_frame_changed(window: &w::HWND) {
    let _ = window.SetWindowPos(
        w::HwndPlace::None,
        w::POINT::new(),
        w::SIZE::new(),
        co::SWP::FRAMECHANGED | co::SWP::NOMOVE | co::SWP::NOSIZE | co::SWP::NOZORDER | co::SWP::NOACTIVATE,
    );
}

enum RestoreAction {
    AlreadyDefault,
    /// Restore a saved owned (non-zero) baseline handle.
    RestoreOwned(isize),
    /// Saved baseline was empty (`0`); keep any late non-zero host icon if one replaced `active_custom`.
    RestoreEmpty {
        active_custom: isize,
    },
    /// No active custom icon, but previously unconfirmed custom handles are still retained.
    ReclaimRetained,
    CannotRestore,
}

fn finish_restore_state(key: isize, keep_restored_if: Option<isize>) {
    let old_handles = title_bar_icons(|icons| {
        icons.get_mut(&key).map(|state| {
            let old_custom = state.custom_icon.take();
            let old_restored = match state.baseline.take() {
                Some(BaselineIcon::Owned(copy)) => state.restored_baseline.replace(copy),
                _ => {
                    if keep_restored_if.is_some_and(|h| state.restored_baseline.as_ref().is_some_and(|r| r.as_lparam() == h)) {
                        None
                    } else {
                        state.restored_baseline.take()
                    }
                }
            };
            let old_retained = std::mem::take(&mut state.retained_icons);
            (old_custom, old_restored, old_retained)
        })
    });
    // Destroy previous handles strictly after `WM_SETICON`/`WM_GETICON` confirmed the window switched away from them.
    drop(old_handles);
}

fn save_recoverable_baseline(key: isize, handle: isize) {
    let recoverable = BaselineIcon::try_from_raw(handle);
    let old_baseline = title_bar_icons(|icons| {
        icons.get_mut(&key).and_then(|state| match recoverable {
            Some(copy) => state.baseline.replace(copy),
            None => state.baseline.take(),
        })
    });
    drop(old_baseline);
}

/// Attempts an allocation-free confirmation that no handle in `retained_icons` is still installed
/// in the window's native `ICON_SMALL` slot, releasing `retained_icons` only after `WM_SETICON`
/// and `WM_GETICON` confirm a non-retained handle occupies the slot.
fn try_reclaim_retained_icons(window: &w::HWND, key: isize) -> bool {
    let probe = title_bar_icons(|icons| icons.get(&key).and_then(|s| s.retained_icons.first().map(craft_win32::OwnedIcon::as_lparam)));
    let Some(probe) = probe else {
        return true;
    };
    let current = craft_win32::get_small_icon(window);
    if !window.IsWindow() {
        return false;
    }
    if current != 0 && !is_retained_icon(key, current) {
        let replaced = craft_win32::set_small_icon(window, current);
        let confirmed = craft_win32::get_small_icon(window) == current;
        if !window.IsWindow() {
            return false;
        }
        if replaced != 0 && replaced != current && !is_retained_icon(key, replaced) {
            // A newer non-retained host icon occupied the slot between `WM_GETICON` and
            // `WM_SETICON`; restore it before releasing retained handles.
            let _ = craft_win32::set_small_icon(window, replaced);
            let restored = craft_win32::get_small_icon(window) == replaced;
            if !window.IsWindow() || !restored {
                return false;
            }
            let old_retained = title_bar_icons(|icons| icons.get_mut(&key).map(|s| std::mem::take(&mut s.retained_icons)));
            drop(old_retained);
            return true;
        }
        if confirmed && (replaced == current || is_retained_icon(key, replaced)) {
            let old_retained = title_bar_icons(|icons| icons.get_mut(&key).map(|s| std::mem::take(&mut s.retained_icons)));
            drop(old_retained);
            return true;
        }
        return false;
    }
    if current == 0 {
        // Probe `WM_SETICON` forwarding without allocating a new `HICON` by temporarily setting an
        // already-retained handle and immediately restoring the displaced non-retained slot.
        let prev = craft_win32::set_small_icon(window, probe);
        let installed = craft_win32::get_small_icon(window) == probe;
        if !window.IsWindow() {
            return false;
        }
        if !installed {
            let _ = craft_win32::set_small_icon(window, prev);
            return false;
        }
        let target = if is_retained_icon(key, prev) { 0 } else { prev };
        let displaced = craft_win32::set_small_icon(window, target);
        let restored = craft_win32::get_small_icon(window) == target;
        if !window.IsWindow() || !restored || displaced != probe {
            return false;
        }
        let old_retained = title_bar_icons(|icons| icons.get_mut(&key).map(|s| std::mem::take(&mut s.retained_icons)));
        drop(old_retained);
        return true;
    }
    false
}

fn restore_original_small_icon(window: &w::HWND, key: isize) -> bool {
    let action = title_bar_icons(|icons| {
        let Some(state) = icons.get(&key) else {
            return RestoreAction::AlreadyDefault;
        };
        let Some(active_custom) = state.custom_icon.as_ref().map(craft_win32::OwnedIcon::as_lparam) else {
            // Already at Default unless an unconfirmed custom rollback handle is still retained.
            return if state.retained_icons.is_empty() { RestoreAction::AlreadyDefault } else { RestoreAction::ReclaimRetained };
        };
        match state.baseline.as_ref() {
            Some(BaselineIcon::Owned(copy)) => RestoreAction::RestoreOwned(copy.as_lparam()),
            Some(BaselineIcon::None) => RestoreAction::RestoreEmpty { active_custom },
            None => RestoreAction::CannotRestore,
        }
    });
    match action {
        RestoreAction::AlreadyDefault => true,
        RestoreAction::CannotRestore => false,
        RestoreAction::ReclaimRetained => {
            if !try_reclaim_retained_icons(window, key) {
                return false;
            }
            // Clear any baseline saved from an earlier rejected `Custom` call now that no custom
            // or retained handle remains active, so future `Custom` calls capture the live host icon.
            let old_baseline =
                title_bar_icons(|icons| icons.get_mut(&key).and_then(|state| if state.custom_icon.is_none() { state.baseline.take() } else { None }));
            drop(old_baseline);
            true
        }
        RestoreAction::RestoreOwned(orig) => {
            let replaced = craft_win32::set_small_icon(window, orig);
            let confirmed = craft_win32::get_small_icon(window) == orig;
            if !window.IsWindow() || !confirmed {
                return false;
            }
            // A consuming `WM_SETICON` handler typically returns `0` without updating the native slot;
            // re-probe once when `replaced == 0` so a legitimate empty-slot restore still confirms
            // via `WM_SETICON(orig)` returning `orig`, while a consuming handler stays unconfirmed.
            let slot_confirmed = if replaced != 0 {
                true
            } else {
                let probe = craft_win32::set_small_icon(window, orig);
                let still_ok = craft_win32::get_small_icon(window) == orig;
                if !window.IsWindow() {
                    return false;
                }
                still_ok && probe == orig
            };
            if !slot_confirmed {
                return false;
            }
            finish_restore_state(key, None);
            true
        }
        RestoreAction::RestoreEmpty { active_custom } => restore_empty_baseline_small_icon(window, key, active_custom),
    }
}

fn restore_empty_baseline_small_icon(window: &w::HWND, key: isize, active_custom: isize) -> bool {
    let current = craft_win32::get_small_icon(window);
    if !window.IsWindow() {
        return false;
    }
    if current != 0 && current != active_custom {
        if is_retained_icon(key, current) {
            return false;
        }
        // Confirm `active_custom` is no longer in the native `ICON_SMALL` slot while keeping `current`:
        // a custom `WM_GETICON` handler can return `current` even if the native slot still holds `active_custom`.
        let replaced = craft_win32::set_small_icon(window, current);
        let confirmed = craft_win32::get_small_icon(window) == current;
        if !window.IsWindow() {
            return false;
        }
        if replaced != 0 && replaced != current && replaced != active_custom && !is_retained_icon(key, replaced) {
            // Race: a newer host icon was installed between `WM_GETICON` and `WM_SETICON`; restore it.
            let _ = craft_win32::set_small_icon(window, replaced);
            let reinstalled = craft_win32::get_small_icon(window) == replaced;
            if !window.IsWindow() {
                return false;
            }
            if !reinstalled {
                save_recoverable_baseline(key, replaced);
                return false;
            }
            finish_restore_state(key, Some(replaced));
            return true;
        }
        if !confirmed || (replaced != current && replaced != active_custom) {
            return false;
        }
        finish_restore_state(key, Some(current));
        return true;
    }
    let prev = craft_win32::set_small_icon(window, 0);
    if craft_win32::get_small_icon(window) != 0 || !window.IsWindow() {
        return false;
    }
    if prev == 0 {
        // A consuming `WM_SETICON` + `WM_GETICON` handler returning `0` can leave `active_custom`
        // installed in the native slot. Probe forwarding without allocating by temporarily setting
        // `active_custom` and immediately restoring the displaced non-retained slot (or `0`).
        let probe_prev = craft_win32::set_small_icon(window, active_custom);
        let installed = craft_win32::get_small_icon(window) == active_custom;
        if !window.IsWindow() {
            return false;
        }
        if !installed {
            if probe_prev != 0 && probe_prev != active_custom && !is_retained_icon(key, probe_prev) {
                let _ = craft_win32::set_small_icon(window, probe_prev);
            }
            return false;
        }
        let target = if probe_prev == active_custom || is_retained_icon(key, probe_prev) { 0 } else { probe_prev };
        let displaced = craft_win32::set_small_icon(window, target);
        let restored = craft_win32::get_small_icon(window) == target;
        if !window.IsWindow() || !restored || displaced != active_custom {
            if target != 0 && window.IsWindow() {
                save_recoverable_baseline(key, target);
            }
            return false;
        }
        finish_restore_state(key, (target != 0).then_some(target));
        return true;
    }
    if prev != 0 && prev != active_custom && !is_retained_icon(key, prev) {
        // Race: the host installed a non-zero icon between `WM_GETICON` and `WM_SETICON`; restore it.
        let _ = craft_win32::set_small_icon(window, prev);
        let reinstalled = craft_win32::get_small_icon(window) == prev;
        if !window.IsWindow() {
            return false;
        }
        if !reinstalled {
            // Reinstalling `prev` did not confirm; preserve an owned copy of `prev` when possible
            // so a subsequent `Default` retries restoring it instead of discarding the target.
            save_recoverable_baseline(key, prev);
            return false;
        }
        finish_restore_state(key, Some(prev));
        return true;
    }
    finish_restore_state(key, None);
    true
}

fn build_custom_icon(window: &w::HWND, rgba: crate::title_bar_icon::RgbaIcon<'_>) -> Option<craft_win32::OwnedIcon> {
    let metrics = craft_win32::small_icon_metrics(window)?;
    let (cx, cy) = match metrics {
        craft_win32::SmallIconMetrics::Exact { width, height } => (width, height),
        craft_win32::SmallIconMetrics::Scaled { base_width, base_height, base_dpi, window_dpi } => (
            crate::title_bar_icon::scale_icon_metric(base_width, base_dpi, window_dpi),
            crate::title_bar_icon::scale_icon_metric(base_height, base_dpi, window_dpi),
        ),
    };
    let bgra = rgba.resize_to_top_down_bgra(cx, cy)?;
    let mask = crate::title_bar_icon::monochrome_mask_bytes(&bgra, cx, cy)?;
    craft_win32::OwnedIcon::from_top_down_bgra(&bgra, cx, cy, &mask)
}

fn matches_restored_baseline(key: isize, handle: isize) -> bool {
    title_bar_icons(|icons| icons.get(&key).and_then(|state| state.restored_baseline.as_ref()).is_some_and(|r| r.as_lparam() == handle))
}

fn is_retained_icon(key: isize, handle: isize) -> bool {
    handle != 0 && title_bar_icons(|icons| icons.get(&key).is_some_and(|state| state.retained_icons.iter().any(|r| r.as_lparam() == handle)))
}

#[derive(Clone, Copy)]
struct CustomPreflight {
    needs_initial_baseline: bool,
    can_upgrade_baseline: bool,
    active_custom: Option<isize>,
}

fn capture_candidate_baseline(key: isize, handle: isize, preflight: CustomPreflight) -> Result<Option<BaselineIcon>, ()> {
    if preflight.needs_initial_baseline {
        if matches_restored_baseline(key, handle) || Some(handle) == preflight.active_custom || is_retained_icon(key, handle) {
            return Ok(None);
        }
        return BaselineIcon::try_from_raw(handle).map(Some).ok_or(());
    }
    if preflight.can_upgrade_baseline {
        if handle == 0 || Some(handle) == preflight.active_custom || matches_restored_baseline(key, handle) || is_retained_icon(key, handle) {
            return Ok(None);
        }
        return BaselineIcon::try_from_raw(handle).map(Some).ok_or(());
    }
    Ok(None)
}

fn rollback_unconfirmed_custom(window: &w::HWND, key: isize, prev: isize, owned: craft_win32::OwnedIcon) {
    let replaced = craft_win32::set_small_icon(window, prev);
    let confirmed_removed = replaced == owned.as_lparam() && craft_win32::get_small_icon(window) == prev;
    if !confirmed_removed && window.IsWindow() {
        // Removal of `owned` was not confirmed on this live window; retain it until replaced or `WM_NCDESTROY`.
        title_bar_icons(|icons| icons.entry(key).or_default().retained_icons.push(owned));
    } else {
        drop(owned);
    }
}

fn set_custom_title_bar_icon(window: &w::HWND, key: isize, rgba: crate::title_bar_icon::RgbaIcon<'_>) -> bool {
    if title_bar_icons(|icons| icons.get(&key).is_some_and(|s| s.retained_icons.len() >= MAX_RETAINED_ICONS))
        && !try_reclaim_retained_icons(window, key)
    {
        return false;
    }
    let Some(owned) = build_custom_icon(window, rgba) else {
        return false;
    };
    let preflight = title_bar_icons(|icons| {
        let state = icons.get(&key);
        CustomPreflight {
            needs_initial_baseline: state.is_none_or(|s| s.baseline.is_none()),
            can_upgrade_baseline: state.is_none_or(|s| matches!(s.baseline, None | Some(BaselineIcon::None))),
            active_custom: state.and_then(|s| s.custom_icon.as_ref()).map(craft_win32::OwnedIcon::as_lparam),
        }
    });
    let pre_current = craft_win32::get_small_icon(window);
    if !window.IsWindow() {
        drop(owned);
        return false;
    }
    let Ok(mut pre_baseline) = capture_candidate_baseline(key, pre_current, preflight) else {
        drop(owned);
        return false;
    };

    let prev = craft_win32::set_small_icon(window, owned.as_lparam());
    let post_current = craft_win32::get_small_icon(window);
    if !window.IsWindow() {
        drop(pre_baseline);
        drop(owned);
        return false;
    }
    if post_current != owned.as_lparam() {
        if let Some(captured) = pre_baseline {
            let old = title_bar_icons(|icons| {
                let state = icons.entry(key).or_default();
                if matches!(state.baseline, None | Some(BaselineIcon::None)) { state.baseline.replace(captured) } else { Some(captured) }
            });
            drop(old);
        }
        if post_current == 0 || post_current == prev {
            rollback_unconfirmed_custom(window, key, prev, owned);
        } else {
            // `WM_GETICON` returned a different non-zero handle; avoid overwriting a newer host
            // choice with `prev`, and retain `owned` in case `WM_GETICON` bypassed the native slot.
            title_bar_icons(|icons| icons.entry(key).or_default().retained_icons.push(owned));
        }
        return false;
    }
    if preflight.can_upgrade_baseline && prev != pre_current {
        match capture_candidate_baseline(key, prev, preflight) {
            Ok(captured) => pre_baseline = captured,
            Err(()) => {
                // Roll back: we cannot guarantee baseline restoration for this handle.
                drop(pre_baseline);
                rollback_unconfirmed_custom(window, key, prev, owned);
                return false;
            }
        }
    }
    let old_handles = title_bar_icons(|icons| {
        let state = icons.entry(key).or_default();
        let old_restored = match state.restored_baseline.take() {
            Some(restored) if matches!(state.baseline, None | Some(BaselineIcon::None)) && restored.as_lparam() == prev => {
                // Reuse the owned baseline copy we restored earlier without re-copying.
                state.baseline = Some(BaselineIcon::Owned(restored));
                None
            }
            other => {
                if matches!(state.baseline, None | Some(BaselineIcon::None))
                    && let Some(captured) = pre_baseline.take()
                {
                    state.baseline = Some(captured);
                }
                other
            }
        };
        let old_custom = state.custom_icon.replace(owned);
        let old_retained = std::mem::take(&mut state.retained_icons);
        (old_custom, old_restored, pre_baseline, old_retained)
    });
    // Destroy replaced handles strictly after `WM_SETICON` confirmed the new icon is active.
    drop(old_handles);
    notify_frame_changed(window);
    true
}

/// Configures `hwnd`'s native title-bar icon across `Default` and `Custom` (DPI-aware `ICON_SMALL`),
/// leaving `ICON_BIG` (taskbar and Alt-Tab icons) and `WS_SYSMENU` untouched.
pub(crate) fn set_title_bar_icon(hwnd: Hwnd, icon: crate::native::TitleBarIcon<'_>) -> bool {
    let window = hwnd.handle();
    if window.GetWindowThreadProcessId().0 != w::GetCurrentThreadId() {
        return false;
    }
    let Some(_op_guard) = IconOpGuard::acquire(hwnd.0) else {
        return false;
    };
    if !craft_win32::on_window_destroy(hwnd.0, "craft-window/title-bar-icon", forget_title_bar_icon) {
        return false;
    }
    match icon {
        crate::native::TitleBarIcon::Default => {
            if !restore_original_small_icon(&window, hwnd.0) {
                return false;
            }
            notify_frame_changed(&window);
            true
        }
        crate::native::TitleBarIcon::Custom(rgba) => set_custom_title_bar_icon(&window, hwnd.0, rgba),
    }
}

fn rollback_unconfirmed_refresh(window: &w::HWND, key: isize, prev: isize, expected: isize) {
    let replaced = craft_win32::set_small_icon(window, prev);
    let confirmed_removed = replaced == expected && craft_win32::get_small_icon(window) == prev;
    if !confirmed_removed && window.IsWindow() {
        // Removal of `expected` was not confirmed; retain the active custom handle and mark the baseline
        // unresolved so `Default` reports failure instead of restoring an empty baseline over `prev`.
        title_bar_icons(|icons| {
            if let Some(state) = icons.get_mut(&key)
                && let Some(active) = state.custom_icon.take()
            {
                state.retained_icons.push(active);
                if !matches!(state.baseline, Some(BaselineIcon::Owned(_))) {
                    state.baseline = None;
                }
            }
        });
    }
}

/// Re-applies the active custom `ICON_SMALL` handle if another layer (such as `eframe`'s lazy
/// startup `AppTitleIconSetter`) overwrote `ICON_SMALL` after [`set_title_bar_icon`] ran.
///
/// If the initial baseline captured before `Custom` was empty (`0`) and the interrupting layer
/// installed the window's first non-zero `ICON_SMALL`, an owned `CopyIcon` snapshot of that icon
/// becomes the baseline so a later [`crate::native::TitleBarIcon::Default`] restores it cleanly;
/// an already captured non-zero baseline is never overwritten.
pub(crate) fn refresh_title_bar_icon(hwnd: Hwnd) -> bool {
    let window = hwnd.handle();
    if window.GetWindowThreadProcessId().0 != w::GetCurrentThreadId() {
        return false;
    }
    let Some(_op_guard) = IconOpGuard::acquire(hwnd.0) else {
        return false;
    };
    let (expected, can_upgrade_baseline, baseline_unresolved) = title_bar_icons(|icons| {
        icons
            .get(&hwnd.0)
            .and_then(|state| {
                let handle = state.custom_icon.as_ref()?.as_lparam();
                let upgrade = matches!(state.baseline, None | Some(BaselineIcon::None));
                Some((Some(handle), upgrade, state.baseline.is_none()))
            })
            .unwrap_or((None, false, false))
    });
    let Some(expected) = expected else {
        return false;
    };
    let current = craft_win32::get_small_icon(&window);
    if !window.IsWindow() || current == expected || (baseline_unresolved && current == 0) {
        return false;
    }
    let still_owned = title_bar_icons(|icons| icons.get(&hwnd.0).and_then(|s| s.custom_icon.as_ref()).is_some_and(|c| c.as_lparam() == expected));
    if !still_owned {
        return false;
    }
    let mut upgraded_baseline = if can_upgrade_baseline && current != 0 {
        if is_retained_icon(hwnd.0, current) {
            return false;
        }
        let Some(captured) = BaselineIcon::try_from_raw(current) else {
            return false;
        };
        Some(captured)
    } else {
        None
    };
    let prev = craft_win32::set_small_icon(&window, expected);
    if craft_win32::get_small_icon(&window) != expected || !window.IsWindow() {
        drop(upgraded_baseline);
        return false;
    }
    if can_upgrade_baseline && prev != current {
        if prev == 0 || prev == expected {
            upgraded_baseline = None;
        } else if !is_retained_icon(hwnd.0, prev)
            && let Some(captured) = BaselineIcon::try_from_raw(prev)
        {
            upgraded_baseline = Some(captured);
        } else {
            drop(upgraded_baseline);
            rollback_unconfirmed_refresh(&window, hwnd.0, prev, expected);
            return false;
        }
    }
    if let Some(captured) = upgraded_baseline {
        let old = title_bar_icons(|icons| {
            icons.get_mut(&hwnd.0).and_then(|state| {
                if matches!(state.baseline, None | Some(BaselineIcon::None)) { state.baseline.replace(captured) } else { Some(captured) }
            })
        });
        drop(old);
    }
    notify_frame_changed(&window);
    true
}

/// One pass of the borderless guard of an undecorated window (`crate::borderless`): takes off the caption and the thin
/// border that winit put back unless the app stated `Some(false)` with [`crate::native::set_draws_through_opengl`]
/// and the window's device context has no pixel format, in which case it puts back a caption an earlier pass took off.
/// It also moves a parked maximize clear of the taskbar. A window
/// in full screen keeps its rect: winit leaves `WS_MAXIMIZE` on a maximized window that enters full screen, so `IsZoomed` alone does not tell
/// the two apart. Returns whether it changed the window.
pub(crate) fn keep_borderless(hwnd: Hwnd, fullscreen: bool) -> bool {
    let window = hwnd.handle();
    let stripped = strip_caption(&window, fullscreen);
    (!fullscreen && keep_clear_of_the_taskbar(&window)) || stripped
}

/// The style bits [`strip_caption`] took off each window, so that a later `Some(false)` from
/// [`crate::native::set_draws_through_opengl`] puts back only those, and only on those windows.
static STRIPPED_BY_US: LazyLock<Mutex<HashMap<isize, CaptionState>>> = LazyLock::new(Default::default);

#[derive(Clone, Copy)]
enum CaptionState {
    Updating,
    Saved(co::WS),
}

fn stripped_by_us<R>(f: impl FnOnce(&mut HashMap<isize, CaptionState>) -> R) -> R {
    f(&mut STRIPPED_BY_US.lock().unwrap_or_else(PoisonError::into_inner))
}

fn forget_caption(key: isize) {
    stripped_by_us(|ours| ours.remove(&key));
}

/// Removes `WS_CAPTION` (which includes `WS_BORDER`) and has Windows recalculate the frame. When the window should keep
/// its caption (the app stated `Some(false)` with [`crate::native::set_draws_through_opengl`] and the window's device
/// context has no pixel format), it instead puts back the bits an earlier pass took off, once the window is not in full
/// screen (`fullscreen`). When the recalculation fails, it restores the old style so that the next pass tries again.
/// Returns whether it left the window changed: it does not when the style needed no change, or when the recalculation
/// failed and the style went back.
fn strip_caption(window: &w::HWND, fullscreen: bool) -> bool {
    if window.GetWindowThreadProcessId().0 != w::GetCurrentThreadId() {
        return false;
    }
    let key = Hwnd::of(window).0;
    let removed = match stripped_by_us(|ours| ours.get(&key).copied()) {
        Some(CaptionState::Updating) => return false,
        Some(CaptionState::Saved(bits)) => Some(bits),
        None => None,
    };
    let style = window.style();
    let opengl = draws_through_opengl(window);
    if let (Some(removed), false) = (removed, opengl) {
        if crate::borderless::with_caption(style.raw(), opengl, removed.raw(), fullscreen).is_none() {
            // In full screen the bits wait for the window to leave it; otherwise winit has put them back already.
            if !fullscreen {
                stripped_by_us(|ours| ours.remove(&key));
            }
            return false;
        }
        return restyle_caption(window, style, style | removed, Some(removed));
    }
    if crate::borderless::without_caption(style.raw(), opengl).is_none() {
        return false;
    }
    if !craft_win32::on_window_destroy(key, "craft-window/caption", forget_caption) {
        return false;
    }
    let caption = co::WS::CAPTION | co::WS::BORDER;
    restyle_caption(window, style, style & !caption, removed)
}

fn restyle_caption(window: &w::HWND, old: co::WS, new: co::WS, saved_before: Option<co::WS>) -> bool {
    let key = Hwnd::of(window).0;
    stripped_by_us(|ours| ours.insert(key, CaptionState::Updating));
    let recalculated = restyle(window, old, new);
    let actual = window.style();
    let removed = old & !new & !actual;
    let saved = saved_before.map_or(removed, |bits| bits | removed);
    stripped_by_us(|ours| {
        let Entry::Occupied(mut entry) = ours.entry(key) else {
            return false;
        };
        if !matches!(entry.get(), CaptionState::Updating) {
            return false;
        }
        if (saved & !actual).raw() == 0 {
            entry.remove();
        } else {
            entry.insert(CaptionState::Saved(saved));
        }
        recalculated && old != actual
    })
}

/// Sets `window`'s style from `old` to `new` and has Windows recalculate the frame. When the recalculation fails, the
/// style goes back to `old`. Returns whether the new style stayed.
fn restyle(window: &w::HWND, old: co::WS, new: co::WS) -> bool {
    window.set_style(new);
    let recalculated = window
        .SetWindowPos(
            w::HwndPlace::None,
            w::POINT::new(),
            w::SIZE::new(),
            co::SWP::FRAMECHANGED | co::SWP::NOCOPYBITS | co::SWP::NOMOVE | co::SWP::NOSIZE | co::SWP::NOZORDER | co::SWP::NOACTIVATE,
        )
        .is_ok();
    if !recalculated {
        // The old style goes back on, so the next pass finds it and makes the style change and the recalculation again.
        window.set_style(old);
    }
    recalculated
}

/// Returns `true` when the app stated nothing or `Some(true)` with [`crate::native::set_draws_through_opengl`].
/// For `Some(false)`, it returns whether `window`'s device context has a pixel format, which WGL sets and Direct3D
/// and Vulkan leave unset. A window with no surface yet answers `false` in that case, and a later pass asks again.
fn draws_through_opengl(window: &w::HWND) -> bool {
    match crate::native::stated_opengl() {
        None | Some(true) => true,
        Some(false) => window.GetDC().is_ok_and(|dc| dc.GetPixelFormat().is_ok()),
    }
}

/// Moves a maximized window whose rect runs under a taskbar on any edge back inside the work area plus its frame, and
/// repaints it; a maximize covering its whole monitor stops one pixel short of each edge with an auto-hidden taskbar.
/// Returns whether it moved the window.
fn keep_clear_of_the_taskbar(window: &w::HWND) -> bool {
    use crate::borderless::{clamped_rect, covers, frame_limit, short_of_autohide_taskbars};
    if !window.IsZoomed() {
        return false;
    }
    let (Ok(r), Ok(info)) = (window.GetWindowRect(), window.MonitorFromWindow(co::MONITOR::DEFAULTTONEAREST).GetMonitorInfo()) else {
        return false;
    };
    let (m, k) = (info.rcMonitor, info.rcWork);
    let (rect, monitor, work) = ((r.left, r.top, r.right, r.bottom), (m.left, m.top, m.right, m.bottom), (k.left, k.top, k.right, k.bottom));
    // The taskbars are looked up only while the window covers its whole monitor, which it no longer does once trimmed.
    let Some((left, top, right, bottom)) = clamped_rect(rect, monitor, work, frame_limit(craft_win32::window_dpi(window)))
        .or_else(|| covers(rect, monitor).then(|| short_of_autohide_taskbars(rect, monitor, work, &taskbar_edges(monitor))).flatten())
    else {
        return false;
    };
    let (Some(width), Some(height)) = (right.checked_sub(left), bottom.checked_sub(top)) else {
        return false;
    };
    // The frame moves while winit keeps the client rect on the work area: `NOCOPYBITS` and the invalidation have the
    // whole window drawn again instead of the old frame's pixels being copied into the app's title bar.
    let moved = window
        .SetWindowPos(
            w::HwndPlace::None,
            w::POINT { x: left, y: top },
            w::SIZE { cx: width, cy: height },
            co::SWP::FRAMECHANGED | co::SWP::NOCOPYBITS | co::SWP::NOZORDER | co::SWP::NOACTIVATE,
        )
        .is_ok();
    let _ = window.InvalidateRect(None, false);
    moved
}

/// The edges of `monitor` that have a taskbar, shown or auto-hidden: the primary monitor's `Shell_TrayWnd` window and
/// the other monitors' `Shell_SecondaryTrayWnd` windows.
fn taskbar_edges(monitor: crate::borderless::Rect) -> Vec<crate::borderless::Side> {
    use winsafe::prelude::Handle;
    let mut edges = Vec::new();
    for class in ["Shell_TrayWnd", "Shell_SecondaryTrayWnd"] {
        let mut after: Option<w::HWND> = None;
        // A monitor has at most one taskbar; the bound ends the walk if the shell keeps returning windows.
        for _ in 0..64 {
            let Ok(Some(tray)) = w::HWND::NULL.FindWindowEx(after.as_ref(), w::AtomStr::from_str(class), None) else {
                break;
            };
            if let Ok(r) = tray.GetWindowRect() {
                edges.extend(crate::borderless::taskbar_edge((r.left, r.top, r.right, r.bottom), monitor));
            }
            after = Some(tray);
        }
    }
    edges
}

/// Puts the procedure on `hwnd`, answering the hit test and the maximize button's pointer from `hits`. Returns whether
/// the window is routed (a window routed before keeps its first `hits`).
pub(crate) fn route(hwnd: Hwnd, hits: Arc<dyn Hits>) -> bool {
    if routed(|routed| routed.contains_key(&hwnd.0)) {
        return true;
    }
    if !craft_win32::try_subclass(hwnd.0, handler) {
        return false;
    }
    routed(|routed| routed.insert(hwnd.0, Routed { hits, tracking: false, over: false, pressed: false }));
    true
}

/// The messages this module answers; the window's own procedure gets the rest.
fn handler(window: &w::HWND, message: co::WM, wparam: usize, lparam: isize) -> Option<isize> {
    if message == co::WM::NCDESTROY {
        routed(|routed| routed.remove(&Hwnd::of(window).0));
        return None;
    }
    answer(window, message, wparam, lparam)
}

/// The result of a message this module handles, `None` to leave it to the window.
fn answer(window: &w::HWND, message: co::WM, wparam: usize, lparam: isize) -> Option<isize> {
    let key = Hwnd::of(window).0;
    let hits = routed(|routed| routed.get(&key).map(|held| held.hits.clone()))?;
    match message {
        // A window that grows shows its own surface in the new area until the app's next frame reaches it: black, or
        // a frame Windows painted there earlier. Filling it now, before that frame, shows the app's background
        // instead.
        co::WM::SIZE => {
            if let Some(color) = hits.background() {
                fill(window, color);
            }
            None
        }
        co::WM::MOUSEACTIVATE if !hits.activates() => Some(MA_NO_ACTIVATE),
        co::WM::NCHITTEST => {
            let zone = hits.zone_at(client_of(window, lparam)?);
            hit_code(zone).and_then(|code| isize::try_from(code).ok())
        }
        co::WM::NCMOUSEMOVE if wparam == HT_MAX_BUTTON => {
            let (arm, entered) = routed(|routed| {
                let held = routed.get_mut(&key)?;
                let arm = !std::mem::replace(&mut held.tracking, true);
                Some((arm, !std::mem::replace(&mut held.over, true)))
            })?;
            if arm {
                track_leave(window);
            }
            if entered {
                hits.caption(CaptionEvent::Hover(Button::Maximize));
            }
            Some(0)
        }
        co::WM::NCMOUSEMOVE => {
            left(&key, &hits);
            None
        }
        co::WM::NCMOUSELEAVE => {
            routed(|routed| routed.get_mut(&key).map(|held| held.tracking = false));
            left(&key, &hits);
            None
        }
        co::WM::NCLBUTTONDOWN | co::WM::NCLBUTTONDBLCLK if wparam == HT_MAX_BUTTON => {
            routed(|routed| routed.get_mut(&key).map(|held| held.pressed = true));
            hits.caption(CaptionEvent::Press(Button::Maximize));
            Some(0)
        }
        // The window's own handling of this release would maximize the window; the app's button does it.
        co::WM::NCLBUTTONUP if wparam == HT_MAX_BUTTON => {
            if routed(|routed| routed.get_mut(&key).is_some_and(|held| std::mem::take(&mut held.pressed))) {
                hits.caption(CaptionEvent::Release(Button::Maximize));
            }
            Some(0)
        }
        // The drag area is the window's caption to the system, which would maximize on a double click and open the
        // system menu on a right click; the app's band decides both, so the pointer events reach it.
        co::WM::NCLBUTTONDBLCLK if wparam == HT_CAPTION => {
            hits.caption(CaptionEvent::BandDouble(client_of(window, lparam)?));
            Some(0)
        }
        co::WM::NCRBUTTONDOWN if wparam == HT_CAPTION => Some(0),
        co::WM::NCRBUTTONUP if wparam == HT_CAPTION => {
            hits.caption(CaptionEvent::BandMenu(client_of(window, lparam)?));
            Some(0)
        }
        _ => None,
    }
}

/// Fills the window's client area, the whole window under an app-drawn frame, with `color` (red, green, blue).
fn fill(window: &w::HWND, [r, g, b]: [u8; 3]) {
    let (Ok(rect), Ok(hdc)) = (window.GetClientRect(), window.GetDC()) else { return };
    if let Ok(brush) = w::HBRUSH::CreateSolidBrush(w::COLORREF::from_rgb(r, g, b)) {
        // A failed fill leaves the surface as it was, which is what the window showed before.
        let _ = hdc.FillRect(rect, &brush);
    }
}

/// The client pixel a mouse message's screen position `lparam` (signed low and high words) names.
fn client_of(window: &w::HWND, lparam: isize) -> Option<[f32; 2]> {
    let screen = w::POINT::with(i32::from(lparam as i16), i32::from((lparam >> 16) as i16));
    let client = window.ScreenToClient(screen).ok()?;
    Some([client.x as f32, client.y as f32])
}

/// The pointer is no longer on the maximize button: its hover ends, and a press that began there is cancelled.
fn left(key: &isize, hits: &Arc<dyn Hits>) {
    let ended = routed(|routed| {
        let held = routed.get_mut(key)?;
        let was = std::mem::take(&mut held.over);
        was.then(|| std::mem::take(&mut held.pressed))
    });
    match ended {
        Some(true) => hits.caption(CaptionEvent::Cancel),
        Some(false) => hits.caption(CaptionEvent::Leave),
        None => {}
    }
}

/// Asks for a `WM_NCMOUSELEAVE` when the pointer leaves the window's non-client area.
fn track_leave(window: &w::HWND) {
    let mut track = w::TRACKMOUSEEVENT::default();
    track.dwFlags = co::TME::LEAVE | co::TME::NONCLIENT;
    track.hwndTrack = Hwnd::of(window).handle();
    // A failed request only means the leave is noticed at the next move over another zone.
    let _ = w::TrackMouseEvent(&mut track);
}

/// A window with no graphics surface: the system itself composes it from a picture with alpha, whose place, size and pixels
/// change in one call. No frame shows a part of the old rects with the new ones.
///
/// It is as large as what its rects cover on the desktop, to keep the picture small. It opens on the thread of the app's
/// windows and so with their DPI awareness: its physical pixels are theirs.
pub(crate) struct Rects {
    window: Hwnd,
    /// `None` while the window is hidden.
    shown: Option<ShownRects>,
}

impl Rects {
    /// `None` where the system gives no window.
    pub(crate) fn open() -> Option<Self> {
        Some(Rects { window: Hwnd::of(&craft_win32::picture_window().ok()?), shown: None })
    }

    /// Applies `change` and leaves the window's place, its size and the focus alone.
    fn set(&self, order: w::HwndPlace, change: co::SWP) -> bool {
        let keep = co::SWP::NOMOVE | co::SWP::NOSIZE | co::SWP::NOACTIVATE;
        self.window.handle().SetWindowPos(order, w::POINT::default(), w::SIZE::default(), keep | change).is_ok()
    }
}

impl RectsWindow for Rects {
    fn show(&mut self, origin: [i32; 2], size: [u32; 2], rects: &[FilledRect]) -> bool {
        let next = ShownRects { origin, size, rects: rects.to_vec() };
        if self.shown.as_ref() != Some(&next) {
            let Some(picture) = Picture::of(&next, desktop()) else { return self.hide() };
            if picture.put(&self.window.handle()).is_err() {
                return false;
            }
            self.shown = Some(next);
        }
        // Every time: nothing tells that another topmost window came in front.
        self.set(w::HwndPlace::Place(co::HWND_PLACE::TOPMOST), co::SWP::SHOWWINDOW)
    }

    fn hide(&mut self) -> bool {
        self.shown.take().is_none() || self.set(w::HwndPlace::None, co::SWP::NOZORDER | co::SWP::HIDEWINDOW)
    }
}

impl Drop for Rects {
    fn drop(&mut self) {
        // An error means the window is gone already.
        let _ = self.window.handle().DestroyWindow();
    }
}

/// The left, top, right and bottom of the desktop, all displays together, in physical pixels.
fn desktop() -> [i64; 4] {
    let [left, top, width, height] = [co::SM::XVIRTUALSCREEN, co::SM::YVIRTUALSCREEN, co::SM::CXVIRTUALSCREEN, co::SM::CYVIRTUALSCREEN]
        .map(|of| i64::from(w::GetSystemMetrics(of)));
    [left, top, left + width, top + height]
}

/// The part of `a` inside `b`, both a left, top, right and bottom; `None` when it is empty.
fn overlap(a: [i64; 4], b: [i64; 4]) -> Option<[i64; 4]> {
    let both = [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
    (both[0] < both[2] && both[1] < both[3]).then_some(both)
}

/// The pixels of a window.
struct Picture {
    at: w::POINT,
    size: w::SIZE,
    /// The rows from the top, each pixel its alpha, red, green and blue from the highest byte down.
    pixels: Vec<u32>,
}

impl Picture {
    /// What `shown` shows on `desktop`, in the smallest window that holds it; `None` for nothing.
    fn of(shown: &ShownRects, desktop: [i64; 4]) -> Option<Self> {
        let ([x, y], [width, height]) = (shown.origin.map(i64::from), shown.size.map(i64::from));
        let inside = overlap([x, y, x + width, y + height], desktop)?;
        let on_desktop = |filled: &FilledRect| {
            let [left, top, right, bottom] = filled.rect.map(i64::from);
            Some((overlap([left + x, top + y, right + x, bottom + y], inside)?, filled.color))
        };
        let parts: Vec<_> = shown.rects.iter().filter_map(on_desktop).collect();
        let around = |a: [i64; 4], b: [i64; 4]| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])];
        let [left, top, right, bottom] = parts.iter().map(|(part, _)| *part).reduce(around)?;
        // Within the desktop, so every number fits.
        let (width, height) = ((right - left) as usize, (bottom - top) as usize);
        let mut pixels = vec![0; width * height];
        for ([from, above, to, below], [red, green, blue, alpha]) in parts {
            let columns = (from - left) as usize..(to - left) as usize;
            for row in pixels.chunks_exact_mut(width).take((below - top) as usize).skip((above - top) as usize) {
                row[columns.clone()].fill(u32::from_be_bytes([alpha, red, green, blue]));
            }
        }
        Some(Picture { at: w::POINT::with(left as i32, top as i32), size: w::SIZE::with(width as i32, height as i32), pixels })
    }

    /// Gives `window` this place, size and look at once.
    fn put(mut self, window: &w::HWND) -> w::SysResult<()> {
        let source = w::HDC::NULL.CreateCompatibleDC()?;
        let bitmap = w::HBITMAP::CreateBitmap(self.size, 1, u32::BITS, self.pixels.as_mut_ptr().cast())?;
        let _selected = source.SelectObject(&*bitmap)?;
        let mut blend = w::BLENDFUNCTION::default();
        blend.SourceConstantAlpha = u8::MAX;
        let corner = w::POINT::default();
        window.UpdateLayeredWindow(
            None,
            Some(&self.at),
            Some(&self.size),
            Some(&source),
            Some(&corner),
            w::COLORREF::from_rgb(0, 0, 0),
            &blend,
            co::ULW::ALPHA,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::IconOpGuard;

    #[test]
    fn icon_op_guard_rejects_consecutive_reentry_until_dropped() {
        const KEY: isize = 0x51A7_1C0E;
        let outer = IconOpGuard::acquire(KEY);
        assert!(outer.is_some(), "initial acquisition should succeed");
        assert!(IconOpGuard::acquire(KEY).is_none(), "first reentrant acquisition must be rejected");
        assert!(IconOpGuard::acquire(KEY).is_none(), "second reentrant acquisition must still be rejected");
        drop(outer);
        assert!(IconOpGuard::acquire(KEY).is_some(), "acquisition must succeed again after outer guard drops");
    }
}
