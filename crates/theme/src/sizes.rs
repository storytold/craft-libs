//! Size sets: the numbers behind a Size choice. A set holds the base values (what the semantic
//! `size`, `space`, `shape` and `typography` tokens start from). The built-in sets are the JSON
//! files in `sizes/`, read by [`format::parse_sizes`].

use std::sync::LazyLock;

use super::format;
use super::scale::Radius;
use super::theme::Size;
use super::tokens::{Edge, FontSlot, RadiusSet, SizeTokens, SpaceTokens, StrokeTokens, TypeTokens};

/// The Size-dependent semantic values: sizes, spacing, default shape and type roles.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Preset {
    /// Control, icon, bar and thumbnail sizes.
    pub size: SizeTokens,
    /// Gaps and padding.
    pub space: SpaceTokens,
    /// Default corner radii.
    pub radius: RadiusSet,
    /// Default edge.
    pub edge: Edge,
    /// Line widths and dashes.
    pub stroke: StrokeTokens,
    /// Type roles.
    pub typography: TypeTokens,
}

/// A size set: what a [`Size`] choice stands for.
#[derive(Clone, Debug, PartialEq)]
pub struct SizeSet {
    /// The set's id, such as `compact`.
    pub id: String,
    /// Its display name.
    pub name: String,
    /// The base values, at `base.*` in the file.
    pub base: Preset,
}

static COMPACT: LazyLock<SizeSet> = LazyLock::new(|| builtin_set(include_str!("../sizes/compact.json")));
static COMFORTABLE: LazyLock<SizeSet> = LazyLock::new(|| builtin_set(include_str!("../sizes/comfortable.json")));

#[allow(clippy::panic)] // The built-in files are checked by a test.
fn builtin_set(text: &str) -> SizeSet {
    match format::parse_sizes(text.as_bytes()) {
        Ok(file) => file.set,
        Err(e) => panic!("built-in size set: {e}"),
    }
}

/// The built-in set a [`Size`] names.
pub fn builtin(size: Size) -> &'static SizeSet {
    match size {
        Size::Compact => &COMPACT,
        Size::Comfortable => &COMFORTABLE,
    }
}

/// The JSON form of one value in a set.
pub(crate) enum Slot<'a> {
    /// A number.
    Num(&'a mut f32),
    /// A number or `"full"`.
    Length(&'a mut f32),
    /// A font slot name.
    Font(&'a mut FontSlot),
    /// `"flat"`.
    Edge(&'a mut Edge),
}

/// One value of a set: its path in the file, the range it must lie in, and where it is stored.
pub(crate) struct Leaf<'a> {
    pub path: &'static str,
    pub lo: f32,
    pub hi: f32,
    pub slot: Slot<'a>,
}

/// The radius value of `"full"`.
pub(crate) const FULL: f32 = Radius::Full.px();

macro_rules! leaves {
    ($out:ident; $( $path:literal $kind:ident $lo:literal..=$hi:literal => $place:expr; )*) => {
        $( $out.push(Leaf { path: $path, lo: $lo, hi: $hi, slot: Slot::$kind(&mut $place) }); )*
    };
}

/// Every value of a set with its range, in file order. The one table the parser, validator and
/// writer share.
pub(crate) fn leaves(b: &mut Preset) -> Vec<Leaf<'_>> {
    let mut out = Vec::new();
    let s = &mut b.size;
    leaves! { out;
        "base.size.control.sm" Num 16.0..=48.0 => s.control.sm;
        "base.size.control.md" Num 16.0..=48.0 => s.control.md;
        "base.size.button" Num 16.0..=48.0 => s.button;
        "base.size.icon.sm" Num 10.0..=32.0 => s.icon.sm;
        "base.size.icon.md" Num 10.0..=32.0 => s.icon.md;
        "base.size.icon.lg" Num 10.0..=32.0 => s.icon.lg;
        "base.size.icon.glyph_sm" Num 8.0..=32.0 => s.icon.glyph_sm;
        "base.size.icon.glyph_md" Num 8.0..=32.0 => s.icon.glyph_md;
        "base.size.rail.width" Num 24.0..=96.0 => s.rail.width;
        "base.size.rail.button" Num 16.0..=64.0 => s.rail.button;
        "base.size.bar.title" Num 16.0..=80.0 => s.bar.title;
        "base.size.bar.dialog_title" Num 16.0..=80.0 => s.bar.dialog_title;
        "base.size.bar.tab" Num 16.0..=64.0 => s.bar.tab;
        "base.size.bar.tab_large" Num 16.0..=80.0 => s.bar.tab_large;
        "base.size.bar.status" Num 16.0..=64.0 => s.bar.status;
        "base.size.bar.options" Num 16.0..=80.0 => s.bar.options;
        "base.size.bar.options_narrow" Num 16.0..=80.0 => s.bar.options_narrow;
        "base.size.bar.column" Num 8.0..=48.0 => s.bar.column;
        "base.size.bar.overview" Num 8.0..=96.0 => s.bar.overview;
        "base.size.panel_header" Num 16.0..=64.0 => s.panel_header;
        "base.size.popup_min" Num 64.0..=640.0 => s.popup_min;
        "base.size.popover_max" Num 64.0..=1280.0 => s.popover_max;
        "base.size.thumb.sm" Num 12.0..=96.0 => s.thumb.sm;
        "base.size.thumb.md" Num 12.0..=96.0 => s.thumb.md;
        "base.size.thumb.lg" Num 12.0..=96.0 => s.thumb.lg;
        "base.size.thumb.card" Num 48.0..=512.0 => s.thumb.card;
        "base.size.thumb.band" Num 24.0..=256.0 => s.thumb.band;
        "base.size.thumb.sample.sm" Num 12.0..=192.0 => s.thumb.sample.sm;
        "base.size.thumb.sample.md" Num 12.0..=192.0 => s.thumb.sample.md;
        "base.size.thumb.sample.lg" Num 12.0..=192.0 => s.thumb.sample.lg;
        "base.size.thumb.fit.sm" Num 12.0..=96.0 => s.thumb.fit.sm;
        "base.size.thumb.fit.md" Num 12.0..=96.0 => s.thumb.fit.md;
        "base.size.thumb.fit.lg" Num 12.0..=96.0 => s.thumb.fit.lg;
        "base.size.handle.sm" Num 2.0..=32.0 => s.handle.sm;
        "base.size.handle.md" Num 2.0..=32.0 => s.handle.md;
        "base.size.handle.ring" Num 2.0..=64.0 => s.handle.ring;
        "base.size.hit.slop" Num 0.0..=32.0 => s.hit.slop;
        "base.size.hit.target" Num 0.0..=32.0 => s.hit.target;
        "base.size.hit.grab" Num 0.0..=48.0 => s.hit.grab;
        "base.size.hit.edge" Num 0.0..=128.0 => s.hit.edge;
        "base.size.checker" Num 1.0..=32.0 => s.checker;
        "base.size.plot.width" Num 48.0..=640.0 => s.plot.width;
        "base.size.plot.height" Num 32.0..=480.0 => s.plot.height;
        "base.size.plot.editor" Num 32.0..=480.0 => s.plot.editor;
        "base.size.plot.grown" Num 64.0..=1024.0 => s.plot.grown;
        "base.size.plot.lane" Num 24.0..=480.0 => s.plot.lane;
        "base.size.plot.key_row" Num 6.0..=48.0 => s.plot.key_row;
        "base.size.plot.key_row_least" Num 4.0..=48.0 => s.plot.key_row_least;
        "base.size.plot.key_row_most" Num 6.0..=96.0 => s.plot.key_row_most;
        "base.size.length.field.sm" Num 64.0..=1024.0 => s.length.field.sm;
        "base.size.length.field.md" Num 64.0..=1024.0 => s.length.field.md;
        "base.size.length.track" Num 48.0..=1024.0 => s.length.track;
        "base.size.length.short" Num 32.0..=512.0 => s.length.short;
        "base.size.length.strip" Num 48.0..=512.0 => s.length.strip;
        "base.size.length.strip_narrow" Num 24.0..=512.0 => s.length.strip_narrow;
        "base.size.length.strip_wide" Num 24.0..=512.0 => s.length.strip_wide;
        "base.size.length.strip_large" Num 24.0..=512.0 => s.length.strip_large;
        "base.size.length.strip_master_narrow" Num 24.0..=512.0 => s.length.strip_master_narrow;
        "base.size.length.strip_master_wide" Num 24.0..=512.0 => s.length.strip_master_wide;
        "base.size.length.strip_master_large" Num 24.0..=512.0 => s.length.strip_master_large;
        "base.size.length.strip_name" Num 32.0..=512.0 => s.length.strip_name;
        "base.size.length.number.sm" Num 32.0..=512.0 => s.length.number.sm;
        "base.size.length.number.md" Num 32.0..=512.0 => s.length.number.md;
        "base.size.row.text" Num 12.0..=48.0 => s.row.text;
        "base.size.row.menu" Num 16.0..=64.0 => s.row.menu;
        "base.size.row.item" Num 16.0..=64.0 => s.row.item;
        "base.size.row.tree" Num 16.0..=64.0 => s.row.tree;
        "base.size.groove" Num 0.25..=16.0 => s.groove;
        "base.size.ramp.bar" Num 1.0..=64.0 => s.ramp.bar;
        "base.size.ramp.groove" Num 0.25..=32.0 => s.ramp.groove;
        "base.size.pointer_tip.x" Num 0.0..=64.0 => s.pointer_tip.x;
        "base.size.pointer_tip.y" Num 0.0..=64.0 => s.pointer_tip.y;
        "base.size.pointer_tip.corner" Num 0.0..=64.0 => s.pointer_tip.corner;
        "base.size.float.width" Num 64.0..=1024.0 => s.float.width;
        "base.size.float.height" Num 48.0..=1024.0 => s.float.height;
        "base.size.window.cascade" Num 8.0..=96.0 => s.window.cascade;
        "base.size.pane.least" Num 16.0..=128.0 => s.pane.least;
        "base.size.pane.gap" Num 0.0..=16.0 => s.pane.gap;
        "base.size.dock.column" Num 120.0..=640.0 => s.dock.column;
        "base.size.drop.ghost" Num 24.0..=640.0 => s.drop.ghost;
        "base.size.fader.least" Num 16.0..=1024.0 => s.fader.least;
        "base.size.dialog.least" Num 120.0..=1024.0 => s.dialog.least;
        "base.size.dialog.list" Num 120.0..=1024.0 => s.dialog.list;
        "base.size.dialog.table" Num 120.0..=1024.0 => s.dialog.table;
        "base.size.dialog.wrap" Num 120.0..=1024.0 => s.dialog.wrap;
        "base.size.dialog.columns" Num 240.0..=2048.0 => s.dialog.columns;
        "base.size.dialog.wide" Num 240.0..=2048.0 => s.dialog.wide;
        "base.size.dialog.message" Num 120.0..=1024.0 => s.dialog.message;
        "base.size.palette.width" Num 120.0..=1280.0 => s.palette.width;
        "base.size.dialog.button" Num 24.0..=240.0 => s.dialog.button;
        "base.size.dialog.side_button" Num 24.0..=240.0 => s.dialog.side_button;
        "base.size.dialog.button_height" Num 16.0..=64.0 => s.dialog.button_height;
        "base.size.dialog.message_button" Num 16.0..=64.0 => s.dialog.message_button;
        "base.size.dialog.message_icon" Num 16.0..=96.0 => s.dialog.message_icon;
        "base.size.page.column" Num 240.0..=2048.0 => s.page.column;
        "base.size.page.margin" Num 0.0..=240.0 => s.page.margin;
        "base.size.page.action" Num 16.0..=96.0 => s.page.action;
        "base.size.page.button" Num 16.0..=96.0 => s.page.button;
        "base.size.page.button_side" Num 0.0..=64.0 => s.page.button_side;
        "base.size.page.gap.title" Num 0.0..=64.0 => s.page.gap.title;
        "base.size.page.gap.lead" Num 0.0..=64.0 => s.page.gap.lead;
        "base.size.page.gap.actions" Num 0.0..=64.0 => s.page.gap.actions;
        "base.size.page.gap.section" Num 0.0..=64.0 => s.page.gap.section;
        "base.size.page.gap.heading" Num 0.0..=64.0 => s.page.gap.heading;
        "base.size.page.gap.link" Num 0.0..=64.0 => s.page.gap.link;
        "base.size.page.link" Num 0.0..=96.0 => s.page.link;
        "base.size.tag.text" Num 6.0..=32.0 => s.tag.text;
        "base.size.tag.notch" Num 0.0..=8.0 => s.tag.notch;
        "base.size.tag.pad_start" Num 0.0..=32.0 => s.tag.pad_start;
        "base.size.tag.pad_end" Num 0.0..=32.0 => s.tag.pad_end;
        "base.size.card.width" Num 160.0..=960.0 => s.card.width;
    }
    let sp = &mut b.space;
    leaves! { out;
        "base.space.gap.tight" Num 0.0..=32.0 => sp.gap.tight;
        "base.space.gap.inline" Num 0.0..=32.0 => sp.gap.inline;
        "base.space.gap.row" Num 0.0..=32.0 => sp.gap.row;
        "base.space.gap.stack" Num 0.0..=32.0 => sp.gap.stack;
        "base.space.gap.item" Num 0.0..=32.0 => sp.gap.item;
        "base.space.gap.section" Num 0.0..=32.0 => sp.gap.section;
        "base.space.gap.card_column" Num 0.0..=32.0 => sp.gap.card_column;
        "base.space.gap.card_row" Num 0.0..=32.0 => sp.gap.card_row;
        "base.space.gap.wide_tab" Num 0.0..=64.0 => sp.gap.wide_tab;
        "base.space.pad.control" Num 0.0..=32.0 => sp.pad.control;
        "base.space.pad.regular" Num 0.0..=32.0 => sp.pad.regular;
        "base.space.pad.dialog" Num 0.0..=48.0 => sp.pad.dialog;
        "base.space.pad.roomy" Num 0.0..=32.0 => sp.pad.roomy;
        "base.space.pad.chip" Num 0.0..=32.0 => sp.pad.chip;
        "base.space.pad.segment" Num 0.0..=32.0 => sp.pad.segment;
        "base.space.pad.message_x" Num 0.0..=48.0 => sp.pad.message_x;
        "base.space.pad.message_y" Num 0.0..=48.0 => sp.pad.message_y;
        "base.space.inset.screen" Num 0.0..=64.0 => sp.inset.screen;
        "base.space.inset.page_side" Num 0.0..=160.0 => sp.inset.page_side;
        "base.space.inset.page_margin" Num 0.0..=160.0 => sp.inset.page_margin;
        "base.space.inset.page_gap" Num 0.0..=64.0 => sp.inset.page_gap;
        "base.space.inset.fit" Num 0.0..=160.0 => sp.inset.fit;
    }
    let r = &mut b.radius;
    leaves! { out;
        "base.radius.control" Length 0.0..=64.0 => r.control;
        "base.radius.surface" Length 0.0..=64.0 => r.surface;
        "base.radius.window" Length 0.0..=64.0 => r.window;
        "base.radius.panel" Length 0.0..=64.0 => r.panel;
        "base.radius.button" Length 0.0..=64.0 => r.button;
        "base.radius.pill" Length 0.0..=64.0 => r.pill;
    }
    leaves! { out;
        "base.edge" Edge 0.0..=0.0 => b.edge;
    }
    let st = &mut b.stroke;
    leaves! { out;
        "base.stroke.thin" Num 0.25..=8.0 => st.thin;
        "base.stroke.medium" Num 0.25..=8.0 => st.medium;
        "base.stroke.thick" Num 0.25..=8.0 => st.thick;
        "base.stroke.heavy" Num 0.25..=8.0 => st.heavy;
        "base.stroke.focus" Num 0.25..=8.0 => st.focus;
        "base.stroke.dash" Num 1.0..=32.0 => st.dash;
        "base.stroke.dash_gap" Num 1.0..=32.0 => st.dash_gap;
        "base.stroke.icon" Num 0.0..=0.2 => st.icon;
        "base.stroke.icon_base" Num 0.0..=2.0 => st.icon_base;
    }
    let t = &mut b.typography;
    leaves! { out;
        "base.typography.caption.size" Num 8.0..=32.0 => t.caption.size;
        "base.typography.caption.line_height" Num 8.0..=48.0 => t.caption.line_height;
        "base.typography.caption.font" Font 0.0..=0.0 => t.caption.font;
        "base.typography.label.size" Num 8.0..=32.0 => t.label.size;
        "base.typography.label.line_height" Num 8.0..=48.0 => t.label.line_height;
        "base.typography.label.font" Font 0.0..=0.0 => t.label.font;
        "base.typography.body.size" Num 8.0..=32.0 => t.body.size;
        "base.typography.body.line_height" Num 8.0..=48.0 => t.body.line_height;
        "base.typography.body.font" Font 0.0..=0.0 => t.body.font;
        "base.typography.body_strong.size" Num 8.0..=32.0 => t.body_strong.size;
        "base.typography.body_strong.line_height" Num 8.0..=48.0 => t.body_strong.line_height;
        "base.typography.body_strong.font" Font 0.0..=0.0 => t.body_strong.font;
        "base.typography.title.size" Num 8.0..=32.0 => t.title.size;
        "base.typography.title.line_height" Num 8.0..=48.0 => t.title.line_height;
        "base.typography.title.font" Font 0.0..=0.0 => t.title.font;
        "base.typography.heading.size" Num 8.0..=32.0 => t.heading.size;
        "base.typography.heading.line_height" Num 8.0..=48.0 => t.heading.line_height;
        "base.typography.heading.font" Font 0.0..=0.0 => t.heading.font;
        "base.typography.body_large.size" Num 8.0..=32.0 => t.body_large.size;
        "base.typography.body_large.line_height" Num 8.0..=48.0 => t.body_large.line_height;
        "base.typography.body_large.font" Font 0.0..=0.0 => t.body_large.font;
        "base.typography.mono.size" Num 8.0..=32.0 => t.mono.size;
        "base.typography.mono.line_height" Num 8.0..=48.0 => t.mono.line_height;
        "base.typography.mono.font" Font 0.0..=0.0 => t.mono.font;
        "base.typography.display.size" Num 16.0..=64.0 => t.display.size;
        "base.typography.display.line_height" Num 16.0..=80.0 => t.display.line_height;
        "base.typography.display.font" Font 0.0..=0.0 => t.display.font;
        "base.typography.page_title.size" Num 8.0..=48.0 => t.page_title.size;
        "base.typography.page_title.line_height" Num 8.0..=64.0 => t.page_title.line_height;
        "base.typography.page_title.font" Font 0.0..=0.0 => t.page_title.font;
        "base.typography.message_title.size" Num 8.0..=48.0 => t.message_title.size;
        "base.typography.message_title.line_height" Num 8.0..=64.0 => t.message_title.line_height;
        "base.typography.message_title.font" Font 0.0..=0.0 => t.message_title.font;
        "base.typography.message_body.size" Num 8.0..=32.0 => t.message_body.size;
        "base.typography.message_body.line_height" Num 8.0..=48.0 => t.message_body.line_height;
        "base.typography.message_body.font" Font 0.0..=0.0 => t.message_body.font;
    }
    out
}
