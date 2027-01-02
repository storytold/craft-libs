//! The library's sense set, for a root or a part.

use bitflags::bitflags;

bitflags! {
    /// What a root or a part senses. The egui adapter maps the root's sense to egui's.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct Sense: u32 {
        /// Hover only.
        const HOVER = 1;
        /// A press released within slop activates.
        const CLICK = 2;
        /// A press that moves past slop drags.
        const DRAG = 4;
        /// A Tab stop.
        const FOCUS = 8;
        /// The whole wheel: horizontal and vertical scroll and zoom go here.
        const WHEEL = 16;
        /// A press on this shape leaves key focus and any draft where they are.
        const KEEP_FOCUS = 32;
        /// A press on this shape moves key focus to its component, and to the part when the part is focusable.
        const TAKE_FOCUS = 64;
        /// The horizontal wheel share, taken without focus or arming; the split rule passes the vertical share on.
        const WHEEL_X = 128;
        /// A middle press that ends within slop is a click the component reads from its press; it never activates.
        /// Without this bit a middle press only captures for a drag.
        const MIDDLE_CLICK = 256;
        /// The vertical wheel share, taken without the other two; the split rule passes the horizontal share and zoom on.
        const WHEEL_Y = 512;
        /// The zoom share (Ctrl or Cmd with the wheel, pinch), taken without scroll; the split rule passes both scroll shares on.
        const WHEEL_ZOOM = 1024;
        /// A secondary press captures the part and its release is reported to it, so a part that senses only a click
        /// still gets its context click, and one that drags drags with the secondary button too. Without this bit the
        /// shape takes no secondary press: it goes to the next shape under it that senses this bit.
        const CONTEXT_CLICK = 2048;
        /// A container root learns of a primary press on its own surface: inside its rect, on its layer, where no
        /// shape takes the press. The root takes no press and no focus by it, so it is no click target.
        const SURFACE = 4096;
        /// A part of an item of a collection: an unmodified primary click on it also picks the item, as a click on the
        /// item's own area does. The part reports its own click as well.
        const PICKS_ITEM = 8192;
        /// The press sets the value under the pointer: it begins a gesture at once, so a press released within slop
        /// is a one-value gesture, not a click. Declared with `DRAG`: a drag moves the value with the pointer.
        /// `Cx::follow_press` runs that gesture for a component whose bound value is what lies under the pointer; a
        /// part with more to do (one that sweeps over several values) handles the press's phases itself.
        const SETS_ON_PRESS = 16384;
        /// A zoom zone: a vertical wheel over the shape zooms the view of the innermost enclosing taker of the zoom
        /// share (a ruler over its time area). The shape takes no wheel share itself.
        const WHEEL_ZOOMS_VIEW = 32768;
        /// The gesture begins at the first move after the press, inside slop, and the value follows the pointer from
        /// there, so it does not jump when the press passes slop. A press released with no move is a click. Declared
        /// with `DRAG` by a part whose click does nothing a drag could be mistaken for (a transform box's handles).
        /// The component begins the gesture from `PressPhase::Held`.
        const FOLLOWS_IN_SLOP = 65536;
        /// A press on this shape that moves past slop is not the shape's: the press passes to the shape ranked under
        /// it that senses a drag, with its start. Released within slop it is the shape's click. Declared with `CLICK`,
        /// without `DRAG`.
        const PASSES_DRAG = 131072;
        /// The vertical wheel share, taken only while the component holds key focus or a press armed it, in any wheel
        /// scope: a control whose wheel steps what focus picks rather than what the pointer is over (the focused thumb
        /// of a range). Every other wheel bit the shape senses waits for focus with it. A control that senses no wheel
        /// bit takes no wheel at all, so the wheel over it scrolls the region around it.
        const WHEEL_Y_FOCUSED = 262144;
        /// A sideways wheel zone: a plain vertical wheel under the pointer goes to the shape ahead of the vertical
        /// scroll regions inside it, as its horizontal scroll. With Cmd or Ctrl the shape is skipped,
        /// unless it has `WHEEL_SIDEWAYS_CMD` too.
        const WHEEL_SIDEWAYS = 524288;
        /// A sideways wheel zone of the Cmd/Ctrl wheel: a vertical wheel with Cmd or Ctrl under the pointer goes to
        /// the shape ahead of the vertical scroll regions inside it, as its horizontal scroll. Without them the shape is
        /// skipped, unless it has `WHEEL_SIDEWAYS` too.
        const WHEEL_SIDEWAYS_CMD = 1048576;
        /// The whole wheel, taken only while a primary press on the component is captured: at rest the wheel over the
        /// shape goes to what is around it (a pad that scales what it drags).
        const WHEEL_HELD = 2097152;
        /// With DRAG, keep the desktop click radius (at least six points) on a fine adjustment
        /// control. A drag that crosses it still measures its full travel from the press.
        const DESKTOP_DRAG = 4194304;
        /// A middle press on this shape is not the shape's: it goes to the next shape under it without this bit. For a
        /// control that covers a canvas and drags with the primary button only, so a middle drag still pans the view, and
        /// for a button in an item of a collection that senses `MIDDLE_CLICK` (the close button of a tab).
        const PASSES_MIDDLE = 8388608;
        /// With `CLICK | DRAG`: a primary press held past `press::MAX_CLICK_TIME` starts the drag within slop, as soon as
        /// the pointer is off the press point, so a slow movement smaller than slop still moves the value. The release
        /// of that drag is no click; a press that stays still is a click however long it is held. For a part whose click
        /// changes nothing and whose drag moves the value by the pointer's travel from the press (a relative knob). A
        /// part whose drag puts the value under the pointer, or begins something new there (a frame, a stroke), leaves
        /// the bit out: a slow click would make the value jump. The second press of a double click stays a click with
        /// the bit too, so a held one drags nothing until it leaves slop.
        ///
        /// A part that senses no `CLICK`, or senses `SETS_ON_PRESS`, needs no bit: a long hold starts its drag, moved or
        /// not. On every other part a press within slop stays a click however long it is held.
        const HOLD_DRAGS = 16777216;
    }
}

impl Sense {
    /// The bits that make a shape a press candidate.
    pub const PRESS: Sense = Sense::CLICK.union(Sense::DRAG);

    /// The bits that make a shape register a wheel taker.
    pub const WHEELS: Sense = Sense::WHEEL
        .union(Sense::WHEEL_X)
        .union(Sense::WHEEL_Y)
        .union(Sense::WHEEL_ZOOM)
        .union(Sense::WHEEL_ZOOMS_VIEW)
        .union(Sense::WHEEL_Y_FOCUSED)
        .union(Sense::WHEEL_SIDEWAYS)
        .union(Sense::WHEEL_SIDEWAYS_CMD)
        .union(Sense::WHEEL_HELD);

    /// Whether a press can start on a shape with this sense.
    pub const fn takes_press(self) -> bool {
        self.intersects(Sense::PRESS)
    }
}
