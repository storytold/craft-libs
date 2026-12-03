//! What a pass asks the platform to do through `PlatformOutput`: the cursor icon and image.

use crate::runtime::cursor::CursorBitmap;
use craft_behavior::CursorIcon;
use egui::Context;

/// Sets the system cursor of the running pass.
pub(crate) fn set_cursor(ctx: &Context, icon: CursorIcon) {
    ctx.set_cursor_icon(egui_icon(icon));
}

/// Sets the cursor image of the running pass, which the integration shows instead of the system cursor; `None` clears
/// it.
pub(crate) fn set_cursor_image(ctx: &Context, image: Option<&CursorBitmap>) {
    ctx.set_cursor_image(image.map(|image| egui::CustomCursorImage { rgba: image.rgba.clone(), size: image.size, hotspot: image.hotspot }));
}

fn egui_icon(icon: CursorIcon) -> egui::CursorIcon {
    use egui::CursorIcon as E;
    match icon {
        CursorIcon::Default => E::Default,
        CursorIcon::None => E::None,
        CursorIcon::ContextMenu => E::ContextMenu,
        CursorIcon::Help => E::Help,
        CursorIcon::PointingHand => E::PointingHand,
        CursorIcon::Progress => E::Progress,
        CursorIcon::Wait => E::Wait,
        CursorIcon::Cell => E::Cell,
        CursorIcon::Crosshair => E::Crosshair,
        CursorIcon::Text => E::Text,
        CursorIcon::VerticalText => E::VerticalText,
        CursorIcon::Alias => E::Alias,
        CursorIcon::Copy => E::Copy,
        CursorIcon::Move => E::Move,
        CursorIcon::NoDrop => E::NoDrop,
        CursorIcon::NotAllowed => E::NotAllowed,
        CursorIcon::Grab => E::Grab,
        CursorIcon::Grabbing => E::Grabbing,
        CursorIcon::AllScroll => E::AllScroll,
        CursorIcon::ResizeHorizontal => E::ResizeHorizontal,
        CursorIcon::ResizeNeSw => E::ResizeNeSw,
        CursorIcon::ResizeNwSe => E::ResizeNwSe,
        CursorIcon::ResizeVertical => E::ResizeVertical,
        CursorIcon::ResizeColumn => E::ResizeColumn,
        CursorIcon::ResizeRow => E::ResizeRow,
        CursorIcon::ResizeEast => E::ResizeEast,
        CursorIcon::ResizeSouthEast => E::ResizeSouthEast,
        CursorIcon::ResizeSouth => E::ResizeSouth,
        CursorIcon::ResizeSouthWest => E::ResizeSouthWest,
        CursorIcon::ResizeWest => E::ResizeWest,
        CursorIcon::ResizeNorthWest => E::ResizeNorthWest,
        CursorIcon::ResizeNorth => E::ResizeNorth,
        CursorIcon::ResizeNorthEast => E::ResizeNorthEast,
        CursorIcon::ZoomIn => E::ZoomIn,
        CursorIcon::ZoomOut => E::ZoomOut,
        _ => E::Default,
    }
}

/// Opens a URL in the current browser tab through egui's platform output (a windowless root's, in its document's
/// next pass).
pub(crate) fn open_same_tab(ctx: &egui::Context, url: &str) {
    super::root::open_url(ctx, url, false);
}
