mod resize_plan;

use super::{BlurExecution, BlurExecutor, MaterialImage, MaterialInput, MaterialPlane};
use crate::CookContext;
use craft_material_document::OutputFormat;
use craft_texture::{Image, Kind};
use resize_plan::ResizePlan;
use std::collections::BTreeMap;
use std::sync::{Arc, atomic::AtomicBool};

/// Normalized material filters accepted by the native executor.
///
/// `tile` repeats the inputs along x and y when it has two values. Passes normally extend the edges along axes that
/// do not repeat. [`Self::AffineTransform`] and [`Self::DynamicTransform`] show `matte` outside those axes.
/// A pass reads its node inputs in port order. [`Self::Svg`] reads the decoded drawing as its second image.
pub enum MaterialPass {
    /// `filter` with some parameters read from `functions`, by parameter name.
    DynamicProperties { filter: Box<MaterialPass>, functions: BTreeMap<String, crate::function::GpuFunction> },
    /// [`crate::ops::blend_px`] of the foreground over the background, weighted by `opacity` and the mask. `alpha` is
    /// its `blend_alpha`. `mode` indexes [`crate::ops::BLEND_MODES`]. `color_blending` is the Blend node's
    /// Alpha interpretation option index (parameter `color_blending`), in order Source alpha, Ignore alpha, Straight,
    /// and Premultiplied.
    Blend { mode: i32, opacity: f32, alpha: bool, color_blending: i32 },
    /// A [`Self::Blend`] with its opacity read from a function.
    DynamicBlend { mode: i32, opacity: crate::function::GpuFunction, alpha: bool, color_blending: i32 },
    /// The color of `table` at the gray of each pixel.
    Gradient { table: Image, tile: bool },
    /// The value of `table` at each color channel of each pixel.
    Curve { table: Image, tile: bool },
    /// The color of the gradient image at the gray of each pixel, read along the row or column at `position`.
    GradientDynamic { position: f32, vertical: bool, tile: bool },
    /// Two box filters, the second over the stored result of the first.
    Blur { passes: [super::BlurAxis; 2] },
    /// One filtered resize of a stored bitmap, or the pattern of a node without one.
    Bitmap,
    /// Resizes a bitmap with unquantized values using [`Image::resize`] weights. Aligned reductions use a box average.
    /// Other resizes use bilinear sampling at the new pixel centers.
    LinearBitmap { tile: bool },
    /// The input without a change.
    Copy,
    /// The distance to the nearest site of the mask, up to `radius` in texels of the shorter side. `units` is the length
    /// of a texel along each axis, and each of `jumps` holds the left, right, upper and lower offsets of one step.
    /// `metric` selects Euclidean (0), Manhattan (1), or Chebyshev (2) distance. Without a source, the result falls
    /// from 1 at a site to 0 at `radius`. With a source, `combine` weights the spread by that falloff. When `combine`
    /// is false, pixels inside the radius take the nearest site's source sample and pixels at or beyond it keep their own.
    Distance { radius: f32, tile: [bool; 2], units: [f32; 2], jumps: Vec<[i32; 4]>, metric: i32, combine: bool },
    /// One box filter.
    AxisBlur { axis: super::BlurAxis },
    /// Three samples: the pixel with the weight `center`, and one `delta` before and after it in texture coordinates with
    /// the weight `edge`.
    ShortBlur { delta: [f32; 2], tile: [bool; 2], center: f32, edge: f32 },
    /// A box filter along a line that moves `uv_slope` periods across for each period along `axis`.
    ShearedBlur { axis: super::BlurAxis, uv_slope: f32 },
    /// The levels of each channel.
    Levels { curve: super::LevelsCurve },
    /// The weighted sum of the channels. `flatten` blends it over `matte` by the alpha of the pixel.
    Grayscale { weights: [f32; 4], flatten: bool, matte: f32 },
    /// For each selector, read the gray value regardless of channel if the named input is gray. For this check,
    /// values below 4 name the first input and all others name the second. The color lookup uses only the low three
    /// bits. Values 0 to 3 select RGBA from the first input, and 4 to 7 select RGBA from the second.
    Shuffle { selectors: [u32; 4], tile: bool },
    /// The drawing over `background`, or over the connected background without one.
    Svg { background: Option<[f32; 4]>, tile: bool },
    /// White strokes over `background`, or over the connected background without one. `geometry` holds the strokes and
    /// the grid that finds them.
    Text { geometry: Vec<u32>, background: Option<[f32; 4]>, tile: bool },
    /// The pixel less its neighbors. `weights` are those of the horizontal neighbors, the vertical ones and the pixel.
    Sharpen { weights: [f32; 3], tile: [bool; 2] },
    /// The input lit by the slopes of a height map. `resize_tile` is the tiling of an input that is resized first.
    Emboss { light: [f32; 2], highlight: [f32; 3], shadow: [f32; 3], tile: [bool; 2], resize_tile: bool },
    /// Shifts of the hue in sixths of a turn, the saturation and the lightness.
    Hsl { shifts: [f32; 3] },
    /// The input moved by `scale` times the second image, or times its slopes when the warp is not `directional`.
    Warp { scale: [f32; 2], tile: [bool; 2], directional: bool, nearest: bool },
    /// A slope warp with its intensity read from a function.
    DynamicWarp { scale: [f32; 2], tile: [bool; 2], nearest: bool, intensity: crate::function::GpuFunction },
    /// A directional warp with its intensity, its angle or both read from functions. If `intensity` is `None`, the
    /// node's intensity comes from `scale[0]`. If `angle` is `None`, `scale` holds the step for the node's angle at an
    /// intensity of 1. With an `angle` function, `scale[1]` is the base factor for converting to texture coordinates.
    DynamicDirectionalWarp {
        scale: [f32; 2],
        tile: [bool; 2],
        intensity: Option<crate::function::GpuFunction>,
        angle: Option<crate::function::GpuFunction>,
    },
    /// A scale and a translation of an input of the size `source`, after an exchange of its axes for `transpose`.
    Transform { nearest: bool, transpose: bool, tile: [bool; 2], source: [u32; 2], scale: [f32; 2], translation: [f32; 2] },
    /// The input at the position that `matrix` and `translation` give each pixel, with `matte` outside an axis that does
    /// not repeat.
    AffineTransform { nearest: bool, matrix: [f32; 4], translation: [f32; 2], tile: [bool; 2], matte: [f32; 4] },
    /// A [`Self::AffineTransform`] with a two-component `offset` function. Its result is added to the source sample
    /// position in normalized texture coordinates, with one unit spanning the full width or height of the image.
    DynamicTransform {
        nearest: bool,
        matrix: [f32; 4],
        translation: [f32; 2],
        tile: [bool; 2],
        matte: [f32; 4],
        offset: crate::function::GpuFunction,
    },
    /// One color.
    Uniform { color: [f32; 4] },
    /// [`super::height_to_normal`] of the input. `height_alpha` stores the height in alpha.
    Normal { intensity: f32, directx: bool, tile: bool, height_alpha: bool },
}

// Limit per-invocation work for the exact box reduction in sized_input
pub(super) fn oversized_box(source: [u32; 2], target: [u32; 2]) -> bool {
    source.into_iter().zip(target).all(|(from, to)| from.is_multiple_of(to)) && (source[0] / target[0]).saturating_mul(source[1] / target[1]) > 4096
}

// The GPU address calculation uses signed indices before wrapping
fn warp_addresses_fit(scale: [f32; 2], size: [u32; 2]) -> bool {
    scale.into_iter().zip(size).all(|(step, side)| step.abs() * (side as f32) < i32::MAX as f32 * 0.5)
}

// One aligned reduction can feed a filter without storing an intermediate plane
fn aligned_reduction(source: [u32; 2], target: [u32; 2]) -> bool {
    direct_sample(source, target) && source.into_iter().chain(target).all(u32::is_power_of_two)
}

fn normalized(format: OutputFormat) -> bool {
    matches!(format, OutputFormat::U8 | OutputFormat::U16 | OutputFormat::Inherit)
}

/// Whether a device can store the output: a normalized format and a size that an image can have.
fn drawable(context: &CookContext<'_>) -> bool {
    normalized(context.format) && craft_texture::clamp_size(context.w, context.h) == (context.w, context.h)
}

fn stored_input(input: MaterialInput<'_>, format: Option<&OutputFormat>) -> bool {
    format.copied().is_some_and(normalized)
        && match input {
            MaterialInput::Host(image) => image.integer_sampling() && image.is_portable_unorm(),
            MaterialInput::Device(plane) => normalized(plane.format),
        }
}

fn direct_sample(source: [u32; 2], target: [u32; 2]) -> bool {
    source.into_iter().zip(target).all(|(from, to)| (to..=to.saturating_mul(2)).contains(&from))
}

impl MaterialPass {
    // A compatible input is sampled directly. Incompatible wires suppress the fallback color
    fn raster_background(context: &CookContext<'_>, source: Option<MaterialInput<'_>>) -> (Kind, Option<[f32; 4]>) {
        let kind = if context.b("color_mode") { Kind::Color } else { Kind::Gray };
        if source.is_some_and(|image| image.kind() == kind) {
            return (kind, None);
        }

        let mut color = if source.is_some() { [0.0; 4] } else { context.v4("background") };
        if kind == Kind::Gray {
            let mean = crate::ops::mean_rgb(color);
            color = [mean, mean, mean, 1.0];
        }
        (kind, Some(color))
    }

    /// Convert a wired subgraph input without downloading it for a CPU resize.
    pub fn resize_connected(
        input: &MaterialImage,
        target: [u32; 2],
        format: OutputFormat,
        tile: [bool; 2],
        executor: &dyn BlurExecutor,
        cancel: Option<&AtomicBool>,
    ) -> Option<(Arc<dyn MaterialPlane>, BlurExecution)> {
        if ![input.format, format].into_iter().all(|f| matches!(f, OutputFormat::U8 | OutputFormat::U16 | OutputFormat::Inherit)) {
            return None;
        }

        let plan = ResizePlan { target, format, tile, reduce: false, levels: false };
        let (plane, execution, _) = plan.execute(MaterialInput::Device(input), input.format, executor, cancel)?;
        Some((plane, execution))
    }

    /// Keep differently sized normalized inputs resident, including the mip selected
    /// before a transform. Preserve the format of every stored level.
    pub fn execute(
        definition: &str,
        context: &CookContext<'_>,
        inputs: &[Option<MaterialInput<'_>>],
        executor: &dyn BlurExecutor,
        cancel: Option<&AtomicBool>,
    ) -> Option<(Kind, Arc<dyn MaterialPlane>, BlurExecution)> {
        Self::execute_impl(definition, context, inputs, BTreeMap::new(), executor, cancel)
    }

    fn execute_impl(
        definition: &str,
        context: &CookContext<'_>,
        inputs: &[Option<MaterialInput<'_>>],
        mut functions: BTreeMap<String, crate::function::GpuFunction>,
        executor: &dyn BlurExecutor,
        cancel: Option<&AtomicBool>,
    ) -> Option<(Kind, Arc<dyn MaterialPlane>, BlurExecution)> {
        let size = [context.w, context.h];
        let source = |i: usize| inputs.get(i).copied().flatten();

        // Cropped Blend needs the host because the device fills the whole image
        if !drawable(context) || definition == "blend" && super::blend_crop(context.params).is_some() {
            return None;
        }

        // Device warp supports only bilinear sampling without an offset
        if definition == "directional_warp" && (context.b("nearest") || context.f("map_offset") != 0.0) {
            return None;
        }

        if definition == "bitmap" {
            return super::bitmap::gpu_bitmap(context, source(0), executor, cancel);
        }

        let stored = |i| source(i).is_some_and(|input| stored_input(input, context.input_formats.get(i)));
        let resize = |i: usize, format| {
            let input = source(i)?;
            let plan = ResizePlan { target: size, format, tile: context.tiling_axes(), reduce: false, levels: definition == "levels" };
            plan.execute(input, context.input_formats[i], executor, cancel)
        };
        let mut stats = None;
        let mut prepared = [None, None, None];
        let mut selected_pass = None;
        if definition == "transformation" {
            let input = source(0)?;
            let (pass, resized) = Self::prepare_transform(context, input, functions.remove("offset"), executor, cancel)?;
            if let Some((image, execution)) = resized {
                prepared[0] = Some(image);
                stats = Some(execution);
            }
            selected_pass = Some((pass, input.kind()));
        } else if matches!(definition, "blend" | "levels" | "warp" | "directional_warp" | "blur" | "directional_blur") {
            let sampled = matches!(definition, "warp" | "directional_warp");
            let mut copy = None;
            if definition == "blend" {
                copy = Self::copied_blend_input(context, inputs)?;

                // Switch can copy the selected grayscale texture without reading its inactive branch
                if context.i("mode") == crate::ops::SWITCH_BLEND_MODE
                    && source(2).is_none()
                    && let Some(slot) = copy
                    && source(slot).is_some()
                    && [0, 1].into_iter().all(|i| source(i).is_none_or(|input| input.kind() == Kind::Gray && stored(i)))
                {
                    let (plane, execution, _) = resize(slot, context.format)?;
                    return Some((Kind::Gray, plane, execution));
                }
            } else if matches!(definition, "blur" | "directional_blur") && context.f("intensity") == 0.0 {
                copy = Some(0);
            }
            for (i, output) in prepared.iter_mut().enumerate() {
                let Some(input) = source(i) else { continue };
                let original = input.size();
                if original == size || sampled && direct_sample(original, size) {
                    continue;
                }

                if !stored(i) {
                    return None;
                }

                if (definition == "levels" || definition == "blend" && i == 0 && context.format == OutputFormat::U16)
                    && aligned_reduction(original, size)
                {
                    continue;
                }

                let format =
                    if copy == Some(i) { context.format } else { super::input_resize::working_format(context.input_formats[i], context.format) };
                let (plane, execution, format) = resize(i, format)?;
                *output = Some(MaterialImage::new(size, input.kind(), format, plane, || None));
                super::accumulate_execution(&mut stats, execution);
            }
        }
        let mut sources = inputs.to_vec();
        let foreground;
        if definition == "svg" && !context.text("resource").is_empty() {
            // Sample the decoder's linear floats directly
            // The integer tag applies only to this upload
            foreground = (context.resource)(context.text("resource"))?.with_integer_sampling(true);
            sources.resize(2, None);
            sources[1] = Some(MaterialInput::Host(&foreground));
        }
        for (i, image) in prepared.iter().enumerate() {
            if let Some(image) = image {
                sources[i] = Some(MaterialInput::Device(image));
            }
        }
        let (pass, kind) = selected_pass.or_else(|| Self::prepare(definition, context, &sources))?;
        let pass = pass.driven_by(context, functions)?;
        let (plane, execution) = executor.material_pass(&pass, &sources, size, kind, context.format, cancel)?;
        super::accumulate_execution(&mut stats, execution);

        Some((kind, plane, stats?))
    }

    /// Resolve a transform. When it reads another mip of `input`, that level is drawn first and returned.
    fn prepare_transform(
        context: &CookContext<'_>,
        input: MaterialInput<'_>,
        offset_function: Option<crate::function::GpuFunction>,
        executor: &dyn BlurExecutor,
        cancel: Option<&AtomicBool>,
    ) -> Option<(Self, Option<(MaterialImage, BlurExecution)>)> {
        const MAX_TRANSFORM_COMPONENT: f32 = 8192.0;
        let size = [context.w, context.h];
        let matrix = context.v4("matrix");
        let offset = if offset_function.is_some() { [0.0; 2] } else { context.v2("offset") };
        let original = input.size();
        let transpose = matrix[0] == 0.0 && matrix[3] == 0.0;
        let scale = if transpose { [matrix[2], matrix[1]] } else { [matrix[0], matrix[3]] };
        if !stored_input(input, context.input_formats.first())
            || !super::transformation::supports_matrix(matrix)
            || !matrix.into_iter().chain(offset).all(|x| x.is_finite() && x.abs() <= MAX_TRANSFORM_COMPONENT)
            || offset_function.as_ref().is_some_and(|function| {
                function.kind != craft_material_document::ValueType::Float2 || !(0.0..=MAX_TRANSFORM_COMPONENT).contains(&function.magnitude)
            })
            || !original.into_iter().chain(size).all(u32::is_power_of_two)
        {
            return None;
        }

        let nearest = context.i("filtering") == 1;
        let axis_aligned = transpose || (matrix[1] == 0.0 && matrix[2] == 0.0);
        let centered = axis_aligned && offset == [0.0; 2] && scale[0].abs() == 1.0 && scale[1].abs() == 1.0;
        let resize_centered = centered && !nearest && context.i("mip_mode") == 0;
        let target = if transpose { [size[1], size[0]] } else { size };
        let tile = context.tiling_axes();

        let mip = if resize_centered {
            // As in resize_intermediate_levels, leave the final two-axis filter to the transform
            std::array::from_fn(|i| if target[i] < original[i] { (target[i] * 2).min(original[i]) } else { (target[i] / 2).max(original[i]) })
        } else {
            let level = super::transformation::mip_level(original, matrix, context);
            original.map(|side| (side >> level).max(1))
        };

        // A zero offset can select a different mip chain or extend the untiled edge
        // Keep the host decision whenever those paths can give different samples
        if offset_function.is_some() && centered && !nearest {
            let different_mips = resize_centered && (mip != original || super::transformation::mip_level(original, matrix, context) != 0);
            if different_mips || tile != [true; 2] && mip != target {
                return None;
            }
        }

        let source_format = context.input_formats[0];
        let resized = if original == mip {
            None
        } else {
            let plan = ResizePlan { target: mip, format: context.format, tile, reduce: !resize_centered, levels: false };
            let (plane, execution, _) = plan.execute(input, source_format, executor, cancel)?;
            Some((MaterialImage::new(mip, input.kind(), context.format, plane, || None), execution))
        };
        let translation = super::transformation::translation(matrix, offset);
        if offset_function.is_none() && axis_aligned && (centered || tile == [true; 2]) {
            return Some((Self::Transform { nearest, transpose, tile, source: mip, scale, translation }, resized));
        }

        // The sample border is stored at the precision of the selected mip
        let format = if resized.is_none() { source_format } else { context.format };
        let matte = crate::output_precision::store_pixel(context.v4("matte"), format);
        let pass = if let Some(offset) = offset_function {
            Self::DynamicTransform { nearest, matrix, translation, tile, matte, offset }
        } else {
            Self::AffineTransform { nearest, matrix, translation, tile, matte }
        };
        Some((pass, resized))
    }

    /// The blend input that the result copies: `Some(None)` when it copies neither, `None` when the
    /// device cannot draw the blend.
    fn copied_blend_input(context: &CookContext<'_>, inputs: &[Option<MaterialInput<'_>>]) -> Option<Option<usize>> {
        let source = |i: usize| inputs.get(i).copied().flatten();
        let mode = context.i("mode");
        let opacity = context.f("opacity");
        if !(0..crate::ops::BLEND_MODES.len() as i32).contains(&mode) || !matches!(context.i("color_blending"), 0..=3) || !opacity.is_finite() {
            return None;
        }

        if opacity == 0.0 || mode <= 8 && opacity < 0.0 {
            return Some(Some(1));
        }

        let opaque = source(2).is_none() && opacity >= 1.0;
        let replaces = mode == 7 || mode == 0 && source(0).is_some_and(|image| image.kind() == Kind::Gray);
        Some((opaque && replaces).then_some(0))
    }

    /// Replace the static parameters of a directional warp or levels pass with `functions`.
    fn driven_by(self, context: &CookContext<'_>, mut functions: BTreeMap<String, crate::function::GpuFunction>) -> Option<Self> {
        if functions.is_empty() {
            return Some(self);
        }

        match self {
            Self::Warp { tile, directional: true, .. } => {
                let intensity = functions.remove("intensity");
                let angle = functions.remove("angle");
                let strength = intensity.as_ref().map_or_else(|| context.f("intensity").abs(), |shader| shader.magnitude);
                if !warp_addresses_fit([strength / super::WarpSampling::BASE_RESOLUTION; 2], [context.w, context.h]) {
                    return None;
                }

                // A static angle leaves only a per-axis multiplication for the device
                let scale = if angle.is_some() {
                    [context.f("intensity"), super::WarpSampling::BASE_RESOLUTION.recip()]
                } else {
                    super::WarpSampling::new(context.w, context.h, 1.0, context.f("angle"), tile, context.format).step
                };
                Some(Self::DynamicDirectionalWarp { scale, tile, intensity, angle })
            }
            Self::Levels { .. } => Some(Self::DynamicProperties { filter: Box::new(self), functions }),
            _ => Some(self),
        }
    }

    /// Controls consumed by the device before the associated filter dispatch.
    pub fn function_parameters(definition: &str) -> &'static [&'static str] {
        match definition {
            "blend" => &["opacity"],
            "levels" => &["out_low", "out_high"],
            "uniform" => &["color"],
            "hsl" => &["hue", "saturation", "lightness"],
            "gradient_dynamic" => &["position"],
            "warp" | "normal" | "sharpen" => &["intensity"],
            "grayscale_conversion" => &["weights", "red", "green", "blue", "alpha", "matte"],
            "directional_warp" => &["intensity", "angle"],
            "transformation" => &["offset"],
            _ => &[],
        }
    }

    /// Feed device functions directly to a material filter.
    pub fn with_functions(
        definition: &str,
        context: &CookContext<'_>,
        inputs: &[Option<MaterialInput<'_>>],
        mut functions: BTreeMap<String, crate::function::GpuFunction>,
        executor: &dyn BlurExecutor,
        cancel: Option<&AtomicBool>,
    ) -> Option<(Kind, Arc<dyn MaterialPlane>, BlurExecution)> {
        let supported = Self::function_parameters(definition);
        if functions.is_empty() || functions.keys().any(|name| !supported.contains(&name.as_str())) {
            return None;
        }

        if definition == "levels" {
            use craft_material_document::ValueType;

            if !context.b("clamp_intermediate")
                || functions.values().any(|shader| !matches!(shader.kind, ValueType::Float | ValueType::Float3 | ValueType::Float4))
            {
                return None;
            }
        }

        if matches!(definition, "transformation" | "directional_warp" | "levels") {
            return Self::execute_impl(definition, context, inputs, functions, executor, cancel);
        }

        let size = [context.w, context.h];
        let (pass, kind) = Self::prepare(definition, context, inputs)?;
        let pass = match pass {
            Self::Uniform { .. } if definition == "uniform" => Self::DynamicProperties { filter: Box::new(pass), functions },
            Self::Hsl { .. } | Self::GradientDynamic { .. } | Self::Normal { .. } | Self::Sharpen { .. } | Self::Grayscale { .. } => {
                Self::DynamicProperties { filter: Box::new(pass), functions }
            }
            Self::Blend { mode, alpha, color_blending, .. } => {
                Self::DynamicBlend { mode, opacity: functions.remove("opacity")?, alpha, color_blending }
            }
            Self::Warp { tile, directional: false, nearest, .. } => {
                let scalar = functions.remove("intensity")?;

                // Equal square power-of-two maps leave a single exact scaling step
                if context.w != context.h || context.w < super::warp::REFERENCE_SIDE || inputs.iter().flatten().any(|image| image.size() != size) {
                    return None;
                }

                let factor = context.w as f32 / super::warp::REFERENCE_SIDE as f32;
                if !warp_addresses_fit([scalar.magnitude * factor; 2], size) {
                    return None;
                }

                Self::DynamicWarp { scale: [factor; 2], tile, nearest, intensity: scalar }
            }
            _ => return None,
        };

        let (plane, execution) = executor.material_pass(&pass, inputs, size, kind, context.format, cancel)?;
        Some((kind, plane, execution))
    }

    /// Whether the pass cannot read input `index` at its own size.
    fn needs_resize(definition: &str, context: &CookContext<'_>, index: usize, input: MaterialInput<'_>) -> bool {
        let size = [context.w, context.h];
        let source = input.size();
        if source == size {
            return false;
        }

        match definition {
            "warp" | "directional_warp" => !direct_sample(source, size),
            "levels" => !aligned_reduction(source, size),
            "blend" if index == 0 && context.format == OutputFormat::U16 => {
                !aligned_reduction(source, size) || !stored_input(input, context.input_formats.first())
            }
            "gradient_dynamic" if index == 1 => false,
            "curve" | "gradient_dynamic" | "gradient_map" | "channels_shuffle" | "text" | "svg" | "emboss" => oversized_box(source, size),
            _ => true,
        }
    }

    fn prepare_blend(context: &CookContext<'_>, inputs: &[Option<MaterialInput<'_>>]) -> Option<(Self, Kind)> {
        let mode = context.i("mode");
        let color_blending = context.i("color_blending");
        let opacity = context.f("opacity");

        // The device blend covers the whole image, with or without function-driven parameters
        if !(0..crate::ops::BLEND_MODES.len() as i32).contains(&mode)
            || !matches!(color_blending, 0..=3)
            || !opacity.is_finite()
            || super::blend_crop(context.params).is_some()
        {
            return None;
        }

        let opacity = if mode <= 8 { opacity.clamp(0.0, 1.0) } else { opacity };
        let kind = if inputs.iter().take(2).flatten().any(|image| image.kind() == Kind::Color) { Kind::Color } else { Kind::Gray };
        let foreground = inputs.first().copied().flatten();
        let alpha = context.b("alpha") && foreground.map_or(kind, |image| image.kind()) == Kind::Color;
        Some((Self::Blend { mode, opacity, alpha, color_blending }, kind))
    }

    fn prepare_warp(directional: bool, context: &CookContext<'_>, source: MaterialInput<'_>, map: MaterialInput<'_>) -> Option<(Self, Kind)> {
        let tile = context.tiling_axes();
        let size = [context.w, context.h];
        if !size.into_iter().chain(source.size()).chain(map.size()).all(u32::is_power_of_two) {
            return None;
        }

        let scale = if directional {
            super::WarpSampling::new(context.w, context.h, context.f("intensity"), context.f("angle"), tile, context.format).step
        } else {
            super::warp::scale(context, size.map(|side| side as f32), map.size().map(|side| side as f32))
        };

        let nearest = !directional && context.b("nearest");
        warp_addresses_fit(scale, size).then_some((Self::Warp { scale, tile, directional, nearest }, source.kind()))
    }

    /// Resolve a pass from the same parameters used by the CPU implementation.
    pub fn prepare(definition: &str, context: &CookContext<'_>, inputs: &[Option<MaterialInput<'_>>]) -> Option<(Self, Kind)> {
        // Repeated addressing needs the host because device lookups clamp
        if matches!(definition, "curve" | "gradient_map" | "gradient_dynamic") && context.b("repeat") {
            return None;
        }

        // Device warp supports only bilinear sampling without an offset
        if definition == "directional_warp" && (context.b("nearest") || context.f("map_offset") != 0.0) {
            return None;
        }

        if !drawable(context)
            || inputs.iter().enumerate().any(|(index, input)| input.is_some_and(|input| Self::needs_resize(definition, context, index, input)))
        {
            return None;
        }

        let input = |index: usize| inputs.get(index).copied().flatten();
        match definition {
            "blend" => Self::prepare_blend(context, inputs),
            "distance" => super::distance::gpu_pass(context, input(0).map(|v| v.kind()), input(1).map(|v| v.kind())),
            "curve" => {
                let identity = craft_material_document::Curve::default();
                if (context.b("expose") && input(0).is_none())
                    || super::CURVE_CHANNELS[1..]
                        .iter()
                        .any(|(key, _)| matches!(context.value(key),Some(craft_material_document::Value::Curve(curve)) if curve != &identity))
                {
                    return None;
                }

                let table = super::curve::lookup_table(&context.curve("curve")).ok()?;
                table
                    .data()
                    .iter()
                    .all(|v| v.is_finite())
                    .then_some((Self::Curve { table, tile: context.tile }, input(0).map_or(Kind::Gray, |image| image.kind())))
            }
            "gradient_dynamic" => {
                let Some(gradient) = input(1) else { return Some((Self::Uniform { color: [0.0; 4] }, Kind::Gray)) };
                let position = context.f("position");
                let vertical = context.i("orientation") == 1;
                position.is_finite().then_some((Self::GradientDynamic { position, vertical, tile: context.tile }, gradient.kind()))
            }
            "gradient_map" => {
                let gray = !context.b("color_mode");
                let table = super::gradient_map::lookup_table(context, gray).ok()?;
                Some((Self::Gradient { table, tile: context.tile }, if gray { Kind::Gray } else { Kind::Color }))
            }

            // Preserve alpha and channel defaults without allocating full-size host images for unwired inputs
            "grayscale_conversion" if input(0).is_none() => {
                let (weights, _, _) = super::grayscale_conversion::controls(context);
                weights.into_iter().all(f32::is_finite).then_some((Self::Uniform { color: [weights[3]; 4] }, Kind::Gray))
            }
            "blur" | "emboss" if input(0).is_none() && input(1).is_none() => Some((Self::Uniform { color: [0.0; 4] }, Kind::Gray)),
            "normal" if input(0).is_none() && super::normal::resolved_intensity(context).is_finite() => {
                let alpha = if context.b("height_alpha") { 0.0 } else { 1.0 };
                Some((Self::Uniform { color: [0.5, 0.5, 1.0, alpha] }, Kind::Color))
            }
            "blur" => {
                let kind = input(0)?.kind();
                let size = input(0)?.size();
                let passes = super::blur::resolved_passes(context);
                if passes.iter().all(|axis| axis.reach == 0.0) {
                    return Some((Self::Copy, kind));
                }

                if passes[1].reach == 0.0 {
                    return passes[0].supports_normalized_window(size[0]).then_some((Self::AxisBlur { axis: passes[0] }, kind));
                }

                passes
                    .iter()
                    .all(|axis| axis.supports_normalized_window(size[usize::from(!axis.horizontal)]))
                    .then_some((Self::Blur { passes }, kind))
            }
            "directional_blur" => {
                let kind = input(0)?.kind();
                Some((super::directional_blur::gpu_pass(context)?, kind))
            }
            "levels" => {
                let kind = input(0)?.kind();
                Some((Self::Levels { curve: super::levels::resolved_curve(context, kind) }, kind))
            }
            "grayscale_conversion" if input(0).is_some() => {
                let (weights, flatten, matte) = super::grayscale_conversion::controls(context);
                weights.into_iter().chain([matte]).all(f32::is_finite).then_some((Self::Grayscale { weights, flatten, matte }, Kind::Gray))
            }
            "channels_shuffle" => Some((Self::Shuffle { selectors: super::channels_shuffle::selectors(context), tile: context.tile }, Kind::Color)),
            "svg" => {
                let (kind, background) = Self::raster_background(context, input(0));
                if (!context.text("resource").is_empty() && input(1).is_none())
                    || background.is_some_and(|color| !color.into_iter().all(f32::is_finite))
                {
                    return None;
                }

                Some((Self::Svg { background, tile: context.tile }, kind))
            }
            "text" => {
                let (kind, background) = Self::raster_background(context, input(0));

                // Only white text can use the device pass
                if background.is_some_and(|color| !color.into_iter().all(f32::is_finite)) || context.v4("font_color") != super::text::WHITE {
                    return None;
                }

                let geometry = super::text::gpu_geometry(context)?;
                Some((Self::Text { geometry, background, tile: context.tile }, kind))
            }
            "sharpen" => {
                let weights = super::sharpen::weights(context);
                let kind = input(0)?.kind();

                // Keeping alpha requires the host because the device sharpens every channel
                (weights.into_iter().all(f32::is_finite) && !context.b("keep_alpha"))
                    .then_some((Self::Sharpen { weights, tile: context.tiling_axes() }, kind))
            }
            "emboss" if input(1)?.kind() == Kind::Gray => {
                let kind = input(0)?.kind();
                let (light, highlight, shadow) = super::emboss::lighting(context, kind);
                light
                    .into_iter()
                    .chain(highlight)
                    .chain(shadow)
                    .all(f32::is_finite)
                    .then_some((Self::Emboss { light, highlight, shadow, tile: context.tiling_axes(), resize_tile: context.tile }, kind))
            }
            "hsl" if input(0).is_some() => {
                let shifts = super::hsl::shifts(context);
                shifts.into_iter().all(f32::is_finite).then_some((Self::Hsl { shifts }, Kind::Color))
            }
            "directional_warp" | "warp" if input(1)?.kind() == Kind::Gray => {
                Self::prepare_warp(definition == "directional_warp", context, input(0)?, input(1)?)
            }
            "dot" | "output" if input(0).is_none() => {
                let kind = if definition == "dot" { Kind::Gray } else { Kind::Color };
                Some((Self::Uniform { color: [0.0; 4] }, kind))
            }
            "input_grayscale" | "input_color" | "uniform" => {
                let (kind, color) = match definition {
                    "input_grayscale" => (Kind::Gray, [context.v4("default")[0]; 4]),
                    "input_color" => (Kind::Color, context.v4("default")),
                    _ => super::uniform::resolved_color(context),
                };
                color.into_iter().all(f32::is_finite).then_some((Self::Uniform { color }, kind))
            }
            "normal" if input(0)?.kind() == Kind::Gray => {
                let intensity = super::normal::resolved_intensity(context);
                if !intensity.is_finite() {
                    return None;
                }

                Some((
                    Self::Normal { intensity, directx: !context.b("opengl"), tile: context.tile, height_alpha: context.b("height_alpha") },
                    Kind::Color,
                ))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
#[path = "material_pass.test.rs"]
mod tests;
