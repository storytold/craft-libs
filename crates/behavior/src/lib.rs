//! Pure UI behaviours (layer 1): press lifecycle, `ValueDrag`, navigation, item layouts, edit events,
//! `overlay::place`, `fit` and the other rules that read no `Context`.
//!
//! The crate depends on no egui crate: it uses `emath`, `kurbo` (geometry), `serde` (saved data) and the `accesskit`
//! data crate only.
#![warn(missing_docs)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod anchor;

pub mod arrangement;
pub mod canvas;
pub mod codec;
pub mod columns;
pub mod command;
pub mod cursor;
pub mod digit_keys;
pub mod divider;
pub mod doc_key;
pub mod dock;
pub mod edit_history;
pub mod editor;
pub mod eviction;
pub mod extent_cache;
pub mod extent_index;
pub mod extent_layout;
pub mod fit;
pub mod flow;
pub mod focus;
pub mod frame_step;
pub mod grid;
pub mod hit;
pub mod hold_repeat;
pub mod input;
pub mod intent;
pub mod item_layout;
pub mod item_marquee;
pub mod item_source;
pub mod keys;
pub mod label_column;
pub mod layout_memory;
pub mod list_window;
pub mod middle_scroll;
pub mod monitor;
pub mod motion;
pub mod nav;
pub mod one_press;
pub mod overlay;
pub mod part;
pub mod placement;

pub mod pixel_size;

pub mod press;
pub mod quantity;
pub mod role_rule;
mod row_order;
pub mod row_plan;
pub mod row_window;
pub mod scroll;
pub mod selection;
pub mod sense;
mod shared_store;
pub mod sizing;
pub mod spatial_layout;
mod stable_hash;
pub mod testing;
pub mod typing;
pub mod value;
pub mod value_drag;
pub mod wheel;

pub mod geometry;

pub use accesskit::{Action as AccessAction, ActionData as AccessData};

pub use anchor::Anchor9;

pub use arrangement::Arrangement;
pub use canvas::CanvasTransform;

pub use canvas::{CanvasView, RulerUnits, TickLabels, Ticks, ViewHistory, ViewPlace, ZoomFloor, ZoomScheme, resize_cursor};
/// The f64 geometry crate the canvas view and its callers share.
pub use kurbo;

pub use codec::{Caret, Codec, NotAValue, NumberCodec, ParseNote, PlainText, decimals_for_step};
pub use columns::{ColumnKey, ColumnWidth, GridSection, GridView, sub_row_cells};
pub use command::{CommandFlags, pick_instance, resolve_flags};
pub use cursor::{
    CountMark, Cursor, CursorBadge, CursorIcon, CursorPriority, CursorRing, IconId, OutlineWeight, PaintedCursor, PointerGlyph, RingTone,
};
pub use digit_keys::{DigitEntry, DigitKeys};
pub use doc_key::DocKey;
pub use dock::DockSide;
pub use edit_history::EditHistory;
pub use editor::{EditorInput, SurroundingUnit};
pub use extent_cache::{ExtentCache, ExtentCacheError, ExtentKey, MeasuredExtent, MemoryExtentCache, SharedExtentCache, stable_id};
pub use extent_index::ExtentIndex;
pub use extent_layout::ExtentLayout;
pub use flow::{Axis, Flow, Insets};
pub use focus::{CancelRule, KeyOwner, OwnerClass, PressFocus, ScopeKind};
pub use frame_step::{FRAME_STEP_MAX, frame_step};
pub use grid::{GridCursor, GridMeasure, resolve_columns};
pub use hit::{HitLevel, HitPriority, HitShape, ResolveFor, Shape, Winner, resolve, resolve_mapped};
pub use input::Input;
pub use intent::{AccessRequest, EditCommand, Granularity, Intent, MoveMods, NavMove, TextPos};
pub use item_layout::{FreeLayout, ItemLayout, LineIndex, SHEET_ZOOM, SheetLayout, SpanLayout, TileLayout, TileNav};
pub use item_marquee::{MarqueeMode, MarqueeSelect};
pub use item_source::{AwaitedFaces, DisplayOrder, ItemSource, Keyed, Outline, RowExtent, SizeHint, keyed};
pub use keys::{CopyKeys, DropOperation, KeyRole, ReorderKeys};
pub use label_column::{LabelColumn, LabelPlacement};
pub use layout_memory::SizeTween;
pub use list_window::{
    BuiltRows, ListWindow, MeasureResult, MeasureWork, Measurement, Overscan, PlacedRow, RevealAlign, RowEntry, RowGap, SavedPosition, WindowRows,
};
pub use middle_scroll::{MiddleButton, MiddleScroll};
pub use monitor::{Monitor, MonitorKey};
pub use motion::{MotionKind, MotionMode, Playback};
pub use nav::{Arrows, Letters, NavOutline, NavShape, NavState, NavStep, Roving, TypeAhead, lead_step, wheel_step};
pub use part::{PartKey, PartRef};
pub use spatial_layout::SpatialLayout;

pub use pixel_size::PixelSize;

pub use hold_repeat::HoldRepeat;
pub use press::{
    Buttons, MultiTap, MultiTouch, PassInput, PointerButton, PointerEvent, PointerKind, PointerSample, PressAside, PressCancel, PressMachine,
    PressPhase, PressPick, PressStart, PressState, PressStep, count_clicks,
};
pub use quantity::Reader;
pub use role_rule::{GridFacts, RoleRule, is_checkable, is_selectable, role_violations};
pub use row_plan::{
    BlockExtent, ContentHash, FacesNow, FixedPart, FlowItem, KeyMismatch, KeyedExtent, MeasureId, MeasureParts, NestedBlocks, PlanBlock, PlanExtent,
    PlanMemo, Reliance, RowPlan, TextExtent, TextMeasure, TextSpan, TextSpec, TextWrap,
};
pub use row_window::{Arranged, Placeholder, RowWindow, RowWork, Showing, WorkRow};
pub use scroll::{ScrollPos, ScrollSpan, ThumbEnd};
pub use selection::{
    CellAdvance, CellAt, CellDirection, CellRange, CellSelection, CellSpace, PlacedSelection, Positions, RowAt, Selection, SelectionChange,
    SelectionModel,
};
pub use sense::Sense;
pub use sizing::{ControlMetrics, Metrics, Proposal};
pub use typing::{EditRun, Ended, EscapeRule, Escaped, Typed, TypingRun};
pub use value::{
    Applied, CancelReason, EditEvent, EditEvents, EditPolicy, Gesture, GestureId, GestureNote, GesturePhase, Mixed, Preview, Validity, Value,
    same_in_f32, same_in_f32_at,
};
pub use value_drag::{DragModifier, DragModifiers, DragSegments, ValueDrag, wrap_value};
pub use wheel::{
    GESTURE_GAP, SidewaysWheel, Wheel, WheelEase, WheelFocus, WheelGesture, WheelMods, WheelNotch, WheelPhase, WheelRoom, WheelSource, WheelTaker,
    WheelUnit,
};

#[cfg(test)]
extern crate self as craft_behavior;

#[cfg(test)]
#[path = "../tests/main.rs"]
mod integration;
