//! The Accessibility framework's settings that need `unsafe`: a function newer than the oldest macOS the apps run on,
//! looked up by name so an app still starts where it is missing.

use std::sync::OnceLock;

use objc2::rc::autoreleasepool;
use objc2::runtime::Bool;

/// `BOOL AXPrefersNonBlinkingTextInsertionIndicator(void)`, declared in `Accessibility/AXSettings.h`.
type Preference = unsafe extern "C" fn() -> Bool;

/// Whether the user asks for a text caret that doesn't blink
/// (<https://developer.apple.com/documentation/accessibility/accessibilitysettings/prefersnonblinkingtextinsertionindicator>).
/// `None` before macOS 15, which doesn't have the setting.
pub fn prefers_non_blinking_caret() -> Option<bool> {
    static PREFERENCE: OnceLock<Option<Preference>> = OnceLock::new();
    let preference = (*PREFERENCE.get_or_init(look_up))?;
    // SAFETY: `look_up` gives this symbol the type its header declares. The function takes no arguments, and the
    // framework that holds it is never unloaded.
    Some(autoreleasepool(|_| unsafe { preference() }).as_bool())
}

fn look_up() -> Option<Preference> {
    // SAFETY: both strings are NUL-terminated and live for the program. The handle is not closed, so the framework
    // stays loaded for as long as the function can be called.
    let symbol = unsafe {
        let framework = libc::dlopen(c"/System/Library/Frameworks/Accessibility.framework/Accessibility".as_ptr(), libc::RTLD_LAZY);
        if framework.is_null() {
            return None;
        }
        libc::dlsym(framework, c"AXPrefersNonBlinkingTextInsertionIndicator".as_ptr())
    };
    if symbol.is_null() {
        return None;
    }
    // SAFETY: the symbol is a C function of this type (`Preference`), and it is not null.
    Some(unsafe { std::mem::transmute::<*mut libc::c_void, Preference>(symbol) })
}

#[cfg(test)]
mod tests {
    use objc2_foundation::{NSOperatingSystemVersion, NSProcessInfo};

    /// The setting is found on every macOS that has it, from a thread other than the main one, and on no other.
    #[test]
    fn the_caret_setting_answers_from_macos_15_on() {
        let since = NSOperatingSystemVersion { majorVersion: 15, minorVersion: 0, patchVersion: 0 };
        let has_it = NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(since);
        assert_eq!(super::prefers_non_blinking_caret().is_some(), has_it);
    }
}
