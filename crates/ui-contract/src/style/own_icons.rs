//! `OwnIcons`: an app's own icons in place of shared ones, the marks components draw themselves included.

/// The names of the marks components draw themselves, for an [`OwnIcons`] list. A catalog icon (`"lock"`,
/// `"eye"`, `"key_next"`) is named by its own name.
pub mod marks {
    /// The arrow of a closed section or tree row. A right-to-left interface flips the app's icon. A fold arrow that
    /// turns along an axis, such as a divider's, keeps the shared triangle: one icon cannot show its four directions.
    pub const DISCLOSURE_CLOSED: &str = "mark.disclosure-closed";
    /// The arrow of an open section or tree row.
    pub const DISCLOSURE_OPEN: &str = "mark.disclosure-open";
    /// The arrow at the end of a menu row that opens a submenu. A right-to-left interface flips the app's icon.
    pub const SUBMENU: &str = "mark.submenu";
    /// The arrow of a field or picker with a list, as a chevron or a triangle.
    pub const DROPDOWN: &str = "mark.dropdown";
    /// The arrow of a button that opens a menu.
    pub const MENU_BUTTON: &str = "mark.menu-button";
    /// The corner mark of a tool that stands for a group of tools. A right-to-left interface flips the app's icon.
    pub const TOOL_GROUP: &str = "mark.tool-group";
    /// The upper arrow of a number field's step buttons.
    pub const STEP_UP: &str = "mark.step-up";
    /// The lower arrow of a number field's step buttons.
    pub const STEP_DOWN: &str = "mark.step-down";
    /// The scroll arrow pointing up, on a scroll strip or a canvas scroll bar.
    pub const SCROLL_UP: &str = "mark.scroll-up";
    /// The scroll arrow pointing down.
    pub const SCROLL_DOWN: &str = "mark.scroll-down";
    /// The scroll arrow pointing left.
    pub const SCROLL_LEFT: &str = "mark.scroll-left";
    /// The scroll arrow pointing right.
    pub const SCROLL_RIGHT: &str = "mark.scroll-right";
    /// The check mark of a check box, a menu item or a list row.
    pub const CHECK: &str = "mark.check";
    /// The dash of a mixed value: a check box, a menu item, a swatch.
    pub const MIXED: &str = "mark.mixed";
    /// The dot of the chosen radio button or radio menu item.
    pub const RADIO: &str = "mark.radio";
    /// The ring of a radio menu item that is not chosen. A radio button's empty ring is its well.
    pub const RADIO_EMPTY: &str = "mark.radio-empty";
    /// A status dot: a finding, a marked segment, a command's marker, a modified tab.
    pub const DOT: &str = "mark.dot";
    /// The mark of a value that differs from its reset value.
    pub const RESET_DIFFERS: &str = "mark.reset-differs";
    /// The mark of a value at its reset value.
    pub const RESET_AT_DEFAULT: &str = "mark.reset-at-default";
    /// The ring of a colour marker, painted in the ring's colour over the marker's fill.
    pub const MARKER: &str = "mark.marker";

    /// Whether an app's icon for the mark `name` flips in a right-to-left interface.
    pub(crate) fn flips(name: &str) -> bool {
        matches!(name, DISCLOSURE_CLOSED | SUBMENU | TOOL_GROUP)
    }
}

/// A named list of an app's own icons: each pair is the shared icon or [mark](marks) and the icon drawn in its place, a
/// catalog icon or one the app registered. The drawing takes the colour and the box of what it replaces, so nothing
/// moves. An icon name replaces every use of that icon where the list applies.
///
/// - `Looks::own_icons(&MARKS)`: the whole app.
/// - `Overrides::own_icons(&MARKS)` in `with_env`: everything shown inside, the parts of composites included.
///
/// A list for the whole app gives way to the user's theme: where its icon pack, or the built-in set that the theme or
/// the pack's `base` names, other than the default one, has a drawing of its own of a shared icon, that drawing shows. A scope's list goes over the
/// theme's icons: use it where the icon means something else than elsewhere. No theme draws the [marks](marks), so there
/// the app's icon always shows.
///
/// Where two lists name the same icon, the inner scope's wins; a name that is no icon is passed over, with a line in the
/// log. In a right-to-left interface an icon in place of a mark flips if the mark points along the line. In place of a
/// shared icon, a catalog icon flips where the catalog says that it points along the line, and an icon the app registered
/// where the one it replaces does.
///
/// ```ignore
/// static MARKS: OwnIcons = OwnIcons::new("myapp.marks", &[(marks::CHECK, "myapp-tick"), ("lock", "myapp-lock")]);
/// ```
#[derive(Debug)]
pub struct OwnIcons {
    id: &'static str,
    pairs: &'static [(&'static str, &'static str)],
}

impl OwnIcons {
    /// The list `pairs` of `(shared, own)` names, named `id`: `"app.name"`, unique in the app.
    pub const fn new(id: &'static str, pairs: &'static [(&'static str, &'static str)]) -> Self {
        OwnIcons { id, pairs }
    }

    /// The icon drawn in place of `name`.
    pub(crate) fn of(&self, name: &str) -> Option<&'static str> {
        self.pairs.iter().find(|(shared, _)| *shared == name).map(|(_, own)| *own)
    }

    /// What tells one list's tokens from another's.
    pub(crate) fn key(&self) -> (&'static str, &'static [(&'static str, &'static str)]) {
        (self.id, self.pairs)
    }
}

impl PartialEq for OwnIcons {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}
