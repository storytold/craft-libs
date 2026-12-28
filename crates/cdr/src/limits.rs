//! What one read may take. The values are VectorCraft's own; wasm32 gets half the memory limits.

use crate::Error;

/// The most a read may take, checked before every allocation and descent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Bytes of the file. The RIFF stream inside a package is held to `member`, not to this.
    pub input: usize,
    /// Bytes inflated from compressed lists and package members, all of one file together. Members
    /// needed only for blends, live drop shadows and live extrusions count separately against
    /// `blend_bytes`.
    pub inflated: usize,
    /// Bytes of one package member.
    pub member: usize,
    /// Total bytes inflated from package members needed only for blends, live drop shadows and live
    /// extrusions. A lower `inflated` limit applies here too. A blend, shadow or extrusion past the
    /// limit is left out with a warning.
    pub blend_bytes: usize,
    /// Total bytes charged for sharing by redirected records other than lists. Each record is
    /// compared with earlier records that took their bytes from the same package member without
    /// sharing them. If it shares any byte with those records, its full length counts. Records
    /// past the limit are left out with a warning.
    pub shared_bytes: usize,
    /// Members of a package.
    pub members: usize,
    /// Nested lists below the file's own. Deeper content is left out with a warning.
    pub depth: usize,
    /// Chunks in the index, including nested chunks, plus style table entries and styles.
    /// In a `.cmx` file, this counts chunks, table entries and page instructions.
    /// The entries of the link table, which blends and text along a path need, are checked against
    /// what is left of the limit without taking from it. Past it no blend is read and the text is
    /// straight, with a warning.
    pub chunks: usize,
    /// Objects mapped (shapes, images, text, groups and guidelines).
    pub objects: usize,
    /// Points of all curves together, with those of each arrowhead that a line names counted once.
    /// They count in the order the shapes are read, so an arrowhead leaves less for the curves
    /// after it. Past them a curve or an arrowhead is left out, with the [`Warning::TooDeep`]
    /// warning. The objects and curve segments the reader measures to place linked groups are
    /// counted apart, up to the same number; past it a linked group's matrix is not applied, with a
    /// warning. So are the points of the paths text is set along, each path once; past them the text
    /// is straight, with a warning. The points of the paths blends follow have a count of their own
    /// too; past it a blend has no path, with a warning. The points of a bitmap's crop count toward
    /// the curves only when the crop is kept, and toward a count of their own when it is read; past
    /// either the bitmap shows whole, with a warning.
    ///
    /// [`Warning::TooDeep`]: crate::Warning::TooDeep
    pub coordinates: usize,
    /// Arguments of one `loda` record.
    pub arguments: usize,
    /// Dashes of all outlines together, an outline's counted again for every shape and every run
    /// of text that uses it.
    /// Past them a shape's or a run's outline is solid, with a warning.
    pub dashes: usize,
    /// Chunks walked inside clipped groups, all containers together, a group's counted again for
    /// every container that names it. Each search of an object's list for its `loda`, `flgs`,
    /// `trfd`, `txsm` and `bbox` runs once per read and counts every chunk it looks at. Past them a
    /// container's group is left out, with a warning. Blend metadata searches have a separate
    /// count up to the same limit.
    pub clipped_chunks: usize,
    /// Bytes of one bitmap's decoded pixels and transparency mask: 3 a pixel for RGB, indexed
    /// and L\*a\*b\*, 4 for CMYK, 1 for grayscale, 1 bit for 1-bit bitmaps, and 1 more for a mask.
    /// A bigger bitmap is left out, with the [`Warning::TooDeep`] warning.
    ///
    /// [`Warning::TooDeep`]: crate::Warning::TooDeep
    pub image_bytes: usize,
    /// Bytes of the decoded pixels and transparency masks of all bitmaps that bitmap objects show,
    /// counted as `image_bytes` counts them, each bitmap once however many objects show it. One
    /// that a fill has read by then counts toward `tile_bytes` alone. Past them a bitmap object is
    /// left out, with the [`Warning::TooDeep`] warning. The pictures of fills are counted apart, but
    /// may take no more than this either, so 0 decodes no picture at all.
    ///
    /// [`Warning::TooDeep`]: crate::Warning::TooDeep
    pub bitmap_bytes: usize,
    /// Bytes of the decoded pictures of all fills of tiles, counted as `image_bytes` counts them,
    /// each picture once however many shapes it fills. One that a bitmap object has read by then
    /// counts toward `bitmap_bytes` alone. A `bitmap_bytes` below this is the limit here too, so a
    /// read decodes at most twice `bitmap_bytes`. Past them a shape whose picture is not decoded
    /// yet reads without its fill, with the [`Warning::TooDeep`] warning.
    ///
    /// [`Warning::TooDeep`]: crate::Warning::TooDeep
    pub tile_bytes: usize,
    /// Stops of all fountain fills and graded transparencies together, a fill record's counted once
    /// however many shapes use it. Past them a shape whose record is not read yet reads without its
    /// fill, with the [`Warning::TooDeep`] warning, or without its transparency, with that warning
    /// and [`Warning::Lenses`].
    ///
    /// [`Warning::Lenses`]: crate::Warning::Lenses
    /// [`Warning::TooDeep`]: crate::Warning::TooDeep
    pub fountain_stops: usize,
    /// Paragraphs, characters and character styles of all text together, counted before they are
    /// read, a text's counted again for every container that names the clipped group holding it.
    /// From version 16, each JSON text counts one plus one for each KiB, and a text left out
    /// counts what was read of it.
    /// A record that is parsed again instead of reused is also charged its frames, from the second
    /// time on. Past them a text object is left out, with a warning.
    pub text: usize,
}

#[cfg(not(target_arch = "wasm32"))]
const MIB: usize = 1 << 20;

impl Default for Limits {
    #[cfg(not(target_arch = "wasm32"))]
    fn default() -> Self {
        Limits {
            input: 512 * MIB,
            inflated: 1024 * MIB,
            member: 512 * MIB,
            blend_bytes: 512 * MIB,
            shared_bytes: 512 * MIB,
            members: 4096,
            depth: 256,
            chunks: 2_000_000,
            objects: 1_000_000,
            coordinates: 16_000_000,
            arguments: 64,
            dashes: 16_000_000,
            clipped_chunks: 2_000_000,
            image_bytes: 320 * MIB,
            bitmap_bytes: 512 * MIB,
            tile_bytes: 320 * MIB,
            fountain_stops: 1_000_000,
            text: 4_000_000,
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn default() -> Self {
        Limits {
            input: 256 << 20,
            inflated: 512 << 20,
            member: 256 << 20,
            blend_bytes: 256 << 20,
            shared_bytes: 256 << 20,
            members: 4096,
            depth: 256,
            chunks: 2_000_000,
            objects: 1_000_000,
            coordinates: 16_000_000,
            arguments: 64,
            dashes: 8_000_000,
            clipped_chunks: 2_000_000,
            image_bytes: 160 << 20,
            bitmap_bytes: 256 << 20,
            tile_bytes: 160 << 20,
            fountain_stops: 500_000,
            text: 2_000_000,
        }
    }
}

/// The running counters of one read against its [`Limits`].
#[derive(Clone, Debug)]
pub(crate) struct Budget {
    pub(crate) limits: Limits,
    inflated: usize,
    chunks: usize,
    objects: usize,
    coordinates: usize,
    dashes: usize,
    clipped_chunks: usize,
    bitmap_bytes: usize,
    tile_bytes: usize,
    fountain_stops: usize,
    text: usize,
    measured: usize,
    /// The points of the paths text is set along, which `coordinates` doesn't count.
    text_paths: usize,
    /// The points of the bitmap crops read, kept or not.
    crops: usize,
    /// A request for coordinates was refused since [`Budget::coordinates_refused`] last asked.
    refused: bool,
}

impl Budget {
    pub(crate) fn new(limits: Limits) -> Self {
        Budget {
            limits,
            inflated: 0,
            chunks: 0,
            objects: 0,
            coordinates: 0,
            dashes: 0,
            clipped_chunks: 0,
            bitmap_bytes: 0,
            tile_bytes: 0,
            fountain_stops: 0,
            text: 0,
            measured: 0,
            text_paths: 0,
            crops: 0,
            refused: false,
        }
    }

    /// `n` more stops of fountain fills, or `false` past the limit (nothing is taken then).
    pub(crate) fn take_fountain_stops(&mut self, n: usize) -> bool {
        match self.fountain_stops.checked_add(n).filter(|&t| t <= self.limits.fountain_stops) {
            Some(t) => {
                self.fountain_stops = t;
                true
            }
            None => false,
        }
    }

    /// A bitmap object's bitmap that decodes to `bytes` bytes, or `false` when it is bigger than
    /// one bitmap may be or past the bytes the read's bitmap objects may take (nothing is taken
    /// then).
    pub(crate) fn take_bitmap(&mut self, bytes: usize) -> bool {
        if bytes > self.limits.image_bytes {
            return false;
        }
        match self.bitmap_bytes.checked_add(bytes).filter(|&t| t <= self.limits.bitmap_bytes) {
            Some(t) => {
                self.bitmap_bytes = t;
                true
            }
            None => false,
        }
    }

    /// [`Budget::take_bitmap`] for the picture of a fill of tiles, which takes from bytes of its
    /// own: as many as `tile_bytes`, and no more than `bitmap_bytes`.
    pub(crate) fn take_tile(&mut self, bytes: usize) -> bool {
        if bytes > self.limits.image_bytes {
            return false;
        }
        let most = self.limits.tile_bytes.min(self.limits.bitmap_bytes);
        match self.tile_bytes.checked_add(bytes).filter(|&t| t <= most) {
            Some(t) => {
                self.tile_bytes = t;
                true
            }
            None => false,
        }
    }

    /// Whether a request for coordinates was refused since the last call, which tells a shape
    /// left out at the limit from one whose bytes don't parse.
    pub(crate) fn coordinates_refused(&mut self) -> bool {
        std::mem::take(&mut self.refused)
    }

    /// Bytes an inflate may still produce.
    pub(crate) fn inflate_left(&self) -> usize {
        self.limits.inflated.saturating_sub(self.inflated)
    }

    pub(crate) fn take_inflated(&mut self, n: usize) -> Result<(), Error> {
        self.inflated = self.inflated.checked_add(n).filter(|&t| t <= self.limits.inflated).ok_or(Error::Limit("inflated size"))?;
        Ok(())
    }

    pub(crate) fn take_chunk(&mut self) -> Result<(), Error> {
        self.take_chunks(1)
    }

    /// `n` more chunks or table entries.
    pub(crate) fn take_chunks(&mut self, n: usize) -> Result<(), Error> {
        self.chunks = self.chunks.saturating_add(n);
        if self.chunks > self.limits.chunks { Err(Error::Limit("chunk count")) } else { Ok(()) }
    }

    /// One more object, or `false` when the drawing already holds as many as a read maps.
    pub(crate) fn take_object(&mut self) -> bool {
        if self.objects >= self.limits.objects {
            return false;
        }
        self.objects += 1;
        true
    }

    /// `n` more curve points, or `false` past the limit (nothing is taken then).
    pub(crate) fn take_coordinates(&mut self, n: usize) -> bool {
        match self.coordinates.checked_add(n).filter(|&t| t <= self.limits.coordinates) {
            Some(t) => {
                self.coordinates = t;
                true
            }
            None => {
                self.refused = true;
                false
            }
        }
    }

    /// Makes [`Budget::take_coordinates`] count the points of a path text is set along, until the
    /// next call makes it count the drawing's shapes again. The path's own object counts its points
    /// among those, so reading it for its text leaves the shapes as many as before.
    pub(crate) fn swap_text_paths(&mut self) {
        std::mem::swap(&mut self.coordinates, &mut self.text_paths);
    }

    /// Makes [`Budget::take_coordinates`] count the points of a bitmap's crop apart, until the next
    /// call makes it count the drawing's shapes again. A crop that is not kept takes none of theirs.
    pub(crate) fn swap_crops(&mut self) {
        std::mem::swap(&mut self.coordinates, &mut self.crops);
    }

    /// `n` more objects or curve segments measured to place linked groups, or `false` past the
    /// limit, which is the read's limit of curve points. One counts again for each linked group
    /// around it.
    pub(crate) fn take_measured(&mut self, n: usize) -> bool {
        self.measured = self.measured.saturating_add(n);
        self.measured <= self.limits.coordinates
    }

    /// Dashes the read may still take.
    pub(crate) fn dashes_left(&self) -> usize {
        self.limits.dashes.saturating_sub(self.dashes)
    }

    /// `n` more dashes, or `false` past the limit (nothing is taken then).
    pub(crate) fn take_dashes(&mut self, n: usize) -> bool {
        match self.dashes.checked_add(n).filter(|&t| t <= self.limits.dashes) {
            Some(t) => {
                self.dashes = t;
                true
            }
            None => false,
        }
    }

    /// Paragraphs, characters and character styles of text the read may still take.
    pub(crate) fn text_left(&self) -> usize {
        self.limits.text.saturating_sub(self.text)
    }

    /// `n` more paragraphs, characters or character styles of text, or `false` past the limit (nothing is
    /// taken then).
    pub(crate) fn take_text(&mut self, n: usize) -> bool {
        match self.text.checked_add(n).filter(|&t| t <= self.limits.text) {
            Some(t) => {
                self.text = t;
                true
            }
            None => false,
        }
    }

    /// One more chunk walked inside a clipped group, or `false` past the limit.
    pub(crate) fn take_clipped_chunk(&mut self) -> bool {
        if self.clipped_chunks >= self.limits.clipped_chunks {
            return false;
        }
        self.clipped_chunks += 1;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pictures_of_fills_together_stay_within_the_smaller_limit() {
        for (bitmap_bytes, tile_bytes) in [(6, 100), (100, 6)] {
            let mut b = Budget::new(Limits { bitmap_bytes, tile_bytes, ..Limits::default() });
            assert!(b.take_tile(4));
            assert!(!b.take_tile(3), "bitmap_bytes {bitmap_bytes}, tile_bytes {tile_bytes}");
            assert!(b.take_tile(2), "the refused picture took nothing");
            assert!(b.take_bitmap(bitmap_bytes), "the bytes of bitmap objects are their own");
        }
    }
}
