//! Keyboard layouts and the virtual key that types a character in each layout.

use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayout, GetKeyboardLayoutList, HKL, VkKeyScanExW};

/// An opaque snapshot of the Windows input layouts usable for a system-wide shortcut.
#[derive(PartialEq)]
pub struct Layouts(Vec<HKL>);

impl Layouts {
    /// The registered input layouts and the calling thread's current layout.
    pub fn read() -> Self {
        // SAFETY: a zero capacity asks Windows for the required count and does not write to the pointer.
        let count = unsafe { GetKeyboardLayoutList(0, std::ptr::null_mut()) };
        if count <= 0 {
            return Self(Vec::new());
        }
        let mut handles = vec![std::ptr::null_mut(); count as usize];
        // SAFETY: `handles` has space for `count` writable HKLs.
        let read = unsafe { GetKeyboardLayoutList(count, handles.as_mut_ptr()) };
        if read <= 0 {
            return Self(Vec::new());
        }
        handles.truncate(read as usize);
        // SAFETY: zero selects the calling thread and the returned handle is only passed back to Windows.
        let current = unsafe { GetKeyboardLayout(0) };
        if !current.is_null() && !handles.contains(&current) {
            handles.push(current);
        }
        Self(handles)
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
