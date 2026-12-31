use super::{EvaluationContext, SystemVariable};
use craft_material_document::{FunctionGraph, Value};
use std::collections::BTreeMap;

/// Process-local structural identity. Compare all bytes after hashing. JSON omits
/// resolved bodies and defaults, and float equality would conflate signed zeros.
#[derive(Default, Eq, Hash, PartialEq)]
pub(crate) struct ProgramKey(Vec<u8>);

impl ProgramKey {
    // Limit temporary storage and hashing even for oversized, disconnected graphs
    const LIMIT: usize = 256 * 1024;

    pub(crate) fn bytes(&self) -> usize {
        self.0.capacity()
    }

    pub(super) fn compact(&mut self) {
        self.0.shrink_to_fit();
    }

    pub(crate) fn word(&mut self, value: u32) -> Option<()> {
        if self.0.len() > Self::LIMIT - size_of::<u32>() {
            return None;
        }

        self.0.extend_from_slice(&value.to_ne_bytes());
        Some(())
    }

    // Use unsigned LEB128 for indices and keep numeric operands bit-exact
    fn index(&mut self, mut value: u32) -> Option<()> {
        const DATA_BITS: u32 = 7;
        const CONTINUATION: u8 = 1 << DATA_BITS;

        loop {
            if self.0.len() >= Self::LIMIT {
                return None;
            }

            if value < u32::from(CONTINUATION) {
                self.0.push(value as u8);
                return Some(());
            }

            self.0.push(value as u8 | CONTINUATION);
            value >>= DATA_BITS;
        }
    }

    pub(crate) fn length(&mut self, len: usize) -> Option<()> {
        self.index(u32::try_from(len).ok()?)
    }

    pub(crate) fn text(&mut self, text: &str) -> Option<()> {
        self.length(text.len())?;
        if self.0.len().saturating_add(text.len()) > Self::LIMIT {
            return None;
        }

        self.0.extend_from_slice(text.as_bytes());
        Some(())
    }

    pub(crate) fn strings(&mut self, names: &[String]) -> Option<()> {
        self.length(names.len())?;
        names.iter().try_for_each(|name| self.text(name))
    }

    pub(crate) fn links(&mut self, links: &[Option<u32>]) -> Option<()> {
        self.length(links.len())?;
        for link in links {
            self.0.push(u8::from(link.is_some()));
            if let Some(id) = link {
                self.index(*id)?;
            } else if self.0.len() > Self::LIMIT {
                return None;
            }
        }
        Some(())
    }

    pub(crate) fn value(&mut self, value: &Value) -> Option<()> {
        self.text(value.type_name())?;
        match value {
            Value::Text(name) => self.text(name),
            Value::Enum(n) => self.word(*n),
            Value::Bool(v) => self.word(u32::from(*v)),
            Value::Int(_) | Value::Int2(_) | Value::Int3(_) | Value::Int4(_) => {
                super::value_type::integers(value).ok()?.into_iter().try_for_each(|v| self.word(v as u32))
            }
            Value::Float(_) | Value::Float2(_) | Value::Float3(_) | Value::Float4(_) | Value::Color(_) => {
                super::value_type::floats(value).ok()?.into_iter().try_for_each(|v| self.word(v.to_bits()))
            }
            _ => None,
        }
    }

    pub(super) fn function(graph: &FunctionGraph, literal_inputs: &[String], pixel: Option<&EvaluationContext<'_>>) -> Option<Self> {
        let mut key = Self::default();

        // Literal names form a set, while port order matters elsewhere
        if literal_inputs.windows(2).all(|pair| pair[0] < pair[1]) {
            key.strings(literal_inputs)?;
        } else {
            if literal_inputs.len() > Self::LIMIT {
                return None;
            }

            let names: std::collections::BTreeSet<_> = literal_inputs.iter().collect();
            key.length(names.len())?;
            for name in names {
                key.text(name)?;
            }
        }

        // pixel_condition::live_readers folds only the current tiling setting
        key.word(u32::from(pixel.is_some()))?;
        if let Some(frame) = pixel {
            key.value(&SystemVariable::Tiling.resolve(frame).ok()??)?;
        }

        key.graph(graph)?;
        Some(key)
    }

    pub(super) fn expression(&mut self, node: &craft_material_document::FunctionNode) -> Option<()> {
        self.index(node.type_code)?;
        self.text(&node.op)?;
        self.links(&node.inputs)?;
        self.index(u32::from(node.value.is_some()))?;
        if let Some(value) = &node.value {
            self.value(value)?;
        }
        Some(())
    }

    pub(crate) fn graph(&mut self, root: &FunctionGraph) -> Option<()> {
        // Number bodies by first occurrence so the key retains no pointers
        // Preserve sharing because compile_nested limits repeated work
        let mut ids = BTreeMap::new();
        let mut bodies = vec![root];
        let mut next = 0;
        while let Some(&graph) = bodies.get(next) {
            next += 1;
            self.index(graph.output?)?;
            self.length(graph.nodes.len())?;
            for node in &graph.nodes {
                if node.missing.is_some() {
                    return None;
                }

                self.index(node.id)?;
                self.expression(node)?;
                self.index(u32::from(node.instance.is_some()))?;
                if let Some(call) = &node.instance {
                    let source = node.source.as_ref()?.as_ref().ok()?;
                    let id = ids.entry(std::sync::Arc::as_ptr(source)).or_insert_with(|| {
                        bodies.push(source.as_ref());
                        bodies.len() - 1
                    });
                    self.length(*id)?;
                    self.length(call.inputs.len())?;
                    for port in &call.inputs {
                        self.text(&port.identifier)?;
                        self.index(port.type_code)?;
                    }
                    self.length(call.defaults.len())?;
                    for (name, value) in &call.defaults {
                        self.text(name)?;
                        self.value(value)?;
                    }
                }
            }
        }
        Some(())
    }
}
