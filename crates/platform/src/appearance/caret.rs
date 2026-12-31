//! How the system blinks a text caret, and what each source's values mean.

use std::time::Duration;

/// How long a blinking caret shows, then hides. A caret the system keeps steady never hides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaretBlink {
    /// In milliseconds, never 0.
    shown: u32,
    /// In milliseconds; 0 is a steady caret.
    hidden: u32,
}

/// The shortest time a caret shows or hides, in milliseconds. A shorter one is no answer: it flickers and repaints
/// the window many times a second.
const SHORTEST: u64 = 50;
/// The longest time a caret shows or hides, in milliseconds. A caret that shows longer than this is steady, which is
/// how a very long period turns blinking off; one that hides longer is no answer.
const LONGEST: u64 = 60_000;

impl Default for CaretBlink {
    fn default() -> Self {
        CaretBlink::DEFAULT
    }
}

impl CaretBlink {
    /// A caret that doesn't blink.
    pub const STEADY: CaretBlink = CaretBlink { shown: 1, hidden: 0 };
    /// The blink where the system gives none: 530 ms shown, 530 ms hidden.
    pub const DEFAULT: CaretBlink = CaretBlink { shown: 530, hidden: 530 };

    /// A caret that shows for `shown` milliseconds, then hides for `hidden`.
    /// A `shown` of 0 returns `None`. Otherwise, a `hidden` of 0 or a `shown` over a minute returns a steady caret.
    /// After those checks, either time under 50 ms or a `hidden` over a minute returns `None`.
    pub fn from_millis(shown: u64, hidden: u64) -> Option<CaretBlink> {
        if shown == 0 {
            return None;
        }
        if hidden == 0 || shown > LONGEST {
            return Some(CaretBlink::STEADY);
        }
        if shown < SHORTEST || !(SHORTEST..=LONGEST).contains(&hidden) {
            return None;
        }
        Some(CaretBlink { shown: u32::try_from(shown).ok()?, hidden: u32::try_from(hidden).ok()? })
    }

    /// How long the caret shows, then how long it hides; `None` for a steady caret. Neither is zero.
    pub const fn phases(self) -> Option<(Duration, Duration)> {
        if self.hidden == 0 {
            return None;
        }
        Some((Duration::from_millis(self.shown as u64), Duration::from_millis(self.hidden as u64)))
    }

    /// The code an atomic slot keeps for `blink`: 0 for no answer.
    #[cfg(any(not(target_arch = "wasm32"), feature = "testing", test))]
    pub(super) fn code(blink: Option<CaretBlink>) -> u64 {
        blink.map_or(0, |blink| (u64::from(blink.shown) << 32) | u64::from(blink.hidden))
    }

    /// The blink `code` gave the code of.
    pub(super) fn from_code(code: u64) -> Option<CaretBlink> {
        let blink = CaretBlink { shown: (code >> 32) as u32, hidden: code as u32 };
        (code != 0).then_some(blink)
    }
}

/// Windows' `GetCaretBlinkTime`: the milliseconds between two inversions of the caret, `u32::MAX` (`INFINITE`) when it
/// doesn't blink and 0 when the call failed
/// (<https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getcaretblinktime>).
/// Returns `None` for a failed call and `Some(None)` for an unusable blink time.
#[cfg(any(windows, test))]
pub(super) fn from_windows(millis: u32) -> Option<Option<CaretBlink>> {
    match millis {
        0 => None,
        u32::MAX => Some(Some(CaretBlink::STEADY)),
        _ => Some(CaretBlink::from_millis(millis.into(), millis.into())),
    }
}

/// macOS' settings. `steady` is the accessibility setting for a caret that doesn't blink
/// (<https://developer.apple.com/documentation/accessibility/accessibilitysettings/prefersnonblinkingtextinsertionindicator>).
/// `on` and `off` are the user defaults `NSTextInsertionPointBlinkPeriodOn` and `NSTextInsertionPointBlinkPeriodOff`
/// in milliseconds, `None` where not set
/// (<https://chromium.googlesource.com/chromium/src/+/main/ui/base/cocoa/defaults_utils.mm>). One that is set alone
/// stands for both, and a negative one is no answer.
#[cfg(any(target_os = "macos", test))]
pub(super) fn from_macos(steady: bool, on: Option<i64>, off: Option<i64>) -> Option<CaretBlink> {
    if steady {
        return Some(CaretBlink::STEADY);
    }
    let shown = u64::try_from(on.or(off)?).ok()?;
    let hidden = u64::try_from(off.or(on)?).ok()?;
    CaretBlink::from_millis(shown, hidden)
}

/// GTK's settings: `blink` is `gtk-cursor-blink`, whether the caret blinks, and `cycle` is `gtk-cursor-blink-time`, the
/// milliseconds of a whole blink (<https://docs.gtk.org/gtk4/property.Settings.gtk-cursor-blink-time.html>). The caret
/// hides for half of it. GNOME keeps the same two values under `org.gnome.desktop.interface`.
#[cfg(any(all(unix, not(target_os = "macos"), not(target_arch = "wasm32")), test))]
pub(super) fn from_gtk(blink: Option<bool>, cycle: Option<i32>) -> Option<CaretBlink> {
    if blink == Some(false) {
        return Some(CaretBlink::STEADY);
    }
    let cycle = u64::try_from(cycle?).ok()?;
    // A cycle of 0 or 1 has no half to hide for; it is too short, not steady.
    let hidden = (cycle / 2).max(1);
    CaretBlink::from_millis(cycle.saturating_sub(hidden), hidden)
}

#[cfg(test)]
mod tests {
    use super::{CaretBlink, from_gtk, from_macos, from_windows};

    fn blinking(shown: u64, hidden: u64) -> Option<CaretBlink> {
        CaretBlink::from_millis(shown, hidden).filter(|blink| blink.phases().is_some())
    }

    /// Each system's own way to say "don't blink" is a steady caret, and a value it can't mean is no answer, never a
    /// steady caret or a flicker.
    #[test]
    fn each_systems_values_read_as_a_rate_a_steady_caret_or_no_answer() {
        assert!(blinking(400, 400).is_some());
        assert_eq!(from_windows(400), Some(blinking(400, 400)));
        assert_eq!(from_windows(u32::MAX), Some(Some(CaretBlink::STEADY)), "INFINITE is a caret that doesn't blink");
        assert_eq!(from_windows(0), None, "0 is a failed call");
        assert_eq!(from_windows(49), Some(None), "an unusable rate is an answer");

        assert_eq!(from_macos(false, Some(700), Some(300)), blinking(700, 300));
        assert_eq!(from_macos(false, Some(700), None), blinking(700, 700), "one period set alone stands for both");
        assert_eq!(from_macos(false, None, Some(300)), blinking(300, 300));
        assert_eq!(from_macos(true, Some(700), Some(300)), Some(CaretBlink::STEADY), "the accessibility setting wins");
        assert_eq!(from_macos(false, Some(200_000_000_000), Some(0)), Some(CaretBlink::STEADY));
        for (on, off) in [(None, None), (Some(0), Some(0)), (Some(-1), Some(300)), (Some(300), Some(-1))] {
            assert_eq!(from_macos(false, on, off), None, "{on:?} {off:?}");
        }

        assert_eq!(from_gtk(Some(true), Some(1200)), blinking(600, 600), "the time is a whole cycle");
        assert_eq!(from_gtk(None, Some(1200)), blinking(600, 600));
        assert_eq!(from_gtk(Some(false), Some(1200)), Some(CaretBlink::STEADY));
        assert_eq!(from_gtk(Some(false), None), Some(CaretBlink::STEADY));
        for cycle in [None, Some(-1200), Some(0), Some(1), Some(20)] {
            assert_eq!(from_gtk(Some(true), cycle), None, "{cycle:?}");
        }
    }

    /// A time too short to see is no answer, a caret shown for over a minute is steady, and one hidden for over a
    /// minute is no answer.
    #[test]
    fn times_outside_the_range_never_hide_the_caret_for_good_or_make_it_flicker() {
        assert_eq!(CaretBlink::from_millis(49, 500), None);
        assert_eq!(CaretBlink::from_millis(500, 49), None);
        assert!(blinking(50, 50).is_some());
        assert!(blinking(60_000, 60_000).is_some());
        assert_eq!(CaretBlink::from_millis(60_001, 500), Some(CaretBlink::STEADY));
        assert_eq!(CaretBlink::from_millis(500, 60_001), None);
        assert_eq!(CaretBlink::from_millis(0, 0), None);
        assert_eq!(CaretBlink::from_millis(u64::MAX, u64::MAX), Some(CaretBlink::STEADY));
    }

    /// A slot tells no answer, a steady caret and a rate with two different times apart.
    #[test]
    fn a_slot_keeps_the_blink_it_was_given() {
        for blink in [None, Some(CaretBlink::STEADY), blinking(700, 300)] {
            assert_eq!(CaretBlink::from_code(CaretBlink::code(blink)), blink);
        }
    }
}
