//! Which of the fonts GDI lists have their files in DirectWrite's font set, and which GDI has to be asked for.
//!
//! GDI's list names a font once for each character set it has, without its file. DirectWrite's set gives the file of each
//! installed font at once. It can still hold a font that a program has just unloaded, and lack one that was just loaded.
//! So a name that GDI lists takes the files of its installed fonts from the set, and GDI is asked for the name too, unless
//! all fonts of that name in the set are in a folder of installed fonts and their full names account for each font that
//! GDI lists.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// A family name as GDI keeps one: at most 31 UTF-16 units, padded with NULs.
pub type Family = [u16; 32];

/// A full name as GDI keeps one: at most 63 UTF-16 units, padded with NULs.
pub type FullName = [u16; 64];

/// `name` up to its first NUL, cut to the length GDI keeps.
pub fn family_name(name: &[u16]) -> Family {
    cut(name)
}

/// `name` up to its first NUL, cut to the length GDI keeps.
pub fn full_name(name: &[u16]) -> FullName {
    cut(name)
}

/// `name` up to its first NUL, with at least one NUL after it.
fn cut<const N: usize>(name: &[u16]) -> [u16; N] {
    let mut cut = [0; N];
    for (to, &from) in cut.iter_mut().take(N.saturating_sub(1)).zip(name.iter().take_while(|&&c| c != 0)) {
        *to = from;
    }
    cut
}

/// The name that GDI and DirectWrite both know a font by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct FontName {
    pub family: Family,
    pub weight: i32,
    pub italic: bool,
}

/// What GDI says about a font besides its name and character set. Two fonts of one name usually differ in it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Looks {
    pub full_name: FullName,
    pub metrics: [i64; 18],
}

/// An entry of GDI's list: a font for one character set. `font` is what GDI makes the font from.
pub struct Entry<F> {
    pub name: FontName,
    pub charset: u8,
    pub looks: Looks,
    pub font: F,
}

/// A font of DirectWrite's set.
pub struct SetFont {
    /// Its Win32 family names in all languages.
    pub families: BTreeSet<Family>,
    /// Its full names in all languages and its PostScript name. GDI gives one of them as the full name.
    pub full_names: BTreeSet<FullName>,
    pub weight: i32,
    pub italic: bool,
    /// `None` when the font has no local file.
    pub file: Option<PathBuf>,
}

/// The fonts of DirectWrite's set by name.
pub struct FontSet(BTreeMap<FontName, Named>);

#[derive(Default)]
struct Named {
    /// The file of each installed font with the name. A file with two such fonts is in it twice.
    files: Vec<PathBuf>,
    /// The full names of each of these fonts.
    full_names: Vec<BTreeSet<FullName>>,
    /// Whether a font with the name has no file in a folder of installed fonts.
    elsewhere: bool,
}

impl FontSet {
    /// `folders` are the folders of installed fonts. A font in a folder inside one of them does not count as installed.
    pub fn new(fonts: Vec<SetFont>, folders: &[PathBuf]) -> Self {
        let folders: Vec<String> = folders.iter().map(|f| folded(f)).collect();
        let mut names: BTreeMap<FontName, Named> = BTreeMap::new();
        for font in fonts {
            let file = font.file.filter(|f| folded(f).rsplit_once('\\').is_some_and(|(dir, _)| folders.iter().any(|f| f == dir)));
            for family in font.families {
                let named = names.entry(FontName { family, weight: font.weight, italic: font.italic }).or_default();
                match &file {
                    Some(file) => {
                        named.files.push(file.clone());
                        named.full_names.push(font.full_names.clone());
                    }
                    None => named.elsewhere = true,
                }
            }
        }
        Self(names)
    }

    /// The files of the installed fonts with `name`, one for each font.
    pub fn installed(&self, name: &FontName) -> &[PathBuf] {
        self.0.get(name).map_or(&[], |n| n.files.as_slice())
    }

    /// Whether all fonts with `name` are installed and have the full names in `missing`, each as often as its number says.
    /// A font counts for one full name, and for none when several of its full names are in `missing`. Fonts that differ
    /// only in their metrics are not told apart.
    pub fn accounts_for(&self, name: &FontName, mut missing: BTreeMap<FullName, usize>) -> bool {
        let Some(named) = self.0.get(name).filter(|n| !n.elsewhere) else { return false };
        for full_names in &named.full_names {
            let mut wanted = full_names.iter().filter(|n| missing.contains_key(*n));
            if let (Some(full_name), None) = (wanted.next(), wanted.next())
                && let Some(count) = missing.get_mut(full_name)
            {
                *count = count.saturating_sub(1);
            }
        }
        missing.values().all(|&count| count == 0)
    }
}

/// Leaves out the fonts whose file no longer exists.
pub fn without_deleted(mut fonts: Vec<SetFont>) -> Vec<SetFont> {
    fonts.retain(|font| font.file.as_ref().is_none_or(|file| file.is_file()));
    fonts
}

/// A Windows path in one form for a comparison without letter case.
fn folded(path: &Path) -> String {
    path.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

/// Where the files of GDI's fonts come from.
pub struct Plan<F> {
    /// The files that the set gives.
    pub files: BTreeSet<PathBuf>,
    /// The entries to ask GDI for, by name and character set.
    pub ask: Vec<Entry<F>>,
}

/// Takes the files of the installed fonts of each listed name from `set`. A name is also left to ask GDI for when `set` has
/// a font of it that is not installed, or when its installed fonts do not account for each font that GDI lists. The fonts
/// of a name are counted for each of its looks, as the most entries with that look for one character set. Fonts of one
/// name can come from different files for different character sets, so a name is asked for once for each character set, or
/// only once when GDI lists a single font of it. Without a set every name is asked for, once for each character set. Each
/// lookup uses the first entry GDI listed for that name and character set.
pub fn plan<F>(entries: Vec<Entry<F>>, set: Option<&FontSet>) -> Plan<F> {
    let mut names: BTreeMap<FontName, Vec<Entry<F>>> = BTreeMap::new();
    for entry in entries {
        names.entry(entry.name).or_default().push(entry);
    }
    let mut plan = Plan { files: BTreeSet::new(), ask: Vec::new() };
    for (name, mut group) in names {
        let ask_once = if let Some(set) = set {
            // Sort only the count keys so entries with the same charset keep their GDI order.
            let mut appearances: Vec<_> = group.iter().map(|e| (&e.looks, e.charset)).collect();
            appearances.sort_unstable();
            plan.files.extend(set.installed(&name).iter().cloned());
            let listed = appearances
                .chunk_by(|a, b| a.0.full_name == b.0.full_name)
                .filter_map(|named| Some((named.first()?.0.full_name, fonts_listed(named))))
                .collect();
            if set.accounts_for(&name, listed) {
                continue;
            }
            fonts_listed(&appearances) == 1
        } else {
            false
        };
        group.sort_by_key(|e| e.charset);
        if ask_once {
            group.truncate(1);
        }
        group.dedup_by_key(|e| e.charset);
        plan.ask.extend(group);
    }
    plan
}

/// How many fonts GDI lists with the sorted looks and character sets `appearances`: for each look, the most entries for
/// one character set.
fn fonts_listed(appearances: &[(&Looks, u8)]) -> usize {
    appearances.chunk_by(|a, b| a.0 == b.0).map(|same| same.chunk_by(|a, b| a.1 == b.1).map(<[_]>::len).max().unwrap_or(0)).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG: &str = "A family name of forty UTF-16 code units";

    fn family(name: &str) -> Family {
        family_name(&name.encode_utf16().collect::<Vec<_>>())
    }

    fn folders() -> Vec<PathBuf> {
        vec![PathBuf::from(r"C:\Windows\Fonts"), PathBuf::from(r"C:\Users\Zoë\AppData\Local\Microsoft\Windows\Fonts")]
    }

    /// An entry of GDI's list of weight 400, upright, whose font is its character set. Entries with the same `look` look
    /// the same, and the others have different full names.
    fn entry(name: &str, charset: u8, look: u16) -> Entry<u8> {
        let looks = Looks { full_name: full_name(&[look]), metrics: [0; 18] };
        Entry { name: FontName { family: family(name), weight: 400, italic: false }, charset, looks, font: charset }
    }

    /// A font of DirectWrite's set of weight 400, upright, with the full name of the entries with look 1.
    fn font(families: &[&str], file: &str) -> SetFont {
        let families = families.iter().map(|f| family(f)).collect();
        SetFont { families, full_names: full_names(&[1]), weight: 400, italic: false, file: Some(PathBuf::from(file)) }
    }

    /// The full names of the entries with these looks.
    fn full_names(looks: &[u16]) -> BTreeSet<FullName> {
        looks.iter().map(|&look| full_name(&[look])).collect()
    }

    /// The files that the set gives, and the character sets of the entries to ask GDI for.
    fn planned(entries: Vec<Entry<u8>>, fonts: Vec<SetFont>) -> (Vec<String>, Vec<u8>) {
        let plan = plan(entries, Some(&FontSet::new(fonts, &folders())));
        (plan.files.iter().map(|f| f.to_string_lossy().into_owned()).collect(), plan.ask.iter().map(|e| e.font).collect())
    }

    /// A font whose file was deleted is left out, and one without a local file stays.
    #[test]
    fn a_font_whose_file_is_deleted_is_left_out() {
        let there = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
        let deleted = concat!(env!("CARGO_MANIFEST_DIR"), "/no-such-font.ttf");
        let fonts = vec![font(&["Name"], deleted), font(&["Name"], there), SetFont { file: None, ..font(&["Name"], "") }];
        let left: Vec<_> = without_deleted(fonts).into_iter().map(|f| f.file).collect();
        assert_eq!(left, [Some(PathBuf::from(there)), None]);
    }

    /// A name takes the files of its installed fonts from the set. It is asked for too when the set has fewer fonts of it
    /// than GDI lists, which are for each look the most entries for one character set, in any order of the list, or when a
    /// listed full name has no installed font of its own.
    #[test]
    fn a_name_needs_as_many_fonts_in_the_set_as_gdi_lists() {
        const A: &str = r"C:\WINDOWS\FONTS\A.TTF";
        const B: &str = r"C:\WINDOWS\FONTS\B.TTF";
        const C: &str = r"C:\WINDOWS\FONTS\C.TTF";
        // The character set and the look of each entry, the files in the set with the looks whose full names they have,
        // the files taken, the character sets asked.
        type Case = (&'static [(u8, u16)], &'static [(&'static str, &'static [u16])], &'static [&'static str], &'static [u8]);
        let cases: [Case; _] = [
            (&[(0, 1), (0, 1), (2, 2)], &[(A, &[1]), (B, &[2])], &[A, B], &[0, 2]),
            (&[(0, 1)], &[], &[], &[0]),
            (&[(0, 1), (2, 2)], &[(A, &[1])], &[A], &[0, 2]),
            (&[(0, 1), (2, 2)], &[(A, &[1]), (B, &[2])], &[A, B], &[]),
            (&[(0, 1), (161, 1), (204, 1)], &[(A, &[1])], &[A], &[]),
            (&[(0, 1), (0, 2)], &[(A, &[1])], &[A], &[0]),
            (&[(204, 2), (0, 1), (204, 1)], &[(A, &[1])], &[A], &[0, 204]),
            (&[(0, 1), (0, 2)], &[(A, &[1]), (B, &[2])], &[A, B], &[]),
            (&[(0, 1)], &[(A, &[1]), (B, &[1])], &[A, B], &[]),
            // GDI gives one file for the three fonts of the character set, and both installed files stay listed.
            (&[(0, 1), (0, 2), (0, 3)], &[(A, &[1]), (B, &[2])], &[A, B], &[0]),
            // A spare installed font does not stand for a font with another full name.
            (&[(0, 1), (2, 2)], &[(A, &[1]), (B, &[1])], &[A, B], &[0, 2]),
            (&[(0, 1), (0, 1), (2, 2)], &[(A, &[1]), (B, &[2]), (C, &[2])], &[A, B, C], &[0, 2]),
            (&[(0, 2)], &[(A, &[1])], &[A], &[0]),
            (&[(0, 1)], &[(A, &[])], &[A], &[0]),
            // A font with full names in two languages stands for one font.
            (&[(0, 2)], &[(A, &[1, 2])], &[A], &[]),
            (&[(0, 1), (2, 2)], &[(A, &[1, 2])], &[A], &[0, 2]),
            (&[(0, 1), (2, 2)], &[(A, &[1, 2]), (B, &[3])], &[A, B], &[0, 2]),
        ];
        for (entries, fonts, files, asked) in cases {
            let listed = entries.iter().map(|&(charset, look)| entry("Name", charset, look)).collect();
            let set = fonts.iter().map(|&(file, looks)| SetFont { full_names: full_names(looks), ..font(&["Name"], file) }).collect();
            assert_eq!(planned(listed, set), (files.iter().map(|&f| f.to_owned()).collect(), asked.to_vec()), "{entries:?} with {fonts:?}");
        }
    }

    /// GDI is asked for a name when one of its fonts in the set is not directly in a folder of installed fonts. The files
    /// of its installed fonts stay listed.
    #[test]
    fn a_font_outside_the_folders_of_installed_fonts_is_asked_for() {
        let installed = r"C:\WINDOWS\FONTS\A.TTF";
        for (file, taken) in [
            (r"c:\windows\fonts\b.ttf", true),
            ("C:/Windows/Fonts/b.ttf", true),
            (r"C:\USERS\ZOË\APPDATA\LOCAL\MICROSOFT\WINDOWS\FONTS\B.TTF", true),
            (r"C:\Windows\Fonts\Service\b.ttf", false),
            (r"C:\Windows\FontsOfAService\b.ttf", false),
            (r"D:\Windows\Fonts\b.ttf", false),
            ("b.ttf", false),
        ] {
            let (mut files, asked) = planned(vec![entry("Name", 0, 1)], vec![font(&["Name"], installed), font(&["Name"], file)]);
            let (mut wanted, ask) = if taken { (vec![installed, file], vec![]) } else { (vec![installed], vec![0]) };
            files.sort_unstable();
            wanted.sort_unstable();
            assert_eq!(files, wanted, "{file}");
            assert_eq!(asked, ask, "{file}");
        }
        let no_file = SetFont { file: None, ..font(&["Name"], "") };
        let found = planned(vec![entry("Name", 0, 1)], vec![font(&["Name"], installed), no_file]);
        assert_eq!(found, (vec![installed.to_owned()], vec![0]));
    }

    /// A font is found by its family name in each language and by a name cut to GDI's length. Another weight, style or
    /// family is another name.
    #[test]
    fn names_match_in_every_language_and_at_gdis_length() {
        let file = r"C:\WINDOWS\FONTS\A.TTF";
        let found = |listed: Entry<u8>, font: SetFont| planned(vec![listed], vec![font]).1.is_empty();
        let languages = ["MS Gothic", "ＭＳ ゴシック"];
        for name in languages {
            assert!(found(entry(name, 128, 1), font(&languages, file)), "{name}");
        }
        assert!(found(entry(&LONG[..31], 0, 1), font(&[LONG], file)));
        assert!(!found(entry(&LONG[..30], 0, 1), font(&[LONG], file)));
        assert!(!found(entry("Name", 0, 1), font(&["Name Light"], file)));
        assert!(!found(entry("Name", 0, 1), SetFont { weight: 300, ..font(&["Name"], file) }));
        assert!(!found(entry("Name", 0, 1), SetFont { italic: true, ..font(&["Name"], file) }));
        // What follows the NUL is not part of a name.
        assert_eq!(family_name(&[65, 0, 66]), family("A"));
        // A full name keeps 63 units.
        let (kept, longer) = (full_name(&[65; 63]), full_name(&[65; 70]));
        assert_eq!((kept, kept[62], kept[63]), (longer, 65, 0));
    }

    /// A name that the set lacks is asked for once when GDI lists a single font of it, else once for each character set:
    /// its entries look different, or two that look the same have one character set. Without a set it is asked for once
    /// for each character set.
    #[test]
    fn a_single_font_is_asked_for_once() {
        let same = || vec![entry("Name", 204, 1), entry("Name", 0, 1)];
        let mut other_metrics = same();
        other_metrics[0].looks.metrics[17] = 1;
        let other_name = vec![entry("Name", 204, 2), entry("Name", 0, 1)];
        // One font for the character sets 0 and 2, and one for 2 and 204.
        let overlapping = [0, 2, 2, 204].map(|charset| entry("Name", charset, 1)).into();
        assert_eq!(planned(same(), vec![]), (vec![], vec![0]));
        assert_eq!(planned(other_metrics, vec![]), (vec![], vec![0, 204]));
        assert_eq!(planned(other_name, vec![]), (vec![], vec![0, 204]));
        assert_eq!(planned(overlapping, vec![]), (vec![], vec![0, 2, 204]));
        let without_set = plan(same(), None);
        assert!(without_set.files.is_empty());
        assert_eq!(without_set.ask.iter().map(|e| e.charset).collect::<Vec<_>>(), [0, 204]);
    }

    /// GDI is asked with the first entry that it listed for a character set, whatever the entries look like.
    #[test]
    fn gdi_fallback_keeps_the_first_entry_for_each_charset() {
        let installed = r"C:\Windows\Fonts\A.ttf";
        let set = FontSet::new(vec![font(&["Name"], installed)], &folders());
        for (set, files) in [(None, BTreeSet::new()), (Some(&set), BTreeSet::from([PathBuf::from(installed)]))] {
            let entries = vec![
                Entry { font: 1, ..entry("Name", 204, 2) },
                Entry { font: 2, ..entry("Name", 0, 2) },
                Entry { font: 3, ..entry("Name", 204, 1) },
                Entry { font: 4, ..entry("Name", 0, 1) },
            ];
            let fallback = plan(entries, set);
            assert_eq!(fallback.files, files);
            assert_eq!(fallback.ask.into_iter().map(|e| e.font).collect::<Vec<_>>(), [2, 1]);
        }
    }
}
