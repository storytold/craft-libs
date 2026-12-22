//! Keyboard layouts and the virtual key that types a character in each layout.

use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayout, GetKeyboardLayoutList, HKL, VkKeyScanExW};

mod snapshot;

/// An opaque snapshot of the Windows input layouts usable for a system-wide shortcut.
#[derive(PartialEq)]
pub struct Layouts(Vec<HKL>);

impl Layouts {
    /// The registered input layouts and the calling thread's current layout.
    /// Returns an error if enumeration fails or fills the buffer before a complete list can be confirmed.
    pub fn read() -> std::io::Result<Self> {
        snapshot::read(
            |handles| {
                let (count, pointer) = match handles {
                    Some(handles) => (handles.len() as i32, handles.as_mut_ptr()),
                    None => (0, std::ptr::null_mut()),
                };
                // SAFETY: the buffer has `count` writable HKLs; a null buffer with count zero only queries the size.
                unsafe { GetKeyboardLayoutList(count, pointer) }
            },
            || {
                // SAFETY: zero selects the calling thread and the returned handle is only passed back to Windows.
                let current = unsafe { GetKeyboardLayout(0) };
                (!current.is_null()).then_some(current)
            },
        )
        .map(Self)
    }

    /// A virtual key and modifier mask for each layout. An unavailable character gives `None`.
    pub fn character(&self, ch: u16) -> impl Iterator<Item = Option<(u8, u8)>> + '_ {
        self.0.iter().map(move |&layout| {
            // SAFETY: Windows supplied this handle. The call takes scalar arguments and writes no memory.
            let result = unsafe { VkKeyScanExW(ch, layout) };
            (result != -1).then(|| {
                let [key, modifiers] = result.to_le_bytes();
                (key, modifiers)
            })
        })
    }
}
