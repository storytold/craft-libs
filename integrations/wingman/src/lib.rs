//! Compile a pinned integration in its editor's own module scope.
//! The editor keeps its normal privacy, feature flags, and native command dispatch.
include!(concat!(env!("OUT_DIR"), "/bindings.rs"));

/// Keep each editor's build input in the Cargo package that owns it. A vendored
/// checkout has no prescribed directory layout between sibling packages.
#[doc(hidden)]
pub fn integration_patch(editor: &str) -> Option<&'static str> {
    macro_rules! editors {
        ($($name:literal),+) => {
            match editor {
                $($name => Some(include_str!(concat!("../editors/", $name, "/", $name, ".patch"))),)+
                _ => None,
            }
        };
    }
    editors!("deckcraft", "designcraft", "filmcraft", "gridcraft", "pdfcraft", "photocraft", "soundcraft", "wordcraft")
}
