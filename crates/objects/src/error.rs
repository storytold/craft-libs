//! Why a payload could not be encoded or decoded.

use crate::limits::Limit;
use crate::model::{AssetId, CharStyleId, ColourSpace, FontId, NodeId, ParaStyleId, ProfileId, StoryId, SwatchId};

/// Why a payload could not be encoded or decoded.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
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
    /// A node inside a fallback has requirements.
    FallbackRequires(NodeId),
    /// A node inside a fallback is a text node.
    FallbackText(NodeId),
    /// A node has requirements and no fallback; encoding refuses it.
    RequiresWithoutFallback(NodeId),
    /// The payload requires a feature this crate does not know.
    UnknownRequirement(String),
    /// A gradient's stops are in more than one colour space or profile.
    MixedGradientSpaces,
    /// A reference to an asset that is not in the payload.
    MissingAsset(AssetId),
    /// An asset with no bytes, which a bundle cannot hold.
    EmptyAsset(AssetId),
    /// A reference to a swatch that is not in the payload.
    MissingSwatch(SwatchId),
    /// A reference to a profile that is not in the payload.
    MissingProfile(ProfileId),
    /// A reference to a font that is not in the payload.
    MissingFont(FontId),
    /// A reference to a character style that is not in the payload.
    MissingCharStyle(CharStyleId),
    /// A reference to a paragraph style that is not in the payload.
    MissingParaStyle(ParaStyleId),
    /// A text node names a story that is not in the payload.
    MissingStory(StoryId),
    /// A story's runs do not add up to its text's length.
    RunLengths(StoryId),
    /// A story's run ends inside a UTF-8 character.
    RunBoundary(StoryId),
    /// A story does not have one paragraph per line of its text.
    Paragraphs {
        /// The story.
        story: StoryId,
        /// How many paragraphs its text has: one more than its `\n` count.
        expected: usize,
        /// How many paragraphs it lists.
        found: usize,
    },
    /// A story lists a frame that is not a text node of that story.
    StoryFrame {
        /// The story.
        story: StoryId,
        /// The node it lists.
        node: NodeId,
    },
    /// A story lists the same frame more than once.
    FrameListedTwice {
        /// The story.
        story: StoryId,
        /// The node it lists again.
        node: NodeId,
    },
    /// A text node is not in its story's frames.
    UnlistedFrame(NodeId),
    /// A number that is infinite or NaN, which JSON cannot hold, or a rendered fallback whose
    /// transform times its node's is. `node` is the node it is in, or `None` for the header and
    /// resource tables.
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
            Self::FallbackRequires(id) => write!(f, "node {id} is in a fallback and has requirements"),
            Self::FallbackText(id) => write!(f, "node {id} is in a fallback and is a text node"),
            Self::RequiresWithoutFallback(id) => write!(f, "node {id} has requirements and no fallback"),
            Self::UnknownRequirement(name) => write!(f, "the payload requires {name:?}, which this reader does not know"),
            Self::MixedGradientSpaces => f.write_str("a gradient's stops are in more than one colour space"),
            Self::MissingAsset(id) => write!(f, "no asset has the id {id}"),
            Self::EmptyAsset(id) => write!(f, "asset {id} has no bytes"),
            Self::MissingSwatch(id) => write!(f, "no swatch has the index {id}"),
            Self::MissingProfile(id) => write!(f, "no profile has the index {id}"),
            Self::MissingFont(id) => write!(f, "no font has the index {id}"),
            Self::MissingCharStyle(id) => write!(f, "no character style has the index {id}"),
            Self::MissingParaStyle(id) => write!(f, "no paragraph style has the index {id}"),
            Self::MissingStory(id) => write!(f, "no story has the index {id}"),
            Self::RunLengths(id) => write!(f, "the runs of story {id} do not add up to its text's length"),
            Self::RunBoundary(id) => write!(f, "a run of story {id} ends inside a character"),
            Self::Paragraphs { story, expected, found } => write!(f, "story {story} has {expected} paragraphs of text but lists {found}"),
            Self::StoryFrame { story, node } => write!(f, "story {story} lists node {node}, which is not a text node of that story"),
            Self::FrameListedTwice { story, node } => write!(f, "story {story} lists node {node} more than once"),
            Self::UnlistedFrame(id) => write!(f, "text node {id} is not in its story's frames"),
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
