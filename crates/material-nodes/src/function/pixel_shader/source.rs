use craft_material_document::Value;
use craft_material_graph::graph::Node;

pub(super) enum Source {
    Constant(Value),
    Pixel(Node),
}
