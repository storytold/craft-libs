use super::WarpSampling;
use craft_material_document::OutputFormat;
use std::hash::{Hash, Hasher};

/// Sources index the initial grayscale planes followed by the preceding filter results
#[derive(Clone, Copy)]
pub enum GrayFilter {
    DirectionalWarp { source: usize, map: usize, sampling: WarpSampling },
    Switch { foreground: usize, background: usize, opacity: f32, destination: OutputFormat },
}

impl Hash for GrayFilter {
    fn hash<H: Hasher>(&self, state: &mut H) {
        std::mem::discriminant(self).hash(state);
        self.inputs().hash(state);
        self.destination().hash(state);
        match self {
            Self::DirectionalWarp { sampling, .. } => {
                sampling.step.map(f32::to_bits).hash(state);
                sampling.tiling.hash(state);
            }
            Self::Switch { opacity, .. } => opacity.to_bits().hash(state),
        }
    }
}

impl GrayFilter {
    pub fn inputs(self) -> [usize; 2] {
        match self {
            Self::DirectionalWarp { source, map, .. } => [source, map],
            Self::Switch { foreground, background, .. } => [foreground, background],
        }
    }

    pub fn destination(self) -> OutputFormat {
        match self {
            Self::DirectionalWarp { sampling, .. } => sampling.destination,
            Self::Switch { destination, .. } => destination,
        }
    }

    pub fn definition(self) -> &'static str {
        match self {
            Self::DirectionalWarp { .. } => "directional_warp",
            Self::Switch { .. } => "blend",
        }
    }
}
