//! The viewer's chrome: the options bar, the dock of panels and the window that holds them.

#[cfg(not(target_arch = "wasm32"))]
mod agents;
mod card;
mod compare;
mod context_bar;
mod describe;
mod dock;
mod inspect;
mod menus;
mod options;
mod overview;
mod panels;
mod persist;
mod sampler;
mod scenes;
mod shell;
mod status;
mod variants;

pub use card::{BodyShown, Card, CardEvents, CardStory, Look, StoryBody};
pub use context_bar::{ContextBar, Legend};
pub use dock::GallerySpecs;
pub use inspect::{Inspect, Inspected, region_key};
pub use menus::{MenuLists, Menus, label_of};
pub use options::options_bar;
pub use overview::{Spec, SpecStory, overview_card};
pub use persist::Persisted;
#[cfg(feature = "color-ui")]
pub use sampler::colour_wells;
pub use sampler::{show_components, show_states};
pub use scenes::{Marked, SidesLayout, document_tabs, group_places, places, show_sides};
pub use shell::{Gallery, workspace_switch};
pub use status::document_items;
