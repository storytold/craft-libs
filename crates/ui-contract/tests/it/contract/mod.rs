//! The component contract and the show pipeline: the steps each shape runs, and the rules the steps keep.

pub(crate) mod adjusted;
pub(crate) mod apply_edit;
pub(crate) mod fixes;
pub(crate) mod gesture;
pub(crate) mod ghost;
pub(crate) mod hit_order;
pub(crate) mod hovered_hint;
pub(crate) mod inspect_region;
pub(crate) mod kept_leaf;
pub(crate) mod level;
pub(crate) mod live_room;
pub(crate) mod memo_in_view;
pub(crate) mod memo_key;
pub(crate) mod memo_row;
pub(crate) mod pages;
pub(crate) mod pointer;
pub(crate) mod refused_set;
pub(crate) mod reset;
pub(crate) mod style;
pub(crate) mod tip_room;
pub(crate) mod tracked_bind;
pub(crate) mod visited_type;
