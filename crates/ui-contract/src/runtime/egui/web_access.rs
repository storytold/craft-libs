//! Expose the settled egui accessibility tree beside its web canvas. Stable DOM elements keep
//! assistive-technology focus across incremental updates. The canvas remains the visual surface.
use accesskit::{Action, ActionData, ActionRequest, AriaCurrent, HasPopup, Invalid, Live, Node, NodeId, Role, Toggled, TreeId, TreeUpdate};
use egui::{Context, RawInput};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::atomic::{AtomicU32, Ordering},
};
use wasm_bindgen::{JsCast, closure::Closure};
use web_sys::{Document, Element, Event, HtmlElement, HtmlInputElement, HtmlTextAreaElement, KeyboardEvent, MutationObserver, MutationObserverInit};

thread_local! {
    static HOSTS:RefCell<HashMap<u32,Mirror>>=RefCell::new(HashMap::new());
}
pub(super) struct Bridge(u32);
impl Default for Bridge {
    fn default() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}
impl Bridge {
    pub(super) fn input(&self, raw: &mut RawInput) {
        HOSTS.with_borrow(|hosts| {
            if let Some(host) = hosts.get(&self.0) {
                raw.events.append(&mut host.inbox.borrow_mut());
            }
        });
    }
    /// Writes `update` to the page. `own_sizes` has the size of its own set for each item whose holder does not have it.
    pub(super) fn output(&self, update: &TreeUpdate, own_sizes: &HashMap<NodeId, usize>) {
        if update.tree_id != TreeId::ROOT {
            return;
        }
        HOSTS.with_borrow_mut(|hosts| {
            if hosts.get(&self.0).is_some_and(|h| !h.canvas.is_connected()) {
                hosts.remove(&self.0);
            }
            if let Some(host) = hosts.get_mut(&self.0) {
                host.update(update, own_sizes);
            }
        });
    }
    pub(super) fn attach(&self, ctx: &Context, canvas: &Element) -> bool {
        let Some(host) = Mirror::new(self.0, canvas, ctx) else { return false };
        HOSTS.with_borrow_mut(|h| h.insert(self.0, host));
        true
    }
    pub(super) fn close(&self) {
        HOSTS.with_borrow_mut(|h| h.remove(&self.0));
    }
}
impl Drop for Bridge {
    fn drop(&mut self) {
        let _ = HOSTS.try_with(|hosts| {
            if let Ok(mut h) = hosts.try_borrow_mut() {
                h.remove(&self.0);
            }
        });
    }
}

mod aria;
mod selection;
use selection::EditorRuns;

/// Marks a range input whose node has no value.
const UNSET: &str = "data-craft-unset";

/// What a range input with no value reads as when its node gives no text: the dash a control with no value shows.
const NO_VALUE: &str = "\u{2014}";

type Listener = Closure<dyn FnMut(Event)>;
struct DomLifetime {
    observer: MutationObserver,
    _callback: Closure<dyn FnMut()>,
}
impl Drop for DomLifetime {
    fn drop(&mut self) {
        self.observer.disconnect();
    }
}

struct Mirror {
    id: u32,
    canvas: Element,
    root: Element,
    doc: Document,
    nodes: HashMap<NodeId, (Node, Element)>,
    parents: HashMap<NodeId, NodeId>,
    /// The size of its own set for each item whose holder does not have it.
    own_sizes: HashMap<NodeId, usize>,
    tree_root: Option<NodeId>,
    focus: Option<NodeId>,
    inbox: Rc<RefCell<Vec<egui::Event>>>,
    editors: Rc<RefCell<HashMap<NodeId, EditorRuns>>>,
    listeners: Vec<(&'static str, Listener)>,
    _lifetime: DomLifetime,
}
impl Mirror {
    fn new(id: u32, canvas: &Element, ctx: &Context) -> Option<Self> {
        let doc = canvas.owner_document()?;
        let root = doc.create_element("div").ok()?;
        root.set_attribute("data-craft-accessibility", &id.to_string()).ok()?;
        root.set_attribute(
            "style",
            "position:absolute;width:1px;height:1px;padding:0;margin:-1px;overflow:hidden;clip-path:inset(50%);white-space:nowrap;border:0",
        )
        .ok()?;
        canvas.parent_node()?.insert_before(&root, canvas.next_sibling().as_ref()).ok()?;
        let watched = canvas.clone();
        let callback = Closure::wrap(Box::new(move || {
            if !watched.is_connected() {
                // Do not drop the observer's closure while the browser is invoking it.
                wasm_bindgen_futures::spawn_local(async move {
                    HOSTS.with_borrow_mut(|hosts| {
                        if hosts.get(&id).is_some_and(|h| !h.canvas.is_connected()) {
                            hosts.remove(&id);
                        }
                    });
                });
            }
        }) as Box<dyn FnMut()>);
        let observer = MutationObserver::new(callback.as_ref().unchecked_ref()).ok()?;
        let options = MutationObserverInit::new();
        options.set_child_list(true);
        options.set_subtree(true);
        observer.observe_with_options(&doc, &options).ok()?;
        let mut host = Self {
            id,
            canvas: canvas.clone(),
            root,
            doc,
            nodes: HashMap::new(),
            parents: HashMap::new(),
            own_sizes: HashMap::new(),
            tree_root: None,
            focus: None,
            inbox: Default::default(),
            editors: Default::default(),
            listeners: Vec::new(),
            _lifetime: DomLifetime { observer, _callback: callback },
        };
        let forwarded = Rc::new(RefCell::new(HashSet::new()));
        for event_name in ["click", "focusin", "focusout", "input", "keydown", "keyup", "select", "selectionchange"] {
            let forwarded = forwarded.clone();
            let queue = host.inbox.clone();
            let editors = host.editors.clone();
            let ctx = ctx.clone();
            let handler = Closure::wrap(Box::new(move |event: Event| {
                let Some(target) = event.target().and_then(|t| t.dyn_into::<Element>().ok()) else { return };
                let Ok(Some(element)) = target.closest("[data-craft-node]") else { return };
                let Some(node) = element.get_attribute("data-craft-node").and_then(|n| n.parse::<u64>().ok()) else { return };
                if event_name == "focusout" {
                    clear_password(&element);
                    return;
                }
                if element.closest("[inert]").ok().flatten().is_some() || element.get_attribute("aria-disabled").as_deref() == Some("true") {
                    return;
                }
                if let Some(release) = event.dyn_ref::<KeyboardEvent>().and_then(|key_event| missed_release(key_event, &mut forwarded.borrow_mut())) {
                    queue.borrow_mut().push(release);
                    ctx.request_repaint();
                }
                if let Some(key_event) = event.dyn_ref::<KeyboardEvent>()
                    && let Some(key) = shortcut(key_event, &element, &mut forwarded.borrow_mut(), craft_keymap::egui::platform(&ctx))
                {
                    queue.borrow_mut().push(key);
                    event.prevent_default();
                    event.stop_propagation();
                    ctx.request_repaint();
                    return;
                }
                let activate =
                    || [Action::Click, Action::Expand, Action::Collapse].into_iter().find(|a| element.has_attribute(&flag(*a))).map(|a| (a, None));
                let action = match event_name {
                    "click" => activate(),
                    "select" | "selectionchange" => editors
                        .borrow_mut()
                        .get_mut(&NodeId(node))
                        .and_then(|runs| runs.read(&element))
                        .map(|s| (Action::SetTextSelection, Some(ActionData::SetTextSelection(s)))),
                    "focusin" => Some((Action::Focus, None)),
                    "input" if element.dyn_ref::<HtmlTextAreaElement>().is_some() => {
                        element.dyn_ref::<HtmlTextAreaElement>().map(|el| (Action::SetValue, Some(ActionData::Value(el.value().into_boxed_str()))))
                    }
                    "input" => element.dyn_ref::<HtmlInputElement>().and_then(|input| {
                        let value = match input.type_().as_str() {
                            "range" | "number" => {
                                let number = input.value_as_number();
                                if !number.is_finite() {
                                    return None;
                                }
                                ActionData::NumericValue(number)
                            }
                            _ => ActionData::Value(input.value().into_boxed_str()),
                        };
                        Some((Action::SetValue, Some(value)))
                    }),
                    "keydown" => event.dyn_ref::<KeyboardEvent>().and_then(|key| match key.key().as_str() {
                        "Enter" | " " if element.dyn_ref::<HtmlInputElement>().is_none() && element.dyn_ref::<HtmlTextAreaElement>().is_none() => {
                            activate()
                        }
                        "ArrowUp" | "ArrowRight"
                            if element.dyn_ref::<HtmlInputElement>().is_none() && element.dyn_ref::<HtmlTextAreaElement>().is_none() =>
                        {
                            Some((Action::Increment, None))
                        }
                        "ArrowDown" | "ArrowLeft"
                            if element.dyn_ref::<HtmlInputElement>().is_none() && element.dyn_ref::<HtmlTextAreaElement>().is_none() =>
                        {
                            Some((Action::Decrement, None))
                        }
                        _ => None,
                    }),
                    _ => None,
                };
                let Some((action, data)) = action else { return };
                if !element.has_attribute(&flag(action)) {
                    return;
                }
                if event_name == "keydown" {
                    event.prevent_default();
                }
                event.stop_propagation();
                queue.borrow_mut().push(egui::Event::AccessKitActionRequest(ActionRequest {
                    action,
                    target_tree: TreeId::ROOT,
                    target_node: NodeId(node),
                    data,
                }));
                ctx.request_repaint();
            }) as Box<dyn FnMut(Event)>);
            host.root.add_event_listener_with_callback(event_name, handler.as_ref().unchecked_ref()).ok()?;
            host.listeners.push((event_name, handler));
        }
        Some(host)
    }
    fn update(&mut self, update: &TreeUpdate, own_sizes: &HashMap<NodeId, usize>) {
        let mut dirty = HashSet::new();
        let mut changed = Vec::new();
        let mut replaced = Vec::new();
        let mut detached = Vec::new();
        let mut root_changed = false;
        if let Some(info) = &update.tree
            && self.tree_root != Some(info.root)
        {
            detached.extend(self.tree_root.replace(info.root));
            root_changed = true;
        }
        let focused_before = self.doc.active_element().filter(|e| self.root.contains(Some(e)));
        for (id, node) in &update.nodes {
            if self.nodes.get_mut(id).is_some_and(|(old, _)| same_dom_content(old, node)) {
                continue;
            }
            changed.push(*id);
            let (tag, input) = tag(node);
            let element = self.nodes.get(id).filter(|(_, e)| e.tag_name().eq_ignore_ascii_case(tag)).map(|(_, e)| e.clone());
            let el = match element {
                Some(el) => el,
                None => {
                    let Ok(el) = self.doc.create_element(tag) else { continue };
                    replaced.push(*id);
                    if let Some((_, old)) = self.nodes.get(id) {
                        clear_password(old);
                        old.remove();
                    }
                    let _ = el.set_attribute("id", &self.dom_id(*id));
                    let _ = el.set_attribute("data-craft-node", &id.0.to_string());
                    el
                }
            };
            if self.nodes.get(id).is_none_or(|(old, _)| old.children() != node.children()) {
                dirty.insert(*id);
                if let Some((old, _)) = self.nodes.get(id) {
                    for child in old.children() {
                        self.parents.remove(child);
                        detached.push(*child);
                    }
                }
            }
            if !node.children().is_empty() && self.nodes.get(id).is_some_and(|(old, _)| old.children().is_empty()) {
                el.set_text_content(None);
            }
            self.semantics(&el, node, input);
            self.nodes.insert(*id, (node.clone(), el));
        }
        for parent in &dirty {
            if let Some((node, _)) = self.nodes.get(parent) {
                self.parents.extend(node.children().iter().map(|child| (*child, *parent)));
            }
        }
        for id in replaced {
            if let Some(parent) = self.parents.get(&id) {
                dirty.insert(*parent);
            }
            root_changed |= Some(id) == self.tree_root;
            detached.push(id);
            // A replacement element starts empty even when its AccessKit children are unchanged.
            dirty.insert(id);
        }
        // Break old DOM ancestry before installing new edges, including when a child becomes its parent's parent.
        for id in &detached {
            if let Some((_, el)) = self.nodes.get(id) {
                let expected =
                    if Some(*id) == self.tree_root { Some(&self.root) } else { self.parents.get(id).and_then(|p| self.nodes.get(p)).map(|(_, e)| e) };
                if el.parent_element().is_some_and(|p| Some(&p) != expected) {
                    el.remove();
                }
            }
        }
        if root_changed && let Some((_, el)) = self.tree_root.and_then(|id| self.nodes.get(&id)) {
            children(&self.root, std::iter::once(el));
        }
        for id in dirty {
            if let Some((node, el)) = self.nodes.get(&id) {
                children(el, node.children().iter().filter_map(|id| self.nodes.get(id).map(|(_, e)| e)));
            }
        }
        while let Some(id) = detached.pop() {
            if Some(id) != self.tree_root
                && !self.parents.contains_key(&id)
                && let Some((node, el)) = self.nodes.remove(&id)
            {
                clear_password(&el);
                el.remove();
                self.editors.borrow_mut().remove(&id);
                for child in node.children() {
                    if self.parents.get(child) == Some(&id) {
                        self.parents.remove(child);
                        detached.push(*child);
                    }
                }
            }
        }
        let differs = |id: &&NodeId| self.own_sizes.get(*id) != own_sizes.get(*id);
        let resized: Vec<NodeId> = changed.iter().chain(self.own_sizes.keys().chain(own_sizes.keys()).filter(differs)).copied().collect();
        self.own_sizes.clone_from(own_sizes);
        self.say_set_sizes(&resized);
        let mut ancestors = HashSet::new();
        for id in changed {
            let mut at = Some(id);
            while let Some(id) = at {
                if !ancestors.insert(id) {
                    break;
                }
                let Some((node, el)) = self.nodes.get(&id) else { break };
                if node.supports_action(Action::SetTextSelection)
                    && (el.dyn_ref::<HtmlInputElement>().is_some() || el.dyn_ref::<HtmlTextAreaElement>().is_some())
                {
                    {
                        let runs = EditorRuns::new(node, &self.nodes);
                        runs.write(el);
                        self.editors.borrow_mut().insert(id, runs);
                    }
                    break;
                }
                self.editors.borrow_mut().remove(&id);
                at = self.parents.get(&id).copied();
            }
        }
        let focus_changed = self.focus.replace(update.focus) != Some(update.focus);
        let active = self.doc.active_element();
        if focused_before.is_some()
            && (focus_changed || active != focused_before)
            && let Some((_, el)) = self.nodes.get(&update.focus)
            && el.closest("[inert]").ok().flatten().is_none()
            && active.as_ref() != Some(el)
            && let Some(html) = el.dyn_ref::<HtmlElement>()
        {
            let _ = html.focus();
        }
    }
    /// Writes the size of its set on each item of `changed` and on each item a node of `changed` holds, itself or
    /// through generic containers: the holder has the size, so an item that did not change can have another one to say.
    fn say_set_sizes(&self, changed: &[NodeId]) {
        let mut items: HashSet<NodeId> = changed.iter().copied().collect();
        let mut holders = changed.to_vec();
        let mut seen = HashSet::new();
        while let Some(id) = holders.pop() {
            let Some((holder, _)) = self.nodes.get(&id).filter(|_| seen.insert(id)) else { continue };
            for child in holder.children() {
                let Some((node, _)) = self.nodes.get(child) else { continue };
                if node.position_in_set().is_some() {
                    items.insert(*child);
                }
                if node.role() == Role::GenericContainer {
                    holders.push(*child);
                }
            }
        }
        for id in items {
            let Some((node, el)) = self.nodes.get(&id) else { continue };
            let ancestors = std::iter::successors(self.parents.get(&id), |at| self.parents.get(at)).filter_map(|at| self.nodes.get(at));
            let own = self.own_sizes.get(&id).copied();
            attr(el, "aria-setsize", aria::set_size(node, role(node.role()), own, ancestors.map(|(node, _)| node)).as_deref());
        }
    }
    fn dom_id(&self, id: NodeId) -> String {
        format!("craft-access-{}-{}", self.id, id.0)
    }
    fn semantics(&self, e: &Element, n: &Node, input: Option<&str>) {
        let mut kind = role(n.role());
        let (mut now, mut min, mut max) = (n.numeric_value(), n.min_numeric_value(), n.max_numeric_value());
        if n.role() == Role::Meter {
            // Audio peaks can be below the floor of their lane. Expose the displayed range.
            // A meter waiting for its first reading has no current value to announce.
            match (now, min, max) {
                (Some(value), Some(lo), Some(hi)) if value.is_finite() && lo.is_finite() && hi.is_finite() && lo <= hi => {
                    now = Some(value.clamp(lo, hi));
                }
                _ => {
                    kind = Some("group");
                    (now, min, max) = (None, None, None);
                }
            }
        }
        let unset = n.role() == Role::Slider && now.is_none();
        // A range input always holds a number: with no value, the browser puts it in the middle of the range.
        attr(e, UNSET, (input == Some("range") && unset).then_some(""));
        attr(e, "role", kind);
        // ARIA gives a button no value, and `aria-label` hides its text, so a button's text value leads its description.
        // A valid `aria-describedby` reference overrides `aria-description` (an open tooltip adds one), so then the
        // value follows the name instead. A button without a label is named by its text, which is its value, so it
        // has nothing to add.
        let value = n.value().filter(|_| kind == Some("button") && now.is_none() && n.label().is_some());
        let referenced = !n.described_by().is_empty();
        match (n.label(), value.filter(|_| referenced)) {
            (Some(label), Some(value)) => attr(e, "aria-label", Some(&format!("{label}. {value}"))),
            (label, _) => attr(e, "aria-label", label),
        }
        let value = value.filter(|_| !referenced);
        match (value, n.description()) {
            (Some(value), Some(description)) => attr(e, "aria-description", Some(&format!("{value}. {description}"))),
            (value, description) => attr(e, "aria-description", value.or(description)),
        }
        attr(e, "inert", n.is_hidden().then_some(""));
        attr(e, "aria-hidden", n.is_hidden().then_some("true"));
        attr(e, "aria-disabled", n.is_disabled().then_some("true"));
        attr(e, "aria-readonly", (n.is_read_only() || shown_only(n)).then_some("true"));
        attr(e, "aria-selected", n.is_selected().map(boolean));
        attr(e, "aria-expanded", n.is_expanded().map(boolean));
        states(e, n);
        for (name, value) in aria::placed(n, kind) {
            attr(e, name, value.as_deref());
        }
        // Buttons expose a pressed state. Clear the other attribute too when a DOM element changes roles.
        let toggled = n.toggled().map(|s| match s {
            Toggled::False => "false",
            Toggled::True => "true",
            Toggled::Mixed => "mixed",
        });
        attr(e, "aria-pressed", toggled.filter(|_| kind == Some("button")));
        attr(e, "aria-checked", toggled.filter(|_| kind != Some("button")));
        attr(
            e,
            "aria-live",
            n.live().map(|l| match l {
                Live::Off => "off",
                Live::Polite => "polite",
                Live::Assertive => "assertive",
            }),
        );
        for (name, refs) in [("aria-labelledby", n.labelled_by()), ("aria-describedby", n.described_by()), ("aria-controls", n.controls())] {
            let ids = refs.iter().map(|id| self.dom_id(*id)).collect::<Vec<_>>().join(" ");
            attr(e, name, (!ids.is_empty()).then_some(&ids));
        }
        attr(e, "aria-placeholder", n.placeholder());
        for (name, num) in [("aria-valuenow", now), ("aria-valuemin", min), ("aria-valuemax", max)] {
            attr(e, name, num.map(|v| v.to_string()).as_deref());
        }
        // Announce an empty slider's text or its empty value marker.
        let unset_text = unset.then(|| n.value().filter(|text| !text.is_empty()).unwrap_or(NO_VALUE));
        attr(e, "aria-valuetext", unset_text.or_else(|| n.value().filter(|_| now.is_some())));
        attr(e, "tabindex", n.supports_action(Action::Focus).then_some("0"));
        for action in [
            Action::Focus,
            Action::Click,
            Action::SetValue,
            Action::SetTextSelection,
            Action::Increment,
            Action::Decrement,
            Action::Expand,
            Action::Collapse,
        ] {
            attr(e, &flag(action), n.supports_action(action).then_some(""));
        }
        if let Some(input) = input
            && let Some(el) = e.dyn_ref::<HtmlInputElement>()
        {
            if el.type_() != input {
                el.set_value("");
                el.set_type(input);
            }
            el.set_disabled(n.is_disabled());
            el.set_read_only(n.is_read_only());
            for (name, value) in [("min", n.min_numeric_value()), ("max", n.max_numeric_value())] {
                attr(e, name, value.map(|v| v.to_string()).as_deref());
            }
            let step = n.numeric_value_step().map(|v| v.to_string());
            attr(e, "step", step.as_deref().or_else(|| matches!(input, "range" | "number").then_some("any")));
            // AccessKit exposes only a mask. The focused native input owns the user's draft.
            if input == "password" {
                return;
            }
            let value = if matches!(input, "range" | "number") {
                n.numeric_value().map(|value| value.to_string()).unwrap_or_default()
            } else {
                n.value().unwrap_or_default().to_owned()
            };
            if el.value() != value {
                el.set_value(&value);
            }
        } else if let Some(text) = e.dyn_ref::<HtmlTextAreaElement>() {
            text.set_disabled(n.is_disabled());
            text.set_read_only(n.is_read_only());
            let value = n.value().unwrap_or_default();
            if text.value() != value {
                text.set_value(value);
            }
        } else if n.children().is_empty() {
            e.set_text_content(n.value().or(n.label()));
        }
    }
}
fn clear_password(element: &Element) {
    if let Some(input) = element.dyn_ref::<HtmlInputElement>()
        && input.type_() == "password"
    {
        input.set_value("");
    }
}

/// The release the app is still owed for a forwarded key that goes down anew: its `keyup` went to an element outside the
/// mirror. The key is no longer the app's then, so its new press and repeats go where a first press does.
fn missed_release(event: &KeyboardEvent, forwarded: &mut HashSet<egui::Key>) -> Option<egui::Event> {
    let key = egui::Key::from_name(&event.key())?;
    let owed = event.type_() == "keydown" && !event.repeat() && forwarded.remove(&key);
    owed.then_some(egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: egui::Modifiers::NONE })
}

fn shortcut(event: &KeyboardEvent, element: &Element, forwarded: &mut HashSet<egui::Key>, platform: craft_keymap::Platform) -> Option<egui::Event> {
    use egui::Key;
    let key = Key::from_name(&event.key())?;
    let pressed = event.type_() == "keydown";
    let modifiers =
        craft_keymap::Mods { alt: event.alt_key(), ctrl: event.ctrl_key(), shift: event.shift_key(), cmd: platform.is_mac() && event.meta_key() }
            .to_egui(platform);
    if pressed {
        let input = element.dyn_ref::<HtmlInputElement>();
        let editing = input.is_some() || element.dyn_ref::<HtmlTextAreaElement>().is_some();
        let editing_key = matches!(
            key,
            Key::A
                | Key::C
                | Key::V
                | Key::X
                | Key::Y
                | Key::Z
                | Key::Insert
                | Key::Delete
                | Key::Backspace
                | Key::ArrowLeft
                | Key::ArrowRight
                | Key::ArrowUp
                | Key::ArrowDown
                | Key::Home
                | Key::End
                | Key::PageUp
                | Key::PageDown
        );
        // The app handles arrows on an unset range input and keeps handling repeats after the input gains a value.
        let range_arrow =
            matches!(key, Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown) && input.is_some_and(|input| input.type_() == "range");
        let range_step = range_arrow && (element.has_attribute(UNSET) || event.repeat() && forwarded.contains(&key));
        let function_key = event.key().strip_prefix('F').is_some_and(|n| n.parse::<u8>().is_ok_and(|n| (1..=35).contains(&n)));
        if event.is_composing()
            || event.get_modifier_state("AltGraph")
            || key == Key::Tab
            || !(key == Key::Escape || function_key || range_step || (modifiers.command || modifiers.ctrl) && !(editing && editing_key))
        {
            return None;
        }
        forwarded.insert(key);
    } else if !forwarded.remove(&key) {
        return None;
    }
    Some(egui::Event::Key { key, physical_key: None, pressed, repeat: event.repeat(), modifiers })
}

// The offscreen DOM has no geometry. Update the cached geometry before comparing the
// semantic data so moving controls keep their elements, text and selection untouched.
fn same_dom_content(old: &mut Node, node: &Node) -> bool {
    if old.bounds() != node.bounds() {
        match node.bounds() {
            Some(bounds) => old.set_bounds(bounds),
            None => old.clear_bounds(),
        }
    }
    if old.transform() != node.transform() {
        match node.transform() {
            Some(transform) => old.set_transform(*transform),
            None => old.clear_transform(),
        }
    }
    old == node
}
fn children<'a>(parent: &Element, ordered: impl Iterator<Item = &'a Element>) {
    for (i, el) in ordered.enumerate() {
        let here = parent.children().item(i as u32);
        if here.as_ref() != Some(el) {
            let _ = parent.insert_before(el, here.as_ref().map(AsRef::as_ref));
        }
    }
}
fn attr(e: &Element, k: &str, v: Option<&str>) {
    if let Some(v) = v {
        if e.get_attribute(k).as_deref() != Some(v) {
            let _ = e.set_attribute(k, v);
        }
    } else if e.has_attribute(k) {
        let _ = e.remove_attribute(k);
    }
}
/// The kind of popup a node opens, and whether it is required, busy, invalid or the current one of its set.
fn states(e: &Element, n: &Node) {
    attr(
        e,
        "aria-haspopup",
        n.has_popup().map(|kind| match kind {
            HasPopup::Menu => "menu",
            HasPopup::Listbox => "listbox",
            HasPopup::Tree => "tree",
            HasPopup::Grid => "grid",
            HasPopup::Dialog => "dialog",
        }),
    );
    attr(e, "aria-required", n.is_required().then_some("true"));
    attr(e, "aria-busy", n.is_busy().then_some("true"));
    attr(
        e,
        "aria-invalid",
        n.invalid().map(|kind| match kind {
            Invalid::True => "true",
            Invalid::Grammar => "grammar",
            Invalid::Spelling => "spelling",
        }),
    );
    attr(
        e,
        "aria-current",
        n.aria_current().map(|kind| match kind {
            AriaCurrent::False => "false",
            AriaCurrent::True => "true",
            AriaCurrent::Page => "page",
            AriaCurrent::Step => "step",
            AriaCurrent::Location => "location",
            AriaCurrent::Date => "date",
            AriaCurrent::Time => "time",
        }),
    );
}
fn boolean(v: bool) -> &'static str {
    if v { "true" } else { "false" }
}
fn flag(a: Action) -> String {
    format!("data-action-{}", a as u8)
}
/// A slider that takes neither a value nor a step: its number is only shown.
fn shown_only(n: &Node) -> bool {
    n.role() == Role::Slider && !n.is_disabled() && ![Action::SetValue, Action::Increment, Action::Decrement].iter().any(|a| n.supports_action(*a))
}
fn tag(n: &Node) -> (&'static str, Option<&'static str>) {
    match n.role() {
        // The browser moves a range input itself, `readonly` or not, so a slider that takes no value is not one.
        Role::Slider if !n.is_disabled() && !n.supports_action(Action::SetValue) => ("div", None),
        Role::MultilineTextInput => ("textarea", None),
        Role::TextInput | Role::SearchInput | Role::EditableComboBox => ("input", Some("text")),
        Role::PasswordInput => ("input", Some("password")),
        Role::Slider => ("input", Some("range")),
        Role::SpinButton | Role::NumberInput => ("input", Some("number")),
        _ => ("div", None),
    }
}
fn role(r: Role) -> Option<&'static str> {
    Some(match r {
        Role::Button | Role::DefaultButton | Role::DisclosureTriangle => "button",
        Role::CheckBox => "checkbox",
        Role::RadioButton => "radio",
        Role::Switch => "switch",
        Role::TextInput | Role::PasswordInput | Role::MultilineTextInput => "textbox",
        Role::SearchInput => "searchbox",
        Role::SpinButton | Role::NumberInput => "spinbutton",
        Role::Slider => "slider",
        Role::MenuBar => "menubar",
        Role::Menu => "menu",
        Role::MenuItem => "menuitem",
        Role::MenuItemCheckBox => "menuitemcheckbox",
        Role::MenuItemRadio => "menuitemradio",
        Role::Grid => "grid",
        Role::GridCell => "gridcell",
        Role::Row => "row",
        Role::Table => "table",
        Role::Cell => "cell",
        Role::ColumnHeader => "columnheader",
        Role::RowHeader => "rowheader",
        Role::RowGroup => "rowgroup",
        Role::Toolbar => "toolbar",
        Role::Tree => "tree",
        Role::TreeItem => "treeitem",
        Role::Tab => "tab",
        Role::TabList => "tablist",
        Role::TabPanel => "tabpanel",
        Role::List => "list",
        Role::ListItem => "listitem",
        Role::ListBox | Role::MenuListPopup => "listbox",
        Role::ListBoxOption | Role::MenuListOption => "option",
        Role::ComboBox | Role::EditableComboBox => "combobox",
        Role::Image => "img",
        Role::Link => "link",
        Role::Heading => "heading",
        Role::Dialog => "dialog",
        Role::AlertDialog => "alertdialog",
        Role::Alert => "alert",
        Role::Status => "status",
        Role::Meter => "meter",
        Role::ProgressIndicator => "progressbar",
        Role::Splitter => "separator",
        Role::Tooltip => "tooltip",
        Role::RadioGroup => "radiogroup",
        Role::Region => "region",
        Role::Group | Role::Pane | Role::Canvas => "group",
        Role::Application | Role::Window => "application",
        Role::Document => "document",
        _ => return None,
    })
}
impl Drop for Mirror {
    fn drop(&mut self) {
        for (name, handler) in &self.listeners {
            let _ = self.root.remove_event_listener_with_callback(name, handler.as_ref().unchecked_ref());
        }
        for (node, element) in self.nodes.values() {
            if node.role() == Role::PasswordInput {
                clear_password(element);
            }
        }
        self.root.remove();
    }
}
