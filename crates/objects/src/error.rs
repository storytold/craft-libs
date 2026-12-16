//! Why a payload could not be encoded or decoded.

use crate::limits::Limit;
use crate::model::{AssetId, ColourSpace, NodeId, ProfileId, SwatchId};

/// Why a payload could not be encoded or decoded.
#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// The bytes are not a craft-objects version 1 bundle.
    NotObjects,
    /// The payload is of another major version.
    Major(u64),
    /// The bundle could not be read or written, or went over a bundle read limit.
    Bundle(craft_document_bundle::Error),
    /// `objects.json` does not have the format's shape.
    Json(String),
    /// The payload went over a decode limit.
    Limit {
        /// The limit it went over.
        limit: Limit,
        /// The limit's value.
        max: usize,
    },
    /// Two nodes have the same id.
    DuplicateNode(NodeId),
    /// A group or fallback lists a node id that no node has.
    MissingNode(NodeId),
    /// A node is listed more than once, as a top-level node, a child or a fallback node.
    NodeListedTwice(NodeId),
    /// A node inside a fallback has a fallback of its own.
    NestedFallback(NodeId),
    /// A reference to an asset that is not in the payload.
    MissingAsset(AssetId),
    /// An asset with no bytes, which a bundle cannot hold.
    EmptyAsset(AssetId),
    /// A reference to a swatch that is not in the payload.
    MissingSwatch(SwatchId),
    /// A reference to a profile that is not in the payload.
    MissingProfile(ProfileId),
    /// A number that is infinite or NaN, which JSON cannot hold. `node` is the node it is in, or
    /// `None` for the header and resource tables.
    NonFinite {
        /// The node with the number.
        node: Option<NodeId>,
    },
    /// A colour with the wrong number of components for its space.
    Components {
        /// The colour's space.
        space: ColourSpace,
        /// How many components it has.
        found: usize,
    },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotObjects => f.write_str("not a craft-objects v1 bundle"),
            Self::Major(major) => write!(f, "craft-objects major version {major} is not version 1"),
            Self::Bundle(e) => write!(f, "{e}"),
            Self::Json(e) => write!(f, "objects.json: {e}"),
            Self::Limit { limit, max } => write!(f, "the payload goes over the {limit} limit of {max}"),
            Self::DuplicateNode(id) => write!(f, "two nodes have the id {id}"),
            Self::MissingNode(id) => write!(f, "no node has the id {id}"),
            Self::NodeListedTwice(id) => write!(f, "node {id} is listed more than once"),
            Self::NestedFallback(id) => write!(f, "node {id} is in a fallback and has a fallback of its own"),
            Self::MissingAsset(id) => write!(f, "no asset has the id {id}"),
            Self::EmptyAsset(id) => write!(f, "asset {id} has no bytes"),
            Self::MissingSwatch(id) => write!(f, "no swatch has the index {id}"),
            Self::MissingProfile(id) => write!(f, "no profile has the index {id}"),
            Self::NonFinite { node: Some(id) } => write!(f, "node {id} has a number that is infinite or NaN"),
            Self::NonFinite { node: None } => f.write_str("the header or a resource has a number that is infinite or NaN"),
            Self::Components { space, found } => write!(f, "a {space:?} colour has {found} components"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Bundle(e) => Some(e),
            _ => None,
        }
    }
}

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Self::Json(e.to_string())
    }
}
