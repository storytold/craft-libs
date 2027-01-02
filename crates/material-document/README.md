# craft-material-document

The document model of a procedural material: a `Package` holds graphs and resources, and a
`Graph` holds nodes, connections, exposed inputs and canvas annotations. Parameters are typed
`Value`s, including curves, gradients, function graphs and pattern graphs.

- `Graph` edits: `add_node`, `connect` (which refuses a cycle), `disconnect`, `remove_nodes`.
- `GraphIndex`: node and connection lookups, topological order, upstream and downstream nodes.
- Output sizes: an absolute size is a power of two, and a relative size scales the parent's size
  by a power of two. Each side is limited to 1 to 8192 pixels.
- `ComponentUsage` and `MaterialChannel`: the usages of graph inputs and outputs, such as base
  color, normal, roughness, metallic, height, ambient occlusion and opacity.
- `visibility`: the conditions that show or hide an exposed input, with limits on length and
  nesting.

The types serialize with serde. The serialized form leaves out resource bytes and everything
resolved from other packages: dependency packages, called function bodies, and the labels and
default values of graph instances.

This crate does not read or write files and does not evaluate graphs. `craft-sbs` parses the XML
of an SBS package. `craft-material-graph` evaluates a different, text-based graph format.

```rust
use craft_material_document::{CoreError, Graph};

fn main() -> Result<(), CoreError> {
    let mut graph = Graph::new("Brick");
    let color = graph.add_node("uniform", [0.0, 0.0]);
    let output = graph.add_node("output", [200.0, 0.0]);
    graph.connect(color, "output", output, "input")?;
    assert_eq!(graph.upstream(output), [color]);
    Ok(())
}
```

Moved from MaterialCraft's `crates/core`.
