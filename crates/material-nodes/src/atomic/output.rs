use super::GRAPH_ITEMS;
use crate::{CookContext, CookResult, NodeDefinition, PortKind, node};
use craft_texture::{Image, Kind};

pub(super) fn definition() -> NodeDefinition {
    node("output", "Output", GRAPH_ITEMS)
        .desc("An output of the graph: a material channel (usage) or any image.")
        .atomic()
        .any_in("input", "Input")
        .text("identifier", "Identifier", "output")
        .component_usage(craft_material_document::ComponentUsage::ANY_INDEX)
        .text("description", "Description", "")
        .text("group", "Group", "")
        .text("user_data", "User data", "")
        .choice("export_format", "Export format", &EXPORT_FORMATS, 0)
        .choice("mipmaps", "Mipmaps", &MIPMAPS, 0)
        .cook(output)
}

/// Export formats an output can declare, in menu order. [`EXPORT_FORMAT_CODES`] holds the number files store for each.
pub const EXPORT_FORMATS: [&str; 14] = [
    "Default",
    "RGBA 8-bit",
    "Gray 8-bit",
    "RGBA 16-bit",
    "Gray 16-bit",
    "BC1",
    "BC2 (premultiplied)",
    "BC2",
    "BC3 (premultiplied)",
    "BC3",
    "RGBA 16-bit float",
    "Gray 16-bit float",
    "RGBA 32-bit float",
    "Gray 32-bit float",
];

/// The stored number of each option of the `export_format` parameter of an `output` node, in the order of the options.
pub const EXPORT_FORMAT_CODES: [u32; 14] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 16, 14, 17, 15];

/// Mipmap levels an output can declare; the entry's index is the number files store, 0 for the full chain.
pub const MIPMAPS: [&str; 16] = [
    "Full chain",
    "None",
    "2 levels",
    "3 levels",
    "4 levels",
    "5 levels",
    "6 levels",
    "7 levels",
    "8 levels",
    "9 levels",
    "10 levels",
    "11 levels",
    "12 levels",
    "13 levels",
    "14 levels",
    "15 levels",
];

fn output(context: &CookContext) -> CookResult {
    // Keep saved grayscale declarations even when an unconnected output cooks as RGBA
    Ok(vec![context.sized(0).unwrap_or_else(|| Image::filled(context.w, context.h, Kind::Color, [0.0; 4]))])
}

/// A `Gray` or `Color` port gives its declared kind. All other ports, including value and missing ports,
/// follow the first connected input and default to gray if none is connected.
/// Parameters such as `color_mode` can give a different kind when the node cooks.
pub fn output_kind(def: &NodeDefinition, port: usize, inputs: &[Option<Image>]) -> Kind {
    match def.outputs.get(port).map(|p| p.kind) {
        Some(PortKind::Gray) => Kind::Gray,
        Some(PortKind::Color) => Kind::Color,
        _ => inputs.iter().flatten().next().map_or(Kind::Gray, |i| i.kind()),
    }
}
