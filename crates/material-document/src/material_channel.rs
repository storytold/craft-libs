use serde::{Deserialize, Serialize};

/// Texture channels supported by the material preview
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MaterialChannel {
    BaseColor,
    Normal,
    Roughness,
    Metallic,
    Height,
    AmbientOcclusion,
    Emissive,
    Opacity,
    /// How much light scatters under the surface
    Scattering,
    /// The color of the light that scatters under the surface
    ScatteringColor,
}

impl MaterialChannel {
    pub const ALL: [Self; 10] = [
        Self::BaseColor,
        Self::Normal,
        Self::Roughness,
        Self::Metallic,
        Self::Height,
        Self::AmbientOcclusion,
        Self::Emissive,
        Self::Opacity,
        Self::Scattering,
        Self::ScatteringColor,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::BaseColor => "baseColor",
            Self::Normal => "normal",
            Self::Roughness => "roughness",
            Self::Metallic => "metallic",
            Self::Height => "height",
            Self::AmbientOcclusion => "ambientOcclusion",
            Self::Emissive => "emissive",
            Self::Opacity => "opacity",
            Self::Scattering => "scattering",
            Self::ScatteringColor => "scatteringColor",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::BaseColor => "Base color",
            Self::Normal => "Normal",
            Self::Roughness => "Roughness",
            Self::Metallic => "Metallic",
            Self::Height => "Height",
            Self::AmbientOcclusion => "Ambient occlusion",
            Self::Emissive => "Emissive",
            Self::Opacity => "Opacity",
            Self::Scattering => "Scattering",
            Self::ScatteringColor => "Scattering color",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|channel| channel.id().eq_ignore_ascii_case(id))
            .or_else(|| id.eq_ignore_ascii_case("diffuse").then_some(Self::BaseColor))
    }
}
