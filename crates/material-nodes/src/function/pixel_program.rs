use super::{EvaluationContext, PixelShader, Program, Register, Source, ValueType, fold, uniform_words};

/// A lowered, position-dependent program. Retain the indices of folded registers
/// and their shader slots, leaving the values themselves local to each cook.
pub(super) struct PixelProgram {
    source: String,
    folded: Vec<usize>,
    uniforms: Vec<usize>,
}

impl PixelProgram {
    pub fn new(shader: &PixelShader, registers: &[Register], uniforms: Vec<usize>) -> Option<Self> {
        // Decline reuse if the shared compiler produced a different uniform layout
        if uniforms.len() != shader.uniforms.len() {
            return None;
        }

        for (&index, &words) in uniforms.iter().zip(&shader.uniforms) {
            let Source::Constant(value) = &registers.get(index)?.source else { return None };
            if uniform_words(value)?.map(f32::to_bits) != words.map(f32::to_bits) {
                return None;
            }
        }

        let folded = registers.iter().enumerate().filter_map(|(i, r)| matches!(r.source, Source::Constant(_)).then_some(i)).collect();
        Some(Self { source: shader.source.clone(), folded, uniforms })
    }

    pub fn cache_bytes(&self) -> usize {
        size_of::<Self>() + self.source.capacity() + (self.folded.capacity() + self.uniforms.capacity()) * size_of::<usize>()
    }

    pub fn bind(&self, program: &Program, frame: &EvaluationContext<'_>) -> Option<PixelShader> {
        let mut values: Vec<Option<craft_material_document::Value>> = vec![None; program.instructions.len()];
        for &index in &self.folded {
            let instruction = program.instructions.get(index)?;
            let inputs = instruction.inputs.iter().map(|&i| values.get(i)?.clone()).collect::<Option<Vec<_>>>()?;
            let value = fold(instruction, &inputs, frame)?;
            if ValueType::of(&value) != ValueType::from_code(instruction.type_code) {
                return None;
            }

            values[index] = Some(value);
        }

        let uniforms = self.uniforms.iter().map(|&i| uniform_words(values.get(i)?.as_ref()?)).collect::<Option<_>>()?;
        Some(PixelShader { source: self.source.clone(), uniforms, grey: true, images: Vec::new() })
    }
}
