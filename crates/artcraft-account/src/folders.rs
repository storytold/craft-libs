//! The person's folders, in the order a menu shows them.
use crate::{account::plain_text, picture::for_one_line};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// Longer than a folder name anyone reads in a menu.
const MAX_NAME: usize = 1000;

/// The server's identifier of a folder.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FolderId(pub(crate) String);

/// A folder in the library.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Folder {
    pub id: FolderId,
    pub name: String,
    /// How many folders it is in. 0 is the top level.
    pub depth: usize,
}

/// A folder as the server lists it.
pub(crate) struct Listed {
    id: String,
    name: String,
    /// `None` when it is in no folder, or in one that is gone.
    parent: Option<String>,
}

impl Listed {
    pub fn read(entry: &Value) -> Option<Self> {
        let orphaned = entry.get("is_orphaned").and_then(Value::as_bool) == Some(true);
        Some(Self {
            id: plain_text(entry.get("token")?)?,
            name: for_one_line(entry.get("name")?.as_str()?, MAX_NAME),
            parent: entry.get("maybe_parent_folder_token").filter(|_| !orphaned).and_then(plain_text),
        })
    }
}

/// Puts each folder after the one it is in. Every folder comes once, even when the list holds it
/// twice or when folders are in each other in a circle.
pub(crate) fn tree(listed: &[Listed]) -> Vec<Folder> {
    let mut sorted: Vec<&Listed> = listed.iter().collect();
    sorted.sort_by_cached_key(|folder| (folder.name.to_lowercase(), &folder.id));
    let known: HashSet<&str> = sorted.iter().map(|folder| folder.id.as_str()).collect();
    let mut inside: HashMap<Option<&str>, Vec<&Listed>> = HashMap::new();
    for folder in &sorted {
        inside.entry(folder.parent.as_deref().filter(|parent| known.contains(parent))).or_default().push(folder);
    }
    let top = inside.remove(&None).unwrap_or_default();
    let mut placed = HashSet::new();
    let mut out = Vec::with_capacity(sorted.len());
    // After the top level, what is still missing is in a circle. Its first folder starts it.
    for start in top.into_iter().chain(sorted) {
        let mut waiting = vec![(start, 0)];
        while let Some((folder, depth)) = waiting.pop() {
            if !placed.insert(folder.id.as_str()) {
                continue;
            }
            out.push(Folder { id: FolderId(folder.id.clone()), name: folder.name.clone(), depth });
            let children = inside.get(&Some(folder.id.as_str())).into_iter().flatten();
            waiting.extend(children.rev().map(|child| (*child, depth + 1)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(id: &str, name: &str, parent: Option<&str>) -> Listed {
        Listed { id: id.to_owned(), name: name.to_owned(), parent: parent.map(str::to_owned) }
    }

    fn menu(listed: &[Listed]) -> Vec<(String, usize)> {
        tree(listed).into_iter().map(|folder| (folder.name, folder.depth)).collect()
    }

    fn lines(expected: &[(&str, usize)]) -> Vec<(String, usize)> {
        expected.iter().map(|(name, depth)| ((*name).to_owned(), *depth)).collect()
    }

    #[test]
    fn a_folder_follows_the_one_it_is_in_and_names_are_sorted() {
        let listed = [
            folder("1", "zebras", None),
            folder("2", "Tall", Some("3")),
            folder("3", "Animals", None),
            folder("4", "small", Some("3")),
            folder("5", "Mice", Some("4")),
        ];
        assert_eq!(menu(&listed), lines(&[("Animals", 0), ("small", 1), ("Mice", 2), ("Tall", 1), ("zebras", 0)]));
    }

    #[test]
    fn a_folder_whose_parent_is_not_listed_is_at_the_top() {
        assert_eq!(menu(&[folder("1", "Lost", Some("gone"))]), lines(&[("Lost", 0)]));
    }

    #[test]
    fn folders_in_a_circle_come_once_each() {
        let listed = [folder("1", "A", Some("2")), folder("2", "B", Some("1")), folder("3", "Self", Some("3"))];
        assert_eq!(menu(&listed), lines(&[("A", 0), ("B", 1), ("Self", 0)]));
    }

    #[test]
    fn a_folder_that_two_pages_hold_comes_once() {
        let listed = [folder("1", "A", None), folder("2", "In A", Some("1")), folder("1", "A", None)];
        assert_eq!(menu(&listed), lines(&[("A", 0), ("In A", 1)]));
    }
}
