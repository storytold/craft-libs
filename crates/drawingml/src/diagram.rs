//! SmartArt (`dgm:`): a diagram's layout and its outline of nodes.

use serde::{Deserialize, Serialize};

use crate::MediaId;

/// A SmartArt diagram's data: its layout and its outline of nodes (the Text Pane).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Diagram {
    /// The layout: list, blockList, hBulletList, process, chevron, verticalProcess, stepUp, cycle,
    /// blockCycle, radial, hierarchy, pyramid, invertedPyramid, matrix or titledMatrix.
    pub kind: String,
    pub nodes: Vec<DiagramNode>,
    /// SmartArt Style: `flat` (default), `subtle`, `intense` or `outline`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub style: String,
    /// Change Colors: `colorful` (default: each shape its own accent) or `accent1`…`accent6`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub colors: String,
    /// Font size, in points, set for every node's text; none = sized automatically, all alike.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f64>,
    /// Font colour set for every node's text; none = the colours the graphic's style gives.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_color: Option<crate::style::ColorRef>,
    /// The group's shapes are the file's drawing, not generated from `nodes`: text typed into them
    /// isn't mapped back to nodes (the first outline edit regenerates them).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub imported: bool,
    /// PowerPoint's layout id (`layoutDef@uniqueId`) the diagram came with.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub layout_id: String,
    /// The file's own layout, quick style and colour definitions, written back unchanged while the
    /// layout isn't switched.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout_xml: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style_xml: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub colors_xml: Option<String>,
    /// The file's own data model (the format of each text, sizes set by hand, links…) and the parts
    /// it points to: (id, relationship type, the part as a media item). The first is the data,
    /// `data`, and the others have its id, a `/` and their own. Written back while the outline and
    /// the look are those of the file; empty once they change.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub data: Vec<(String, String, MediaId)>,
}

/// One line of the Text Pane: its text and outline level (0 = top level).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DiagramNode {
    pub text: String,
    pub level: u8,
    /// The picture shown in the node's picture placeholder (picture layouts).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picture: Option<MediaId>,
    /// An assistant (organisation charts): drawn beside its parent, off the row of its siblings.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub assistant: bool,
    /// The job title under the name (Name and Title Organization Chart).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
}

pub mod parts;
