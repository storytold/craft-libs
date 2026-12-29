use craft_material_document::ValueType;

/// The type an open input reads. `declared` is the node's own type code, and `connected` holds the type
/// of the source of each wired slot. The compiler and `node_types` both use it, so they agree.
pub(super) fn value_type(operation: &str, names: &[&str], slot: usize, declared: u32, connected: &[Option<u32>]) -> ValueType {
    let input_name = names.get(slot).copied().unwrap_or_default();
    if matches!(input_name, "cond" | "condition") || matches!(operation, "and" | "or" | "not") {
        return ValueType::Boolean;
    }

    // Only a port that carries the result can lend its type. A factor, a condition or a discarded value cannot.
    let shared = names.iter().zip(connected).filter(|(name, _)| carries_value(operation, name)).find_map(|(_, kind)| *kind);
    let sibling_type_code = connected.get(usize::from(slot == 0)).copied().flatten();

    if operation == "dot" {
        return sibling_type_code
            .and_then(ValueType::from_code)
            .filter(|kind| matches!(kind, ValueType::Float | ValueType::Float2 | ValueType::Float3 | ValueType::Float4))
            .unwrap_or(ValueType::Float2);
    }

    if matches!(operation, "samplelum" | "samplecol" | "atan2") {
        return ValueType::Float2;
    }

    if operation == "cartesian" || matches!((operation, input_name), ("mulscalar", "scalar") | ("lerp", "x")) {
        return ValueType::Float;
    }

    let component_count = operation.chars().last().and_then(|character| character.to_digit(10)).unwrap_or(1);
    if operation.starts_with("tofloat") {
        return numeric_type(true, component_count);
    }

    if operation.starts_with("toint") {
        return numeric_type(false, component_count);
    }

    if operation.contains("swizzle") {
        return numeric_type(operation.starts_with('i'), 1);
    }

    if operation.contains("vector") {
        let sibling_width = sibling_type_code.and_then(ValueType::from_code).map(|kind| match kind {
            ValueType::Integer2 | ValueType::Float2 => 2,
            ValueType::Integer3 | ValueType::Float3 => 3,
            ValueType::Integer4 | ValueType::Float4 => 4,
            _ => 1,
        });
        let width = sibling_width.map_or(if input_name == "componentslast" { 1 } else { component_count.saturating_sub(1) }, |width| {
            component_count.saturating_sub(width)
        });
        return numeric_type(operation.starts_with('i'), width);
    }

    // A vector factor of an interpolation has to match its operands, so it is the last hint for them
    let factor = connected.get(2).copied().flatten().filter(|_| operation == "lerp");
    shared.and_then(ValueType::from_code).or(ValueType::from_code(declared)).or(factor.and_then(ValueType::from_code)).unwrap_or(ValueType::Float)
}

fn carries_value(operation: &str, input_name: &str) -> bool {
    !matches!(
        (operation, input_name),
        ("ifelse", "condition") | ("mulscalar", "scalar") | ("lerp", "x") | ("sequence", "seqin") | ("while", "init" | "cond")
    )
}

fn numeric_type(is_integer: bool, component_count: u32) -> ValueType {
    match (is_integer, component_count) {
        (true, 2) => ValueType::Integer2,
        (true, 3) => ValueType::Integer3,
        (true, 4) => ValueType::Integer4,
        (true, _) => ValueType::Integer,
        (false, 2) => ValueType::Float2,
        (false, 3) => ValueType::Float3,
        (false, 4) => ValueType::Float4,
        (false, _) => ValueType::Float,
    }
}
