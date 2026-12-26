//! Built-in words of the display family.

craft_ui::words! {
    /// The words of the display components.
    pub struct DisplayWords {
        kbd_up: "kbd.up" = "Up";
        kbd_down: "kbd.down" = "Down";
        kbd_left: "kbd.left" = "Left";
        kbd_right: "kbd.right" = "Right";
        kbd_page_up: "kbd.pageUp" = "Page Up";
        kbd_page_down: "kbd.pageDown" = "Page Down";
        kbd_enter: "kbd.enter" = "Enter";
        kbd_escape: "kbd.escape" = "Escape";
        kbd_tab: "kbd.tab" = "Tab";
        kbd_space: "kbd.space" = "Space";
        kbd_backspace: "kbd.backspace" = "Backspace";
        kbd_delete: "kbd.delete" = "Delete";
        kbd_insert: "kbd.insert" = "Insert";
        kbd_home: "kbd.home" = "Home";
        kbd_end: "kbd.end" = "End";
        kbd_numpad_0: "kbd.numpad0" = "Numpad 0";
        kbd_numpad_1: "kbd.numpad1" = "Numpad 1";
        kbd_numpad_2: "kbd.numpad2" = "Numpad 2";
        kbd_numpad_3: "kbd.numpad3" = "Numpad 3";
        kbd_numpad_4: "kbd.numpad4" = "Numpad 4";
        kbd_numpad_5: "kbd.numpad5" = "Numpad 5";
        kbd_numpad_6: "kbd.numpad6" = "Numpad 6";
        kbd_numpad_7: "kbd.numpad7" = "Numpad 7";
        kbd_numpad_8: "kbd.numpad8" = "Numpad 8";
        kbd_numpad_9: "kbd.numpad9" = "Numpad 9";
        kbd_numpad_enter: "kbd.numpadEnter" = "Numpad Enter";
        kbd_numpad_add: "kbd.numpadAdd" = "Numpad Plus";
        kbd_numpad_subtract: "kbd.numpadSubtract" = "Numpad -";
        kbd_numpad_multiply: "kbd.numpadMultiply" = "Numpad *";
        kbd_numpad_divide: "kbd.numpadDivide" = "Numpad /";
        kbd_numpad_decimal: "kbd.numpadDecimal" = "Numpad .";
        kbd_numpad_equal: "kbd.numpadEqual" = "Numpad =";
        kbd_hold: template "kbd.hold" = "Hold {chord}";
    }
}

impl DisplayWords {
    /// The name of a key that is a word on `os`: Enter, Escape, Tab, Space, Backspace, Delete, Insert, Home, End,
    /// the arrows, the page keys and the number pad's keys. `None` for a key shown as its character and for a key macOS shows as a
    /// glyph.
    pub fn key_name(&self, key: craft_keymap::Key, os: craft_host::target::Os) -> Option<&str> {
        use craft_keymap::Key;
        let word = match key {
            Key::Up if !os.is_mac() => &self.kbd_up,
            Key::Down if !os.is_mac() => &self.kbd_down,
            Key::Left if !os.is_mac() => &self.kbd_left,
            Key::Right if !os.is_mac() => &self.kbd_right,
            Key::Enter if !os.is_mac() => &self.kbd_enter,
            Key::Escape if !os.is_mac() => &self.kbd_escape,
            Key::Tab if !os.is_mac() => &self.kbd_tab,
            Key::Backspace if !os.is_mac() => &self.kbd_backspace,
            Key::Delete if !os.is_mac() => &self.kbd_delete,
            Key::PageUp => &self.kbd_page_up,
            Key::PageDown => &self.kbd_page_down,
            Key::Space => &self.kbd_space,
            Key::Insert => &self.kbd_insert,
            Key::Home => &self.kbd_home,
            Key::End => &self.kbd_end,
            Key::Numpad0 => &self.kbd_numpad_0,
            Key::Numpad1 => &self.kbd_numpad_1,
            Key::Numpad2 => &self.kbd_numpad_2,
            Key::Numpad3 => &self.kbd_numpad_3,
            Key::Numpad4 => &self.kbd_numpad_4,
            Key::Numpad5 => &self.kbd_numpad_5,
            Key::Numpad6 => &self.kbd_numpad_6,
            Key::Numpad7 => &self.kbd_numpad_7,
            Key::Numpad8 => &self.kbd_numpad_8,
            Key::Numpad9 => &self.kbd_numpad_9,
            Key::NumpadEnter => &self.kbd_numpad_enter,
            Key::NumpadAdd => &self.kbd_numpad_add,
            Key::NumpadSubtract => &self.kbd_numpad_subtract,
            Key::NumpadMultiply => &self.kbd_numpad_multiply,
            Key::NumpadDivide => &self.kbd_numpad_divide,
            Key::NumpadDecimal => &self.kbd_numpad_decimal,
            Key::NumpadEqual => &self.kbd_numpad_equal,
            _ => return None,
        };
        Some(word.as_str())
    }
}
