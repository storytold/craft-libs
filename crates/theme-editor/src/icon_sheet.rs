//! The icon sheet, the theme workspace's Icons preview: every catalog and app icon at the sizes apps draw them, in
//! each ink, then the directional ones right to left, each marked replaced or fallback under a theme's library pack.
//! It draws in the scope it is shown in, so under the draft's scope it shows what the draft draws.

use crate::icons::{icon_of, mark};
use craft_behavior::{IconId, keyed};
use craft_theme::ThemeDef;
use craft_ui::contract::{SelectMode, ShowCollection as _};
use craft_ui::list::{List, ListRow, ThumbAspect, ThumbPoints, ThumbSize};
use craft_ui::primitives::{ContentPainterCx, IconSpec, icon_names, is_directional};
use craft_ui::runtime::env::Direction;
use craft_ui::style::{Corners, IconPacks, Ink, SurfaceKind};
use egui::{Rect, pos2, vec2};

/// The sizes each icon is shown at, in points: the sizes apps draw icons at, which the sheet exists to show.
const SAMPLE_SIZES: [f32; 3] = [16.0, 20.0, 24.0];

/// The row height that leaves the thumbnail room for the largest sample within the row's thumbnail padding.
const SAMPLE_ROW: u16 = 36;

/// The inks the samples are shown in; the last stands on a strong fill.
const INKS: [Ink; 4] = [Ink::OnPanel, Ink::Muted, Ink::Accent, Ink::OnDark];

/// The width of the gap between two inks' samples, as a share of a sample cell.
const INK_GAP: f32 = 0.5;

/// One row of the sheet.
enum Line {
    /// An icon, left to right or right to left.
    Icon { name: &'static str, rtl: bool },
    /// The heading of the right-to-left rows.
    Heading,
}

/// The sheet of the icons a theme draws: `theme` drawing from `packs`, over the catalog and the registered app icons
/// `app_names`.
pub(crate) struct IconSheet<'a> {
    pub theme: &'a ThemeDef,
    pub packs: &'a IconPacks,
    pub app_names: &'a [&'static str],
}

impl IconSheet<'_> {
    /// Shows the sheet as one list whose rows are built only in view.
    pub(crate) fn show(self, ui: &mut egui::Ui) {
        let catalog = icon_names();
        let mut lines: Vec<Line> = catalog.iter().chain(self.app_names).map(|&name| Line::Icon { name, rtl: false }).collect();
        lines.push(Line::Heading);
        lines.extend(catalog.iter().filter(|&&name| is_directional(&IconId::new(name))).map(|&name| Line::Icon { name, rtl: true }));
        let keys: Vec<u64> = (0..lines.len() as u64).collect();
        let source = keyed(&keys, |at: &u64| *at);
        let pack = self.theme.icon_pack.as_ref();
        let _ = List::<u64>::new("Icons").select(SelectMode::None).show_items(ui, &source, &mut |key, _| match lines[*key as usize] {
            Line::Heading => ListRow::new("Right to left").section_heading(),
            Line::Icon { name, rtl } => sample_row(name.to_owned(), rtl, mark(pack, self.packs, name)),
        });
    }
}

/// The row of the icon called `name`: its samples in every ink and its mark, read right to left when `rtl`.
pub(crate) fn sample_row(name: String, rtl: bool, mark: Option<&'static str>) -> ListRow<'static> {
    let row = ListRow::new(name.clone()).thumb_aspect(
        ThumbSize::Custom(ThumbPoints::new(SAMPLE_ROW)),
        ThumbAspect::from_ratio(strip_ratio()),
        move |cx: &ContentPainterCx, rect: Rect| {
            if rtl {
                cx.directed(Direction::Rtl, |cx| samples(cx, rect, &name));
            } else {
                samples(cx, rect, &name);
            }
        },
    );
    match mark {
        Some(mark) => row.trailing(mark),
        None => row,
    }
}

/// The width of the samples strip in sample cells over its height: three cells per ink and the gaps between inks.
fn strip_ratio() -> f32 {
    let inks = INKS.len() as f32;
    inks * SAMPLE_SIZES.len() as f32 + (inks - 1.0) * INK_GAP
}

/// Paints the samples of the icon called `name` across `rect`: each ink's sizes in square cells as high as `rect`, the
/// on-dark ones on the brand fill.
fn samples(cx: &ContentPainterCx, rect: Rect, name: &str) {
    let cell = rect.height();
    let mut x = rect.min.x;
    for ink in INKS {
        let group = Rect::from_min_size(pos2(x, rect.min.y), vec2(cell * SAMPLE_SIZES.len() as f32, cell));
        if ink == Ink::OnDark {
            cx.surface(group, SurfaceKind::Brand, Corners::None);
        }
        for (at, size) in SAMPLE_SIZES.into_iter().enumerate() {
            let centre = pos2(group.min.x + cell * (at as f32 + 0.5), group.center().y);
            let spec: IconSpec<'_> = icon_of(name).ink(ink);
            cx.icon(Rect::from_center_size(centre, vec2(size, size)), &spec);
        }
        x = group.max.x + cell * INK_GAP;
    }
}
