//! Extension classes. A file may define subclasses of the built-in classes in its meta dictionary;
//! an application that does not know such a class reads the object as the nearest built-in class it
//! derives from, which is what the meta dictionary's ParentClass chain is for.

use std::collections::HashMap;

use super::ids::{class, pid};
use super::store::{Auid, Obj, Value};

/// Longest chain of extension classes followed to reach a built-in one.
const MAX_DEPTH: usize = 32;

/// Give every object of an extension class the built-in class it derives from, as the file's meta
/// dictionary defines it. Objects of classes the dictionary doesn't define keep their class.
pub(crate) fn resolve(root: &mut Obj) {
    let built_in_of = built_in_ancestors(root);
    if built_in_of.is_empty() {
        return;
    }
    let mut stack: Vec<&mut Obj> = vec![root];
    while let Some(o) = stack.pop() {
        if let Some(c) = built_in_of.get(&o.class) {
            o.class = *c;
        }
        for (_, v) in o.props.iter_mut() {
            match v {
                Value::Strong(c) => stack.push(c),
                Value::StrongVec(v) | Value::StrongSet(v, _) => stack.extend(v.iter_mut()),
                _ => {}
            }
        }
    }
}

/// Each extension class the meta dictionary defines, with the nearest built-in class above it.
pub(crate) fn built_in_ancestors(root: &Obj) -> HashMap<Auid, Auid> {
    let Some(meta) = root.strong(pid::ROOT_META_DICTIONARY) else { return HashMap::new() };
    let parent: HashMap<Auid, Auid> = meta
        .objs(pid::META_CLASS_DEFINITIONS)
        .iter()
        .filter_map(|c| Some((c.auid(pid::META_IDENTIFICATION)?, c.weak_key(pid::CLASS_PARENT)?.try_into().ok()?)))
        .collect();
    parent
        .keys()
        .filter(|id| !is_built_in(id))
        .filter_map(|&id| {
            let mut c = id;
            for _ in 0..MAX_DEPTH {
                c = *parent.get(&c)?;
                if is_built_in(&c) {
                    return Some((id, c));
                }
            }
            None
        })
        .collect()
}

/// Whether `id` is one of the specification's classes, 06.0E.2B.34.02.06.01.01.0D.01.01.01.01.01.xx.00.
fn is_built_in(id: &Auid) -> bool {
    let base = class(0);
    id[..7] == base[..7] && id[8..] == base[8..]
}
