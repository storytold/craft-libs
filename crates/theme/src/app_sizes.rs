//! An app's size overrides: layer 2 (base values) of the size model. The app ships them as a JSON block read by [`AppSizes::parse`] and hands them to the
//! resolver in [`AppDefaults`](crate::AppDefaults).

use std::collections::BTreeMap;

use super::format::{self, FormatErrors};
use super::sizes::{Leaf, Preset, Slot, leaves};
use super::theme::{Size, TextSizeSteps};

/// The value of one override: a length in logical pixels; a corner radius of 999 gives pills.
#[derive(Clone, Copy, Debug, PartialEq, craft_ui_macros::PlainData)]
pub enum SizeValue {
    /// A length.
    Number(f32),
}

/// Overrides by path, such as `size.control.md`.
pub type SizeMap = BTreeMap<String, SizeValue>;

/// An app's size overrides. A path is a base value (`size.*`, `space.*`, `radius.*`,
/// `stroke.*`, `typography.<role>.size` and `.line_height`), which every size derived from it
/// follows. A size set's own map wins over `all`.
#[derive(Clone, Debug, Default, PartialEq, craft_ui_macros::PlainData)]
pub struct AppSizes {
    /// For every size set.
    pub all: SizeMap,
    /// For Compact.
    pub compact: SizeMap,
    /// For Comfortable.
    pub comfortable: SizeMap,
    /// The factors of the text-size steps on the type roles. A runtime value of the app: it is
    /// not part of `sizes.json`, so [`AppSizes::parse`] gives the default.
    pub text_steps: TextSizeSteps,
}

/// Base values that follow another's override when an app sets none of their own: a push button stands a control high
/// in an app that changes the control's height alone, a menu row and a list's row too, a dialog's footer button a push button high, a
/// list dialog and a table dialog as wide as the app's other dialogs, a
/// dialog is padded as a panel is, a fader's least track a control high, an editor's plot as tall as the app's other
/// plots, and a page keeps the rhythm of the gaps its own stand in for. Each size set gives
/// the follower the value it follows.
pub(crate) const FOLLOWS: [(&str, &str); 27] = [
    ("size.button", "size.control.md"),
    ("size.row.menu", "size.control.md"),
    ("size.row.item", "size.control.md"),
    ("size.row.tree", "size.row.item"),
    ("size.dialog.button_height", "size.button"),
    ("size.dialog.message_button", "size.dialog.button_height"),
    ("size.dialog.list", "size.dialog.least"),
    ("size.dialog.table", "size.dialog.least"),
    ("space.pad.dialog", "space.pad.regular"),
    ("size.page.button", "size.button"),
    ("size.page.gap.title", "space.gap.tight"),
    ("size.page.gap.lead", "space.gap.section"),
    ("size.page.gap.actions", "space.gap.stack"),
    ("size.page.gap.section", "space.gap.section"),
    ("size.page.gap.heading", "space.gap.stack"),
    ("size.page.gap.link", "space.gap.stack"),
    ("size.pane.gap", "space.gap.tight"),
    ("size.fader.least", "size.control.md"),
    ("size.plot.editor", "size.plot.height"),
    ("typography.page_title.size", "typography.heading.size"),
    ("typography.page_title.line_height", "typography.heading.line_height"),
    ("typography.message_title.size", "typography.heading.size"),
    ("typography.message_title.line_height", "typography.heading.line_height"),
    ("typography.message_body.size", "typography.body.size"),
    ("typography.message_body.line_height", "typography.body.line_height"),
    ("space.pad.message_x", "space.pad.roomy"),
    ("space.pad.message_y", "space.pad.roomy"),
];

/// The base paths an app may override: sizes, spacing, corner radii, strokes and type sizes, not the
/// edge or fonts.
pub(crate) fn base_path(path: &str) -> bool {
    ["size.", "space.", "radius.", "stroke."].iter().any(|p| path.starts_with(p))
        || path.strip_prefix("typography.").is_some_and(|rest| rest.ends_with(".size") || rest.ends_with(".line_height"))
}

/// The path of `path` in a size set file, or `None` when it names no override.
pub(crate) fn target(path: &str) -> Option<String> {
    if !base_path(path) {
        return None;
    }
    let mut base = Preset::default();
    let file_path = format!("base.{path}");
    leaves(&mut base).iter().any(|l| l.path == file_path).then_some(file_path)
}

impl AppSizes {
    /// Reads and checks a `sizes.json` block: `{"all": {...}, "compact": {...}, "comfortable":
    /// {...}}`, each a map from path to a number or switch. Rejects an unknown path, a value of
    /// the wrong kind and one out of range, naming the path; apps call it in a test so a bad
    /// file fails their CI.
    pub fn parse(bytes: &[u8]) -> Result<AppSizes, FormatErrors> {
        format::parse_app_sizes(bytes)
    }

    /// [`AppSizes::parse`] for a file the app embeds: a file that fails is logged, one line per
    /// error, and ignored, so the size set applies as it is.
    pub fn parse_or_default(bytes: &[u8]) -> AppSizes {
        Self::parse(bytes).unwrap_or_else(|errors| {
            for error in &errors.0 {
                log::error!("sizes.json ignored: {error}");
            }
            AppSizes::default()
        })
    }

    /// The block as `sizes.json` text, which [`AppSizes::parse`] reads back.
    pub fn to_json(&self) -> String {
        format::write_app_sizes(self)
    }

    /// Whether no path is overridden.
    pub fn is_empty(&self) -> bool {
        self.all.is_empty() && self.compact.is_empty() && self.comfortable.is_empty()
    }

    /// The override of base value `path` (with no `base.` prefix) in `merged`: its own, else the one of the value it
    /// follows when it has none, through every step of `FOLLOWS`.
    pub(crate) fn override_of<'m>(merged: &'m SizeMap, path: &str) -> Option<&'m SizeValue> {
        merged.get(path).or_else(|| FOLLOWS.iter().find(|(own, _)| *own == path).and_then(|(_, of)| Self::override_of(merged, of)))
    }

    /// The overrides for `size`: `all`, with the set's own map over it.
    pub(crate) fn merged(&self, size: Size) -> SizeMap {
        let own = match size {
            Size::Compact => &self.compact,
            Size::Comfortable => &self.comfortable,
        };
        let mut out = self.all.clone();
        out.extend(own.iter().map(|(k, v)| (k.clone(), *v)));
        out
    }

    /// Layer 2: the base overrides for `size` on `base`, before anything derives from it.
    pub(crate) fn apply_base(&self, size: Size, base: &mut Preset) {
        let merged = self.merged(size);
        if merged.is_empty() {
            return;
        }
        for Leaf { path, slot, .. } in leaves(base) {
            let Some(value) = path.strip_prefix("base.").and_then(|p| Self::override_of(&merged, p)) else { continue };
            let SizeValue::Number(n) = value;
            if let Slot::Num(x) | Slot::Length(x) = slot {
                *x = *n;
            }
        }
    }
}
