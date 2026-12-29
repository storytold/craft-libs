use crate::MetadataKind;
use serde::{Deserialize, Serialize};

/// A resource reference uses its path inside the package and the file of an external package.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetadataEntry {
    pub key: String,
    #[serde(rename = "type")]
    pub kind: MetadataKind,
    pub value: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub package: String,
}

impl MetadataEntry {
    /// Package dependency for a resource URL, as stored by the SBS writer.
    pub fn dependency(&self) -> Option<&str> {
        (self.kind == MetadataKind::Url && !self.value.is_empty() && !self.value.contains("://") && !self.package.is_empty())
            .then_some(self.package.as_str())
    }
}
