//! [`CanvasBody`]: the keyed parts of what a canvas body paints, in the access tree.

use std::sync::Arc;

use super::canvas_space;
use super::words::CanvasWords;
use crate::contract::BodyCx;
use crate::runtime::access::{self, Name, Role, SubDecl, SubNode};
use crate::runtime::memory::key_salt;
use craft_behavior::PartKey;
use egui::Rect;

/// The part of a display part: `DISPLAY_PART.at(<key's salt>)`.
const DISPLAY_PART: PartKey = PartKey::new("display part");

/// What a canvas body registers with its canvas.
pub trait CanvasBody {
    /// Registers a display part of the canvas: an object of the picture the body paints (a clip's layer on a monitor)
    /// at `rect` on screen, keyed `key` as a whole, so automation finds it and reads its bounds in the one access tree,
    /// with no app-side registry. A display part is read only: it takes no focus and no press. The object a canvas
    /// control of the body edits stands for itself under its own key (the selected layer's `TransformBox` keyed the
    /// same): the body registers the parts it shows no control for. Outside a canvas it does nothing.
    fn display_part(&mut self, key: impl Into<Arc<str>>, rect: Rect);
}

impl CanvasBody for BodyCx<'_> {
    fn display_part(&mut self, key: impl Into<Arc<str>>, rect: Rect) {
        let Some(canvas) = canvas_space(&self.env).and_then(|space| space.canvas()) else { return };
        let key = key.into();
        let mut node = SubNode::new(DISPLAY_PART.at(key_salt(&key)), Role::GRAPHICS_OBJECT);
        node.name = Name::Text(self.env.words::<CanvasWords>().display_part.as_str().to_owned());
        node.full_key(key);
        let decl = SubDecl {
            owner: canvas,
            component: "",
            node: &node,
            rect,
            // The part shows only inside the canvas's body, as its picture does.
            clip: self.rect,
            enabled: true,
            focusable: false,
            clickable: false,
            context_menu: false,
            active: false,
            face: None,
            label: "",
            parent: canvas,
        };
        access::report_sub(self.memory.ctx(), &decl);
    }
}
