use serde::{Deserialize, Serialize};

use crate::{ComponentUsage, MetadataEntry, Node, UsageBinding, Value};

/// Authored interface settings of a graph input or output node.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphPortMetadata {
    pub usages: Vec<UsageBinding>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub entries: Vec<MetadataEntry>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub visible_if: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub widget: Option<crate::GraphInputWidget>,
}

impl GraphPortMetadata {
    /// Selecting a usage explicitly also distinguishes Any from an empty or unrecognized assignment.
    ///
    /// This changes only the metadata. A node's `usage` parameter takes precedence over it, so select the usage
    /// of a node with [`Node::set_usage_bindings`], which updates both.
    pub fn set_first_usage(&mut self, index: u32) {
        let name = ComponentUsage::from_index(index).id.to_owned();
        if let Some(first) = self.usages.first_mut() {
            first.name = name;
        } else {
            self.usages.push(UsageBinding { name, components: Some("RGBA".into()), color_space: None });
        }
    }
}

impl Node {
    /// External package references used by graph port resource metadata.
    pub fn metadata_dependencies(&self) -> impl Iterator<Item = &str> {
        self.port_metadata.iter().filter(|_| self.is_graph_port()).flat_map(|metadata| &metadata.entries).filter_map(MetadataEntry::dependency)
    }

    /// Rewrite the external package paths without copying shared metadata on a no-op.
    pub fn remap_metadata_dependencies(&mut self, mut remap: impl FnMut(&str) -> Option<String>) {
        let Some(metadata) = &mut self.port_metadata else { return };

        for index in 0..metadata.entries.len() {
            let entry = &metadata.entries[index];
            if let Some(path) = entry.dependency()
                && let Some(replacement) = remap(path)
                && replacement != path
            {
                std::sync::Arc::make_mut(metadata).entries[index].package = replacement;
            }
        }
    }

    pub fn is_graph_port(&self) -> bool {
        matches!(self.def.as_str(), "output" | "input_color" | "input_grayscale" | "input_value")
    }

    /// Primary preview usage, including the implicit base color of older outputs.
    pub fn primary_usage_index(&self) -> u32 {
        let default =
            if self.def == "output" && self.port_metadata.is_none() { ComponentUsage::index("baseColor") } else { ComponentUsage::ANY_INDEX };
        self.params.get("usage").map_or(default, |value| match value {
            Value::Enum(i) => *i,
            other => other.as_i32().map_or(ComponentUsage::ANY_INDEX, |i| i.max(0) as u32),
        })
    }

    /// Resolve the ordered assignments shared by the Properties panel and the file formats.
    pub fn usage_bindings(&self) -> Vec<UsageBinding> {
        let index = self.primary_usage_index();
        let space = match self.params.get("usage_color_space") {
            Some(Value::Text(s)) => Some(s.clone()),
            _ => None,
        };
        let mut rows = self.port_metadata.as_ref().map(|m| m.usages.clone()).unwrap_or_default();
        if let Some(first) = rows.first_mut() {
            if ComponentUsage::index(&first.name) != index {
                first.name = ComponentUsage::from_index(index).id.into();
            }
            first.color_space = space;
        } else if self.port_metadata.is_none() || index != ComponentUsage::ANY_INDEX || space.is_some() {
            rows.push(UsageBinding { name: ComponentUsage::from_index(index).id.into(), components: Some("RGBA".into()), color_space: space });
        }
        rows
    }

    /// The first assignment also supplies the channel used by image export and material previews.
    pub fn set_usage_bindings(&mut self, rows: Vec<UsageBinding>) {
        let first = rows.first();
        self.params.insert("usage".into(), Value::Enum(first.map_or(ComponentUsage::ANY_INDEX, |row| ComponentUsage::index(&row.name))));
        if let Some(space) = first.and_then(|row| row.color_space.as_ref()) {
            self.params.insert("usage_color_space".into(), Value::Text(space.clone()));
        } else {
            self.params.remove("usage_color_space");
        }
        std::sync::Arc::make_mut(self.port_metadata.get_or_insert_with(Default::default)).usages = rows;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_node_usage_is_selected_through_its_bindings() {
        let normal = ComponentUsage::index("normal");
        let mut metadata = GraphPortMetadata::default();
        metadata.set_first_usage(normal);
        assert_eq!(metadata.usages[0].name, "normal");

        let mut node = Node::new(crate::NodeId(1), "output", [0.0; 2]);
        assert_eq!(node.primary_usage_index(), ComponentUsage::ANY_INDEX);
        node.set_usage_bindings(metadata.usages.clone());
        assert_eq!(node.primary_usage_index(), normal);
        assert_eq!(node.usage_bindings(), metadata.usages);
    }
}
