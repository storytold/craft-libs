use super::GRAPH_ITEMS;
use crate::{CookContext, CookResult, NodeDefinition, node};
use craft_material_document::ComponentUsage;
use craft_texture::{Image, Kind};

pub(super) fn definition() -> NodeDefinition {
    node("input_color", "Input color", GRAPH_ITEMS)
        .desc("A color image input of the graph.")
        .atomic()
        .generator()
        .text("identifier", "Identifier", "input")
        .component_usage(ComponentUsage::ANY_INDEX)
        .color("default", "Default color", [0.0; 4])
        .text("description", "Description", "")
        .text("group", "Group", "")
        .text("user_data", "User data", "")
        .color_out()
        .cook(input_color_default)
}

fn input_color_default(context: &CookContext) -> CookResult {
    Ok(vec![Image::filled(context.w, context.h, Kind::Color, context.v4("default"))])
}
