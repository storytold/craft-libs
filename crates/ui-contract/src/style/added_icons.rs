//! Icons an app adds while it runs, such as the icon a plug-in brings: owned drawings that every theme scope under a
//! root draws beside the built-in catalog and the registered app icon sets.

use craft_theme::Mode;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

/// An icon an app adds while it runs: a name with one SVG drawing for dark themes and one for light ones.
///
/// Each drawing uses one `svg` root with a square `viewBox` and a square canvas, both with finite, positive dimensions.
/// Inside the root, the allowed elements are `g`, `path`, `rect`, `circle`, `ellipse`, `line`, `polyline`, and
/// `polygon`. Rendering the silhouette at 64 by 64 pixels must produce at least one pixel with nonzero alpha.
///
/// Allowed attributes are `id`, `role`, `aria-*`, `data-*`, `width`, `height`, `transform`, `color`,
/// `fill`, `fill-opacity`, `fill-rule`, `stroke`, `stroke-width`, `stroke-opacity`, `stroke-linecap`,
/// `stroke-linejoin`, `stroke-miterlimit`, `stroke-dasharray`, and `stroke-dashoffset`. Only the root allows
/// `viewBox`, `version`, and `preserveAspectRatio`. Elements inside it also allow `class`, `opacity`, `d`, `points`, `x`, `y`,
/// `rx`, `ry`, `cx`, `cy`, `r`, `x1`, `y1`, `x2`, `y2`, and `pathLength`. Namespaced attributes are refused.
///
/// Each child of the root and its descendants share one color class. Unclassed parts take the icon's ink, `accent`
/// parts take the accent ink, and `fixed` parts keep their drawn colors. The `on` and `off` classes are disallowed.
/// A drawing may have up to 256 runs of consecutive parts with the same color class. The text before and after the
/// parts, counted once per run, can total up to 4 MiB.
///
/// The theme mode picks the drawing. A disabled icon or an icon on an accent fill or scrim takes one ink. A drawing
/// keeps its stroke widths and orientation, except that it flips where an app's [`OwnIcons`](super::OwnIcons) put it in
/// place of an icon or a mark that does.
#[derive(Clone, Debug, PartialEq, crate::contract::PlainData)]
pub struct AddedIcon {
    name: Arc<str>,
    dark: Arc<AddedDrawing>,
    light: Arc<AddedDrawing>,
}

impl AddedIcon {
    /// The icon `name` with its checked drawings.
    pub(crate) fn of(name: Arc<str>, dark: Arc<AddedDrawing>, light: Arc<AddedDrawing>) -> AddedIcon {
        AddedIcon { name, dark, light }
    }

    /// The icon's name, which an `IconId` gives to show it.
    pub fn name(&self) -> &str {
        &self.name
    }
}

/// The ink class of a run of consecutive icon parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, crate::contract::PlainData)]
pub(crate) enum IconClass {
    /// Unclassed parts take the icon's ink.
    Ink,
    /// Accent parts take the accent ink.
    Accent,
    /// Fixed parts retain their drawn colors.
    Fixed,
}

/// One checked SVG drawing of an added icon.
#[derive(crate::contract::PlainData)]
pub(crate) struct AddedDrawing {
    pub(crate) svg: Arc<str>,
    /// Equal for equal documents: what the drawing's textures are kept under.
    pub(crate) key: u64,
    /// The document of each run of parts of one ink class.
    pub(crate) documents: Vec<Arc<[u8]>>,
    /// The runs in paint order, with their classes.
    pub(crate) order: Arc<[(u16, IconClass)]>,
}

/// Two drawings are equal when their documents are.
impl PartialEq for AddedDrawing {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key && self.svg == other.svg
    }
}

impl std::fmt::Debug for AddedDrawing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AddedDrawing").field("key", &self.key).field("bytes", &self.svg.len()).finish()
    }
}

/// The icons an app has added, by name. Every theme scope draws from the set installed on its root with
/// [`RootEnv::set_added_icons`](crate::runtime::env::RootEnv::set_added_icons).
///
/// A name that a theme's library pack, the built-in catalog or a registered app icon set has draws that icon instead.
#[derive(Clone, Debug, Default, PartialEq, crate::contract::PlainData)]
pub struct AddedIcons {
    /// Sorted by name.
    icons: Vec<AddedIcon>,
    /// Covers every name and drawing; 0 for an empty set.
    key: u64,
}

impl AddedIcons {
    /// The set of `icons`; the last of several with one name is kept.
    pub fn new(icons: impl IntoIterator<Item = AddedIcon>) -> AddedIcons {
        let by_name: std::collections::BTreeMap<Arc<str>, AddedIcon> = icons.into_iter().map(|icon| (Arc::clone(&icon.name), icon)).collect();
        if by_name.is_empty() {
            return AddedIcons::default();
        }
        let mut hasher = DefaultHasher::new();
        for (name, icon) in &by_name {
            (name, icon.dark.key, icon.light.key).hash(&mut hasher);
        }
        AddedIcons { icons: by_name.into_values().collect(), key: hasher.finish() }
    }

    /// Whether the set has no icons.
    pub fn is_empty(&self) -> bool {
        self.icons.is_empty()
    }

    /// The icons, by name.
    pub fn iter(&self) -> impl Iterator<Item = &AddedIcon> {
        self.icons.iter()
    }

    /// Equal for sets of equal content.
    pub(crate) fn key(&self) -> u64 {
        self.key
    }

    /// The drawing of the icon called `name` in `mode`.
    pub(crate) fn drawing(&self, name: &str, mode: Mode) -> Option<&Arc<AddedDrawing>> {
        let at = self.icons.binary_search_by(|icon| icon.name.as_ref().cmp(name)).ok()?;
        let icon = &self.icons[at];
        Some(match mode {
            Mode::Dark => &icon.dark,
            Mode::Light => &icon.light,
        })
    }
}
