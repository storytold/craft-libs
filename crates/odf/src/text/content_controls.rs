//! LibreOffice's content controls in ODT (`loext:content-control`, its extension of ODF): text in
//! a paragraph that is a field to fill in, as Word's `w:sdt` is. The text stays ordinary text, so a
//! program that doesn't know the element shows it as it is.
//!
//! Plain text, check box, drop-down list, combo box and date controls are read and written. The
//! form controls of [`super::forms`] stay form controls.

use craft_flow::{Fmt, Inline, Para};
use craft_wordmodel::control::{CHECKED, ContentControl, ControlKind, ControlLock, ListItem, MAX_LIST_ITEMS, UNCHECKED};

use super::writer::x;
use super::xml::{Attrs, get};

pub(in crate::text) const ELEMENT: &str = "loext:content-control";
/// An entry of a drop-down list or combo box, before the control's text.
pub(in crate::text) const ENTRY: &str = "loext:list-item";

/// Most characters of a title, tag or entry.
const MAX_VALUE: usize = 10_000;

/// Whether control `c` is text in its paragraph, not a form control or placeholder.
pub(in crate::text) fn is_inline(c: &ContentControl) -> bool {
    c.form_size.is_none() && c.form_raise.is_none() && c.form_xml.is_empty()
}

/// The text of a run or of a content control in the text; `None` for any other inline.
pub(in crate::text) fn plain_text(i: &Inline) -> Option<&str> {
    match i {
        Inline::Text(t, _) => Some(t),
        Inline::Control { control, text, .. } if is_inline(control) => Some(text),
        _ => None,
    }
}

/// The start of control `c` (its entries included), or `None` for one written otherwise: a form
/// control or placeholder it was read from, an option button, a kind that isn't plain text.
pub(in crate::text) fn start_xml(c: &ContentControl) -> Option<String> {
    if !is_inline(c) || c.radio_state().is_some() {
        return None;
    }
    let mut attrs = String::new();
    let mut attr = |name: &str, value: &str| attrs.push_str(&format!(" loext:{name}=\"{}\"", x(value)));
    if c.showing_placeholder {
        attr("showing-place-holder", "true");
    }
    let mut entries: &[ListItem] = &[];
    match &c.kind {
        ControlKind::Text { .. } => attr("plain-text", "true"),
        ControlKind::CheckBox { checked, checked_char, unchecked_char, .. } if *checked_char != super::forms::RADIO_ON => {
            attr("checkbox", "true");
            attr("checked", if *checked { "true" } else { "false" });
            attr("checked-state", checked_char.encode_utf8(&mut [0; 4]));
            attr("unchecked-state", unchecked_char.encode_utf8(&mut [0; 4]));
        }
        ControlKind::DropDown { items, .. } => {
            attr("dropdown", "true");
            entries = items;
        }
        ControlKind::ComboBox { items, .. } => {
            attr("combobox", "true");
            attr("dropdown", "true");
            entries = items;
        }
        ControlKind::Date { full_date, format, lid, .. } => {
            attr("date", "true");
            for (name, value) in [("date-format", format), ("date-rfc-language-tag", lid), ("current-date", full_date)] {
                if !value.is_empty() {
                    attr(name, value);
                }
            }
        }
        _ => return None,
    }
    if !c.title.is_empty() {
        attr("alias", &c.title);
    }
    if !c.tag.is_empty() {
        attr("tag", &c.tag);
    }
    if let Some(id) = c.id {
        attr("id", &id.to_string());
    }
    if let Some(lock) = c.lock.ooxml() {
        attr("lock", lock);
    }
    let entries: String =
        entries.iter().map(|i| format!("<{ENTRY} loext:display-text=\"{}\" loext:value=\"{}\"/>", x(&i.display), x(i.value()))).collect();
    Some(format!("<{ELEMENT}{attrs}>{entries}"))
}

/// The control whose start has the attributes `a`; `None` for a kind that isn't plain text, which
/// is read as its content.
fn control_of(a: &Attrs) -> Option<ContentControl> {
    let text = |name: &str| get(a, name).map(|v| v.chars().take(MAX_VALUE).collect::<String>()).unwrap_or_default();
    let on = |name: &str| get(a, name).is_some_and(|v| v.trim() == "true");
    let symbol = |name: &str, default: char| get(a, name).and_then(|v| v.chars().next()).unwrap_or(default);
    let kind = if on("loext:checkbox") {
        ControlKind::CheckBox {
            checked: on("loext:checked"),
            checked_char: symbol("loext:checked-state", CHECKED),
            checked_font: String::new(),
            unchecked_char: symbol("loext:unchecked-state", UNCHECKED),
            unchecked_font: String::new(),
        }
    } else if on("loext:combobox") {
        // Before the drop-down list: LibreOffice says both of a combo box.
        ControlKind::ComboBox { items: Vec::new(), last_value: String::new() }
    } else if on("loext:dropdown") {
        ControlKind::DropDown { items: Vec::new(), last_value: String::new() }
    } else if on("loext:date") {
        ControlKind::Date {
            full_date: text("loext:current-date"),
            format: text("loext:date-format"),
            lid: text("loext:date-rfc-language-tag"),
            calendar: String::new(),
            store_as: String::new(),
        }
    } else if on("loext:plain-text") {
        ControlKind::Text { multi_line: false }
    } else {
        return None;
    };
    let mut c = ContentControl::new(kind);
    c.title = text("loext:alias");
    c.tag = text("loext:tag");
    c.id = get(a, "loext:id").and_then(|v| v.trim().parse().ok());
    c.lock = ControlLock::from_ooxml(&text("loext:lock"));
    c.showing_placeholder = on("loext:showing-place-holder");
    Some(c)
}

/// The control being read: where it starts among its paragraph's inlines, and how many more are
/// open in it (their text is its text).
#[derive(Default)]
pub(in crate::text) struct Reader(Option<(usize, usize)>);

impl Reader {
    /// A control starts, at the end of paragraph `p` so far: it goes there, still empty, so the
    /// text that follows stays apart from the text before it.
    pub(in crate::text) fn start(&mut self, a: &Attrs, p: &mut Para, fmt: Fmt) {
        if let Some((_, inner)) = &mut self.0 {
            *inner += 1;
        } else if let Some(c) = control_of(a) {
            self.0 = Some((p.inlines.len(), 0));
            p.inlines.push(Inline::Control { control: Box::new(c), text: String::new(), fmt });
        }
    }

    /// An entry of the control's list.
    pub(in crate::text) fn entry(&self, a: &Attrs, p: &mut Para) {
        if let Some((at, 0)) = self.0
            && let Some(Inline::Control { control, .. }) = p.inlines.get_mut(at)
            && let ControlKind::DropDown { items, .. } | ControlKind::ComboBox { items, .. } = &mut control.kind
            && items.len() < MAX_LIST_ITEMS
        {
            let text = |name: &str| get(a, name).map(|v| v.chars().take(MAX_VALUE).collect::<String>()).unwrap_or_default();
            let (display, value) = (text("loext:display-text"), text("loext:value"));
            // An entry without a text shows its value.
            items.push(if display.is_empty() { ListItem { display: value, value: String::new() } } else { ListItem { display, value } });
        }
    }

    /// A control ends: whether it is the one being read, which [`Self::close`] or
    /// [`Self::drop_open`] then ends.
    pub(in crate::text) fn end(&mut self) -> bool {
        match &mut self.0 {
            Some((_, inner)) if *inner > 0 => {
                *inner -= 1;
                false
            }
            open => open.is_some(),
        }
    }

    /// The control being read ends: the text since its start is its text. One that holds anything
    /// else, text in more than one formatting or a tracked change is only its content.
    pub(in crate::text) fn close(&mut self, p: &mut Para) {
        if let Some(at) = self.take(p)
            && !take_text(at, p)
        {
            p.inlines.remove(at);
        }
    }

    /// The control being read is only its content (its paragraph ends before it does): where it
    /// was.
    pub(in crate::text) fn drop_open(&mut self, p: &mut Para) -> Option<usize> {
        let at = self.take(p)?;
        p.inlines.remove(at);
        Some(at)
    }

    /// Where the control being read stands now: an index entry closed since it started can have
    /// moved it on.
    fn take(&mut self, p: &Para) -> Option<usize> {
        let (from, _) = self.0.take()?;
        let on = p.inlines.get(from..)?.iter().position(|i| matches!(i, Inline::Control { .. }))?;
        Some(from + on)
    }
}

/// The text after the control at `at` becomes its text; false when that isn't plain text. Text of a
/// tracked change isn't, as a control holds no revisions.
fn take_text(at: usize, p: &mut Para) -> bool {
    let Some((Inline::Control { control, text, fmt }, content)) = p.inlines.get_mut(at..).and_then(<[Inline]>::split_first_mut) else {
        return false;
    };
    let mut runs = content.iter().map(|i| if let Inline::Text(t, f) = i { Some((t, f)) } else { None });
    let first = runs.next();
    let plain = match first {
        None => true,
        Some(Some((_, f))) if f.ins.is_some() || f.del.is_some() || f.fmt_change.is_some() => false,
        Some(Some((t, f))) => {
            text.push_str(t);
            *fmt = f.clone();
            runs.all(|r| {
                r.is_some_and(|(t, other)| {
                    text.push_str(t);
                    other == f
                })
            })
        }
        Some(None) => false,
    };
    if !plain {
        return false;
    }
    if control.showing_placeholder {
        control.placeholder_text.clone_from(text);
    }
    match &mut control.kind {
        ControlKind::Text { multi_line } => *multi_line = text.contains('\n'),
        ControlKind::DropDown { items, last_value } | ControlKind::ComboBox { items, last_value } => {
            *last_value = items.iter().find(|i| i.display == *text).map(|i| i.value().to_string()).unwrap_or_default();
        }
        _ => {}
    }
    p.inlines.truncate(at + 1);
    true
}
