//! Inert operations from [GEGL chain notation](https://gegl.org/gegl-chain.html).
//!
//! Names and values are reader data, never an instruction to invoke an operation.
//! See `clean-room/graph.md` in this crate for the documented subset and local
//! policies for preserving typed literals, labels and unsupported inputs.
mod values;
mod words;
use values::typed_value;
use words::{Token, tokenize};

use super::{Budget, Error, Limit, Result, invalid};

#[cfg(test)]
mod tests;

const MAX_BYTES: usize = 32768;
const MAX_TOKENS: usize = 2048;
const MAX_NODES: usize = 64;
const MAX_ARGUMENTS: usize = 256;
const MAX_DEPTH: usize = 8;

#[derive(Clone, Copy, Debug)]
pub struct Operation<'a> {
    pub name: &'a str,
    pub fields: &'a [Field<'a>],
}
#[derive(Clone, Copy, Debug)]
pub struct Field<'a> {
    pub name: &'a str,
    pub kind: FieldType<'a>,
}
#[derive(Clone, Copy, Debug)]
pub enum FieldType<'a> {
    Number,
    Integer,
    UnsignedInteger,
    Boolean,
    Text,
    Color,
    Configuration,
    Choice(&'a [(&'a str, i32)]),
    Input,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Source,
    Node(usize),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorSpace {
    LinearRgb,
    Srgb,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    /// Source components in the indicated encoding. No clipping or conversion.
    pub rgba: [f64; 4],
    pub space: ColorSpace,
}

#[derive(Debug, PartialEq)]
pub enum Value {
    /// Finite numeric projection of the spelling retained by the property.
    Number(f64),
    /// Coefficient of the unresolved image-relative unit.
    RelativeNumber(f64),
    Integer(i64),
    UnsignedInteger(u32),
    Boolean(bool),
    Choice(i32),
    Text,
    Color(Color),
    /// Components as written, including the unscaled alpha when present.
    CmykColor {
        cmyk: [f64; 4],
        alpha: f64,
    },
    Configuration,
    Unknown,
    Input(Input),
}
#[derive(Debug, PartialEq)]
pub struct Property {
    pub name: String,
    /// Decoded scalar word, or empty for a structural input. Graph::raw retains quoting.
    pub literal: String,
    pub value: Value,
}
#[derive(Debug, PartialEq)]
pub struct Node {
    /// Zero-based textual position, independent of dependency order.
    pub source_ordinal: usize,
    pub operation: String,
    /// Unconnected at the start of an auxiliary chain unless it selects a reference.
    pub input: Option<Input>,
    pub properties: Vec<Property>,
}
#[derive(Debug, PartialEq)]
pub struct Label {
    pub name: String,
    pub input: Input,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Diagnostic {
    UnknownOperation { source_ordinal: usize },
    UnknownProperty { source_ordinal: usize, property: usize },
    UnsupportedInteger { source_ordinal: usize, property: usize },
}
#[derive(Debug, PartialEq)]
pub struct Graph<'a> {
    pub raw: &'a str,
    /// Dependencies precede consumers. Node indices refer to this order.
    pub nodes: Vec<Node>,
    pub labels: Vec<Label>,
    pub output: Input,
    pub diagnostics: Vec<Diagnostic>,
}

fn poll(keep: &dyn Fn() -> bool) -> Result<()> {
    if keep() { Ok(()) } else { Err(crate::Error::Cancelled.into()) }
}

fn charge_growth(budget: &mut Budget, old: usize, new: usize, unit: usize) -> Result<()> {
    budget.retained =
        new.checked_sub(old).and_then(|n| n.checked_mul(unit)).and_then(|n| budget.retained.checked_sub(n)).ok_or(Error::Limit(Limit::Storage))?;
    Ok(())
}

fn reserve<T>(items: &mut Vec<T>, extra: usize, budget: &mut Budget) -> Result<()> {
    let wanted = items.len().checked_add(extra).ok_or(Error::Limit(Limit::Storage))?;
    if items.capacity() < wanted {
        let target = wanted.max(items.capacity().saturating_mul(2));
        charge_growth(budget, items.capacity(), target, size_of::<T>())?;
        items.try_reserve_exact(target - items.len()).map_err(|_| Error::Limit(Limit::Storage))?;
        charge_growth(budget, target, items.capacity(), size_of::<T>())?;
    }
    Ok(())
}

fn append<T>(items: &mut Vec<T>, item: T, budget: &mut Budget) -> Result<()> {
    reserve(items, 1, budget)?;
    items.push(item);
    Ok(())
}

fn character(text: &mut String, ch: char, budget: &mut Budget) -> Result<()> {
    let wanted = text.len() + ch.len_utf8();
    if wanted > text.capacity() {
        let target = wanted.max(text.capacity().saturating_mul(2));
        charge_growth(budget, text.capacity(), target, 1)?;
        text.try_reserve_exact(target - text.len()).map_err(|_| Error::Limit(Limit::Storage))?;
        charge_growth(budget, target, text.capacity(), 1)?;
    }
    text.push(ch);
    Ok(())
}

/// Parse a bounded graph without executing it. The original string remains
/// borrowed and every property keeps its shell-decoded spelling.
pub fn parse<'a>(raw: &'a str, declarations: &[Operation<'_>], budget: &mut Budget, keep_going: &dyn Fn() -> bool) -> Result<Graph<'a>> {
    let before = budget.retained;
    let result = (|| {
        poll(keep_going)?;
        if raw.len() > MAX_BYTES {
            return Err(invalid("invalid graph length"));
        }
        budget.work.charge(raw.len().max(1))?;
        if raw.contains('\0') {
            return Err(invalid("invalid graph length or embedded NUL"));
        }
        let mut reader = Decoder {
            tokens: tokenize(raw, budget, keep_going)?,
            cursor: 0,
            declarations,
            budget,
            keep_going,
            nodes: Vec::new(),
            labels: Vec::new(),
            label_sources: Vec::new(),
            diagnostics: Vec::new(),
            source_nodes: 0,
            assignments: 0,
        };
        let output = reader.chain(0)?;
        poll(keep_going)?;
        Ok(Graph { raw, nodes: reader.nodes, labels: reader.labels, output, diagnostics: reader.diagnostics })
    })();
    match &result {
        Ok(graph) => budget.retained = before.saturating_sub(graph.retained_bytes()),
        Err(Error::Source(crate::Error::Cancelled)) => (),
        Err(_) => budget.retained = before,
    }
    result
}

impl Graph<'_> {
    // Release the transient token arena, deferred label indexes and any
    // superseded literals. Only capacities owned by the result remain billed.
    fn retained_bytes(&self) -> usize {
        let mut total = self.nodes.capacity() * size_of::<Node>()
            + self.labels.capacity() * size_of::<Label>()
            + self.diagnostics.capacity() * size_of::<Diagnostic>();
        for node in &self.nodes {
            total += node.operation.capacity() + node.properties.capacity() * size_of::<Property>();
            for field in &node.properties {
                total += field.name.capacity() + field.literal.capacity();
            }
        }
        total + self.labels.iter().map(|label| label.name.capacity()).sum::<usize>()
    }
}

// A label can appear before a node's auxiliary chains. Its source number
// stays pending until those chains have produced all of the node's inputs.
struct Decoder<'s, 'b> {
    tokens: Vec<Token>,
    cursor: usize,
    declarations: &'s [Operation<'s>],
    budget: &'b mut Budget,
    keep_going: &'b dyn Fn() -> bool,
    nodes: Vec<Node>,
    labels: Vec<Label>,
    label_sources: Vec<Option<usize>>,
    diagnostics: Vec<Diagnostic>,
    source_nodes: usize,
    assignments: usize,
}

fn short_name(name: &str) -> &str {
    name.strip_prefix("gegl:").unwrap_or(name)
}

fn compare(a: &str, b: &str, budget: &mut Budget) -> Result<bool> {
    budget.work.charge(a.len().min(b.len()) + 1)?;
    Ok(a == b)
}

impl<'s> Decoder<'s, '_> {
    fn operation(&mut self, name: &str) -> Result<Option<Operation<'s>>> {
        let mut alias = None;
        let local = short_name(name);
        let allow_alias = !local.contains(':');
        for (i, op) in self.declarations.iter().enumerate() {
            if i % 64 == 0 {
                poll(self.keep_going)?;
            }
            if compare(name, op.name, self.budget)? {
                return Ok(Some(*op));
            }
            if alias.is_none() && allow_alias && compare(local, short_name(op.name), self.budget)? {
                alias = Some(*op);
            }
        }
        Ok(alias)
    }

    fn assignment(&self) -> Option<&str> {
        match (self.tokens.get(self.cursor), self.tokens.get(self.cursor + 1)) {
            (Some(Token::Word(key)), Some(Token::Equal)) => Some(key),
            _ => None,
        }
    }

    fn word(&mut self) -> Result<String> {
        let Some(Token::Word(value)) = self.tokens.get_mut(self.cursor) else {
            return Err(invalid("expected graph word"));
        };
        self.cursor += 1;
        Ok(std::mem::take(value))
    }

    fn label(&mut self, input: Input, pending: Option<usize>) -> Result<()> {
        self.cursor += 2;
        let name = self.word()?;
        if name.is_empty() || self.find_label(&name)?.is_some() {
            return Err(invalid("empty or duplicate graph label"));
        }
        append(&mut self.labels, Label { name, input }, self.budget)?;
        append(&mut self.label_sources, pending, self.budget)
    }

    fn find_label(&mut self, name: &str) -> Result<Option<usize>> {
        for (i, label) in self.labels.iter().enumerate() {
            if i % 64 == 0 {
                poll(self.keep_going)?;
            }
            if compare(name, &label.name, self.budget)? {
                return Ok(Some(i));
            }
        }
        Ok(None)
    }

    fn chain(&mut self, depth: usize) -> Result<Input> {
        if depth > MAX_DEPTH {
            return Err(invalid("too many nested graph inputs"));
        }
        let mut current = (depth == 0).then_some(Input::Source);
        loop {
            poll(self.keep_going)?;
            match self.tokens.get(self.cursor) {
                Some(Token::Close) if depth != 0 => {
                    self.cursor += 1;
                    return current.ok_or_else(|| invalid("empty auxiliary graph"));
                }
                None if depth == 0 => return Ok(current.unwrap_or(Input::Source)),
                Some(Token::Word(_)) => (),
                _ => return Err(invalid("unbalanced graph brackets")),
            }
            match self.assignment() {
                Some("id") => self.label(current.ok_or_else(|| invalid("graph label without input"))?, None)?,
                Some("ref") => {
                    self.cursor += 2;
                    let name = self.word()?;
                    let index = self.find_label(&name)?.ok_or_else(|| invalid("undefined graph label"))?;
                    if self.label_sources[index].is_some() {
                        return Err(invalid("cyclic graph reference"));
                    }
                    current = Some(self.labels[index].input);
                }
                Some(_) => {
                    let Some(Input::Node(n)) = current else {
                        return Err(invalid("assignment without a graph operation"));
                    };
                    let ordinal = self.nodes[n].source_ordinal;
                    let declaration = self.declarations_for_node(n)?;
                    let mut properties = std::mem::take(&mut self.nodes[n].properties);
                    self.properties(&mut properties, declaration, ordinal, None)?;
                    self.nodes[n].properties = properties;
                }
                None => {
                    let operation = self.word()?;
                    if operation.is_empty() || self.source_nodes >= MAX_NODES {
                        return Err(invalid("empty operation or too many graph nodes"));
                    }
                    let source_ordinal = self.source_nodes;
                    self.source_nodes += 1;
                    let declaration = self.operation(&operation)?;
                    if declaration.is_none() {
                        append(&mut self.diagnostics, Diagnostic::UnknownOperation { source_ordinal }, self.budget)?;
                    }
                    let mut properties = Vec::new();
                    self.properties(&mut properties, declaration, source_ordinal, Some(depth))?;
                    let target = Input::Node(self.nodes.len());
                    append(&mut self.nodes, Node { source_ordinal, operation, input: current, properties }, self.budget)?;
                    self.budget.work.charge(self.labels.len())?;
                    for (label, pending) in self.labels.iter_mut().zip(&mut self.label_sources) {
                        if *pending == Some(source_ordinal) {
                            label.input = target;
                            *pending = None;
                        }
                    }
                    current = Some(target);
                }
            }
        }
    }

    fn declarations_for_node(&mut self, index: usize) -> Result<Option<Operation<'s>>> {
        let name = std::mem::take(&mut self.nodes[index].operation);
        let schema = self.operation(&name);
        self.nodes[index].operation = name;
        schema
    }

    fn properties(
        &mut self,
        props: &mut Vec<Property>,
        declaration: Option<Operation<'s>>,
        source_ordinal: usize,
        depth: Option<usize>,
    ) -> Result<()> {
        while let Some(key) = self.assignment() {
            match key {
                "ref" => break,
                "id" if depth.is_some() => {
                    self.label(Input::Source, Some(source_ordinal))?;
                    continue;
                }
                "id" => break,
                "" => return Err(invalid("missing graph field name")),
                _ => (),
            }
            poll(self.keep_going)?;
            self.assignments += 1;
            if self.assignments > MAX_ARGUMENTS {
                return Err(invalid("too many graph properties"));
            }
            let name = self.word()?;
            self.cursor += 1;
            let mut kind = None;
            for (i, field) in declaration.map_or(&[][..], |op| op.fields).iter().enumerate() {
                if i % 64 == 0 {
                    poll(self.keep_going)?;
                }
                if compare(&name, field.name, self.budget)? {
                    kind = Some(field.kind);
                    break;
                }
            }
            let mut property = props.len();
            for (i, previous) in props.iter().enumerate() {
                if compare(&name, &previous.name, self.budget)? {
                    if depth.is_some() || matches!(previous.value, Value::Input(_)) {
                        return Err(invalid("duplicate or structural graph property"));
                    }
                    property = i;
                    break;
                }
            }
            let (literal, value) = if matches!(self.tokens.get(self.cursor), Some(Token::Open)) {
                let level = depth.ok_or_else(|| invalid("cannot add graph dependency through reference"))?;
                if !matches!(kind, None | Some(FieldType::Input)) {
                    return Err(invalid("graph block on a scalar field"));
                }
                self.cursor += 1;
                (String::new(), Value::Input(self.chain(level + 1)?))
            } else {
                let literal = self.word()?;
                let value = typed_value(&literal, kind, self.budget, self.keep_going)?;
                (literal, value)
            };
            poll(self.keep_going)?;
            if property < props.len() {
                self.budget.work.charge(self.diagnostics.len())?;
                self.diagnostics.retain(|diagnostic| match *diagnostic {
                    Diagnostic::UnsupportedInteger { source_ordinal: s, property: p }
                    | Diagnostic::UnknownProperty { source_ordinal: s, property: p } => (s, p) != (source_ordinal, property),
                    Diagnostic::UnknownOperation { .. } => true,
                });
            }
            if kind.is_none() {
                append(&mut self.diagnostics, Diagnostic::UnknownProperty { source_ordinal, property }, self.budget)?;
            } else if value == Value::Unknown {
                append(&mut self.diagnostics, Diagnostic::UnsupportedInteger { source_ordinal, property }, self.budget)?;
            }
            let record = Property { name, literal, value };
            if property == props.len() {
                append(props, record, self.budget)?;
            } else {
                props[property] = record;
            }
        }
        Ok(())
    }
}
