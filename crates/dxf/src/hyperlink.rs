//! The hyperlink of an object: the extended data of the application [`APP`]. It holds the address,
//! then, in a list, the text shown for the link and the place in the target (a sheet or a named
//! view), which may be missing. What else is in that data is kept as it is.
//!
//! The layout of the data is the one in the public description of DXF hyperlinks in the ezdxf
//! documentation and in drawing files its users posted:
//! `1001 PE_URL, 1000 <address>, 1002 {, 1000 <text>, 1000 <place>, 1002 }`.
//!
//! Both functions take the groups of one run, those after its `1001` up to the next, as codes and
//! texts, so a caller can use them with its own type for a group. With this crate's tags:
//!
//! ```
//! use craft_dxf::{Tag, hyperlink, model};
//!
//! let record = [Tag::s(1001, "PE_URL"), Tag::s(1000, "https://example.com"), Tag::s(1002, "{"), Tag::s(1000, "Door 7"), Tag::s(1002, "}")];
//! let run = model::xdata(&record, hyperlink::APP);
//! let link = hyperlink::read(run.iter().map(|t| (t.code, t.str_ref().unwrap_or_default()))).unwrap();
//! assert_eq!((link.url.as_str(), link.description.as_str()), ("https://example.com", "Door 7"));
//! ```
//!
//! Moved from CADCraft (`crates/doc/src/entity/hyperlink.rs`).

/// The application whose extended data holds an object's hyperlink.
pub const APP: &str = "PE_URL";

/// Where an object leads to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hyperlink {
    /// The address of a page or a file; empty for a place in the drawing itself.
    pub url: String,
    /// The text shown for the link; may be empty.
    pub description: String,
    /// The place in the target: a sheet or a named view; may be empty.
    pub location: String,
}

impl Hyperlink {
    /// Whether it leads nowhere.
    pub fn is_empty(&self) -> bool {
        self.url.is_empty() && self.location.is_empty()
    }

    /// The address on one line: a place in the drawing itself has a `#` before it.
    pub fn address(&self) -> String {
        if self.url.is_empty() && !self.location.is_empty() { format!("#{}", self.location) } else { self.url.clone() }
    }
}

/// A group of the data [`write`] gives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Group {
    /// The group at this position of the data given, as it is written there.
    Kept(usize),
    /// A new group: its code and its text.
    New(i32, String),
}

/// The positions in a run of the address, the text and the place, and of the list the last two are in.
#[derive(Default)]
struct Places {
    url: Option<usize>,
    list: Option<usize>,
    description: Option<usize>,
    location: Option<usize>,
}

impl Places {
    fn of(groups: &[(i32, &str)]) -> Places {
        let mut out = Places::default();
        let mut depth = 0usize;
        for (i, (code, value)) in groups.iter().enumerate() {
            match (*code, value.trim()) {
                (1002, "{") => {
                    depth += 1;
                    if depth == 1 && out.list.is_none() {
                        out.list = Some(i);
                    }
                }
                (1002, "}") => {
                    depth = depth.saturating_sub(1);
                    // Only the first list is the link's.
                    if depth == 0 {
                        break;
                    }
                }
                (1000, _) if depth == 0 && out.url.is_none() => out.url = Some(i),
                (1000, _) if depth == 1 && out.description.is_none() => out.description = Some(i),
                (1000, _) if depth == 1 && out.location.is_none() => out.location = Some(i),
                _ => {}
            }
        }
        out
    }
}

/// The hyperlink in `groups`, without the spaces around its texts; `None` when it leads nowhere.
pub fn read<'a>(groups: impl IntoIterator<Item = (i32, &'a str)>) -> Option<Hyperlink> {
    let groups: Vec<_> = groups.into_iter().collect();
    let at = Places::of(&groups);
    let text = |i: Option<usize>| i.and_then(|i| groups.get(i)).map(|(_, value)| value.trim().to_string()).unwrap_or_default();
    let link = Hyperlink { url: text(at.url), description: text(at.description), location: text(at.location) };
    (!link.is_empty()).then_some(link)
}

/// The data that holds `link` in place of the one in `groups` (none for a new link): empty when it
/// leads nowhere. Its texts are taken as given. A text that reads the same as the one there stays as
/// it is written, spaces included, and groups that are no part of what is known of a link stay.
pub fn write<'a>(groups: impl IntoIterator<Item = (i32, &'a str)>, link: &Hyperlink) -> Vec<Group> {
    if link.is_empty() {
        return Vec::new();
    }
    let old: Vec<_> = groups.into_iter().collect();
    let at = Places::of(&old);
    let text = |was: Option<usize>, new: &str| match was.filter(|i| old.get(*i).is_some_and(|(_, value)| value.trim() == new)) {
        Some(i) => Group::Kept(i),
        None => Group::New(1000, new.to_string()),
    };
    let mut texts = Vec::new();
    // A text is known by its place in the list: one that is taken away leaves an empty one, or
    // what follows it would be read in its stead.
    let location = !link.location.is_empty() || at.location.is_some();
    if location || !link.description.is_empty() || at.description.is_some() {
        texts.push(text(at.description, &link.description));
    }
    if location {
        texts.push(text(at.location, &link.location));
    }
    let mut new = vec![text(at.url, &link.url)];
    // A new list goes before all that is kept: a brace there that closes nothing ends the reading.
    if at.list.is_none() && !texts.is_empty() {
        new.push(Group::New(1002, "{".into()));
        new.append(&mut texts);
        new.push(Group::New(1002, "}".into()));
    }
    let gone = [at.url, at.description, at.location];
    for i in (0..old.len()).filter(|i| !gone.contains(&Some(*i))) {
        new.push(Group::Kept(i));
        if at.list == Some(i) {
            new.append(&mut texts);
        }
    }
    new
}
