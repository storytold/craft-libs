use super::bands::convert_ab;
use super::tags::{F, TAG_IMAGE_SOURCE_DATA, TAG_PHOTOSHOP, TAG_XMP, TEXT_TAGS};
use super::{
    ChannelLayout, CmykA16, CmykA32F, CodecError, Cow, EncodeOptions, ExifDirs, GrayA8, GrayA16, GrayA32F, Image, Lab8, Lab16, LabA8, LabA16,
    PhotometricInterpretation, Plan, Rational, ResolutionUnit, SampleFormat, SampleType, Tag, TiffColorType, TiffCompression, TiffEncoder, TiffKind,
    TiffKindBig, TiffKindStandard, TiffValue, Type, colortype, io, tiff_exif,
};
use std::io::Cursor;

// ---------------------------------------------------------------------------
// Encoding
// ---------------------------------------------------------------------------

/// Bytes written with TIFF type UNDEFINED (7), as required for ICC.
struct Undefined<'a>(&'a [u8]);

impl TiffValue for Undefined<'_> {
    const BYTE_LEN: u8 = 1;
    const FIELD_TYPE: Type = Type::UNDEFINED;
    fn count(&self) -> usize {
        self.0.len()
    }
    fn data(&self) -> Cow<'_, [u8]> {
        Cow::Borrowed(self.0)
    }
}

// Colour types with 1..=MAX_EXTRA_SAMPLES trailing extra samples (spot channels, extra alpha).
// One generic type per (sample, photometric, bit depth, total sample count) instead of a
// hand-written type for every layout. `N` is the total sample count, not the extra count.
const fn extra_photo(v: u16) -> PhotometricInterpretation {
    match v {
        1 => PhotometricInterpretation::BlackIsZero,
        2 => PhotometricInterpretation::RGB,
        5 => PhotometricInterpretation::CMYK,
        8 => PhotometricInterpretation::CIELab,
        _ => PhotometricInterpretation::RGB,
    }
}

trait ExtraKind: Copy + TiffValue + 'static {
    const FORMAT: SampleFormat;
    fn predict(row: &[Self], out: &mut Vec<Self>, samples: usize);
}

impl ExtraKind for u8 {
    const FORMAT: SampleFormat = SampleFormat::Uint;
    fn predict(row: &[Self], out: &mut Vec<Self>, samples: usize) {
        let n = samples.min(row.len());
        out.extend_from_slice(&row[..n]);
        out.extend(row.iter().zip(&row[n..]).map(|(prev, current)| current.wrapping_sub(*prev)));
    }
}

impl ExtraKind for u16 {
    const FORMAT: SampleFormat = SampleFormat::Uint;
    fn predict(row: &[Self], out: &mut Vec<Self>, samples: usize) {
        let n = samples.min(row.len());
        out.extend_from_slice(&row[..n]);
        out.extend(row.iter().zip(&row[n..]).map(|(prev, current)| current.wrapping_sub(*prev)));
    }
}

impl ExtraKind for f32 {
    const FORMAT: SampleFormat = SampleFormat::IEEEFP;
    fn predict(row: &[Self], out: &mut Vec<Self>, _samples: usize) {
        out.extend_from_slice(row);
    }
}

pub(super) struct Extras<T, const PHOTO: u16, const BITS: u16, const N: usize>(pub(super) std::marker::PhantomData<T>);

impl<T, const PHOTO: u16, const BITS: u16, const N: usize> TiffColorType for Extras<T, PHOTO, BITS, N>
where
    T: ExtraKind,
{
    type Inner = T;
    const TIFF_VALUE: PhotometricInterpretation = extra_photo(PHOTO);
    const BITS_PER_SAMPLE: &'static [u16] = &[BITS; N];
    const SAMPLE_FORMAT: &'static [SampleFormat] = &[T::FORMAT; N];
    fn horizontal_predict(row: &[Self::Inner], result: &mut Vec<Self::Inner>) {
        T::predict(row, result, N);
    }
}

macro_rules! write_extras {
    ($n:expr, $enc:expr, $w:expr, $h:expr, $data:expr, $tags:expr, $sample:ty, $photo:literal, $bits:literal, $base:literal) => {
        match $n {
            1 => write_one::<Extras<$sample, $photo, $bits, { $base + 1 }>, K>($enc, $w, $h, $data, $tags),
            2 => write_one::<Extras<$sample, $photo, $bits, { $base + 2 }>, K>($enc, $w, $h, $data, $tags),
            3 => write_one::<Extras<$sample, $photo, $bits, { $base + 3 }>, K>($enc, $w, $h, $data, $tags),
            4 => write_one::<Extras<$sample, $photo, $bits, { $base + 4 }>, K>($enc, $w, $h, $data, $tags),
            5 => write_one::<Extras<$sample, $photo, $bits, { $base + 5 }>, K>($enc, $w, $h, $data, $tags),
            6 => write_one::<Extras<$sample, $photo, $bits, { $base + 6 }>, K>($enc, $w, $h, $data, $tags),
            7 => write_one::<Extras<$sample, $photo, $bits, { $base + 7 }>, K>($enc, $w, $h, $data, $tags),
            8 => write_one::<Extras<$sample, $photo, $bits, { $base + 8 }>, K>($enc, $w, $h, $data, $tags),
            9 => write_one::<Extras<$sample, $photo, $bits, { $base + 9 }>, K>($enc, $w, $h, $data, $tags),
            10 => write_one::<Extras<$sample, $photo, $bits, { $base + 10 }>, K>($enc, $w, $h, $data, $tags),
            11 => write_one::<Extras<$sample, $photo, $bits, { $base + 11 }>, K>($enc, $w, $h, $data, $tags),
            12 => write_one::<Extras<$sample, $photo, $bits, { $base + 12 }>, K>($enc, $w, $h, $data, $tags),
            13 => write_one::<Extras<$sample, $photo, $bits, { $base + 13 }>, K>($enc, $w, $h, $data, $tags),
            14 => write_one::<Extras<$sample, $photo, $bits, { $base + 14 }>, K>($enc, $w, $h, $data, $tags),
            15 => write_one::<Extras<$sample, $photo, $bits, { $base + 15 }>, K>($enc, $w, $h, $data, $tags),
            16 => write_one::<Extras<$sample, $photo, $bits, { $base + 16 }>, K>($enc, $w, $h, $data, $tags),
            other => Err(io::Error::new(io::ErrorKind::InvalidInput, format!("unsupported extra samples ({other})")).into()),
        }
    };
}

/// An empty buffer with room for `len` elements, allocated fallibly: a save too large for memory
/// is an error, not an abort.
pub(super) fn try_with_capacity<T>(len: usize) -> io::Result<Vec<T>> {
    let mut v = Vec::new();
    v.try_reserve_exact(len)
        .map_err(|_| io::Error::new(io::ErrorKind::OutOfMemory, format!("cannot allocate {len} samples for the extra samples")))?;
    Ok(v)
}

/// Interleave wide samples directly, avoiding a full interleaved byte buffer.
fn interleave_wide<T, const N: usize>(img: &Image, read: impl Fn([u8; N]) -> T) -> io::Result<Vec<T>> {
    let invalid = |message| io::Error::new(io::ErrorKind::InvalidInput, message);
    let (w, h) = img.dimensions();
    let n = (w as usize).checked_mul(h as usize).ok_or_else(|| invalid("image size overflows"))?;
    let sb = img.sample_type().bytes();
    if N != sb || std::mem::size_of::<T>() != sb {
        return Err(invalid("sample width does not match TIFF storage"));
    }
    let ch = img.layout().channels();
    let extras = &img.meta.extra_samples;
    let total = ch.checked_add(extras.len()).ok_or_else(|| invalid("too many samples"))?;
    let len = n.checked_mul(total).ok_or_else(|| invalid("image size overflows"))?;
    let mut out = try_with_capacity::<T>(len)?;
    let base = img.data();
    let base_px = ch.saturating_mul(sb);
    for i in 0..n {
        let src = i.saturating_mul(base_px);
        let Some(pixel) = base.get(src..src.saturating_add(base_px)) else {
            return Err(invalid("image buffer is shorter than its dimensions"));
        };
        out.extend(pixel.as_chunks::<N>().0.iter().copied().map(&read));
        for (k, e) in extras.iter().enumerate() {
            let at = i.saturating_mul(sb);
            let Some(bytes) = e.data.get(at..at.saturating_add(sb)).and_then(|b| b.try_into().ok()) else {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("extra sample {k} is shorter than the image")));
            };
            out.push(read(bytes));
        }
    }
    Ok(out)
}

/// Interleaves colour (and alpha) samples with [`Metadata::extra_samples`].
fn interleave_extras(img: &Image) -> Result<Vec<u8>, String> {
    let (w, h) = img.dimensions();
    let n = (w as usize).checked_mul(h as usize).ok_or_else(|| "image size overflows".to_string())?;
    let sb = img.sample_type().bytes();
    let ch = img.layout().channels();
    let extras = &img.meta.extra_samples;
    let total = ch.checked_add(extras.len()).ok_or_else(|| "too many samples".to_string())?;
    let px = total.checked_mul(sb).ok_or_else(|| "sample size overflows".to_string())?;
    let len = n.checked_mul(px).ok_or_else(|| "image size overflows".to_string())?;
    let mut out = try_with_capacity::<u8>(len).map_err(|e| e.to_string())?;
    out.resize(len, 0);
    let base = img.data();
    let base_px = ch.saturating_mul(sb);
    for i in 0..n {
        let src = i.saturating_mul(base_px);
        let dst = i.saturating_mul(px);
        let Some(s) = base.get(src..src.saturating_add(base_px)) else {
            return Err("image buffer is shorter than its dimensions".into());
        };
        let Some(d) = out.get_mut(dst..dst.saturating_add(base_px)) else {
            return Err("extra-sample buffer is short".into());
        };
        d.copy_from_slice(s);
        for (k, e) in extras.iter().enumerate() {
            let es = i.saturating_mul(sb);
            let ed = dst.saturating_add(base_px).saturating_add(k.saturating_mul(sb));
            let Some(s) = e.data.get(es..es.saturating_add(sb)) else {
                return Err(format!("extra sample {k} is shorter than the image"));
            };
            let Some(d) = out.get_mut(ed..ed.saturating_add(sb)) else {
                return Err("extra-sample buffer is short".into());
            };
            d.copy_from_slice(s);
        }
    }
    Ok(out)
}

/// Write colour, alpha, and extra samples in the TIFF's sample type.
fn write_with_extras<K: TiffKind>(enc: &mut TiffEncoder<&mut Cursor<Vec<u8>>, K>, img: &Image, tags: &TagSet<'_>) -> tiff::TiffResult<()> {
    use ChannelLayout as L;
    use SampleType as S;
    let invalid_input = |e| io::Error::new(io::ErrorKind::InvalidInput, e);
    let (w, h) = img.dimensions();
    let n = img.meta.extra_samples.len();
    if img.layout().is_lab() {
        let file = lab_file(img);
        let bytes = || interleave_extras(&file).map_err(invalid_input);
        return match (file.layout(), file.sample_type()) {
            (L::Lab, S::U8) => write_extras!(n, enc, w, h, &bytes()?, tags, u8, 8, 8, 3),
            (L::Lab, _) => {
                let v = interleave_wide::<_, 2>(&file, u16::from_ne_bytes)?;
                write_extras!(n, enc, w, h, &v, tags, u16, 8, 16, 3)
            }
            (_, S::U8) => write_extras!(n, enc, w, h, &bytes()?, tags, u8, 8, 8, 4),
            _ => {
                let v = interleave_wide::<_, 2>(&file, u16::from_ne_bytes)?;
                write_extras!(n, enc, w, h, &v, tags, u16, 8, 16, 4)
            }
        };
    }
    let bytes = || interleave_extras(img).map_err(invalid_input);
    match (img.layout(), img.sample_type()) {
        (L::Gray, S::U8) => write_extras!(n, enc, w, h, &bytes()?, tags, u8, 1, 8, 1),
        (L::Gray, S::U16) => {
            let v = interleave_wide::<_, 2>(img, u16::from_ne_bytes)?;
            write_extras!(n, enc, w, h, &v, tags, u16, 1, 16, 1)
        }
        (L::Gray, S::F32) => {
            let v = interleave_wide::<_, 4>(img, f32::from_ne_bytes)?;
            write_extras!(n, enc, w, h, &v, tags, f32, 1, 32, 1)
        }
        (L::GrayA, S::U8) => write_extras!(n, enc, w, h, &bytes()?, tags, u8, 1, 8, 2),
        (L::GrayA, S::U16) => {
            let v = interleave_wide::<_, 2>(img, u16::from_ne_bytes)?;
            write_extras!(n, enc, w, h, &v, tags, u16, 1, 16, 2)
        }
        (L::GrayA, S::F32) => {
            let v = interleave_wide::<_, 4>(img, f32::from_ne_bytes)?;
            write_extras!(n, enc, w, h, &v, tags, f32, 1, 32, 2)
        }
        (L::Rgb, S::U8) => write_extras!(n, enc, w, h, &bytes()?, tags, u8, 2, 8, 3),
        (L::Rgb, S::U16) => {
            let v = interleave_wide::<_, 2>(img, u16::from_ne_bytes)?;
            write_extras!(n, enc, w, h, &v, tags, u16, 2, 16, 3)
        }
        (L::Rgb, S::F32) => {
            let v = interleave_wide::<_, 4>(img, f32::from_ne_bytes)?;
            write_extras!(n, enc, w, h, &v, tags, f32, 2, 32, 3)
        }
        (L::Rgba, S::U8) => write_extras!(n, enc, w, h, &bytes()?, tags, u8, 2, 8, 4),
        (L::Rgba, S::U16) => {
            let v = interleave_wide::<_, 2>(img, u16::from_ne_bytes)?;
            write_extras!(n, enc, w, h, &v, tags, u16, 2, 16, 4)
        }
        (L::Rgba, S::F32) => {
            let v = interleave_wide::<_, 4>(img, f32::from_ne_bytes)?;
            write_extras!(n, enc, w, h, &v, tags, f32, 2, 32, 4)
        }
        (L::Cmyk, S::U8) => write_extras!(n, enc, w, h, &bytes()?, tags, u8, 5, 8, 4),
        (L::Cmyk, S::U16) => {
            let v = interleave_wide::<_, 2>(img, u16::from_ne_bytes)?;
            write_extras!(n, enc, w, h, &v, tags, u16, 5, 16, 4)
        }
        (L::Cmyk, S::F32) => {
            let v = interleave_wide::<_, 4>(img, f32::from_ne_bytes)?;
            write_extras!(n, enc, w, h, &v, tags, f32, 5, 32, 4)
        }
        (L::CmykA, S::U8) => write_extras!(n, enc, w, h, &bytes()?, tags, u8, 5, 8, 5),
        (L::CmykA, S::U16) => {
            let v = interleave_wide::<_, 2>(img, u16::from_ne_bytes)?;
            write_extras!(n, enc, w, h, &v, tags, u16, 5, 16, 5)
        }
        (L::CmykA, S::F32) => {
            let v = interleave_wide::<_, 4>(img, f32::from_ne_bytes)?;
            write_extras!(n, enc, w, h, &v, tags, f32, 5, 32, 5)
        }
        _ => Err(io::Error::new(io::ErrorKind::InvalidInput, format!("unsupported extra samples ({n})")).into()),
    }
}

struct TagSet<'a> {
    icc: Option<&'a [u8]>,
    /// The EXIF block's directories and IFD0 tags, written as the TIFF's own.
    exif: Option<ExifDirs>,
    xmp: Option<&'a [u8]>,
    dpi: Option<(f32, f32)>,
    text: Vec<(Tag, &'a str)>,
    /// ExtraSamples tag, including the unassociated-alpha marker when the image has alpha.
    extra_samples: &'a [u16],
    photoshop_resources: Option<&'a [u8]>,
    photoshop_layers: Option<&'a [u8]>,
    /// An image pyramid level: written with `NewSubfileType` 1 (reduced resolution).
    reduced: bool,
}

/// TIFF `NewSubfileType` (254).
const TAG_NEW_SUBFILE_TYPE: u16 = 254;

/// Writes one image directory. (The `tiff` encoder only compresses through `write_data`, which
/// takes every sample at once.)
fn write_one<C, K>(enc: &mut TiffEncoder<&mut Cursor<Vec<u8>>, K>, w: u32, h: u32, data: &[C::Inner], tags: &TagSet<'_>) -> tiff::TiffResult<()>
where
    C: TiffColorType,
    [C::Inner]: TiffValue,
    K: TiffKind,
{
    // The Exif and GPS directories go before the image, outside its chain; IFD0 points to them.
    let mut sub = |e: &ExifDirs, fields: &[tiff_exif::Field]| (!fields.is_empty()).then(|| tiff_exif::write_directory(enc, fields, e.le)).transpose();
    let exif_at = match &tags.exif {
        Some(e) => sub(e, &e.exif)?,
        None => None,
    };
    let gps_at = match &tags.exif {
        Some(e) => sub(e, &e.gps)?,
        None => None,
    };
    let mut im = enc.new_image::<C>(w, h)?;
    if let Some((x, y)) = tags.dpi {
        im.resolution_unit(ResolutionUnit::Inch);
        im.x_resolution(Rational { n: (x * 1000.0).round() as u32, d: 1000 });
        im.y_resolution(Rational { n: (y * 1000.0).round() as u32, d: 1000 });
    }
    let d = im.encoder();
    if tags.reduced {
        d.write_tag(Tag::Unknown(TAG_NEW_SUBFILE_TYPE), 1u32)?;
    }
    if !tags.extra_samples.is_empty() {
        d.write_tag(Tag::ExtraSamples, tags.extra_samples)?;
    }
    if let Some(icc) = tags.icc {
        d.write_tag(Tag::IccProfile, Undefined(icc))?;
    }
    if let Some(xmp) = tags.xmp {
        d.write_tag(Tag::Unknown(TAG_XMP), xmp)?;
    }
    for (tag, s) in &tags.text {
        d.write_tag(*tag, *s)?;
    }
    if let Some(e) = &tags.exif {
        // The EXIF block's descriptive IFD0 tags, unless the text metadata already wrote them.
        let ifd0: Vec<tiff_exif::Field> = e.ifd0.iter().filter(|f| !tags.text.iter().any(|(t, _)| t.to_u16() == f.tag)).cloned().collect();
        tiff_exif::write_fields(d, &ifd0, e.le)?;
    }
    if let Some(at) = exif_at {
        d.write_tag(Tag::Unknown(tiff_exif::TAG_EXIF_IFD), at)?;
    }
    if let Some(at) = gps_at {
        d.write_tag(Tag::Unknown(tiff_exif::TAG_GPS_IFD), at)?;
    }
    if let Some(r) = tags.photoshop_resources {
        d.write_tag(Tag::Unknown(TAG_PHOTOSHOP), r)?;
    }
    if let Some(l) = tags.photoshop_layers {
        d.write_tag(Tag::Unknown(TAG_IMAGE_SOURCE_DATA), Undefined(l))?;
    }
    im.write_data(data)
}

/// A Lab image as CIELab stores it: a* and b* signed, 8 or 16 bits (CIELab has no float form:
/// 32-bit Lab is written with 16 bits). Extra samples follow the new sample type.
fn lab_file(img: &Image) -> Image {
    let sample = if img.sample_type() == SampleType::U8 { SampleType::U8 } else { SampleType::U16 };
    // `convert` brings the extra samples to the new sample type with the image.
    let mut file = img.convert(img.layout(), sample);
    let channels = file.layout().channels();
    convert_ab(file.data_mut(), channels, sample, true, true);
    file
}

/// `bytes` as native-endian samples of `T`, borrowed when the buffer is aligned for `T` and copied
/// through `copy` when it is not. The `tiff` writer writes samples in the native byte order and
/// declares it in the file header, so the borrowed samples give the same bytes as the copy and no
/// whole-frame copy is needed on the aligned path.
fn cast_or_copy<T: bytemuck::Pod>(bytes: &[u8], copy: impl FnOnce() -> Vec<T>) -> Cow<'_, [T]> {
    match bytemuck::try_cast_slice(bytes) {
        Ok(samples) => Cow::Borrowed(samples),
        Err(_) => Cow::Owned(copy()),
    }
}

/// The `u16` samples of `img`: borrowed when its buffer is aligned, copied otherwise.
fn u16_samples(img: &Image) -> Cow<'_, [u16]> {
    let copy = || img.to_u16_samples().unwrap_or_default();
    if img.sample_type() == SampleType::U16 { cast_or_copy(img.data(), copy) } else { Cow::Owned(copy()) }
}

/// The `f32` samples of `img`: borrowed when its buffer is aligned, copied otherwise.
fn f32_samples(img: &Image) -> Cow<'_, [f32]> {
    let copy = || img.to_f32_samples().unwrap_or_default();
    if img.sample_type() == SampleType::F32 { cast_or_copy(img.data(), copy) } else { Cow::Owned(copy()) }
}

/// Writes the image with the colour type matching its layout and sample type.
fn write_image<K: TiffKind>(enc: &mut TiffEncoder<&mut Cursor<Vec<u8>>, K>, img: &Image, tags: &TagSet<'_>) -> tiff::TiffResult<()> {
    use ChannelLayout as L;
    use SampleType as S;
    if !img.meta.extra_samples.is_empty() {
        return write_with_extras::<K>(enc, img, tags);
    }
    let (w, h) = img.dimensions();
    let u16s = || u16_samples(img);
    let f32s = || f32_samples(img);
    let d8 = img.data();
    match (img.layout(), img.sample_type()) {
        (L::Gray, S::U8) => write_one::<colortype::Gray8, K>(enc, w, h, d8, tags),
        (L::Gray, S::U16) => write_one::<colortype::Gray16, K>(enc, w, h, &u16s(), tags),
        (L::Gray, S::F32) => write_one::<colortype::Gray32Float, K>(enc, w, h, &f32s(), tags),
        (L::GrayA, S::U8) => write_one::<GrayA8, K>(enc, w, h, d8, tags),
        (L::GrayA, S::U16) => write_one::<GrayA16, K>(enc, w, h, &u16s(), tags),
        (L::GrayA, S::F32) => write_one::<GrayA32F, K>(enc, w, h, &f32s(), tags),
        (L::Rgb, S::U8) => write_one::<colortype::RGB8, K>(enc, w, h, d8, tags),
        (L::Rgb, S::U16) => write_one::<colortype::RGB16, K>(enc, w, h, &u16s(), tags),
        (L::Rgb, S::F32) => write_one::<colortype::RGB32Float, K>(enc, w, h, &f32s(), tags),
        (L::Rgba, S::U8) => write_one::<colortype::RGBA8, K>(enc, w, h, d8, tags),
        (L::Rgba, S::U16) => write_one::<colortype::RGBA16, K>(enc, w, h, &u16s(), tags),
        (L::Rgba, S::F32) => write_one::<colortype::RGBA32Float, K>(enc, w, h, &f32s(), tags),
        (L::Cmyk, S::U8) => write_one::<colortype::CMYK8, K>(enc, w, h, d8, tags),
        (L::Cmyk, S::U16) => write_one::<colortype::CMYK16, K>(enc, w, h, &u16s(), tags),
        (L::Cmyk, S::F32) => write_one::<colortype::CMYK32Float, K>(enc, w, h, &f32s(), tags),
        (L::CmykA, S::U8) => write_one::<colortype::CMYKA8, K>(enc, w, h, d8, tags),
        (L::CmykA, S::U16) => write_one::<CmykA16, K>(enc, w, h, &u16s(), tags),
        (L::CmykA, S::F32) => write_one::<CmykA32F, K>(enc, w, h, &f32s(), tags),
        (L::Lab | L::LabA, _) => {
            let file = lab_file(img);
            let u16s = || u16_samples(&file);
            match (file.layout(), file.sample_type()) {
                (L::Lab, S::U8) => write_one::<Lab8, K>(enc, w, h, file.data(), tags),
                (L::Lab, _) => write_one::<Lab16, K>(enc, w, h, &u16s(), tags),
                (_, S::U8) => write_one::<LabA8, K>(enc, w, h, file.data(), tags),
                _ => write_one::<LabA16, K>(enc, w, h, &u16s(), tags),
            }
        }
        (l, s) => Err(io::Error::new(io::ErrorKind::InvalidInput, format!("unsupported {l:?} {s:?}")).into()),
    }
}

/// Writes the image pyramid after the full image: each level half the size of the one before
/// (rounded up), colour and alpha only, until the longer side is at most
/// [`crate::TIFF_PYRAMID_MIN`]. An image already that small gets no levels.
fn write_pyramid<K: TiffKind>(enc: &mut TiffEncoder<&mut Cursor<Vec<u8>>, K>, img: &Image, tags: &TagSet<'_>) -> tiff::TiffResult<()> {
    let mut level: Option<Image> = None;
    loop {
        let prev = level.as_ref().unwrap_or(img);
        let (w, h) = prev.dimensions();
        if w.max(h) <= crate::TIFF_PYRAMID_MIN {
            return Ok(());
        }
        let next = half_size(prev).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e.to_string()))?;
        write_image::<K>(enc, &next, tags)?;
        level = Some(next);
    }
}

/// `img` at half its size, rounded up, by averaging each 2×2 block (an odd last row or column
/// averages what it has). Colour is weighted by alpha, so transparent pixels don't darken
/// the edges of what they surround. Extra samples are not carried over. Rows are worked in
/// parallel on native targets.
pub(super) fn half_size(img: &Image) -> Result<Image, CodecError> {
    let (w, h) = img.dimensions();
    let (nw, nh) = (w.div_ceil(2).max(1), h.div_ceil(2).max(1));
    let layout = img.layout();
    let sample = img.sample_type();
    let ch = layout.channels();
    let bps = sample.bytes();
    let src_row = (w as usize).checked_mul(ch).and_then(|n| n.checked_mul(bps)).ok_or_else(|| CodecError::encode(F, "image row size overflows"))?;
    let out_row =
        (nw as usize).checked_mul(ch).and_then(|n| n.checked_mul(bps)).ok_or_else(|| CodecError::encode(F, "pyramid row size overflows"))?;
    let len = out_row.checked_mul(nh as usize).ok_or_else(|| CodecError::encode(F, "pyramid level size overflows"))?;
    if img.data().len() < src_row.saturating_mul(h as usize) {
        return Err(CodecError::encode(F, "image buffer is shorter than its dimensions"));
    }
    let mut out = super::bands::zeroed(len)?;
    let level = Level { data: img.data(), w: w as usize, h: h as usize, ch, sample, src_row, alpha: layout.has_alpha() };
    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;
        out.par_chunks_mut(out_row.max(1)).enumerate().for_each(|(y, row)| level.row(y, row));
    }
    #[cfg(target_arch = "wasm32")]
    out.chunks_mut(out_row.max(1)).enumerate().for_each(|(y, row)| level.row(y, row));
    let mut img2 = Image::from_raw(nw, nh, layout, sample, out)?;
    img2.icc = img.icc.clone();
    Ok(img2)
}

/// The source of one [`half_size`] level.
struct Level<'a> {
    data: &'a [u8],
    w: usize,
    h: usize,
    ch: usize,
    sample: SampleType,
    src_row: usize,
    /// The last channel is alpha.
    alpha: bool,
}

impl Level<'_> {
    /// Source row `y` as numbers (empty past the bottom).
    fn samples(&self, y: usize) -> Vec<f64> {
        let Some(row) = (y < self.h).then(|| self.data.get(y * self.src_row..(y + 1) * self.src_row)).flatten() else { return Vec::new() };
        match self.sample {
            SampleType::U8 => row.iter().map(|&v| f64::from(v)).collect(),
            SampleType::U16 => row.as_chunks::<2>().0.iter().map(|b| f64::from(u16::from_ne_bytes(*b))).collect(),
            SampleType::F32 => row.as_chunks::<4>().0.iter().map(|b| f64::from(f32::from_ne_bytes(*b))).collect(),
            SampleType::F16 => row.as_chunks::<2>().0.iter().map(|b| f64::from(half::f16::from_bits(u16::from_ne_bytes(*b)).to_f32())).collect(),
        }
    }

    /// Writes output row `y` into `out`.
    fn row(&self, y: usize, out: &mut [u8]) {
        let rows = [self.samples(y * 2), self.samples(y * 2 + 1)];
        let ch = self.ch;
        let bps = self.sample.bytes();
        let mut sums = vec![0f64; ch];
        for (x, px) in out.chunks_exact_mut(ch * bps).enumerate() {
            sums.iter_mut().for_each(|s| *s = 0.0);
            let (mut n, mut weight) = (0f64, 0f64);
            for row in rows.iter().filter(|r| !r.is_empty()) {
                for sx in [x * 2, x * 2 + 1].into_iter().filter(|&sx| sx < self.w) {
                    let Some(p) = row.get(sx * ch..(sx + 1) * ch) else { continue };
                    let a = if self.alpha { p.last().copied().unwrap_or(1.0) } else { 1.0 };
                    for (c, (sum, v)) in sums.iter_mut().zip(p).enumerate() {
                        *sum += if self.alpha && c + 1 == ch { *v } else { v * a };
                    }
                    n += 1.0;
                    weight += a;
                }
            }
            for (c, (sum, dst)) in sums.iter().zip(px.chunks_exact_mut(bps)).enumerate() {
                let v = if self.alpha && c + 1 == ch {
                    sum / n.max(1.0)
                } else if weight > 0.0 {
                    sum / weight
                } else {
                    0.0
                };
                match self.sample {
                    SampleType::U8 => dst.copy_from_slice(&[v.round().clamp(0.0, 255.0) as u8]),
                    SampleType::U16 => dst.copy_from_slice(&(v.round().clamp(0.0, 65535.0) as u16).to_ne_bytes()),
                    SampleType::F32 => dst.copy_from_slice(&(v as f32).to_ne_bytes()),
                    SampleType::F16 => dst.copy_from_slice(&half::f16::from_f32(v as f32).to_bits().to_ne_bytes()),
                }
            }
        }
    }
}

/// Classic TIFF offsets are 32-bit: a file that may grow past this is written as BigTIFF.
const CLASSIC_LIMIT: u64 = u32::MAX as u64;

/// An upper estimate of the file size: the uncompressed samples plus every tag payload plus
/// room for the directory and strip tables.
fn estimated_size(img: &Image, tags: &TagSet<'_>) -> u64 {
    let payloads = [tags.icc, tags.xmp, tags.photoshop_resources, tags.photoshop_layers].iter().flatten().map(|p| p.len() as u64).sum::<u64>();
    let text = tags.text.iter().map(|(_, s)| s.len() as u64).sum::<u64>()
        + tags.exif.iter().flat_map(|e| e.ifd0.iter().chain(&e.exif).chain(&e.gps)).map(|f| f.value.len() as u64 + 12).sum::<u64>();
    // Strip tables: one offset and one count per strip of about 1 MB.
    let tables = (img.data().len() as u64 / (1 << 20) + 1) * 16;
    let extras: u64 = img.meta.extra_samples.iter().map(|e| e.data.len() as u64).sum();
    (img.data().len() as u64).saturating_add(extras).saturating_add(payloads).saturating_add(text).saturating_add(tables).saturating_add(1 << 20)
}

/// The byte length of one extra-sample plane: one sample per pixel of `img`, in its sample type.
/// `None` when the pixel count overflows a `usize` (no such image buffer can exist).
fn extra_plane_len(img: &Image) -> Option<usize> {
    let (w, h) = img.dimensions();
    (w as usize).checked_mul(h as usize)?.checked_mul(img.sample_type().bytes())
}

/// Every extra plane must hold exactly one sample per pixel of `img`, in its sample type.
///
/// The writer copies one sample per pixel out of each plane, so a plane of any other length
/// would be silently truncated (long) or read past its end (short). A sample-type conversion
/// reinterprets the bytes in the new width instead, so an unchecked plane would also change
/// meaning rather than fail. Refuse the image instead of writing either.
fn check_extra_planes(img: &Image) -> Result<(), CodecError> {
    let (w, h) = img.dimensions();
    let sample = img.sample_type();
    let plane_len = extra_plane_len(img).ok_or_else(|| CodecError::encode(F, format!("the extra-sample size of a {w}x{h} image overflows")))?;
    for (k, e) in img.meta.extra_samples.iter().enumerate() {
        if e.data.len() != plane_len {
            return Err(CodecError::encode(
                F,
                format!("extra sample {k} is {} bytes; a {w}x{h} {sample:?} image needs exactly {plane_len} (one sample per pixel)", e.data.len()),
            ));
        }
    }
    Ok(())
}

pub(crate) fn encode(src: &Image, plan: Plan, opts: &EncodeOptions) -> Result<Vec<u8>, CodecError> {
    if !cfg!(feature = "tiff") {
        return Err(CodecError::feature_missing(F, "tiff"));
    }
    // Check the source planes before `converted`, which brings them to the plan's sample type
    // with the image but deliberately leaves a wrong-sized plane alone: past that point a bad
    // plane would be reinterpreted in the new width rather than rejected.
    check_extra_planes(src)?;
    // `converted` brings the extra samples to the plan's sample type with the image.
    encode_ready(&src.converted(plan.layout, plan.sample), opts)
}

fn encode_ready(img: &Image, opts: &EncodeOptions) -> Result<Vec<u8>, CodecError> {
    let compression = match opts.tiff_compression {
        TiffCompression::None => tiff::encoder::Compression::Uncompressed,
        TiffCompression::Lzw => tiff::encoder::Compression::Lzw,
        TiffCompression::Deflate => tiff::encoder::Compression::Deflate(tiff::encoder::DeflateLevel::Balanced),
        TiffCompression::PackBits => tiff::encoder::Compression::Packbits,
    };
    let predictor = if !img.sample_type().is_float() && matches!(opts.tiff_compression, TiffCompression::Lzw | TiffCompression::Deflate) {
        tiff::encoder::Predictor::Horizontal
    } else {
        tiff::encoder::Predictor::None
    };
    let text: Vec<(Tag, &str)> = if opts.embed_metadata {
        img.meta
            .text
            .iter()
            .filter_map(|(k, v)| TEXT_TAGS.iter().find(|(_, key)| key.eq_ignore_ascii_case(k)).map(|(t, _)| (*t, v.as_str())))
            .filter(|(_, v)| v.is_ascii() && !v.contains('\0'))
            .collect()
    } else {
        Vec::new()
    };
    // TIFF writes no Orientation tag (= 1): keep the XMP from contradicting it.
    let xmp = if opts.embed_metadata { img.meta.xmp.as_deref().map(|x| crate::resolution::export_xmp(x, img.meta.dpi)) } else { None };
    if img.meta.extra_samples.len() > crate::MAX_EXTRA_SAMPLES {
        return Err(CodecError::encode(F, format!("TIFF stores at most {} extra samples", crate::MAX_EXTRA_SAMPLES)));
    }
    // Validate again in the sample type the planes now hold: `Image::convert` takes a plane's
    // bytes before it rebuilds them, so one it could not rebuild would arrive here empty. The Lab
    // path's later re-type through `lab_file` converts a plane only when its length already
    // matches the image, which this guarantees.
    check_extra_planes(img)?;
    let mut kinds = Vec::with_capacity(img.meta.extra_samples.len().saturating_add(1));
    if img.layout().has_alpha() {
        kinds.push(2);
    }
    // TIFF 6.0 reserves ExtraSamples values above 2: those are written as 0 (unspecified).
    for e in &img.meta.extra_samples {
        kinds.push(if e.kind <= 2 { e.kind } else { 0 });
    }
    let photoshop_resources = img.meta.photoshop_resources.as_deref().map(|r| strip_resources(r, opts.embed_metadata, opts.embed_icc)).transpose()?;
    let tags = TagSet {
        icc: if opts.embed_icc { img.icc.as_deref() } else { None },
        exif: if opts.embed_metadata { img.meta.exif.as_deref().and_then(|e| tiff_exif::read(crate::orientation::tiff_body(e))) } else { None },
        xmp: xmp.as_deref().map(str::as_bytes),
        // Image geometry, not metadata: written whenever known.
        dpi: img.meta.dpi.filter(|d| d.0 > 0.0 && d.1 > 0.0),
        text,
        extra_samples: &kinds,
        // Document content, not metadata, except the blocks inside it that carry metadata or the profile.
        photoshop_resources: photoshop_resources.as_deref().filter(|r| !r.is_empty()),
        photoshop_layers: img.meta.photoshop_layers.as_deref().filter(|l| !l.is_empty()),
        reduced: false,
    };
    // A pyramid level holds the colour and alpha only, with the profile so it shows the same.
    let alpha_kind: &[u16] = if img.layout().has_alpha() { &[2] } else { &[] };
    let level_tags = TagSet {
        icc: tags.icc,
        exif: None,
        xmp: None,
        dpi: None,
        text: Vec::new(),
        extra_samples: alpha_kind,
        photoshop_resources: None,
        photoshop_layers: None,
        reduced: true,
    };

    // BigTIFF when asked, or when the file could pass the 4 GiB a classic TIFF can address. A
    // classic write that still runs out of 32-bit offsets (compression grew the data) is redone
    // as BigTIFF.
    let estimate = estimated_size(img, &tags);
    // The pyramid adds at most a third of the image (1/4 + 1/16 + …).
    let estimate = if opts.tiff_pyramid { estimate.saturating_add(img.data().len() as u64 / 3) } else { estimate };
    let write = |big: bool| -> tiff::TiffResult<Vec<u8>> {
        // An uncompressed file is allocated once at its estimated size: grown as written, the
        // buffer would double near the end and copy the file (#6607). Compressed output is
        // usually a fraction of the estimate, so it grows as written instead: reserving the
        // estimate would hold a second full-size buffer while encoding, which wasm32 never
        // returns and Windows counts as committed memory.
        let mut out = Vec::new();
        if matches!(opts.tiff_compression, TiffCompression::None) {
            // Best effort: without the room the buffer grows as before.
            let _ = out.try_reserve(usize::try_from(estimate).unwrap_or(usize::MAX));
        }
        let mut cursor = Cursor::new(out);
        if big {
            let mut enc = TiffEncoder::new_big(&mut cursor)?.with_compression(compression).with_predictor(predictor);
            write_image::<TiffKindBig>(&mut enc, img, &tags)?;
            if opts.tiff_pyramid {
                write_pyramid::<TiffKindBig>(&mut enc, img, &level_tags)?;
            }
        } else {
            let mut enc = TiffEncoder::new(&mut cursor)?.with_compression(compression).with_predictor(predictor);
            write_image::<TiffKindStandard>(&mut enc, img, &tags)?;
            if opts.tiff_pyramid {
                write_pyramid::<TiffKindStandard>(&mut enc, img, &level_tags)?;
            }
        }
        // Growth (or an estimate that was too high) can leave spare capacity: give it back
        // instead of holding it while the file is saved.
        let mut out = cursor.into_inner();
        if out.capacity() - out.len() > out.len() / 8 {
            out.shrink_to_fit();
        }
        Ok(out)
    };
    let big = opts.tiff_bigtiff || estimate > CLASSIC_LIMIT;
    match write(big) {
        Ok(v) => Ok(v),
        Err(tiff::TiffError::IntSizeError) if !big => write(true).map_err(|e| CodecError::encode(F, e)),
        Err(e) => Err(CodecError::encode(F, e)),
    }
}

/// Photoshop image resources holding IPTC (0x0404, 0x0425), EXIF (0x0422, 0x0423) and XMP (0x0424).
const METADATA_RESOURCES: [u16; 5] = [0x0404, 0x0422, 0x0423, 0x0424, 0x0425];
/// Photoshop's ICC profile image resource.
const ICC_RESOURCE: u16 = 0x040F;

/// `resources` (a run of `8BIM` image resources) without the blocks the caller asked not to write:
/// IPTC, EXIF and XMP when `metadata` is off, the ICC profile when `icc` is off. Refuse malformed
/// framing rather than silently returning a prefix or keeping a profile the caller excluded.
fn strip_resources(resources: &[u8], metadata: bool, icc: bool) -> Result<Cow<'_, [u8]>, CodecError> {
    if metadata && icc {
        return Ok(Cow::Borrowed(resources));
    }
    let mut out = Vec::with_capacity(resources.len());
    let mut at = 0usize;
    while at < resources.len() {
        let tail = &resources[at..];
        if tail.iter().all(|&b| b == 0) {
            // A reader needs a resource signature. Do not emit a tag of just padding.
            if !out.is_empty() {
                out.extend_from_slice(tail);
            }
            break;
        }
        let len = resource_len(tail).ok_or_else(|| CodecError::encode(F, "malformed TIFF image resources"))?;
        let id = [tail[4], tail[5]];
        let id = if tail.starts_with(b"MIB8") { u16::from_le_bytes(id) } else { u16::from_be_bytes(id) };
        let dropped = (!metadata && METADATA_RESOURCES.contains(&id)) || (!icc && id == ICC_RESOURCE);
        if !dropped {
            out.extend_from_slice(&resources[at..at + len]);
        }
        at += len;
    }
    Ok(Cow::Owned(out))
}

/// The byte length of the `8BIM` resource at the start of `r`, its padding included.
fn resource_len(r: &[u8]) -> Option<usize> {
    if !matches!(r.get(..4)?, b"8BIM" | b"MIB8" | b"MeSa" | b"AgHg" | b"PHUT" | b"DCSR") {
        return None;
    }
    // Pascal-string name padded to an even length (the length byte included), then a 4-byte size.
    let name = (1 + usize::from(*r.get(6)?)).next_multiple_of(2);
    let size_at = 6 + name;
    let size = r.get(size_at..size_at + 4)?.try_into().ok()?;
    let size = if r.starts_with(b"MIB8") { u32::from_le_bytes(size) } else { u32::from_be_bytes(size) } as usize;
    let data_end = (size_at + 4).checked_add(size)?;
    if data_end > r.len() {
        return None;
    }
    // A last resource may omit its pad byte.
    Some((data_end + size % 2).min(r.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "tiff")]
    use crate::{DecodeOptions, Format, TiffCompression};

    #[test]
    fn filtering_preserves_other_image_resources_in_both_byte_orders() {
        let mut r = b"MIB8\xed\x03\0\0\x02\0\0\0abMeSa\x03\xed\0\0\0\0\0\0".to_vec();
        let keep = r.clone();
        r.extend_from_slice(b"MIB8\x0f\x04\0\0\x02\0\0\0ab");
        assert_eq!(&*strip_resources(&r, true, false).unwrap(), keep.as_slice());
        let padded = [r.as_slice(), &[0; 16]].concat();
        assert_eq!(&*strip_resources(&padded, true, false).unwrap(), [keep.as_slice(), &[0; 16]].concat());
        assert!(strip_resources(&padded[keep.len()..], true, false).unwrap().is_empty());
        r.pop();
        r.pop();
        assert!(strip_resources(&r, true, false).is_err());
    }

    /// Deterministic samples in `sample`'s width for a `w` x `h` image of `layout`; the float
    /// images carry NaN, infinity and negative zero, whose bit patterns must survive.
    #[cfg(feature = "tiff")]
    fn image(w: u32, h: u32, layout: ChannelLayout, sample: SampleType) -> Image {
        let n = w as usize * h as usize * layout.channels();
        let mut state = 0x9e37_79b9_u32;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state
        };
        let bytes: Vec<u8> = match sample {
            SampleType::U16 => (0..n).flat_map(|_| (next() as u16).to_ne_bytes()).collect(),
            _ => (0..n)
                .flat_map(|i| {
                    let v = match i % 11 {
                        3 => f32::NAN,
                        5 => f32::INFINITY,
                        7 => -0.0,
                        _ => next() as f32 / 1e6,
                    };
                    v.to_ne_bytes()
                })
                .collect(),
        };
        Image::from_raw(w, h, layout, sample, bytes).expect("sized buffer")
    }

    /// 16-bit and float TIFF export (16-bit for Lab) writes every sample of the frame it borrows: each layout,
    /// uncompressed and compressed, classic and BigTIFF, with and without a pyramid, decodes
    /// back to the bytes it was given (NaN, infinity and negative zero included). It goes through
    /// `crate::encode`, which needs the `tiff` feature; the borrow test below needs none.
    #[cfg(feature = "tiff")]
    #[test]
    fn exported_16_bit_and_float_frames_decode_back_to_their_samples() {
        use ChannelLayout as L;
        // Wide and tall enough for one pyramid level. The `tiff` writer puts a whole frame this size in one strip
        // (1_000_000 bytes per strip), except with PackBits, which writes one row per strip: those cases cover the
        // multi-strip path.
        let (w, h) = (67, 41);
        let cases = [
            (L::Gray, SampleType::U16),
            (L::Gray, SampleType::F32),
            (L::GrayA, SampleType::U16),
            (L::GrayA, SampleType::F32),
            (L::Rgb, SampleType::U16),
            (L::Rgb, SampleType::F32),
            (L::Rgba, SampleType::U16),
            (L::Rgba, SampleType::F32),
            (L::Cmyk, SampleType::U16),
            (L::Cmyk, SampleType::F32),
            (L::CmykA, SampleType::U16),
            (L::CmykA, SampleType::F32),
            // Lab has no float form. 16-bit Lab and LabA are written through the converted copy, whose samples are borrowed.
            (L::Lab, SampleType::U16),
            (L::LabA, SampleType::U16),
        ];
        for (layout, sample) in cases {
            let mut img = image(w, h, layout, sample);
            if matches!(layout, L::Lab | L::LabA) {
                // The file keeps a* and b* at a coarser step than the 16-bit image: start from values it holds exactly.
                let channels = layout.channels();
                convert_ab(img.data_mut(), channels, sample, true, true);
                convert_ab(img.data_mut(), channels, sample, true, false);
            }
            for (compression, bigtiff, pyramid) in [
                (TiffCompression::None, false, false),
                (TiffCompression::None, true, true),
                (TiffCompression::Lzw, false, false),
                (TiffCompression::Deflate, false, true),
                (TiffCompression::PackBits, true, false),
            ] {
                let opts = EncodeOptions { tiff_compression: compression, tiff_bigtiff: bigtiff, tiff_pyramid: pyramid, ..EncodeOptions::default() };
                let case = format!("{layout:?} {sample:?} {compression:?} big={bigtiff} pyramid={pyramid}");
                let bytes = crate::encode(&img, Format::Tiff, &opts).unwrap_or_else(|e| panic!("{case}: {e}"));
                let back = crate::decode_with(&bytes, &DecodeOptions::default()).unwrap_or_else(|e| panic!("{case}: {e}"));
                assert_eq!((back.layout(), back.sample_type(), back.dimensions()), (layout, sample, (w, h)), "{case}");
                assert!(back.data() == img.data(), "{case}: the decoded samples differ");
            }
        }
    }

    /// A buffer that is not aligned for the sample type (here shifted by one byte) cannot be
    /// reinterpreted: it takes the copy, which reads the same bytes as `from_ne_bytes`.
    #[test]
    fn a_misaligned_buffer_is_copied_and_an_aligned_one_is_borrowed() {
        let words: Vec<u16> = (0..64).map(|i| i * 997 + 3).collect();
        let aligned: &[u8] = bytemuck::cast_slice(&words);
        let borrowed = cast_or_copy(aligned, || -> Vec<u16> { panic!("an aligned buffer is borrowed") });
        assert!(matches!(borrowed, Cow::Borrowed(s) if s == words));
        let shifted = &aligned[1..aligned.len() - 1];
        let read = |b: &[u8]| b.as_chunks::<2>().0.iter().map(|c| u16::from_ne_bytes(*c)).collect::<Vec<u16>>();
        let got = cast_or_copy(shifted, || read(shifted));
        assert!(matches!(got, Cow::Owned(_)), "a misaligned buffer must not be borrowed");
        assert_eq!(&*got, read(shifted).as_slice());

        let floats: Vec<f32> = (0..64).map(|i| i as f32 * 0.37 - 5.0).collect();
        let aligned: &[u8] = bytemuck::cast_slice(&floats);
        let borrowed = cast_or_copy(aligned, || -> Vec<f32> { panic!("an aligned buffer is borrowed") });
        assert!(matches!(borrowed, Cow::Borrowed(s) if s == floats));
        let shifted = &aligned[1..aligned.len() - 3];
        let read = |b: &[u8]| b.as_chunks::<4>().0.iter().map(|c| f32::from_ne_bytes(*c)).collect::<Vec<f32>>();
        let got = cast_or_copy(shifted, || read(shifted));
        assert!(matches!(got, Cow::Owned(_)), "a misaligned buffer must not be borrowed");
        assert_eq!(&*got, read(shifted).as_slice());
    }
}
