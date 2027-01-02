//! Reading the pages of a PDF document.

use crate::content::{TypedIter, UntypedIter};
use crate::object::Array;
use crate::object::Dict;
use crate::object::Name;
use crate::object::Rect;
use crate::object::Stream;
use crate::object::dict::keys::*;
use crate::object::{MaybeRef, Object, ObjectLike};
use crate::object::array::ArrayIter;
use crate::reader::ReaderContext;
use crate::sync::OnceLock;
use crate::transform::Transform;
use crate::util::FloatExt;
use crate::xref::XRef;
use crate::filter::{FlateState, MAX_DECODED_STREAM};
use crate::object::stream::{ExternalStream, Incremental};
use alloc::borrow::Cow;
use alloc::boxed::Box;
use alloc::collections::{BTreeSet, VecDeque};
use alloc::vec;
use alloc::vec::Vec;
use core::ops::Deref;

/// Attributes that can be inherited.
#[derive(Debug, Clone)]
struct PagesContext {
    media_box: Option<Rect>,
    crop_box: Option<Rect>,
    rotate: Option<i32>,
}

impl PagesContext {
    fn new() -> Self {
        Self {
            media_box: None,
            crop_box: None,
            rotate: None,
        }
    }
}

/// A structure holding the pages of a PDF document.
pub struct Pages<'a> {
    pages: Vec<Page<'a>>,
    xref: &'a XRef,
}

impl<'a> Pages<'a> {
    /// Create a new `Pages` object within a bounded amount of page-tree work.
    fn new(
        pages_dict: &Dict<'a>,
        ctx: &ReaderContext<'a>,
        xref: &'a XRef,
        work_limit: usize,
    ) -> Result<Self, PageTreeError> {
        let mut pages = vec![];
        resolve_pages(pages_dict, &mut pages, ctx, work_limit)?;

        Ok(Self { pages, xref })
    }

    /// Create a new `Pages` object by bruteforce-searching.
    ///
    /// Of course this could result in the order of pages being messed up, but
    /// this is still better than nothing.
    pub(crate) fn new_brute_force(ctx: &ReaderContext<'a>, xref: &'a XRef) -> Option<Self> {
        crate::cancel::check(ctx.control())?;
        let mut pages = vec![];

        for object in xref.objects() {
            crate::cancel::check(ctx.control())?;
            if let Some(dict) = object.into_dict()
                && let Some(page) = Page::new(
                    &dict,
                    &PagesContext::new(),
                    Resources::new(Dict::empty(), None, ctx),
                    true,
                )
            {
                pages.push(page);
            }
        }

        crate::cancel::check(ctx.control())?;
        if pages.is_empty() {
            return None;
        }

        Some(Self { pages, xref })
    }

    /// Return the xref table (of the document the pages belong to).   
    pub fn xref(&self) -> &'a XRef {
        self.xref
    }
}

impl<'a> Deref for Pages<'a> {
    type Target = [Page<'a>];

    fn deref(&self) -> &Self::Target {
        &self.pages
    }
}

/// Craft patch: bound traversal work, not valid indirect page-tree depth. The root
/// and every raw `/Kids` entry consume one unit, including malformed, direct and
/// repeated entries. This also bounds the stack, visited set and returned pages.
/// Budget exhaustion or failed frame/page reservation rejects the whole traversal;
/// it must not trigger the unbounded brute-force page-repair fallback.
/// This is the default of [`DecodeLimits::max_page_tree_entries`](crate::DecodeLimits::max_page_tree_entries).
pub(crate) const MAX_PAGE_TREE_ENTRIES: usize = 100_000;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PageTreeError {
    Malformed,
    Limit,
    Cancelled,
}

struct PageTreeFrame<'a> {
    kids: ArrayIter<'a>,
    ctx: PagesContext,
    resources: Resources<'a>,
}

impl<'a> PageTreeFrame<'a> {
    fn new(dict: &Dict<'a>, mut ctx: PagesContext, resources: Resources<'a>) -> Option<Self> {
        ctx.media_box = dict.get::<Rect>(MEDIA_BOX).or(ctx.media_box);
        ctx.crop_box = dict.get::<Rect>(CROP_BOX).or(ctx.crop_box);
        ctx.rotate = dict.get::<i32>(ROTATE).or(ctx.rotate);
        let resources = Resources::from_scope(dict.get::<Dict<'a>>(RESOURCES), resources);

        Some(Self { kids: dict.get::<Array<'a>>(KIDS)?.raw_iter(), ctx, resources })
    }
}

/// PdfCraft patch: the largest `/UserUnit` honoured, as in Acrobat (a larger value counts as
/// this one).
const MAX_USER_UNIT: f64 = 75_000.0;

fn resolve_pages<'a>(
    pages_dict: &Dict<'a>,
    entries: &mut Vec<Page<'a>>,
    reader_ctx: &ReaderContext<'a>,
    work_limit: usize,
) -> Result<(), PageTreeError> {
    crate::cancel::check(reader_ctx.control()).ok_or(PageTreeError::Cancelled)?;
    let mut remaining = work_limit.checked_sub(1).ok_or(PageTreeError::Limit)?;
    let root =
        PageTreeFrame::new(pages_dict, PagesContext::new(), Resources::new(Dict::empty(), None, reader_ctx)).ok_or(PageTreeError::Malformed)?;
    let mut visited = BTreeSet::new();
    if let Some(id) = pages_dict.obj_id() {
        visited.insert(id);
    }
    let mut stack = Vec::new();
    stack.try_reserve(1).map_err(|_| PageTreeError::Limit)?;
    stack.push(root);

    while let Some(frame) = stack.last_mut() {
        crate::cancel::check(reader_ctx.control()).ok_or(PageTreeError::Cancelled)?;
        let Some(kid) = frame.kids.next() else {
            stack.pop();
            continue;
        };
        remaining = remaining.checked_sub(1).ok_or(PageTreeError::Limit)?;

        let dict = match kid {
            MaybeRef::Ref(id) => {
                // Check raw references before resolution: resolving a cyclic or
                // invalid reference through a typed iterator can end that iterator
                // and hide all later siblings. Leaves are deduplicated as well.
                if !visited.insert(id.into()) {
                    continue;
                }
                // Resolve each indirect child with the original document context,
                // preserving decode limits without accumulating an ancestor chain.
                reader_ctx.xref().get_with::<Dict<'a>>(id.into(), reader_ctx)
            }
            MaybeRef::NotRef(object) => object.into_dict(),
        };
        let Some(dict) = dict else {
            continue;
        };

        match dict.get::<Name<'_>>(TYPE).as_deref() {
            Some(PAGES) => {
                if let Some(child) = PageTreeFrame::new(&dict, frame.ctx.clone(), frame.resources.clone()) {
                    stack.try_reserve(1).map_err(|_| PageTreeError::Limit)?;
                    stack.push(child);
                }
            }
            // Let's be lenient and assume it's a `Page` in case it's `None` or something else
            // (see corpus test case 0083781).
            _ => {
                if let Some(page) = Page::new(&dict, &frame.ctx, frame.resources.clone(), false) {
                    entries.try_reserve(1).map_err(|_| PageTreeError::Limit)?;
                    entries.push(page);
                }
            }
        }
    }

    crate::cancel::check(reader_ctx.control()).ok_or(PageTreeError::Cancelled)?;
    Ok(())
}

/// The rotation of the page.
#[derive(Debug, Copy, Clone)]
pub enum Rotation {
    /// No rotation.
    None,
    /// A rotation of 90 degrees.
    Horizontal,
    /// A rotation of 180 degrees.
    Flipped,
    /// A rotation of 270 degrees.
    FlippedHorizontal,
}

/// PdfCraft patch: the cut-off for content that expands from its compressed streams. The decoded
/// content of a page may be `MAX_CONTENT_EXPANSION` times the size of those streams, and never less
/// than `MAX_DECODED_STREAM`. Real content expands a few times, and a stream that inflates a
/// thousandfold from a few kilobytes is a decompression bomb.
const MAX_CONTENT_EXPANSION: usize = 64;

/// PdfCraft patch: the decoded content of a page, produced a piece at a time, so that the whole of
/// it need not be in memory at once (see `interpret_page`). Plain streams and Flate streams without
/// a predictor are decoded as they are read. Any other stream is decoded whole when the reader is
/// made, as `page_stream` does, and the decoded streams share one `MAX_DECODED_STREAM`.
///
/// The decoded bytes of the page's streams are also cut off at a budget: `MAX_CONTENT_EXPANSION`
/// times their compressed size, counting each distinct stream once however many times `/Contents`
/// names it. Content that reaches the budget is cut short, and [`ContentReader::truncated`] says so.
pub struct ContentReader<'a> {
    pieces: VecDeque<Piece<'a>>,
    budget: usize,
    produced: usize,
    materialized: usize,
    truncated: bool,
}

/// One part of the content of a page, in order.
enum Piece<'a> {
    /// A stream's own bytes, which are not decoded.
    Plain { data: Cow<'a, [u8]>, pos: usize },
    /// A Flate stream, decoded as it is read.
    Flate { data: Cow<'a, [u8]>, state: FlateState },
    /// A stream that was decoded whole.
    Whole { data: Vec<u8>, pos: usize },
    /// The space that separates the streams of a `/Contents` array.
    Separator { written: bool },
}

impl Piece<'_> {
    fn exhausted(&self) -> bool {
        match self {
            Piece::Plain { data, pos } => *pos >= data.len(),
            Piece::Flate { data, state } => state.finished(data),
            Piece::Whole { data, pos } => *pos >= data.len(),
            Piece::Separator { written } => *written,
        }
    }

    fn incomplete(&self) -> bool {
        matches!(self, Piece::Flate { state, .. } if !state.complete())
    }

    /// Appends the next bytes of the piece to `out`, which may end at `limit` bytes.
    fn append_to(&mut self, out: &mut Vec<u8>, limit: usize) {
        match self {
            Piece::Plain { data, pos } => copy_from(data, pos, out, limit),
            Piece::Flate { data, state } => state.decode_into(data, out, limit),
            Piece::Whole { data, pos } => copy_from(data, pos, out, limit),
            Piece::Separator { written } => {
                out.push(b' ');
                *written = true;
            }
        }
    }
}

/// Copies the bytes of `data` from `pos` to `out`, up to `limit` bytes in all.
fn copy_from(data: &[u8], pos: &mut usize, out: &mut Vec<u8>, limit: usize) {
    let rest = data.get(*pos..).unwrap_or(&[]);
    let take = rest.len().min(limit.saturating_sub(out.len()));
    out.extend_from_slice(rest.get(..take).unwrap_or(&[]));
    *pos += take;
}

impl<'a> ContentReader<'a> {
    /// A reader of no content.
    fn empty() -> Self {
        Self {
            pieces: VecDeque::new(),
            budget: 0,
            produced: 0,
            materialized: 0,
            truncated: false,
        }
    }

    /// A reader of `streams`, the content of a page in order. `separated` says whether they come
    /// from an array, whose streams are separated by spaces. `cap` is the most bytes that streams
    /// decoded whole may make in all, and at least the budget's floor.
    fn new(streams: Vec<Stream<'a>>, separated: bool, cap: usize) -> Self {
        let mut counted = BTreeSet::new();
        let mut compressed = 0_usize;
        let mut pieces = VecDeque::new();
        let mut materialized = 0_usize;
        // The bytes that the streams decoded whole take up, separators included, as `page_stream`
        // counted them against `MAX_DECODED_STREAM`.
        let mut whole_used = 0_usize;
        let mut accepting_pieces = true;
        let mut truncated = false;
        for stream in streams {
            let newly_counted = counted.insert(stream.obj_id());
            if !accepting_pieces {
                truncated = true;
                if newly_counted {
                    compressed = compressed.saturating_add(stream.raw_data().len());
                }
                continue;
            }

            // Craft patch: a stream that declares `/Length 0` with only whitespace before a whole
            // `endstream` token adds no content, whatever its filters. An empty Flate stream never
            // reaches a final block, but nothing of the page is missing. A stream whose decryption
            // fails, or whose payload was recovered as empty under a larger or missing `/Length`
            // or without a verified boundary, still reads as incomplete.
            let incremental = if stream.is_declared_empty() {
                Incremental::Plain
            } else {
                stream.incremental()
            };
            let left = cap.saturating_sub(whole_used);
            if matches!(&incremental, Incremental::Whole) && left == 0 {
                accepting_pieces = false;
                truncated = true;
                if newly_counted {
                    compressed = compressed.saturating_add(stream.raw_data().len());
                }
                continue;
            }

            let raw = stream.raw_data();
            if newly_counted {
                compressed = compressed.saturating_add(raw.len());
            }

            match incremental {
                Incremental::Plain => pieces.push_back(Piece::Plain {
                    data: raw,
                    pos: 0,
                }),
                Incremental::Flate => {
                    let state = FlateState::new(&raw);
                    pieces.push_back(Piece::Flate { data: raw, state });
                }
                Incremental::Whole => {
                    let limit = left.min(stream.dict().ctx().decode_limits().max_decoded_stream());
                    let Ok((data, incomplete)) = stream.decoded_raw_within(raw, limit) else {
                        truncated = true;
                        continue;
                    };
                    truncated |= incomplete;
                    let mut data = data.into_owned();
                    // Whole-stream decoders may stop at the requested limit without exposing
                    // completion. Treat reaching it as incomplete rather than certifying a prefix.
                    if data.len() >= limit {
                        truncated = true;
                        data.truncate(limit);
                    }
                    whole_used = whole_used.saturating_add(data.len());
                    materialized = materialized.saturating_add(data.len());
                    pieces.push_back(Piece::Whole { data, pos: 0 });
                }
            }

            if separated {
                whole_used = whole_used.saturating_add(1);
                pieces.push_back(Piece::Separator { written: false });
            }
        }
        let budget = cap.max(MAX_CONTENT_EXPANSION.saturating_mul(compressed));

        Self {
            pieces,
            budget,
            produced: 0,
            materialized,
            truncated,
        }
    }

    /// Appends up to `max` bytes of the decoded content to `out`, and returns how many it appended.
    /// That is fewer than `max` only at the end of the content, or where it is cut short.
    pub fn read_into(&mut self, out: &mut Vec<u8>, max: usize) -> usize {
        let start = out.len();
        let end = start.saturating_add(max);

        while out.len() < end {
            let Some(piece) = self.pieces.front_mut() else {
                break;
            };
            if piece.exhausted() {
                self.truncated |= piece.incomplete();
                self.pieces.pop_front();
                continue;
            }

            let allowed = self.budget.saturating_sub(self.produced);
            if allowed == 0 {
                self.truncated = true;
                self.pieces.clear();
                break;
            }

            let before = out.len();
            piece.append_to(out, end.min(before.saturating_add(allowed)));
            self.produced += out.len() - before;
        }

        out.len() - start
    }

    /// The bytes of the content that were decoded whole when the reader was made. The caller
    /// charges these against its own budget, as it did for the whole content.
    pub fn materialized_len(&self) -> usize {
        self.materialized
    }

    /// Whether a stream was omitted, failed to decode, keeps its data in another file, or reached a
    /// content budget.
    /// This reports known incomplete input; it does not certify rendering fidelity.
    pub fn truncated(&self) -> bool {
        self.truncated
    }
}

/// A PDF page.
pub struct Page<'a> {
    inner: Dict<'a>,
    media_box: Rect,
    crop_box: Rect,
    rotation: Rotation,
    user_unit: f32,
    page_streams: OnceLock<Option<Vec<u8>>>,
    resources: Resources<'a>,
    ctx: ReaderContext<'a>,
}

impl<'a> Page<'a> {
    fn new(
        dict: &Dict<'a>,
        ctx: &PagesContext,
        resources: Resources<'a>,
        brute_force: bool,
    ) -> Option<Self> {
        // In general, pages without content are allowed, but in case we are brute-forcing
        // we ignore them.
        if brute_force && !dict.contains_key(CONTENTS) {
            return None;
        }

        // PdfCraft patch (38): a box that encloses no area is no box. A `/MediaBox` without
        // area (`[0 0 0 0]`) is read as a missing one, and a `/CropBox` that has none, or
        // none in common with the media box, as a missing one (the media box, ISO 32000-2
        // §14.11.2, Table 33). Kept, the page's visible region had no area: nothing was drawn
        // and no text was extracted, where other readers show the page.
        // A page's own box without area gives way to one it inherits that has some. Each box
        // set aside is logged, as other repairs of this reader are.
        // PdfCraft patch (44): a page with no `/MediaBox`, its own or inherited, or only ones
        // without area, is US Letter, not A4. The box is required (ISO 32000-2 §7.7.3.3,
        // Table 31) and has no default; other readers use Letter, as do PdfCraft's page model
        // and inspector. The page is then sized, placed and clipped by the same Letter region
        // and its content shows.
        let own_media = dict.get::<Rect>(MEDIA_BOX);
        let media_box = own_media
            .filter(has_area)
            .or(ctx.media_box.filter(has_area))
            .unwrap_or(LETTER);
        if own_media.or(ctx.media_box).is_some_and(|m| !has_area(&m)) {
            warn!("a /MediaBox without area was read as missing");
        }

        let shows = |c: &Rect| has_area(&c.intersect(media_box));
        let own_crop = dict.get::<Rect>(CROP_BOX);
        let crop_box = own_crop
            .filter(shows)
            .or(ctx.crop_box.filter(shows))
            .unwrap_or(media_box);
        if own_crop.or(ctx.crop_box).is_some_and(|c| !shows(&c)) {
            warn!("a /CropBox with no area in the media box was read as missing");
        }

        let rotation = match dict
            .get::<i32>(ROTATE)
            .or(ctx.rotate)
            .unwrap_or(0)
            .rem_euclid(360)
        {
            0 => Rotation::None,
            90 => Rotation::Horizontal,
            180 => Rotation::Flipped,
            270 => Rotation::FlippedHorizontal,
            _ => Rotation::None,
        };

        // PdfCraft patch: the page's own `/UserUnit` (it isn't inherited), read as Acrobat reads
        // it: a number from 1 up, at most `MAX_USER_UNIT`; anything else counts as 1.
        let user_unit = dict
            .get::<f64>(USER_UNIT)
            .filter(|u| *u >= 1.0)
            .map_or(1.0, |u| u.min(MAX_USER_UNIT) as f32);

        let ctx = resources.ctx.clone();
        let resources = Resources::from_scope(
            dict.get::<Dict<'_>>(RESOURCES),
            resources,
        );

        Some(Self {
            inner: dict.clone(),
            media_box,
            crop_box,
            rotation,
            user_unit,
            page_streams: OnceLock::new(),
            resources,
            ctx,
        })
    }

    fn operations_impl(&self) -> Option<UntypedIter<'_>> {
        let stream = self.page_stream()?;
        let iter = UntypedIter::new(stream);

        Some(iter)
    }

    /// PdfCraft patch: the content of the page, to be read a piece at a time (see
    /// [`ContentReader`]). Bare Flate streams use the separate incremental content budget,
    /// even when the document's ordinary materialization limit is lower. Consequently this
    /// can yield more bytes than [`Page::page_stream`] for the same stream. Whole-stream
    /// fallback decoders retain the document's ordinary limit.
    pub fn content_reader(&self) -> ContentReader<'a> {
        self.content_reader_within(MAX_DECODED_STREAM)
    }

    /// PdfCraft patch: [`Page::content_reader`], with `cap` in place of `MAX_DECODED_STREAM`.
    fn content_reader_within(&self, cap: usize) -> ContentReader<'a> {
        if let Some(stream) = self.inner.get::<Stream<'a>>(CONTENTS) {
            ContentReader::new(vec![stream], false, cap)
        } else if let Some(array) = self.inner.get::<Array<'a>>(CONTENTS) {
            let mut external = false;
            let streams = self
                .array_streams(&array)
                .filter_map(|stream| {
                    external |= stream.is_none();
                    stream
                })
                .collect();
            let mut reader = ContentReader::new(streams, true, cap);
            reader.truncated |= external;
            reader
        } else {
            warn!("contents entry of page was neither stream nor array of streams");

            let mut reader = ContentReader::empty();
            reader.truncated = self.inner.external_stream(CONTENTS).is_some();
            reader
        }
    }

    /// Craft patch (external streams): the streams of `array`, a `/Contents` array, each read when it
    /// is asked for, with `None` for one that keeps its data in another file. Any other item that is
    /// not a stream ends the list, as it ends `Array::iter`.
    fn array_streams(&self, array: &Array<'a>) -> impl Iterator<Item = Option<Stream<'a>>> {
        let ctx = self.ctx.clone();
        array.raw_iter().map_while(move |item| match item {
            MaybeRef::Ref(r) => {
                let stream = ctx.xref().get_with::<Stream<'a>>(r.into(), &ctx);
                if stream.is_none() {
                    ctx.xref().get_with::<ExternalStream<'a>>(r.into(), &ctx)?;
                }
                Some(stream)
            }
            MaybeRef::NotRef(object) => object.into_stream().map(Some),
        })
    }

    /// Return the decoded content stream of the page.
    pub fn page_stream(&self) -> Option<&[u8]> {
        let convert_single = |s: Stream<'_>| {
            let data = s.decoded().ok()?;
            // PdfCraft patch: take the decoded buffer instead of copying it (up to
            // `MAX_DECODED_STREAM` twice over).
            Some(data.into_owned())
        };

        self.page_streams
            .get_or_init(|| {
                if let Some(stream) = self.inner.get::<Stream<'_>>(CONTENTS) {
                    convert_single(stream)
                } else if let Some(array) = self.inner.get::<Array<'_>>(CONTENTS) {
                    let mut collected = vec![];

                    let mut streams = self.array_streams(&array).flatten();
                    loop {
                        // PdfCraft patch: the streams share one `MAX_DECODED_STREAM` (an array
                        // naming one inflating stream twenty times decoded 5 GB). No stream is
                        // looked for once it is used up.
                        let left = MAX_DECODED_STREAM.saturating_sub(collected.len());
                        if left == 0 {
                            break;
                        }
                        let Some(stream) = streams.next() else {
                            break;
                        };
                        let Ok(data) = stream.decoded_within(left) else {
                            continue;
                        };
                        // Exactly what this stream and its separator need: growing by doubling
                        // here held 1 GB for a 256 MiB stream.
                        collected.reserve_exact(data.len() + 1);
                        collected.extend_from_slice(&data);
                        // Streams must have at least one whitespace in-between.
                        collected.push(b' ');
                    }

                    Some(collected)
                } else {
                    warn!("contents entry of page was neither stream nor array of streams");

                    None
                }
            })
            .as_ref()
            .map(|d| d.as_slice())
    }

    /// Get the resources of the page.
    pub fn resources(&self) -> &Resources<'a> {
        &self.resources
    }

    /// Get the media box of the page.
    pub fn media_box(&self) -> Rect {
        self.media_box
    }

    /// Get the rotation of the page.
    pub fn rotation(&self) -> Rotation {
        self.rotation
    }

    /// Get the crop box of the page.
    pub fn crop_box(&self) -> Rect {
        self.crop_box
    }

    /// PdfCraft patch: the size of the page's user-space unit in points (`/UserUnit`).
    pub fn user_unit(&self) -> f32 {
        self.user_unit
    }

    /// Return the intersection of crop box and media box.
    pub fn intersected_crop_box(&self) -> Rect {
        self.crop_box().intersect(self.media_box())
    }

    /// Return the base dimensions of the page (same as `intersected_crop_box`, but with special
    /// handling applied for zero-area pages).
    pub fn base_dimensions(&self) -> (f32, f32) {
        let crop_box = self.intersected_crop_box();

        if (crop_box.width() as f32).is_nearly_zero() || (crop_box.height() as f32).is_nearly_zero()
        {
            // PdfCraft patch (44): the same US Letter default as a missing `/MediaBox`.
            (LETTER.width() as f32, LETTER.height() as f32)
        } else {
            // PdfCraft patch: retain a one-point floor after UserUnit, not one raw unit.
            // The stored unit is finite and within 1..=75000. Round upward only if the
            // reciprocal's f32 product would fall below one and trigger a placeholder.
            let mut raw_floor = 1.0 / self.user_unit;
            if raw_floor * self.user_unit < 1.0 {
                raw_floor = raw_floor.next_up();
            }
            let raw_floor = f64::from(raw_floor);
            (
                crop_box.width().max(raw_floor) as f32,
                crop_box.height().max(raw_floor) as f32,
            )
        }
    }

    /// Return the with and height of the page that should be assumed when rendering the page.
    ///
    /// Depending on the document, it is either based on the media box or the crop box
    /// of the page. In addition to that, it also takes the rotation of the page into account.
    pub fn render_dimensions(&self) -> (f32, f32) {
        let (base_width, base_height) = self.base_dimensions();
        // PdfCraft patch: in points, after `/UserUnit`.
        let (mut base_width, mut base_height) =
            (base_width * self.user_unit, base_height * self.user_unit);

        if matches!(
            self.rotation(),
            Rotation::Horizontal | Rotation::FlippedHorizontal
        ) {
            core::mem::swap(&mut base_width, &mut base_height);
        }

        (base_width, base_height)
    }

    /// Return an untyped iterator over the operators of the page's content stream.
    ///
    /// Craft patch: its inline images have the decode limits of the page's document.
    pub fn operations(&self) -> UntypedIter<'_> {
        let mut iter = self.operations_impl().unwrap_or(UntypedIter::empty());
        iter.set_decode_limits(self.ctx.decode_limits());
        iter
    }

    /// Get the raw dictionary of the page.
    pub fn raw(&self) -> &Dict<'a> {
        &self.inner
    }

    /// Get the xref table (of the document the page belongs to).
    pub fn xref(&self) -> &'a XRef {
        self.ctx.xref()
    }

    /// Return a typed iterator over the operators of the page's content stream.
    ///
    /// Craft patch: its inline images have the decode limits of the page's document.
    pub fn typed_operations(&self) -> TypedIter<'_> {
        TypedIter::from_untyped(self.operations())
    }

    /// Return the initial transform that should be applied when rendering.
    ///
    /// This accounts for the mismatch between PDF's y-up and most renderers'
    /// y-down coordinate system, the rotation of the page and the offset of
    /// the crop box.
    pub fn initial_transform(&self, invert_y: bool) -> Transform {
        let crop_box = self.intersected_crop_box();
        let (_, base_height) = self.base_dimensions();
        // PdfCraft patch: the page in points, after `/UserUnit`.
        let base_height = base_height * self.user_unit;
        let (width, height) = self.render_dimensions();

        let horizontal_t = Transform::ROTATE_CW_90 * Transform::translate((0.0, -width as f64));
        let flipped_horizontal_t =
            Transform::translate((0.0, height as f64)) * Transform::ROTATE_CCW_90;

        let rotation_transform = match self.rotation() {
            Rotation::None => Transform::IDENTITY,
            Rotation::Horizontal => {
                if invert_y {
                    horizontal_t
                } else {
                    flipped_horizontal_t
                }
            }
            Rotation::Flipped => {
                Transform::scale(-1.0) * Transform::translate((-width as f64, -height as f64))
            }
            Rotation::FlippedHorizontal => {
                if invert_y {
                    flipped_horizontal_t
                } else {
                    horizontal_t
                }
            }
        };

        let inversion_transform = if invert_y {
            Transform::new([1.0, 0.0, 0.0, -1.0, 0.0, base_height as f64])
        } else {
            Transform::IDENTITY
        };

        let user_space = Transform::translate((-crop_box.x0, -crop_box.y0));
        // PdfCraft patch: user space in units of `/UserUnit` points. A page without it keeps
        // exactly the transform it had.
        let user_space = if self.user_unit == 1.0 {
            user_space
        } else {
            Transform::scale(f64::from(self.user_unit)) * user_space
        };

        rotation_transform * inversion_transform * user_space
    }
}

/// A structure keeping track of the resources of a page.
#[derive(Clone, Debug)]
pub struct Resources<'a> {
    parent: Option<Box<Self>>,
    ctx: ReaderContext<'a>,
    // PdfCraft patch: legacy forms without Resources use the page, not their caller.
    page_properties: Dict<'a>,
    /// The raw dictionary of external graphics states.
    pub ext_g_states: Dict<'a>,
    /// The raw dictionary of fonts.
    pub fonts: Dict<'a>,
    /// The effective property dictionary selected at page or form entry.
    pub properties: Dict<'a>,
    /// The raw dictionary of color spaces.
    pub color_spaces: Dict<'a>,
    /// The raw dictionary of x objects.
    pub x_objects: Dict<'a>,
    /// The raw dictionary of patterns.
    pub patterns: Dict<'a>,
    /// The raw dictionary of shadings.
    pub shadings: Dict<'a>,
}

impl<'a> Resources<'a> {
    /// Use an object's entire resource dictionary, or inherit the enclosing scope when absent.
    ///
    /// An explicit dictionary, including an empty one, replaces the enclosing resources;
    /// missing names do not fall back individually. The enclosing reader context is retained
    /// so indirect resources keep the document's cross-references and decode limits.
    pub fn from_scope(resources: Option<Dict<'a>>, parent: Self) -> Self {
        match resources {
            Some(resources) => Self::new(resources, None, &parent.ctx),
            None => parent,
        }
    }

    /// Create a new `Resources` object from a dictionary with a parent.
    pub fn from_parent(resources: Dict<'a>, parent: Self) -> Self {
        let ctx = parent.ctx.clone();

        Self::new(resources, Some(parent), &ctx)
    }

    /// Create form resources, using page Properties only when Resources is absent.
    /// Other resource categories retain their existing parent-chain lookup.
    // PdfCraft patch: ISO 32000-2, 7.8.3 and Table 93 require the page origin.
    pub fn for_form(resources: Option<Dict<'a>>, parent: Self) -> Self {
        let properties =
            resources.as_ref().map_or_else(|| parent.page_properties.clone(), |dict| dict.get::<Dict<'_>>(PROPERTIES).unwrap_or_default());
        let mut result = Self::from_parent(resources.unwrap_or_default(), parent);
        result.properties = properties;
        result
    }

    /// Create a new `Resources` object.
    pub(crate) fn new(resources: Dict<'a>, parent: Option<Self>, ctx: &ReaderContext<'a>) -> Self {
        let ext_g_states = resources.get::<Dict<'_>>(EXT_G_STATE).unwrap_or_default();
        let fonts = resources.get::<Dict<'_>>(FONT).unwrap_or_default();
        let color_spaces = resources.get::<Dict<'_>>(COLORSPACE).unwrap_or_default();
        let x_objects = resources.get::<Dict<'_>>(XOBJECT).unwrap_or_default();
        let patterns = resources.get::<Dict<'_>>(PATTERN).unwrap_or_default();
        let shadings = resources.get::<Dict<'_>>(SHADING).unwrap_or_default();
        let properties = resources.get::<Dict<'_>>(PROPERTIES).unwrap_or_default();

        // PdfCraft patch: generic child resources retain the page origin.
        let page_properties = parent.as_ref().map_or_else(|| properties.clone(), |parent| parent.page_properties.clone());
        let parent = parent.map(Box::new);

        Self {
            parent,
            ext_g_states,
            fonts,
            color_spaces,
            properties,
            page_properties,
            x_objects,
            patterns,
            shadings,
            ctx: ctx.clone(),
        }
    }

    fn get_resource<T: ObjectLike<'a>>(&self, name: &Name<'_>, dict: &Dict<'a>) -> Option<T> {
        dict.get::<T>(name.deref())
    }

    /// Get the parent in the resource, chain, if available.
    pub fn parent(&self) -> Option<&Self> {
        self.parent.as_deref()
    }

    /// Get an external graphics state by name.
    pub fn get_ext_g_state(&self, name: &Name<'_>) -> Option<Dict<'a>> {
        self.get_resource::<Dict<'_>>(name, &self.ext_g_states)
            .or_else(|| self.parent.as_ref().and_then(|p| p.get_ext_g_state(name)))
    }

    /// Get a color space by name.
    pub fn get_color_space(&self, name: &Name<'_>) -> Option<Object<'a>> {
        self.get_resource::<Object<'_>>(name, &self.color_spaces)
            .or_else(|| self.parent.as_ref().and_then(|p| p.get_color_space(name)))
    }

    /// Get a font by name.
    pub fn get_font(&self, name: &Name<'_>) -> Option<Dict<'a>> {
        self.get_resource::<Dict<'_>>(name, &self.fonts)
            .or_else(|| self.parent.as_ref().and_then(|p| p.get_font(name)))
    }

    /// Craft patch (external streams): the parent to look `name` up in when `own`, a dictionary of this
    /// scope, gives nothing to read for it. None when `own` names a stream that keeps its data in
    /// another file, which hides an entry of the parent as a stream in this file does.
    fn parent_without_external(&self, name: &Name<'_>, own: &Dict<'a>) -> Option<&Self> {
        self.parent().filter(|_| own.external_stream(name.deref()).is_none())
    }

    /// Get a pattern by name.
    pub fn get_pattern(&self, name: &Name<'_>) -> Option<Object<'a>> {
        self.get_resource::<Object<'_>>(name, &self.patterns)
            .or_else(|| self.parent_without_external(name, &self.patterns)?.get_pattern(name))
    }

    /// Craft patch (external streams): the dictionary of the pattern `name`, if it is a stream that
    /// keeps its data in another file, for which [`Self::get_pattern`] returns `None`.
    pub fn external_pattern(&self, name: &Name<'_>) -> Option<Dict<'a>> {
        if self.get_resource::<Object<'_>>(name, &self.patterns).is_some() {
            return None;
        }
        self.patterns
            .external_stream(name.deref())
            .or_else(|| self.parent.as_ref().and_then(|p| p.external_pattern(name)))
    }

    /// Craft patch (external streams): the dictionary of the x object `name`, if it keeps its data in
    /// another file, for which [`Self::get_x_object`] returns `None`.
    pub fn external_x_object(&self, name: &Name<'_>) -> Option<Dict<'a>> {
        if self.get_resource::<Stream<'_>>(name, &self.x_objects).is_some() {
            return None;
        }
        self.x_objects
            .external_stream(name.deref())
            .or_else(|| self.parent.as_ref().and_then(|p| p.external_x_object(name)))
    }

    /// Get an x object by name.
    pub fn get_x_object(&self, name: &Name<'_>) -> Option<Stream<'a>> {
        self.get_resource::<Stream<'_>>(name, &self.x_objects)
            .or_else(|| self.parent_without_external(name, &self.x_objects)?.get_x_object(name))
    }

    /// Get a shading by name.
    pub fn get_shading(&self, name: &Name<'_>) -> Option<Object<'a>> {
        self.get_resource::<Object<'_>>(name, &self.shadings)
            .or_else(|| self.parent.as_ref().and_then(|p| p.get_shading(name)))
    }
}

// <https://github.com/apache/pdfbox/blob/a53a70db16ea3133994120bcf1e216b9e760c05b/pdfbox/src/main/java/org/apache/pdfbox/pdmodel/common/PDRectangle.java#L38>
const POINTS_PER_INCH: f64 = 72.0;
const POINTS_PER_MM: f64 = 1.0 / (10.0 * 2.54) * POINTS_PER_INCH;

/// PdfCraft patch (38): whether `r` encloses some area: finite, and wider and taller than
/// nothing.
fn has_area(r: &Rect) -> bool {
    let (w, h) = (r.width() as f32, r.height() as f32);
    w.is_finite()
        && h.is_finite()
        && w > 0.0
        && h > 0.0
        && !w.is_nearly_zero()
        && !h.is_nearly_zero()
}

/// The dimension of an A4 page.
pub const A4: Rect = Rect {
    x0: 0.0,
    y0: 0.0,
    x1: 210.0 * POINTS_PER_MM,
    y1: 297.0 * POINTS_PER_MM,
};

/// PdfCraft patch (44): the dimension of a US Letter page (8.5 × 11 in), the size of a page
/// that has no `/MediaBox`.
pub const LETTER: Rect = Rect {
    x0: 0.0,
    y0: 0.0,
    x1: 8.5 * POINTS_PER_INCH,
    y1: 11.0 * POINTS_PER_INCH,
};

pub(crate) mod cached {
    use crate::page::{PageTreeError, Pages};
    use crate::reader::ReaderContext;
    use crate::xref::XRef;
    use core::ops::Deref;

    // Keep in sync with the implementation in `sync`. We duplicate it here
    // to make it more visible since we have unsafe code here.
    #[cfg(feature = "std")]
    pub(crate) use std::sync::Arc;

    #[cfg(not(feature = "std"))]
    pub(crate) use alloc::rc::Rc as Arc;

    pub(crate) struct CachedPages {
        pages: Pages<'static>,
        // NOTE: `pages` references the data in `xref`, so it's important that `xref`
        // appears after `pages` in the struct definition to ensure correct drop order.
        _xref: Arc<XRef>,
    }

    impl CachedPages {
        /// The pages of `xref`, within its document's [`max_page_tree_entries`](crate::DecodeLimits::max_page_tree_entries).
        pub(crate) fn new(xref: Arc<XRef>) -> Result<Self, PageTreeError> {
            let work_limit = xref.decode_limits().max_page_tree_entries();
            // SAFETY:
            // - The XRef's location is stable in memory:
            //   - We wrapped it in a `Arc` (or `Rc` in `no_std`), which implements `StableDeref`.
            //   - The struct owns the `Arc`, ensuring that the inner value is not dropped during the whole
            //     duration.
            // - The internal 'static lifetime is not leaked because its rewritten
            //   to the self-lifetime in `pages()`.
            let xref_reference: &'static XRef = unsafe { core::mem::transmute(xref.deref()) };

            let ctx = ReaderContext::new(xref_reference, false);
            let tree = xref_reference
                .get_with(xref.trailer_data().pages_ref, &ctx)
                .ok_or(PageTreeError::Malformed)
                .and_then(|p| Pages::new(&p, &ctx, xref_reference, work_limit));
            let pages = match tree {
                Err(PageTreeError::Malformed) => {
                    Pages::new_brute_force(&ctx, xref_reference).ok_or(PageTreeError::Malformed)?
                }
                result => result?,
            };

            Ok(Self { pages, _xref: xref })
        }

        pub(crate) fn get(&self) -> &Pages<'_> {
            &self.pages
        }
    }
}

#[cfg(test)]
mod page_tree_tests {
    use super::{MAX_PAGE_TREE_ENTRIES, PageTreeError, Rotation, cached};
    use crate::object::{FromBytes, Name};
    use crate::{DecodeLimits, Pdf};
    use core::fmt::Write;

    // Real xref offsets keep repair from masking page-tree traversal failures.
    fn pdf_bytes(objects: &[String]) -> Vec<u8> {
        let mut data = String::from("%PDF-1.7\n");
        let mut offsets = vec![0];
        for (index, object) in objects.iter().enumerate() {
            offsets.push(data.len());
            writeln!(data, "{} 0 obj\n{object}\nendobj", index + 1).unwrap();
        }
        let xref = data.len();
        writeln!(data, "xref\n0 {}\n0000000000 65535 f ", offsets.len()).unwrap();
        for offset in offsets.iter().skip(1) {
            writeln!(data, "{offset:010} 00000 n ").unwrap();
        }
        writeln!(data, "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF", offsets.len()).unwrap();
        data.into_bytes()
    }

    fn cached_with_limit(objects: &[String], limit: usize) -> Option<cached::CachedPages> {
        let limits = DecodeLimits::default().with_max_page_tree_entries(limit);
        let (xref, _) = crate::xref::root_xref(pdf_bytes(objects).into(), b"", limits).unwrap();
        cached::CachedPages::new(cached::Arc::new(xref)).ok()
    }

    #[test]
    fn a_page_tree_past_the_default_limit_opens_when_the_caller_raises_it() {
        // The root and one entry for each kid. The repeated ones name the same page.
        let kids = "3 0 R ".repeat(MAX_PAGE_TREE_ENTRIES);
        let bytes = pdf_bytes(&[
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            format!("<< /Type /Pages /Kids [{kids}] /Count 1 >>"),
            "<< /Type /Page /MediaBox [0 0 40 40] >>".to_string(),
        ]);
        let open = |limits| Pdf::new_with_limits(bytes.clone(), limits);
        assert!(matches!(open(DecodeLimits::default()), Err(crate::LoadPdfError::Invalid)));
        let raised = DecodeLimits::default().with_max_page_tree_entries(MAX_PAGE_TREE_ENTRIES + 1);
        assert_eq!(open(raised).unwrap().pages().len(), 1);
    }

    #[test]
    fn cancellation_interrupts_initial_page_tree_construction() {
        use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        let armed = alloc::sync::Arc::new(AtomicBool::new(false));
        let polls = alloc::sync::Arc::new(AtomicUsize::new(0));
        let flag = armed.clone();
        let counter = polls.clone();
        let cancellation = crate::Cancellation::new(move || {
            flag.load(Ordering::Relaxed) && counter.fetch_add(1, Ordering::Relaxed) + 1 == 100
        });
        let control = crate::cancel::Control::new(&cancellation);
        let kids = (3..1003).map(|i| format!("{i} 0 R ")).collect::<String>();
        let mut objects = vec![
            String::from("<< /Type /Catalog /Pages 2 0 R >>"),
            format!("<< /Type /Pages /Kids [{kids}] /Count 1000 >>"),
        ];
        objects.extend((0..1000).map(|_| String::from("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 10 10] >>")));
        let (xref, _) = crate::xref::root_xref_controlled(pdf_bytes(&objects).into(), b"", DecodeLimits::default(), Some(control)).unwrap();
        armed.store(true, Ordering::Relaxed);
        assert!(matches!(
            cached::CachedPages::new(cached::Arc::new(xref)),
            Err(PageTreeError::Cancelled)
        ));
        assert_eq!(polls.load(Ordering::Relaxed), 100);
        assert_eq!(cached_with_limit(&objects, 100_000).unwrap().get().len(), 1000);
    }

    fn assert_deep_tree() {
        let depth = 1024;
        let font_id = depth + 3;
        let mut objects = vec!["<< /Type /Catalog /Pages 2 0 R >>".to_string()];
        for level in 0..depth {
            let attributes = if level == 0 {
                "/MediaBox [0 0 100 200] /CropBox [2 3 90 180] /Rotate 90 /Resources << /Font << /Old << /BaseFont /Helvetica >> >> /ExtGState << /G << /CA 0.5 >> >> >>".to_string()
            } else if level == depth / 2 {
                format!("/MediaBox [0 0 300 400] /Rotate 180 /Resources << /Font << /New {font_id} 0 R >> >>")
            } else {
                String::new()
            };
            objects.push(format!("<< /Type /Pages /Kids [{} 0 R] /Count 1 {attributes} >>", level + 3));
        }
        objects.push(format!("<< /Type /Page /Parent {} 0 R >>", depth + 1));
        objects.push("<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>".to_string());
        let limits = DecodeLimits::default().with_max_decoded_stream(31);
        let pdf = Pdf::new_with_limits(pdf_bytes(&objects), limits).unwrap();
        assert_eq!(pdf.pages().len(), 1);
        let page = &pdf.pages()[0];
        assert_eq!(page.raw().obj_id().unwrap().obj_number, depth + 2);
        let media = page.media_box();
        assert_eq!((media.x0, media.y0, media.x1, media.y1), (0.0, 0.0, 300.0, 400.0));
        let crop = page.crop_box();
        assert_eq!((crop.x0, crop.y0, crop.x1, crop.y1), (2.0, 3.0, 90.0, 180.0));
        assert!(matches!(page.rotation(), Rotation::Flipped));
        let old = Name::from_bytes(b"/Old").unwrap();
        let new = Name::from_bytes(b"/New").unwrap();
        let state = Name::from_bytes(b"/G").unwrap();
        assert!(page.resources().get_font(&old).is_none());
        assert!(page.resources().get_ext_g_state(&state).is_none());
        assert_eq!(page.resources().get_font(&new).unwrap().get::<Name<'_>>(b"BaseFont").unwrap().as_ref(), b"Courier");
        assert_eq!(page.ctx.decode_limits().max_decoded_stream(), 31);
    }

    #[test]
    fn deeply_nested_indirect_page_tree_preserves_inheritance() {
        assert_deep_tree();
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::Builder::new().stack_size(1 << 20).spawn(assert_deep_tree).unwrap().join().unwrap();
    }

    #[test]
    fn cycles_invalid_children_and_duplicates_keep_later_siblings_in_order() {
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R 4 0 R 3 0 R 7 0 R 5 0 R] /Count 4 /MediaBox [0 0 200 300] /Rotate 90 >>",
            "<< /Type /Pages /Kids [2 0 R 999 0 R null 5 0 R 6 0 R] /Rotate 180 >>",
            "<< /Type /Page /MediaBox [0 0 40 40] >>",
            "<< /Type /Page /MediaBox [0 0 50 50] >>",
            "<< /Type /Pages /Kids [3 0 R 8 0 R] /Rotate 270 >>",
            "<< /Type /Page /MediaBox [0 0 70 70] >>",
            "<< /Type /Page /MediaBox [0 0 80 80] >>",
        ]
        .map(str::to_string);
        let pages = cached_with_limit(&objects, MAX_PAGE_TREE_ENTRIES).unwrap();
        let ids: Vec<_> = pages.get().iter().map(|page| page.raw().obj_id().unwrap().obj_number).collect();
        assert_eq!(ids, [5, 8, 4, 7]);
        assert!(matches!(pages.get()[0].rotation(), Rotation::Flipped));
        assert!(matches!(pages.get()[1].rotation(), Rotation::FlippedHorizontal));
        assert!(matches!(pages.get()[2].rotation(), Rotation::Horizontal));
        assert!(matches!(pages.get()[3].rotation(), Rotation::Horizontal));
    }

    #[test]
    fn work_limit_counts_root_and_every_entry_and_never_repairs_partial_pages() {
        for kids in ["3 0 R 3 0 R", "999 0 R 3 0 R", "null 3 0 R", "7 << /Type /Page /MediaBox [0 0 40 40] /Contents [] >>"] {
            let objects = [
                "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
                format!("<< /Type /Pages /Kids [{kids}] /Count 1 >>"),
                // The fallback would find this page even after an exhausted walk.
                "<< /Type /Page /MediaBox [0 0 40 40] /Contents [] >>".to_string(),
            ];
            for limit in 0..=2 {
                assert!(cached_with_limit(&objects, limit).is_none(), "{kids}: limit {limit} must fail closed");
            }
            assert_eq!(cached_with_limit(&objects, 3).unwrap().get().len(), 1, "{kids}");
        }
    }

    #[test]
    fn malformed_root_keeps_existing_brute_force_repair() {
        let objects = ["<< /Type /Catalog /Pages 2 0 R >>", "<< /Type /Pages /Count 1 >>", "<< /Type /Page /MediaBox [0 0 40 40] /Contents [] >>"]
            .map(str::to_string);
        let repaired = cached_with_limit(&objects, 1).unwrap();
        assert_eq!(repaired.get().len(), 1);
        assert_eq!(repaired.get()[0].raw().obj_id().unwrap().obj_number, 3);
    }

    fn raw_crop_unit_page(unit: f64, crop: [f64; 4]) -> Vec<u8> {
        let bounds = crop.map(|n| n.to_string()).join(" ");
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [{bounds}] /CropBox [{bounds}] /UserUnit {unit} /Resources << >> /Contents [] >>"),
        ];
        pdf_bytes(&objects)
    }

    /// PdfCraft patch: a tiny crop box keeps a one-point floor after `/UserUnit`, not one raw unit.
    #[test]
    fn raw_crop_unit_floor_is_one_point_after_user_unit() {
        for (unit, width, height) in [(1.0, 1.0, 1.0), (4096.0, 512.0, 1024.0), (75000.0, 9375.0, 18750.0)] {
            let pdf = Pdf::new(raw_crop_unit_page(unit, [10.0, 20.0, 10.125, 20.25])).unwrap();
            let page = &pdf.pages()[0];
            assert_eq!(page.base_dimensions(), ((width / unit) as f32, (height / unit) as f32), "unit={unit}");
        }
        // In f32, the nearest reciprocal of 41 or 47 multiplies back to 0.99999994.
        for unit in [1.0, 41.0, 47.0] {
            let pdf = Pdf::new(raw_crop_unit_page(unit, [0.0, 0.0, 0.01, 0.01])).unwrap();
            let page = &pdf.pages()[0];
            let (width, height) = page.base_dimensions();
            assert!(width * page.user_unit() >= 1.0 && height * page.user_unit() >= 1.0, "unit={unit}");
            let (width, height) = page.render_dimensions();
            assert!((1.0..=1.000001).contains(&width) && (1.0..=1.000001).contains(&height), "unit={unit}: {width} by {height}");
        }
        // A nearly-zero crop box still falls back to US Letter (PdfCraft patch 44).
        for unit in [1.0, 4096.0, 75000.0] {
            for side in [0.0, 0.0001] {
                let pdf = Pdf::new(raw_crop_unit_page(unit, [0.0, 0.0, side, side])).unwrap();
                let page = &pdf.pages()[0];
                let expected = (super::LETTER.width() as f32, super::LETTER.height() as f32);
                assert_eq!(page.base_dimensions(), expected, "unit={unit}, side={side}");
                assert_eq!(page.render_dimensions(), (expected.0 * unit as f32, expected.1 * unit as f32));
            }
        }
    }
}

#[cfg(test)]
mod resources_scope_tests {
    use super::Resources;
    use crate::object::{Dict, FromBytes, Name};
    use crate::reader::ReaderContext;

    #[test]
    fn explicit_scope_replaces_all_categories_and_absence_inherits() {
        let enclosing = Dict::from_bytes(b"<< /Font << /F << /BaseFont /Helvetica >> >> /ExtGState << /G << /CA 0.5 >> >> >>").unwrap();
        let parent = Resources::new(enclosing, None, ReaderContext::dummy_ref());
        let font = Name::from_bytes(b"/F").unwrap();
        let state = Name::from_bytes(b"/G").unwrap();
        let inherited = Resources::from_scope(None, parent.clone());
        assert!(inherited.get_font(&font).is_some());
        assert!(inherited.get_ext_g_state(&state).is_some());

        for bytes in [b"<< >>".as_slice(), b"<< /ProcSet [/PDF] >>", b"<< /Font << /Other << /BaseFont /Courier >> >> >>"] {
            let own = Resources::from_scope(Some(Dict::from_bytes(bytes).unwrap()), parent.clone());
            assert!(own.get_font(&font).is_none(), "an explicit scope must not borrow a font");
            assert!(own.get_ext_g_state(&state).is_none(), "nor another missing resource category");
            assert!(own.parent().is_none());
        }
    }

    /// Craft patch (external streams): a stream in another file hides the parent's entry of the same
    /// name, as a stream in this file does. A dictionary with an `/F` entry is not such a stream.
    #[test]
    fn a_stream_in_another_file_hides_the_entry_of_the_parent() {
        let pdf = b"%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
            2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
            3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 40 40] \
            /Here << /XObject << /X 4 0 R >> /Pattern << /X 4 0 R >> >> \
            /Elsewhere << /XObject << /X 5 0 R >> /Pattern << /X 5 0 R >> >> \
            /Plain << /XObject << /X 6 0 R >> >> /Without << >> >> endobj\n\
            4 0 obj << /Length 1 >> stream\nq\nendstream endobj\n\
            5 0 obj << /F (art.bin) /Length 0 >> stream\n\nendstream endobj\n\
            6 0 obj << /F (art.bin) >> endobj\n\
            trailer << /Root 1 0 R >>\n%%EOF\n"
            .to_vec();
        let doc = crate::Pdf::new(pdf).expect("parses");
        let page = doc.pages().first().expect("one page");
        let name = Name::from_bytes(b"/X").unwrap();
        for (own, parent, found, external) in [
            ("Here", "Without", true, false),
            ("Elsewhere", "Without", false, true),
            ("Elsewhere", "Here", false, true),
            ("Here", "Elsewhere", true, false),
            ("Without", "Here", true, false),
            ("Without", "Elsewhere", false, true),
        ] {
            let scope = |key: &str| page.raw().get::<Dict<'_>>(key).expect("resources");
            let outer = Resources::new(scope(parent), None, &page.ctx);
            let inner = Resources::from_parent(scope(own), outer);
            assert_eq!(inner.get_x_object(&name).is_some(), found, "{own} in {parent}");
            assert_eq!(inner.get_pattern(&name).is_some(), found, "{own} in {parent}");
            assert_eq!(inner.external_x_object(&name).is_some(), external, "{own} in {parent}");
            assert_eq!(inner.external_pattern(&name).is_some(), external, "{own} in {parent}");
        }
        let plain = Resources::new(page.raw().get::<Dict<'_>>("Plain").expect("resources"), None, &page.ctx);
        assert!(plain.get_x_object(&name).is_none() && plain.external_x_object(&name).is_none());
    }
}

#[cfg(test)]
mod content_reader_tests {
    use crate::Pdf;

    /// A zlib stream of `data` in stored blocks, which expands by nothing.
    fn stored_zlib(data: &[u8]) -> Vec<u8> {
        let mut out = vec![0x78, 0x01];
        let mut chunks = data.chunks(0xffff).peekable();
        if chunks.peek().is_none() {
            out.extend_from_slice(&[1, 0, 0, 0xff, 0xff]);
        }
        while let Some(chunk) = chunks.next() {
            out.push(u8::from(chunks.peek().is_none()));
            let len = u16::try_from(chunk.len()).expect("a stored block holds at most 65535 bytes");
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&(!len).to_le_bytes());
            out.extend_from_slice(chunk);
        }
        out.extend_from_slice(&[0; 4]);
        out
    }

    /// A zlib stream of one literal byte and then `count` copies of a 258-byte match from it, in
    /// fixed Huffman codes: about 160 bytes of output for each byte of input.
    fn fixed_run_bomb(count: usize) -> Vec<u8> {
        struct Bits {
            out: Vec<u8>,
            buf: u8,
            len: u32,
        }
        impl Bits {
            /// Bits are sent least significant first.
            fn put(&mut self, value: u32, bits: u32) {
                for i in 0..bits {
                    self.buf |= (((value >> i) & 1) as u8) << self.len;
                    self.len += 1;
                    if self.len == 8 {
                        self.out.push(self.buf);
                        self.buf = 0;
                        self.len = 0;
                    }
                }
            }

            /// Huffman codes are sent most significant bit first.
            fn code(&mut self, code: u32, bits: u32) {
                for i in (0..bits).rev() {
                    self.put((code >> i) & 1, 1);
                }
            }
        }

        let mut bits = Bits {
            out: vec![0x78, 0x01],
            buf: 0,
            len: 0,
        };
        bits.put(1, 1); // The final block.
        bits.put(1, 2); // Fixed Huffman codes.
        bits.code(0x30 + u32::from(b'a'), 8); // The literal 'a'.
        for _ in 0..count {
            bits.code(0xc5, 8); // Length 258 (code 285), no extra bits.
            bits.code(0, 5); // Distance 1 (code 0), no extra bits.
        }
        bits.code(0, 7); // End of block (code 256).
        if bits.len > 0 {
            bits.out.push(bits.buf);
        }
        bits.out.extend_from_slice(&[0; 4]);
        bits.out
    }

    /// A one-page PDF whose content is `stream`, with the stream dictionary entries `dict`.
    fn page_pdf(stream: &[u8], dict: &str) -> Vec<u8> {
        let mut pdf = format!(
            "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 40 40] /Contents 4 0 R >> endobj\n4 0 obj << {dict} /Length {} >> stream\n",
            stream.len()
        )
        .into_bytes();
        pdf.extend_from_slice(stream);
        pdf.extend_from_slice(b"\nendstream endobj\ntrailer << /Root 1 0 R >>\n%%EOF\n");
        pdf
    }

    /// A one-page PDF with an array of content references to `streams`.
    fn page_pdf_array(streams: &[(&[u8], &str)], refs: &[usize]) -> Vec<u8> {
        let contents = refs
            .iter()
            .map(|index| format!("{} 0 R", 4 + index))
            .collect::<Vec<_>>()
            .join(" ");
        let mut pdf = format!(
            "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 40 40] /Contents [{contents}] >> endobj\n"
        )
        .into_bytes();
        for (index, (stream, dict)) in streams.iter().enumerate() {
            let object = 4 + index;
            pdf.extend_from_slice(
                format!("{object} 0 obj << {dict} /Length {} >> stream\n", stream.len())
                    .as_bytes(),
            );
            pdf.extend_from_slice(stream);
            pdf.extend_from_slice(b"\nendstream endobj\n");
        }
        pdf.extend_from_slice(b"trailer << /Root 1 0 R >>\n%%EOF\n");
        pdf
    }

    /// The content of the first page, read `piece` bytes at a time, with a budget of `cap`.
    fn read_content(pdf: Vec<u8>, cap: usize, piece: usize) -> (Vec<u8>, bool) {
        let doc = Pdf::new(pdf).expect("parses");
        let page = doc.pages().first().expect("one page");
        let mut content = page.content_reader_within(cap);
        let mut out = Vec::new();
        while content.read_into(&mut out, piece) > 0 {}

        (out, content.truncated())
    }

    #[test]
    fn plain_and_whole_pieces_keep_their_bytes() {
        let plain = b"q 1 0 0 1 0 0 cm Q\n";
        let whole = b"q 0 0 m Q\n";
        let encoded: String = whole.iter().map(|byte| format!("{byte:02x}")).collect::<String>() + ">";

        for piece in [1, 7, 4096, 65_536] {
            let (plain_out, plain_truncated) = read_content(page_pdf(plain, ""), 1 << 20, piece);
            assert_eq!(plain_out, plain, "plain piece {piece}");
            assert!(!plain_truncated, "plain piece {piece}");

            let (whole_out, whole_truncated) = read_content(
                page_pdf(encoded.as_bytes(), "/Filter /ASCIIHexDecode"),
                1 << 20,
                piece,
            );
            assert_eq!(whole_out, whole, "whole piece {piece}");
            assert!(!whole_truncated, "whole piece {piece}");
        }
    }

    #[test]
    fn repeated_content_reference_counts_compressed_bytes_once() {
        let data = vec![b'q'; 1 << 16];
        let pdf = page_pdf_array(&[(data.as_slice(), "")], &[0, 0]);
        let doc = Pdf::new(pdf).expect("parses");
        let page = doc.pages().first().expect("one page");
        let mut content = page.content_reader_within(1 << 20);
        let expected_budget = 64 * data.len();
        assert_eq!(content.budget, expected_budget);

        let mut out = Vec::new();
        while content.read_into(&mut out, 4096) > 0 {}
        let mut expected = data.clone();
        expected.push(b' ');
        expected.extend_from_slice(&data);
        expected.push(b' ');
        assert!(
            out == expected,
            "expected {} bytes, got {}",
            expected.len(),
            out.len()
        );
        assert!(!content.truncated());
    }

    #[test]
    fn whole_cap_still_counts_later_unique_streams() {
        let first = vec![b'q'; 1 << 20];
        let later = vec![b'Q'; 12_000];
        let hex = |data: &[u8]| {
            data.iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
                + ">"
        };
        let first_raw = hex(&first);
        let later_raw = hex(&later);
        let pdf = page_pdf_array(
            &[
                (first_raw.as_bytes(), "/Filter /ASCIIHexDecode"),
                (later_raw.as_bytes(), "/Filter /ASCIIHexDecode"),
            ],
            &[0, 1],
        );
        let cap = 1 << 20;
        let doc = Pdf::new(pdf).expect("parses");
        let page = doc.pages().first().expect("one page");
        let mut content = page.content_reader_within(cap);
        let expected_budget = 64 * (first_raw.len() + later_raw.len());
        assert!(expected_budget > cap);
        assert_eq!(content.budget, expected_budget);
        assert_eq!(content.materialized_len(), cap);
        assert_eq!(content.pieces.len(), 2, "only the first whole stream and separator are kept");

        let mut out = Vec::new();
        while content.read_into(&mut out, 65_536) > 0 {}
        let mut expected = first;
        expected.push(b' ');
        assert_eq!(out, expected);
        assert!(content.truncated(), "omitted streams must not look complete");
    }

    #[test]
    fn malformed_flate_and_failed_whole_streams_report_incomplete_content() {
        for (data, filter) in [
            (vec![0x78, 0x9c, 0x07], "/Filter /FlateDecode"),
            (vec![0x78, 0x9c, 0x01, 10, 0, 245, 255, b'q'], "/Filter /FlateDecode"),
            (b"not an image".to_vec(), "/Filter /DCTDecode"),
        ] {
            let (_, incomplete) = read_content(page_pdf(&data, filter), 4096, 7);
            assert!(incomplete, "failed {filter} must not look like complete content");
        }
    }

    #[test]
    fn empty_filtered_streams_add_no_content_and_are_complete() {
        let (out, incomplete) = read_content(page_pdf(b"", "/Filter /FlateDecode"), 4096, 7);
        assert!(out.is_empty());
        assert!(!incomplete, "an empty Flate stream is no content, not cut content");

        let first = stored_zlib(b"q");
        let last = stored_zlib(b"Q");
        let pdf = page_pdf_array(
            &[
                (first.as_slice(), "/Filter /FlateDecode"),
                (b"", "/Filter /FlateDecode"),
                (b"", "/Filter /FlateDecode /DecodeParms << /Predictor 12 /Columns 1 >>"),
                (last.as_slice(), "/Filter /FlateDecode"),
            ],
            &[0, 1, 2, 3],
        );
        for piece in [1, 7, 4096] {
            let (out, incomplete) = read_content(pdf.clone(), 4096, piece);
            assert_eq!(out, b"q   Q ", "piece {piece}");
            assert!(!incomplete, "piece {piece}");
        }

        // A `/Length` that promises bytes the file does not hold: the payload recovered between
        // `stream` and `endstream` is empty, but content is missing.
        let missing = b"%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 40 40] /Contents 4 0 R >> endobj\n4 0 obj << /Filter /FlateDecode /Length 40 >> stream\nendstream endobj\ntrailer << /Root 1 0 R >>\n%%EOF\n";
        let (out, incomplete) = read_content(missing.to_vec(), 4096, 7);
        assert!(out.is_empty());
        assert!(incomplete, "a payload recovered as empty is not a declared empty stream");

        let fractional = b"%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 40 40] /Contents 4 0 R >> endobj\n4 0 obj << /Filter /FlateDecode /Length 0.5 >> stream\nendstream endobj\ntrailer << /Root 1 0 R >>\n%%EOF\n";
        let (out, incomplete) = read_content(fractional.to_vec(), 4096, 7);
        assert!(out.is_empty());
        assert!(incomplete, "a fractional length is not a declared empty stream");
    }

    /// Craft patch (external streams, ISO 32000-2 §7.3.8.2): content that `/F` says is in another file is
    /// missing from the page, whatever its filters and the bytes between `stream` and `endstream`.
    #[test]
    fn content_in_another_file_is_incomplete() {
        for (data, dict) in [
            (&b""[..], "/F (page.bin)"),
            (b"", "/F (page.bin) /FFilter /FlateDecode"),
            (b"", "/F (page.bin) /Filter /FlateDecode"),
            (b"", "/F << /Type /Filespec /F (page.bin) >>"),
            (b"q Q", "/F (page.bin)"),
        ] {
            let (out, incomplete) = read_content(page_pdf(data, dict), 4096, 7);
            assert!(out.is_empty(), "{dict}");
            assert!(incomplete, "{dict}");
        }
        // A null entry is the same as none (§7.3.7).
        assert_eq!(read_content(page_pdf(b"q Q", "/F null"), 4096, 7), (b"q Q".to_vec(), false));
    }

    /// Craft patch (external streams): an `/F` entry that names a stream, which names the next one, is
    /// not followed, so a long chain takes no stack.
    #[test]
    fn a_chain_of_streams_in_other_files_is_not_followed() {
        let dicts: Vec<String> = (0..3000).map(|index| format!("/F {} 0 R", 5 + index)).collect();
        let streams: Vec<(&[u8], &str)> = dicts.iter().map(|dict| (&b"q"[..], dict.as_str())).collect();
        assert_eq!(read_content(page_pdf_array(&streams, &[0]), 4096, 7), (Vec::new(), true));
    }

    /// Craft patch (external streams): a dictionary without stream data ends the list, as any other
    /// item that is not a stream does, although it has an `/F` entry.
    #[test]
    fn a_file_specification_in_the_content_array_ends_the_list() {
        let pdf = String::from_utf8(page_pdf_array(&[(b"q", ""), (b"Q", "")], &[0, 2, 1])).expect("text");
        for after in ["", "streaming", "stream"] {
            let item = format!("6 0 obj << /Type /Filespec /F (page.bin) >> {after} endobj\ntrailer");
            let pdf = pdf.replace("trailer", &item);
            assert_eq!(read_content(pdf.into_bytes(), 4096, 7), (b"q ".to_vec(), false), "{after}");
        }
    }

    #[test]
    fn an_array_with_content_in_another_file_keeps_its_other_streams() {
        let streams: [(&[u8], &str); 3] = [(b"q", ""), (b"", "/F (page.bin)"), (b"Q", "")];
        for (refs, expected) in [(&[0, 1, 2][..], &b"q Q "[..]), (&[1, 0, 2], b"q Q "), (&[0, 2, 1], b"q Q "), (&[1], b"")] {
            let pdf = page_pdf_array(&streams, refs);
            assert_eq!(read_content(pdf.clone(), 4096, 7), (expected.to_vec(), true), "{refs:?}");
            let doc = Pdf::new(pdf).expect("parses");
            assert_eq!(doc.pages().first().expect("one page").page_stream(), Some(expected), "{refs:?}");
        }
        assert_eq!(read_content(page_pdf_array(&streams, &[0, 2]), 4096, 7), (b"q Q ".to_vec(), false));
    }

    /// Craft patch (cut content): a Flate stream that is decoded whole, for its predictor or for a
    /// filter before it, is complete only with its final block, as one that is decoded in pieces is.
    #[test]
    fn flate_content_decoded_whole_without_its_final_block_is_incomplete() {
        let predictor = "/Filter /FlateDecode /DecodeParms << /Predictor 15 /Columns 1 >>";
        let chain = "/Filter [/ASCIIHexDecode /FlateDecode]";
        let hex = |data: &[u8]| (data.iter().map(|byte| format!("{byte:02x}")).collect::<String>() + ">").into_bytes();
        let cut = |mut data: Vec<u8>| {
            data[2] &= !1; // The flag of the final block.
            data.truncate(data.len() - 4); // The checksum.
            data
        };
        // Each row of the predicted data is a tag and one byte.
        let (rows, plain) = (stored_zlib(b"\0q\0 \0Q"), stored_zlib(b"q Q"));
        for (data, dict, incomplete) in [
            (rows.clone(), predictor, false),
            (cut(rows.clone()), predictor, true),
            (hex(&plain), chain, false),
            (hex(&cut(plain)), chain, true),
            // The end marker of the later filter shows that nothing is missing.
            (cut(stored_zlib(b"712051>")), "/Filter [/FlateDecode /ASCIIHexDecode]", false),
        ] {
            assert_eq!(read_content(page_pdf(&data, dict), 4096, 7), (b"q Q".to_vec(), incomplete), "{dict}");
        }

        // More data than the check of the final block compares at a time.
        let long = [&b"q "[..], &b" ".repeat(200_000), b"Q"].concat();
        for (data, incomplete) in [(stored_zlib(&long), false), (stored_zlib(&long)[..150_000].to_vec(), true)] {
            let (out, truncated) = read_content(page_pdf(&hex(&data), chain), 1 << 20, 4096);
            assert!(long.starts_with(&out) && out.len() > 100_000);
            assert_eq!((out.len() < long.len(), truncated), (incomplete, incomplete));
        }

        // No data under a `/Length` of five bytes.
        let empty = String::from_utf8(page_pdf(b"", predictor)).expect("text").replace("/Length 0", "/Length 5");
        assert!(empty.contains("/Length 5"));
        assert_eq!(read_content(empty.into_bytes(), 4096, 7), (Vec::new(), true));

        // The document's limit cuts the rows, and the tags that the predictor drops hide it.
        let limits = crate::DecodeLimits::default().with_max_decoded_stream(4);
        let doc = Pdf::new_with_limits(page_pdf(&rows, predictor), limits).expect("parses");
        let mut content = doc.pages().first().expect("one page").content_reader();
        let mut out = Vec::new();
        while content.read_into(&mut out, 7) > 0 {}
        assert_eq!((out, content.truncated()), (b"q ".to_vec(), true));
    }

    #[test]
    fn zero_length_flate_with_payload_and_no_endstream_is_incomplete() {
        // Neither the declared boundary nor a later `endstream` can be verified, so parsing
        // must use the last-resort declared length despite the payload following it.
        let damaged = b"%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 40 40] /Contents 4 0 R >> endobj\n4 0 obj << /Filter /FlateDecode /Length 0 >> stream\npayload\nendobj\ntrailer << /Root 1 0 R >>\n%%EOF\n";
        let (out, incomplete) = read_content(damaged.to_vec(), 4096, 7);
        assert!(out.is_empty());
        assert!(incomplete, "an unverified zero-length stream must not look complete");
    }

    #[test]
    fn zero_length_flate_with_comment_payload_is_incomplete() {
        // Recovery can skip a comment to find `endstream`, but those bytes are data.
        let damaged = b"%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 40 40] /Contents 4 0 R >> endobj\n4 0 obj << /Filter /FlateDecode /Length 0 >> stream\n% payload\nendstream endobj\ntrailer << /Root 1 0 R >>\n%%EOF\n";
        let (out, incomplete) = read_content(damaged.to_vec(), 4096, 7);
        assert!(out.is_empty());
        assert!(incomplete, "comment bytes must not certify an empty stream");
    }

    #[test]
    fn whole_stream_reports_a_smaller_document_decode_limit() {
        // RunLength repeat packet: 128 decoded bytes, followed by EOD.
        let data = page_pdf(&[129, b'A', 128], "/Filter /RunLengthDecode");
        let limits = crate::DecodeLimits::default().with_max_decoded_stream(32);
        let doc = Pdf::new_with_limits(data, limits).expect("parses");
        let page = doc.pages().first().expect("one page");
        let mut content = page.content_reader();
        let mut out = Vec::new();
        while content.read_into(&mut out, 7) > 0 {}
        assert_eq!(out, vec![b'A'; 32]);
        assert!(content.truncated(), "the smaller document limit cut this stream");
    }

    #[test]
    fn a_nonfinal_flate_block_is_not_complete_at_input_eof() {
        let mut data = stored_zlib(b"q Q");
        // Stored zlib fixture starts with its two-byte header then the final-block flag.
        data[2] &= !1;
        // Drop the checksum so the next block is absent rather than malformed checksum bytes.
        data.truncate(data.len() - 4);
        let (out, incomplete) = read_content(page_pdf(&data, "/Filter /FlateDecode"), 4096, 2);
        assert_eq!(out, b"q Q");
        assert!(incomplete);
    }

    #[test]
    fn content_past_the_cap_is_read_to_the_end() {
        let content: Vec<u8> = b"q 1 0 0 1 0 0 cm Q\n".iter().copied().cycle().take(3 << 20).collect();
        let pdf = page_pdf(&stored_zlib(&content), "/Filter /FlateDecode");
        // The cap is far below the content, but stored data expands by nothing, so nothing is cut.
        for piece in [7, 4096, 1 << 16] {
            let (out, truncated) = read_content(pdf.clone(), 1 << 20, piece);
            assert_eq!(out.len(), content.len(), "piece {piece}");
            assert!(out == content, "piece {piece}: the bytes are the content's");
            assert!(!truncated, "piece {piece}");
        }
    }

    #[test]
    fn a_stream_that_expands_past_the_budget_is_cut_there() {
        let cap = 1 << 20;
        let bomb = fixed_run_bomb(400_000);
        let (out, truncated) = read_content(page_pdf(&bomb, "/Filter /FlateDecode"), cap, 1 << 16);

        assert!(truncated, "the expansion is past the budget");
        // The budget is 64 times the compressed stream, which is more than the cap here.
        assert_eq!(out.len(), 64 * bomb.len());
        assert!(out.iter().all(|&b| b == b'a'));
    }

    #[test]
    fn a_small_expansion_under_the_cap_is_not_cut() {
        let bomb = fixed_run_bomb(1000);
        let (out, truncated) = read_content(page_pdf(&bomb, "/Filter /FlateDecode"), 1 << 20, 4096);

        assert!(!truncated);
        assert_eq!(out.len(), 1 + 258 * 1000);
    }
}
