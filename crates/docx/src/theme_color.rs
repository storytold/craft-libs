//! WordprocessingML colour slots and mappings, shared by import and export.

use craft_wordmodel::props::{Rgb, ThemeColorRef, ThemeColorSlot};

use crate::xml::{El, W};

const MAPPING: [(&str, &str); 12] = [
    ("w:t1", "dark1"),
    ("w:bg1", "light1"),
    ("w:t2", "dark2"),
    ("w:bg2", "light2"),
    ("w:accent1", "accent1"),
    ("w:accent2", "accent2"),
    ("w:accent3", "accent3"),
    ("w:accent4", "accent4"),
    ("w:accent5", "accent5"),
    ("w:accent6", "accent6"),
    ("w:hyperlink", "hyperlink"),
    ("w:followedHyperlink", "followedHyperlink"),
];

/// The scheme slot each logical colour in `w:clrSchemeMapping` addresses.
#[derive(Clone, Copy)]
pub(crate) struct ColorMap([usize; 12]);

impl ColorMap {
    pub(crate) fn read(settings: &El) -> Option<Self> {
        let m = settings.child("w:clrSchemeMapping")?;
        Some(Self(std::array::from_fn(|i| m.attr(MAPPING[i].0).and_then(|v| MAPPING.iter().position(|&(_, name)| name == v)).unwrap_or(i))))
    }

    /// Canonical mapping for a generated settings part when the original cannot be merged.
    pub(crate) fn write(self, w: &mut W) {
        let attrs: [(&str, &str); 12] = std::array::from_fn(|i| (MAPPING[i].0, MAPPING[self.0[i]].1));
        w.empty("w:clrSchemeMapping", &attrs);
    }
}

/// Resolve a theme reference through the colour scheme and the document's logical mapping.
/// Word applies only the tint when both modifiers are present (MS-OI29500 §17.3.2.6).
pub(crate) fn resolve(c: ThemeColorRef, palette: &[Rgb], map: Option<&ColorMap>) -> Option<Rgb> {
    let logical = |i: usize| map.map_or(i, |m| m.0[i]);
    let slot = match c.slot {
        ThemeColorSlot::Dark1 => 0,
        ThemeColorSlot::Light1 => 1,
        ThemeColorSlot::Dark2 => 2,
        ThemeColorSlot::Light2 => 3,
        ThemeColorSlot::Text1 => logical(0),
        ThemeColorSlot::Background1 => logical(1),
        ThemeColorSlot::Text2 => logical(2),
        ThemeColorSlot::Background2 => logical(3),
        ThemeColorSlot::Accent1 => logical(4),
        ThemeColorSlot::Accent2 => logical(5),
        ThemeColorSlot::Accent3 => logical(6),
        ThemeColorSlot::Accent4 => logical(7),
        ThemeColorSlot::Accent5 => logical(8),
        ThemeColorSlot::Accent6 => logical(9),
        ThemeColorSlot::Hyperlink => logical(10),
        ThemeColorSlot::FollowedHyperlink => logical(11),
    };
    let rgb = *palette.get(slot)?;
    if let Some(t) = c.tint {
        let f = f64::from(t) / 255.0;
        Some(rgb.with_lum(|l| l * f + (1.0 - f)))
    } else if let Some(s) = c.shade {
        let f = f64::from(s) / 255.0;
        Some(rgb.with_lum(|l| l * f))
    } else {
        Some(rgb)
    }
}
