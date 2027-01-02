//! The page widgets, on craft-ui (feature `ui`). Every one reads the document through a small trait or plain values
//! the app passes, and reports what the user did; none owns pages.
//!
//! - `view`: [`PageView`] over the app's [`PageSource`]; overlays draw on its [`PlacedPage`]s.
//! - `thumbnails`: [`PageThumbnails`], the Pages panel and slide strip.
//! - `access`: the AccessKit description of the text on the pages.
//! - `setup`: [`PageSetupDialog`] and [`PageLayoutMenus`].
//! - `margins`: [`MarginHandles`] on the rulers.
//! - `header_footer`: [`HeaderFooterZones`].
//! - `range`: [`PageRangeField`] and [`PageRangeOptions`].
//! - `text_selection`: [`TextSelectTool`], a canvas tool over the app's [`PageTexts`].
//! - `preview`: [`PagePreview`].
//! - `marks`: [`TextFrameMarks`], hidden characters and frame extras.
//! - `column_bar`: [`ColumnBar`].
//! - `reading`: [`ReadingView`].
//! - `list`: [`PageList`], pages and artboards.
//! - `sync_views`: [`SyncedViews`].
//! - `grid`: [`PageGrids`], margins, columns and baseline grid.
//! - `table`: [`EdgePicker`], [`TableProperties`], [`TableSizePicker`], [`CellSelectionOverlay`].
//! - `view_rulers`: [`PageViewRulers`], rulers that count from the page under the pointer.

pub mod access;
pub mod column_bar;
#[cfg(feature = "screen-testing")]
pub mod fixtures;
pub mod grid;
pub mod header_footer;
pub mod list;
pub mod margins;
pub mod marks;
pub mod page_rulers;
pub mod preview;
pub mod range;
pub mod reading;
pub mod setup;
pub mod sync_views;
pub mod table;
pub mod text_selection;
pub mod thumbnails;
pub mod view;
pub mod view_rulers;

pub use access::{AccessBuilder, AccessDescriber, AccessNode, AccessPosition, BlockRole};
pub use column_bar::{ColumnBar, ColumnBarOutput, ColumnBarStyle};
pub use grid::{PageGrid, PageGridColors, PageGrids, PageGridsStyle, baseline_lines};
pub use header_footer::{HeaderFooterPage, HeaderFooterZones, HeaderFooterZonesOutput, HeaderFooterZonesStyle, Zone, ZoneAt, ZoneBands, ZoneText};
pub use list::{PageList, PageListEvent, PageListOutput, PageListRow, PageListWords};
pub use margins::{
    MarginChange, MarginEdge, MarginHandles, MarginHandlesOutput, MarginHandlesStyle, MarginRules, PageEdges, clamp_margin, dragged_margin,
    margin_range,
};
pub use marks::{FrameExtras, HiddenMark, MarkAnchor, PlacedMark, TextFrameMarks, TextFrameMarksStyle};
pub use page_rulers::{PageRulers, PageRulersOutput, RowDrag, VerticalRuler, VerticalRulerOutput, VerticalRulerStyle};
pub use preview::{PagePreview, PagePreviewCommands, PagePreviewOutput, PagePreviewWords};
pub use range::{PageRangeChoices, PageRangeCodec, PageRangeField, PageRangeFieldOutput, PageRangeOptions, PageRangeOptionsOutput, PageSelection};
pub use reading::{ReadingNav, ReadingNavOutput, ReadingState, ReadingView, ReadingViewOutput, ReadingViewStyle};
pub use setup::{PageLayoutChoice, PageLayoutMenus, PageSetupDialog};
pub use sync_views::{Lead, SyncedViews, SyncedViewsOutput, SyncedViewsState};
pub use table::{
    BorderEdges, BorderPreset, CellAlign, CellSelectionOverlay, CellSelectionStyle, EdgeKey, EdgeLook, EdgePicker, EdgePickerStyle, EdgeSize,
    RowHeight, SampleArea, TableChange, TableGeometry, TableLength, TableLengthEdit, TableProperties, TablePropertiesOutput, TableSizePicker,
    TableSizePickerOutput, TableSizePickerStyle, TableValues, TextDirection,
};
pub use text_selection::{
    MarkArea, MarkKind, PageTextSource, PageTexts, TextMark, TextMarks, TextMarksStyle, TextSelectState, TextSelectTool, TextSelection, TextSpan,
};
pub use thumbnails::{
    ORGANIZE_ZOOM, PageThumbnails, PageThumbnailsOutput, THUMBNAIL_ZOOM, ThumbnailArrangement, ThumbnailEvent, ThumbnailMarks, ThumbnailSection,
    ThumbnailWords, moved_page,
};
pub use view::{
    GoTo, GoToPlace, PICTURE_REACH, PageBody, PageInsets, PageMetricsStyle, PageRegion, PageRevision, PageSnap, PageSource, PageView, PageViewOutput,
    PageViewState, PageViewWords, PlacedPage,
};
pub use view_rulers::{PageViewRulers, PageViewRulersOutput, PageViewRulersStyle, RulerOrigin, RulerSpan, ruler_origin};
