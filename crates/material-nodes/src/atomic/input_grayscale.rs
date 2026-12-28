use super::GRAPH_ITEMS;
use crate::{CookContext, CookResult, NodeDefinition, node};
use craft_material_document::ComponentUsage;
use craft_texture::{Image, Kind};

pub(super) fn definition() -> NodeDefinition {
    node("input_grayscale", "Input grayscale", GRAPH_ITEMS)
        .desc("A grayscale image input of the graph.")
        .atomic()
        .generator()
        .text("identifier", "Identifier", "input")
        .component_usage(ComponentUsage::ANY_INDEX)
        .color("default", "Default value", [0.0, 0.0, 0.0, 1.0])
        .text("description", "Description", "")
        .text("group", "Group", "")
        .text("user_data", "User data", "")
        .gray_out()
        .cook(input_gray_default)
}

fn input_gray_default(context: &CookContext) -> CookResult {
    Ok(vec![Image::filled(context.w, context.h, Kind::Gray, [context.v4("default")[0]; 4])])
}
