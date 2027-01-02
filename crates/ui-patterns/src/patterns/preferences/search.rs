//! The search rule, shared by the window, hosts and tests. Text is matched by the shared [`Matcher`], so case and
//! accents are ignored in the scope's language.

use craft_i18n::matcher::{Matcher, Rank};

use super::model::{PageSpec, RowSpec, SettingSpec};

/// Whether `label`, `keywords` or `key` contains the matcher's query. An empty query matches everything.
pub fn matches(matcher: &Matcher, label: &str, keywords: &str, key: &str) -> bool {
    matcher.is_empty() || [label, keywords, key].iter().any(|text| matcher.score(text).is_some())
}

/// Whether `row` matches the matcher's query: its label, keywords, key, help line, description or hover text.
pub fn row_matches(matcher: &Matcher, row: &RowSpec<'_>) -> bool {
    matches(matcher, row.label, row.keywords, "") || any_matches(matcher, &row_other_texts(row))
}

/// Whether a custom page's own `setting` matches the matcher's query: its label, key or description.
pub(super) fn setting_matches(matcher: &Matcher, setting: &SettingSpec<'_>) -> bool {
    matches(matcher, setting.label, "", "") || any_matches(matcher, &setting_other_texts(setting))
}

/// The texts of `row` that the search matches besides its label and keywords.
fn row_other_texts<'a>(row: &RowSpec<'a>) -> [Option<&'a str>; 4] {
    [Some(row.key), row.help, row.description, row.tooltip]
}

/// The texts of a custom page's own `setting` that the search matches besides its label.
fn setting_other_texts<'a>(setting: &SettingSpec<'a>) -> [Option<&'a str>; 2] {
    [Some(setting.key), setting.description]
}

/// Whether one of the given `texts` contains the matcher's query.
fn any_matches(matcher: &Matcher, texts: &[Option<&str>]) -> bool {
    texts.iter().flatten().any(|text| matcher.score(text).is_some())
}

/// A page that the page list shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Listed {
    /// Its place in the host's pages.
    pub index: usize,
    /// Drawn dimmed: no visible row.
    pub dimmed: bool,
    /// The title matched (or there is no query): every visible row shows.
    pub all_rows: bool,
}

/// The pages the list shows for the matcher's query: a page whose title or keywords match, or that has a matching
/// visible row or setting. Without a query every page is listed, the empty ones dimmed; with one an empty page is
/// listed only when its title matches.
pub fn list_pages(pages: &[PageSpec<'_>], matcher: &Matcher) -> Vec<Listed> {
    pages
        .iter()
        .enumerate()
        .filter_map(|(index, page)| {
            let title = matches(matcher, page.title, page.keywords, "");
            let any_row = page.groups.iter().flat_map(|g| &g.rows).any(|r| r.visible && row_matches(matcher, r));
            let any_setting = page.own_settings().iter().any(|setting| setting_matches(matcher, setting));
            let listed = matcher.is_empty() || title || any_row || any_setting;
            listed.then_some(Listed { index, dimmed: !page.has_content(), all_rows: title })
        })
        .collect()
}

/// Whether `row` shows on a page listed as `listed`, under the matcher's query.
pub fn row_shown(matcher: &Matcher, listed: &Listed, row: &RowSpec<'_>) -> bool {
    row.visible && (listed.all_rows || row_matches(matcher, row))
}

/// The place in `listed` of the page to show: the selected page, else the first listed one. The selection itself is
/// the user's and is kept while the search hides it.
pub fn shown_position(listed: &[Listed], pages: &[PageSpec<'_>], selected: &str) -> Option<usize> {
    listed.iter().position(|l| pages[l.index].id == selected).or(if listed.is_empty() { None } else { Some(0) })
}

/// The most setting rows the suggestion list under the search field offers.
pub const SUGGESTIONS_MOST: usize = 7;

/// A setting the suggestion list under the search field offers.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Suggestion {
    /// The id of the page the setting is on.
    pub page: String,
    /// The setting's key.
    pub key: String,
    /// The setting's label.
    pub label: String,
    /// What the setting does: the row's description, else its hover text, else its help line.
    pub description: Option<String>,
}

/// The settings the suggestion list offers for the matcher's query, at most [`SUGGESTIONS_MOST`]: the labeled visible
/// rows and custom pages' settings that the page filter matches ([`row_matches`]). Labels that start with the query
/// come first, sorted by `order`, then the other matching labels, then the settings whose keywords match, then those
/// that match only in their key, help line, description or hover text, each in page order. An empty query offers none.
pub fn suggestions(pages: &[PageSpec<'_>], matcher: &Matcher, order: impl Fn(&str, &str) -> std::cmp::Ordering) -> Vec<Suggestion> {
    let mut found = results(pages, matcher, order);
    found.truncate(SUGGESTIONS_MOST);
    found
}

/// Every setting the results panel lists for the matcher's query: the rows [`suggestions`] offers, in the same order,
/// with no limit.
pub fn results(pages: &[PageSpec<'_>], matcher: &Matcher, order: impl Fn(&str, &str) -> std::cmp::Ordering) -> Vec<Suggestion> {
    if matcher.is_empty() {
        return Vec::new();
    }
    let mut found = Vec::new();
    for page in pages {
        let own = page.own_settings().iter().map(|setting| {
            let place = place(matcher, setting.label, "", &setting_other_texts(setting));
            (place, setting.key, setting.label, setting.description)
        });
        let rows = page.groups.iter().flat_map(|g| &g.rows).filter(|row| row.visible).map(|row| {
            let place = place(matcher, row.label, row.keywords, &row_other_texts(row));
            (place, row.key, row.label, row.description.or(row.tooltip).or(row.help))
        });
        for (place, key, label, description) in own.chain(rows) {
            let Some(place) = place else { continue };
            let suggestion =
                Suggestion { page: page.id.to_owned(), key: key.to_owned(), label: label.to_owned(), description: description.map(str::to_owned) };
            found.push((place, suggestion));
        }
    }
    found.sort_by(|(a_place, a), (b_place, b)| {
        a_place.cmp(b_place).then_with(|| if *a_place == Place::LabelStart { order(&a.label, &b.label) } else { std::cmp::Ordering::Equal })
    });
    found.into_iter().map(|(_, suggestion)| suggestion).collect()
}

/// Which text of a setting matched, in the order the results list them.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    /// The label starts with the query.
    LabelStart,
    /// The query is elsewhere in the label.
    Label,
    /// The keywords.
    Keywords,
    /// Any other text the page filter matches.
    Other,
}

/// Which text of a setting matches the matcher's query: its `label`, its `keywords` or one of its `other` texts. `None`
/// for no match, and for a setting without a label, which a list can't name.
fn place(matcher: &Matcher, label: &str, keywords: &str, other: &[Option<&str>]) -> Option<Place> {
    if label.is_empty() {
        return None;
    }
    match matcher.score(label) {
        Some(found) if matches!(found.rank, Rank::Whole | Rank::Prefix) => Some(Place::LabelStart),
        Some(_) => Some(Place::Label),
        None if matcher.score(keywords).is_some() => Some(Place::Keywords),
        None => any_matches(matcher, other).then_some(Place::Other),
    }
}
