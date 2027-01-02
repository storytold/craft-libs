use serde::{Deserialize, Serialize};

/// Graph type ids as SBS files store them, with their English labels.
/// The type is a label for the graph: it changes no inputs, outputs or nodes.
/// The empty id is a graph without a declared type.
pub const GRAPH_TYPES: &[(&str, &str)] = &[
    ("", "None"),
    ("material", "Material"),
    ("decal_material", "Decal"),
    ("atlas_material", "Atlas"),
    ("light", "Environment lighting"),
    ("light_texture", "Light texture"),
    ("filter", "Filter"),
    ("mesh_based_generator", "Mesh-based generator"),
    ("texture_generator", "Texture generator"),
];

/// Descriptive metadata ("Attributes")
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Attributes {
    pub label: String,
    pub category: String,
    pub description: String,
    pub author: String,
    pub author_url: String,
    pub tags: String,
    /// A helper graph its package uses but the Library does not list
    pub hide_in_library: bool,
    pub group: String,
    pub user_data: String,
    /// The graph type id (`<graphtype>`), kept as written; empty when the file names none
    #[serde(skip_serializing_if = "String::is_empty")]
    pub graph_type: String,
}
