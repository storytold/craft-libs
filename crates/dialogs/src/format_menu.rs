//! The Format menu of a macOS Save panel with two or more file types: which types it lists, which one is chosen
//! when the panel opens, the name a choice gives the file and the extensions the panel then allows. Plain rules on
//! names and filters, so they are tested on every platform; `macos.rs` shows the menu.

use std::path::Path;

use crate::Filter;
use crate::service::{ends_with_extension, matches_suffix_pattern, normal, supported_suffix};

/// The indices into `filters` of the file types the menu lists, in order: types with an extension other than `*`.
/// Empty when fewer than two remain: the panel then has no menu.
pub(crate) fn entries(filters: &[Filter]) -> Vec<usize> {
    let listed: Vec<usize> = filters
        .iter()
        .enumerate()
        .filter(|(_, f)| f.extensions.iter().any(|e| !normal(e).is_empty()) && !f.extensions.iter().any(|e| normal(e) == "*"))
        .map(|(at, _)| at)
        .collect();
    if listed.len() < 2 { Vec::new() } else { listed }
}

/// The menu's item titles for `entries`, one per entry and all different: a pop-up menu keeps one item per title, so
/// a name that repeats gets its extensions after it (`Document (docx)`), and a title that still matches an earlier
/// title or another type's name gets a number after it.
pub(crate) fn titles(filters: &[Filter], entries: &[usize]) -> Vec<String> {
    let names: Vec<&str> = entries.iter().map(|&at| filters.get(at).map_or("", |f| f.name.as_str())).collect();
    let mut out: Vec<String> = Vec::new();
    for (&at, name) in entries.iter().zip(&names) {
        let mut base = (*name).to_owned();
        if names.iter().filter(|n| *n == name).count() > 1 {
            let extensions: Vec<String> = filters.get(at).map(|f| f.extensions.iter().map(|e| normal(e)).collect()).unwrap_or_default();
            base = format!("{name} ({})", extensions.join(", "));
        }
        let taken = |title: &str| out.iter().any(|t| t == title) || (title != *name && names.contains(&title));
        let mut title = base.clone();
        let mut number = 2;
        while taken(&title) {
            title = format!("{base} {number}");
            number += 1;
        }
        out.push(title);
    }
    out
}

/// The file type a Save answer reports, as an index into `filters`: the one chosen in the menu (menu position
/// `chosen`), unless the name the panel returned ends in an extension that only another listed type has: the user
/// typed it, and the file is saved in that type, the one with the longest such extension. A name the panel cut
/// short is completed first ([`Passed::completed`]). `kept` is the name the field still showed when the last choice could not
/// rename it. A returned name equal to it that still has the extension of the name the panel opened with (`opened_with`)
/// keeps the chosen type: the save flow gives a name with the opened extension the chosen type's
/// extension (`with_chosen_type`). Any other extension stays on the name, so the type reported is the one the name has.
fn answered_type(
    returned: &str,
    kept: Option<&str>,
    opened_with: Option<&str>,
    filters: &[Filter],
    entries: &[usize],
    chosen: usize,
) -> Option<usize> {
    let chosen = entries.get(chosen).copied()?;
    let Some(ext) = listed_suffix(returned, entries.iter().filter_map(|&at| filters.get(at)), str::to_owned) else { return Some(chosen) };
    let suffix = |name: &str| listed_suffix(name, filters.iter(), str::to_owned);
    let kept_opened = kept == Some(returned) && opened_with.and_then(suffix) == suffix(returned);
    if filters.get(chosen).is_some_and(|f| f.extensions.iter().any(|e| ends_with_extension(returned, e))) || kept_opened {
        return Some(chosen);
    }
    Some(entries.iter().copied().find(|&at| filters.get(at).is_some_and(|f| lists(f, &ext, str::to_owned))).unwrap_or(chosen))
}

/// The menu position chosen when the panel opens: the type with the longest extension `name` ends with, else the first.
/// Extensions are compared in the one spelling `spelled` gives and in any letter case ([`folded`]).
pub(crate) fn initial(name: &str, filters: &[Filter], entries: &[usize], spelled: fn(&str) -> String) -> usize {
    let fold = |name: &str| folded(name, spelled);
    let Some(ext) = listed_suffix(name, entries.iter().filter_map(|&at| filters.get(at)), fold) else { return 0 };
    entries.iter().position(|&at| filters.get(at).is_some_and(|f| lists(f, &ext, fold))).unwrap_or(0)
}

/// The name the panel shows once `chosen` is picked: an extension `chosen` lists stays; one that another of
/// `filters` lists becomes `chosen`'s first; any other is part of the name (`art.v2`), and `chosen`'s first extension
/// is added after it. The extension is the longest listed one, and the last part of one counts too
/// ([`listed_suffix`]). Extensions are compared as in [`initial`]. An empty name stays empty.
pub(crate) fn renamed(name: &str, chosen: &Filter, filters: &[Filter], spelled: fn(&str) -> String) -> String {
    let Some(first) = first_extension(chosen) else { return name.to_owned() };
    if name.is_empty() {
        return String::new();
    }
    let fold = |name: &str| folded(name, spelled);
    match listed_suffix(name, filters.iter(), fold) {
        Some(ext) if lists(chosen, &ext, fold) => name.to_owned(),
        Some(ext) => format!("{}.{first}", stem(name, &ext)),
        None => format!("{name}.{first}"),
    }
}

/// The extension a name has for a moment while [`choose`] renames it: no system type and no app's file type has it.
const PASSING: &str = "craft-format";

/// The names a choice gave the panel.
pub(crate) struct Given {
    /// The one the file is to have, given last.
    pub(crate) name: String,
    /// The one given before it, with [`PASSING`] as its extension.
    pub(crate) passing: Option<String>,
    /// What a sheet on screen, which changes only the part of a name after its last dot, shows for `passing`
    /// (`backup.tar.craft-format` after `backup.tar.gz`).
    passing_shown: Option<String>,
    /// What it shows for `name` (`backup.tar.zip` for `backup.zip`).
    shown: String,
    /// `name` without its extension.
    bare: String,
    /// The extension of `name`.
    ext: String,
}

/// What the last choice on a panel gave the file ([`Given`]).
struct Last {
    name: String,
    /// The extension of `name`.
    ext: String,
    /// What the sheet shows for `name`, and what that has in place of `ext` (`tar.zip` for `zip`).
    shown: String,
    shown_ext: String,
}

/// The names the choices on one panel gave it, for as long as it is open.
pub(crate) struct Passed {
    /// The passing names ([`Given::passing`]) as given and as shown, in one spelling, each with the name it was made for
    /// without an extension.
    names: Vec<(String, String)>,
    /// What the last choice gave the file.
    last: Option<Last>,
    /// The extensions the panel allows ([`allowed`]). It may add one of them to a name, or another of the same system
    /// type (`jpeg` for `jpg`).
    extensions: Vec<String>,
    /// One spelling for all the ways the panel may spell a name (a composed or a decomposed `é`).
    spelled: fn(&str) -> String,
    /// Whether two extensions have one system type.
    share_a_type: fn(&str, &str) -> bool,
}

impl Passed {
    pub(crate) fn new(extensions: Vec<String>, spelled: fn(&str) -> String, share_a_type: fn(&str, &str) -> bool) -> Self {
        Self { names: Vec::new(), last: None, extensions, spelled, share_a_type }
    }

    /// `name` as extensions are compared ([`folded`]).
    fn folded(&self, name: &str) -> String {
        folded(name, self.spelled)
    }

    /// Keeps the names of a choice.
    pub(crate) fn add(&mut self, given: &Given) {
        let spelled = self.spelled;
        // `shown` may have the letters of the choice before it, in another spelling than `bare`.
        let mut parts = given.shown.match_indices('.').map(|(dot, _)| (&given.shown[..dot], &given.shown[dot + 1..]));
        let shown_ext = parts.find(|(before, _)| spelled(before) == spelled(&given.bare)).map_or(given.ext.as_str(), |(_, ext)| ext);
        let (name, ext) = (given.name.clone(), given.ext.clone());
        self.last = Some(Last { name, ext, shown: given.shown.clone(), shown_ext: shown_ext.to_owned() });
        let passing = [&given.passing, &given.passing_shown].into_iter().flatten();
        self.names.extend(passing.map(|name| (spelled(name), given.bare.clone())));
    }

    /// What the last choice gave, if `name` is what the sheet shows for it.
    fn last_shown_as(&self, name: &str) -> Option<&Last> {
        self.last.as_ref().filter(|last| (self.spelled)(&last.shown) == (self.spelled)(name))
    }

    /// What the last choice gave, if `name` is the name it gave: the field may read that while the sheet shows another.
    fn last_given_as(&self, name: &str) -> Option<&Last> {
        self.last.as_ref().filter(|last| (self.spelled)(&last.name) == (self.spelled)(name))
    }

    /// The name to save under in place of `returned`, the name the panel returned, where the panel changed only the part
    /// after the last dot of an extension with a dot in it. `field` is the text of its name field, `chosen` the menu
    /// position chosen, and `exists` whether there is a file `returned`, which the panel asked about replacing. `None` for
    /// a name that stays.
    ///
    /// - What the sheet shows for the name the last choice gave (`backup.tar.zip`) becomes that name (`backup.zip`).
    ///   That holds for a file that exists too: one picked in the panel reads the same, and the save flow leaves it alone.
    /// - The last part (`gz`) of an extension of the chosen type (`tar.gz`) becomes the whole, if the panel added it or no
    ///   type lists `gz` itself. It does too if the last choice gave the whole one, because the sheet shows the same for
    ///   it as for a `gz` the user types, but not for a file that exists, which the user may have picked in the panel.
    /// - The last part of another type's, which no type lists itself, stays, and the chosen type's extension goes after
    ///   it, as the panel does with any extension it doesn't allow.
    pub(crate) fn completed(
        &self,
        returned: &str,
        field: &str,
        exists: bool,
        filters: &[Filter],
        entries: &[usize],
        chosen: usize,
    ) -> Option<String> {
        let folded = |name: &str| self.folded(name);
        let name = folded(returned);
        if let Some(last) = self.last_shown_as(returned) {
            // `backup.tar` given `tar.gz` shows as `backup.tar.gz`, which has the whole extension.
            let has_whole = last.ext.len() > last.shown_ext.len() && ends_with_extension(&name, &folded(&last.ext));
            let stays = has_whole || folded(&last.shown_ext) == folded(&last.ext);
            return (!stays).then(|| format!("{}.{}", stem(returned, &last.shown_ext), last.ext));
        }
        // An extension added to the name is spelled as `chosen` has it.
        let chosen = entries.get(chosen).and_then(|&at| filters.get(at))?;
        if has_extension_of(returned, chosen) || has_extension_of(&name, &self.folded_filter(chosen)) {
            return None;
        }
        let filters = self.folded_filters(filters);
        let extension = |name: &str| extension(name).map(|ext| folded(&ext));
        let ext = extension(returned)?;
        let is_whole = |whole: &String| last_part(&folded(whole)) == ext;
        let mut listed = entries.iter().filter_map(|&at| filters.get(at));
        // The type the name has: `ext` alone, one of its own that ends in it (`nii.gz`), or none.
        let named = listed.clone().flat_map(|f| &f.extensions).filter(|e| ends_with_extension(&name, e)).map(|e| normal(e)).max_by_key(String::len);
        if let Some(whole) = compound(chosen).find(is_whole) {
            let added = extension(field).as_ref() != Some(&ext);
            let shortened = !exists && named.as_ref() == Some(&ext) && self.last.as_ref().is_some_and(|last| folded(&last.ext) == folded(&whole));
            return (added || shortened || named.is_none()).then(|| format!("{}.{whole}", stem(returned, &ext)));
        }
        let allowed_for_another = named.is_none() && listed.any(|filter| compound(filter).any(|whole| is_whole(&whole)));
        let first = chosen.extensions.iter().find_map(|e| supported_suffix(e)).filter(|_| allowed_for_another)?;
        Some(format!("{returned}.{first}"))
    }

    /// The file type the answer reports ([`answered_type`]), with every name and extension in one spelling: the panel may
    /// return `é` decomposed where the filters and the name field have it composed. A kept name counts as one only where the
    /// save flow, which compares extensions as they are, finds the opened extension on it and replaces it: otherwise the
    /// file would have the chosen type under another type's extension.
    pub(crate) fn answered_type(
        &self,
        returned: &str,
        kept: Option<&str>,
        opened_with: Option<&str>,
        filters: &[Filter],
        entries: &[usize],
        chosen: usize,
    ) -> Option<usize> {
        let suffix = |name: &str| listed_suffix(name, filters.iter(), str::to_owned);
        let same_name = |kept: &str| (self.spelled)(kept) == (self.spelled)(returned);
        let kept = kept.filter(|kept| same_name(kept) && opened_with.and_then(suffix) == suffix(returned));
        let (kept, opened_with) = (kept.map(|name| self.folded(name)), opened_with.map(|name| self.folded(name)));
        let filters = self.folded_filters(filters);
        answered_type(&self.folded(returned), kept.as_deref(), opened_with.as_deref(), &filters, entries, chosen)
    }

    /// Whether `returned` has an extension of `filter`, the type the answer reports, but only in another spelling. The save
    /// flow compares extensions as they are and would add it again, so the sheet reports the answered path as settled.
    pub(crate) fn has_extension_respelled(&self, returned: &str, filter: &Filter) -> bool {
        !has_extension_of(returned, filter) && has_extension_of(&self.folded(returned), &self.folded_filter(filter))
    }

    /// `filters` with their extensions as compared ([`Self::folded`]).
    fn folded_filters(&self, filters: &[Filter]) -> Vec<Filter> {
        filters.iter().map(|filter| self.folded_filter(filter)).collect()
    }

    fn folded_filter(&self, filter: &Filter) -> Filter {
        Filter { name: filter.name.clone(), extensions: filter.extensions.iter().map(|e| self.folded(e)).collect() }
    }

    /// The name `name` was made for, without an extension, if `name` is one of the passing names, as it is or with an
    /// extension the panel added.
    fn taken_back(&self, name: &str) -> Option<String> {
        let same = |allowed: &str, ext: &str| self.folded(allowed) == self.folded(ext) || (self.share_a_type)(allowed, ext);
        let may_be_added = |ext: &String| self.extensions.iter().any(|allowed| same(allowed, ext));
        let without_added = extension(name).filter(may_be_added).map(|ext| stem(name, &ext));
        [Some(name), without_added].into_iter().flatten().find_map(|name| {
            let spelled = (self.spelled)(name);
            // Two choices may have shown the same passing name, for different names: the later one counts.
            self.names.iter().rev().find(|(passing, _)| *passing == spelled).map(|(_, bare)| bare.clone())
        })
    }

    /// Whether the panel took a passing name and not the one after it, so no file may be written under `returned`, the
    /// name it returned: that has [`PASSING`] among its extensions once more than the user typed it. `field` is the text
    /// of the panel's name field. The user typed what it reads, unless it is a passing name, alone or with an allowed
    /// extension after it ([`Self::taken_back`]): one the user typed letter for letter is refused too, because nothing
    /// tells it from one the menu and the panel left there. Only the extensions are compared, because the panel may spell
    /// the rest differently in the two (`/` in the field is `:` on disk) and may add an extension to either name.
    pub(crate) fn stopped_half_way(&self, returned: &str, field: &str) -> bool {
        let times = |name: &str| name.split('.').skip(1).filter(|ext| ext.eq_ignore_ascii_case(PASSING)).count();
        let typed = times(self.taken_back(field).as_deref().unwrap_or(field));
        !self.names.is_empty() && times(returned) > typed
    }
}

/// The name the file is to have with menu position `selected` chosen and `name` in the panel's name field: the name as
/// [`renamed`] gives it, or, for one of the `passed` names, that name with the chosen type's extension in place of
/// [`PASSING`]. What the sheet shows for the name the last choice gave (`backup.tar.zip`) counts as that name
/// (`backup.zip`). `None` for a position the menu doesn't have.
pub(crate) fn chosen_name(name: &str, filters: &[Filter], entries: &[usize], selected: usize, passed: &Passed) -> Option<String> {
    let chosen = entries.get(selected).and_then(|&at| filters.get(at))?;
    let first = first_extension(chosen)?;
    Some(match passed.taken_back(name) {
        Some(bare) => format!("{bare}.{first}"),
        None => renamed(passed.last_shown_as(name).map_or(name, |last| last.name.as_str()), chosen, filters, passed.spelled),
    })
}

/// The name the in-app chooser goes on with after the panel refused one ([`Passed::stopped_half_way`]): as [`chosen_name`],
/// with the chosen type's extension spelled as the type lists it. The save flow compares extensions as they are, so it
/// would add the listed one after another spelling (`backup.RÉS.rés`).
pub(crate) fn refused_name(name: &str, filters: &[Filter], entries: &[usize], selected: usize, passed: &Passed) -> Option<String> {
    let name = chosen_name(name, filters, entries, selected, passed)?;
    let chosen = entries.get(selected).and_then(|&at| filters.get(at)).filter(|chosen| passed.has_extension_respelled(&name, chosen));
    let listed = chosen.and_then(|chosen| listed_suffix(&name, std::iter::once(chosen), |name| passed.folded(name)));
    Some(match listed {
        Some(ext) => format!("{}.{ext}", stem(&name, &ext)),
        None => name,
    })
}

/// Gives the panel menu position `selected`: `set` puts the allowed extensions and the name in it. Returns the names
/// given, or `None` for a position the menu doesn't have. `name` is the text of the panel's name field; one of the
/// `passed` names, which an earlier choice left there, gets the chosen type's extension in place of [`PASSING`].
///
/// A sheet on screen takes a new name only when the name's system type changes ([`Passed::share_a_type`]): `svg` and
/// `svgz` are both `public.svg-image`, so `art.svg` stayed `art.svg` with the `svgz` type chosen. Between two such
/// extensions the name passes through [`PASSING`], whose type is no other's. So does a name without a listed extension:
/// the sheet counts it as the type chosen before, which may be such a type.
///
/// A sheet on screen changes only the part of a name after its last dot (macOS 27.3): given `backup.zip` for
/// `backup.tar.gz` it reads `backup.tar.zip`, and given `backup.tar.gz` for `backup.zip` it reads `backup.gz`. The next
/// choice starts from the name given, and the answer has it ([`Passed::completed`]).
pub(crate) fn choose(
    name: &str,
    filters: &[Filter],
    entries: &[usize],
    selected: usize,
    passed: &Passed,
    mut set: impl FnMut(&[String], &str),
) -> Option<Given> {
    let new_name = chosen_name(name, filters, entries, selected, passed)?;
    let chosen = entries.get(selected).and_then(|&at| filters.get(at))?;
    let first = first_extension(chosen)?;
    let on_screen = passed.last_given_as(name).map_or(name, |last| last.shown.as_str());
    let fold = |name: &str| passed.folded(name);
    // A name kept has an extension of the chosen type, maybe not its first.
    let ext = listed_suffix(&new_name, std::iter::once(chosen), fold).unwrap_or(first);
    let bare = stem(&new_name, &ext).to_owned();
    let listed = listed_suffix(name, filters.iter(), fold);
    // The sheet goes by the part of a name after its last dot, so `tar.gz` and `gz` have one type.
    let share_a_type = |a: &str, b: &str| fold(last_part(a)) == fold(last_part(b)) || (passed.share_a_type)(last_part(a), last_part(b));
    let another_type = listed.as_ref().is_some_and(|old| !share_a_type(old, &ext));
    let passing = (new_name != name && !another_type).then(|| format!("{bare}.{PASSING}"));
    // The part the sheet changes: the one after the last dot, if that is an extension, or nothing yet.
    let changed = listed_suffix(on_screen, filters.iter(), fold).or_else(|| extension(on_screen).filter(|_| passed.taken_back(name).is_some()));
    let unchanged = changed.map_or(on_screen, |old| stem(on_screen, last_part(&old)));
    let shown = if new_name == on_screen { new_name.clone() } else { format!("{unchanged}.{}", last_part(&ext)) };
    let passing_shown = passing.is_some().then(|| format!("{unchanged}.{PASSING}"));
    if let Some(passing) = &passing {
        set(&[PASSING.to_owned()], passing);
    }
    set(&allowed(filters, entries, selected), &new_name);
    Some(Given { name: new_name, passing, passing_shown, shown, bare, ext })
}

/// The extensions the panel allows with menu position `selected` chosen: that type's first, so that AppKit adds it
/// to a name typed without one, then the other listed types', so that a name typed with one of theirs is kept.
///
/// Of an extension with a dot in it, only the last part (`gz` for `tar.gz`): macOS has no system type for the whole, so
/// a panel given `tar.gz` and `zip` allowed `zip` alone and returned `backup.tar.gz` as `backup.tar.gz.zip`. A glob
/// (`t?r.gz`) stays as it is.
pub(crate) fn allowed(filters: &[Filter], entries: &[usize], selected: usize) -> Vec<String> {
    let chosen = entries.get(selected).copied();
    let order = chosen.into_iter().chain(entries.iter().copied().filter(|&at| Some(at) != chosen));
    let known = |ext: &String| supported_suffix(ext).map_or_else(|| normal(ext), |ext| last_part(&ext).to_owned());
    let mut out: Vec<String> = Vec::new();
    for ext in order.filter_map(|at| filters.get(at)).flat_map(|f| f.extensions.iter().map(known)) {
        if !ext.is_empty() && !out.contains(&ext) {
            out.push(ext);
        }
    }
    out
}

/// The extensions a Save panel without a Format menu allows (zero or one listed type): every extension of every
/// type, in order and once each, as rfd's Save panel allowed them (rfd 0.17.2 `panel_ffi.rs:107-120`). `None` (any
/// file) when no type has an extension, or when a type allows every file (`*`), which rfd passed to AppKit as an
/// extension named `*`.
pub(crate) fn plain_allowed(filters: &[Filter]) -> Option<Vec<String>> {
    if filters.iter().any(|f| f.extensions.iter().any(|e| normal(e) == "*")) {
        return None;
    }
    let mut out: Vec<String> = Vec::new();
    for ext in filters.iter().flat_map(|f| f.extensions.iter().map(|e| normal(e))) {
        if !ext.is_empty() && !out.contains(&ext) {
            out.push(ext);
        }
    }
    (!out.is_empty()).then_some(out)
}

/// The extension a file of the type `filter` gets.
fn first_extension(filter: &Filter) -> Option<String> {
    filter.extensions.iter().map(|e| normal(e)).find(|e| !e.is_empty())
}

/// `name` in the one spelling `spelled` gives and in lowercase, as extensions are compared: `É` and `é` are one, which
/// ignoring ASCII case misses once each is one character. `Σ`, `σ` and `ς` are one too: `str::to_lowercase` makes a `Σ`
/// one or the other by the letters around it, which differ between a name and an extension alone.
fn folded(name: &str, spelled: fn(&str) -> String) -> String {
    spelled(name).chars().flat_map(char::to_lowercase).map(|c| if c == 'ς' { 'σ' } else { c }).collect()
}

/// The extension of one of `filters` that `name` ends with, the longest if several match (`tar.gz` before `gz`). With
/// none, `name`'s last extension if it is the last part of a listed one: the panel puts `gz` alone on a name for
/// `tar.gz` ([`allowed`]). The answer is spelled as the filter has it. `fold` gives a name or an extension as it is
/// compared ([`folded`]), or as it is; ASCII case is ignored either way.
fn listed_suffix<'a>(name: &str, filters: impl Iterator<Item = &'a Filter> + Clone, fold: impl Fn(&str) -> String) -> Option<String> {
    let folded_name = fold(name);
    let listed = filters.clone().flat_map(|f| &f.extensions).map(|e| (fold(e), e));
    let whole = listed.filter(|(folded, _)| ends_with_extension(&folded_name, folded)).max_by_key(|(folded, _)| normal(folded).len());
    whole.map(|(_, e)| normal(e)).or_else(|| {
        let ext = fold(&extension(name)?);
        filters.flat_map(compound).map(|e| last_part(&e).to_owned()).find(|part| fold(part) == ext)
    })
}

/// The extensions of `filter` with a dot in them (`tar.gz`), without globs.
fn compound(filter: &Filter) -> impl Iterator<Item = String> + '_ {
    filter.extensions.iter().filter_map(|e| supported_suffix(e)).filter(|e| e.contains('.'))
}

/// `name` without the extension `ext` it ends with and the dot before it. Only the dots are counted: `name` may spell
/// `ext` in another way, with more or fewer bytes.
fn stem<'a>(name: &'a str, ext: &str) -> &'a str {
    name.rsplitn(ext.split('.').count() + 1, '.').last().unwrap_or(name)
}

/// The part of `ext` after its last dot: all of it without one.
fn last_part(ext: &str) -> &str {
    ext.rsplit('.').next().unwrap_or(ext)
}

/// `name`'s extension as compared, if it has one.
fn extension(name: &str) -> Option<String> {
    Path::new(name).extension().and_then(|e| e.to_str()).map(normal)
}

/// Whether `name` ends with an extension of `filter`, or matches a glob in it.
fn has_extension_of(name: &str, filter: &Filter) -> bool {
    filter.extensions.iter().any(|e| ends_with_extension(name, e) || matches_suffix_pattern(name, e))
}

/// Whether `filter` lists `ext`, both as `fold` gives them ([`listed_suffix`]).
fn lists(filter: &Filter, ext: &str, fold: impl Fn(&str) -> String) -> bool {
    let ext = normal(&fold(ext));
    filter.extensions.iter().any(|e| normal(&fold(e)) == ext)
}

#[cfg(test)]
pub(crate) mod tests;
