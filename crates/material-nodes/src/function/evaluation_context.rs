use craft_material_document::Value;
use craft_texture::Image;
use std::collections::BTreeMap;

/// Inputs shared by one function evaluation
pub struct EvaluationContext<'a> {
    pub scope: super::FunctionScope,
    pub position: [f32; 2],
    pub size: [f32; 2],
    pub images: &'a [Option<Image>],
    /// Stored formats of image slots supplied by the caller. An image of an integer format must also
    /// have integer sampling set, as `output_precision::apply` does.
    pub image_formats: &'a [craft_material_document::OutputFormat],
    pub tile: bool,
    pub variables: &'a BTreeMap<String, Value>,
}

impl EvaluationContext<'_> {
    pub(super) fn variable(&self, name: &str, local: &BTreeMap<String, Value>) -> Result<Option<Value>, String> {
        if let Some(variable) = super::SystemVariable::named(name) {
            // A local name must never make a system variable available outside its caller's scope
            return variable.resolve(self);
        }

        Ok(local.get(name).or_else(|| self.variables.get(name)).cloned())
    }

    pub(super) fn require_pixel_scope(&self) -> Result<(), String> {
        if self.scope == super::FunctionScope::PixelProcessor { Ok(()) } else { Err("a pixel function requires the PixelProcessor scope".into()) }
    }
}
