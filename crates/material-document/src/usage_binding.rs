use serde::{Deserialize, Serialize};

/// The semantic and color space assigned to a set of graph port channels.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageBinding {
    pub name: String,
    pub components: Option<String>,
    pub color_space: Option<String>,
}
