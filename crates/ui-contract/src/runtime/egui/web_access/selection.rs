//! Translate AccessKit run positions to the UTF-16 offsets used by native HTML editors.
use accesskit::{Node, NodeId, Role, TextPosition, TextSelection};
use std::collections::HashMap;
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlInputElement, HtmlTextAreaElement};

pub(super) struct EditorRuns {
    runs: Vec<(NodeId, Vec<u32>)>,
    selection: Option<TextSelection>,
}
impl EditorRuns {
    pub(super) fn new(owner: &Node, nodes: &HashMap<NodeId, (Node, Element)>) -> Self {
        let mut runs = Vec::new();
        let value = owner.value().unwrap_or_default();
        let mut remaining = value;
        let mut offset = 0;
        let mut pending: Vec<_> = owner.children().iter().rev().collect();
        while let Some(id) = pending.pop() {
            let Some((node, _)) = nodes.get(id) else { continue };
            if node.is_hidden() {
                continue;
            }
            if node.role() != Role::TextRun {
                pending.extend(node.children().iter().rev());
                continue;
            }
            let text = node.value().unwrap_or_default();
            let Some(start) = remaining.find(text) else { continue };
            offset += remaining[..start].encode_utf16().count() as u32;
            remaining = &remaining[start + text.len()..];
            let mut bounds = vec![offset];
            let mut bytes = text;
            for &length in node.character_lengths() {
                let Some((ch, rest)) = bytes.split_at_checked(usize::from(length)) else { break };
                offset += ch.encode_utf16().count() as u32;
                bounds.push(offset);
                bytes = rest;
            }
            runs.push((*id, bounds));
        }
        Self { runs, selection: owner.text_selection().copied() }
    }
    fn offset(&self, pos: TextPosition) -> Option<u32> {
        self.runs.iter().find(|(id, _)| *id == pos.node)?.1.get(pos.character_index).copied()
    }
    fn position(&self, offset: u32) -> Option<TextPosition> {
        let (id, bounds) = self.runs.iter().rev().find(|(_, bounds)| bounds[0] <= offset).or_else(|| self.runs.first())?;
        Some(TextPosition { node: *id, character_index: bounds.partition_point(|&n| n <= offset).saturating_sub(1) })
    }
    pub(super) fn read(&mut self, el: &Element) -> Option<TextSelection> {
        let (anchor, focus) = endpoints(el)?;
        let selection = TextSelection { anchor: self.position(anchor)?, focus: self.position(focus)? };
        (self.selection.replace(selection) != Some(selection)).then_some(selection)
    }
    pub(super) fn write(&self, el: &Element) {
        let Some(s) = self.selection else { return };
        let (Some(a), Some(f)) = (self.offset(s.anchor), self.offset(s.focus)) else { return };
        if endpoints(el) == Some((a, f)) {
            return;
        }
        let direction = if a > f { "backward" } else { "forward" };
        if let Some(input) = el.dyn_ref::<HtmlInputElement>() {
            let _ = input.set_selection_range_with_direction(a.min(f), a.max(f), direction);
        } else if let Some(area) = el.dyn_ref::<HtmlTextAreaElement>() {
            let _ = area.set_selection_range_with_direction(a.min(f), a.max(f), direction);
        }
    }
}
fn endpoints(el: &Element) -> Option<(u32, u32)> {
    let (start, end, direction) = if let Some(input) = el.dyn_ref::<HtmlInputElement>() {
        (input.selection_start().ok()??, input.selection_end().ok()??, input.selection_direction().ok()?)
    } else {
        let area = el.dyn_ref::<HtmlTextAreaElement>()?;
        (area.selection_start().ok()??, area.selection_end().ok()??, area.selection_direction().ok()?)
    };
    Some(if direction.as_deref() == Some("backward") { (end, start) } else { (start, end) })
}
