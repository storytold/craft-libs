//! The main thread keeps a weak reference so dropping a session frees its claim even when older handles survive.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use super::SystemPanelError;

#[derive(Debug, PartialEq, Eq)]
enum Mode {
    Live,
    Dialog,
}

thread_local! {
    static ACTIVE: RefCell<Weak<Mode>> = const { RefCell::new(Weak::new()) };
}

#[derive(Debug)]
pub(super) struct Owner(Rc<Mode>);

impl Owner {
    pub(super) fn live() -> Result<Self, SystemPanelError> {
        Self::claim(Mode::Live)
    }

    pub(super) fn dialog() -> Result<Self, SystemPanelError> {
        Self::claim(Mode::Dialog)
    }

    fn claim(mode: Mode) -> Result<Self, SystemPanelError> {
        ACTIVE.with_borrow_mut(|active| {
            if let Some(previous) = active.upgrade()
                && (mode == Mode::Dialog || *previous == Mode::Dialog)
            {
                return Err(SystemPanelError::NotOwner);
            }
            let owner = Rc::new(mode);
            *active = Rc::downgrade(&owner);
            Ok(Self(owner))
        })
    }

    pub(super) fn current(&self) -> bool {
        ACTIVE.with_borrow(|active| active.ptr_eq(&Rc::downgrade(&self.0)))
    }

    pub(super) fn dialog_shown() -> bool {
        ACTIVE.with_borrow(|active| active.upgrade().as_deref() == Some(&Mode::Dialog))
    }
}

#[cfg(test)]
mod tests {
    use super::{Owner, SystemPanelError};

    #[test]
    fn only_a_live_picker_can_replace_another_live_picker() -> Result<(), SystemPanelError> {
        let old = Owner::live()?;
        let live = Owner::live()?;
        assert!(!old.current());
        assert!(matches!(Owner::dialog(), Err(SystemPanelError::NotOwner)));
        assert!(live.current() && !Owner::dialog_shown());
        drop(live);
        let dialog = Owner::dialog()?;
        drop(old);
        assert!(matches!(Owner::live(), Err(SystemPanelError::NotOwner)));
        assert!(matches!(Owner::dialog(), Err(SystemPanelError::NotOwner)));
        assert!(dialog.current() && Owner::dialog_shown());
        drop(dialog);
        assert!(!Owner::dialog_shown());
        assert!(Owner::live()?.current());
        Ok(())
    }
}
