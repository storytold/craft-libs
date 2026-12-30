//! The Save panel calls that need `unsafe`: making a panel that may be nil, comparing the system's types of two
//! extensions, and a pop-up menu's action.

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2::{ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSPopUpButton, NSSavePanel};
use objc2_foundation::{NSObject, NSObjectProtocol, NSString};

/// A new Save panel, or `None` when AppKit returns nil. `+[NSSavePanel savePanel]` returns nil on some systems
/// (storytold/vectorcraft#5980), and objc2's `NSSavePanel::savePanel` panics on it.
pub fn new_save_panel(mtm: MainThreadMarker) -> Option<Retained<NSSavePanel>> {
    // SAFETY: `-init` is the initializer of a bare panel, called once on the allocation. The result is typed as
    // `Option`, so nil is `None`.
    let panel: Option<Retained<NSSavePanel>> = unsafe { msg_send![NSSavePanel::alloc(mtm), init] };
    if panel.is_some() {
        return panel;
    }
    // SAFETY: a class method that returns an autoreleased panel or nil, typed as `Option`.
    unsafe { msg_send![NSSavePanel::class(), savePanel] }
}

/// Whether macOS gives files with the extensions `a` and `b` one type, as `svg` and `svgz` are both
/// `public.svg-image`. False when either extension is empty, or when the system has no `UTType` (before macOS 11).
pub fn share_a_file_type(a: &str, b: &str) -> bool {
    let Some(types) = AnyClass::get(c"UTType") else { return false };
    let of = |extension: &str| -> Option<Retained<AnyObject>> {
        let extension = NSString::from_str(extension);
        // SAFETY: `+typeWithFilenameExtension:` takes a string and returns an autoreleased type or nil, typed as `Option`.
        unsafe { msg_send![types, typeWithFilenameExtension: &*extension] }
    };
    let (Some(a), Some(b)) = (of(a), of(b)) else { return false };
    // SAFETY: `-isEqual:` takes any object and returns a BOOL.
    unsafe { msg_send![&*a, isEqual: &*b] }
}

/// The closure a [`PopUpChoice`] calls.
pub struct Ivars {
    on_choose: Box<dyn Fn(usize)>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and the class implements no `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    #[name = "CraftPopUpChoice"]
    /// The target of a pop-up menu's action; see [`on_choose`].
    pub struct PopUpChoice;

    // SAFETY: NSObjectProtocol has no additional requirements.
    unsafe impl NSObjectProtocol for PopUpChoice {}

    impl PopUpChoice {
        // SAFETY: NSControl's target-action sends the pop-up button as the one object argument.
        #[unsafe(method(choose:))]
        fn choose(&self, sender: &NSPopUpButton) {
            if let Ok(index) = usize::try_from(sender.indexOfSelectedItem()) {
                (self.ivars().on_choose)(index);
            }
        }
    }
);

/// Calls `on_choose` with the index of the item the user chooses in `popup`. A control does not retain its target,
/// so the caller keeps the returned object for as long as `popup` can send its action.
pub fn on_choose(mtm: MainThreadMarker, popup: &NSPopUpButton, on_choose: impl Fn(usize) + 'static) -> Retained<PopUpChoice> {
    let this = PopUpChoice::alloc(mtm).set_ivars(Ivars { on_choose: Box::new(on_choose) });
    // SAFETY: NSObject's designated initializer, called once on the allocated subclass.
    let target: Retained<PopUpChoice> = unsafe { msg_send![super(this), init] };
    let object: &AnyObject = &target;
    // SAFETY: `choose:` takes the sender, the signature a control's action is sent with, and the caller keeps
    // `target` alive while `popup` can send it (the documentation above).
    unsafe {
        popup.setTarget(Some(object));
        popup.setAction(Some(sel!(choose:)));
    }
    target
}

#[cfg(test)]
mod tests {
    use super::share_a_file_type;

    #[test]
    fn only_extensions_of_one_system_type_share_it() {
        assert!(share_a_file_type("svg", "svgz"));
        assert!(!share_a_file_type("svg", "pdf"));
        assert!(!share_a_file_type("svg", ""));
        // An extension no app declares gets a type of its own.
        assert!(!share_a_file_type("svg", "craft-format"));
    }
}
