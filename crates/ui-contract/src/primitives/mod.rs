//! Painters, `Draw`, the sensing core, the text adapter and `ImeSurface`.

pub(crate) mod app_icon_art;
pub use app_icon_art::{AppIconSlot, check_app_icon_drawing};
mod auto_scroll_mark;
pub mod backdrop;
mod color_ranges;
pub(crate) mod content;
mod disabled_outline;
mod draw;
mod extent_store;
mod face;
mod faces;
pub(crate) mod flag_mark;
mod focus_ring;
pub(crate) mod fonts_measure;
#[doc(hidden)]
pub mod glyph;
mod handle;
mod host;
mod icon;
mod ime_surface;
mod kit;
mod marker;
mod measure_seed;
mod paint_slot;
mod plan_text;
pub(crate) mod pointer_art;
mod record;
mod reset_mark;
mod rule;
mod scroll_bar;
pub(crate) mod sensing;
mod state_layer;
mod surface;
mod surround;
pub(crate) mod svg_set;
#[doc(hidden)]
pub mod svg_tree;
pub(crate) mod text;
pub(crate) mod text_adapter;
mod text_input;
pub mod textures;
mod tool;
mod worker_measure;
mod wrap;

pub use auto_scroll_mark::AutoScrollMark;
pub use color_ranges::{COLORED_TEXT_LIMIT, ColorRange, ColorRanges, RangeInk};
pub use content::{ContentPainterCx, DocRun, DocText, FaceRun};
pub use draw::{Dashes, DataStrokeWidth, DataWidth, Draw, MeshShapes, MixedMark, PaintShape, StrokeColor, StrokePlace, StrokeWidth, WellFill};
pub use extent_store::{ExtentBytes, ExtentStore};
pub use face::FacePaint;
pub use faces::FacesCx;
pub use flag_mark::{FlagMark, paint_flag_mark, paint_galley_flags};
pub use focus_ring::{FocusKind, FocusRing};
pub use fonts_measure::FontsMeasure;
pub use handle::{Handle, HandleShape};
pub use host::HostStyle;
#[cfg(feature = "suite")]
pub(crate) use icon::LayerInks;
pub use icon::{Glyph, IconMark, IconSet, IconSource, IconSpec, Mirror, has_icon, icon_names, is_directional, paint_icon, paint_own_mark};
pub(crate) use icon::{SvgIcon, draws_icon};
pub use ime_surface::ImeSurface;
pub use kit::{
    Checker, CheckerArea, GridAxis, GridCrowding, GridInk, GridLines, GridLook, GridStroke, MAX_LINES, RulerFace, Tick, TickEdge, TickRank, dashed,
    drop_mark, ellipse, fill_polygon, fill_swept_disc, grid_lines, grid_lines_with, marching_ants, marching_ants_of, outline, outline_with, ramp,
    steps, swath, ticks,
};
pub use marker::{Marker, MarkerSize};
pub use measure_seed::MeasureSeed;
pub use paint_slot::PaintSlot;
pub use plan_text::{MarkKind, PlanText, SpanPaint};
pub use pointer_art::{DrawingCursorLook, painted_image};
pub use reset_mark::ResetMark;
pub use rule::{RectSide, Rule, RuleKind};
pub use scroll_bar::{HiddenContent, ScrollBar};
pub use sensing::{PartResult, TextOutcome, cancel_press_of, hand_over_press, member_gesture_running};
pub use state_layer::{StateLayer, StateLayerKind};
#[cfg(feature = "suite")]
pub(crate) use surface::surface_limit;
pub(crate) use surface::{Frames as SurfaceFrames, Limits as SurfaceLimits, SurfaceSlot, fit_to_frame, limit_surfaces};
pub use surface::{Surface, frame_surfaces};
pub use surround::{SurroundTile, paint_surround, surround_tessellator};
#[cfg(feature = "suite")]
pub(crate) use svg_set::Class;
#[cfg(feature = "suite")]
pub(crate) use svg_set::Layer;
pub use svg_set::{AppIconNames, AppIcons, CatalogDrawing, app_icon_names, check_icon_svg, register_app_icons};
pub use text::{ChordText, HAlign, LayoutRun, LeastLayout, ReadingMeasure, Span, TextLayout, TextRun, Wrap};
pub use text_input::{
    Completer, Completion, EditorLine, EditorPurpose, EditorRun, EditorState, EditorSurrounding, ImeStamp, LineBreak, LineBreaks, SubmitKey, TabKey,
    TextKey, TextOptions,
};
pub use textures::TextureCache;
pub use tool::ToolIcon;
pub use worker_measure::{PlacedRow, PlanRecipe, WorkerMeasure, set_measure_lanes};

#[cfg(feature = "testing")]
pub use textures::FakeThumbSource;
pub use textures::{
    CachedTexture, LoadFailure, LoadResult, LoadedPicture, LoaderOptions, MAX_TEXTURE, Priority, Revision, Serials, StateLook, TextureBudget,
    TextureKey, TextureLedger, TextureLoader, TextureState, TextureStatistics, TextureStore, TextureStoreOptions, TextureWords, ThumbFit, ThumbJob,
    ThumbPaint, ThumbRender, ThumbRequest, ThumbSource, ThumbnailOptions, Thumbnails, fit_image, fit_rect, reduce_image, texture_factor,
    texture_side, thumb_image,
};

pub(crate) use disabled_outline::DisabledOutline;
pub(crate) use draw::DataMode;
#[doc(hidden)]
pub use draw::DrawEnv;
pub(crate) use draw::surface_look_shapes;
#[cfg(feature = "testing")]
#[doc(hidden)]
pub use draw::take_kept_mesh_builds;
#[doc(hidden)]
pub use record::PaintRecord;
pub(crate) use record::{Adopted, FaceRecord, face_id};
pub(crate) use text::TextEnv;
