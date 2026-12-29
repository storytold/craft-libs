use super::{EvaluationContext, EvaluationState, ProgramCode};
use crate::random::FunctionRandom;
use craft_material_document::Value;
use std::sync::Arc;

/// A cook's random seed and a shared, immutable instruction stream.
#[derive(Clone)]
pub struct Program {
    pub(super) code: Arc<ProgramCode>,
    pub(super) seed: u32,
    pub(super) source_ids: Option<super::canonical_graph::SourceIds>,
}

impl std::ops::Deref for Program {
    type Target = ProgramCode;

    fn deref(&self) -> &Self::Target {
        &self.code
    }
}

/// Fetch a value processor's image sample only when execution reaches the sampler.
///
/// It must return the same result for the same arguments during one evaluation. A loop whose state has settled
/// skips its remaining iterations and the samples in them, so the number of calls is not defined.
pub type ValueImageSampler<'a> = dyn Fn(usize, [f32; 2], bool, bool) -> Result<Option<([f32; 4], craft_texture::Kind)>, String> + 'a;

pub(super) const MAX_EVALUATION_STEPS: usize = 100_000;

impl Program {
    pub fn node_type(&self, id: u32) -> Option<u32> {
        let id = match &self.source_ids {
            Some(ids) => ids.iter().find(|(source, _)| *source == id)?.1,
            None => id,
        };
        self.instructions.iter().find(|instruction| instruction.id == id).map(|instruction| instruction.type_code)
    }

    pub fn evaluate(&self, context: &EvaluationContext<'_>, state: &mut EvaluationState) -> Result<Value, String> {
        self.evaluate_with_image_sampler(context, state, None)
    }

    pub fn evaluate_with_image_sampler(
        &self,
        context: &EvaluationContext<'_>,
        state: &mut EvaluationState,
        sample: Option<&ValueImageSampler<'_>>,
    ) -> Result<Value, String> {
        state.variables.clone_from(context.variables);
        let mut random = self.random_stream(context);
        self.evaluate_finite(context, state, &mut random, sample)
    }

    /// Pattern expressions borrow inherited variables and export only their explicit assignments.
    pub(crate) fn evaluate_with_random(
        &self,
        context: &EvaluationContext<'_>,
        state: &mut EvaluationState,
        random: &mut FunctionRandom,
    ) -> Result<Value, String> {
        state.variables.clear();
        self.evaluate_finite(context, state, random, None)
    }

    /// [`Self::evaluate_with_random`] for a function that can read the images of the pattern node.
    pub(crate) fn evaluate_pattern(
        &self,
        context: &EvaluationContext<'_>,
        state: &mut EvaluationState,
        random: &mut FunctionRandom,
        sample: &ValueImageSampler<'_>,
    ) -> Result<Value, String> {
        state.variables.clear();
        self.evaluate_finite(context, state, random, Some(sample))
    }

    /// Evaluate the random seed of a pattern node. `assigned` holds the integers that its earlier properties wrote.
    pub(crate) fn evaluate_pattern_seed<'a>(
        &self,
        context: &EvaluationContext<'_>,
        state: &mut EvaluationState,
        random: &mut FunctionRandom,
        assigned: impl Iterator<Item = (&'a str, i32)>,
        sample: &ValueImageSampler<'_>,
    ) -> Result<Value, String> {
        state.variables.clear();
        // An integer written by an earlier property occupies a float slot. Published inputs
        // and values assigned within this seed expression use their ordinary integer words.
        state.variables.extend(assigned.map(|(name, value)| (name.to_owned(), Value::Int((value as f32).to_bits() as i32))));
        self.evaluate_finite(context, state, random, Some(sample))
    }

    /// A quadrant blends its tint components individually, including an undefined channel.
    pub(crate) fn evaluate_pattern_tint(
        &self,
        context: &EvaluationContext<'_>,
        state: &mut EvaluationState,
        random: &mut FunctionRandom,
        sample: &ValueImageSampler<'_>,
    ) -> Result<Value, String> {
        state.variables.clear();
        self.run_with_random(context, state, random, Some(sample))
    }

    fn evaluate_finite(
        &self,
        context: &EvaluationContext<'_>,
        state: &mut EvaluationState,
        random: &mut FunctionRandom,
        sample: Option<&ValueImageSampler<'_>>,
    ) -> Result<Value, String> {
        let value = self.run_with_random(context, state, random, sample)?;
        // Callers may clamp undefined intermediates; completed functions must be finite
        if value.as_vec4().is_some_and(|components| components.iter().any(|value| !value.is_finite())) {
            return Err("function produced a non-finite output".into());
        }
        Ok(value)
    }

    /// A grayscale pattern can blend an infinite or undefined scalar into a finite background.
    pub fn evaluate_pattern_opacity(&self, context: &EvaluationContext<'_>, state: &mut EvaluationState) -> Result<f32, String> {
        state.variables.clone_from(context.variables);
        let mut random = self.random_stream(context);
        match self.run_with_random(context, state, &mut random, None)? {
            Value::Float(opacity) => Ok(opacity),
            _ => Err("pattern opacity requires a scalar".into()),
        }
    }

    /// Evaluate an integer texture's channel control at its normalized storage boundary.
    pub fn evaluate_normalized_color(&self, context: &EvaluationContext<'_>, state: &mut EvaluationState) -> Result<Value, String> {
        state.variables.clone_from(context.variables);
        let mut random = self.random_stream(context);
        let channels = match self.run_with_random(context, state, &mut random, None)? {
            Value::Float(v) => [v, v, v, 1.0],
            Value::Float3([r, g, b]) => [r, g, b, 1.0],
            Value::Float4(rgba) | Value::Color(rgba) => rgba,
            _ => return Err("channel control requires a gray level, RGB or RGBA".into()),
        };
        Ok(Value::Float4(channels.map(|v| if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) })))
    }

    fn run_with_random(
        &self,
        context: &EvaluationContext<'_>,
        state: &mut EvaluationState,
        random: &mut FunctionRandom,
        sample: Option<&ValueImageSampler<'_>>,
    ) -> Result<Value, String> {
        state.random = *random;
        let mut remaining = MAX_EVALUATION_STEPS.max(self.straight_line_steps);
        let result = self.run(context, state, &mut remaining, None, sample, self.source_ids.as_deref().unwrap_or_default());
        *random = state.random;
        result
    }

    fn random_stream(&self, context: &EvaluationContext<'_>) -> FunctionRandom {
        let seed = context.variables.get("$randomseed").and_then(Value::as_i32).map_or(self.seed, |seed| seed as u32);
        match context.scope {
            super::FunctionScope::PixelProcessor => FunctionRandom::pixel(seed, context.position),
            super::FunctionScope::ValueProcessor => FunctionRandom::pixel(seed, [0.0; 2]),
            super::FunctionScope::FxMap => FunctionRandom::image(seed),
            super::FunctionScope::Node | super::FunctionScope::RandomSeed | super::FunctionScope::FxMapRandomSeed => FunctionRandom::uniform(seed),
        }
    }

    /// Evaluate one pixel of an image. Assignments stay local to the pixel: `state` holds only what the
    /// program wrote, where [`Self::evaluate`] also copies in the context's variables. The result may
    /// be infinite or NaN. Returns an error unless the scope is `FunctionScope::PixelProcessor`.
    pub fn evaluate_image_pixel(&self, context: &EvaluationContext<'_>, state: &mut EvaluationState) -> Result<Value, String> {
        context.require_pixel_scope()?;
        self.evaluate_pixel(context, state)
    }

    // Pixel assignments are local; only the general evaluator exports the complete environment
    pub(super) fn evaluate_pixel(&self, context: &EvaluationContext<'_>, state: &mut EvaluationState) -> Result<Value, String> {
        state.variables.clear();
        state.random = self.random_stream(context);
        let mut remaining = MAX_EVALUATION_STEPS.max(self.straight_line_steps);
        self.run(context, state, &mut remaining, None, None, self.source_ids.as_deref().unwrap_or_default())
    }
}
