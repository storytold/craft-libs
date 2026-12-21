//! Recover camera readings from NASA Planetary Data System 4 (PDS4) archives.
//! A detached XML label can describe several pictures in a file alongside headers
//! and tables. Call [images] on the label, choose a picture, then supply that
//! picture's named file to [Image::read_verified]. For example, a rover label
//! can identify one camera frame among many equally sized files. Apply
//! [Image::display_direction] to the preview only. The reader never opens
//! files or external XML resources.
//!
//! This reads uncompressed image arrays and two-dimensional maps. For example,
//! a spectral cube can store all bands of a line before the next line.
//! FITS and VICAR headers must agree with the array they describe. Keep
//! the original label for units, masks, map projection and calibration.

use crate::{CodecError, Limits};
use craft_xml::{Canonical, Doctype, El, Options};
use md5::{Digest, Md5};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

fn invalid(what: &str) -> CodecError {
    CodecError::InvalidImage(format!("PDS4: {what}"))
}

// Keep the PDS4 type spelling, storage width and conversion together. Every
// supported integer is exactly representable by f64.
macro_rules! encodings {
    ($($name:ident => $kind:ty, $read:ident);+ $(;)?) => {
        /// Binary sample type as named in Element_Array.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[non_exhaustive]
        pub enum Encoding { $($name),+ }

        impl Encoding {
            fn parse(s: &str) -> Result<Self, CodecError> {
                match s {
                    $(stringify!($name) => Ok(Self::$name),)+
                    _ => Err(invalid("unsupported Element_Array data_type")),
                }
            }

            /// Bytes per stored number.
            pub fn bytes(self) -> usize {
                match self { $(Self::$name => size_of::<$kind>(),)+ }
            }

            fn value(self, bytes: &[u8]) -> Option<f64> {
                match self { $(Self::$name => Some(f64::from(<$kind>::$read(bytes.try_into().ok()?))),)+ }
            }
        }
    };
}

encodings! {
    UnsignedByte => u8, from_be_bytes;
    SignedByte => i8, from_be_bytes;
    UnsignedMSB2 => u16, from_be_bytes;
    UnsignedLSB2 => u16, from_le_bytes;
    SignedMSB2 => i16, from_be_bytes;
    SignedLSB2 => i16, from_le_bytes;
    UnsignedMSB4 => u32, from_be_bytes;
    UnsignedLSB4 => u32, from_le_bytes;
    SignedMSB4 => i32, from_be_bytes;
    SignedLSB4 => i32, from_le_bytes;
    IEEE754MSBSingle => f32, from_be_bytes;
    IEEE754LSBSingle => f32, from_le_bytes;
    IEEE754MSBDouble => f64, from_be_bytes;
    IEEE754LSBDouble => f64, from_le_bytes;
}

/// How the label maps stored samples onto a screen. Exchange the axes first,
/// then apply each reversal in display coordinates. Raw samples stay unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DisplayDirection {
    pub transpose: bool,
    pub flip_horizontal: bool,
    pub flip_vertical: bool,
}

/// One stored dimension. Sequence numbers determine storage order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    Line,
    Sample,
    Band,
}

/// A single spatial array in a File_Area_Observational.
#[derive(Debug)]
pub struct Image {
    file: String,
    size: Option<usize>,
    checksum: Option<String>,
    array_checksum: Option<String>,
    fits: Option<Range<usize>>,
    kind: String,
    vicar: Option<Range<usize>>,
    direction: Option<DisplayDirection>,
    identifier: Option<String>,
    width: u32,
    height: u32,
    bands: u32,
    axes: Vec<Axis>,
    constants: SpecialConstants,
    factor: f64,
    offset: f64,
    rgb: Option<[u32; 3]>,
    range: Range<usize>,
    encoding: Encoding,
}

impl Image {
    /// Original array class, for example Array_2D_Map.
    pub fn array_class(&self) -> &str {
        &self.kind
    }

    /// The exact leaf name from the label. Resolve only within a trusted set of inputs.
    pub fn file_name(&self) -> &str {
        &self.file
    }
    /// Identifier for explicit selection, when supplied.
    pub fn local_identifier(&self) -> Option<&str> {
        self.identifier.as_deref()
    }
    /// Number of samples per line and number of lines.
    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }
    /// Storage axes from slowest to fastest varying, independent of display.
    pub fn axis_order(&self) -> &[Axis] {
        &self.axes
    }

    /// Array index for a zero-based stored coordinate, without display transforms.
    pub fn sample_index(&self, sample: u32, line: u32, band: u32) -> Option<usize> {
        if sample >= self.width || line >= self.height || band >= self.bands {
            return None;
        }
        let mut index = 0usize;
        for axis in &self.axes {
            let (size, position) = match axis {
                Axis::Line => (self.height, line),
                Axis::Sample => (self.width, sample),
                Axis::Band => (self.bands, band),
            };
            index = index.checked_mul(size as usize)?.checked_add(position as usize)?;
        }
        Some(index)
    }

    /// Explicit numeric flags (not range bounds), expressed in the stored type.
    /// Compare before applying [Self::scaling]. Non-finite samples remain in the raster.
    pub fn special_constants(&self) -> &[f64] {
        &self.constants.flags
    }

    /// Inclusive limits in stored units. Either bound may be absent.
    pub fn valid_range(&self) -> (Option<f64>, Option<f64>) {
        (self.constants.minimum, self.constants.maximum)
    }

    /// Check a stored value before applying the multiplier or additive offset.
    pub fn is_valid_sample(&self, value: f64) -> bool {
        value.is_finite()
            && self.constants.minimum.is_none_or(|min| value >= min)
            && self.constants.maximum.is_none_or(|max| value <= max)
            && !self.constants.flags.contains(&value)
    }

    /// Linear conversion for ordinary stored values, as (multiplier, additive offset).
    pub fn scaling(&self) -> (f64, f64) {
        (self.factor, self.offset)
    }

    /// Number of bands. Two-dimensional data has one band.
    pub fn bands(&self) -> u32 {
        self.bands
    }
    /// One-based red, green and blue band numbers, only when the label explicitly
    /// connects color display settings to this image's local identifier.
    pub fn rgb_bands(&self) -> Option<[u32; 3]> {
        self.rgb
    }
    /// Display instructions explicitly associated with this array, if present.
    pub fn display_direction(&self) -> Option<DisplayDirection> {
        self.direction
    }

    /// Whether the label supplies a checksum or a VICAR camera product identity.
    /// For other files the caller must establish the association independently.
    pub fn has_file_check(&self) -> bool {
        self.checksum.is_some() || self.vicar.is_some()
    }

    /// Require a way to identify the companion before rendering. When the
    /// label has no checksum or VICAR camera identity, supply the expected
    /// whole-file SHA-256 from an independent trusted record. A supplied
    /// digest is always checked, in addition to any checks from the label.
    pub fn read_verified<'a>(&self, name: &str, file: &'a [u8], expected: Option<&[u8; 32]>) -> Result<Raster<'a>, CodecError> {
        if let Some(digest) = expected {
            if sha2::Sha256::digest(file)[..] != digest[..] {
                return Err(invalid("companion SHA-256 mismatch"));
            }
        } else if !self.has_file_check() {
            return Err(invalid("no checksum or VICAR identity; supply a trusted companion SHA-256"));
        }
        self.read(name, file)
    }
    /// Zero-based file byte range, excluding headers, gaps and other arrays.
    pub fn byte_range(&self) -> Range<usize> {
        self.range.clone()
    }
    /// Storage type and byte order.
    pub fn encoding(&self) -> Encoding {
        self.encoding
    }

    /// Bind the selected image to a complete caller-supplied file. Check size and
    /// the archival MD5 checksum when present. For VICAR2 camera files also
    /// compare the embedded product ID and pixel layout to the label. These
    /// checks do not authenticate the source. For caller-managed raw data
    /// without either check, only the name and extents are checked. Use
    /// [Self::read_verified] to refuse such files without an external digest.
    pub fn read<'a>(&self, name: &str, file: &'a [u8]) -> Result<Raster<'a>, CodecError> {
        if name != self.file || self.size.is_some_and(|size| size != file.len()) {
            return Err(invalid("data file name or size mismatch"));
        }
        let bytes = file.get(self.byte_range()).ok_or_else(|| invalid("truncated image array"))?;
        if let Some(sum) = &self.checksum
            && !sum.eq_ignore_ascii_case(&format!("{:x}", Md5::digest(file)))
        {
            return Err(invalid("data file checksum mismatch"));
        }
        if let Some(sum) = &self.array_checksum
            && !sum.eq_ignore_ascii_case(&format!("{:x}", Md5::digest(bytes)))
        {
            return Err(invalid("array checksum mismatch"));
        }
        if let Some(range) = &self.fits {
            let bitpix = match self.encoding {
                Encoding::UnsignedByte => 8,
                Encoding::SignedMSB2 => 16,
                Encoding::SignedMSB4 => 32,
                Encoding::IEEE754MSBSingle => -32,
                Encoding::IEEE754MSBDouble => -64,
                _ => return Err(invalid("unsupported FITS storage type")),
            };
            let lengths: Vec<u64> = self
                .axes
                .iter()
                .rev()
                .map(|a| {
                    u64::from(match a {
                        Axis::Line => self.height,
                        Axis::Sample => self.width,
                        Axis::Band => self.bands,
                    })
                })
                .collect();
            crate::codecs::fits::check_pds_image(file, range.clone(), &lengths, bitpix, self.scaling(), self.special_constants())?;
        }
        if let Some(range) = &self.vicar {
            let header = file.get(range.clone()).ok_or_else(|| invalid("truncated VICAR header"))?;
            let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
            let order = match self.encoding {
                Encoding::UnsignedByte => None,
                Encoding::SignedMSB2 => Some("HIGH"),
                Encoding::SignedLSB2 => Some("LOW"),
                _ => return Err(invalid("unsupported VICAR sample type")),
            };
            crate::pds_vicar::check(header, self.width, self.height, self.bands, order, Some(stem), (0, 0))?;
        }
        Ok(Raster { bytes, encoding: self.encoding })
    }
}

/// A checked view borrowing only the selected raster.
#[derive(Debug)]
pub struct Raster<'a> {
    bytes: &'a [u8],
    encoding: Encoding,
}

impl<'a> Raster<'a> {
    /// Original packed samples, preserving byte order and floating point bit patterns.
    pub fn bytes(&self) -> &'a [u8] {
        self.bytes
    }

    /// Unscaled values, including any special constants, in the label's storage order.
    pub fn samples(&self) -> impl Iterator<Item = f64> + '_ {
        self.bytes.chunks_exact(self.encoding.bytes()).filter_map(|b| self.encoding.value(b))
    }
}

fn present(el: &El) -> Result<&El, CodecError> {
    if el.attrs.iter().any(|(k, v)| k == "xsi:nil" && !matches!(v.trim(), "false" | "0")) {
        return Err(invalid("nil value in image description"));
    }
    Ok(el)
}

fn optional<'a>(parent: &'a El, key: &'static str) -> Result<Option<&'a El>, CodecError> {
    let mut children = parent.children(key);
    let first = children.next();
    if children.next().is_some() {
        return Err(invalid(&format!("repeated {key}")));
    }
    first.map(present).transpose()
}

fn one<'a>(parent: &'a El, key: &'static str) -> Result<&'a El, CodecError> {
    optional(parent, key)?.ok_or_else(|| invalid(&format!("missing {key}")))
}

fn scalar(el: &El) -> Result<String, CodecError> {
    let s = el.text();
    let s = s.trim();
    if s.is_empty() || s.len() > 255 || el.elements().next().is_some() {
        return Err(invalid("expected a short nonempty scalar"));
    }
    Ok(s.to_owned())
}

fn field(parent: &El, key: &'static str) -> Result<String, CodecError> {
    scalar(one(parent, key)?)
}

fn byte_count(el: &El) -> Result<usize, CodecError> {
    if el.attr("unit") != Some("byte") || el.attrs.iter().filter(|(k, _)| k == "unit").count() != 1 {
        return Err(invalid("expected unit in bytes"));
    }
    scalar(el)?.parse().map_err(|_| invalid("invalid byte count"))
}

fn leaf(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().to_ascii_uppercase();
    !stem.is_empty()
        && !name.ends_with('.')
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c))
        && !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !(stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| c.is_ascii_digit()))
}

fn dimensions(array: &El) -> Result<(u32, u32, u32, Vec<Axis>), CodecError> {
    let count = if array.name.starts_with("p:Array_3D") { 3 } else { 2 };
    if field(array, "p:axes")? != count.to_string() || field(array, "p:axis_index_order")? != "Last Index Fastest" {
        return Err(invalid("unexpected axis count or storage order"));
    }
    let mut bands = if count == 3 { None } else { Some(1) };
    let mut width = None;
    let mut height = None;
    let mut axes = [None; 3];
    for axis in array.children("p:Axis_Array") {
        present(axis)?;
        let length = field(axis, "p:elements")?.parse::<u32>().map_err(|_| invalid("invalid axis length"))?;
        let sequence = field(axis, "p:sequence_number")?
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=count).contains(n))
            .ok_or_else(|| invalid("invalid sequence number"))?;
        let (key, slot) = match field(axis, "p:axis_name")?.as_str() {
            "Band" => (Axis::Band, &mut bands),
            "Line" => (Axis::Line, &mut height),
            "Sample" => (Axis::Sample, &mut width),
            _ => return Err(invalid("unexpected axis name")),
        };
        if length == 0 || slot.replace(length).is_some() || axes[sequence - 1].replace(key).is_some() {
            return Err(invalid("empty or duplicate axis"));
        }
    }
    match (width, height, bands) {
        (Some(w), Some(h), Some(b)) => Ok((w, h, b, axes.into_iter().flatten().collect())),
        _ => Err(invalid("missing image axis")),
    }
}

fn numeric(parent: &El, key: &'static str) -> Result<Option<f64>, CodecError> {
    optional(parent, key)?
        .map(|el| scalar(el)?.parse::<f64>().ok().filter(|v| v.is_finite()).ok_or_else(|| invalid("invalid numeric image field")))
        .transpose()
}

#[derive(Debug, Default)]
struct SpecialConstants {
    flags: Vec<f64>,
    minimum: Option<f64>,
    maximum: Option<f64>,
}

fn special_constants(array: &El, encoding: Encoding) -> Result<SpecialConstants, CodecError> {
    let mut values = SpecialConstants::default();
    if let Some(special) = optional(array, "p:Special_Constants")? {
        for key in [
            "p:missing_constant",
            "p:invalid_constant",
            "p:not_applicable_constant",
            "p:unknown_constant",
            "p:error_constant",
            "p:saturated_constant",
            "p:high_instrument_saturation",
            "p:low_instrument_saturation",
            "p:high_representation_saturation",
            "p:low_representation_saturation",
            "p:valid_minimum",
            "p:valid_maximum",
        ] {
            if let Some(mut v) = numeric(special, key)? {
                let fits = |range: std::ops::RangeInclusive<f64>| v.fract() == 0.0 && range.contains(&v);
                let valid = match encoding {
                    Encoding::SignedByte => fits(-128.0..=127.0),
                    Encoding::UnsignedByte => fits(0.0..=255.0),
                    Encoding::SignedMSB2 | Encoding::SignedLSB2 => fits(-32768.0..=32767.0),
                    Encoding::UnsignedMSB2 | Encoding::UnsignedLSB2 => fits(0.0..=65535.0),
                    Encoding::SignedMSB4 | Encoding::SignedLSB4 => fits(f64::from(i32::MIN)..=f64::from(i32::MAX)),
                    Encoding::UnsignedMSB4 | Encoding::UnsignedLSB4 => fits(0.0..=f64::from(u32::MAX)),
                    Encoding::IEEE754LSBSingle | Encoding::IEEE754MSBSingle => {
                        v = f64::from(v as f32);
                        v.is_finite()
                    }
                    Encoding::IEEE754LSBDouble | Encoding::IEEE754MSBDouble => true,
                };
                if !valid {
                    return Err(invalid("sentinel cannot be represented in the stored type"));
                }
                match key {
                    "p:valid_minimum" => values.minimum = Some(v),
                    "p:valid_maximum" => values.maximum = Some(v),
                    _ if !values.flags.contains(&v) => values.flags.push(v),
                    _ => (),
                }
            }
        }
    }
    if matches!((values.minimum,values.maximum),(Some(min),Some(max)) if min>max) {
        return Err(invalid("reversed valid range"));
    }
    Ok(values)
}

fn direction(el: &El) -> Result<DisplayDirection, CodecError> {
    let transpose = match (field(el, "d:horizontal_display_axis")?.as_str(), field(el, "d:vertical_display_axis")?.as_str()) {
        ("Sample", "Line") => false,
        ("Line", "Sample") => true,
        _ => return Err(invalid("unsupported display axes")),
    };
    let flip_horizontal = match field(el, "d:horizontal_display_direction")?.as_str() {
        "Left to Right" => false,
        "Right to Left" => true,
        _ => return Err(invalid("invalid horizontal direction")),
    };
    let flip_vertical = match field(el, "d:vertical_display_direction")?.as_str() {
        "Top to Bottom" => false,
        "Bottom to Top" => true,
        _ => return Err(invalid("invalid vertical direction")),
    };
    Ok(DisplayDirection { transpose, flip_horizontal, flip_vertical })
}

fn display_settings(root: &El, images: &mut [Image], excluded: &BTreeSet<String>) -> Result<(), CodecError> {
    let Some(observation) = optional(root, "p:Observation_Area")? else {
        return Ok(());
    };
    let Some(area) = optional(observation, "p:Discipline_Area")? else {
        return Ok(());
    };
    for settings in area.children("d:Display_Settings") {
        let mut targets = Vec::new();
        let mut referenced = false;
        for reference in present(settings)?.children("p:Local_Internal_Reference") {
            if field(present(reference)?, "p:local_reference_type")? != "display_settings_to_array" {
                continue;
            }
            let id = field(reference, "p:local_identifier_reference")?;
            referenced = true;
            if excluded.contains(&id) {
                continue;
            }
            let index =
                images.iter().position(|i| i.local_identifier() == Some(id.as_str())).ok_or_else(|| invalid("unresolved display reference"))?;
            targets.push(index);
        }
        // A spectrum may legitimately use Wavelength rather than Sample.
        // Only interpret spatial axes and RGB bands for images we return.
        if referenced && targets.is_empty() {
            continue;
        }
        let color = optional(settings, "d:Color_Display_Settings")?;
        let display = optional(settings, "d:Display_Direction")?.map(direction).transpose()?;
        if !referenced && (display.is_some() || color.is_some()) {
            return Err(invalid("missing display reference"));
        }
        for index in targets {
            let image = &mut images[index];
            if let Some(d) = display
                && image.direction.replace(d).is_some()
            {
                return Err(invalid("duplicate display direction"));
            }
            let Some(color) = color else {
                continue;
            };
            if image.rgb.is_some() || field(color, "d:color_display_axis")? != "Band" {
                return Err(invalid("ambiguous or unsupported color settings"));
            }
            let band =
                |key| field(color, key)?.parse::<u32>().ok().filter(|b| (1..=image.bands).contains(b)).ok_or_else(|| invalid("invalid display band"));
            image.rgb = Some([band("d:red_channel_band")?, band("d:green_channel_band")?, band("d:blue_channel_band")?]);
        }
    }
    Ok(())
}

fn checksum(el: &El) -> Result<Option<String>, CodecError> {
    let sum = optional(el, "p:md5_checksum")?.map(scalar).transpose()?;
    if sum.as_ref().is_some_and(|s| s.len() != 32 || !s.bytes().all(|c| c.is_ascii_hexdigit())) {
        return Err(invalid("invalid md5_checksum"));
    }
    Ok(sum)
}

fn image_object(el: &El) -> bool {
    match el.name.as_str() {
        "p:Array_2D_Image" | "p:Array_3D_Image" | "p:Array_2D_Map" => true,
        // Other arrays in the same file can hold non-spatial measurements.
        // Require explicit spatial axes, never infer them from lengths.
        "p:Array_2D" | "p:Array_3D" | "p:Array_3D_Spectrum" => {
            ["Sample", "Line"].iter().all(|name| el.children("p:Axis_Array").any(|a| field(a, "p:axis_name").is_ok_and(|n| n == *name)))
        }
        _ => false,
    }
}

/// List direct 2D and 3D images, maps and spatial arrays in observational file areas, in document
/// order. Browse products and non-image objects are never selected. Returns an
/// error for no matches, ambiguous fields, overlapping headers or images, or an
/// unsupported image layout. Limits apply per image to the packed sample bytes.
pub fn images(label: &[u8], limits: Limits) -> Result<Vec<Image>, CodecError> {
    let names = Canonical::new(&[
        ("p", "http://pds.nasa.gov/pds4/pds/v1"),
        ("xsi", "http://www.w3.org/2001/XMLSchema-instance"),
        ("d", "http://pds.nasa.gov/pds4/disp/v1"),
    ]);
    let mut options = Options::canonical(&names).strict();
    options.doctype = Doctype::Reject;
    options.limits.max_input = 4 << 20;
    options.limits.max_depth = 64;
    options.limits.max_nodes = 100_000;
    options.limits.max_elements = 50_000;
    options.limits.max_attrs = 64;
    options.limits.max_attrs_total = 50_000;
    let root = options.parse(label).map_err(|_| invalid("invalid or oversized XML label"))?;
    if present(&root)?.name != "p:Product_Observational" {
        return Err(invalid("expected Product_Observational"));
    }
    let mut images = Vec::new();
    let mut files = BTreeSet::new();
    let mut ids = BTreeSet::new();
    let mut excluded = BTreeSet::new();
    for area in root.children("p:File_Area_Observational") {
        // Remember non-spatial display targets even in a different file
        // area. Headers, tables and foreign elements are not array targets.
        for obj in area.elements() {
            if matches!(obj.name.as_str(), "p:Array_2D" | "p:Array_3D" | "p:Array_2D_Spectrum" | "p:Array_3D_Spectrum" | "p:Array_3D_Movie")
                && !image_object(obj)
                && let Some(id) = optional(obj, "p:local_identifier")?.map(scalar).transpose()?
            {
                if !ids.insert(id.clone()) {
                    return Err(invalid("duplicate object identifier"));
                }
                excluded.insert(id);
            }
        }
        if !area.elements().any(image_object) {
            continue;
        }
        let file = one(present(area)?, "p:File")?;
        let name = field(file, "p:file_name")?;
        if !leaf(&name) || !files.insert(name.to_ascii_lowercase()) {
            return Err(invalid("invalid or ambiguous data file name"));
        }
        let size = optional(file, "p:file_size")?.map(byte_count).transpose()?;
        let file_sum = checksum(file)?;
        let mut fits_headers = BTreeMap::new();
        let mut ranges = Vec::new();
        let first = images.len();
        let mut vicar = None;
        for object in area.elements() {
            if object.name != "p:Header" && !image_object(object) {
                continue;
            }
            present(object)?;
            let identifier = optional(object, "p:local_identifier")?.map(scalar).transpose()?;
            if let Some(id) = &identifier
                && !ids.insert(id.clone())
            {
                return Err(invalid("duplicate object identifier"));
            }
            let offset = byte_count(one(object, "p:offset")?)?;
            let length = optional(object, "p:object_length")?.map(byte_count).transpose()?;
            let span = |len: usize| {
                let end = offset.checked_add(len).ok_or_else(|| invalid("file offset overflow"))?;
                if len == 0 || size.is_some_and(|s| end > s) {
                    return Err(invalid("invalid object extent"));
                }
                Ok(offset..end)
            };
            if object.name == "p:Header" {
                let range = span(length.ok_or_else(|| invalid("missing header length"))?)?;
                let format = optional(object, "p:parsing_standard_id")?.map(scalar).transpose()?;
                if format.as_deref().is_some_and(|v| v == "FITS" || v.starts_with("FITS ")) {
                    fits_headers.insert(range.end, range.clone());
                }
                if format.as_deref() == Some("VICAR2") && vicar.replace(range.clone()).is_some() {
                    return Err(invalid("multiple VICAR headers"));
                }
                ranges.push(range);
                continue;
            }
            if images.len() >= 256 {
                return Err(CodecError::LimitExceeded("PDS4 image count".into()));
            }
            let (width, height, bands, axes) = dimensions(object)?;
            let element = one(object, "p:Element_Array")?;
            let encoding = Encoding::parse(&field(element, "p:data_type")?)?;
            let constants = special_constants(object, encoding)?;
            let factor = numeric(element, "p:scaling_factor")?.unwrap_or(1.0);
            let value_offset = numeric(element, "p:value_offset")?.unwrap_or(0.0);
            limits.check_bytes(width, height, encoding.bytes() as u64 * u64::from(bands))?;
            let len = (width as usize)
                .checked_mul(height as usize)
                .and_then(|n| n.checked_mul(bands as usize))
                .and_then(|n| n.checked_mul(encoding.bytes()))
                .ok_or_else(|| invalid("array size overflow"))?;
            if length.is_some_and(|n| n != len) {
                return Err(invalid("image length mismatch"));
            }
            let range = span(len)?;
            ranges.push(range.clone());
            images.push(Image {
                file: name.clone(),
                size,
                checksum: file_sum.clone(),
                array_checksum: checksum(object)?,
                fits: None,
                kind: object.name.trim_start_matches("p:").to_string(),
                vicar: None,
                direction: None,
                identifier,
                width,
                height,
                bands,
                axes,
                constants,
                factor,
                offset: value_offset,
                rgb: None,
                range,
                encoding,
            });
        }
        if fits_headers.is_empty()
            && name.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("fit") || ext.eq_ignore_ascii_case("fits"))
        {
            return Err(invalid("missing FITS header description"));
        }
        if !fits_headers.is_empty() {
            if vicar.is_some() {
                return Err(invalid("mixed FITS and VICAR headers"));
            }
            for image in &mut images[first..] {
                image.fits = Some(fits_headers.remove(&image.range.start).ok_or_else(|| invalid("FITS header must precede image data"))?);
            }
        }
        if let Some(header) = vicar {
            let [image] = &mut images[first..] else {
                return Err(invalid("ambiguous VICAR camera layout"));
            };
            if !matches!(image.axis_order(), [Axis::Line, Axis::Sample] | [Axis::Band, Axis::Line, Axis::Sample]) {
                return Err(invalid("VICAR camera image must be band sequential"));
            }
            if header.end != image.range.start {
                return Err(invalid("VICAR header must precede image data"));
            }
            image.vicar = Some(header);
        }
        ranges.sort_unstable_by_key(|r| r.start);
        if ranges.windows(2).any(|pair| pair[0].end > pair[1].start) {
            return Err(invalid("overlapping header or image arrays"));
        }
    }
    if images.is_empty() {
        return Err(invalid("no observational image array"));
    }
    display_settings(&root, &mut images, &excluded)?;
    Ok(images)
}
