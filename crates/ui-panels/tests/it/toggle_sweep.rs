//! What stays out of the check boxes one drag sets under a container with `toggle_sweep`: a titled section, a list's
//! rows and members, a table's header, a layer opened from inside and a nested container with a sweep of its own.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::{ColumnKey, ColumnWidth, ItemSource, Selection, SpanLayout, keyed};
use craft_ui::buttons::Button;
use craft_ui::choice::Checkbox;
use craft_ui::contract::overlay::{Dismiss, Outside};
use craft_ui::contract::{
    Bind, Collection, CollectionProps, CollectionResponse, ColumnSpec, Common, Component, ContainerProps, Cx, ItemOutput, MeasureCx, NoValue,
    Outcome, PaintUi, Props as _, Role, SetPosition, Show as _, ShowCollection as _, ShowContainer as _, show_item_in_flow,
};
use craft_ui::layout_components::Stack;
use craft_ui::list::{List, ListRow};
use craft_ui::popover::Popover;
use craft_ui::sections::Section;
use craft_ui::style::StyleCx;
use craft_ui::table::Table;
use craft_ui::testing::{Fixture, pointer, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Response, Ui, Vec2};

/// Shows `inside`, holding the second value's check box, under a check box "Outside" in one `toggle_sweep` stack, and
/// drags from one box to the other in each direction. Neither drag may change either value.
#[track_caller]
fn assert_kept_apart(inside: impl Fn(&mut Ui, &mut bool) + 'static) {
    let values = Rc::new(RefCell::new([false; 2]));
    let shown = Rc::clone(&values);
    let mut fixture = Fixture::new(move |ui| {
        let [outside, held] = &mut *shown.borrow_mut();
        Stack::new().toggle_sweep().show(ui, |ui, _| {
            Checkbox::new(Bind::bound(outside)).label("Outside").show(ui);
            inside(ui, held);
        });
    });
    fixture.room(Vec2::new(400.0, 400.0)).settle();
    let boxes = fixture.by_role(Role::CHECK_BOX);
    assert_eq!(boxes.len(), 2, "both check boxes show: {boxes:?}");
    for (from, to) in [(&boxes[0], &boxes[1]), (&boxes[1], &boxes[0])] {
        fixture.press(from);
        fixture.frame(vec![pointer::moved(to.center())]);
        fixture.release(to);
        fixture.idle(2);
        assert_eq!(*values.borrow(), [false, false], "a drag from {:?} to {:?} reaches no box of its group", from.rect, to.rect);
    }
    // The inner box takes a press of its own, so the drags above did not miss it.
    fixture.click(&boxes[1]);
    fixture.idle(2);
    assert_eq!(*values.borrow(), [false, true], "a click sets the inner box alone");
}

#[trial]
fn a_section_inside_a_swept_stack_keeps_its_check_boxes_apart() {
    assert_kept_apart(|ui, held| {
        Section::fixed("Section").show(ui, |ui, _| {
            Checkbox::new(Bind::bound(held)).label("Inside").show(ui);
        });
    });
}

/// The controls in a section's header are the section's own, as its body is.
#[trial]
fn a_section_header_inside_a_swept_stack_keeps_its_check_box_apart() {
    assert_kept_apart(|ui, held| {
        let section = Section::fixed("Section").controls(|ui, _| {
            Checkbox::new(Bind::bound(held)).label("Inside").show(ui);
        });
        section.show(ui, |_, _| {});
    });
}

#[trial]
fn a_list_row_inside_a_swept_stack_keeps_its_check_box_apart() {
    assert_kept_apart(|ui, held| {
        let now = *held;
        let next = RefCell::new(None);
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key).with_text(|_| std::borrow::Cow::Borrowed("Row"));
        List::new("Rows").show_items(ui, &source, &mut |_, _| {
            ListRow::new("Row").trailing_field(Checkbox::new(Bind::given(now)), |shown| {
                if let Some(on) = shown.events.landed() {
                    *next.borrow_mut() = Some(*on);
                }
            })
        });
        if let Some(on) = next.into_inner() {
            *held = on;
        }
    });
}

/// The output of a [`CheckMember`]: its response alone, with no event of its own.
struct MemberOut(Response);

/// The member reports no event.
enum NoEvent {}

impl Outcome for MemberOut {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.0
    }
}

impl ItemOutput<NoEvent> for MemberOut {
    fn into_event(self) -> Option<NoEvent> {
        None
    }
}

/// An item that is a member of its collection's run and shows a check box from its own paint.
#[derive(Component)]
struct CheckMember {
    #[common]
    common: Common,
    on: Rc<Cell<bool>>,
}

impl Component for CheckMember {
    const ROLE: Role = Role::LIST_ITEM;
    type Style = PlainStyle;
    type Output = MemberOut;

    fn style(_: &StyleCx<'_>, _: CheckMemberStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(120.0, MEMBER_H)
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let mut on = self.on.get();
        ui.child("check", cx.rect, Checkbox::new(Bind::bound(&mut on)).label("Inside"));
        self.on.set(on);
    }

    fn finish(self, cx: Cx<'_, Self>) -> MemberOut {
        MemberOut(cx.response.clone())
    }
}

/// The height of a [`CheckMember`].
const MEMBER_H: f32 = 24.0;

/// A collection whose items are members of its run (`Collection::MEMBERS`), as a tab strip's are.
#[derive(Component)]
#[component(collection)]
struct CheckMembers {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    items: CollectionProps,
}

impl Component for CheckMembers {
    const ROLE: Role = Role::LIST;
    type Style = PlainStyle;
    type Output = CollectionResponse<usize, NoEvent>;

    fn style(_: &StyleCx<'_>, _: CheckMembersStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> Self::Output {
        cx.collection_response()
    }
}

impl Collection for CheckMembers {
    const MEMBERS: bool = true;
    type Key = usize;
    type ItemLayout = SpanLayout;
    type Selection = Selection<usize>;
    type Item<'r> = CheckMember;
    type ItemEvent = NoEvent;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn item_layout(&self, source: &dyn ItemSource<usize>, width: f32, _: &StyleCx<'_>) -> SpanLayout {
        SpanLayout::new(source, width, MEMBER_H)
    }
}

#[trial]
fn a_member_of_a_collection_inside_a_swept_stack_keeps_its_check_box_apart() {
    assert_kept_apart(|ui, held| {
        let on = Rc::new(Cell::new(*held));
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        CheckMembers { common: Common::new(), props: ContainerProps::new(), items: CollectionProps::new() }
            .label("Members")
            .id_salt("members")
            .show_items(ui, &source, &mut |_, _| CheckMember { common: Common::new(), on: Rc::clone(&on) }.label("Member"));
        *held = on.get();
    });
}

#[trial]
fn a_shown_item_inside_a_swept_stack_keeps_its_check_box_apart() {
    assert_kept_apart(|ui, held| {
        let row = ListRow::new("Row").trailing_field(Checkbox::new(Bind::bound(held)).label("Inside"), |_| {});
        show_item_in_flow(ui, row, SetPosition::new(0).of(1));
    });
}

#[trial]
fn a_popover_opened_inside_a_swept_stack_keeps_its_check_boxes_apart() {
    assert_kept_apart(|ui, held| {
        let opener = Button::new("Open").show(ui);
        let mut open = true;
        Popover::new("Popover", Bind::bound(&mut open)).opened_by(&opener).dismiss(Dismiss::new().outside(Outside::Keep)).show(ui, |ui, _| {
            Checkbox::new(Bind::bound(held)).label("Inside").show(ui);
        });
    });
}

#[trial]
fn a_table_header_inside_a_swept_stack_keeps_its_check_box_apart() {
    assert_kept_apart(|ui, held| {
        const NAME: ColumnKey = ColumnKey::new("name");
        let columns = vec![ColumnSpec::new(NAME, "Name", ColumnWidth::fill(1.0))];
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        Table::new("Rows", columns).header_field(NAME, Checkbox::new(Bind::bound(held)).label("Inside"), |_| {}).show_items(
            ui,
            &source,
            &mut |_, icx| ListRow::new("Row").cells(icx.cells()),
        );
    });
}

#[trial]
fn a_nested_swept_stack_keeps_its_check_boxes_apart() {
    assert_kept_apart(|ui, held| {
        Stack::new().toggle_sweep().show(ui, |ui, _| {
            Checkbox::new(Bind::bound(held)).label("Inside").show(ui);
        });
    });
}

#[trial]
fn a_nested_swept_stack_sweeps_its_own_nested_stacks() {
    let values = Rc::new(RefCell::new([false; 3]));
    let shown = Rc::clone(&values);
    let mut fixture = Fixture::new(move |ui| {
        let [outside, first, second] = &mut *shown.borrow_mut();
        Stack::new().toggle_sweep().show(ui, |ui, _| {
            Checkbox::new(Bind::bound(outside)).label("Outside").show(ui);
            Stack::new().toggle_sweep().show(ui, |ui, _| {
                for (value, label) in [(&mut *first, "First"), (&mut *second, "Second")] {
                    Stack::new().id_salt(label).show(ui, |ui, _| {
                        Checkbox::new(Bind::bound(value)).label(label).show(ui);
                    });
                }
            });
        });
    });
    fixture.settle();
    let first = fixture.by_label("First").expect("first");
    let second = fixture.by_label("Second").expect("second");
    fixture.press(&first);
    fixture.frame(vec![pointer::moved(second.center())]);
    fixture.release(&second);
    fixture.idle(2);
    assert_eq!(*values.borrow(), [false, true, true], "the inner sweep sets both inner check boxes alone");
}
