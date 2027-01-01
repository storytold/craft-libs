//! AccessKit nodes and requests of item rows, section rows and toggle cells.

use super::geometry::OVERFLOW_TOLERANCE;
use super::lead::PickBy;
use super::{ITEM_NODE, ItemsHooks, Placement, TOGGLE_CELL, key_hash, section_part};
use crate::contract::collection::{ActivateOn, CollectionEvent, ContextMenuRequest, LeadSource, OpenChange};
use crate::contract::cx::{CxCore, Pointer as _};
use crate::contract::{Collection, Cx};
use crate::runtime::access::{self, OutlineLevel, Role};
use crate::runtime::focus;
use craft_behavior::{ColumnKey, NavMove, PartRef};
use egui::{Context, Id, Rect, Vec2};

impl<C: Collection> ItemsHooks<'_, '_, C> {
    /// The access sub-node of each toggle cell of row `(at, key)`, named by its cell, else by its column's header, and carrying its state,
    /// below the row's node for the cell, else the row's node `item`, clamped into the row's `clip`. An AccessKit click
    /// on it reaches `toggle_by_access`. A cell the row recorded a whole key for is keyed with it; otherwise a row keyed
    /// `row_key` keys each cell `<row key>.<part>`: the column's
    /// [`automation_part`](crate::contract::ToggleColumn::automation_part), else its key.
    pub(super) fn report_toggle_cells(
        &self,
        ctx: &Context,
        (id, item, row_key): (Id, Id, Option<&str>),
        (at, key): (usize, &C::Key),
        (cells, clip, enabled): (&[(ColumnKey, Rect)], Rect, bool),
        env: &crate::runtime::env::EnvView<'_>,
    ) {
        let mut toggles = None;
        for (column, toggle) in self.header.toggle_columns() {
            let Some((_, rect)) = cells.iter().find(|(held, _)| *held == column) else { continue };
            let recorded = toggles.get_or_insert_with(|| super::header::recorded_toggle_names(ctx, item)).as_ref();
            let Some(cell) = self.header.toggle_cell(recorded, item, &column, env) else { continue };
            let role = match (toggle.exclusive, cell.check_box) {
                (true, _) => Role::RADIO_BUTTON,
                (false, true) => Role::CHECK_BOX,
                (false, false) => Role::SWITCH,
            };
            let mut node = access::SubNode::new(TOGGLE_CELL.at(key_hash(&(super::members::item_hash(ctx, id, key), &column))), role);
            node.name = access::Name::Text(cell.name);
            node.flags.set(crate::style::Flags::CHECKED, self.source.toggled(at, &column));
            node.flags.set(crate::style::Flags::MIXED, cell.mixed);
            if let Some(whole) = cell.key {
                node.full_key(whole);
            } else if let Some(row) = row_key {
                let part = column.part();
                node.full_key(access::part_key(row, toggle.automation_part.unwrap_or(&part)));
            }
            if let Some(chord) = toggle.key {
                node.shortcut(chord.display(crate::runtime::windows::os_of(ctx)));
            }
            let decl = access::SubDecl {
                owner: id,
                component: "",
                node: &node,
                rect: recorded.and_then(|row| row.band).map_or(*rect, |band| rect.intersect(band)),
                clip,
                enabled: enabled && self.source.enabled(at) && self.toggle_open(at, &column),
                focusable: false,
                clickable: enabled && self.source.enabled(at) && self.toggle_open(at, &column),
                // The cell is part of its row, whose menu it opens (`toggle_by_access`).
                context_menu: enabled && self.source.enabled(at),
                active: false,
                face: None,
                label: "",
                parent: cell.cell,
            };
            access::report_sub(ctx, &decl);
            if cell.tipped {
                crate::runtime::egui::access::note_hinted(ctx, access::sub_node_id(id, node.part));
            }
        }
    }

    /// The collection's node for the section row `at` that the component does not lay out itself: a heading named by
    /// the row's text, expandable when it has children, that serves Click, Expand and Collapse. Its bounds are the row's
    /// `rect` clamped into the rows' `clip`.
    pub(super) fn report_section_node(&self, ctx: &Context, id: Id, at: usize, (rect, clip): (Rect, Rect), enabled: bool) {
        let mut node = access::SubNode::new(section_part(&self.source.key(at)), Role::HEADING);
        node.name = access::Name::Text(self.source.text(at).map(|text| text.into_owned()).unwrap_or_default());
        node.level(OutlineLevel::from_zero(self.source.depth(at)));
        if self.source.has_children(at) {
            node.expanded = Some(self.source.open(at));
        }
        let decl = access::SubDecl {
            owner: id,
            component: "",
            node: &node,
            rect,
            clip,
            enabled: enabled && self.source.enabled(at),
            focusable: false,
            clickable: enabled && self.source.enabled(at),
            context_menu: false,
            active: false,
            face: None,
            label: "",
            parent: id,
        };
        access::report_sub(ctx, &decl);
    }

    /// AccessKit requests on an item or section row's collection node (`report_section_node`), while the collection
    /// and row are enabled: Focus moves the lead to the row and key focus to the collection; Click also picks an item
    /// and activates it when the collection activates on click, or activates a section it does not select. Expand and
    /// Collapse open and close rows with children. Scroll Into View, which a disabled row takes too so a screen reader
    /// can still reach it, brings the row into view without moving the lead or focus. If the collection scrolls itself, the outer scroll owner then shows the row's visible piece.
    pub(super) fn node_by_access(
        &mut self,
        comp: &C,
        cx: &mut Cx<'_, C>,
        props: &crate::contract::CollectionProps,
        layout: &C::ItemLayout,
        place: Placement,
    ) {
        use craft_behavior::AccessAction;
        let enabled = cx.core.resolved.enabled;
        if !cx.core.intents.has_targeted_access() {
            return;
        }
        let (_, built) = self.built(layout, place.rect, place.offset, self.xf);
        let built: Vec<usize> = built
            .into_iter()
            .filter(|&at| {
                !self.source.section_stop(at)
                    || self.source.selectable_section(at)
                    || cx.part_if_declared(section_part(&self.source.key(at))).is_none()
            })
            .collect();
        // Each row's parts: an item row's node is its `ITEM_NODE` part, a section row's its `section_part`. The keys are
        // read without recording them: the rows the pass builds take their places.
        let source = &*self.source;
        let rows: Vec<(craft_behavior::PartRef, usize)> = super::members::with_item_hashes(&cx.core.ctx, cx.core.id, |hash| {
            built
                .into_iter()
                .flat_map(|at| {
                    let key = source.key(at);
                    [(ITEM_NODE.at(hash(&key)), at), (section_part(&key), at)]
                })
                .collect()
        });
        let wanted = |request: &craft_behavior::AccessRequest| request.target.is_some_and(|part| rows.iter().any(|(held, _)| *held == part));
        while let Some(request) = cx.core.intents.take_access_where(wanted) {
            let Some(at) = request.target.and_then(|part| rows.iter().find(|(held, _)| *held == part)).map(|(_, at)| *at) else {
                continue;
            };
            if request.action != AccessAction::ScrollIntoView && !(enabled && self.source.enabled(at)) {
                continue;
            }
            let key = self.source.key(at);
            match request.action {
                AccessAction::Focus | AccessAction::Click => {
                    if self.lead.key.as_ref() != Some(&key) {
                        self.move_lead(at, LeadSource::Keys);
                    }
                    // A Click takes the focus where a press on the row does: a dropdown's options leave it on the
                    // opener, so the pick gives the keys back to the field.
                    if request.action == AccessAction::Focus || props.focus_on_press {
                        focus::request_now(&cx.core.ctx, focus::FocusTarget::Id(cx.core.id));
                    }
                    if request.action == AccessAction::Click {
                        if self.source.section_stop(at) && !self.source.selectable_section(at) {
                            self.events.push(CollectionEvent::Activate(key));
                        } else {
                            self.plain_pick(comp, at, PickBy::Keys);
                            if props.activate == ActivateOn::Click {
                                self.activation_clicks = 1;
                                self.events.push(CollectionEvent::Activate(key));
                            }
                        }
                        // As a plain pointer click does (`press.rs`), the click also asks for the row's menu under
                        // `menu_on_click` when the source allows it for that row.
                        if props.menu_on_click && self.source.menu_on_click(at) {
                            self.row_menu(cx, layout, place, at, None, None);
                        }
                    }
                }
                AccessAction::ShowContextMenu => self.row_menu(cx, layout, place, at, None, None),
                AccessAction::ScrollIntoView => self.reveal_with(layout, at),
                AccessAction::Expand | AccessAction::Collapse => {
                    let open = request.action == AccessAction::Expand;
                    if self.source.has_children(at) && self.source.open(at) != open {
                        self.events.push(CollectionEvent::Open(OpenChange::new(key, open)));
                    }
                }
                _ => {}
            }
        }
    }

    /// The context menu of row `at` (in `column`, for a cell's request) asked at the row rather than at a pointer: by
    /// the keyboard or through AccessKit. The request is at the row's bottom start corner, and the context request a
    /// `Trigger::Context` opener reads (9.2 rule 3) is the row's rect. The row becomes the lead first. `part` is the
    /// part of the row the request is at (a focused thumbnail button), as the part under the pointer is for a secondary
    /// click.
    pub(super) fn row_menu(
        &mut self,
        cx: &mut Cx<'_, C>,
        layout: &C::ItemLayout,
        place: Placement,
        at: usize,
        column: Option<ColumnKey>,
        part: Option<PartRef>,
    ) {
        let key = self.source.key(at);
        if self.lead.key.as_ref() != Some(&key) {
            self.move_lead(at, LeadSource::Keys);
        }
        let rect = self.screen(layout, place.rect, at, place.offset, place.rtl);
        crate::runtime::keys::request_context(&cx.core.ctx, cx.core.id, rect, None, crate::runtime::keys::ContextSource::KeyOrAccess);
        let spot = self.on_screen(rect.left_bottom());
        self.ask_menu(ContextMenuRequest { key, at: spot, column, part, pointer: None, click: false });
    }

    /// AccessKit's scrolling of the collection in a view of the size `view`: by a page, or to an offset from the start of the
    /// rows. Returns the end that a page past it goes to.
    pub(super) fn scroll_by_access(&mut self, core: &mut CxCore<'_>, view: Vec2) -> Option<NavMove> {
        use craft_behavior::{AccessAction, AccessData};
        if !self.scrolls || self.in_view || core.memory.is_peek() || crate::runtime::measure::active(&core.ctx) {
            self.reach = (false, false);
            return None;
        }
        let (least, most) = (self.min_offset(view.y), self.max_offset(view.y));
        let most_x = self.max_offset_x(view.x);
        self.reach = (most - least > OVERFLOW_TOLERANCE, most_x > OVERFLOW_TOLERANCE);
        let rtl = core.flow.is_rtl();
        let mut ended = None;
        while let Some(request) = core.intents.take_scroll_access(false) {
            let page = match request.action {
                AccessAction::ScrollUp => Vec2::new(0.0, -view.y),
                AccessAction::ScrollDown => Vec2::new(0.0, view.y),
                AccessAction::ScrollLeft => Vec2::new(if rtl { view.x } else { -view.x }, 0.0),
                AccessAction::ScrollRight => Vec2::new(if rtl { -view.x } else { view.x }, 0.0),
                _ => Vec2::ZERO,
            };
            let (x, y) = match request.data {
                Some(AccessData::SetScrollOffset(to)) if page == Vec2::ZERO => (to.x, least + to.y),
                _ => (self.offset_x + f64::from(page.x), self.offset + f64::from(page.y)),
            };
            ended = (page.y > 0.0 && self.offset >= most).then_some(NavMove::End);
            if x.is_finite() && y.is_finite() {
                (self.offset_x, self.offset) = (x.clamp(0.0, most_x), y.clamp(least, most));
            }
        }
        ended
    }

    /// An AccessKit click on a toggle cell's sub-node flips that cell, as a click on it does; its context-menu action
    /// opens the row's menu in that cell's column, as a secondary click on the cell does.
    pub(super) fn toggle_by_access(&mut self, cx: &mut Cx<'_, C>, layout: &C::ItemLayout, place: Placement) {
        use craft_behavior::AccessAction;
        if !cx.core.resolved.enabled {
            return;
        }
        let wanted = |request: &craft_behavior::AccessRequest| {
            matches!(request.action, AccessAction::Click | AccessAction::ShowContextMenu)
                && request.target.is_some_and(|part| part.key == TOGGLE_CELL)
        };
        while let Some(request) = cx.core.intents.take_access_where(wanted) {
            let Some(part) = request.target else { continue };
            let (_, built) = self.built(layout, place.rect, place.offset, self.xf);
            // Section stops have no toggle cells, and the keys are read without recording them.
            let (source, header) = (&*self.source, &self.header);
            let found = super::members::with_item_hashes(&cx.core.ctx, cx.core.id, |hash| {
                built.into_iter().filter(|&at| source.enabled(at) && !source.section_stop(at)).find_map(|at| {
                    let item = hash(&source.key(at));
                    header
                        .toggle_columns()
                        .find(|(column, _)| TOGGLE_CELL.at(key_hash(&(item, column))) == part)
                        .map(|(column, toggle)| (at, column, toggle))
                })
            });
            match found {
                Some((at, column, _)) if request.action == AccessAction::ShowContextMenu => {
                    self.row_menu(cx, layout, place, at, Some(column), None);
                }
                Some((at, column, toggle)) => {
                    let mods = crate::runtime::pointer::frame_raw(&cx.core.ctx).mods;
                    self.flip_toggle(cx, at, column, toggle, mods);
                }
                None => {}
            }
        }
    }
}
