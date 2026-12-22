//! Writing a package for an older IDML version.
//!
//! [`for_version`] takes a package's parts as they are written for the current version and gives
//! them for an [`ExportVersion`]: every part says that version, what the version doesn't have is
//! left out, and no reference points at something left out. [`features`] is the table it goes by.
//!
//! The table holds what a published document dates. A name it lacks counts as part of
//! the oldest version, so it is always written.

use std::collections::{BTreeSet, HashSet};
use std::fmt;

use craft_xml::{El, Node};

use crate::model::GraphicKind;
use crate::{DOM_VERSION, Props, designmap_xml_with_pi};

/// An IDML version a package can be written for, oldest first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum ExportVersion {
    /// The oldest IDML there is.
    V6_0,
    V8_0,
    V10_0,
    V12_0,
    V14_0,
    /// The current version, [`DOM_VERSION`].
    #[default]
    V16_0,
}

impl ExportVersion {
    /// Every version, oldest first.
    pub const ALL: &'static [ExportVersion] =
        &[ExportVersion::V6_0, ExportVersion::V8_0, ExportVersion::V10_0, ExportVersion::V12_0, ExportVersion::V14_0, ExportVersion::V16_0];

    /// The version as `DOMVersion` spells it (`14.0`).
    pub const fn as_str(self) -> &'static str {
        match self {
            ExportVersion::V6_0 => "6.0",
            ExportVersion::V8_0 => "8.0",
            ExportVersion::V10_0 => "10.0",
            ExportVersion::V12_0 => "12.0",
            ExportVersion::V14_0 => "14.0",
            ExportVersion::V16_0 => DOM_VERSION,
        }
    }

    /// The version [`ExportVersion::as_str`] spells `s`; `None` for any other text.
    pub fn parse(s: &str) -> Option<ExportVersion> {
        ExportVersion::ALL.iter().copied().find(|v| v.as_str() == s)
    }
}

impl fmt::Display for ExportVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Names of the format that came with one feature.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Feature {
    /// What the names are for, in English, to name in a message.
    pub label: &'static str,
    /// The oldest [`ExportVersion`] that has the feature. One introduced after 14.0 has
    /// [`ExportVersion::V16_0`]: only the current version is written with it.
    pub since: ExportVersion,
    names: &'static [Name],
    off: Off,
}

/// A property here is an attribute or a child of `<Properties>`, as in [`Props`]; its owner is the
/// element it is on, or `None` for any element.
#[derive(Debug, PartialEq, Eq)]
enum Name {
    Element(&'static str),
    Property(Option<&'static str>, &'static str),
    /// Every property whose name starts so.
    Family(Option<&'static str>, &'static str),
}

/// When an element that has names of a feature doesn't use it.
#[derive(Debug, PartialEq, Eq)]
enum Off {
    Never,
    /// It states at least one of these properties, and each one it states has this value.
    Stated(&'static [(&'static str, &'static str)]),
    /// It isn't a cell that shows a graphic, and doesn't state that it clips one: a text cell or
    /// a cell style can hold the options of a graphic cell without being one.
    NotGraphicCell,
}

impl Off {
    fn holds(&self, el: &El) -> bool {
        match self {
            Off::Never => false,
            Off::Stated(values) => {
                let mut stated = values.iter().filter_map(|(key, off)| el.value(key).map(|v| v == *off)).peekable();
                stated.peek().is_some() && stated.all(|off| off)
            }
            Off::NotGraphicCell => el.boolean("ClipContentToGraphicCell") != Some(true) && !is_graphic_cell(el),
        }
    }
}

/// Is `el` a cell with a graphic in it? No attribute this crate knows marks a graphic cell, so a
/// text cell with a graphic anchored in its text counts too. A graphic in a nested table doesn't.
fn is_graphic_cell(el: &El) -> bool {
    if el.local() != "Cell" {
        return false;
    }
    let mut open = vec![el];
    while let Some(el) = open.pop() {
        for child in el.elements().filter(|e| e.local() != "Table") {
            if GraphicKind::of(child.local()).is_some() {
                return true;
            }
            open.push(child);
        }
    }
    false
}

impl Feature {
    fn has_element(&self, element: &str) -> bool {
        self.names.iter().any(|n| matches!(n, Name::Element(e) if *e == element))
    }

    fn has_property(&self, owner: &str, property: &str) -> bool {
        self.names.iter().any(|n| match n {
            Name::Element(_) => false,
            Name::Property(on, name) => on.is_none_or(|on| on == owner) && *name == property,
            Name::Family(on, prefix) => on.is_none_or(|on| on == owner) && property.starts_with(prefix),
        })
    }

    fn may_be_on(&self, owner: &str) -> bool {
        self.names.iter().any(|n| match n {
            Name::Element(_) => false,
            Name::Property(on, _) | Name::Family(on, _) => on.is_none_or(|on| on == owner),
        })
    }
}

// Each entry's comment names its source: the public InDesign help (unless it says otherwise, the
// November 2019 edition of the PDF manual), other documents of the vendor, or the "InDesign New
// Features Guide" by James Wamser, a third-party compilation of the vendor's new-features
// documents, which also gives the releases their version numbers. An entry that rests on that
// compilation alone says "guide only". A release between two listed versions gives the next one.
//
// Date a new entry the same way; leave out a name no source dates. These are left out, so they are
// written for 6.0 too:
// - `KeepRuleAboveInFrame`, a row's `MaximumHeight` and `ClipContentToTextCell`: they exist by 7.0,
//   and no source says whether they are older.
// - A page's `GeometricBounds` and `ItemTransform`: pages of different sizes came with 7.0, but a
//   page without its bounds is not safe to write.
static FEATURES: &[Feature] = &[
    // CS5 "What's New" and the CS5 user manual: 7.0, for this and the next.
    Feature {
        label: "paragraphs that span or split columns",
        since: ExportVersion::V8_0,
        names: &[
            Name::Property(None, "SpanColumnType"),
            Name::Property(None, "SpanSplitColumnCount"),
            Name::Property(None, "SpanColumnMinSpaceBefore"),
            Name::Property(None, "SpanColumnMinSpaceAfter"),
            Name::Property(None, "SplitColumnInsideGutter"),
            Name::Property(None, "SplitColumnOutsideGutter"),
        ],
        off: Off::Stated(&[("SpanColumnType", "SingleColumn")]),
    },
    Feature {
        label: "options for each corner",
        since: ExportVersion::V8_0,
        names: &[
            Name::Property(None, "TopLeftCornerOption"),
            Name::Property(None, "TopLeftCornerRadius"),
            Name::Property(None, "TopRightCornerOption"),
            Name::Property(None, "TopRightCornerRadius"),
            Name::Property(None, "BottomLeftCornerOption"),
            Name::Property(None, "BottomLeftCornerRadius"),
            Name::Property(None, "BottomRightCornerOption"),
            Name::Property(None, "BottomRightCornerRadius"),
        ],
        off: Off::Stated(&[
            ("TopLeftCornerOption", "None"),
            ("TopRightCornerOption", "None"),
            ("BottomLeftCornerOption", "None"),
            ("BottomRightCornerOption", "None"),
        ]),
    },
    // Guide only, 7.0, for this and the next.
    Feature {
        label: "balanced columns",
        since: ExportVersion::V8_0,
        names: &[Name::Property(Some("TextFramePreference"), "VerticalBalanceColumns")],
        off: Off::Stated(&[("VerticalBalanceColumns", "false")]),
    },
    Feature {
        label: "keep with previous",
        since: ExportVersion::V8_0,
        names: &[Name::Property(None, "KeepWithPrevious")],
        off: Off::Stated(&[("KeepWithPrevious", "false")]),
    },
    // CS5 "What's New": 7.0. A change with text in it raises the version instead of being left out.
    Feature {
        label: "tracked changes",
        since: ExportVersion::V8_0,
        names: &[Name::Element("Change"), Name::Property(Some("Story"), "TrackChanges")],
        off: Off::Stated(&[("TrackChanges", "false")]),
    },
    // The CS5 user manual: 7.5, for this and the next.
    Feature { label: "object export options", since: ExportVersion::V8_0, names: &[Name::Element("ObjectExportOption")], off: Off::Never },
    Feature {
        label: "EPUB splits at a paragraph style",
        since: ExportVersion::V8_0,
        names: &[Name::Property(Some("ParagraphStyle"), "SplitDocument")],
        off: Off::Stated(&[("SplitDocument", "false")]),
    },
    // "Map styles to export tags": CS5.5 and later.
    Feature { label: "export tags of styles", since: ExportVersion::V8_0, names: &[Name::Element("StyleExportTagMap")], off: Off::Never },
    // "New Document options": CS6 and later.
    Feature {
        label: "primary text frame",
        since: ExportVersion::V8_0,
        names: &[Name::Property(Some("DocumentPreference"), "CreatePrimaryTextFrame")],
        off: Off::Stated(&[("CreatePrimaryTextFrame", "false")]),
    },
    // "Text Frame fitting options": CS6 and later, for both this and the next.
    Feature {
        label: "flexible column width",
        since: ExportVersion::V8_0,
        names: &[Name::Property(Some("TextFramePreference"), "UseFlexibleColumnWidth")],
        off: Off::Stated(&[("UseFlexibleColumnWidth", "false")]),
    },
    Feature {
        label: "text frame auto-sizing",
        since: ExportVersion::V8_0,
        names: &[
            Name::Family(Some("TextFramePreference"), "AutoSizing"),
            Name::Property(Some("TextFramePreference"), "UseMinimumHeightForAutoSizing"),
            Name::Property(Some("TextFramePreference"), "MinimumHeightForAutoSizing"),
            Name::Property(Some("TextFramePreference"), "UseMinimumWidthForAutoSizing"),
            Name::Property(Some("TextFramePreference"), "MinimumWidthForAutoSizing"),
            Name::Property(Some("TextFramePreference"), "UseNoLineBreaksForAutoSizing"),
        ],
        off: Off::Stated(&[("AutoSizingType", "Off")]),
    },
    // "Liquid layouts and Alternate layouts": CS6 and later, for this and the next two.
    Feature {
        label: "liquid page rules",
        since: ExportVersion::V8_0,
        names: &[Name::Property(Some("Page"), "LayoutRule")],
        off: Off::Stated(&[("LayoutRule", "Off")]),
    },
    Feature {
        label: "liquid guides",
        since: ExportVersion::V8_0,
        names: &[Name::Property(Some("Guide"), "GuideType")],
        off: Off::Stated(&[("GuideType", "Ruler")]),
    },
    Feature {
        label: "alternate layouts",
        since: ExportVersion::V8_0,
        names: &[Name::Property(Some("Section"), "AlternateLayout"), Name::Property(Some("Section"), "AlternateLayoutLength")],
        off: Off::Never,
    },
    // Guide only, 10.0. The root group lists every swatch, so it says nothing of groups in use.
    Feature {
        label: "colour groups",
        since: ExportVersion::V10_0,
        names: &[Name::Element("ColorGroup"), Name::Element("ColorGroupSwatch")],
        off: Off::Stated(&[("IsRootColorGroup", "true")]),
    },
    // The CC 2015 manual: 11.0, for this and the next.
    Feature {
        label: "paragraph shading",
        since: ExportVersion::V12_0,
        names: &[Name::Family(None, "ParagraphShading")],
        off: Off::Stated(&[("ParagraphShadingOn", "false")]),
    },
    Feature {
        label: "graphic cells",
        since: ExportVersion::V12_0,
        names: &[
            Name::Property(None, "ClipContentToGraphicCell"),
            Name::Property(None, "GraphicTopInset"),
            Name::Property(None, "GraphicLeftInset"),
            Name::Property(None, "GraphicBottomInset"),
            Name::Property(None, "GraphicRightInset"),
        ],
        off: Off::NotGraphicCell,
    },
    // "Make all footnotes span across columns": on in new documents of CC 2017, off in documents
    // of earlier versions.
    Feature {
        label: "footnotes that span columns",
        since: ExportVersion::V12_0,
        names: &[Name::Property(Some("FootnoteOption"), "EnableStraddling")],
        off: Off::Stated(&[("EnableStraddling", "false")]),
    },
    // "What's New in InDesign" (and, for this one, the October 2017 release announcement): new in
    // the October 2017 release, 13.0, for this and the next.
    Feature { label: "endnotes", since: ExportVersion::V14_0, names: &[Name::Element("EndnoteRange")], off: Off::Never },
    Feature {
        label: "paragraph borders",
        since: ExportVersion::V14_0,
        names: &[Name::Family(None, "ParagraphBorder")],
        off: Off::Stated(&[("ParagraphBorderOn", "false")]),
    },
    // "What's New in InDesign": new in the March 2018 release.
    Feature {
        label: "merged paragraph borders and shading",
        since: ExportVersion::V14_0,
        names: &[Name::Property(None, "MergeConsecutiveParaBorders")],
        off: Off::Stated(&[("MergeConsecutiveParaBorders", "false")]),
    },
    // Guide only, 14.0.
    Feature {
        label: "spacing between paragraphs of one style",
        since: ExportVersion::V14_0,
        names: &[Name::Property(None, "SameParaStyleSpacing")],
        off: Off::Stated(&[("SameParaStyleSpacing", "Nothing")]),
    },
    // "What's new in InDesign": the November 2019 release (15.0), for this and the next.
    Feature { label: "SVG graphics", since: ExportVersion::V16_0, names: &[Name::Element("SVG")], off: Off::Never },
    Feature {
        label: "column rules",
        since: ExportVersion::V16_0,
        names: &[Name::Family(Some("TextFramePreference"), "ColumnRule")],
        off: Off::Stated(&[("ColumnRuleOverride", "false")]),
    },
    // Release notes, version 21.5: header columns and captions in the table setup.
    Feature {
        label: "table header columns",
        since: ExportVersion::V16_0,
        names: &[Name::Property(Some("Table"), "NumHeaderColumns"), Name::Property(Some("Table"), "HeaderColumnsPosition")],
        off: Off::Never,
    },
    Feature {
        label: "table captions",
        since: ExportVersion::V16_0,
        names: &[Name::Property(Some("Table"), "CaptionParagraphCount"), Name::Property(Some("Table"), "CaptionPosition")],
        off: Off::Never,
    },
];

/// The features introduced after the oldest version, oldest first.
pub fn features() -> &'static [Feature] {
    FEATURES
}

/// The oldest version that has the element `name` (without a prefix).
pub fn element_since(name: &str) -> ExportVersion {
    FEATURES.iter().find(|f| f.has_element(name)).map_or(ExportVersion::V6_0, |f| f.since)
}

/// The oldest version that has `property` on the element `owner`, written as an attribute or as a
/// child of `<Properties>`.
pub fn property_since(owner: &str, property: &str) -> ExportVersion {
    FEATURES.iter().find(|f| f.has_property(owner, property)).map_or(ExportVersion::V6_0, |f| f.since)
}

/// What [`for_version`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct VersionReport {
    /// The version asked for.
    pub target: ExportVersion,
    /// The version the parts are for: `target`, or later when something in [`raised`] needs it.
    ///
    /// [`raised`]: VersionReport::raised
    pub written: ExportVersion,
    /// What was left out, one entry per feature in the order of [`features`].
    pub dropped: Vec<Dropped>,
    /// References removed because what they pointed at was left out.
    pub references: usize,
    /// What could not be left out of `target` without losing text, so raised the version.
    pub raised: Vec<Raised>,
}

/// A feature that was left out.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Dropped {
    pub feature: &'static Feature,
    /// The names of the elements and properties left out.
    pub names: BTreeSet<String>,
    /// Elements left out, and elements that lost a property.
    pub count: usize,
    /// Those of `count` that used the feature. Writers state many properties with the value that
    /// turns the feature off; leaving those out loses nothing.
    pub used: usize,
}

/// A feature whose elements hold text, so the version was raised to one that has it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Raised {
    pub feature: &'static Feature,
    /// Elements that hold text.
    pub count: usize,
}

/// `parts`, written for the current version, as parts for `target`. `N` is whatever the caller
/// knows a part by, such as its name in the package.
///
/// - The root of every IDML part gets the version as its `DOMVersion`, one that has none included.
///   A part that isn't IDML (`META-INF/container.xml`) comes back unchanged.
/// - An element newer than the version is left out with its contents, and so is a newer property,
///   as an attribute or in `<Properties>`.
/// - A newer element that holds text, or shows a story, is kept: the version is raised to the
///   oldest that has it, and [`VersionReport::raised`] says so. A story's text is
///   never left out.
/// - Typed text outside stories, such as an object's alternative text, goes with the feature it
///   belongs to. [`Dropped::used`] says how many elements used a feature that was left out: warn
///   about those.
/// - A reference to an element left out is removed, in whichever part it is; a list of references
///   keeps the others. In an `OverrideList` the pair of a parent item left out goes, and a local
///   copy left out becomes `n`, which is how the format says there is none.
///
/// Parts for the current version, asked for or raised to, come back unchanged. Write the
/// designmap with [`designmap_xml_for`], whose processing instruction names the version too.
pub fn for_version<N>(mut parts: Vec<(N, El)>, target: ExportVersion) -> (Vec<(N, El)>, VersionReport) {
    let raised = text_holders(&parts, target);
    let written = raised.iter().map(|r| r.feature.since).fold(target, ExportVersion::max);
    let mut report = VersionReport { target, written, dropped: Vec::new(), references: 0, raised };
    if written == ExportVersion::default() {
        return (parts, report);
    }
    let mut dropped: Vec<Dropped> =
        FEATURES.iter().filter(|f| f.since > written).map(|feature| Dropped { feature, names: BTreeSet::new(), count: 0, used: 0 }).collect();
    let mut gone = HashSet::new();
    for (_, root) in &mut parts {
        if is_idml_part(root) {
            root.set_attr("DOMVersion", written);
            drop_newer(root, &mut dropped, &mut gone);
        }
    }
    dropped.retain(|d| d.count > 0);
    report.dropped = dropped;
    if !gone.is_empty() {
        let ids = Ids::new(gone, &parts);
        report.references = parts.iter_mut().map(|(_, root)| if is_idml_part(root) { ids.unlink(root) } else { 0 }).sum();
    }
    (parts, report)
}

/// `designmap.xml` as bytes for `version`: [`crate::designmap_xml`] with the version in its
/// `<?aid …?>` instruction.
pub fn designmap_xml_for(root: &El, version: ExportVersion) -> Vec<u8> {
    let pi = format!("<?aid style=\"50\" type=\"document\" readerVersion=\"6.0\" featureSet=\"257\" product=\"{version}(1)\" ?>");
    designmap_xml_with_pi(root, &pi)
}

fn is_idml_part(root: &El) -> bool {
    root.prefix() == "idPkg" || root.name == "Document" || root.has_attr("DOMVersion")
}

/// `el` and everything in it.
fn with_descendants(el: &El) -> impl Iterator<Item = &El> {
    std::iter::once(el).chain(el.descendants())
}

/// The features newer than `target` that can't be left out. A part's root can't be left out
/// either, whatever it holds.
fn text_holders<N>(parts: &[(N, El)], target: ExportVersion) -> Vec<Raised> {
    let mut raised: Vec<Raised> = FEATURES.iter().filter(|f| f.since > target).map(|feature| Raised { feature, count: 0 }).collect();
    if !raised.is_empty() {
        for (_, root) in parts.iter().filter(|(_, root)| is_idml_part(root)) {
            for el in with_descendants(root) {
                if let Some(r) = raised.iter_mut().find(|r| r.feature.has_element(el.local()))
                    && (std::ptr::eq(el, root) || holds_text(el))
                {
                    r.count += 1;
                }
            }
        }
    }
    raised.retain(|r| r.count > 0);
    raised
}

/// Is there story text in `el`, or a frame that shows a story?
fn holds_text(el: &El) -> bool {
    with_descendants(el).any(|e| match e.local() {
        "Content" => !e.children.is_empty(),
        "Br" | "TextVariableInstance" => true,
        _ => e.attr("ParentStory").is_some_and(|story| story != "n"),
    })
}

/// Takes what `dropped` lists out of `root`, and puts the `Self` of each element taken into `gone`.
fn drop_newer(root: &mut El, dropped: &mut [Dropped], gone: &mut HashSet<String>) {
    let mut open = vec![root];
    while let Some(el) = open.pop() {
        el.children.retain(|n| {
            let Node::El(child) = n else { return true };
            if !dropped.iter().any(|d| d.feature.has_element(child.local())) {
                return true;
            }
            for e in with_descendants(child) {
                gone.extend(e.attr("Self").map(str::to_string));
                if let Some(d) = dropped.iter_mut().find(|d| d.feature.has_element(e.local())) {
                    // What is in an element of the feature is off with it.
                    let off = if d.feature.has_element(child.local()) { d.feature.off.holds(child) } else { d.feature.off.holds(e) };
                    d.names.insert(e.local().to_string());
                    d.count += 1;
                    d.used += usize::from(!off);
                }
            }
            false
        });
        for d in dropped.iter_mut() {
            drop_properties(el, d);
        }
        open.extend(el.elements_mut());
    }
}

/// Takes the properties of one feature off `el`, in both spellings.
fn drop_properties(el: &mut El, dropped: &mut Dropped) {
    let feature = dropped.feature;
    if !feature.may_be_on(el.local()) {
        return;
    }
    let off = feature.off.holds(el);
    let El { name, attrs, children } = el;
    let owner = name.rsplit_once(':').map_or(name.as_str(), |(_, local)| local);
    let mut names = Vec::new();
    attrs.retain(|(key, _)| keep_property(feature, owner, key, &mut names));
    let in_attrs = names.len();
    for n in children.iter_mut() {
        if let Node::El(props) = n
            && props.local() == "Properties"
        {
            props.children.retain(|p| match p {
                Node::El(p) => keep_property(feature, owner, p.local(), &mut names),
                _ => true,
            });
        }
    }
    if names.len() > in_attrs {
        children.retain(|n| !matches!(n, Node::El(p) if p.local() == "Properties" && p.elements().next().is_none()));
    }
    if !names.is_empty() {
        dropped.names.extend(names);
        dropped.count += 1;
        dropped.used += usize::from(!off);
    }
}

/// Is `key` not one of the feature's properties? One that is goes into `names`.
fn keep_property(feature: &Feature, owner: &str, key: &str, names: &mut Vec<String>) -> bool {
    let keep = !feature.has_property(owner, key);
    if !keep {
        names.push(key.to_string());
    }
    keep
}

/// Attributes holding what a user typed, or an element's own id: equal to an id only by chance.
const NOT_REFERENCES: &[&str] = &[
    "Self",
    "Name",
    "NamePrefix",
    "BaseName",
    "Key",
    "Value",
    "Marker",
    "SectionPrefix",
    "AlternateLayout",
    "StoryTitle",
    "Title",
    "CustomAltText",
    "ResultText",
    "TextBefore",
    "TextAfter",
    "Contents",
    "SortOrder",
];

/// Attributes that are lists of ids, even when the package lacks some of them. Any other value is
/// a list only if every id in it is known.
const ID_LISTS: &[&str] = &["StoryList", "OverrideList", "AppliedConditions"];

/// Most words an id in a list may have: ids hold style and condition names, spaces included.
const MAX_ID_WORDS: usize = 64;

/// The ids of a package some elements were left out of.
struct Ids {
    gone: HashSet<String>,
    /// The ids still there, and `n`, the reference to nothing.
    kept: HashSet<String>,
    /// Words of the id with the most.
    longest: usize,
}

impl Ids {
    fn new<N>(mut gone: HashSet<String>, parts: &[(N, El)]) -> Ids {
        let mut kept = HashSet::from(["n".to_string()]);
        for (_, root) in parts.iter().filter(|(_, root)| is_idml_part(root)) {
            kept.extend(with_descendants(root).filter_map(|e| e.attr("Self")).map(str::to_string));
        }
        gone.retain(|id| !kept.contains(id));
        let longest = gone.iter().chain(&kept).map(|id| id.split(' ').count()).max().unwrap_or(1).min(MAX_ID_WORDS);
        Ids { gone, kept, longest }
    }

    /// Removes the references in `root` to ids that are gone, and counts them.
    fn unlink(&self, root: &mut El) -> usize {
        let mut count = 0;
        let mut open = vec![root];
        while let Some(el) = open.pop() {
            el.attrs.retain_mut(|(key, value)| {
                let Some((left, removed)) = self.without_gone(key, value) else { return true };
                count += removed;
                let keep = left.is_some();
                *value = left.unwrap_or_default();
                keep
            });
            el.children.retain(|n| {
                let gone = matches!(n, Node::El(e) if e.attr("type") == Some("object") && self.gone.contains(e.text().trim()));
                count += usize::from(gone);
                !gone
            });
            open.extend(el.elements_mut());
        }
        count
    }

    /// The attribute `key="value"` without the ids that are gone (`None`: without the attribute),
    /// and how many those are; `None` when it has none.
    fn without_gone(&self, key: &str, value: &str) -> Option<(Option<String>, usize)> {
        if NOT_REFERENCES.contains(&key) {
            return None;
        }
        let list = ID_LISTS.contains(&key);
        if !list && self.gone.contains(value) {
            return Some((None, 1));
        }
        if !list && self.kept.contains(value) {
            return None;
        }
        let ids = self.split(value, list)?;
        let mut left = Vec::with_capacity(ids.len());
        let mut removed = 0;
        if key == "OverrideList" && ids.len().is_multiple_of(2) {
            for pair in ids.chunks(2) {
                let [parent, copy] = pair else { continue };
                if self.gone.contains(*parent) {
                    removed += 1 + usize::from(self.gone.contains(*copy));
                } else if self.gone.contains(*copy) {
                    removed += 1;
                    left.extend([*parent, "n"]);
                } else {
                    left.extend([*parent, *copy]);
                }
            }
        } else {
            left.extend(ids.iter().copied().filter(|id| !self.gone.contains(*id)));
            removed = ids.len() - left.len();
        }
        (removed > 0).then(|| ((list || !left.is_empty()).then(|| left.join(" ")), removed))
    }

    /// The ids `value` lists, the longest known id first where names have spaces. An unknown word
    /// is an id of its own in a `list`; anywhere else it means the value isn't a list.
    fn split<'v>(&self, value: &'v str, list: bool) -> Option<Vec<&'v str>> {
        let known = |id: &str| self.gone.contains(id) || self.kept.contains(id);
        let mut ids = Vec::new();
        let mut rest = value.trim();
        while !rest.is_empty() {
            let ends = rest.match_indices(' ').map(|(i, _)| i).chain([rest.len()]).take(self.longest);
            let known_end = ends.filter(|&end| rest.get(..end).is_some_and(known)).last();
            let end = match known_end {
                Some(end) => end,
                None if list => rest.find(' ').unwrap_or(rest.len()),
                None => return None,
            };
            let (id, after) = rest.split_at(end);
            ids.push(id);
            rest = after.trim_start();
        }
        Some(ids)
    }
}
