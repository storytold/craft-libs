//! Mock app windows, one per shell type the suite's apps use besides the canvas editor (`crate::mock`), composed from
//! library components only. No app crate is a dependency: each is mock content laid out after the reference
//! applications.

pub mod browse;
pub mod node_graph;
pub mod reader;
#[cfg(feature = "menu")]
pub mod ribbon;
pub(crate) mod stories;
pub mod timeline;

pub use stories::{MockApp, Shell};
