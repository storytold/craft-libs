//! A plug-in's panel and the question before a plug-in is installed, as the framework's components.

pub(crate) mod install;
pub(crate) mod panel;
#[cfg(feature = "suite")]
pub(crate) mod stories;

pub use install::{InstallPrompt, PromptText};
pub use panel::{PanelOutput, PluginPanel};
