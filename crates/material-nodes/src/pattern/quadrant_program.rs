//! Regular trees share a step function across levels and graphs. Only the
//! property code selects a variant. The node table supplies its data and links.
use crate::function::PatternShader;
use std::{collections::BTreeMap, fmt::Write};

pub(super) struct QuadrantProgram {
    tree_row: usize,
    base: usize,
    start: usize,
    variants: BTreeMap<(String, String), u32>,
}

impl QuadrantProgram {
    pub fn new(shader: &mut PatternShader, nodes: usize) -> Option<Self> {
        // One row for the traversal parameters followed by the one-based node index
        let tree_row = shader.constants.len();
        shader.constants.resize(tree_row.checked_add(1)?.checked_add(nodes)?, [0; 4]);
        Some(Self { tree_row, base: 0, start: 0, variants: BTreeMap::new() })
    }

    pub fn begin(&mut self, shader: &mut PatternShader, children: [u32; 4]) {
        self.start = shader.source.len();
        self.base = shader.constants.len();
        shader.begin_quadrant();
        shader.constants.push(children);
    }

    pub fn finish(&mut self, shader: &mut PatternShader, id: u32, body: String) -> Option<()> {
        // Both the typed functions and the order of their calls must match
        let declarations = shader.source.split_off(self.start);
        let next = u32::try_from(self.variants.len()).ok()?;
        let variant = *self.variants.entry((declarations, body)).or_insert(next);
        let row = shader.constants.get_mut(self.tree_row.checked_add(id as usize)?)?;
        *row = [variant, u32::try_from(self.base).ok()?, 0, 0];
        Some(())
    }

    pub fn emit(self, shader: &mut PatternShader, tree: [u32; 4]) -> Option<String> {
        *shader.constants.get_mut(self.tree_row)? = tree;
        let mut source = format!("const TREE_ROW = {}u;\nvar<private> quadrant_base: u32;\n", self.tree_row);
        let mut cases = String::new();
        for ((declarations, body), variant) in self.variants {
            // Each variant has its own namespace for generated functions and their private variables
            let prefix = format!("q{variant}_p");
            source.push_str(&declarations.replace("quadrant_program", &prefix));
            writeln!(cases, "        case {variant}u: {{\n{}        }}", body.replace("quadrant_program", &prefix)).ok()?;
        }

        writeln!(
            source,
            "fn step(repeating: bool) {{
    let node = constants[TREE_ROW + visit.node];
    quadrant_base = node.y;
    switch node.x {{
{cases}
        default: {{ invalid = true; }}
    }}
    quadrants(constants[quadrant_base]);
}}"
        )
        .ok()?;
        Some(source)
    }
}
