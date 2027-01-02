//! Usage applications (`/AS`) of the default configuration (ISO 32000-2 §8.11.4.4), read within
//! the limits of the code that applies them.

use std::collections::HashSet;

use crate::cos::{Dict, ObjRef, Object};

use super::work::Reader;

/// How much of `/AS` a reader looks at: applications, categories in each, and items (groups,
/// and categories too when `spend_categories`) over all applications together.
pub(crate) struct Caps {
    applications: usize,
    categories: usize,
    items: usize,
    spend_categories: bool,
    single_name: bool,
    /// Category names count only when written directly, not through a reference.
    direct_names: bool,
}

/// The View event as a viewer reads it: names written directly, a fixed budget.
pub(crate) const VIEW: Caps =
    Caps { applications: 256, categories: 16, items: 4096, spend_categories: false, single_name: false, direct_names: true };

/// The Print and Export events as printing reads them: groups and category names
/// share one budget, and a lone category name stands for an array of one.
pub(crate) const OUTPUT: Caps =
    Caps { applications: 1024, categories: usize::MAX, items: 65_536, spend_categories: true, single_name: true, direct_names: false };

/// The categories an application recommends a state from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Recommends {
    print: bool,
    view: bool,
    export: bool,
}

impl Recommends {
    fn from_name(name: &[u8]) -> Self {
        Self { print: name == b"Print", view: name == b"View", export: name == b"Export" }
    }

    fn and(self, other: Self) -> Self {
        Self { print: self.print || other.print, view: self.view || other.view, export: self.export || other.export }
    }

    pub(crate) fn any(self) -> bool {
        self != Self::default()
    }

    /// Whether it recommends from `category` and nothing else.
    pub(crate) fn only(self, category: &[u8]) -> bool {
        self.any() && self == Self::from_name(category)
    }

    fn may_read(self, category: &[u8]) -> bool {
        let one = Self::from_name(category);
        one.any() && self.and(one) == self
    }
}

/// The categories of `application`, within `caps` and the `left` items of its budget.
pub(crate) fn categories(reader: &mut Reader, application: &Dict, caps: &Caps, left: &mut usize) -> Recommends {
    match &*reader.entry(application, b"Category") {
        Object::Array(names) => {
            let mut count = names.len().min(caps.categories);
            if caps.spend_categories {
                count = count.min(*left);
                *left -= count;
            }
            names.iter().take(count).fold(Recommends::default(), |all, name| match name {
                Object::Name(n) => all.and(Recommends::from_name(n)),
                other if !caps.direct_names => all.and(reader.name(other).as_deref().map(Recommends::from_name).unwrap_or_default()),
                _ => all,
            })
        }
        Object::Name(n) if caps.single_name => Recommends::from_name(n),
        _ => Recommends::default(),
    }
}

/// Whether `application` is a usage application for `event`.
pub(crate) fn is_for(reader: &mut Reader, application: &Object, event: &[u8]) -> bool {
    application.as_dict().is_some_and(|d| reader.name_at(d, b"Event").as_deref() == Some(event))
}

/// Whether an application in `config`'s `/AS` for `event` with `category` among its categories
/// lists `layer`, so the group's usage for that category applies to it.
pub(crate) fn applies(reader: &mut Reader, config: &Dict, event: &[u8], category: &[u8], layer: ObjRef, caps: &Caps) -> bool {
    let list = reader.entry(config, b"AS");
    let mut found = false;
    walk_applied(reader, list.as_array().map_or(&[][..], Vec::as_slice), event, category, caps, &mut |_, group| {
        found = group == layer;
        !found
    });
    found
}

/// The groups [`applies`] is true for.
pub(crate) fn applied_groups(reader: &mut Reader, config: &Dict, event: &[u8], category: &[u8], caps: &Caps) -> HashSet<ObjRef> {
    let list = reader.entry(config, b"AS");
    groups_of(reader, list.as_array().map_or(&[][..], Vec::as_slice), event, category, caps)
}

/// The groups [`applies`] is true for, where `list` is the configuration's `/AS`.
pub(crate) fn groups_of(reader: &mut Reader, list: &[Object], event: &[u8], category: &[u8], caps: &Caps) -> HashSet<ObjRef> {
    let mut found = HashSet::new();
    walk_applied(reader, list, event, category, caps, &mut |_, group| {
        found.insert(group);
        true
    });
    found
}

/// Calls `visit` with each group of `list` that [`applies`] is true for and the categories its
/// application recommends from, as many as a reader reads within `caps`. The walk ends when
/// `visit` returns false.
pub(crate) fn walk_applied(
    reader: &mut Reader,
    list: &[Object],
    event: &[u8],
    category: &[u8],
    caps: &Caps,
    visit: &mut dyn FnMut(Recommends, ObjRef) -> bool,
) {
    let mut left = caps.items;
    for application in list.iter().take(caps.applications) {
        let application = reader.look(application);
        if !is_for(reader, &application, event) {
            continue;
        }
        let Some(application) = application.as_dict() else { continue };
        let named = categories(reader, application, caps, &mut left);
        let requested = named.may_read(category);
        // Printing reads the groups of a Print application for any category it recommends from, so
        // those groups use up the budget even when `category` is not among them.
        let spent = caps.spend_categories && event == b"Print" && named.any();
        if !requested && !spent {
            continue;
        }
        let groups = reader.entry(application, b"OCGs");
        for group in groups.as_array().into_iter().flatten() {
            let Some(rest) = left.checked_sub(1) else { return };
            left = rest;
            if let (true, Some(group)) = (requested, group.as_ref())
                && !visit(named, group)
            {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cos::Document;

    fn application(groups: &[ObjRef]) -> Object {
        let mut d = Dict::new();
        d.set("Event", Object::name("Print"));
        d.set("Category", Object::Array(vec![Object::name("Print")]));
        d.set("OCGs", Object::Array(groups.iter().map(|g| Object::Ref(*g)).collect()));
        Object::Dict(d)
    }

    #[test]
    fn the_walk_ends_when_the_visitor_says_so_and_otherwise_reads_every_group() {
        let mut doc = Document::new_empty();
        let group = doc.add(Object::Dict(Dict::new()));
        let list = vec![application(&[group, group]), application(&[group, group])];
        let (mut all, mut first) = (0, 0);
        let mut reader = Reader::unlimited(&doc);
        walk_applied(&mut reader, &list, b"Print", b"Print", &OUTPUT, &mut |_, _| {
            all += 1;
            true
        });
        walk_applied(&mut reader, &list, b"Print", b"Print", &OUTPUT, &mut |_, _| {
            first += 1;
            false
        });
        assert_eq!((all, first), (4, 1));
    }
}
