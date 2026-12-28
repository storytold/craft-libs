//! Value processors round each product before the next addition and use
//! ordinary binary32 division, including for vector components.
use super::{GpuBindingStep, Program, ValueType, lanes, value_type};

// Trace a direct uniform or one of its swizzles without executing the program
fn source_lane(program: &Program, index: usize, lane: usize) -> Option<(usize, usize)> {
    let op = program.instructions.get(index)?;
    if !op.definition.id.starts_with("swizzle") {
        return Some((index, lane));
    }

    let settings = op.value.as_ref().map(value_type::integers).transpose().ok()?.unwrap_or([0; 4]);
    let source = *op.inputs.first()?;
    let component = usize::try_from(*settings.get(lane)?).ok()?;
    let width = lanes(ValueType::from_code(program.instructions.get(source)?.type_code)?)?;
    (component < width).then_some((source, component))
}

// Folding a product of two fixed dimensions is safe before floor or ceil
// only if the product cannot be flushed to zero on the device
pub(super) fn normal_product(program: &Program, inputs: &[usize]) -> bool {
    let constant = |index: usize| {
        let op = program.instructions.get(index)?;
        if ValueType::from_code(op.type_code)? != ValueType::Float {
            return None;
        }
        let (source, lane) = source_lane(program, index, 0)?;
        let source = program.instructions.get(source)?;
        let value = value_type::floats(source.value.as_ref()?).ok()?[lane];
        (source.definition.id.starts_with("const_") && value.is_normal()).then_some(value)
    };
    matches!(inputs, [a, b] if constant(*a).zip(constant(*b)).is_some_and(|(x, y)| (x * y).is_normal()))
}

pub(super) fn minimum_divisor(program: &Program, steps: &[GpuBindingStep], uniforms: &[[f32; 4]], index: usize) -> Option<f32> {
    let width = lanes(ValueType::from_code(program.instructions.get(index)?.type_code)?)?;
    let mut minimum = f32::MAX;
    for lane in 0..width {
        let (source, component) = source_lane(program, index, lane)?;
        let GpuBindingStep::Uniform { slot, first, end } = *steps.get(source)? else { return None };
        let row = uniforms.get(slot.checked_sub(1)?)?;
        let value = row.get(usize::from(first)..usize::from(end))?.get(component)?.abs();
        if !value.is_normal() {
            return None;
        }
        minimum = minimum.min(value);
    }
    Some(minimum)
}

pub(super) fn expression(
    id: &str,
    kind: ValueType,
    inputs: &[ValueType],
    read: impl Fn(usize) -> Option<String>,
    literal: bool,
) -> Option<(String, GpuBindingStep)> {
    use ValueType::Float;
    let width = lanes(kind)?;
    let lane = |slot: usize, channel: usize| {
        let name = read(slot)?;
        Some(if inputs.get(slot)? == &Float { name } else { format!("{name}.{}", "xyzw".chars().nth(channel)?) })
    };
    let vector = |component: &dyn Fn(usize) -> Option<String>| {
        if width == 1 {
            return component(0);
        }
        let parts = (0..width).map(component).collect::<Option<Vec<_>>>()?;
        Some(format!("vec{width}f({})", parts.join(", ")))
    };
    Some(match (id, inputs) {
        ("div", [a, b]) if *a == kind && *b == kind && !literal => (
            vector(&|i| Some(format!("value_flush1(pattern_divide(value_flush1({}), {}))", lane(0, i)?, lane(1, i)?)))?,
            GpuBindingStep::ValueDivision,
        ),
        ("sqrt", [a]) if *a == kind => (vector(&|i| Some(format!("value_sqrt({}, {literal})", lane(0, i)?)))?, GpuBindingStep::SquareRoot),
        ("log" | "log2", [a]) if *a == kind => {
            (vector(&|i| Some(format!("value_log({}, {})", lane(0, i)?, id == "log2")))?, GpuBindingStep::Logarithm)
        }
        ("lerp", [a, b, t]) if *a == kind && *b == kind && (*t == kind || *t == Float) => (
            vector(&|i| Some(format!("{} + pattern_product({} - {}, {})", lane(0, i)?, lane(1, i)?, lane(0, i)?, lane(2, i)?)))?,
            GpuBindingStep::Interpolation,
        ),
        ("dot", [a, b]) if *a == *b && kind == Float => {
            let count = lanes(*a)?;
            let mut sum = String::from("-0.0");
            for i in 0..count {
                sum = format!("({sum} + pattern_product({}, {}))", lane(0, i)?, lane(1, i)?);
            }
            (sum, GpuBindingStep::Dot(count))
        }
        _ => return None,
    })
}
