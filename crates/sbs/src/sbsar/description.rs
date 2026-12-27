//! The XML description of a compiled assembly.

use super::{Assembly, Choice, Error, Graph, Group, Input, InputGui, Limits, Output, Preset, PresetValue, Usage, Value, ValueType};
use crate::xml::{child_element, children_named};
use roxmltree::Node;
use std::collections::HashSet;

/// Read the description at `path` of the archive. The archive reader has already applied [`Limits::description_bytes`].
pub(super) fn read(path: &str, bytes: &[u8], limits: &Limits) -> Result<Assembly, Error> {
    assembly(path, bytes, limits).map_err(|reason| Error::Description { path: path.to_string(), reason })
}

fn assembly(path: &str, bytes: &[u8], limits: &Limits) -> Result<Assembly, String> {
    let text = std::str::from_utf8(bytes).map_err(|error| error.to_string())?;
    // Descriptions start with a document type that names a DTD. Entities could make a small file expand to a large one.
    // A declaration is refused anywhere in the text, comments included.
    if text.contains("<!ENTITY") {
        return Err("the text contains an entity declaration".into());
    }
    let options = roxmltree::ParsingOptions { allow_dtd: true, nodes_limit: limits.description_nodes, ..roxmltree::ParsingOptions::default() };
    let document = roxmltree::Document::parse_with_options(text, options).map_err(|error| error.to_string())?;
    let root = document.root_element();
    if root.tag_name().name() != "sbsdescription" {
        return Err("the root element is not <sbsdescription>".into());
    }
    Ok(Assembly {
        path: path.to_string(),
        format_version: required(root, "formatversion")?,
        uid: number(root, "asmuid")?,
        global_inputs: child_element(root, "global").map_or(Ok(Vec::new()), inputs)?,
        graphs: list(root, "graphs", "graph", graph)?,
    })
}

/// Read each `item` element inside the `container` child of `node`.
fn list<T>(node: Node<'_, '_>, container: &str, item: &str, read: fn(Node<'_, '_>) -> Result<T, String>) -> Result<Vec<T>, String> {
    child_element(node, container).map_or(Ok(Vec::new()), |container| children_named(container, item).map(read).collect())
}

fn graph(node: Node<'_, '_>) -> Result<Graph, String> {
    Ok(Graph {
        url: required(node, "pkgurl")?,
        label: text(node, "label").unwrap_or_default(),
        description: text(node, "description"),
        category: text(node, "category"),
        keywords: text(node, "keywords"),
        author: text(node, "author"),
        author_url: text(node, "authorurl"),
        user_data: text(node, "userdata"),
        graph_type: text(node, "graphtype"),
        physical_size: text(node, "physicalsize"),
        icon: text(node, "icon"),
        primary_input: text(node, "primaryinput"),
        hidden_in_library: attribute(node, "hideinlibrary") == Some("on"),
        groups: list(node, "guigroups", "guigroup", group)?,
        inputs: inputs(node)?,
        outputs: outputs(node)?,
        presets: list(node, "sbspresets", "sbspreset", preset)?,
    })
}

fn inputs(node: Node<'_, '_>) -> Result<Vec<Input>, String> {
    let inputs = list(node, "inputs", "input", input)?;
    unique_uids("input", inputs.iter().map(|input| input.uid))?;
    Ok(inputs)
}

fn outputs(node: Node<'_, '_>) -> Result<Vec<Output>, String> {
    let outputs = list(node, "outputs", "output", output)?;
    unique_uids("output", outputs.iter().map(|output| output.uid))?;
    Ok(outputs)
}

/// Refuse a list in which two `item` elements have the same uid.
fn unique_uids(item: &str, uids: impl Iterator<Item = u32>) -> Result<(), String> {
    let mut seen = HashSet::new();
    for uid in uids {
        if !seen.insert(uid) {
            return Err(format!("more than one <{item}> has the uid {uid}"));
        }
    }
    Ok(())
}

fn group(node: Node<'_, '_>) -> Result<Group, String> {
    Ok(Group { identifier: required(node, "identifier")?, label: text(node, "label").unwrap_or_default() })
}

fn input(node: Node<'_, '_>) -> Result<Input, String> {
    let value_type = value_type(node)?.ok_or_else(|| missing(node, "type"))?;
    Ok(Input {
        uid: number(node, "uid")?.ok_or_else(|| missing(node, "uid"))?,
        identifier: required(node, "identifier")?,
        value_type,
        default: attribute(node, "default").map(|_| value(node, "default", value_type)).transpose()?,
        alters: match attribute(node, "alteroutputs") {
            None | Some("") => Vec::new(),
            Some(uids) => uids.split(',').map(|uid| uid.trim().parse().map_err(|_| invalid(node, "alteroutputs"))).collect::<Result<_, _>>()?,
        },
        gui: child_element(node, "inputgui").map(|gui| input_gui(gui, value_type)).transpose()?,
    })
}

fn input_gui(node: Node<'_, '_>, value_type: ValueType) -> Result<InputGui, String> {
    let mut gui = InputGui {
        widget: text(node, "widget"),
        label: text(node, "label").unwrap_or_default(),
        group: text(node, "group"),
        description: text(node, "description"),
        visible_if: text(node, "visibleif"),
        state: text(node, "state"),
        shown_as: text(node, "showas"),
        usages: usages(node)?,
        choices: list(node, "guicombobox", "guicomboboxitem", choice)?,
        ..InputGui::default()
    };
    if let Some(range) = child_element(node, "guislider").or_else(|| child_element(node, "guiangle")) {
        gui.min = bound(range, "min", value_type)?;
        gui.max = bound(range, "max", value_type)?;
        gui.step = match floats(range, "step")?.as_slice() {
            [] => None,
            [step] => Some(*step),
            _ => return Err(invalid(range, "step")),
        };
        gui.clamp = attribute(range, "clamp") == Some("on");
        gui.unit = text(range, "unit");
        gui.labels = labels(range);
    }
    if let Some(button) = child_element(node, "guibutton") {
        gui.labels = labels(button);
    }
    if let Some(image) = child_element(node, "guiimage") {
        gui.color_type = text(image, "colortype");
        let usages = usages(image)?;
        if !usages.is_empty() {
            gui.usages = usages;
        }
    }
    Ok(gui)
}

/// Read the limit `name` of a slider or an angle: nothing, one number for all components, or one for each.
/// A type without a known number of components takes any count.
fn bound(node: Node<'_, '_>, name: &str, value_type: ValueType) -> Result<Vec<f32>, String> {
    let numbers = floats(node, name)?;
    match components(value_type) {
        Some(count) if numbers.len() > 1 && numbers.len() != count => Err(invalid(node, name)),
        _ => Ok(numbers),
    }
}

fn labels(node: Node<'_, '_>) -> Vec<String> {
    let labels = ["label0", "label1", "label2", "label3"].map(|name| attribute(node, name));
    let end = labels.iter().rposition(Option::is_some).map_or(0, |index| index + 1);
    labels[..end].iter().map(|label| label.unwrap_or_default().to_string()).collect()
}

fn choice(node: Node<'_, '_>) -> Result<Choice, String> {
    let value = attribute(node, "value").ok_or_else(|| missing(node, "value"))?;
    Ok(Choice { value: value.trim().parse().map_err(|_| invalid(node, "value"))?, text: text(node, "text").unwrap_or_default() })
}

fn usages(node: Node<'_, '_>) -> Result<Vec<Usage>, String> {
    list(node, "channels", "channel", |channel| {
        Ok(Usage { name: required(channel, "names")?, components: text(channel, "components"), color_space: text(channel, "colorspace") })
    })
}

fn output(node: Node<'_, '_>) -> Result<Output, String> {
    let gui = child_element(node, "outputgui");
    let gui_text = |name| gui.and_then(|gui| text(gui, name));
    Ok(Output {
        uid: number(node, "uid")?.ok_or_else(|| missing(node, "uid"))?,
        identifier: required(node, "identifier")?,
        value_type: value_type(node)?,
        format: number(node, "format")?,
        width: number(node, "width")?,
        height: number(node, "height")?,
        dynamic_size: attribute(node, "dynamicsize") == Some("yes"),
        label: gui_text("label"),
        group: gui_text("group"),
        visible_if: gui_text("visibleif"),
        usages: gui.map_or(Ok(Vec::new()), usages)?,
    })
}

fn preset(node: Node<'_, '_>) -> Result<Preset, String> {
    let values = children_named(node, "presetinput").map(preset_value).collect::<Result<_, _>>()?;
    Ok(Preset { label: text(node, "label").unwrap_or_default(), values })
}

fn preset_value(node: Node<'_, '_>) -> Result<PresetValue, String> {
    let value_type = value_type(node)?.ok_or_else(|| missing(node, "type"))?;
    Ok(PresetValue {
        uid: number(node, "uid")?.ok_or_else(|| missing(node, "uid"))?,
        identifier: required(node, "identifier")?,
        value_type,
        value: value(node, "value", value_type)?,
    })
}

fn value_type(node: Node<'_, '_>) -> Result<Option<ValueType>, String> {
    Ok(number(node, "type")?.map(|number| match number {
        0 => ValueType::Float,
        1 => ValueType::Float2,
        2 => ValueType::Float3,
        3 => ValueType::Float4,
        4 => ValueType::Integer,
        5 => ValueType::Image,
        6 => ValueType::Text,
        8 => ValueType::Integer2,
        other => ValueType::Other(other),
    }))
}

/// The number of components of a numeric type.
fn components(value_type: ValueType) -> Option<usize> {
    match value_type {
        ValueType::Float | ValueType::Integer => Some(1),
        ValueType::Float2 | ValueType::Integer2 => Some(2),
        ValueType::Float3 => Some(3),
        ValueType::Float4 => Some(4),
        ValueType::Image | ValueType::Text | ValueType::Other(_) => None,
    }
}

/// Read the value in the attribute `name`, with as many components as its type has.
fn value(node: Node<'_, '_>, name: &str, value_type: ValueType) -> Result<Value, String> {
    let text = attribute(node, name).ok_or_else(|| missing(node, name))?;
    let Some(count) = components(value_type) else { return Ok(Value::Text(text.to_string())) };
    if text.split(',').count() != count {
        return Err(invalid(node, name));
    }
    if matches!(value_type, ValueType::Integer | ValueType::Integer2) {
        let numbers = text.split(',').map(|number| number.trim().parse().map_err(|_| invalid(node, name)));
        Ok(Value::Integers(numbers.collect::<Result<_, _>>()?))
    } else {
        Ok(Value::Floats(floats(node, name)?))
    }
}

/// The finite numbers of a list separated by commas. A missing attribute gives none.
fn floats(node: Node<'_, '_>, name: &str) -> Result<Vec<f32>, String> {
    let Some(text) = attribute(node, name) else { return Ok(Vec::new()) };
    let numbers = text.split(',').map(|number| number.trim().parse::<f32>().ok().filter(|number| number.is_finite()));
    numbers.collect::<Option<_>>().ok_or_else(|| invalid(node, name))
}

fn number(node: Node<'_, '_>, name: &str) -> Result<Option<u32>, String> {
    attribute(node, name).map(|text| text.trim().parse().map_err(|_| invalid(node, name))).transpose()
}

/// The attribute `name`, in any letter case.
fn attribute<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attributes().find(|attribute| attribute.name().eq_ignore_ascii_case(name)).map(|attribute| attribute.value())
}

/// The attribute `name`, unless it is empty.
fn text(node: Node<'_, '_>, name: &str) -> Option<String> {
    attribute(node, name).filter(|text| !text.is_empty()).map(str::to_string)
}

fn required(node: Node<'_, '_>, name: &str) -> Result<String, String> {
    attribute(node, name).map(str::to_string).ok_or_else(|| missing(node, name))
}

fn missing(node: Node<'_, '_>, name: &str) -> String {
    format!("<{}> has no {name}", node.tag_name().name())
}

fn invalid(node: Node<'_, '_>, name: &str) -> String {
    format!("the {name} of <{}> {:?} is not valid", node.tag_name().name(), attribute(node, "identifier").unwrap_or_default())
}
