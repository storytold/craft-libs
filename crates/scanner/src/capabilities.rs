use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use roxmltree::Node;

use crate::{ErrorKind, ScanError};

const SCAN: &str = "http://schemas.hp.com/imaging/escl/2011/05/03";
const PWG: &str = "http://www.pwg.org/schemas/2010/12/sm";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Source {
    #[cfg(target_os = "linux")]
    DeviceDefault,
    Glass,
    Feeder,
    Duplex,
    /// The feeder when it holds paper, else the glass. Offered when a scanner has both; each route checks the
    /// feeder as the scan starts.
    Auto,
    /// Both sides of the feeder's pages when it holds paper, else the glass. Offered when a scanner can scan both
    /// sides from its feeder and has a glass; checked as [`Source::Auto`] is.
    AutoDuplex,
}

impl Source {
    /// For an automatic source, the feeder source it scans when the feeder holds paper; `None` for any other.
    pub(crate) fn feeder_part(self) -> Option<Source> {
        match self {
            Self::Auto => Some(Self::Feeder),
            Self::AutoDuplex => Some(Self::Duplex),
            _ => None,
        }
    }
}

/// Whether a scan's pages were straightened. A feeder pulls sheets slightly crooked, so a feeder scan asks the scanner
/// or its driver to correct that where the route has a way to ask.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Deskew {
    /// Not a feeder scan, so nothing was asked.
    #[default]
    NotAsked,
    /// The scanner or its driver accepted the request to straighten the pages.
    Accepted,
    /// A feeder scan that could not ask: this route, scanner or driver offers no deskew. The pages are as fed.
    Unavailable,
    /// Straightening was not wanted, but the driver kept its own straightening on and would not turn it off: the
    /// pages may be straightened.
    StillOn,
    /// The hardware controls straightening and supplied no evidence for this acquisition.
    Unconfirmed,
}

impl Deskew {
    /// For a route with no way to ask: unavailable on a feeder scan, not asked otherwise.
    pub(crate) fn unavailable_for(feeder: bool) -> Self {
        if feeder { Self::Unavailable } else { Self::NotAsked }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Colour {
    #[cfg(target_os = "linux")]
    DeviceDefault,
    Colour,
    Gray,
    Mono,
}

impl Colour {
    fn wire(self) -> &'static str {
        match self {
            #[cfg(target_os = "linux")]
            Self::DeviceDefault => "",
            Self::Colour => "RGB24",
            Self::Gray => "Grayscale8",
            Self::Mono => "BlackAndWhite1",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Paper {
    Letter,
    A4,
    Legal,
    Full,
}

/// Scan an automatic source ([`Source::Auto`], [`Source::AutoDuplex`]) from the feeder, one or both sides, then from
/// the glass if the feeder proves empty before any page arrived. Any other source scans as asked, and any other
/// failure, such as a jam, is the scan's error. So is an empty feeder whose attempt already records a stop: the stop
/// was asked for, so no glass scan follows it, and the caller keeps that attempt's stop outcome.
pub(crate) fn feeder_then_glass<T>(source: Source, mut scan: impl FnMut(Source) -> Result<T, ScanError>) -> Result<T, ScanError> {
    let Some(feeder) = source.feeder_part() else { return scan(source) };
    match scan(feeder) {
        Err(error) if error.kind() == ErrorKind::FeederEmpty && error.stop_outcome().is_none() => scan(Source::Glass),
        other => other,
    }
}

impl Paper {
    pub(crate) fn dimensions(self, maximum: (u32, u32)) -> (u32, u32) {
        match self {
            Self::Letter => (2550, 3300),
            Self::A4 => (2480, 3508),
            Self::Legal => (2550, 4200),
            Self::Full => maximum,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Profile {
    pub(crate) mode: Source,
    pub(crate) min: (u32, u32),
    pub(crate) max: (u32, u32),
    pub(crate) colours: Vec<Colour>,
    /// The resolutions to offer: every value of a short range, samples of a long one.
    pub(crate) resolutions: Arc<[u32]>,
    /// Every advertised range in full, so a value between the samples (500 dpi in 100–1200) is still accepted.
    pub(crate) ranges: Arc<[DpiRange]>,
    /// The eSCL service that advertised this profile; `None` for a native driver's. A merged set
    /// (`Capabilities::include`) keeps each profile's own, so a ticket never mixes transports or services.
    pub(crate) escl: Option<Arc<Escl>>,
    /// Which native driver a native profile came from: 0 for a set's own, and a different number for each driver a
    /// merged set (`Capabilities::include`) took in, so an automatic scan pairs only one driver's glass and feeder.
    pub(crate) native_route: u32,
    /// Retain the unrounded driver limit for the same fixed-paper check as preparation.
    #[cfg(windows)]
    pub(crate) wia_area: Option<windows::Foundation::Size>,
    /// The profile came from a TWAIN driver, a separate native route from the system scanner API's.
    #[cfg(windows)]
    pub(crate) twain: bool,
}

/// The eSCL service a profile came from: its protocol version, and its address once a [`crate::Scanner`] read it.
#[derive(Debug)]
pub(crate) struct Escl {
    pub(crate) version: Arc<str>,
    /// The service's base address; `None` for capabilities parsed on their own, which any service may use.
    pub(crate) service: Option<Arc<str>>,
    pub(crate) peer: Option<std::net::SocketAddr>,
}

/// The square resolutions `first, first + stride, …, last` that both axes of an eSCL range allow.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct DpiRange {
    first: u32,
    last: u32,
    stride: u64,
}

/// The most pairs of long ranges (one per source) an automatic scan's offer looks at, and the most of those whose
/// spans meet that it intersects. A scanner advertises a few ranges; a hostile list of thousands would otherwise cost
/// the square of its length. Past either, [`Capabilities::resolutions_complete`] says the offer may be missing values.
/// The most profiles a capability reply may expand to (one per source, profile and colour mode). Real scanners
/// advertise a few dozen; the cap keeps a reply from costing more than its size suggests.
const MOST_PROFILES: usize = 4096;
/// The eSCL source blocks, each with the source its profiles are for.
const SOURCE_BLOCKS: [(&str, Source); 3] =
    [("PlatenInputCaps", Source::Glass), ("AdfSimplexInputCaps", Source::Feeder), ("AdfDuplexInputCaps", Source::Duplex)];

type ProfileBlocks<'a, 'i> = HashMap<roxmltree::NodeId, Vec<Node<'a, 'i>>>;

/// The setting profiles each source block holds, keyed by the block: a profile belongs to its nearest enclosing block
/// only, so a block nested in another is not walked again for the outer one. One pass over the document.
fn profiles_by_block<'a, 'i>(root: roxmltree::Node<'a, 'i>) -> Result<ProfileBlocks<'a, 'i>, ScanError> {
    let mut owned: HashMap<roxmltree::NodeId, Vec<roxmltree::Node<'a, 'i>>> = HashMap::new();
    let mut stack = vec![(root, None, false)];
    while let Some((node, block, inside)) = stack.pop() {
        let block = if SOURCE_BLOCKS.iter().any(|(name, _)| scan_node(node, name)) { Some(node.id()) } else { block };
        let profile = scan_node(node, "SettingProfile");
        if inside && profile {
            return Err("Nested scanner setting profiles are invalid.".into());
        }
        if let Some(block) = block
            && profile
        {
            owned.entry(block).or_default().push(node);
        }
        // Children go on in reverse, so they come off in document order.
        stack.extend(node.children().rev().map(|child| (child, block, inside || profile)));
    }
    Ok(owned)
}

const MAX_RANGE_PAIRS_SEEN: usize = 1 << 16;
const MAX_RANGE_PAIRS_MET: usize = 4096;
/// The most advertised values and ranges looked through to find which offered values both sources of an automatic
/// scan take.
const MAX_MEMBERSHIP_CHECKS: usize = 1 << 20;

impl DpiRange {
    /// The resolutions `first, first + stride, …, last`; `None` unless `0 < first <= last` and `stride > 0`.
    #[cfg(any(target_os = "linux", windows, test))]
    pub(crate) fn new(first: u32, last: u32, stride: u64) -> Option<Self> {
        (first > 0 && first <= last && stride > 0).then_some(Self { first, last, stride })
    }

    fn contains(self, dpi: u32) -> bool {
        (self.first..=self.last).contains(&dpi) && u64::from(dpi - self.first) % self.stride == 0
    }

    fn axis(self) -> Axis {
        Axis { min: self.first.into(), max: self.last.into(), step: self.stride.into() }
    }
}

impl Profile {
    fn accepts_dpi(&self, dpi: u32) -> bool {
        #[cfg(test)]
        DOMAIN_READS.with(|n| n.set(n.get() + 1));
        self.resolutions.contains(&dpi) || self.ranges.iter().any(|r| r.contains(dpi))
    }

    #[cfg(any(target_os = "linux", test))]
    pub(crate) fn region(&self, settings: Settings) -> Option<(u32, u32)> {
        if self.mode != settings.source || !self.colours.contains(&settings.colour) || !self.accepts_dpi(settings.dpi) {
            return None;
        }
        self.geometry(settings.paper)
    }

    fn geometry(&self, paper: Paper) -> Option<(u32, u32)> {
        let (w, h) = paper.dimensions(self.max);
        #[cfg(windows)]
        if let Some(area) = self.wia_area
            && paper != Paper::Full
        {
            crate::windows_scan::scan_region((w, h), area)?;
            return (w >= self.min.0 && h >= self.min.1).then_some((w.min(self.max.0), h.min(self.max.1)));
        }
        ((self.min.0..=self.max.0).contains(&w) && (self.min.1..=self.max.1).contains(&h)).then_some((w, h))
    }
}

#[derive(Eq, PartialEq, Hash)]
enum Route<'a> {
    /// A native driver, by its number in a merged set: on Windows, TWAIN and the system scanner API are also
    /// separate routes to one device.
    Native {
        driver: u32,
        twain: bool,
    },
    Service(&'a str, Option<std::net::SocketAddr>),
    Reply(*const Escl),
}

impl Profile {
    fn route(&self) -> Route<'_> {
        match &self.escl {
            #[cfg(windows)]
            None => Route::Native { driver: self.native_route, twain: self.twain },
            #[cfg(not(windows))]
            None => Route::Native { driver: self.native_route, twain: false },
            Some(e) => e.service.as_deref().map_or_else(|| Route::Reply(Arc::as_ptr(e)), |service| Route::Service(service, e.peer)),
        }
    }
}

#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Capabilities {
    pub model: String,
    pub(crate) profiles: Vec<Profile>,
}

#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct Settings {
    pub source: Source,
    pub dpi: u32,
    pub colour: Colour,
    pub paper: Paper,
    /// Ask a TWAIN or SANE driver to straighten a feeder's pages (on unless [`Settings::with_straightening`] turns it
    /// off). Off requests that the driver disable straightening. The driver may keep it enabled.
    pub straighten: bool,
}

impl Settings {
    pub fn new(source: Source, dpi: u32, colour: Colour, paper: Paper) -> Self {
        Self { source, dpi, colour, paper, straighten: true }
    }

    /// These settings, asking the driver to straighten a feeder's pages or not.
    pub fn with_straightening(self, straighten: bool) -> Self {
        Self { straighten, ..self }
    }

    /// These settings from another source, for a route resolving [`Source::Auto`].
    pub(crate) fn with_source(self, source: Source) -> Self {
        Self { source, ..self }
    }
}

fn scan_node(node: Node<'_, '_>, name: &str) -> bool {
    #[cfg(test)]
    if name == "SupportedResolutions" {
        GROUP_CHECKS.with(|checks| checks.set(checks.get() + 1));
    }
    node.has_tag_name((SCAN, name))
}

fn text<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.descendants().find(|n| scan_node(*n, name) || n.has_tag_name((PWG, name)))?.text().map(str::trim)
}

#[derive(Clone, Copy)]
struct Axis {
    min: i128,
    max: i128,
    step: i128,
}

impl Axis {
    fn read(range: Node<'_, '_>, name: &str) -> Option<Self> {
        let axis = range.children().find(|n| scan_node(*n, name))?;
        let child = |key: &str| axis.children().find(|n| scan_node(*n, key) || n.has_tag_name((PWG, key)));
        let min = child("Min")?.text()?.trim().parse::<u32>().ok()?;
        let max = child("Max")?.text()?.trim().parse::<u32>().ok()?;
        let step = match child("Step") {
            Some(step) => step.text()?.trim().parse::<u32>().ok()?,
            None => 1,
        };
        (min <= max && max > 0 && step > 0).then_some(Self { min: min.into(), max: max.into(), step: step.into() })
    }
}

// Return the common divisor and the coefficient of a in Bezout's identity.
fn gcd_coefficient(a: i128, b: i128) -> (i128, i128) {
    let (mut r, mut next, mut x, mut next_x) = (a, b, 1, 0);
    while next != 0 {
        let quotient = r / next;
        (r, next) = (next, r % next);
        (x, next_x) = (next_x, x - quotient * next_x);
    }
    (r, x)
}

/// The values `a` and `b` both allow, as `(first, last, stride)`; `None` when they share none.
fn overlap(a: Axis, b: Axis) -> Option<(i128, i128, i128)> {
    let (gcd, inverse) = gcd_coefficient(a.step, b.step);
    let offset = b.min - a.min;
    if offset % gcd != 0 {
        return None;
    }
    // The advertised fields are u32, and a kept range's stride is below its u32 span. i128 fits the products.
    let stride = a.step * (b.step / gcd);
    let base = a.min + a.step * ((offset / gcd * inverse).rem_euclid(b.step / gcd));
    let lo = a.min.max(b.min).max(1);
    let hi = a.max.min(b.max);
    let first = lo + (base - lo).rem_euclid(stride);
    (first <= hi).then(|| (first, hi - (hi - first) % stride, stride))
}

/// Whether `first, first + stride, …, last` is too long to offer whole.
fn long(first: i128, last: i128, stride: i128) -> bool {
    (last - first) / stride >= 32
}

/// The resolutions to offer from `first, first + stride, …, last`: every value of a short run; of a long one, its
/// ends and the common resolutions it holds.
fn offered(first: i128, last: i128, stride: i128, values: &mut Vec<u32>) {
    if long(first, last, stride) {
        values.extend([first as u32, last as u32]);
        for dpi in [75, 100, 150, 200, 240, 300, 400, 600, 1200, 2400, 4800] {
            if (first..=last).contains(&dpi) && (dpi - first) % stride == 0 {
                values.push(dpi as u32);
            }
        }
    } else {
        let mut dpi = first;
        while dpi <= last {
            values.push(dpi as u32);
            dpi += stride;
        }
    }
}

fn square_resolutions(range: Node<'_, '_>, values: &mut Vec<u32>, ranges: &mut Vec<DpiRange>) {
    let (Some(x), Some(y)) = (Axis::read(range, "XResolutionRange"), Axis::read(range, "YResolutionRange")) else { return };
    let Some((first, last, stride)) = overlap(x, y) else { return };
    if long(first, last, stride) {
        ranges.push(DpiRange { first: first as u32, last: last as u32, stride: stride as u64 });
    }
    offered(first, last, stride, values);
}

/// Whether the `SupportedResolutions` group `group` applies to `colour`: it names the colour, or names no colour and
/// so applies to every one.
fn group_applies(group: Node<'_, '_>, colour: Colour) -> bool {
    #[cfg(test)]
    GROUP_READS.with(|reads| reads.set(reads.get() + 1));
    let mut modes = group.children().filter(|m| scan_node(*m, "ColorMode")).peekable();
    modes.peek().is_none() || modes.any(|m| m.text().map(str::trim) == Some(colour.wire()))
}

#[cfg(test)]
thread_local! {
    pub(crate) static DOMAIN_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static GROUP_CHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static GROUP_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn profile_dpi(profile: Node<'_, '_>, colour: Colour) -> (Vec<u32>, Vec<DpiRange>) {
    // Keep the nearest group's applicability on the traversal stack. Deep wrappers are visited once,
    // even when they enclose many resolutions. Outside a group every colour applies.
    let mut values = Vec::new();
    let mut ranges = Vec::new();
    let mut stack = vec![(profile.children(), true)];
    while let Some((children, inherited)) = stack.last_mut() {
        let Some(node) = children.next() else {
            stack.pop();
            continue;
        };
        let applies = if scan_node(node, "SupportedResolutions") { group_applies(node, colour) } else { *inherited };
        if applies && scan_node(node, "DiscreteResolution") {
            let axis = |name: &str| node.children().find(|n| scan_node(*n, name) || n.has_tag_name((PWG, name)))?.text()?.trim().parse::<u32>().ok();
            if let Some(x) = axis("XResolution").filter(|&x| x > 0 && axis("YResolution") == Some(x)) {
                values.push(x);
            }
        } else if applies && scan_node(node, "ResolutionRange") {
            square_resolutions(node, &mut values, &mut ranges);
        }
        if node.has_children() {
            stack.push((node.children(), applies));
        }
    }
    values.sort_unstable();
    values.dedup();
    (values, ranges)
}

impl Capabilities {
    pub fn supports(&self, settings: Settings) -> bool {
        self.region(settings).is_some()
    }

    /// Add settings available through another transport for this same device.
    pub fn include(&mut self, other: &Self) {
        // Another driver's profiles keep a route of their own, apart from every driver this set already has, so an
        // automatic scan never pairs one driver's glass with another's feeder.
        let next = self.profiles.iter().filter(|p| p.escl.is_none()).map(|p| p.native_route.saturating_add(1)).max().unwrap_or(0);
        self.profiles.extend(other.profiles.iter().map(|p| {
            let mut p = p.clone();
            if p.escl.is_none() {
                p.native_route = p.native_route.saturating_add(next);
            }
            p
        }));
    }

    /// Mark every eSCL profile as advertised by the service at `service`, so a ticket for that service uses only them.
    #[cfg(test)]
    pub(crate) fn served_by(self, service: &str) -> Self {
        self.served_by_peer(service, None)
    }

    pub(crate) fn served_by_peer(mut self, service: &str, peer: Option<std::net::SocketAddr>) -> Self {
        let service: Arc<str> = service.into();
        for p in &mut self.profiles {
            if let Some(escl) = &p.escl {
                p.escl = Some(Arc::new(Escl { version: escl.version.clone(), service: Some(service.clone()), peer }));
            }
        }
        self
    }

    pub(crate) fn parse(xml: &str) -> Result<Self, ScanError> {
        let doc = roxmltree::Document::parse(xml).map_err(|e| format!("Invalid scanner capabilities: {e}"))?;
        let root = doc.root_element();
        if !scan_node(root, "ScannerCapabilities") {
            return Err("The device did not return eSCL scanner capabilities.".into());
        }
        let version: Arc<str> = text(root, "Version")
            .filter(|v| {
                v.len() <= 8
                    && v.split_once('.')
                        .is_some_and(|(a, b)| !a.is_empty() && !b.is_empty() && a.bytes().chain(b.bytes()).all(|c| c.is_ascii_digit()))
            })
            .ok_or("The scanner did not report a protocol version.")?
            .into();
        let escl = Arc::new(Escl { version, service: None, peer: None });
        let named: std::collections::BTreeMap<_, _> = root
            .descendants()
            .filter(|n| scan_node(*n, "SettingProfile"))
            .filter_map(|n| n.attribute("name").or_else(|| n.attribute("id")).map(|id| (id, n)))
            .collect();
        let mut parsed = HashMap::new();
        let mut profiles = Vec::new();
        let owned = profiles_by_block(root)?;
        for (name, mode) in SOURCE_BLOCKS {
            for source in root.descendants().filter(|n| scan_node(*n, name)) {
                let bound =
                    |key: &str| source.children().find(|n| scan_node(*n, key) || n.has_tag_name((PWG, key)))?.text()?.trim().parse::<u32>().ok();
                let (Some(width), Some(height)) = (bound("MaxWidth"), bound("MaxHeight")) else { continue };
                let min = (bound("MinWidth").unwrap_or(1), bound("MinHeight").unwrap_or(1));
                if width < min.0.max(1) || height < min.1.max(1) {
                    continue;
                }
                let mut seen = HashSet::new();
                for &profile in owned.get(&source.id()).into_iter().flatten() {
                    let profile = if let Some(id) = profile.attribute("ref") {
                        let Some(target) = named.get(id) else { continue };
                        *target
                    } else {
                        profile
                    };
                    if !seen.insert(profile.id()) {
                        continue;
                    }
                    let settings = parsed.entry(profile.id()).or_insert_with(|| {
                        let pdf = profile.descendants().any(|n| {
                            (n.has_tag_name((PWG, "DocumentFormat")) || scan_node(n, "DocumentFormatExt"))
                                && n.text().map(str::trim) == Some("application/pdf")
                        });
                        if !pdf {
                            return Vec::new();
                        }
                        [Colour::Colour, Colour::Gray, Colour::Mono]
                            .into_iter()
                            .filter(|c| profile.descendants().any(|n| scan_node(n, "ColorMode") && n.text().map(str::trim) == Some(c.wire())))
                            .filter_map(|colour| {
                                let (dpi, ranges) = profile_dpi(profile, colour);
                                (!dpi.is_empty()).then(|| (colour, Arc::<[u32]>::from(dpi), Arc::<[DpiRange]>::from(ranges)))
                            })
                            .collect()
                    });
                    if profiles.len() + settings.len() > MOST_PROFILES {
                        return Err(ScanError::new(ErrorKind::Limit, "The scanner's capabilities list more scan profiles than can be read."));
                    }
                    for (colour, dpi, ranges) in settings.iter() {
                        profiles.push(Profile {
                            mode,
                            min,
                            max: (width, height),
                            colours: vec![*colour],
                            resolutions: dpi.clone(),
                            ranges: ranges.clone(),
                            escl: Some(escl.clone()),
                            native_route: 0,
                            #[cfg(windows)]
                            wia_area: None,
                            #[cfg(windows)]
                            twain: false,
                        });
                    }
                }
            }
        }
        if profiles.is_empty() {
            return Err(ScanError::new(
                ErrorKind::Unsupported,
                "This scanner has no supported PDF scan profile with a reported resolution and scan area.",
            ));
        }
        Ok(Self { model: text(root, "MakeAndModel").unwrap_or("Network scanner").to_owned(), profiles })
    }

    fn paired(&self, feeder: Source, accepts: impl Fn(&Profile) -> bool) -> bool {
        let glass: HashSet<_> = self.profiles.iter().filter(|p| p.mode == Source::Glass && accepts(p)).map(Profile::route).collect();
        self.profiles.iter().any(|p| p.mode == feeder && glass.contains(&p.route()) && accepts(p))
    }

    fn automatic(&self, source: Source) -> bool {
        source.feeder_part().is_some_and(|part| self.paired(part, |_| true))
    }

    pub fn sources(&self) -> Vec<Source> {
        let mut sources: Vec<Source> = [
            Source::Glass,
            Source::Feeder,
            Source::Duplex,
            #[cfg(target_os = "linux")]
            Source::DeviceDefault,
        ]
        .into_iter()
        .filter(|s| self.profiles.iter().any(|p| p.mode == *s))
        .collect();
        sources.extend([Source::Auto, Source::AutoDuplex].into_iter().filter(|s| self.automatic(*s)));
        sources
    }

    /// An automatic source offers what both the glass and its feeder source offer, since either may scan.
    pub fn colours(&self, source: Source) -> Vec<Colour> {
        if let Some(part) = source.feeder_part() {
            return self.colours(Source::Glass).into_iter().filter(|c| self.paired(part, |p| p.colours.contains(c))).collect();
        }
        [
            Colour::Colour,
            Colour::Gray,
            Colour::Mono,
            #[cfg(target_os = "linux")]
            Colour::DeviceDefault,
        ]
        .into_iter()
        .filter(|c| self.profiles.iter().any(|p| p.mode == source && p.colours.contains(c)))
        .collect()
    }

    pub fn resolutions(&self, source: Source, colour: Colour) -> Vec<u32> {
        if let Some(part) = source.feeder_part() {
            return if self.automatic(source) { self.common_resolutions(part, colour).0 } else { Vec::new() };
        }
        // Profiles that share one advertised setting share its list: copy each list once.
        let mut lists = HashSet::new();
        let mut values: Vec<_> = self
            .profiles
            .iter()
            .filter(|p| p.mode == source && p.colours.contains(&colour) && lists.insert(Arc::as_ptr(&p.resolutions).cast::<u32>()))
            .flat_map(|p| p.resolutions.iter().copied())
            .collect();
        values.sort_unstable();
        values.dedup();
        values
    }

    /// The resolutions to offer for an automatic scan: those both the glass and `feeder` take, found from each
    /// source's full domain, not only from the samples each offers alone (a feeder's 500 dpi is inside a glass's
    /// 100–1200 in steps of 10, though not one of its samples).
    /// Whether [`Self::resolutions`] for this source and colour is the whole offer. Only an automatic source can fall
    /// short: when the scanner advertises so many resolution ranges that comparing the glass's with the feeder's
    /// passes this crate's limit, values both take may be missing from the list, which may then even be empty.
    pub fn resolutions_complete(&self, source: Source, colour: Colour) -> bool {
        match source.feeder_part() {
            Some(part) if self.automatic(source) => self.common_resolutions(part, colour).1,
            _ => true,
        }
    }

    /// The common resolutions, and whether the comparison stayed within its limits.
    fn common_resolutions(&self, feeder: Source, colour: Colour) -> (Vec<u32>, bool) {
        self.common_resolutions_within(feeder, colour, MAX_MEMBERSHIP_CHECKS)
    }

    /// [`Self::common_resolutions`], checking at most `budget` advertised values and ranges for whether one source's
    /// offered values lie in the other's domain.
    pub(crate) fn common_resolutions_within(&self, feeder: Source, colour: Colour, mut budget: usize) -> (Vec<u32>, bool) {
        // The budget is shared. Spend it in first-profile order so partial offers are stable.
        let mut positions = HashMap::new();
        let mut routes = Vec::new();
        for p in &self.profiles {
            let index = *positions.entry(p.route()).or_insert_with(|| {
                routes.push(Self { model: String::new(), profiles: Vec::new() });
                routes.len() - 1
            });
            routes[index].profiles.push(p.clone());
        }
        let mut values = Vec::new();
        let mut seen = 0;
        let mut met = 0;
        let mut complete = true;
        for route in &routes {
            if !route.paired(feeder, |p| p.colours.contains(&colour)) {
                continue;
            }
            let (common, whole) = route.route_common(feeder, colour, &mut budget, &mut seen, &mut met);
            values.extend(common);
            if !whole {
                complete = false;
                break;
            }
        }
        values.sort_unstable();
        values.dedup();
        (values, complete)
    }

    fn route_common(&self, feeder: Source, colour: Colour, budget: &mut usize, seen: &mut usize, met: &mut usize) -> (Vec<u32>, bool) {
        // A value either source offers, kept when the other source's domain also holds it. Each check costs the
        // values and ranges it looks through, so many ranges on both sides end the search instead of running long.
        let mut values = Vec::new();
        let mut complete = true;
        'values: for (from, to) in [(Source::Glass, feeder), (feeder, Source::Glass)] {
            // Profiles that share one advertised setting share its lists: each domain is looked through once, so
            // repeating a reference to it cannot spend the budget a value that domain takes needs.
            let mut lists = HashSet::new();
            let domain: Vec<&Profile> = self
                .profiles
                .iter()
                .filter(|p| p.mode == to && p.colours.contains(&colour))
                .filter(|p| lists.insert((Arc::as_ptr(&p.resolutions).cast::<u32>(), Arc::as_ptr(&p.ranges).cast::<DpiRange>())))
                .collect();
            for dpi in self.resolutions(from, colour) {
                for p in &domain {
                    let cost = p.resolutions.len() + p.ranges.len();
                    if cost > *budget {
                        complete = false;
                        break 'values;
                    }
                    *budget -= cost;
                    if p.accepts_dpi(dpi) {
                        values.push(dpi);
                        break;
                    }
                }
            }
        }
        if !complete {
            values.sort_unstable();
            values.dedup();
            return (values, false);
        }
        // Two long ranges may share values neither offers on its own: offer the samples of their overlap. Both lists
        // are sorted by first value, so only pairs whose spans meet are intersected, within the limits.
        let (glass, other) = (self.long_ranges(Source::Glass, colour), self.long_ranges(feeder, colour));

        'pairs: for a in &glass {
            for b in other.iter().take_while(|b| b.first <= a.last) {
                *seen += 1;
                if b.last >= a.first {
                    *met += 1;
                }
                if *seen > MAX_RANGE_PAIRS_SEEN || *met > MAX_RANGE_PAIRS_MET {
                    complete = false;
                    break 'pairs;
                }
                if b.last >= a.first
                    && let Some((first, last, stride)) = overlap(a.axis(), b.axis())
                {
                    offered(first, last, stride, &mut values);
                }
            }
        }
        values.sort_unstable();
        values.dedup();
        (values, complete)
    }

    /// The distinct long ranges a source advertises in a colour mode, sorted by their first value.
    pub(crate) fn long_ranges(&self, source: Source, colour: Colour) -> Vec<DpiRange> {
        let mut ranges: Vec<DpiRange> = self.range_lists(source, colour).into_iter().flat_map(|list| list.iter().copied()).collect();
        // Distinct lists may still hold equal ranges.
        ranges.sort_unstable();
        ranges.dedup();
        ranges
    }

    /// The range lists of a source in a colour mode, each once: profiles that share one advertised setting share its
    /// list, which is then copied only once.
    pub(crate) fn range_lists(&self, source: Source, colour: Colour) -> Vec<&Arc<[DpiRange]>> {
        let mut lists = HashSet::new();
        self.profiles
            .iter()
            .filter(|p| p.mode == source && p.colours.contains(&colour) && lists.insert(Arc::as_ptr(&p.ranges).cast::<DpiRange>()))
            .map(|p| &p.ranges)
            .collect()
    }

    // Shared resolution lists need one membership check per query. Scan areas remain profile-specific.
    fn region_check(s: Settings) -> impl FnMut(&Profile) -> Option<(u32, u32)> {
        let mut checked = HashMap::new();
        move |p| {
            if !p.colours.contains(&s.colour) {
                return None;
            }
            let key = (Arc::as_ptr(&p.resolutions).cast::<u32>(), Arc::as_ptr(&p.ranges).cast::<DpiRange>());
            if !*checked.entry(key).or_insert_with(|| p.accepts_dpi(s.dpi)) {
                return None;
            }
            p.geometry(s.paper)
        }
    }

    fn region(&self, s: Settings) -> Option<(u32, u32)> {
        let mut region = Self::region_check(s);
        // An automatic scan goes to one route, which must take the settings on its glass and on its feeder.
        if let Some(part) = s.source.feeder_part() {
            let routes: HashSet<_> = self.profiles.iter().filter(|p| p.mode == Source::Glass && region(p).is_some()).map(Profile::route).collect();
            return self.profiles.iter().filter(|p| p.mode == part && routes.contains(&p.route())).find_map(region);
        }
        self.profiles.iter().filter(|p| p.mode == s.source).find_map(region)
    }

    pub fn papers(&self, source: Source, colour: Colour, dpi: u32) -> Vec<Paper> {
        [Paper::Letter, Paper::A4, Paper::Legal, Paper::Full]
            .into_iter()
            .filter(|paper| self.region(Settings { source, colour, dpi, paper: *paper, straighten: true }).is_some())
            .collect()
    }

    /// The eSCL ticket for `s`, from any eSCL profile.
    #[cfg(test)]
    pub(crate) fn ticket(&self, s: Settings) -> Result<String, ScanError> {
        self.ticket_where(s, |_| true)
    }

    /// A merged capability set cannot authorize a choice between different scanners behind one URL.
    pub(crate) fn peer_for(&self, service: &str) -> Result<Option<std::net::SocketAddr>, ScanError> {
        let mut peers = self.profiles.iter().filter_map(|p| p.escl.as_ref()).filter(|e| e.service.as_deref() == Some(service)).filter_map(|e| e.peer);
        let peer = peers.next();
        if peers.any(|other| Some(other) != peer) {
            return Err(ScanError::new(
                ErrorKind::Address,
                "Different scanners supplied these settings. Refresh the scanner and confirm the settings again.",
            ));
        }
        Ok(peer)
    }

    /// The eSCL ticket for `s` to send to the service at `service`, from its own profiles only: a merged set may hold
    /// another service's, which may take settings this one does not.
    pub(crate) fn ticket_for(&self, s: Settings, service: &str) -> Result<String, ScanError> {
        self.ticket_where(s, |escl| escl.service.as_deref().is_none_or(|own| own == service))
    }

    fn ticket_where(&self, s: Settings, from: impl Fn(&Escl) -> bool) -> Result<String, ScanError> {
        #[cfg(target_os = "linux")]
        if s.source == Source::DeviceDefault || s.colour == Colour::DeviceDefault {
            return Err(ScanError::new(ErrorKind::Unsupported, "The eSCL scan ticket needs an advertised source and colour mode."));
        }
        let mut region = Self::region_check(s);
        // Only an eSCL profile can back an eSCL ticket, with the version of the service that advertised it.
        let (version, (w, h)) = self
            .profiles
            .iter()
            .filter(|p| p.mode == s.source)
            .find_map(|p| Some((p.escl.as_deref().filter(|escl| from(escl))?.version.as_ref(), region(p)?)))
            .ok_or_else(|| ScanError::new(ErrorKind::Unsupported, "The scanner does not support that combination of settings."))?;
        let input = if s.source == Source::Glass { "Platen" } else { "Feeder" };
        let duplex = match s.source {
            #[cfg(target_os = "linux")]
            Source::DeviceDefault => return Err(ScanError::new(ErrorKind::Unsupported, "The eSCL scan ticket needs an advertised source.")),
            Source::Glass => "",
            Source::Feeder => "<scan:Duplex>false</scan:Duplex>",
            Source::Duplex => "<scan:Duplex>true</scan:Duplex>",
            Source::Auto | Source::AutoDuplex => {
                return Err(ScanError::new(ErrorKind::Unsupported, "Choose the glass or the feeder before writing an eSCL ticket."));
            }
        };
        let (dpi, colour) = (s.dpi, s.colour.wire());
        Ok(format!(
            r#"<scan:ScanSettings xmlns:scan="{SCAN}" xmlns:escl="{SCAN}" xmlns:pwg="{PWG}"><pwg:Version>{version}</pwg:Version><pwg:ScanRegions><pwg:ScanRegion><pwg:Height>{h}</pwg:Height><pwg:ContentRegionUnits>escl:ThreeHundredthsOfInches</pwg:ContentRegionUnits><pwg:Width>{w}</pwg:Width><pwg:XOffset>0</pwg:XOffset><pwg:YOffset>0</pwg:YOffset></pwg:ScanRegion></pwg:ScanRegions><pwg:DocumentFormat>application/pdf</pwg:DocumentFormat><scan:DocumentFormatExt>application/pdf</scan:DocumentFormatExt><scan:ColorMode>{colour}</scan:ColorMode><scan:XResolution>{dpi}</scan:XResolution><scan:YResolution>{dpi}</scan:YResolution><pwg:InputSource>{input}</pwg:InputSource>{duplex}</scan:ScanSettings>"#
        ))
    }
}

#[cfg(test)]
mod range_tests {
    use super::*;

    #[test]
    fn axis_bounds_cannot_come_from_another_entry() {
        for (fields, valid) in [
            ("<Min>100</Min><Max>300</Max><Inner><Step>2</Step></Inner>", true),
            ("<Inner><Min>100</Min></Inner><Max>300</Max>", false),
            ("<Min>100</Min><Inner><Max>300</Max></Inner>", false),
        ] {
            let xml = format!(
                r#"<ResolutionRange xmlns="http://schemas.hp.com/imaging/escl/2011/05/03"><XResolutionRange>{fields}</XResolutionRange></ResolutionRange>"#
            );
            let doc = roxmltree::Document::parse(&xml).unwrap();
            assert_eq!(Axis::read(doc.root_element(), "XResolutionRange").map(|a| a.step), valid.then_some(1));
        }
    }
}
