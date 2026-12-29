use super::{
    BTreeMap, EvaluationContext, GpuBindingStep, GpuFunction, GpuFunctionBinding, Kind, OutputFormat, Program, ProgramKey, Value, ValueType,
    value_type,
};
use crate::function::operation;
use std::fmt::Write;

/// Shader and binding layout only. Every dispatch rechecks the bounds that
/// protect image coordinates and arithmetic against non-finite results.
pub(super) struct GpuProgram {
    pub source: std::sync::Arc<str>,
    pub uniforms: usize,
    pub bindings: Vec<GpuFunctionBinding>,
    pub kind: ValueType,
    pub steps: Vec<GpuBindingStep>,
}

impl GpuProgram {
    pub fn key(
        program: &Program,
        value_scope: bool,
        images: &[Option<([u32; 2], Kind)>],
        resident: &BTreeMap<&str, (ValueType, f32)>,
        pixel_color: Option<bool>,
        exact_pixel_key: impl FnOnce() -> Option<ProgramKey>,
    ) -> Option<ProgramKey> {
        // Calls and fused sums can depend on linked bodies, literal coefficients and the pixel branch plan
        let exact = !value_scope && program.instructions.iter().any(|op| op.call.is_some() || op.pixel_product_sum.is_some());
        let mut key = if exact { exact_pixel_key()? } else { ProgramKey::shader(program, !value_scope, resident)? };
        key.word(u32::from(value_scope))?;
        key.word(pixel_color.map_or(0, |color| u32::from(color) + 1))?;
        key.length(images.len())?;
        for image in images {
            key.word(image.map_or(0, |(_, kind)| u32::from(kind == Kind::Color) + 1))?;
        }
        if exact {
            key.length(resident.len())?;
            for (name, &(kind, _)) in resident {
                key.text(name)?;
                key.word(kind as u32)?;
            }
        }

        // Keep the two encodings disjoint even if their preceding bytes happen to match
        key.word(u32::from(exact))?;
        Some(key)
    }

    pub fn cache_bytes(&self) -> usize {
        let names = self
            .bindings
            .iter()
            .map(|binding| match binding {
                GpuFunctionBinding::Image(_) => 0,
                GpuFunctionBinding::Value(name) => name.capacity(),
            })
            .sum::<usize>();
        size_of::<Self>()
            + self.source.len()
            + self.bindings.capacity() * size_of::<GpuFunctionBinding>()
            + names
            + self.steps.capacity() * size_of::<GpuBindingStep>()
    }

    #[allow(clippy::cognitive_complexity, reason = "one bound for each kind of step, moved as is from MaterialCraft")]
    pub fn bind(
        &self,
        program: &Program,
        frame: &EvaluationContext<'_>,
        images: &[Option<([u32; 2], Kind)>],
        resident: &BTreeMap<&str, (ValueType, f32)>,
    ) -> Option<GpuFunction> {
        let mut bindings = self.bindings.clone();
        let mut uniforms = Vec::with_capacity(self.uniforms);
        let mut bounds: Vec<f32> = Vec::with_capacity(self.steps.len());
        for (op, &step) in program.instructions.iter().zip(&self.steps) {
            let input = |slot: usize| bounds.get(*op.inputs.get(slot)?).copied();
            let magnitude = match step {
                GpuBindingStep::Position | GpuBindingStep::Boolean => 1.0,
                GpuBindingStep::PixelDivision => f32::MAX,
                GpuBindingStep::Normalize => {
                    if input(0)? > (f32::MAX / 4.0).sqrt() {
                        return None;
                    }

                    1.000_001
                }
                GpuBindingStep::Resident(slot) => {
                    let Some(Value::Text(current)) = &op.value else { return None };
                    let GpuFunctionBinding::Value(name) = bindings.get_mut(slot)? else { return None };
                    let &(kind, bound) = resident.get(current.as_str())?;
                    if kind as u32 != op.type_code {
                        return None;
                    }

                    name.clone_from(current);
                    bound
                }
                GpuBindingStep::Uniform { slot, first, end } => {
                    if first == 0 {
                        uniforms.push([0.0; 4]);
                    }
                    let row = uniforms.get_mut(slot.checked_sub(1)?)?;
                    let target = row.get_mut(usize::from(first)..usize::from(end))?;
                    let value =
                        operation::evaluate(op, &[], &mut BTreeMap::new(), &mut crate::random::FunctionRandom::default(), frame, None, None).ok()?;
                    match value {
                        Value::Int(value) => {
                            // The float uniform must preserve every integer bit used by comparisons
                            if value.unsigned_abs() > 1 << f32::MANTISSA_DIGITS {
                                return None;
                            }

                            *target.first_mut()? = value as f32;
                            (value as f32).abs()
                        }
                        Value::Bool(value) => {
                            *target.first_mut()? = f32::from(value);
                            1.0
                        }
                        value => {
                            let components = value_type::floats(&value).ok()?;
                            if components.iter().any(|v| !v.is_finite() || v.is_subnormal()) {
                                return None;
                            }

                            target.copy_from_slice(components.get(..target.len())?);
                            components.into_iter().map(f32::abs).fold(0.0, f32::max)
                        }
                    }
                }
                GpuBindingStep::Sample { image, dimensions } => {
                    if !matches!(frame.scope, super::FunctionScope::PixelProcessor | super::FunctionScope::ValueProcessor) {
                        return None;
                    }

                    let (size, kind) = images.get(image).copied().flatten()?;
                    let longest_side = size[0].max(size[1]);
                    if input(0)? > f32::MAX / craft_texture::MAX_SIDE.max(longest_side) as f32 || !size.into_iter().all(u32::is_power_of_two) {
                        return None;
                    }

                    // Color buffers hold 16-bit channels, and the filter flushes products that a floating-point image keeps
                    if !matches!(frame.image_formats.get(image), Some(OutputFormat::U8 | OutputFormat::U16 | OutputFormat::Inherit)) {
                        return None;
                    }

                    if dimensions {
                        uniforms.push([size[0] as f32, size[1] as f32, f32::from(kind == Kind::Color), 0.0]);
                    }
                    if frame.scope == super::FunctionScope::PixelProcessor {
                        // Pixel samplers read normalized device texels using signed 32-bit addresses
                        if input(0)? >= i32::MAX as f32 / longest_side as f32 {
                            return None;
                        }

                        bounds.push(1.0);
                        continue;
                    }

                    let maximum = match frame.image_formats.get(image) {
                        Some(OutputFormat::U8) => 255.0_f32,
                        Some(OutputFormat::U16) => 65535.0,
                        _ => 0.0,
                    };
                    uniforms.push([maximum, if maximum == 0.0 { 0.0 } else { maximum.recip() }, 0.0, 0.0]);
                    1.000_001
                }
                GpuBindingStep::Forward => input(0)?,
                GpuBindingStep::RoundOutward => input(0)?.ceil(),
                GpuBindingStep::ValueDivision => {
                    let divisor = super::gpu_value_math::minimum_divisor(program, &self.steps, &uniforms, *op.inputs.get(1)?)?;
                    (input(0)? / divisor).next_up()
                }
                GpuBindingStep::SquareRoot => input(0)?.sqrt().next_up(),
                // A finite normal float has a binary exponent between -126 and 127
                GpuBindingStep::Logarithm => 128.0,
                GpuBindingStep::Dot(width) => {
                    let product = (input(0)? * input(1)?).next_up();
                    (1..width).fold(product, |sum, _| (sum + product).next_up())
                }
                GpuBindingStep::Interpolation => {
                    let delta = (input(0)? + input(1)?).next_up();
                    (input(0)? + (delta * input(2)?).next_up()).next_up()
                }
                GpuBindingStep::Maximum(left, right) => input(left)?.max(input(right)?),
                GpuBindingStep::Arithmetic { multiply } => {
                    let bound = if multiply { input(0)? * input(1)? } else { input(0)? + input(1)? };
                    if !bound.is_finite() || !bound.next_up().is_finite() {
                        return None;
                    }

                    bound.next_up()
                }
            };
            if !magnitude.is_finite() {
                return None;
            }
            bounds.push(magnitude);
        }

        let magnitude = *bounds.get(program.output)?;

        // Keep the CPU's fixed-point tables at the tail of the settings buffer
        if self.steps.iter().any(|step| matches!(step, GpuBindingStep::PixelDivision | GpuBindingStep::Normalize)) {
            let coefficients = crate::function::gpu_reciprocal_coefficients().into_iter().chain(crate::function::gpu_square_root_coefficients());
            uniforms.extend(coefficients.map(|[a, b, c]| [a, b, c, 0].map(|v| f32::from_bits(v as u32))));
        }
        let reads_graph_parameter = program.reads_bound_input(|name| frame.variables.contains_key(name) || resident.contains_key(name));
        Some(GpuFunction {
            source: self.source.clone(),
            uniforms,
            bindings,
            kind: self.kind,
            magnitude,
            reads_graph_parameter,
            fixed_uniform_color: false,
        })
    }
}

impl GpuProgram {
    // Keep the partially filled row across arithmetic and samples. Image metadata and
    // math tables have their own rows and never supply space for a later argument.
    pub(super) fn parameter(&mut self, kind: ValueType, row: &mut Option<(usize, u8)>) -> Option<(String, GpuBindingStep)> {
        let width = match kind {
            ValueType::Boolean | ValueType::Integer => 1,
            _ => u8::try_from(super::lanes(kind)?).ok()?,
        };

        // Keep vector pairs on xy or zw and larger vectors at the start of a row
        let (slot, first) = match *row {
            Some((slot, end)) if end + width <= 4 && end.is_multiple_of(width) => (slot, end),
            _ => (self.uniform(), 0),
        };
        let end = first + width;
        *row = Some((slot, end));
        let mask = "xyzw".get(usize::from(first)..usize::from(end))?;
        let expression = match kind {
            ValueType::Boolean => format!("parameters[{slot}].{mask} != 0.0"),
            ValueType::Integer => format!("i32(parameters[{slot}].{mask})"),
            _ if width == 4 => format!("parameters[{slot}]"),
            _ => format!("parameters[{slot}].{mask}"),
        };
        Some((expression, GpuBindingStep::Uniform { slot, first, end }))
    }

    pub(super) fn uniform(&mut self) -> usize {
        self.uniforms += 1;
        self.uniforms
    }

    pub(super) fn binding(&mut self, source: &mut String, binding: GpuFunctionBinding) -> Option<(usize, bool)> {
        if let Some(slot) = self.bindings.iter().position(|existing| existing == &binding) {
            return Some((slot, false));
        }

        let slot = self.bindings.len();
        self.bindings.push(binding);
        writeln!(source, "@group(0) @binding({}) var<storage, read> input_{slot}: array<u32>;", slot + 3).ok()?;
        Some((slot, true))
    }

    pub(super) fn image(&mut self, source: &mut String, index: usize, value_scope: bool) -> Option<(usize, bool)> {
        let (slot, new) = self.binding(source, GpuFunctionBinding::Image(index))?;
        if new {
            let param = self.uniform();
            writeln!(
                source,
                "fn load_{slot}(p: vec2i) -> vec4f {{
    let settings = parameters[{param}];
    let i = u32(p.y * i32(settings.x) + p.x);
    if settings.z == 0.0 {{
        return vec4f(vec3f(bitcast<f32>(input_{slot}[i])), 1.0);
    }}
    let rg = input_{slot}[2u * i];
    let ba = input_{slot}[2u * i + 1u];
    return vec4f(unorm16[rg & 65535u], unorm16[rg >> 16u], unorm16[ba & 65535u], unorm16[ba >> 16u]);
}}"
            )
            .ok()?;
            if value_scope {
                writeln!(
                    source,
                    "fn sample_{slot}(uv: vec2f, mode: u32, scale: vec2f) -> vec4f {{
    let size = parameters[{param}].xy;
    let x = value_axis(uv.x, size.x, mode);
    let y = value_axis(uv.y, size.y, mode);
    let a = value_levels(load_{slot}(vec2i(vec2f(x.x, y.x))), scale.x);
    if (mode & 1u) == 0u {{ return value_from_levels(a, scale); }}
    let b = value_levels(load_{slot}(vec2i(vec2f(x.y, y.x))), scale.x);
    let c = value_levels(load_{slot}(vec2i(vec2f(x.x, y.y))), scale.x);
    let d = value_levels(load_{slot}(vec2i(vec2f(x.y, y.y))), scale.x);
    let top = value_lerp(a, b, x.z);
    let bottom = value_lerp(c, d, x.z);
    return value_from_levels(value_lerp(top, bottom, y.z), scale);
}}"
                )
                .ok()?;
            } else {
                writeln!(
                    source,
                    "fn pixel_sample_{slot}(position: vec2f, mode: u32) -> vec4f {{
    let size = vec2u(parameters[{param}].xy);
    let repeat = (mode & 2u) != 0u;
    let uv = vec2f(pixel_axis(position.x, repeat), pixel_axis(position.y, repeat));
    if (mode & 1u) == 0u {{
        let p = vec2i(floor(uv * vec2f(size)));
        return load_{slot}(vec2i(i32(address(p.x, size.x, repeat)), i32(address(p.y, size.y, repeat))));
    }}
    let x = axis(uv.x, size.x, repeat);
    let y = axis(uv.y, size.y, repeat);
    let a = load_{slot}(vec2i(i32(x.x), i32(y.x)));
    let b = load_{slot}(vec2i(i32(x.y), i32(y.x)));
    let c = load_{slot}(vec2i(i32(x.x), i32(y.y)));
    let d = load_{slot}(vec2i(i32(x.y), i32(y.y)));
    return pixel_filter(a, b, c, d, x.z, y.z);
}}"
                )
                .ok()?;
            }
        }
        Some((slot, new))
    }
}
