use craft_material_document::Value;

/// The editor widget and range of a parameter
#[derive(Clone, Debug)]
pub struct ParameterDefinition {
    pub id: &'static str,
    pub label: &'static str,
    pub default: Value,
    pub min: f32,
    pub max: f32,
    pub(crate) numeric_bounds: (f32, f32),
    /// Left and right choices for a two-mode Boolean, with the true choice first.
    pub modes: Option<[&'static str; 2]>,
    /// Labels of an enum parameter
    pub options: &'static [&'static str],
    /// Section heading in the Properties panel ("" = none)
    pub group: &'static str,
    /// An angle in turns (shown in degrees)
    pub angle: bool,
    /// The name of a package resource (bitmap / SVG)
    pub resource: bool,
}

impl ParameterDefinition {
    /// Bounds for numeric controls with a finite slider range.
    pub fn hard_limits(&self) -> (f32, f32) {
        self.numeric_bounds
    }
}
