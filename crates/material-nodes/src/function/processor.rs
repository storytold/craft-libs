use super::{EvaluationContext, EvaluationState};
use crate::{
    CookContext, CookResult,
    atomic::{BlurExecution, BlurExecutor, ComputedImage},
};
use craft_material_document::{OutputFormat, Value};
use craft_texture::{Image, Kind, Limits};
use rayon::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering};

fn pixel(value: Value, gray: bool) -> Result<[f32; 4], String> {
    let values = super::value_type::floats(&value)?;

    let color = if gray {
        let intensity = if super::value_type::dimensions(&value) == 4 {
            // RGBA results on a grayscale processor use equal RGB weights
            // Preserve the fused accumulation order at floating-point outputs
            values[2].mul_add(1.0 / 3.0, values[0].mul_add(1.0 / 3.0, values[1] * (1.0 / 3.0)))
        } else {
            values[0]
        };

        [intensity, 0.0, 0.0, 0.0]
    } else {
        match super::value_type::dimensions(&value) {
            1 => [values[0], values[0], values[0], 1.0],
            2 => [values[0], values[1], 0.0, 1.0],
            3 => [values[0], values[1], values[2], 1.0],
            _ => values,
        }
    };
    // Texture storage has a defined NaN bit pattern even when the host operation's payload varies.
    Ok(color.map(|v| if v.is_nan() { f32::from_bits(0x7fff_ffff) } else { v }))
}

// Only these pure instructions can reuse a pixel across a row or column. Calls, random
// streams, sampling, control flow and assignments keep per-pixel execution
fn varying_axes(program: &super::Program) -> [bool; 2] {
    let mut masks = Vec::with_capacity(program.instructions.len());
    for op in &program.instructions {
        let mask = match (op.definition.id, &op.value, op.inputs.as_slice()) {
            (_, _, _) if op.call.is_some() => return [true; 2],
            ("get_float2", Some(Value::Text(name)), []) if name == "$pos" => 3,
            (id, Some(Value::Text(name)), []) if id.starts_with("get_") && !name.starts_with('$') => 0,
            (id, _, []) if id.starts_with("const_") => 0,
            ("swizzle1", Some(Value::Int(axis @ (0 | 1))), [input])
                if program.instructions.get(*input).is_some_and(|source| {
                    source.definition.id == "get_float2" && matches!(&source.value, Some(Value::Text(name)) if name == "$pos")
                }) =>
            {
                1 << axis
            }
            (
                "add" | "sub" | "mul" | "div" | "mulscalar" | "neg" | "abs" | "min" | "max" | "swizzle1" | "vector2" | "vector3" | "vector4",
                _,
                inputs,
            ) => inputs.iter().fold(0, |mask, index| mask | masks.get(*index).copied().unwrap_or(3)),
            _ => return [true; 2],
        };
        masks.push(mask);
    }
    let mask = masks.get(program.output).copied().unwrap_or(3);
    [mask & 1 != 0, mask & 2 != 0]
}

pub(crate) fn pixel_processor(context: &CookContext) -> CookResult {
    pixel_processor_with_dependencies(context).map(|(image, _)| vec![image])
}

/// How many pixels a CPU cook evaluates between two looks at the cancel flag.
const CANCEL_INTERVAL_PIXELS: usize = 128;

struct PixelKernel<'a> {
    frame: EvaluationContext<'a>,
    program: super::Program,
    kind: Kind,
    width: u32,
    height: u32,
    axes: [bool; 2],
}
impl<'a> PixelKernel<'a> {
    fn new(context: &'a CookContext<'a>) -> Result<Self, String> {
        let graph = context.function("function").ok_or("missing pixel function")?;
        let gray = !context.b("color_mode");
        let kind = if gray { Kind::Gray } else { Kind::Color };

        let (width, height) = craft_texture::clamp_size(context.w, context.h);
        let frame = EvaluationContext {
            image_formats: context.input_formats,
            scope: super::FunctionScope::PixelProcessor,
            position: [0.0; 2],
            size: [width as f32, height as f32],
            images: context.inputs,
            tile: context.tile,
            variables: context.vars.graph_values(),
        };
        let program = super::compile::compile_program(graph, context.seed, context.vars.literal_inputs(), Some(&frame))?;
        let axes = varying_axes(&program);
        Ok(Self { frame, program, kind, width, height, axes })
    }

    fn fill(&self, state: &mut EvaluationState, x: usize, y: usize, span: &mut [f32]) -> Result<(), String> {
        let channels = self.kind.channels();
        let v = (y as f32 + 0.5) / self.height as f32;
        let mut sample = |index| {
            let position = [((x + index) as f32 + 0.5) / self.width as f32, v];
            let frame = EvaluationContext { position, ..self.frame };
            pixel(self.program.evaluate_pixel(&frame, state)?, self.kind == Kind::Gray)
        };
        if self.axes[0] {
            for (index, target) in span.chunks_exact_mut(channels).enumerate() {
                target.copy_from_slice(&sample(index)?[..channels]);
            }
        } else {
            let value = sample(0)?;
            for target in span.chunks_exact_mut(channels) {
                target.copy_from_slice(&value[..channels]);
            }
        }
        Ok(())
    }

    /// Every row of the image, or an error as soon as `canceled` returns true.
    fn pixels(&self, canceled: impl Fn() -> bool + Sync) -> Result<Vec<f32>, String> {
        let check_cancel = || if canceled() { Err(String::from("cook canceled")) } else { Ok(()) };
        check_cancel()?;

        let channels = self.kind.channels();
        let row_len = self.width as usize * channels;
        let fill_row = |state: &mut EvaluationState, y: usize, row: &mut [f32]| {
            if !self.axes[0] {
                // The whole row takes one evaluation
                check_cancel()?;
                return self.fill(state, 0, y, row);
            }

            for (index, span) in row.chunks_mut(CANCEL_INTERVAL_PIXELS * channels).enumerate() {
                check_cancel()?;
                self.fill(state, index * CANCEL_INTERVAL_PIXELS, y, span)?;
            }
            Ok::<(), String>(())
        };

        let mut data = vec![0.0; row_len * self.height as usize];
        if self.axes[1] {
            data.par_chunks_mut(row_len).enumerate().try_for_each_init(EvaluationState::default, |state, (y, row)| fill_row(state, y, row))?;
        } else {
            let (first, rest) = data.split_at_mut(row_len);
            fill_row(&mut EvaluationState::default(), 0, first)?;
            rest.par_chunks_mut(row_len).try_for_each(|row| {
                check_cancel()?;
                row.copy_from_slice(first);
                Ok::<(), String>(())
            })?;
        }
        check_cancel()?;
        Ok(data)
    }

    fn finish(self, data: Vec<f32>) -> Result<(Image, bool), String> {
        let image = Image::from_data(self.width, self.height, self.kind, data, &Limits::default()).map_err(|e| e.to_string())?;
        Ok((image, self.program.reads_graph_parameter(self.frame.variables)))
    }
}

/// Cook the image and report published inputs read by the compiled pixel function.
pub fn pixel_processor_with_dependencies(context: &CookContext) -> Result<(Image, bool), String> {
    let (image, bound, _) = pixel_processor_with_executor(context, None, None)?;
    Ok((image.into_host().ok_or("pixel processor returned no host image")?, bound))
}

/// Cook using the native device when its scalar program matches the CPU representation. A set `cancel` flag stops the
/// cook on the CPU with an error.
pub fn pixel_processor_with_executor(
    context: &CookContext,
    executor: Option<&dyn BlurExecutor>,
    cancel: Option<&AtomicBool>,
) -> Result<(ComputedImage, bool, Option<BlurExecution>), String> {
    let kernel = PixelKernel::new(context)?;
    if kernel.kind == Kind::Gray
        && matches!(context.format, OutputFormat::Inherit | OutputFormat::U8 | OutputFormat::U16)
        && let Some(executor) = executor
        && let Some(shader) = super::pixel_shader::compile_pixel_shader(&kernel.program, &kernel.frame)
        && let Some((image, execution)) = executor.pixel_processor(&shader, [kernel.width, kernel.height], context.format, cancel)
    {
        return Ok((ComputedImage::Device(image), kernel.program.reads_graph_parameter(kernel.frame.variables), Some(execution)));
    }

    let data = kernel.pixels(|| cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)))?;
    let (image, bound) = kernel.finish(data)?;
    Ok((ComputedImage::Host(image), bound, None))
}

/// Cooperatively evaluate full-size editor pixels on a single-threaded host.
pub async fn pixel_processor_sliced<F: Future<Output = bool>>(
    context: &CookContext<'_>,
    mut proceed: impl FnMut() -> F,
) -> Result<(Image, bool), String> {
    let kernel = PixelKernel::new(context)?;
    let channels = kernel.kind.channels();
    let width = kernel.width as usize;
    let mut data = Vec::new();
    data.try_reserve_exact(width * channels * kernel.height as usize).map_err(|e| e.to_string())?;
    let mut state = EvaluationState::default();
    for y in 0..kernel.height as usize {
        for x in (0..width).step_by(128) {
            if !proceed().await {
                return Err("cook canceled".into());
            }
            let count = (width - x).min(128) * channels;
            if y != 0 && !kernel.axes[1] {
                data.extend_from_within(x * channels..x * channels + count);
            } else {
                let start = data.len();
                data.resize(start + count, 0.0);
                kernel.fill(&mut state, x, y, &mut data[start..])?;
            }
        }
    }
    kernel.finish(data)
}

#[cfg(test)]
#[path = "processor.test.rs"]
mod axis_tests;
