//! Keyboard moves and actions at the lead: navigation, pages, sections, Space, Delete, the menu key and type-ahead.

use super::lead::PickBy;
use super::rows;
use super::{ItemsHooks, Placement, Typing};
use crate::contract::collection::{CollectionEvent, CollectionProps, LeadSource, OpenChange, SelectMode, SpaceAction, ToggleColumn};
use crate::contract::{Collection, Cx};
use crate::runtime::frame;
use crate::runtime::keys;
use crate::runtime::memory::sub;
use craft_behavior::{
    ColumnKey, EditCommand, Granularity, Intent, ItemLayout, MoveMods, NavMove, NavState, NavStep, Outline, SelectionChange, TypeAhead, nav,
};

impl<C: Collection> ItemsHooks<'_, '_, C> {
    /// The pass's moves: lead, selection, expand and collapse.
    pub(super) fn navigate(&mut self, comp: &C, cx: &mut Cx<'_, C>, layout: &C::ItemLayout, view: f32, header_held: bool) {
        let len = self.source.len();
        let mode = Self::select_mode(comp);
        let cells = layout.column_count() > 0 && Self::selects_cells(comp);
        // Under `ItemKeys::Cursor` the arrows are the collection's cursor's, which its `update` took before this step:
        // the ones it left move no lead either.
        let cursor = comp.items().item_keys == crate::contract::collection::ItemKeys::Cursor;
        let leads = |mv: NavMove, _: MoveMods| !cursor || !matches!(mv, NavMove::Back | NavMove::Forward | NavMove::Up | NavMove::Down);
        while !header_held && let Some((mv, mods)) = cx.core.intents.take_move_where(leads) {
            if len == 0 {
                break;
            }
            if self.row_child_move(cx, layout, mv, mods) {
                continue;
            }
            let lead = self.lead.key.as_ref().and_then(|key| self.index_of(key));
            if let Some(at) = lead.filter(|&at| self.source.section_stop(at))
                && self.section_move(at, mv, mods)
            {
                continue;
            }
            if mods == MoveMods::PLAIN && lead.is_some_and(|at| self.read_on(cx.core, at, mv)) {
                continue;
            }
            // A range of cells that extends moves from its head, which is not the lead (the active cell).
            let start = lead
                .map(|at| (at, self.lead.column))
                .map(|lead| if cells && mods.extend { self.cell_head(comp, layout).unwrap_or(lead) } else { lead });
            let page = self.page_rows(layout, view, start.map(|(at, _)| at), mv == NavMove::PageDown);
            let mut state = NavState::new().page(page).wrap(comp.items().arrows_wrap).column(start.map_or(self.lead.column, |(_, column)| column));
            state.lead = start.map(|(at, _)| at);
            state.anchor = lead.map(|at| self.anchor_at(at)).filter(|_| mods.extend);
            let follows = self.follow_again(mv);
            let begun = if lead.is_none() { self.begin_in_window(cx.core, mv, follows) } else { None };
            // Built per move: it borrows the source the hooks own, and the moves above take the hooks mutably.
            let outline = Outline::new(&*self.source).columns(layout.column_count()).layout(layout);
            let step = match begun.map_or_else(|| nav::step(layout.nav(), &outline, &mut state, mv, mods), NavStep::Moved) {
                // The ends of the outline, and the first move into it, land on an item, not on a section stop.
                NavStep::Moved(to)
                    if self.source.section_stop(to)
                        && !self.source.selectable_section(to)
                        && (lead.is_none() || matches!(mv, NavMove::Start | NavMove::End)) =>
                {
                    let forward = !matches!(mv, NavMove::End | NavMove::Back | NavMove::Up | NavMove::PageUp);
                    NavStep::Moved(self.off_section(layout, to, forward))
                }
                step => step,
            };
            match step {
                NavStep::Moved(to) if cells => {
                    let reveal = self.cell_move(comp, layout, mv, to, state.column, mods);
                    self.reveal_with(layout, reveal);
                }
                NavStep::Column(column) if cells => {
                    if let Some((at, _)) = start {
                        let reveal = self.cell_move(comp, layout, mv, at, column, mods);
                        self.reveal_with(layout, reveal);
                    }
                }
                // An arrow at the edge of the grid still runs the rules: it collapses the selection to the active cell.
                NavStep::Stay if cells && !mods.lead && rows::cell_direction(mv, mods).is_some() => {
                    if let Some((at, column)) = start {
                        self.cell_move(comp, layout, mv, at, column, mods);
                    }
                }
                NavStep::Column(column) => self.lead.column = column,
                NavStep::Moved(to) => {
                    self.move_lead(to, LeadSource::Keys);
                    if mods.extend && matches!(mode, SelectMode::Multi | SelectMode::Cells) {
                        let anchor = state.anchor.unwrap_or(to);
                        self.change_by(SelectionChange::Set(self.range(Some(layout), anchor, to)), PickBy::Keys);
                    } else if !mods.lead && !mods.extend && comp.items().arrows_select {
                        self.pick_by(comp, to, false, false, PickBy::Keys);
                    }
                    // A row that is in view already stays where it is, however high it is.
                    if begun.is_none() || self.waits_to_show() {
                        self.reveal_with(layout, to);
                        self.window_goes(if follows { NavMove::End } else { mv });
                    } else {
                        // What is around the list shows it.
                        self.reveal_around = Some((to, self.input_at));
                    }
                }
                NavStep::Expand(at) => self.events.push(CollectionEvent::Open(OpenChange::new(self.source.key(at), true))),
                NavStep::Collapse(at) => self.events.push(CollectionEvent::Open(OpenChange::new(self.source.key(at), false))),
                _ => {}
            }
        }
    }

    /// Ctrl+Tab and its platform equivalents at a collection of pages: the lead and the selection move to the next
    /// (or previous) item that can be taken, wrapping at the ends.
    pub(super) fn switch_page(&mut self, comp: &C, cx: &mut Cx<'_, C>, props: &CollectionProps, layout: &C::ItemLayout) {
        if !props.pages {
            return;
        }
        let forward = if cx.core.intents.take_exact(&Intent::switch_page(true)) {
            true
        } else if cx.core.intents.take_exact(&Intent::switch_page(false)) {
            false
        } else {
            return;
        };
        let len = self.source.len();
        let Some(from) = self.lead.key.as_ref().and_then(|key| self.index_of(key)) else { return };
        let takes = |row: &usize| self.source.enabled(*row) && !self.source.is_section(*row) && layout.shown(*row);
        let to = (1..len).map(|step| if forward { (from + step) % len } else { (from + len - step) % len }).find(takes);
        if let Some(to) = to {
            self.move_lead(to, LeadSource::Keys);
            self.pick_by(comp, to, false, false, PickBy::Keys);
            self.reveal_with(layout, to);
        }
    }

    /// The nearest row from `at` in the direction that is an item the lead can take, `at` when there is none.
    pub(super) fn off_section(&self, layout: &C::ItemLayout, at: usize, forward: bool) -> usize {
        let item = |row: &usize| self.source.enabled(*row) && !self.source.is_section(*row) && layout.shown(*row);
        let found = if forward { (at..self.source.len()).find(item) } else { (0..=at).rev().find(item) };
        found.unwrap_or(at)
    }

    /// Forward and Back on the lead section `at` open and close it when it has children, the tree rule; whether or not
    /// they do, a plain Forward or Back is the section's and moves nothing else. `true` when the move was taken.
    fn section_move(&mut self, at: usize, mv: NavMove, mods: MoveMods) -> bool {
        let wanted = match mv {
            NavMove::Forward => true,
            NavMove::Back => false,
            _ => return false,
        };
        if mods != MoveMods::PLAIN {
            return false;
        }
        if self.source.has_children(at) && self.source.open(at) != wanted {
            self.events.push(CollectionEvent::Open(OpenChange::new(self.source.key(at), wanted)));
        }
        true
    }

    /// Space, Ctrl+Space, the toggle columns' keys and activation at the lead. A key that toggles acts at its press, not
    /// again at the auto-repeats while it is held.
    pub(super) fn intent_actions(&mut self, comp: &C, cx: &mut Cx<'_, C>, props: &CollectionProps, lead_at: Option<usize>, header_held: bool) {
        let ctx = cx.core.ctx.clone();
        if !header_held
            && (if Self::space_toggles(comp, props) { cx.core.intents.take_press(&ctx, &Intent::Space) } else { cx.core.intents.take(Intent::Space) })
            && let Some(row) = lead_at
        {
            self.space_key(comp, cx, props, row);
        }
        if !header_held
            && cx.core.intents.take_press(&ctx, &Intent::TogglePick)
            && let Some(row) = lead_at
        {
            self.pick_by(comp, row, false, true, PickBy::Keys);
        }
        // An open rename that ignores Shift+Enter and Ctrl/Cmd+Enter holds them (`rename_plain_enter`): a toggle column
        // bound to one of them reads the press and flips nothing.
        let ignoring = props.rename_plain_enter && self.renaming.key.is_some();
        self.column_keys(cx, lead_at.filter(|_| !header_held && !ignoring));
        // The pass's `update_inputs` turned an `Activate` intent into the keyed activation.
        let activated = cx.core.intents.take(Intent::Activate) || cx.core.activation.is_some_and(|activation| activation.by_key);
        // The Enter of a rename field that a dropdown's list takes from it commits or ends the rename, which runs until
        // the rows are drawn later in this pass: it activates no row, and the popup or menu the list is in stays open.
        if activated && self.renaming.key.is_some() {
            cx.core.activation = None;
            return;
        }
        if activated
            && !header_held
            && let Some(row) = lead_at
        {
            // A disabled lead does not run, as a press on it does not: the collection is not activated, so the popup or
            // menu it is in stays open.
            if !self.source.enabled(row) {
                cx.core.activation = None;
            }
            self.activate_lead(comp, props, row);
        }
    }

    /// Activates the lead after a keyboard press, with the same disabled check as pointer activation.
    fn activate_lead(&mut self, comp: &C, props: &CollectionProps, row: usize) {
        let key = self.source.key(row);
        if !self.source.enabled(row) {
            self.events.push(CollectionEvent::Refused(key));
            return;
        }
        if !props.arrows_select && !self.holds(row) {
            self.pick_by(comp, row, false, false, PickBy::Keys);
        }
        self.keyed_activation = Some(key.clone());
        self.events.push(CollectionEvent::Activate(key));
    }

    /// The context-menu key at the lead asks for the lead row's menu (`row_menu`). With no lead the intent stays
    /// untaken, so the collection's own context request covers it, as a secondary release on its empty area does.
    pub(super) fn context_key(&mut self, cx: &mut Cx<'_, C>, layout: &C::ItemLayout, at: Placement, lead_at: Option<usize>) {
        // Focus on a part of a row the lead never reached (an access focus straight onto a row's thumbnail button) asks
        // at that row: the row whose children's group holds the focused stop.
        let lead_at = lead_at.or_else(|| {
            if cx.core.intents.peek() != Some(&Intent::ContextMenu) {
                return None;
            }
            let group = crate::runtime::focus::focused_rec(&cx.core.ctx).filter(|rec| rec.stop.part.is_some())?.stop.group?;
            let id = cx.core.id;
            (0..self.source.len()).find(|&row| super::rows::row_group(super::members::item_id(&cx.core.ctx, id, &self.source.key(row))) == group)
        });
        if let Some(row) = lead_at
            && cx.core.intents.take(Intent::ContextMenu)
        {
            // A focused part of an item (a row's thumbnail that is a button) is where the key asks, as the part under the
            // pointer is for a secondary click.
            let part = crate::runtime::focus::focused_rec(&cx.core.ctx).filter(|rec| rec.stop.id != cx.core.id).and_then(|rec| rec.stop.part);
            self.row_menu(cx, layout, at, row, None, part);
        }
    }

    /// Under `menu_on_click`, this pass's keyed activation of a row the source lets open its menu on a click
    /// (`ItemSource::menu_on_click`) also asks for that row's menu, as a plain click on it does (`press.rs`); the
    /// menu sits at the row (`row_menu`), as the context-menu key's does. Other rows only activate.
    pub(super) fn menu_on_keyed_activation(&mut self, cx: &mut Cx<'_, C>, props: &CollectionProps, layout: &C::ItemLayout, at: Placement) {
        if !props.menu_on_click {
            return;
        }
        if let Some(row) = self.keyed_activation.as_ref().and_then(|key| self.index_of(key))
            && self.source.menu_on_click(row)
        {
            self.row_menu(cx, layout, at, row, None, None);
        }
    }

    /// Delete and Backspace at the lead of a `deletable` collection: the request names the rows `acted_on` names. The
    /// keys stay untaken (shortcut candidates) in a collection that is not `deletable`.
    pub(super) fn delete_key(&mut self, cx: &mut Cx<'_, C>, props: &CollectionProps, lead_at: Option<usize>) {
        if !props.deletable {
            return;
        }
        let forward = cx.core.intents.take_exact(&Intent::delete(true, Granularity::Unit));
        let back = cx.core.intents.take_exact(&Intent::delete(false, Granularity::Unit));
        if !(forward || back) {
            return;
        }
        if props.hover_keys.delete {
            let picked = self.placed().rows();
            if !picked.is_empty() {
                self.events.push(CollectionEvent::Delete(self.keys_at(&picked)));
                return;
            }
            // The first listed current key the source holds, in the host's list order.
            let current = props
                .current
                .as_deref()
                .and_then(|keys| keys.downcast_ref::<Vec<C::Key>>())
                .and_then(|keys| keys.iter().find_map(|key| self.index_of(key)));
            if let Some(row) = current.or(lead_at) {
                self.events.push(CollectionEvent::Delete(self.keys_at(&[row])));
            }
            return;
        }
        let Some(row) = lead_at else { return };
        self.events.push(CollectionEvent::Delete(self.keys_at(&self.acted_on(row))));
    }

    /// The edit commands the collection declares (`ItemsShape::keys`): Copy of a `copy_rows` collection puts the
    /// selected rows' text on the clipboard in display order, one row per line; with nothing selected the command is
    /// inactive and is taken without a write, so it never reaches the commands around the collection. Select All of
    /// a multi-select collection selects every shown row that can be picked, in display order, as one change; rows in
    /// a closed group are not shown and stay out of it. The lead stays where it is when its row is in the selection:
    /// `Set` takes its last key as the lead, so the lead's key goes last. A focused text field in the rows declares
    /// both itself and takes them first, since focus decides.
    pub(super) fn edit_commands(&mut self, comp: &C, cx: &mut Cx<'_, C>, props: &CollectionProps, layout: &C::ItemLayout) {
        if props.copy_rows && cx.core.intents.take_exact(&Intent::Edit(EditCommand::Copy)) {
            let rows = self.placed().rows();
            if !rows.is_empty() {
                let lines: Vec<_> = rows.iter().map(|&at| self.source.text(at).unwrap_or_default()).collect();
                crate::runtime::egui::clipboard::copy_text(&cx.core.ctx, lines.join("\n"));
            }
        }
        if props.select_all && Self::select_mode(comp) == SelectMode::Multi && cx.core.intents.take_exact(&Intent::Edit(EditCommand::SelectAll)) {
            let mut keys: Vec<C::Key> =
                (0..self.source.len()).filter(|&at| layout.shown(at) && self.pickable(at)).map(|at| self.source.key(at)).collect();
            if let Some(held) = self.lead.key.as_ref().and_then(|lead| keys.iter().position(|key| key == lead)) {
                keys[held..].rotate_left(1);
            }
            self.change_by(SelectionChange::Set(keys), PickBy::Keys);
        }
    }

    /// Whether Space toggles something: a cell, a pick of several, or the preview, which a second Space closes.
    fn space_toggles(comp: &C, props: &CollectionProps) -> bool {
        match props.space {
            SpaceAction::Activate => !matches!(Self::select_mode(comp), SelectMode::None | SelectMode::Single),
            SpaceAction::ToggleCell | SpaceAction::Preview => true,
            SpaceAction::PickLead | SpaceAction::ActivateLead | SpaceAction::None => false,
        }
    }

    /// Space on the lead row `row`, as `CollectionProps.space` says.
    fn space_key(&mut self, comp: &C, cx: &mut Cx<'_, C>, props: &CollectionProps, row: usize) {
        match props.space {
            SpaceAction::Activate => match Self::select_mode(comp) {
                SelectMode::None => self.events.push(CollectionEvent::Activate(self.source.key(row))),
                SelectMode::Single => {
                    if !self.source.enabled(row) || (self.source.section_stop(row) && !self.source.selectable_section(row)) {
                        return;
                    }
                    self.plain_pick(comp, row, PickBy::Keys);
                }
                _ => {
                    if !self.source.enabled(row) {
                        return;
                    }
                    self.pick_by(comp, row, false, true, PickBy::Keys);
                }
            },
            SpaceAction::PickLead => match Self::select_mode(comp) {
                SelectMode::None => self.events.push(CollectionEvent::Activate(self.source.key(row))),
                _ => {
                    if !self.source.enabled(row) || (self.source.section_stop(row) && !self.source.selectable_section(row)) {
                        return;
                    }
                    self.plain_pick(comp, row, PickBy::Keys);
                }
            },
            SpaceAction::ActivateLead => {
                if crate::contract::steps::takes_activation(cx.core.resolved) {
                    self.activate_lead(comp, props, row);
                }
            }
            SpaceAction::ToggleCell => self.toggle_by_key(cx, row),
            SpaceAction::Preview => self.events.push(CollectionEvent::Preview(self.source.key(row))),
            SpaceAction::None => {}
        }
    }

    /// The keys of the toggle columns, claimed while the collection has focus: each flips its column at the lead. When
    /// the lead's cell is closed and the lead is selected, the selected rows with an open cell flip. The auto-repeats of a
    /// held key are taken and flip nothing.
    fn column_keys(&mut self, cx: &mut Cx<'_, C>, lead_at: Option<usize>) {
        let keyed: Vec<_> = self.header.toggle_columns().filter_map(|(column, toggle)| Some((toggle.key?, column, toggle))).collect();
        for (chord, column, toggle) in keyed {
            crate::contract::Focus::claim(cx, chord);
            while let Some((_, place)) = keys::take_first_claimed_placed(&cx.core.ctx, cx.core.id, &[chord]) {
                if !keys::is_repeat(&cx.core.ctx, place)
                    && let Some(row) = lead_at.and_then(|lead| self.toggle_from(lead, &column, toggle))
                {
                    self.toggle_column(cx, row, column.clone(), toggle);
                }
            }
        }
    }

    /// The row whose cell of `column` a key flips first with the lead at `lead`: the lead, or the first selected row
    /// with an open cell when the lead is selected and its own cell is closed. A sub-row leads other sub-rows only, so
    /// its key does not reach the selected row that holds it. An exclusive column reads the lead only.
    fn toggle_from(&self, lead: usize, column: &ColumnKey, toggle: ToggleColumn) -> Option<usize> {
        if self.toggle_open(lead, column) {
            return Some(lead);
        }
        if toggle.exclusive || !self.holds(lead) {
            return None;
        }
        let sub_row = self.source.sub_row(lead).is_some();
        let open = |at: usize| self.source.sub_row(at).is_some() == sub_row && self.source.enabled(at) && self.toggle_open(at, column);
        self.placed().rows().into_iter().find(|&at| open(at))
    }

    /// Flips the first enabled toggle cell of row `row`.
    fn toggle_by_key(&mut self, cx: &mut Cx<'_, C>, row: usize) {
        let Some((column, toggle)) = self.header.toggle_columns().find(|(column, _)| self.source.toggle_enabled(row, column)) else { return };
        self.toggle_column(cx, row, column, toggle);
    }

    /// Flips the cell of `column` in row `row`; when the row is selected, the same cell of every selected row follows
    /// to the value the row took, as a sweep would. The edits name no modifiers: those held belong to the key, not to a
    /// press on the cell.
    fn toggle_column(&mut self, cx: &mut Cx<'_, C>, row: usize, column: ColumnKey, toggle: ToggleColumn) {
        let selected = self.holds(row);
        let others: Vec<usize> =
            if selected && !toggle.exclusive { self.placed().rows().into_iter().filter(|&at| at != row).collect() } else { Vec::new() };
        let mods = craft_keymap::Mods::NONE;
        let Some(on) = self.flip_toggle(cx, row, column.clone(), toggle, mods) else { return };
        for at in others {
            if self.source.enabled(at)
                && !self.source.is_section(at)
                && self.source.toggle_enabled(at, &column)
                && self.source.toggled(at, &column) != on
            {
                self.flip_toggle(cx, at, column.clone(), toggle, mods);
            }
        }
    }

    /// The stacking keys move the selection (or the lead's row); the rename command starts an edit of its name while
    /// the lead's row is shown, since a row in a closed group has no editor.
    pub(super) fn reorder_and_rename(
        &mut self,
        comp: &C,
        cx: &mut Cx<'_, C>,
        (props, layout): (&CollectionProps, &C::ItemLayout),
        lead_at: Option<usize>,
    ) {
        if let Some(mv) = crate::contract::reorder::take_move_item(&mut cx.core.intents)
            && props.reorder.is_some()
            && let Some(at) = lead_at
            && !self.source.section_stop(at)
            && comp.can_drag(&self.source.key(at))
        {
            self.key_reorder(comp, cx, props, at, mv);
        }
        if let Some(at) = lead_at
            && layout.shown(at)
            && self.can_rename_at(comp, at)
            && cx.core.intents.take(Intent::Rename)
        {
            self.begin_rename(comp, cx, at);
        }
    }

    /// Typed text moves the lead to the next enabled, shown item whose label starts with it.
    pub(super) fn type_ahead(&mut self, comp: &C, cx: &mut Cx<'_, C>, layout: &C::ItemLayout, lead_at: Option<usize>) {
        let (ctx, id, len) = (cx.core.ctx.clone(), cx.core.id, self.source.len());
        let folder = cx.core.env.folder();
        while let Some(text) = cx.core.intents.take_text() {
            let now = frame::clock(&ctx);
            let mut typing = cx.core.memory.session::<Typing>(sub(id, "typing")).0.clone();
            let mut prefix = String::new();
            for letter in text.chars() {
                prefix = typing.push(letter, now).to_owned();
            }
            cx.core.memory.session::<Typing>(sub(id, "typing")).0 = typing;
            let source = &*self.source;
            let label = |at| {
                if source.enabled(at) && !source.is_section(at) && layout.shown(at) {
                    source.text(at).unwrap_or_default()
                } else {
                    Default::default()
                }
            };
            if let Some(to) = TypeAhead::pick(&prefix, lead_at, len, label, |text| folder.key(text)) {
                self.move_lead(to, LeadSource::Keys);
                self.pick_by(comp, to, false, false, PickBy::Keys);
                self.reveal_with(layout, to);
            }
        }
    }
}
