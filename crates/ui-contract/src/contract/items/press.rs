//! Presses on rows: select, activate, ask for a row's menu, and the parts an item opens menus from.

use super::drag::{ItemPartPress, LabelPress, SlowClick};
use super::lead::PickBy;
use super::{ItemsHooks, Placement, RowPress, SECTION, section_part};
use crate::contract::collection::{ActivateOn, CollectionEvent, CollectionProps, ContextMenuRequest, LeadSource, OpenChange, RowPressed, SelectMode};
use crate::contract::{Collection, Cx, ItemOpener, ItemOutput};
use crate::runtime::egui::response;
use crate::runtime::env::ArenaId;
use crate::runtime::focus;
use crate::runtime::frame;
use crate::runtime::memory::sub;
use crate::runtime::motion::Animate as _;
use craft_behavior::{ColumnKey, Flow, ItemLayout, MiddleButton, PointerButton, PressPhase, ScrollPos, SelectionChange, Sense};
use craft_keymap::Mods;
use egui::{Context, Id, Pos2, Rect, Ui, Vec2};

impl<C: Collection> ItemsHooks<'_, '_, C> {
    /// What a press on an enabled row does besides selecting it: it activates the row at once, or on release, or opens
    /// its name for editing.
    fn press_activation(&mut self, comp: &C, props: &CollectionProps, layout: &C::ItemLayout, key: C::Key, at: usize, press: RowPress) {
        let RowPress { primary, .. } = press;
        // A section stop activates on the first primary press whatever `activate` says: the press is its toggle. The
        // toggle can bring another section under the pointer, so the next press of the run, wherever it lands, is none.
        let activates = match props.activate {
            _ if self.source.section_stop(at) => primary && press.clicks == 1,
            // Only the primary button's double click activates: a right or middle double click is not the row's action.
            ActivateOn::DoubleClick => primary && press.on_row == 2,
            ActivateOn::Click => false,
        };
        let on_release = primary && !self.source.section_stop(at) && matches!(props.activate, ActivateOn::Click);
        let names = primary
            && press.on_row == 2
            && props.rename
            && (!props.rename_on_name_only || self.on_name(&key, press.layer))
            && props.rename_column.is_some()
            && layout.column_at(press.origin, press.offset).and_then(|column| self.header.key_at(column)) == props.rename_column.as_ref()
            && comp.can_rename(&key);
        let label_names = primary
            && press.on_row == 2
            && props.rename
            && props.label_double_click_rename
            && !self.source.section_stop(at)
            && (activates || on_release)
            && comp.can_rename(&key);
        if names && !self.source.section_stop(at) {
            self.drags.rename = Some(key);
        } else if label_names {
            // Whether the press is on the label is known once the item shows this pass (`press_label`).
            self.drags.label_rename = Some(LabelPress { key, at: press.layer, on_label: None, presses: press.on_row });
        } else if activates {
            self.activate_by_press(key, press.on_row);
        } else if on_release {
            self.drags.activate = Some((key, press.on_row));
        }
    }

    /// Reports the activation of the item `key` by the last of `presses` presses in a row on it.
    fn activate_by_press(&mut self, key: C::Key, presses: u32) {
        self.activation_clicks = u8::try_from(presses).unwrap_or(u8::MAX);
        self.events.push(CollectionEvent::Activate(key));
    }

    /// A click that picks the row `at` on a part of it (a thumbnail, a section's surface). The press may have moved the
    /// lead to the row, so a range with no anchor starts from the lead the press found, as on the row's own area.
    fn part_click_pick(&mut self, comp: &C, at: usize, mods: Mods) {
        let key = self.source.key(at);
        let before = self.drags.part_press.as_ref().filter(|press| press.key == key).map(|press| {
            let (lead, position) = &press.lead_before;
            // A lead that left the source since the press counts by its position, inside the rows there are now.
            lead.as_ref().and_then(|lead| self.index_of(lead)).unwrap_or_else(|| (*position).min(self.source.len().saturating_sub(1)))
        });
        let lead = self.lead.at;
        self.lead.at = before.unwrap_or(lead);
        self.click_pick(comp, at, mods.shift, mods.cmd, mods);
        self.lead.at = lead;
    }

    /// Keeps where the item `key` painted its name this pass, for a `rename_on_name_only` collection. A name with no
    /// width (an empty label) counts as none.
    pub(super) fn keep_name(&mut self, comp: &C, key: &C::Key, name: Option<Rect>) {
        if let Some(name) = name.filter(|name| name.width() > 0.0 && comp.items().rename_on_name_only) {
            self.drags.names.push((key.clone(), name, self.xf));
        }
    }

    /// Whether the press point `at` (the rows' layer space this pass) lies on the name of `key` as the last pass painted
    /// it, read through that pass's mapping; true when the item reported no name, so the whole rename column renames.
    fn on_name(&self, key: &C::Key, at: Pos2) -> bool {
        let screen = self.xf.map_or(at, |map| map.to_screen(at));
        self.drags
            .names
            .iter()
            .find(|(shown, ..)| shown == key)
            .is_none_or(|(_, name, painted)| name.contains(painted.map_or(screen, |map| map.to_layer(screen))))
    }

    /// A press on a row selects it; a double press activates it; a right press asks for its menu.
    #[expect(
        clippy::cognitive_complexity,
        reason = "one match over the press kinds (select, activate, menu), each arm short; splitting it only moves the match"
    )]
    pub(super) fn press_step(&mut self, comp: &C, cx: &mut Cx<'_, C>, props: &CollectionProps, layout: &C::ItemLayout, at: Placement) {
        let Placement { rect, offset, rtl } = at;
        let ctx = cx.core.ctx.clone();
        let flow = Flow::new(Rect::from_min_size(Pos2::ZERO, rect.size()), rtl);
        let xf = self.xf;
        // A screen point in the layout's logical coordinates, relative to the rows' rect.
        let local = |at: Pos2| {
            let at = xf.map_or(at, |map| map.to_layer(at)) - rect.min.to_vec2();
            if layout.mirrors() && rtl { flow.to_physical(Rect::from_min_size(at, Vec2::ZERO)).min } else { at }
        };
        // Whether a screen point is below the header, over the rows: read on screen, since under a body transform an
        // item's layer point can lie above the rows' rect (a graph node at a negative document y).
        let in_rows = |at: Pos2| at.y >= rect.min.y;
        let mods_now = crate::runtime::pointer::frame_raw(&ctx).mods;
        // What a click decides and reports reads the modifiers of its release, which a quick click can let go of in the
        // same frame.
        let click_mods = crate::runtime::pointer::frame_raw(&ctx).pick_mods;
        // A click on a row the collection does not take (a caption, a disabled row) is no pick: the layers around the
        // collection (a dropdown's list) stay open.
        if cx.core.activation.as_ref().is_some_and(|activation| !activation.by_key)
            && let Some(pos) = crate::runtime::pointer::frame_raw(&ctx).pos
            && in_rows(pos)
            && layout
                .hit(local(pos), offset)
                .is_some_and(|at| !self.source.enabled(at) || (self.source.is_section(at) && !self.source.section_stop(at)))
        {
            cx.keep_open();
        }
        self.pressed = match cx.core.press.phase {
            PressPhase::Down { start, .. } | PressPhase::Held { start, .. }
                if start.button == craft_behavior::PointerButton::Primary && in_rows(start.origin) =>
            {
                let origin = local(start.origin);
                layout.hit(origin, offset).filter(|&at| self.source.enabled(at) && layout.shown(at)).and_then(|at| {
                    match self.toggle_cell(props, layout, at, offset, origin) {
                        Some((column, ..)) => self.toggle_open(at, &column).then_some((at, RowPressed::Cell(column))),
                        None => Some((at, RowPressed::Row)),
                    }
                })
            }
            _ => None,
        };
        // A press anywhere in the window, slow or not, ends the wait of the click before it, also one a layer above absorbed.
        // So does a pass without the rows: nothing watched for that press then.
        if self.drags.slow.is_some()
            && (crate::runtime::pointer::frame_raw(&ctx).press.is_some()
                || crate::runtime::overlay::absorbed_press_raw(&ctx).is_some()
                || !crate::runtime::memory::shown_last_pass(&ctx, cx.core.id))
        {
            self.drags.slow = None;
        }
        // Under `AutoScroll` a middle press on the rows starts or ends the latch (the items step's `middle_scroll`) and
        // picks no row. In a collection that senses `MIDDLE_CLICK` the middle click is the row's own action
        // (`CollectionEvent::MiddleClick`: a tab strip closes the tab), so the press picks no row there either.
        let middle_clicks = cx.core.root_sense.contains(craft_behavior::Sense::MIDDLE_CLICK);
        if let PressPhase::Down { start, .. } = cx.core.press.phase
            && in_rows(start.origin)
            && !(start.button == PointerButton::Middle && (props.middle_button == MiddleButton::AutoScroll || middle_clicks))
        {
            let primary = start.button == craft_behavior::PointerButton::Primary;
            if let Some(at) = layout.hit(local(start.origin), offset).filter(|&at| self.source.enabled(at) && layout.shown(at)) {
                let on_toggle = self.toggle_cell(props, layout, at, offset, local(start.origin));
                // A secondary press on a toggle cell asks for the cell's menu and neither toggles nor picks.
                let secondary_on_toggle = !primary && on_toggle.is_some();
                let toggle = on_toggle.filter(|_| primary);
                // A press on the row's toggle is the toggle's, so it is not the first of a double click on the row.
                let on_row = if primary && toggle.is_none() { super::count_item_press(&ctx, cx.core.id, &self.source.key(at), start) } else { 0 };
                if let Some(cell) = toggle {
                    self.begin_toggle(cx, at, cell);
                } else if primary && props.command_click && mods_now.cmd {
                    // A command on the row, reported when the press ends as a click; the selection stays.
                    self.drags.command = Some(self.source.key(at));
                    self.move_lead(at, LeadSource::Pointer);
                } else if !secondary_on_toggle && (primary || !props.primary_picks) {
                    let mods = crate::runtime::pointer::frame_raw(&ctx).mods;
                    let key = self.source.key(at);
                    if primary {
                        self.row_press = Some((key.clone(), start));
                    }
                    let column = if Self::selects_cells(comp) { layout.column_at(local(start.origin), offset) } else { None };
                    // By default a plain press on a selected row of a multiple selection leaves the selection whole, so a drag
                    // carries all of it; the release as a click narrows it to the row. In a single selection that
                    // allows an empty one, the release as a click empties it. A plain press on a row outside the
                    // selection, or in a single selection without `allow_empty`, picks on release when it ends as a click,
                    // so a drag carries the row without firing a click-pick on press. A later click of a multi-click on
                    // a held row keeps the selection the earlier click left (`keeps_pick`). Opt-in drag policies act at
                    // DragStart, leaving these click rules intact.
                    let holds = match Self::select_mode(comp) {
                        SelectMode::Multi => true,
                        SelectMode::Single => props.allow_empty,
                        _ => false,
                    };
                    let plain = primary && !mods.shift && !mods.cmd;
                    let hold = plain && holds && self.holds(at);
                    let again = plain && self.keeps_pick(at, on_row);
                    let slow = primary
                        && start.clicks == 1
                        && mods == craft_keymap::Mods::NONE
                        && props.slow_click_rename
                        && props.rename
                        && !self.source.section_stop(at)
                        && comp.can_rename(&key)
                        && self.only_selected(at);
                    if slow {
                        let point = xf.map_or(start.origin, |map| map.to_layer(start.origin));
                        self.drags.slow = Some(SlowClick { key: key.clone(), at: point, on_label: false, released: None });
                    }
                    // A secondary press on a row of the selection leaves the selection whole: its menu acts on all of it.
                    let keep = !primary && matches!(Self::select_mode(comp), SelectMode::Multi) && self.holds(at);
                    let mut lead = at;
                    match column {
                        Some(column) => {
                            let to = self.cell_press(comp, layout, at, column, mods);
                            if primary || props.menu_moves_lead {
                                (lead, self.lead.column) = to;
                            }
                        }
                        None if again => {}
                        None if hold => self.drags.collapse = Some(key.clone()),
                        None if keep => {}
                        None if plain => self.drags.pick = Some(key.clone()),
                        None if primary => self.click_pick(comp, at, mods.shift, mods.cmd, mods),
                        None => self.pick_by(comp, at, mods.shift, mods.cmd, PickBy::Pointer(mods)),
                    }
                    // A modified click on a pick kept beside the current item changes the pick only: the lead, which the
                    // host follows to the current item, stays.
                    let beside = props.picks_beside_current && primary && (mods.shift || mods.cmd);
                    if (primary || props.menu_moves_lead) && !beside {
                        self.move_lead(lead, LeadSource::Pointer);
                    }
                    // A secondary press takes focus the way a primary press does: egui and the press classification only move it for the primary button.
                    if !primary && props.focus_on_press {
                        focus::request_now(&ctx, focus::FocusTarget::Id(cx.core.id));
                    }
                    self.press_activation(
                        comp,
                        props,
                        layout,
                        key,
                        at,
                        RowPress {
                            primary,
                            clicks: start.clicks,
                            on_row,
                            origin: local(start.origin),
                            offset,
                            layer: xf.map_or(start.origin, |map| map.to_layer(start.origin)),
                        },
                    );
                }
            } else {
                // A disabled row or a caption is no empty space.
                let empty = layout.hit(local(start.origin), offset).is_none_or(|at| !layout.shown(at));
                if empty && crate::runtime::pointer::presses_on(&ctx, sub(cx.core.id, "empty space"), start) == 2 {
                    self.events.push(CollectionEvent::EmptyActivated { at: start.origin });
                }
                if primary
                    && props.allow_empty
                    && !(props.marquee && (mods_now.shift || mods_now.cmd || mods_now.alt))
                    && !matches!(Self::select_mode(comp), SelectMode::None)
                    && self.selection != C::Selection::default()
                {
                    self.change_by(SelectionChange::Clear, PickBy::Pointer(mods_now));
                }
            }
        }
        // A press that a part of an item won leaves the selection alone and moves the lead to its row, unless its click
        // picks beside the current item, which leaves the lead as on the row's own area. A press on the
        // part of a section row (`section_part`) is the section's own, so the lead goes to it as well. Key focus goes
        // to the collection's stop with the lead, as a press on the row's own area takes it, unless the part takes
        // focus itself or keeps it where it is. A press on a part of the collection's own outside the rows (a graph's
        // wire) takes key focus the same way.
        let outcome = crate::primitives::sensing::read_outcome(&ctx, ArenaId::new(cx.core.id));
        if let (Some(PressPhase::Down { start, .. }), Some(target)) = (outcome.phase, outcome.target)
            && target.part.is_some()
            && in_rows(start.origin)
        {
            let row = layout
                .hit(local(start.origin), offset)
                .filter(|&at| self.source.enabled(at) && layout.shown(at))
                .filter(|_| target.owner != cx.core.id || target.part.is_some_and(|part| part.key == SECTION));
            if let Some(at) = row {
                let key = self.source.key(at);
                // A part whose click picks its item (a thumbnail) is the item's: a click on it can be the first of a
                // double click on the row.
                if target.sense.contains(Sense::PICKS_ITEM) {
                    super::count_item_press(&ctx, cx.core.id, &key, start);
                }
                let was_lead = self.lead.key.as_ref() == Some(&key);
                self.drags.part_press = Some(ItemPartPress { key, was_lead, lead_before: (self.lead.key.clone(), self.lead.at) });
                // The host follows the lead to the current item, which a pick beside it counts and ranges from.
                let picks_beside = props.picks_beside_current
                    && props.thumb_modified_picks
                    && start.button == PointerButton::Primary
                    && target.sense.contains(Sense::PICKS_ITEM)
                    && (mods_now.shift || mods_now.cmd)
                    && !(props.command_click && mods_now.cmd);
                if !picks_beside && (start.button == PointerButton::Primary || props.menu_moves_lead) {
                    let mut lead = at;
                    if start.button == PointerButton::Secondary
                        && Self::selects_cells(comp)
                        && let Some(column) = layout.column_at(local(start.origin), offset)
                    {
                        (lead, self.lead.column) = self.cell_landing(comp, layout, at, column);
                    }
                    self.move_lead(lead, LeadSource::Pointer);
                }
            }
            if (row.is_some() || target.owner == cx.core.id)
                && props.focus_on_press
                && !target.sense.intersects(Sense::TAKE_FOCUS | Sense::KEEP_FOCUS)
            {
                focus::request_now(&ctx, focus::FocusTarget::Id(cx.core.id));
            }
        }
        // A selectable section owns its pointer surface. Pick on its click, without taking clicks on disclosure.
        if let (Some(PressPhase::Release { start, click: true, .. }), Some(target)) = (outcome.phase, outcome.target)
            && start.button == PointerButton::Primary
            && target.owner == cx.core.id
            && target.part.is_some_and(|part| part.key == SECTION)
            && let Some(press) = &self.drags.part_press
            && target.part == Some(section_part(&press.key))
            && let Some(at) = self.index_of(&press.key)
            && self.source.selectable_section(at)
        {
            let mods = crate::runtime::pointer::frame(&ctx).pick_mods;
            self.part_click_pick(comp, at, mods);
        }
        // While a part of an item holds the press, and in the pass it ends, the row reads it with whether it held the lead
        // when the press began.
        match outcome.phase {
            Some(PressPhase::Down { .. } | PressPhase::Held { .. } | PressPhase::Release { .. })
                if outcome.target.is_some_and(|target| target.part.is_some()) =>
            {
                if let Some(ItemPartPress { key, was_lead, .. }) = self.drags.part_press.clone()
                    && let Some(at) = self.index_of(&key)
                {
                    self.pressed = Some((at, RowPressed::Part { was_lead }));
                }
            }
            _ => self.drags.part_press = None,
        }
        // A click on a row's thumbnail is also a click on the row: the item reports the thumbnail's click and an unmodified click picks
        // in the same pass.
        if let (Some(PressPhase::Release { click: true, start, .. }), Some(target)) = (outcome.phase, outcome.target)
            && start.button == craft_behavior::PointerButton::Primary
            && target.part.is_some()
            && target.sense.contains(Sense::PICKS_ITEM)
            && in_rows(start.origin)
            && let Some(at) = layout.hit(local(start.origin), offset).filter(|&at| self.source.enabled(at) && layout.shown(at))
        {
            // A modified click is a command on the thumbnail (load as selection, and so on), not a pick, unless the
            // collection takes it as one.
            let mods = click_mods;
            if !(mods.shift || mods.cmd || mods.alt) {
                // A press with modifiers that picks beside the current item left the lead; a click that ends without
                // them is a plain one, which takes it.
                if props.picks_beside_current && props.thumb_modified_picks && self.lead.key.as_ref() != Some(&self.source.key(at)) {
                    self.move_lead(at, LeadSource::Pointer);
                }
                let on_row = super::count_item_press(&ctx, cx.core.id, &self.source.key(at), start);
                if !self.keeps_pick(at, on_row) {
                    self.click_pick(comp, at, false, false, mods);
                }
            } else if props.command_click && mods.cmd {
                self.events.push(CollectionEvent::CommandClick { key: self.source.key(at), mods });
            } else if props.thumb_modified_picks {
                self.part_click_pick(comp, at, mods);
            }
        }
        match cx.core.press.phase {
            PressPhase::Release { click, start, pos, .. } => {
                if let Some(key) = self.drags.pick.take()
                    && click
                    && let Some(at) = self.index_of(&key)
                {
                    self.row_pick = Some(start);
                    self.click_pick(comp, at, false, false, click_mods);
                }
                if click
                    && props.menu_on_click
                    && start.button == craft_behavior::PointerButton::Primary
                    && crate::primitives::sensing::read_outcome(&ctx, ArenaId::new(cx.core.id))
                        .hover
                        .find(|hit| hit.part.is_some() && hit.sense.takes_press())
                        .is_none()
                    && let Some(row) =
                        layout.hit(local(pos), offset).filter(|&row| self.source.enabled(row) && layout.shown(row) && self.source.menu_on_click(row))
                {
                    // Recorded as a context request at the pointer, so a `Trigger::Context` menu on the collection
                    // opens there as it does for a secondary click.
                    crate::runtime::keys::request_context(
                        &ctx,
                        cx.core.id,
                        egui::Rect::from_min_size(pos, egui::Vec2::ZERO),
                        None,
                        crate::runtime::keys::ContextSource::Pointer,
                    );
                    let request = self.menu_request(layout, Placement { rect, offset, rtl }, row, pos, local(pos));
                    self.ask_menu(request);
                }
                match self.drags.slow.as_mut() {
                    Some(slow) if click && slow.on_label => {
                        slow.released = Some((frame::clock(&ctx), crate::runtime::egui::focus::focused(&ctx)));
                    }
                    _ => self.drags.slow = None,
                }
                // Only a completed click acts: a double press that became a drag neither renames nor activates.
                if let Some(pending) = self.drags.label_rename.take()
                    && click
                    && let Some(at) = self.index_of(&pending.key)
                {
                    if pending.on_label == Some(true) {
                        self.begin_rename(comp, cx, at);
                    } else {
                        self.activate_by_press(pending.key, pending.presses);
                    }
                }
                if let Some(key) = self.drags.rename.take()
                    && click
                    && let Some(at) = self.index_of(&key)
                {
                    self.begin_rename(comp, cx, at);
                }
                if let Some(key) = self.drags.command.take()
                    && click
                    && self.index_of(&key).is_some()
                {
                    self.events.push(CollectionEvent::CommandClick { key, mods: click_mods });
                }
                // The press machine makes a middle release a click only for a collection that senses `MIDDLE_CLICK`.
                if click
                    && start.button == PointerButton::Middle
                    && props.middle_button != MiddleButton::AutoScroll
                    && in_rows(start.origin)
                    && let Some(at) = layout.hit(local(start.origin), offset).filter(|&at| self.source.enabled(at) && layout.shown(at))
                {
                    self.events.push(CollectionEvent::MiddleClick(self.source.key(at)));
                }
                if let Some((key, presses)) = self.drags.activate.take()
                    && click
                    && self.index_of(&key).is_some()
                {
                    self.activate_by_press(key, presses);
                }
                if let Some(key) = self.drags.collapse.take()
                    && click
                    && let Some(at) = self.index_of(&key)
                {
                    if Self::select_mode(comp) == SelectMode::Single {
                        self.change_by(SelectionChange::Clear, PickBy::Pointer(click_mods));
                    } else {
                        self.click_pick(comp, at, false, false, click_mods);
                    }
                }
            }
            PressPhase::DragStart { .. } => self.drags.slow = None,
            PressPhase::Cancel { .. } => {
                self.drags.slow = None;
                self.drags.collapse = None;
                self.drags.pick = None;
                self.drags.rename = None;
                self.drags.label_rename = None;
                self.drags.activate = None;
                self.drags.command = None;
            }
            _ => {}
        }
        // A secondary release on a row asks for its menu (9.2 rule 3); the row joins the selection unless it is in it.
        // Something over the collection, or a part of a row or of the collection, or a component in a row, that takes
        // the secondary click itself (its own menu: L-198, `pointer::takes_context_clicks`) keeps the request away, also
        // under a part on top that leaves it the secondary click (a clip's body under its value line): what the
        // secondary press goes to decides, not what hovers. A part that picks its item (a thumbnail) is the row's, and
        // the request names it.
        let released = crate::runtime::pointer::frame_raw(&ctx);
        let hover = crate::primitives::sensing::read_outcome(&ctx, ArenaId::new(cx.core.id)).hover;
        if let Some(start) = released.press.filter(|start| start.button == PointerButton::Secondary) {
            self.drags.secondary_origin = rect.contains(start.origin).then_some(start.origin);
            // What the press landed on, for `ContextMenuRequest::click`: the release can drift within slop onto another.
            let point = local(start.origin);
            self.drags.secondary_target = layout.hit(point, offset).map(|at| (self.source.key(at), self.column_under(layout, at, offset, point)));
        }
        // A release is where the button went up, also when the pointer moves on or another button goes up in the same pass.
        let up = released.releases.iter().rev().find(|up| up.button == PointerButton::Secondary);
        let up_at = up.map_or(released.pos, |up| Some(up.pos));
        let up_mods = up.map_or(released.pick_mods, |up| up.mods);
        if let (Some(origin), Some(pos)) = (self.drags.secondary_origin, up_at)
            && origin.distance(pos) > released.slop
        {
            self.drags.secondary_origin = None;
        }
        let press_origin = self.drags.secondary_origin;
        let secondary_click = if up.is_some() { self.drags.secondary_origin.take().and(up_at) } else { None };
        // What hovers is where the pointer ended the pass. For a pointer that moved on, what lies under the release counts.
        let moved_on = released.pos != up_at;
        let over = |pos: Pos2| {
            if moved_on { crate::runtime::pointer::hover_at(&ctx, cx.core.id, pos).is_some() } else { cx.core.response.hovered() }
        };
        // On screen, as `in_rows`: under a body transform a shown row's layer point can lie outside `rect`.
        let menu_at = secondary_click.filter(|pos| rect.contains(*pos) && over(*pos)).filter(|pos| {
            let targets = crate::runtime::pointer::pass_pointer(&ctx).press_targets;
            let taker = crate::runtime::pointer::press_winners(&ctx, *pos, targets, PointerButton::Secondary).click;
            // The row's own shapes are the row's, under its item id: only a component inside it is "in a row".
            let row = layout.hit(local(*pos), offset).map(|at| super::members::item_id(&ctx, cx.core.id, &self.source.key(at)));
            !taker.is_some_and(|(hit, _)| {
                (hit.part.is_some() || (hit.owner != cx.core.id && Some(hit.owner) != row))
                    && hit.sense.contains(Sense::CONTEXT_CLICK)
                    && !hit.sense.contains(Sense::PICKS_ITEM)
                    && !(hit.owner == cx.core.id && hit.part.is_some_and(|part| part.key == SECTION))
            })
        });
        let menu_row = menu_at.map(|pos| (pos, layout.hit(local(pos), offset)));
        // A secondary release on the empty space asks for the collection's own menu, which no item's menu is.
        if let Some((pos, None)) = menu_row {
            self.drags.menu = None;
            self.events.push(CollectionEvent::EmptyContextMenu { at: pos });
        }
        if let Some((pos, Some(at))) = menu_row
            && self.source.enabled(at)
        {
            let column = if Self::selects_cells(comp) { layout.column_at(local(pos), offset) } else { None };
            let picks = !props.primary_picks && !self.holds(at) && self.toggle_cell(props, layout, at, offset, local(pos)).is_none();
            let cell = match (picks, column) {
                (true, Some(column)) => Some(self.cell_press(comp, layout, at, column, up_mods)),
                (true, None) => {
                    self.pick_by(comp, at, false, false, PickBy::Pointer(up_mods));
                    None
                }
                (false, Some(column)) if props.menu_moves_lead => Some(self.cell_landing(comp, layout, at, column)),
                (false, _) => None,
            };
            if props.menu_moves_lead {
                let mut lead = at;
                if let Some(cell) = cell {
                    (lead, self.lead.column) = cell;
                }
                self.move_lead(lead, LeadSource::Pointer);
            }
            let mut request = self.menu_request(layout, Placement { rect, offset, rtl }, at, pos, local(pos));
            request.part = if moved_on {
                crate::runtime::pointer::hover_at(&ctx, cx.core.id, pos).filter(|hit| hit.owner != cx.core.id).and_then(|hit| hit.part)
            } else {
                hover.find(|hit| hit.owner != cx.core.id).and_then(|hit| hit.part)
            };
            // A release on another row than the press is no click on the row it names, and neither is a release the host
            // added because the button was lost.
            let up_target =
                up.filter(|up| !up.synthesized).zip(press_origin).filter(|(up, origin)| origin.distance(up.pos) <= released.slop).and_then(
                    |(up, _)| {
                        let point = local(up.pos);
                        layout.hit(point, offset).map(|at| (self.source.key(at), self.column_under(layout, at, offset, point)))
                    },
                );
            // A host acts on `request.key` when `click` is set: the press and the release must be on that row and column.
            let asked = (request.key.clone(), request.column.clone());
            request.click = self.drags.secondary_target.take().is_some_and(|press| press == asked && up_target.as_ref() == Some(&press));
            self.ask_menu(request);
        }
        self.slow_click_due(comp, cx);
    }

    /// The rename a slow click waits for opens once the double-click interval has passed with the item still the only one
    /// selected, no other press in the window, key focus not gone to another widget and the rows shown throughout; until
    /// then the pass asks to run again at that time.
    fn slow_click_due(&mut self, comp: &C, cx: &mut Cx<'_, C>) {
        let Some((key, (released, held_focus))) = self.drags.slow.as_ref().and_then(|slow| Some((slow.key.clone(), slow.released?))) else {
            return;
        };
        // A memoized view runs on the press that ends the wait.
        crate::runtime::replay::note_input(&cx.core.ctx, crate::runtime::inputs::Input::Press);
        let focused = crate::runtime::egui::focus::focused(&cx.core.ctx);
        let left = focused.is_some() && focused != held_focus && focused != Some(cx.core.id);
        let at = self.index_of(&key).filter(|&at| !left && self.only_selected(at));
        let Some(at) = at else {
            self.drags.slow = None;
            return;
        };
        let due = released + craft_behavior::press::MULTI_CLICK_TIME;
        if cx.now() >= due {
            self.drags.slow = None;
            self.begin_rename(comp, cx, at);
        } else {
            cx.wake_at(due);
        }
    }

    /// Where the item `key` shows its label this pass, if it has one: a double click waiting on it renames only when
    /// it landed there.
    pub(super) fn press_label(&mut self, key: &C::Key, label: Option<Rect>) {
        if let Some(pending) = self.drags.label_rename.as_mut().filter(|pending| pending.key == *key && pending.on_label.is_none()) {
            pending.on_label = Some(label.is_some_and(|label| label.contains(pending.at)));
        }
    }

    /// Where the item `key` shows its label this pass, if it has one: a slow click waiting on it counts only when it
    /// landed there, so a tile without a caption opens no rename.
    pub(super) fn slow_click_label(&mut self, key: &C::Key, label: Option<Rect>) {
        if let Some(slow) = self.drags.slow.as_mut().filter(|slow| slow.key == *key && slow.released.is_none()) {
            slow.on_label = label.is_some_and(|label| label.contains(slow.at));
        }
    }

    /// The request for the menu of the row `at`, opened by a pointer at `pointer` on the screen and `point` in the
    /// layout's coordinates: at the row's bottom start corner, with the column the point lies in.
    fn menu_request(&self, layout: &C::ItemLayout, at: Placement, row: usize, pointer: Pos2, point: Pos2) -> ContextMenuRequest<C::Key> {
        let Placement { rect, offset, rtl } = at;
        let place = self.on_screen(self.screen(layout, rect, row, offset, rtl).left_bottom());
        let column = self.column_under(layout, row, offset, point);
        ContextMenuRequest { key: self.source.key(row), at: place, column, part: None, pointer: Some(pointer), click: false }
    }

    /// The column of the row `row` that `point`, in the layout's coordinates, lies in.
    fn column_under(&self, layout: &C::ItemLayout, row: usize, offset: ScrollPos, point: Pos2) -> Option<ColumnKey> {
        self.row_cells(layout, row, offset).into_iter().find(|(_, cell)| cell.contains(point)).map(|(column, _)| column)
    }

    /// Reports a request for the menu of a row; the row keeps its menu button shown while a menu hung from the
    /// collection is open (`RowState::menu_open`).
    pub(super) fn ask_menu(&mut self, request: ContextMenuRequest<C::Key>) {
        self.drags.menu = Some(request.clone());
        self.events.push(CollectionEvent::ContextMenu(request));
    }

    /// Reports what the shown item `key` asked for: opening or closing its children, its menu, and its event.
    pub(super) fn report_item_output(&mut self, ctx: &Context, id: Id, key: &C::Key, output: impl ItemOutput<C::ItemEvent>) {
        if let Some(ask) = output.open_request() {
            self.events.push(CollectionEvent::Open(OpenChange { key: key.clone(), open: ask.open, all: ask.all }));
        }
        if let Some(rect) = output.menu_request() {
            crate::runtime::keys::request_context(ctx, id, rect, None, crate::runtime::keys::ContextSource::Component);
            self.ask_menu(ContextMenuRequest {
                key: key.clone(),
                at: self.on_screen(rect.left_bottom()),
                column: None,
                part: None,
                pointer: None,
                click: false,
            });
        }
        if let Some(event) = output.into_event() {
            self.events.push(CollectionEvent::Item(key.clone(), event));
        }
    }

    /// The response of each part an item asked to open a menu from (`ItemCx::part_opener`).
    pub(super) fn item_openers(&self, ui: &Ui, ctx: &Context, id: Id, enabled: bool, openers: Vec<ItemOpener>) -> Vec<(ItemOpener, egui::Response)> {
        item_openers(ui, ctx, id, enabled, openers)
    }
}

/// Resolves the item opener responses without duplicating the sensing and response code per collection type.
fn item_openers(ui: &Ui, ctx: &Context, id: Id, enabled: bool, openers: Vec<ItemOpener>) -> Vec<(ItemOpener, egui::Response)> {
    if openers.is_empty() {
        return Vec::new();
    }
    let outcome = crate::primitives::sensing::read_outcome(ctx, ArenaId::new(id));
    openers
        .into_iter()
        .filter_map(|opener| {
            let rect = crate::runtime::pointer::part_bounds(ctx, opener.item, opener.part)?;
            let on_part =
                |hit: Option<crate::primitives::sensing::Hit>| hit.is_some_and(|hit| hit.owner == opener.item && hit.part == Some(opener.part));
            let view = response::MemberView {
                hovered: outcome.hover.find(|hit| on_part(Some(*hit))).is_some(),
                press: response::PressView {
                    pressed: on_part(outcome.target) && outcome.phase.is_some_and(|phase| phase.button_down()),
                    clicked: on_part(outcome.activated),
                    ..response::PressView::default()
                },
                pointer: crate::runtime::pointer::frame_raw(ctx).pos,
            };
            let response = response::member(ui, opener_id(opener.item, opener.part), rect, enabled, view);
            Some((opener, response))
        })
        .collect()
}

/// The id of the response `CollectionResponse::opener` gives for the part `part` of the item `item`.
fn opener_id(item: Id, part: craft_behavior::PartRef) -> Id {
    sub(item, ("opener", part))
}

/// Whether a menu or popover hung from the part `part` of the item `item` (`ItemCx::part_opener`) is open: an item
/// keeps such a part shown while its menu is.
pub fn item_part_open(ctx: &Context, item: Id, part: impl Into<craft_behavior::PartRef>) -> bool {
    crate::contract::overlay::container_open::opened_from(ctx, opener_id(item, part.into()))
}
