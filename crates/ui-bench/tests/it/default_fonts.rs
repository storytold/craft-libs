//! The suite's default fonts on desktop: the faces are borrowed from the binary, so building the definitions puts none
//! of their bytes on the heap.

use craft_ui::fonts::{deflated_default_definitions, emoji_icon_font, noto_emoji};
use craft_ui_bench::allocations;

/// Far below the size of any face but egui-icons and the two Inter key faces (3 KB and 7 KB; the others are 250 KB or
/// more): the names, maps and `Arc`s the definitions hold.
const MAX_BYTES: u64 = 16 * 1024;

#[test]
fn default_faces_take_no_heap() {
    let (_, before) = allocations();
    let fonts = deflated_default_definitions();
    let noto = noto_emoji();
    let icons = emoji_icon_font();
    let (_, after) = allocations();
    assert_eq!(fonts.font_data.len(), 7, "every default face is present");
    assert!(noto.is_some() && icons.is_some(), "the emoji faces are present");
    let bytes = after - before;
    assert!(bytes < MAX_BYTES, "building the default fonts allocated {bytes} bytes; the faces should be borrowed from the binary");
}
