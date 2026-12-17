//! Reading and one explicit write of the default handler for a single UTType.
//!
//! macOS 12.0 or newer is required for the content-type APIs used here. On macOS 11 the setter
//! does not exist, so callers should show Finder instructions instead of calling this. This
//! module never registers a bundle, never writes a preferences file, and never touches per-file
//! overrides: one call changes one content type for one app, and only after the caller decides
//! to write.

use std::sync::mpsc;

use objc2::rc::Retained;
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSError, NSProcessInfo, NSString, NSURL};
use objc2_uniform_type_identifiers::UTType;

/// The result of one `setDefaultApplicationAtURL:toOpenContentType:completionHandler:` call,
/// tagged with the caller's operation id.
#[derive(Debug, PartialEq, Eq)]
pub struct DefaultChange {
    /// The caller's id, echoed so a late callback cannot be mistaken for a newer request.
    pub operation: u64,
    /// `true` when AppKit delivered no error. This is not proof that the new default took
    /// effect; the caller must read the handler back and compare the bundle URL.
    pub accepted: bool,
}

impl DefaultChange {
    fn new(operation: u64, accepted: bool) -> Self {
        Self { operation, accepted }
    }
}

/// True when two URLs address the same application bundle, using `isEqual:`.
///
/// Read-only: this registers nothing and changes no association. Callers use it for the
/// readback after a write, so a different build of the same app is not treated as success.
pub fn same_application(left: &NSURL, right: &NSURL) -> bool {
    // SAFETY: both arguments are live `NSURL` objects; `isEqual:` accepts any object and
    // returns a Boolean, and neither pointer is null here.
    unsafe { objc2::msg_send![left, isEqual: right] }
}

/// The OS version as (major, minor, patch).
pub fn operating_system_version() -> (u64, u64, u64) {
    let version = NSProcessInfo::processInfo().operatingSystemVersion();
    (version.majorVersion as u64, version.minorVersion as u64, version.patchVersion as u64)
}

/// The content-type read and write APIs exist from macOS 12.0.
pub fn type_apis_supported(version: (u64, u64, u64)) -> bool {
    version.0 >= 12
}

/// Resolves a filename extension to a UTType at runtime, without storing a hardcoded dynamic
/// identifier. Returns `None` when the OS has no type for that extension; the caller then shows
/// that no handler is available rather than guessing.
pub fn resolve_type(extension: &str) -> Option<Retained<UTType>> {
    let extension = NSString::from_str(extension.trim_start_matches('.'));
    UTType::typeWithFilenameExtension(&extension)
}

/// Reads the current handler and the apps the system offers for one content type.
pub struct HandlerLookup {
    workspace: Retained<NSWorkspace>,
}

impl Default for HandlerLookup {
    fn default() -> Self {
        Self::new()
    }
}

impl HandlerLookup {
    /// The shared workspace; safe to call more than once.
    pub fn new() -> Self {
        Self { workspace: NSWorkspace::sharedWorkspace() }
    }

    /// The app that would open a double-click, or `None` when no app can open the type.
    ///
    /// Returns `None` also on macOS 11, where this API does not exist; callers must not
    /// distinguish "no app" from "unsupported OS" from this value alone.
    pub fn current(&self, content_type: &UTType) -> Option<Retained<NSURL>> {
        if !type_apis_supported(operating_system_version()) {
            return None;
        }
        // SAFETY: `content_type` is a live retained UTType; the selector returns a new retained
        // URL or nil.
        self.workspace.URLForApplicationToOpenContentType(content_type)
    }

    /// Every app the system offers, system-sorted. The first is the best match, not a safe
    /// default, and the list may include apps that are not ArtCraft.
    pub fn candidates(&self, content_type: &UTType) -> Vec<Retained<NSURL>> {
        if !type_apis_supported(operating_system_version()) {
            return Vec::new();
        }
        let urls = self.workspace.URLsForApplicationsToOpenContentType(content_type);
        let mut out = Vec::new();
        for index in 0..urls.count() {
            out.push(urls.objectAtIndex(index));
        }
        out
    }

    /// Asks macOS to make `application` the default for exactly one content type.
    ///
    /// The result is sent to `sender`, possibly on another thread, tagged with `operation`. The
    /// caller must still read the handler back and compare URLs; a completion without error is
    /// not proof. No retry, no rollback and no cancellation of an in-flight request happens
    /// here, and a late callback carries the same operation id it was started with.
    pub fn set_default(&self, content_type: &UTType, application: &NSURL, operation: u64, sender: mpsc::Sender<DefaultChange>) {
        if !type_apis_supported(operating_system_version()) {
            let _ = sender.send(DefaultChange::new(operation, false));
            return;
        }
        let block = block2::RcBlock::new(move |error: *mut NSError| {
            let _ = sender.send(DefaultChange::new(operation, error.is_null()));
        });
        self.workspace.setDefaultApplicationAtURL_toOpenContentType_completionHandler(application, content_type, Some(&block));
    }
}
#[cfg(test)]
mod tests {
    use super::{operating_system_version, same_application, type_apis_supported};
    use objc2_foundation::{NSString, NSURL};

    #[test]
    fn type_apis_start_at_macos_12() {
        assert!(!type_apis_supported((11, 0, 0)));
        assert!(!type_apis_supported((11, 7, 0)));
        assert!(type_apis_supported((12, 0, 0)));
        assert!(type_apis_supported((26, 0, 0)));
    }

    #[test]
    fn same_application_compares_bundle_urls() {
        let a = NSURL::fileURLWithPath(&NSString::from_str("/Applications/ArtCraft App.app"));
        let b = NSURL::fileURLWithPath(&NSString::from_str("/Applications/ArtCraft App.app"));
        let c = NSURL::fileURLWithPath(&NSString::from_str("/Applications/Other.app"));
        assert!(same_application(&a, &a));
        assert!(same_application(&a, &b));
        assert!(!same_application(&a, &c));
    }

    #[test]
    fn reported_version_is_a_plausible_macos_version() {
        let version = operating_system_version();
        assert!(version.0 >= 11, "unexpected major version {}", version.0);
        assert!(version.1 < 100, "unexpected minor version {}", version.1);
        assert!(version.2 < 100, "unexpected patch version {}", version.2);
    }
}
