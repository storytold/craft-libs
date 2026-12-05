#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![warn(missing_docs)]
//! GIS vector data: ESRI Shapefiles (the `.shp` geometry with its `.dbf` attribute table and
//! `.prj` coordinate system) and GeoJSON (RFC 7946), read into [`Features`]: points, lines and
//! polygons (outer rings with their holes) with each feature's attributes as text.
//!
//! Coordinates keep their height (0 when the file has none); measures (M) are dropped. Whether
//! the coordinates are longitude/latitude comes from the `.prj` WKT or the GeoJSON `crs` member
//! when the file names a system ([`Features::geographic`]); [`Features::looks_geographic`] is the
//! guess for files that don't. What a reader left out or repaired is listed in
//! [`Features::notes`].
//!
//! Input is treated as hostile: [`Limits`] caps the features and coordinates a file may decode
//! into, a GeoJSON geometry collection may nest 16 deep, and damaged records are skipped and
//! counted instead of failing the whole file. The limits bound the decoded output, not the
//! parse: a GeoJSON document is parsed whole into a JSON tree before they apply, so its working
//! memory grows with the input. Callers that read untrusted files should cap the input size. Placing the features in a document (projection,
//! layers, labels, units) stays in each app.

pub mod dbf;
mod geojson;
mod shp;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

pub use geojson::sniff as sniff_geojson;
pub use shp::is_shapefile;

/// What went wrong reading a file.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The file is not of the format asked for, or is damaged beyond reading.
    #[error("{0}")]
    Format(String),
    /// The file holds more features or coordinates than [`Limits`] allow.
    #[error("GIS: more than {max} {what}")]
    LimitExceeded {
        /// What ran over: `features` or `coordinates`.
        what: &'static str,
        /// The limit.
        max: usize,
    },
}

/// Result of this crate's functions.
pub type Result<T> = std::result::Result<T, Error>;

/// Caps on how much geometry one file may decode into, checked while reading. They bound the
/// [`Features`] returned, not the parse: [`read_geojson`] parses the whole document before any
/// limit applies, and [`read_shapefile`] holds the input bytes it is given. Cap the input size
/// to bound memory.
/// `#[non_exhaustive]`: start from [`Limits::default`] and set the fields you change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Limits {
    /// Most features (shapefile records, GeoJSON features). Default 2 000 000.
    pub max_features: usize,
    /// Most coordinates over all features. Default 8 000 000.
    pub max_coords: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { max_features: 2_000_000, max_coords: 8_000_000 }
    }
}

/// A position: `x` and `y` as the file has them (longitude and latitude in a geographic system),
/// `z` the height or 0.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Coord {
    /// Easting or longitude.
    pub x: f64,
    /// Northing or latitude.
    pub y: f64,
    /// Height, 0 when the file has none.
    pub z: f64,
}

impl Coord {
    /// The origin.
    pub const ZERO: Coord = Coord { x: 0.0, y: 0.0, z: 0.0 };

    /// A position from its three coordinates.
    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Coord { x, y, z }
    }
}

/// A polygon: one outer ring and the holes in it, each without the closing vertex.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Polygon {
    /// The outer ring.
    pub outer: Vec<Coord>,
    /// The holes.
    pub holes: Vec<Vec<Coord>>,
}

/// One feature's geometry and attributes. A feature may hold several parts of each kind (a
/// GeoJSON geometry collection); a null or skipped shape is a feature with no geometry, so the
/// features of a shapefile stay in line with its attribute table.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Feature {
    /// Points.
    pub points: Vec<Coord>,
    /// Open lines, each with at least two distinct positions.
    pub lines: Vec<Vec<Coord>>,
    /// Polygons, each ring with at least three positions.
    pub polygons: Vec<Polygon>,
    /// The attributes as (name, value) text, in the file's order; empty and null values are left
    /// out.
    pub attrs: Vec<(String, String)>,
}

/// What a reader found: the features in file order, whether the file says its coordinates are
/// longitude/latitude, and what it left out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Features {
    /// The features, in file order.
    pub features: Vec<Feature>,
    /// `Some(true)` when the file names a geographic (longitude/latitude) system, `Some(false)`
    /// when it names another one, `None` when it names none. A `.prj` counts as geographic when
    /// its WKT is a geographic system; a GeoJSON `crs` only when it names CRS84 or EPSG 4326,
    /// so other longitude/latitude systems named there read as `Some(false)`.
    pub geographic: Option<bool>,
    /// What was left out or repaired, one sentence each.
    pub notes: Vec<String>,
}

impl Features {
    /// Every position of every feature: points, line vertices, outer rings and holes.
    pub fn coords(&self) -> impl Iterator<Item = &Coord> {
        self.features.iter().flat_map(|f| {
            f.points.iter().chain(f.lines.iter().flatten()).chain(f.polygons.iter().flat_map(|p| p.outer.iter().chain(p.holes.iter().flatten())))
        })
    }

    /// Whether there is at least one position and every one lies within ±180° / ±90°, the guess
    /// for longitude/latitude when the file doesn't say.
    pub fn looks_geographic(&self) -> bool {
        let mut any = false;
        for c in self.coords() {
            if !((-180.0..=180.0).contains(&c.x) && (-90.0..=90.0).contains(&c.y)) {
                return false;
            }
            any = true;
        }
        any
    }
}

/// A shapefile: its geometry (`shp`), attributes (`dbf`, matched to the shapes by record order;
/// records marked deleted leave their feature empty) and coordinate system (`prj`, WKT).
pub fn read_shapefile(shp: &[u8], dbf: Option<&[u8]>, prj: Option<&str>, limits: Limits) -> Result<Features> {
    let mut budget = Budget::new(limits);
    let mut src = shp::read(shp, &mut budget)?;
    match dbf {
        Some(bytes) => {
            let table = dbf::read(bytes, src.features.len())?;
            if table.records != src.features.len() {
                src.notes.push(format!(
                    "GIS: the attribute table has {} records for {} shapes; they were matched in order",
                    table.records,
                    src.features.len()
                ));
            }
            let mut deleted = 0usize;
            for ((f, row), gone) in src.features.iter_mut().zip(table.rows).zip(table.deleted) {
                if gone {
                    *f = Feature::default();
                    deleted += 1;
                } else {
                    f.attrs = row;
                }
            }
            if deleted > 0 {
                src.notes.push(format!("GIS: {deleted} shapes whose attribute records are marked deleted were left out"));
            }
            src.notes.extend(table.notes);
        }
        None => src.notes.push("GIS: no .dbf attribute table was found beside the shapefile, so no attributes were imported".into()),
    }
    src.geographic = prj.and_then(prj_is_geographic);
    Ok(src)
}

/// A GeoJSON document: a FeatureCollection, a Feature or a bare geometry.
pub fn read_geojson(bytes: &[u8], limits: Limits) -> Result<Features> {
    let mut budget = Budget::new(limits);
    geojson::read(bytes, &mut budget)
}

/// Whether a `.prj` WKT names a geographic (longitude/latitude) system: `GEOGCS` without
/// `PROJCS` (WKT 1) or `GEOGCRS` without `PROJCRS` (WKT 2). `None` when it names neither.
pub fn prj_is_geographic(wkt: &str) -> Option<bool> {
    let head = wkt.trim_start().trim_start_matches('\u{feff}').to_ascii_uppercase();
    if head.starts_with("PROJCS") || head.starts_with("PROJCRS") || head.starts_with("PROJECTEDCRS") {
        Some(false)
    } else if head.starts_with("GEOGCS") || head.starts_with("GEOGCRS") || head.starts_with("GEOGRAPHICCRS") {
        Some(true)
    } else {
        None
    }
}

/// Twice the signed area of a ring in the x/y plane, counter-clockwise positive.
pub fn area2(ring: &[Coord]) -> f64 {
    ring.iter().zip(ring.iter().cycle().skip(1)).map(|(a, b)| a.x * b.y - b.x * a.y).sum()
}

/// Features and coordinates left for one file.
struct Budget {
    limits: Limits,
    coords: usize,
    features: usize,
}

impl Budget {
    fn new(limits: Limits) -> Self {
        Budget { limits, coords: limits.max_coords, features: limits.max_features }
    }

    fn take_coords(&mut self, n: usize) -> Result<()> {
        self.coords = self.coords.checked_sub(n).ok_or(Error::LimitExceeded { what: "coordinates", max: self.limits.max_coords })?;
        Ok(())
    }

    fn take_feature(&mut self) -> Result<()> {
        self.features = self.features.checked_sub(1).ok_or(Error::LimitExceeded { what: "features", max: self.limits.max_features })?;
        Ok(())
    }
}

/// Counts of what a reader skipped, reported as one note.
#[derive(Default)]
struct Skipped(BTreeMap<&'static str, usize>);

impl Skipped {
    fn add(&mut self, what: &'static str) {
        *self.0.entry(what).or_default() += 1;
    }

    fn note(&self, format: &str) -> Option<String> {
        if self.0.is_empty() {
            return None;
        }
        let list: Vec<String> = self.0.iter().map(|(k, n)| format!("{n} {k}")).collect();
        Some(format!("GIS: {format}: left out {}", list.join(", ")))
    }
}
