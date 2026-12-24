//! The Layer Style dialog's draft: the style being edited plus the dialog's own view state, and
//! the rules every edit follows.

use super::drag::{GradientOffsetDrag, PatternPhaseDrag, ShadowDrag};
use super::model::{EffectId, EffectInstance, EffectKind, LayerStyle, LayerStylePage, StyleParams, StyleValue};
use super::spec::EffectSpec;

/// The parameter that keeps an effect's own angle while Use Global Light shows the shared one.
const LOCAL_ANGLE: &str = "localAngle";

/// What the Layer Style dialog edits: the [`LayerStyle`], the text of its Name field when the host
/// shows one, and the dialog's view state (the page, the Blend If channel shown, the Preview check,
/// and a shadow, Gradient Overlay offset or Pattern Overlay phase drag in progress).
///
/// The app owns the draft for as long as the dialog is open. The dialog reports the style as the
/// value of its edits (`EditEvent<LayerStyle>`) and the view state beside them (the page, the
/// Blend If channel and Preview as `Option`s of what changed); the app keeps both, previews the
/// style while [`preview`](Self::preview) is on, applies [`style`](Self::style) as one history
/// step on OK and drops it on Cancel. Only the style is recorded by `Dialog::history`, so Undo
/// never moves the view or the name, the view state never reaches the document, and
/// [`render_hash`](Self::render_hash) ignores both: a page change or a new name re-renders nothing.
#[derive(Clone, Debug, PartialEq)]
pub struct LayerStyleDraft {
    /// The effect and blending values being edited.
    pub style: LayerStyle,
    /// The page shown.
    pub page: LayerStylePage,
    /// The Blend If entry shown on the Blending Options page, an index into
    /// `style.blending.blend_if`. When the host lists the entries (`LayerStyleDialog::blend_if_entries`)
    /// and leaves this one out, the page shows the first listed entry instead, and this field keeps
    /// the unlisted index until the user picks an entry.
    pub blend_if_channel: usize,
    /// The Preview check box: whether the host shows the draft on the canvas. On by default.
    pub preview: bool,
    /// The shadow or Satin drag in progress, from its press to its release.
    pub shadow_drag: Option<ShadowDrag>,
    /// The Gradient Overlay offset drag in progress, from its press to its release.
    pub gradient_drag: Option<GradientOffsetDrag>,
    /// The Pattern Overlay phase drag in progress, from its press to its release.
    pub pattern_drag: Option<PatternPhaseDrag>,
    /// The text of the Name field above the effect list: the host fills it with the layer's name and
    /// renames the layer on OK. `None`, the default, shows no Name field.
    pub name: Option<String>,
}

impl Default for LayerStyleDraft {
    fn default() -> Self {
        LayerStyleDraft::new(LayerStyle::default())
    }
}

impl LayerStyleDraft {
    /// A draft of `style` showing its first instance's page, or Blending Options when it has
    /// none, with Preview on.
    // pc: crates/ui-egui/src/dialogs/layer_style.rs:529-571 `initial_fields` (no page asked: the
    // first instance).
    pub fn new(style: LayerStyle) -> LayerStyleDraft {
        let page = style.effects.first().map_or(LayerStylePage::Blending, |e| LayerStylePage::Effect(e.id));
        LayerStyleDraft { style, page, blend_if_channel: 0, preview: true, shadow_drag: None, gradient_drag: None, pattern_drag: None, name: None }
    }

    /// Whether a drag on the image moves the selected effect's gradient offset now: a Gradient
    /// Overlay page is selected.
    pub fn drags_gradient(&self) -> bool {
        self.selected_kind() == Some(EffectKind::GradientOverlay)
    }

    /// A drag on the image moves the selected Gradient Overlay's hidden `offset` by the pointer's travel over the layer
    /// size. `start` is the press; `total` the movement since it. Whether the offset changed.
    ///
    /// The drag starts from the offset the page shows (the stored one clamped, else the spec
    /// default) on the press, and again when another instance became the selected one mid-press,
    /// counting the travel so far as its zero. A press that moved nothing writes nothing. Only
    /// the pass's own `total` is read, so a second pass in the same frame repeats the write.
    pub fn drag_gradient(&mut self, start: bool, total: [f64; 2], layer_size: [f64; 2]) -> bool {
        self.end_left_pattern_drag();
        let LayerStylePage::Effect(id) = self.page else {
            return false;
        };
        if !self.drags_gradient() {
            return false;
        }
        let default = match EffectSpec::photoshop(EffectKind::GradientOverlay).defaults.get("offset") {
            Some(StyleValue::Point(p)) => *p,
            _ => [0.0, 0.0],
        };
        let stored = self.style.effect(id).and_then(|e| e.params.get("offset"));
        let shown = GradientOffsetDrag::shown(stored, default);
        let drag = match self.gradient_drag {
            Some(drag) if !start && drag.instance() == id => drag,
            _ => GradientOffsetDrag::begin(id, shown, total),
        };
        self.gradient_drag = Some(drag);
        let moved = drag.moved(total, layer_size);
        let value = StyleValue::Point(moved);
        // A press that moved nothing leaves the stored value (or its absence) alone.
        if moved == drag.origin() && shown == drag.origin() {
            return false;
        }
        if stored == Some(&value) {
            return false;
        }
        self.set_param(id, "offset", value);
        true
    }

    /// Whether a drag on the image moves the selected effect's pattern: a Pattern Overlay page is
    /// selected.
    pub fn drags_pattern(&self) -> bool {
        self.selected_kind() == Some(EffectKind::PatternOverlay)
    }

    /// A drag on the image moves the selected Pattern Overlay's phase (`phaseX`, `phaseY`) by the
    /// pointer's travel in document pixels, linked with the layer or not. `start` is the press;
    /// `total` the movement since it. Whether the phase changed.
    ///
    /// The drag starts from the phase stored (0 for a part that is missing or not finite) on the
    /// press, and again when another instance became the selected one mid-press, counting the
    /// travel so far as its zero. A press that moved nothing writes nothing. Only the pass's own
    /// `total` is read, so a second pass with the same travel changes nothing and returns false.
    pub fn drag_pattern(&mut self, start: bool, total: [f64; 2]) -> bool {
        self.end_left_pattern_drag();
        let LayerStylePage::Effect(id) = self.page else {
            return false;
        };
        if !self.drags_pattern() {
            return false;
        }
        let Some(instance) = self.style.effect(id) else {
            return false;
        };
        let stored = ["phaseX", "phaseY"].map(|key| instance.params.number(key));
        let shown = stored.map(|v| v.filter(|v| v.is_finite()).unwrap_or(0.0));
        let drag = match self.pattern_drag {
            Some(drag) if !start && drag.instance() == id => drag,
            // The travel at the press is zero, so a part of it that is not finite counts as 0.
            _ if start => PatternPhaseDrag::begin(id, shown, total.map(|v| if v.is_finite() { v } else { 0.0 })),
            // Mid-press there is no zero to count from until the travel is finite.
            _ if !total.iter().all(|v| v.is_finite()) => return false,
            _ => PatternPhaseDrag::begin(id, shown, total),
        };
        self.pattern_drag = Some(drag);
        let moved = drag.moved(total);
        // A press that moved nothing leaves the stored values (or their absence) alone.
        if moved == drag.origin() && shown == drag.origin() {
            return false;
        }
        if stored == moved.map(Some) {
            return false;
        }
        self.set_param(id, "phaseX", StyleValue::Number(moved[0]));
        self.set_param(id, "phaseY", StyleValue::Number(moved[1]));
        true
    }

    /// Ends a pattern drag whose instance is gone or is no longer the selected page's, so a return to the page, or an
    /// instance that reuses the id, starts a drag of its own. The drags run it first, and so do the draft's own page
    /// changes ([`open_on`](Self::open_on), [`add_instance`](Self::add_instance), [`toggle`](Self::toggle) and the
    /// copy), so a departure and return between two passes is not missed; a host that sets `page` itself calls a drag
    /// or [`end_drag`](Self::end_drag) before setting it back.
    pub(crate) fn end_left_pattern_drag(&mut self) {
        if self.pattern_drag.is_some_and(|drag| self.page != LayerStylePage::Effect(drag.instance()) || self.style.effect(drag.instance()).is_none())
        {
            self.pattern_drag = None;
        }
    }

    /// The host's release: clears the shadow, gradient and pattern drags.
    pub fn end_drag(&mut self) {
        self.shadow_drag = None;
        self.gradient_drag = None;
        self.pattern_drag = None;
    }

    /// Opens on `kind`'s page (Layer › Layer Style › Drop Shadow…): its first instance, turned on,
    /// or a new instance when the layer has none. It never adds one beside an instance, so a kind
    /// at its [`max_instances`](EffectSpec::max_instances) gets no more from here.
    // pc: crates/ui-egui/src/dialogs/layer_style.rs:549-567 (`select` names a kind).
    pub fn open_on(&mut self, kind: EffectKind) {
        let first = self.style.instances(kind).next();
        if let Some(id) = first {
            if let Some(e) = self.style.effect_mut(id) {
                e.on = true;
            }
            self.page = LayerStylePage::Effect(id);
            self.end_left_pattern_drag();
        } else {
            self.add_instance(kind, &EffectSpec::photoshop(kind).defaults);
        }
    }

    /// The selected instance's kind; `None` on Styles and Blending Options.
    pub fn selected_kind(&self) -> Option<EffectKind> {
        match self.page {
            LayerStylePage::Effect(id) => self.style.effect(id).map(|e| e.kind),
            _ => None,
        }
    }

    /// Whether the dialog may add another instance of `spec`'s kind: the style holds fewer than
    /// the spec's [`max_instances`](EffectSpec::max_instances), or the spec sets no limit. The list
    /// greys the kind's `+` while this is false.
    pub fn can_add(&self, spec: &EffectSpec) -> bool {
        spec.max_instances.is_none_or(|max| self.style.instances(spec.kind).count() < max)
    }

    /// The dialog's add (`+`, the `+` key, a click on an absent effect's row): an
    /// [`add_instance`](Self::add_instance) of `spec`'s kind with its defaults while
    /// [`can_add`](Self::can_add) holds. At the limit it adds nothing, leaves the page alone and
    /// returns `None`; a style that already holds more keeps them all.
    pub fn try_add_instance(&mut self, spec: &EffectSpec) -> Option<EffectId> {
        self.can_add(spec).then(|| self.add_instance(spec.kind, &spec.defaults))
    }

    /// Adds an instance of `kind`, turned on, with `defaults` (the kind's spec defaults) and,
    /// when its `useGlobalLight` is on, `angle` set to the shared light angle; the instance then
    /// keeps its own angle as `localAngle` (the defaults' `localAngle`, else their `angle`), which
    /// [`set_param`](Self::set_param) shows when Use Global Light is turned off. The id is one past
    /// the highest `fxN` in the style (the lowest free number if that overflows). It goes right
    /// after the last instance of its kind (at the end when there is none), so the render order
    /// keeps the layer's effect order, and its page is selected. It sets no limit: the dialog adds
    /// through [`try_add_instance`](Self::try_add_instance).
    // pc: crates/ui-egui/src/dialogs/layer_style.rs:449-460 `next_id`, :463-473 `add_instance`,
    // :82-88 `fresh_params`.
    pub fn add_instance(&mut self, kind: EffectKind, defaults: &StyleParams) -> EffectId {
        let id = self.next_id();
        let mut params = defaults.clone();
        if params.bool("useGlobalLight") == Some(true) {
            if params.number(LOCAL_ANGLE).is_none()
                && let Some(own) = params.number("angle")
            {
                params.set(LOCAL_ANGLE, StyleValue::Number(own));
            }
            params.set("angle", StyleValue::Number(f64::from(self.style.global_light)));
        }
        let at = self.style.effects.iter().rposition(|e| e.kind == kind).map_or(self.style.effects.len(), |i| i + 1);
        self.style.effects.insert(at, EffectInstance { id, kind, on: true, params });
        self.page = LayerStylePage::Effect(id);
        self.end_left_pattern_drag();
        id
    }

    /// `+` on an effect the layer lacks: an instance with the spec's defaults, left off, and a copy of it, turned on and
    /// selected, where `+` on a row of its kind puts one. A spec whose limit has room for one only adds it turned on.
    #[cfg(feature = "ui")]
    pub(crate) fn add_beside_unused(&mut self, spec: &EffectSpec) {
        let Some(source) = self.try_add_instance(spec) else { return };
        if !self.can_add(spec) {
            return;
        }
        if let Some(effect) = self.style.effect_mut(source) {
            effect.on = false;
        }
        if spec.kind == EffectKind::DropShadow {
            self.add_copy(source);
        } else {
            self.copy_instance(source);
        }
    }

    /// Copies an instance above its source, turned on, and selects the copy.
    #[cfg(feature = "ui")]
    pub(crate) fn copy_instance(&mut self, source: EffectId) {
        let Some(at) = self.style.effects.iter().position(|effect| effect.id == source) else { return };
        let mut copy = self.style.effects[at].clone();
        copy.id = self.next_id();
        copy.on = true;
        self.page = LayerStylePage::Effect(copy.id);
        self.style.effects.insert(at, copy);
        self.end_left_pattern_drag();
    }

    /// Adds a copy of instance `source`, with all its values and a new id, turned on, where [`Self::add_instance`] puts a new
    /// instance of its kind (after the last one), and selects the copy.
    #[cfg(feature = "ui")]
    pub(crate) fn add_copy(&mut self, source: EffectId) {
        let Some(mut copy) = self.style.effect(source).cloned() else { return };
        copy.id = self.next_id();
        copy.on = true;
        let at = self.style.effects.iter().rposition(|e| e.kind == copy.kind).map_or(self.style.effects.len(), |i| i + 1);
        self.page = LayerStylePage::Effect(copy.id);
        self.style.effects.insert(at, copy);
        self.end_left_pattern_drag();
    }

    /// Removes instance `id`, ending a pattern drag on it. When its page was selected, the
    /// selection moves to the first remaining instance of the same kind, else to the Styles page.
    // pc: crates/ui-egui/src/dialogs/layer_style.rs:476-491 `remove_instance` (falls back to
    // `STYLES_PAGE`).
    pub fn remove_instance(&mut self, id: EffectId) {
        let kind = self.style.effect(id).map(|e| e.kind);
        self.style.effects.retain(|e| e.id != id);
        // A pattern drag on the removed instance ends with it, so an instance that reuses its id
        // starts its own drag from its own phase.
        if self.pattern_drag.is_some_and(|drag| drag.instance() == id) {
            self.pattern_drag = None;
        }
        if self.page == LayerStylePage::Effect(id) {
            let sibling = kind.and_then(|kind| self.style.instances(kind).next());
            self.page = sibling.map_or(LayerStylePage::Styles, LayerStylePage::Effect);
        }
    }

    /// The check box of instance `id`: turns it on or off and selects its page (selecting a page
    /// alone never turns an effect on, #2288).
    // pc: crates/ui-egui/src/dialogs/layer_style.rs:927-933.
    pub fn toggle(&mut self, id: EffectId) {
        if let Some(e) = self.style.effect_mut(id) {
            e.on = !e.on;
        }
        self.page = LayerStylePage::Effect(id);
        self.end_left_pattern_drag();
    }

    /// Moves instance `id` `by` places among the instances of its kind (negative: up the list), the
    /// bar under the effect list's arrows. Every instance keeps its own kind, check and parameters,
    /// and the page stays where it is; the instances of a kind keep their run
    /// ([`LayerStyle::effects`]). Nothing changes, and this returns false, when `id` is not in the
    /// style or when it is already first or last of its kind, so its kind has no instance there.
    // pc: crates/ui-egui/src/dialogs/layer_style.rs:1492-1500 `ids_of`, :1501-1514 `move_instance`
    // (the arrows move the selected effect among those of its kind).
    pub fn move_instance(&mut self, id: EffectId, by: isize) -> bool {
        let Some(kind) = self.style.effect(id).map(|e| e.kind) else { return false };
        // The places this kind's instances hold in `effects`, with their ids.
        let slots: Vec<(usize, EffectId)> = self.style.effects.iter().enumerate().filter(|(_, e)| e.kind == kind).map(|(at, e)| (at, e.id)).collect();
        let Some(here) = slots.iter().position(|(_, other)| *other == id) else { return false };
        // The next place of the same kind; nothing when `id` is already first or last of it, where the arrow is greyed.
        let Some(there) = here.checked_add_signed(by).and_then(|next| slots.get(next)) else { return false };
        // Both places came out of `effects` itself, so the swap cannot run off the vector.
        self.style.effects.swap(slots[here].0, there.0);
        true
    }

    /// Sets parameter `key` of instance `id`. The shared light angle: when `key` is `angle` and
    /// the instance's `useGlobalLight` is on, or `key` is `useGlobalLight` turned on, the angle
    /// (the new one, or the shared one) becomes `style.global_light` and every instance with
    /// `useGlobalLight` on, disabled ones included, takes it as its `angle`.
    ///
    /// The instance's own angle, `localAngle`, stays apart from the shared one: turning
    /// `useGlobalLight` on keeps the angle shown until then as `localAngle`, and turning it off
    /// shows `localAngle` again as `angle` (an instance without one keeps the shared angle). The
    /// shared light angle does not move when it is turned off.
    // pc: crates/ui-egui/src/dialogs/layer_style.rs:415-446 `set_param`.
    pub fn set_param(&mut self, id: EffectId, key: &str, value: StyleValue) {
        let Some(instance) = self.style.effect(id) else {
            return;
        };
        let lit = instance.params.bool("useGlobalLight") == Some(true);
        let shared = match (key, &value) {
            ("angle", StyleValue::Number(n)) if lit => Some(*n),
            ("useGlobalLight", StyleValue::Bool(true)) => Some(f64::from(self.style.global_light)),
            _ => None,
        };
        if let Some(e) = self.style.effect_mut(id) {
            match (key, &value) {
                ("useGlobalLight", StyleValue::Bool(true)) if !lit => {
                    if let Some(own) = e.params.number("angle") {
                        e.params.set(LOCAL_ANGLE, StyleValue::Number(own));
                    }
                }
                ("useGlobalLight", StyleValue::Bool(false)) if lit => {
                    if let Some(own) = e.params.number(LOCAL_ANGLE) {
                        e.params.set("angle", StyleValue::Number(own));
                    }
                }
                _ => {}
            }
            e.params.set(key, value);
        }
        if let Some(angle) = shared {
            self.style.global_light = angle as f32;
            for e in &mut self.style.effects {
                if e.params.bool("useGlobalLight") == Some(true) {
                    e.params.set("angle", StyleValue::Number(angle));
                }
            }
        }
    }

    /// Replaces the instances with a style preset's (`(kind, on, params)` in order), numbered
    /// `fx1`, `fx2`, … The app sets the preset's blend mode and opacities on
    /// `style.blending`; the light angle stays and the page stays on Styles, where presets
    /// are picked.
    // pc: crates/ui-egui/src/dialogs/layer_style.rs:752-775 `apply_style_preset`.
    pub fn apply_preset(&mut self, effects: Vec<(EffectKind, bool, StyleParams)>) {
        self.style.effects = (1..).map(EffectId).zip(effects).map(|(id, (kind, on, params))| EffectInstance { id, kind, on, params }).collect();
        // The ids are reused, so a pattern drag would continue on the preset's instance.
        self.pattern_drag = None;
        if matches!(self.page, LayerStylePage::Effect(id) if self.style.effect(id).is_none()) {
            self.page = LayerStylePage::Styles;
        }
    }

    /// Whether a drag on the image moves the selected effect now: a Drop Shadow or Inner Shadow
    /// page is selected.
    // pc: crates/ui-egui/src/dialogs/layer_style.rs:498-501 `drags_shadow`.
    pub fn drags_shadow(&self) -> bool {
        self.selected_kind().is_some_and(EffectKind::drags_shadow)
    }

    /// A drag on the image with a shadow page selected. `defaults` are the selected kind's spec
    /// defaults, which a parameter the instance lacks takes ([`StyleParams::over`]). `start` is the
    /// press (it records the shadow's angle, 120 when the defaults lack it too, and distance, 0 in
    /// that case); `total` is the pointer's
    /// movement since, in document pixels. The new angle and distance ([`ShadowDrag::moved`]) go
    /// through [`set_param`](Self::set_param), so with Use Global Light the shared angle moves
    /// too. Returns whether the style changed; does nothing on other pages. The host calls it on
    /// every move (an `Update` of its outer gesture) and clears
    /// [`shadow_drag`](Self::shadow_drag) on release.
    // pc: crates/ui-egui/src/dialogs/layer_style.rs:508-527 `drag_shadow`.
    pub fn drag_shadow(&mut self, defaults: &StyleParams, start: bool, total: [f64; 2]) -> bool {
        self.end_left_pattern_drag();
        let LayerStylePage::Effect(id) = self.page else {
            return false;
        };
        if !self.drags_shadow() {
            return false;
        }
        let Some(instance) = self.style.effect(id) else {
            return false;
        };
        if start || self.shadow_drag.is_none() {
            let shown = instance.params.over(defaults);
            let angle = shown.number("angle").unwrap_or(120.0);
            let distance = shown.number("distance").unwrap_or(0.0);
            self.shadow_drag = Some(ShadowDrag::begin(angle, distance));
        }
        let Some((angle, distance)) = self.shadow_drag.and_then(|drag| drag.moved(total)) else {
            return false;
        };
        let before = self.style.clone();
        self.set_param(id, "angle", StyleValue::Number(angle));
        self.set_param(id, "distance", StyleValue::Number(distance));
        self.style != before
    }

    /// Whether a drag on the image moves the selected Satin's angle and distance.
    pub fn drags_satin(&self) -> bool {
        self.selected_kind() == Some(EffectKind::Satin)
    }

    /// Whether a drag on the image edits the selected page: a shadow's, a Satin's, a Gradient
    /// Overlay's or a Pattern Overlay's. The host passes the canvas gesture through the dialog on
    /// these pages.
    pub fn drags_on_canvas(&self) -> bool {
        self.drags_shadow() || self.drags_satin() || self.drags_gradient() || self.drags_pattern()
    }

    /// A drag on the image with a Satin page selected, as [`drag_shadow`](Self::drag_shadow) is for
    /// a shadow: `defaults` are the Satin's spec defaults, `start` is the press (it records the
    /// angle and distance shown) and `total` the pointer's movement since, in document pixels. The
    /// values follow [`ShadowDrag::satin_moved`]. A Satin has no Use Global Light, so only this
    /// instance changes. The drag shares [`shadow_drag`](Self::shadow_drag), which the host clears
    /// on release. Returns whether the style changed; does nothing on other pages.
    pub fn drag_satin(&mut self, defaults: &StyleParams, start: bool, total: [f64; 2]) -> bool {
        self.end_left_pattern_drag();
        let LayerStylePage::Effect(id) = self.page else {
            return false;
        };
        if !self.drags_satin() {
            return false;
        }
        let Some(instance) = self.style.effect(id) else {
            return false;
        };
        let shown = instance.params.over(defaults);
        let shown_angle = shown.number("angle").unwrap_or(19.0);
        let shown_distance = shown.number("distance").unwrap_or(11.0);
        if start || self.shadow_drag.is_none() {
            self.shadow_drag = Some(ShadowDrag::begin(shown_angle, shown_distance));
        }
        let Some((angle, distance)) = self.shadow_drag.and_then(|drag| drag.satin_moved(total, shown_angle)) else {
            return false;
        };
        // The values already shown (a press, or a drag back to where the page stands): write nothing,
        // so a sparse instance does not gain explicit parameters it never had.
        if angle == shown_angle && distance == shown_distance {
            return false;
        }
        let before = self.style.clone();
        self.set_param(id, "angle", StyleValue::Number(angle));
        self.set_param(id, "distance", StyleValue::Number(distance));
        self.style != before
    }

    /// An id one past the highest `fxN`, or the lowest free number when that overflows.
    fn next_id(&self) -> EffectId {
        let max = self.style.effects.iter().map(|e| e.id.0).max().unwrap_or(0);
        match max.checked_add(1) {
            Some(next) => EffectId(next),
            None => EffectId((1..).find(|n| self.style.effect(EffectId(*n)).is_none()).unwrap_or(1)),
        }
    }

    /// The style's [`render_hash`](LayerStyle::render_hash); the page, the Blend If channel,
    /// the Preview check, the drag and the name don't count.
    pub fn render_hash(&self) -> u64 {
        self.style.render_hash()
    }
}
