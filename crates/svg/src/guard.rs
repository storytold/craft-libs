//! Checks on SVG text made before any XML reader sees it.
//!
//! XML readers and SVG converters read elements by recursion and expand a document type's
//! entities with no total limit, so a short hostile file can overflow the stack (an abort, not
//! an error) or allocate far more than it holds. [`prescan`] measures how deep the elements nest
//! in one pass over the text; [`entities_expand_past`] bounds what the entity references expand
//! to; [`too_wide`] bounds the attributes an element has. All read the text as it is written and
//! never build a tree.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

/// The most text the references to entities may expand to in all (bytes), as a limit for
/// [`entities_expand_past`]: far more than the namespace entities drawing apps declare.
pub const MAX_ENTITY_EXPANSION: usize = 16 << 20;

/// The most steps a reader may take in all to find the entities a file refers to ([`lookup_steps`]).
/// It looks each reference up in the list of declarations from the start, also one whose value is
/// empty. A real file with the 250 or so character entities of HTML may refer to them a million times.
const MAX_ENTITY_STEPS: usize = 1 << 28;

/// How many bytes of two names of one length a reader compares in one step.
const NAME_STEP: usize = 8;

/// The entities XML itself defines. A reader knows their characters and looks none of them up, also
/// in a file that declares them.
const PREDEFINED: [&str; 5] = ["amp", "lt", "gt", "quot", "apos"];

/// How deep entities that refer to entities are followed (XML readers' own limits are lower).
const MAX_NESTING: u32 = 16;

/// The longest entity name a reference is looked for with ([`references`]).
const MAX_NAME: usize = 256;

/// The longest prefix of `s` of at most `max` bytes that ends on a character boundary.
/// Unlike `s.get(..s.len().min(max)).unwrap_or(s)`, a mid-character cut does not
/// fall back to the rest of the string.
fn bounded_prefix(s: &str, max: usize) -> &str {
    let mut end = s.len().min(max);
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// A char-bounded prefix of `rest` longer than [`MAX_NAME`], used when the bounded
/// window found no whitespace and `rest` itself is overlong.
fn overlong_name_key<'a>(rest: &'a str, window: &'a str) -> &'a str {
    if window.len() > MAX_NAME {
        return window;
    }
    let mut end = (MAX_NAME + 1).min(rest.len());
    while end < rest.len() && !rest.is_char_boundary(end) {
        end += 1;
    }
    rest.get(..end).filter(|key| key.len() > MAX_NAME).unwrap_or(window)
}

/// Past the first `close` in `b` at or after `from`; the end of `b` when there is none.
fn past(b: &[u8], from: usize, close: &[u8]) -> usize {
    b.get(from..).and_then(|rest| rest.windows(close.len()).position(|w| w == close)).map_or(b.len(), |n| from + n + close.len())
}

/// Whether `rest` starts an element, attribute list or notation declaration. XML readers skip
/// these to their first `>`, quotes and brackets included.
fn skipped_to_first_close(rest: &[u8]) -> bool {
    [b"<!ELEMENT".as_slice(), b"<!ATTLIST", b"<!NOTATION"].iter().any(|kind| rest.starts_with(kind))
}

/// The end of the markup declaration that starts at `at` (`<!ENTITY`, `<!ATTLIST`, the start of
/// a `<!DOCTYPE`): past its `>`, or past the `[` that opens a document type's internal subset.
/// Quoted literals are skipped, so a `<!--`, `]>` or `>` inside one ends nothing. An element,
/// attribute list or notation declaration ends at its first `>`, as XML readers read it.
fn declaration_end(b: &[u8], at: usize) -> usize {
    if skipped_to_first_close(b.get(at..).unwrap_or_default()) {
        return past(b, at + 2, b">");
    }
    let mut i = at + 2;
    while let Some(&c) = b.get(i) {
        i = match c {
            b'"' | b'\'' => past(b, i + 1, &[c]),
            b'>' | b'[' => return i + 1,
            _ => i + 1,
        };
    }
    b.len()
}

/// The end of the internal subset of a document type that starts at `from` (past its `[`): past
/// the `]` that closes it. Quoted literals, comments, processing instructions and element,
/// attribute list and notation declarations are skipped, so a `]` inside one closes nothing.
fn subset_end(b: &[u8], from: usize) -> usize {
    let mut i = from;
    while let Some(&c) = b.get(i) {
        let rest = b.get(i..).unwrap_or_default();
        i = match c {
            b'"' | b'\'' => past(b, i + 1, &[c]),
            b']' => return i + 1,
            _ if skipped_to_first_close(rest) => past(b, i + 2, b">"),
            _ if rest.starts_with(b"<!--") => past(b, i + 4, b"-->"),
            _ if rest.starts_with(b"<?") => past(b, i + 2, b"?>"),
            _ => i + 1,
        };
    }
    b.len()
}

/// The value of the entity that `declaration` (`<!ENTITY` to its `>`) declares, without its quotes.
/// None for any other declaration and for an external entity, whose quotes hold only its address.
fn entity_value(declaration: &[u8]) -> Option<&[u8]> {
    let rest = declaration.strip_prefix(b"<!ENTITY")?;
    let open = rest.iter().position(|c| matches!(c, b'"' | b'\''))?;
    let (before, literal) = rest.split_at(open);
    // The name alone, past the `%` of a parameter entity; `SYSTEM` or `PUBLIC` follows an external one's.
    if before.split(u8::is_ascii_whitespace).filter(|word| !word.is_empty() && *word != b"%").count() != 1 {
        return None;
    }
    let (quote, value) = literal.split_first()?;
    value.split(|c| c == quote).next()
}

/// How deep the elements in `value`, the value of an entity, nest; `usize::MAX` when its tags do not
/// balance, as references to such values can nest elements deeper than any one value does. Read as
/// XML readers read it where it is referenced: nothing in it goes on past its end, so a comment or
/// a tag it does not close ends the count and opens no element.
fn markup_depth(value: &[u8]) -> usize {
    let (mut open, mut deepest, mut i) = (0usize, 0usize, 0usize);
    while let Some(at) = value.get(i..).and_then(|rest| rest.iter().position(|c| *c == b'<')).map(|n| i + n) {
        let rest = value.get(at..).unwrap_or_default();
        i = if rest.starts_with(b"<!--") {
            past(value, at + 4, b"-->")
        } else if rest.starts_with(b"<![CDATA[") {
            past(value, at + 9, b"]]>")
        } else if rest.starts_with(b"<?") {
            past(value, at + 2, b"?>")
        } else if rest.starts_with(b"<!") {
            // A declaration, which a parameter entity's value may hold. An entity it declares is
            // measured too: its value is in the other kind of quote, so none is inside that one.
            let end = declaration_end(value, at);
            if let Some(inner) = value.get(at..end).and_then(entity_value) {
                deepest = deepest.max(markup_depth(inner));
            }
            end
        } else if !starts_name(rest.strip_prefix(b"</").or_else(|| rest.strip_prefix(b"<"))) {
            // Every tag has a name, so this is a `<` in text, which an attribute value may refer to.
            at + 1
        } else if rest.starts_with(b"</") {
            // One the value ends in is an error where the value is an element's content.
            let Some(n) = rest.iter().position(|c| *c == b'>') else { return deepest };
            if open == 0 {
                return usize::MAX;
            }
            open -= 1;
            at + n + 1
        } else {
            let Some((end, empty)) = start_tag_end(value, at) else { break };
            deepest = deepest.max(open + 1);
            open += usize::from(!empty);
            end
        };
    }
    if open == 0 { deepest } else { usize::MAX }
}

/// Whether `rest` starts with a character an XML name may start with (any past ASCII is taken as one).
fn starts_name(rest: Option<&[u8]>) -> bool {
    rest.and_then(<[u8]>::first).is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, b'_' | b':') || !c.is_ascii())
}

/// Past the `>` of the start tag at `at` in an entity's value, one in a quoted attribute value
/// skipped, and whether the tag closes itself. None when the value ends first.
fn start_tag_end(value: &[u8], at: usize) -> Option<(usize, bool)> {
    let mut i = at + 1;
    while let Some(&c) = value.get(i) {
        i = match c {
            b'"' | b'\'' => past(value, i + 1, &[c]),
            b'>' => return Some((i + 1, value.get(i - 1) == Some(&b'/'))),
            _ => i + 1,
        };
    }
    None
}

/// Whether `c` is XML's white space, which ends a name. `char::is_whitespace` is also true of
/// characters that a name may hold.
fn is_xml_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

/// The internal entities declared in `svg`, general and parameter ones: name → every value
/// declared for it. Text that only looks like a declaration in another entity's value is kept
/// too: the largest value counts, so it can only make the estimate larger. Comments and CDATA are
/// skipped, so markers there are not treated as declarations. A `<!--` or `<![CDATA[` inside a
/// declaration's quoted literal or a processing instruction starts neither, so the declarations
/// after it are still read.
fn declared(svg: &str) -> HashMap<&str, Vec<&str>> {
    let b = svg.as_bytes();
    let mut map: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut i = 0;
    // The end of the declaration or processing instruction the scan is in.
    let mut literal_end = 0;
    while let Some(rel) = svg.get(i..).and_then(|s| s.find('<')) {
        let at = i + rel;
        let after = svg.get(at + 1..).unwrap_or("");
        if at >= literal_end {
            if let Some(body) = after.strip_prefix("!--") {
                i = match body.find("-->") {
                    Some(n) => at + 1 + 3 + n + 3,
                    None => svg.len(),
                };
                continue;
            }
            if let Some(body) = after.strip_prefix("![CDATA[") {
                i = match body.find("]]>") {
                    Some(n) => at + 1 + 8 + n + 3,
                    None => svg.len(),
                };
                continue;
            }
            if after.starts_with('?') {
                literal_end = past(b, at + 2, b"?>");
            } else if after.starts_with('!') {
                literal_end = declaration_end(b, at);
            }
        }
        if let Some(rest) = after.strip_prefix("!ENTITY") {
            let rest = rest.trim_start_matches(is_xml_space);
            // The reader finds a parameter entity (`%`) by its name for a `&name;` too.
            let rest = rest.strip_prefix('%').map_or(rest, |name| name.trim_start_matches(is_xml_space));
            // Bound the name scan: a comment full of `<!ENTITYx` with no spaces must not
            // search the rest of the file for whitespace after every marker. Floor the
            // cut to a character boundary; never fall back to the whole suffix.
            let window = bounded_prefix(rest, MAX_NAME + 1);
            if let Some(end) = window.find(is_xml_space) {
                let (name, rest) = rest.split_at(end);
                let rest = rest.trim_start_matches(is_xml_space);
                if let Some(quote) = rest.chars().next().filter(|q| matches!(q, '"' | '\''))
                    && let Some(value) = rest.get(1..).and_then(|r| r.split_once(quote)).map(|(v, _)| v)
                {
                    map.entry(name).or_default().push(value);
                }
            } else if rest.len() > MAX_NAME {
                // A name longer than MAX_NAME cannot be referenced, but it must still be
                // recorded so `entities_expand_past` can refuse the document. If the
                // MAX_NAME+1 cut split a character, extend to the next boundary so the
                // recorded key is still longer than MAX_NAME.
                map.entry(overlong_name_key(rest, window)).or_default().push("");
            }
            i = at + 1;
            continue;
        }
        i = at + 1;
    }
    map
}

/// The names of the `&name;` references in `text`.
fn references(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices('&').filter_map(|(at, _)| {
        let rest = text.get(at + 1..)?;
        // Look no further than the longest name, nor past a character that no name has: a file of `&`s
        // without `;` would be read many times over.
        let mut read = 0usize;
        let end = rest.bytes().take(MAX_NAME + 1).position(|b| {
            read += 1;
            matches!(b, b';' | b'&' | b'<' | b' ' | b'\t' | b'\r' | b'\n')
        });
        count_name_bytes(read);
        let (name, after) = rest.split_at_checked(end?)?;
        (after.starts_with(';') && !name.is_empty() && name.len() <= MAX_NAME && !name.starts_with('#')).then_some(name)
    })
}

// The bytes `references` reads after each `&` while looking for the `;`, on this thread, and the
// most a test lets it read: past that the count fails the test at once rather than after the rest
// of the work.
#[cfg(test)]
std::thread_local! {
    static NAME_BYTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static NAME_BYTE_LIMIT: std::cell::Cell<usize> = const { std::cell::Cell::new(usize::MAX) };
}

#[inline]
fn count_name_bytes(count: usize) {
    #[cfg(test)]
    {
        let read = NAME_BYTES.with(|read| {
            read.set(read.get().saturating_add(count));
            read.get()
        });
        let limit = NAME_BYTE_LIMIT.with(std::cell::Cell::get);
        assert!(read <= limit, "{read} bytes read for reference names, more than the {limit} allowed");
    }
    #[cfg(not(test))]
    let _ = count;
}

// The bytes `prescan` reads while looking for the ends of a document type and of its declarations,
// on this thread.
#[cfg(test)]
std::thread_local! {
    static DOCTYPE_BYTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[inline]
fn count_doctype_bytes(count: usize) {
    #[cfg(test)]
    DOCTYPE_BYTES.with(|read| read.set(read.get().saturating_add(count)));
    #[cfg(not(test))]
    let _ = count;
}

/// What references to entities come to: two sums, each with a limit of its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Cost {
    /// The bytes the values hold, or the attribute work of the elements in them.
    size: usize,
    /// The steps a reader takes to find the entities ([`lookup_steps`]).
    steps: usize,
}

impl Cost {
    const UNLIMITED: Cost = Cost { size: usize::MAX, steps: usize::MAX };

    /// The bytes the references expand to, for a cost of [`EntityAllowance::cost`].
    pub(crate) fn bytes(self) -> usize {
        self.size
    }

    fn plus(self, other: Cost) -> Cost {
        Cost { size: self.size.saturating_add(other.size), steps: self.steps.saturating_add(other.steps) }
    }

    fn max(self, other: Cost) -> Cost {
        Cost { size: self.size.max(other.size), steps: self.steps.max(other.steps) }
    }

    fn within(self, most: Cost) -> bool {
        self.size <= most.size && self.steps <= most.steps
    }
}

/// The sum of `own` (given an entity's name and value) over the values that a reference to entity
/// `name` expands to, references in its value followed: with a value's length, the bytes it expands
/// to. With it, how many levels of entities that is, `name` the first. All zero for an entity that
/// isn't declared and for one of [`PREDEFINED`], whose declared value a reader never uses. None when
/// the levels go on past [`MAX_NESTING`], `depth` of them being above `name`. Each value is read
/// once: `memo` holds what the entities already followed come to.
fn expanded<'a>(
    name: &'a str,
    entities: &HashMap<&'a str, Vec<&'a str>>,
    own: &impl Fn(&str, &str) -> Cost,
    memo: &mut HashMap<&'a str, (Cost, u32)>,
    depth: u32,
) -> Option<(Cost, u32)> {
    if PREDEFINED.contains(&name) {
        return Some((Cost::default(), 0));
    }
    if let Some(&(sum, levels)) = memo.get(name) {
        return (depth + levels <= MAX_NESTING).then_some((sum, levels));
    }
    let Some(values) = entities.get(name) else { return Some((Cost::default(), 0)) };
    if depth >= MAX_NESTING {
        return None;
    }
    let (mut most, mut below) = (Cost::default(), 0u32);
    for value in values {
        let mut total = own(name, value);
        for inner in references(value) {
            let (sum, levels) = expanded(inner, entities, own, memo, depth + 1)?;
            total = total.plus(sum);
            below = below.max(levels);
        }
        most = most.max(total);
    }
    memo.insert(name, (most, below + 1));
    Some((most, below + 1))
}

/// `total` and what every reference in `svg` to one of `entities` adds to it ([`expanded`]). None
/// when that is more than `most`. Entities that nest too deep come to [`Cost::UNLIMITED`].
fn references_come_to<'a>(
    svg: &'a str,
    entities: &HashMap<&'a str, Vec<&'a str>>,
    own: &impl Fn(&str, &str) -> Cost,
    mut total: Cost,
    most: Cost,
) -> Option<Cost> {
    let mut memo = HashMap::new();
    for name in references(svg) {
        let Some((sum, _)) = expanded(name, entities, own, &mut memo, 0) else {
            return (most == Cost::UNLIMITED).then_some(most);
        };
        total = total.plus(sum);
        if !total.within(most) {
            return None;
        }
    }
    Some(total)
}

/// The steps a reader takes to find the entity `name` among `count` declarations, `same_length` of
/// which have a name as long as `name`: one for each declaration, and one more for every
/// [`NAME_STEP`] bytes of each name it has to compare with this one. Names of one length can start
/// alike, so each of those is read to its end.
fn lookup_steps(name: &str, count: usize, same_length: usize) -> usize {
    count.saturating_add(same_length.saturating_mul(name.len() / NAME_STEP))
}

/// What the entity references of one or more documents may still come to. The SVG documents
/// embedded in a drawing share one, so that many small ones can't do together what one file may not.
#[derive(Debug)]
pub(crate) struct EntityAllowance(Cost);

impl EntityAllowance {
    /// One whose references may expand to `bytes` in all, in [`MAX_ENTITY_STEPS`].
    pub(crate) fn new(bytes: usize) -> Self {
        EntityAllowance(Cost { size: bytes, steps: MAX_ENTITY_STEPS })
    }

    /// What the entity references of `svg` come to, for [`EntityAllowance::spend`]. None when that
    /// is more than is left.
    pub(crate) fn cost(&self, svg: &str) -> Option<Cost> {
        let entities = declared(svg);
        if entities.is_empty() {
            return Some(Cost::default());
        }
        if has_overlong_name(&entities) {
            return None;
        }
        let mut count = 0usize;
        let mut of_length: HashMap<usize, usize> = HashMap::new();
        for (name, values) in &entities {
            // A reader keeps every declaration of a name.
            count += values.len();
            *of_length.entry(name.len()).or_default() += values.len();
        }
        let steps = |name: &str| lookup_steps(name, count, of_length.get(&name.len()).copied().unwrap_or(0));
        let own = |name: &str, value: &str| Cost { size: value.len(), steps: steps(name) };
        references_come_to(svg, &entities, &own, Cost::default(), self.0)
    }

    /// Takes `cost` from what is left, once a reader is to expand the references. False, with
    /// nothing taken, when less than that is left.
    pub(crate) fn spend(&mut self, cost: Cost) -> bool {
        let enough = cost.within(self.0);
        if enough {
            self.0 = Cost { size: self.0.size - cost.size, steps: self.0.steps - cost.steps };
        }
        enough
    }
}

/// Whether one of `entities` has a name longer than [`references`] looks for. Its value isn't
/// recorded, so a check that reads the values refuses the document instead.
fn has_overlong_name(entities: &HashMap<&str, Vec<&str>>) -> bool {
    entities.keys().any(|name| name.len() > MAX_NAME)
}

/// Whether the references to the entities `svg` declares expand to more than `most` bytes in
/// all, or take a reader more than 2^28 steps to find, however little the values hold. A reader
/// goes through the declarations for each reference: a step for each one, and a step for every 8
/// bytes of a name as long as the reference's. False for a file that declares none.
pub fn entities_expand_past(svg: &str, most: usize) -> bool {
    EntityAllowance::new(most).cost(svg).is_none()
}

/// Whether the document type of `svg` declares an entity whose value holds markup (a `<`). Such
/// an entity becomes elements where it is referenced, so what the text shows of the tree is not
/// what a reader builds; drawing apps declare entities for namespace names only. A caller may
/// refuse these outright instead of counting them ([`prescan`] counts them ten times). Text that
/// only looks like a declaration in another entity's value counts too; comments are skipped.
/// `&#60;` is text, not markup, and a declaration (`<!ELEMENT …>`) in a parameter entity's value
/// becomes no element. The value of an entity whose name is longer than 256 bytes isn't read: it
/// counts as markup.
pub fn entity_holds_markup(svg: &str) -> bool {
    let declaration = |rest: &str| rest.strip_prefix('!').is_some_and(|kind| kind.starts_with(|c: char| c.is_ascii_alphabetic()));
    let entities = declared(svg);
    has_overlong_name(&entities) || entities.values().flatten().any(|value| value.split('<').skip(1).any(|rest| !declaration(rest)))
}

/// The most attributes one element may have, as a limit for [`too_wide`]: real elements have a
/// few dozen at most, and SVG's attribute set is a few hundred names in total.
pub const MAX_ATTRIBUTES: usize = 4096;

/// The most the duplicate-attribute checks of an XML reader may cost over a whole document, as
/// a limit for [`too_wide`]: the sum over all elements of the attribute count squared and the
/// steps for namespaces (a real file with 100,000 elements of 20 attributes is 40 million).
pub const MAX_ATTRIBUTE_WORK: usize = 1 << 28;

/// Whether an element of `svg` has more than `most` attributes, or all elements cost more than
/// `most_work`. An element costs its attribute count squared, as an XML reader checks each
/// attribute against the earlier ones on its element, so an element with millions of them is
/// quadratic work before any other limit applies. To that it adds its namespaces: a reader goes
/// through the ones in scope for the element's name and for each attribute with a prefix, and an
/// element that declares one gets a list of its own, to which a reader copies each one in scope
/// around it after a search of that list. Counted as quoted values per start tag,
/// before a reader sees them; the declarations of a document type count as one element, as
/// entities can hold elements, and the elements in an entity's value count again at each
/// reference to it, with as many namespaces around them as there can be. Also true when an
/// entity's name is longer than 256 bytes, as its value isn't read, when the file refers to
/// an entity whose value has a start tag without its end tag or the reverse, when entities with
/// elements refer to one another more than 16 deep, and when more than 65,536 elements that declare a
/// namespace are in one another.
pub fn too_wide(svg: &str, most: usize, most_work: usize) -> bool {
    document_attribute_work(svg, most, most_work).is_none()
}

/// What all elements of `svg` cost, as [`too_wide`] counts it. None when that is true.
pub(crate) fn document_attribute_work(svg: &str, most: usize, most_work: usize) -> Option<usize> {
    let (mut work, mut names) = (0usize, 0usize);
    each_element(svg.as_bytes(), |element| {
        work = work.saturating_add(element.work(0));
        names = names.max(element.names);
        element.attributes > most || work > most_work
    })?;
    if !svg.contains("<!ENTITY") {
        return Some(work);
    }
    let entities = declared(svg);
    if has_overlong_name(&entities) {
        return None;
    }
    // The most names that can have a namespace around an element in an entity's value: those around
    // the reference, and those that the values leading to it declare, each once. A value leads to
    // others only when it holds a reference and something refers to its entity.
    let declared_in = |values: &Vec<&str>| values.iter().filter(|value| value.contains('&')).map(|value| names_in(value)).max().unwrap_or(0);
    let mut leading: Vec<(&str, usize)> =
        entities.iter().map(|(name, values)| (*name, declared_in(values))).filter(|(_, declared)| *declared > 0).collect();
    if !leading.is_empty() {
        let wanted: HashSet<&str> = leading.iter().map(|(name, _)| *name).collect();
        let referenced: HashSet<&str> = references(svg).filter(|name| wanted.contains(name)).collect();
        leading.retain(|(name, _)| referenced.contains(name));
    }
    let around = leading.iter().fold(names, |sum, (_, declared)| sum.saturating_add(*declared));
    // Namespace entities, the usual ones, add nothing where they are referenced.
    let entities = leading_to_attributes(entities, around);
    if entities.is_empty() {
        return Some(work);
    }
    // Whether the file refers to a value that holds a part of an element.
    let in_part = std::cell::Cell::new(false);
    let own = |_: &str, value: &str| {
        let size = attribute_work(value, around).unwrap_or_else(|| {
            in_part.set(true);
            usize::MAX
        });
        Cost { size, steps: 0 }
    };
    let (total, most) = (Cost { size: work, steps: 0 }, Cost { size: most_work, steps: usize::MAX });
    let cost = references_come_to(svg, &entities, &own, total, most)?;
    // `own` has no steps, so a cost with steps is that of entities that nest too deep to be read.
    (!in_part.get() && cost.steps == 0).then_some(cost.size)
}

/// The `entities` whose values add attribute work with `around` names in scope, and those that refer
/// to one of them, directly or through others. The rest add none, however deep they refer to one
/// another.
fn leading_to_attributes<'a>(mut entities: HashMap<&'a str, Vec<&'a str>>, around: usize) -> HashMap<&'a str, Vec<&'a str>> {
    let mut leading: HashSet<&'a str> =
        entities.iter().filter(|(_, values)| values.iter().any(|value| attribute_work(value, around) != Some(0))).map(|(name, _)| *name).collect();
    if leading.is_empty() {
        return HashMap::new();
    }
    let mut referrers: HashMap<&'a str, Vec<&'a str>> = HashMap::new();
    for (name, values) in &entities {
        for inner in values.iter().copied().flat_map(references) {
            if !entities.contains_key(inner) {
                continue;
            }
            // Once for each entity, however often its values repeat the reference.
            let names = referrers.entry(inner).or_default();
            if names.last() != Some(name) {
                names.push(*name);
            }
        }
    }
    let mut found: Vec<&'a str> = leading.iter().copied().collect();
    while let Some(name) = found.pop() {
        for referrer in referrers.remove(name).unwrap_or_default() {
            if leading.insert(referrer) {
                found.push(referrer);
            }
        }
    }
    entities.retain(|name, _| leading.contains(name));
    entities
}

/// What the elements in `value`, the value of an entity, add to the attribute work ([`too_wide`])
/// each time it is referenced where `around` names have a namespace. None for a value that
/// ends inside a tag that has attributes, as a reader may add those to the next element's, and for
/// one with a start tag or an end tag alone, as a reader may take the elements after the reference
/// for its content. XML doesn't allow such values.
fn attribute_work(value: &str, around: usize) -> Option<usize> {
    let mut work = 0usize;
    let paired = each_element(value.as_bytes(), |element| {
        work = work.saturating_add(element.work(around));
        !element.closed && element.attributes > 0
    })?;
    paired.then_some(work)
}

/// The most names that have a namespace at once by the declarations in `value`.
fn names_in(value: &str) -> usize {
    let mut names = 0usize;
    each_element(value.as_bytes(), |element| {
        names = names.max(element.names);
        false
    });
    names
}

/// An element of an XML text, as [`each_element`] counts it.
struct Element {
    attributes: usize,
    /// Whether the text closes its start tag.
    closed: bool,
    /// Whether it declares a namespace.
    declares: bool,
    /// How many names have a namespace around it.
    around: usize,
    /// How many have one in it.
    names: usize,
    /// Its name and the attributes with a prefix: a reader looks up the namespace of each.
    lookups: usize,
}

impl Element {
    /// What it costs an XML reader ([`too_wide`]) in a place where `around` more names have a
    /// namespace than its text shows.
    fn work(&self, around: usize) -> usize {
        let names = self.names.saturating_add(around);
        let copied = if self.declares { self.around.saturating_add(around).saturating_mul(names) } else { 0 };
        self.attributes.saturating_mul(self.attributes).saturating_add(copied).saturating_add(self.lookups.saturating_mul(names))
    }
}

/// The most declarations of one element that [`each_element`] tells apart. XML readers refuse an
/// element with more, as they keep no more than 65,536 namespaces and no name twice.
const MAX_DECLARED: usize = 1 << 16;

/// The most elements that declare a namespace [`each_element`] follows into one another, so that what
/// it keeps of them stays small in a document of millions. Real files nest a few dozen elements.
const MAX_DECLARING: usize = 1 << 16;

/// The names that have a namespace at one place of an XML text.
#[derive(Default)]
struct Scope<'d> {
    /// How many elements are open.
    depth: usize,
    /// The open elements that declare a namespace, each by its depth and the names it declares.
    declaring: Vec<(usize, Vec<&'d [u8]>)>,
    /// How many open elements declare each name.
    names: HashMap<&'d [u8], usize>,
}

impl<'d> Scope<'d> {
    /// Goes into an element that declares the names `own`. False when that is one more than
    /// [`MAX_DECLARING`].
    fn open(&mut self, own: Vec<&'d [u8]>) -> bool {
        self.depth += 1;
        if own.is_empty() {
            return true;
        }
        if self.declaring.len() >= MAX_DECLARING {
            return false;
        }
        for name in &own {
            *self.names.entry(*name).or_default() += 1;
        }
        self.declaring.push((self.depth, own));
        true
    }

    /// Goes out of the innermost element. False when none is open.
    fn close(&mut self) -> bool {
        if self.depth == 0 {
            return false;
        }
        if self.declaring.last().is_some_and(|(depth, _)| *depth == self.depth) {
            for name in self.declaring.pop().map(|(_, own)| own).unwrap_or_default() {
                if let Some(count) = self.names.get_mut(name) {
                    *count -= 1;
                    if *count == 0 {
                        self.names.remove(name);
                    }
                }
            }
        }
        self.depth -= 1;
        true
    }
}

/// The name of the attribute whose value starts after `text`, which ends with the name, a `=` and
/// any white space around that.
fn attribute_name(text: &[u8]) -> &[u8] {
    let name = text.trim_ascii_end();
    let name = name.strip_suffix(b"=").unwrap_or(name).trim_ascii_end();
    name.rsplit(u8::is_ascii_whitespace).next().unwrap_or_default()
}

/// Gives `stop` each element in the XML text `data`, and ends at the first it is true of. A
/// document type is one element, with half its quotes as attributes. None when `stop` ended it or
/// more than [`MAX_DECLARING`] elements that declare a namespace are in one another, and else whether
/// each start tag has an end tag and the reverse. A start tag that the text doesn't close counts as
/// neither. An end tag that it doesn't close counts only where it ends an element, as it is text in
/// the value of an attribute.
fn each_element<'d>(data: &'d [u8], mut stop: impl FnMut(&Element) -> bool) -> Option<bool> {
    let (mut scope, mut paired) = (Scope::<'d>::default(), true);
    let mut i = 0usize;
    while let Some(off) = data.get(i..).and_then(|r| r.iter().position(|b| *b == b'<')) {
        i += off;
        let rest = data.get(i..).unwrap_or(&[]);
        if rest.starts_with(b"<!--") {
            i = past(data, i + 4, b"-->");
        } else if rest.starts_with(b"<![CDATA[") {
            i = past(data, i + 9, b"]]>");
        } else if rest.starts_with(b"<!DOCTYPE") {
            // To the `>` after the `]` closing its subset (its first `>` when it has none),
            // quoted literals, comments and instructions skipped.
            let head = declaration_end(data, i);
            let end = if data.get(head.wrapping_sub(1)) == Some(&b'[') { past(data, subset_end(data, head), b">") } else { head };
            let quotes = data.get(i..end).unwrap_or(&[]).iter().filter(|b| matches!(**b, b'"' | b'\'')).count();
            if stop(&Element { attributes: quotes / 2, closed: true, declares: false, around: 0, names: 0, lookups: 0 }) {
                return None;
            }
            i = end;
        } else if rest.starts_with(b"<?") {
            i = past(data, i + 2, b"?>");
        } else if rest.starts_with(b"<!") {
            i = past(data, i + 2, b">");
        } else if !starts_name(rest.strip_prefix(b"</").or_else(|| rest.strip_prefix(b"<"))) {
            // Every tag has a name, so this is a `<` in text, which an entity's value may hold.
            i += 1;
        } else if rest.starts_with(b"</") {
            let end = rest.iter().position(|c| *c == b'>');
            let ended = scope.close();
            paired &= ended || end.is_none();
            i = end.map_or(data.len(), |n| i + n + 1);
        } else {
            // A start tag: to its `>` outside quotes.
            let (mut quote, mut j, mut attributes) = (None, i + 1, 0usize);
            let (mut own, mut lookups) = (Vec::new(), 1usize);
            // Where the text before the next attribute's value starts.
            let mut before = j;
            while let Some(&c) = data.get(j) {
                match quote {
                    Some(q) if c == q => {
                        quote = None;
                        before = j + 1;
                    }
                    Some(_) => {}
                    None if c == b'"' || c == b'\'' => {
                        quote = Some(c);
                        attributes += 1;
                        let name = attribute_name(data.get(before..j).unwrap_or_default());
                        if name == b"xmlns" || name.starts_with(b"xmlns:") {
                            if own.len() < MAX_DECLARED {
                                own.push(name);
                            }
                        } else if name.contains(&b':') {
                            lookups += 1;
                        }
                    }
                    None if c == b'>' => break,
                    None => {}
                }
                j += 1;
            }
            let (closed, declares, around) = (j < data.len(), !own.is_empty(), scope.names.len());
            if closed && !scope.open(own) {
                return None;
            }
            if stop(&Element { attributes, closed, declares, around, names: scope.names.len(), lookups }) {
                return None;
            }
            if closed && data.get(j - 1) == Some(&b'/') {
                scope.close();
            }
            i = j + 1;
        }
    }
    Some(paired && scope.depth == 0)
}

/// What one pass over the XML text of an SVG finds before any XML reader ([`prescan`]).
pub struct Prescan<'s> {
    /// Whether the elements nest deeper than the cap. The pass stops there.
    pub too_deep: bool,
    /// Deepest element nesting observed (markup entities count ten times, and one whose tags do
    /// not balance makes this `usize::MAX`).
    pub depth: usize,
    /// Deepest stack of unclosed source elements, excluding self-closing leaves.
    pub open_depth: usize,
    /// The text with each data URL in an element's attribute values left out: a `data:` value's
    /// quotes kept, a `url(…)`'s parentheses and quotes. Borrowed when there is none, and the
    /// whole text when `too_deep`. An embedded picture is a data URL and most of the text when
    /// there is one, and no tag, attribute name, selector or CSS declaration can be inside it:
    /// substring searches for markers go over this instead of the text.
    pub markers: Cow<'s, str>,
}

/// Do the elements of the XML text `svg` nest deeper than `most`? See [`prescan`].
pub fn deeper_than(svg: &str, most: usize) -> bool {
    prescan(svg, most).too_deep
}

/// The one pass, with elements allowed to nest `most` deep (the root alone is 1): tags are
/// counted as the text has them; the deepest markup in the value of one of a document type's
/// entities counts ten times (how deep entities may refer to one another), on top of the deepest
/// element. Each value is measured on its own, and one whose tags do not balance has no depth of
/// its own to count: it is deeper than any `most` but `usize::MAX`. Comments, character data and
/// processing instructions hold no elements, and a `>` or a tag inside a quoted attribute value
/// is not one.
pub fn prescan(svg: &str, most: usize) -> Prescan<'_> {
    let b = svg.as_bytes();
    // The `data:` attribute values seen: each from past its opening quote to its closing quote.
    let mut data_values: Vec<(usize, usize)> = vec![];
    let is = |at: usize, what: &[u8]| b.get(at..at + what.len()).is_some_and(|v| v.eq_ignore_ascii_case(what));
    // The end of the tag starting at `from` (past its `>`), and whether it closes itself. An
    // element's `data:` values are noted, and in its other values (a `style`, a `fill`) the data
    // URL of each `url(…)`, up to its closing quote or `)`: what follows it, `display:none` say,
    // stays. The document type's quoted values are entities, whose markup becomes elements, so
    // none of them is. Where a URL's end is unclear, less is left out, never more.
    // The first `what` or `quote` at or after `at`: a data URL's end, or its value's.
    let next = |at: usize, what: u8, quote: u8| b.get(at..).and_then(|rest| rest.iter().position(|c| *c == what || *c == quote)).map(|n| at + n);
    let mut tag_end = |from: usize, element: bool| {
        let mut quote = None;
        let mut i = from;
        while let Some(&c) = b.get(i) {
            match quote {
                None if c == b'"' || c == b'\'' => {
                    quote = Some(c);
                    // A `data:` value: one search for its closing quote, not a step a byte.
                    if element && is(i + 1, b"data:") {
                        let Some(end) = next(i + 1, c, c) else { return (b.len(), false) };
                        data_values.push((i + 1, end));
                        i = end;
                        continue;
                    }
                }
                None if c == b'>' => return (i + 1, b.get(i.wrapping_sub(1)) == Some(&b'/')),
                Some(q) if c == q => quote = None,
                Some(q) if element && is(i, b"url(") => {
                    let at = b.get(i + 4..).and_then(|rest| rest.iter().position(|c| !c.is_ascii_whitespace())).map_or(b.len(), |n| i + 4 + n);
                    let (at, close) = match b.get(at) {
                        Some(&inner @ (b'"' | b'\'')) if inner != q => (at + 1, inner),
                        _ => (at, b')'),
                    };
                    // Its data URL, up to the byte that closes it; a value that ends first keeps it.
                    if is(at, b"data:") {
                        let Some(end) = next(at, close, q) else { return (b.len(), false) };
                        if b.get(end) == Some(&close) {
                            data_values.push((at, end));
                        }
                        i = end;
                        continue;
                    }
                }
                _ => {}
            }
            i += 1;
        }
        (b.len(), false)
    };
    // (now, deepest) of the elements, and the deepest markup in one entity's value.
    let (mut elements, mut entities, mut open_depth) = ((0usize, 0usize), 0usize, 0usize);
    let mut i = 0;
    while let Some(at) = b.get(i..).and_then(|rest| rest.iter().position(|c| *c == b'<')).map(|at| i + at) {
        let rest = b.get(at..).unwrap_or_default();
        // Each ends as XML readers end it, at the first close past its whole opening mark: the
        // dashes of a `<!--` are no part of its `-->`.
        i = if rest.starts_with(b"<!--") {
            past(b, at + 4, b"-->")
        } else if rest.starts_with(b"<![CDATA[") {
            past(b, at + 9, b"]]>")
        } else if rest.starts_with(b"<?") {
            past(b, at + 2, b"?>")
        } else if rest.starts_with(b"<!") {
            // The start of a document type, up to its first declaration, or one of its
            // declarations: only an entity's value holds markup.
            let end = declaration_end(b, at);
            count_doctype_bytes(end.saturating_sub(at));
            if let Some(value) = b.get(at..end).and_then(entity_value) {
                entities = entities.max(markup_depth(value));
            }
            end
        } else if rest.starts_with(b"</") {
            elements.0 = elements.0.saturating_sub(1);
            tag_end(at, false).0
        } else {
            let (end, empty) = tag_end(at, true);
            elements.1 = elements.1.max(elements.0 + 1);
            elements.0 += usize::from(!empty);
            end
        };
        let depth = elements.1.saturating_add(entities.saturating_mul(10));
        if depth > most {
            return Prescan { too_deep: true, depth, open_depth, markers: Cow::Borrowed(svg) };
        }
        open_depth = open_depth.max(elements.0);
    }
    let markers = if data_values.is_empty() {
        Cow::Borrowed(svg)
    } else {
        let mut text = String::with_capacity(svg.len().saturating_sub(data_values.iter().map(|(start, end)| end.saturating_sub(*start)).sum()));
        let mut from = 0;
        for &(start, end) in &data_values {
            // Each end is at a quote or a `)`, so both are character boundaries.
            text.push_str(svg.get(from..start).unwrap_or_default());
            from = end;
        }
        text.push_str(svg.get(from..).unwrap_or_default());
        Cow::Owned(text)
    };
    Prescan { too_deep: false, depth: elements.1.saturating_add(entities.saturating_mul(10)), open_depth, markers }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEPTH: usize = 256;

    fn too_deep(svg: &str) -> bool {
        deeper_than(svg, DEPTH)
    }

    fn expansion_too_large(svg: &str) -> bool {
        entities_expand_past(svg, MAX_ENTITY_EXPANSION)
    }

    #[test]
    fn a_repeated_large_entity_is_too_large_and_a_namespace_entity_is_not() {
        // (the limit is passed in: the same arithmetic as `MAX_ENTITY_EXPANSION` over entities 256 times smaller, which
        // only expand to 16 references' worth, so the strings the test builds and scans stay small)
        let big = "x".repeat(1 << 16);
        let expansion_too_large = |svg: &str| entities_expand_past(svg, 16 << 16);
        let refs = "&a;".repeat(20);
        let bomb = format!("<!DOCTYPE svg [<!ENTITY a \"{big}\">]><svg xmlns=\"http://www.w3.org/2000/svg\" id=\"{refs}\"/>");
        assert!(expansion_too_large(&bomb));
        let nested = format!("<!DOCTYPE svg [<!ENTITY a \"{big}\"><!ENTITY b \"{}\">]><svg id=\"{}\"/>", "&a;".repeat(8), "&b;".repeat(8));
        assert!(expansion_too_large(&nested));
        let ns = "<!DOCTYPE svg [<!ENTITY ns_svg \"http://www.w3.org/2000/svg\">]><svg xmlns=\"&ns_svg;\"/>";
        assert!(!expansion_too_large(ns));
        assert!(!expansion_too_large("<svg a=\"&amp;&#10;\"/>"));
        // Many `&`s with no `;` after them are read in linear time.
        let ampersands = format!("<!DOCTYPE svg [<!ENTITY a \"x\">]><svg id=\"{}\"/>", "&".repeat(1 << 20));
        // Each search ends at the next `&`, so no byte is read twice; a quadratic read is past this
        // limit long before its end.
        NAME_BYTES.with(|read| read.set(0));
        NAME_BYTE_LIMIT.with(|limit| limit.set(ampersands.len()));
        assert!(!expansion_too_large(&ampersands));
        NAME_BYTE_LIMIT.with(|limit| limit.set(usize::MAX));
    }

    #[test]
    fn an_entity_holding_markup_is_found_and_a_namespace_entity_is_not() {
        assert!(entity_holds_markup("<!DOCTYPE svg [<!ENTITY a \"<g><rect/></g>\">]><svg>&a;</svg>"));
        assert!(entity_holds_markup("<!DOCTYPE svg [<!ENTITY ns 'http://x'><!ENTITY b '<g/>'>]><svg/>"));
        assert!(!entity_holds_markup("<!DOCTYPE svg [<!ENTITY ns_svg \"http://www.w3.org/2000/svg\">]><svg xmlns=\"&ns_svg;\"/>"));
        assert!(!entity_holds_markup("<!DOCTYPE svg [<!ENTITY lt \"&#60;\">]><svg/>"));
        assert!(!entity_holds_markup("<svg><g/></svg>"));
    }

    fn wide(svg: &str) -> bool {
        too_wide(svg, MAX_ATTRIBUTES, MAX_ATTRIBUTE_WORK)
    }

    #[test]
    fn an_element_with_thousands_of_attributes_is_too_wide() {
        let many = |n: usize| (0..n).map(|i| format!(" a{i}=\"1\"")).collect::<String>();
        assert!(!wide(&format!("<svg{}/>", many(4096))));
        assert!(wide(&format!("<svg><g{}/></svg>", many(4097))));
        assert!(!wide(&format!("<svg>{}</svg>", "<g a='1' b='2'/>".repeat(10_000))), "per element, not per file");
        assert!(too_wide("<svg a='1' b='2' c='3'/>", 2, usize::MAX) && !too_wide("<svg a='1' b='2' c='3'/>", 3, usize::MAX));
        assert!(!wide("<svg><!-- ' \" ' \" --><![CDATA[ '' \"\" ]]></svg>"), "quotes outside tags are no attributes");
    }

    #[test]
    fn attribute_work_is_bounded_over_the_whole_document_and_its_dtd() {
        let many = |n: usize| (0..n).map(|i| format!(" a{i}=\"1\"")).collect::<String>();
        let tag = format!("<g{}/>", many(4000));
        assert!(!wide(&format!("<svg>{}</svg>", tag.repeat(10))));
        assert!(wide(&format!("<svg>{}</svg>", tag.repeat(40))), "each element is within the limit, all together are not");
        let dtd = format!("<!DOCTYPE svg [<!ENTITY e '<g{}/>'>]><svg>&e;</svg>", many(5000));
        assert!(wide(&dtd), "entities can hold elements");
        assert!(!wide("<?xml version='1.0'?><!DOCTYPE svg [<!ENTITY ns 'http://www.w3.org/2000/svg'>]><svg/>"));
    }

    /// A file whose document type declares `entities` and whose root holds `body`.
    fn declaring(entities: &str, body: &str) -> String {
        format!("<!DOCTYPE svg [{entities}]><svg>{body}</svg>")
    }

    #[test]
    fn the_attributes_in_an_entity_count_at_each_reference() {
        // Three attributes, and four pairs of quotes in the document type.
        let entity = "<!ENTITY a \"<g x='1' y='2' z='3'/>\">";
        let (each, declared) = (3 * 3, 4 * 4);
        for times in [0, 1, 5] {
            let text = declaring(entity, &"&a;".repeat(times));
            let work = declared + times * each;
            assert!(reads(&text) && !too_wide(&text, 4, work) && too_wide(&text, 4, work - 1), "{times}");
        }
        // Through another entity, whose own two references count as well, on top of the elements
        // that the file itself has.
        let nested = declaring(&format!("{entity}<!ENTITY b '&a;&a;'>"), "<g x='1' y='2'/>&b;&b;&b;");
        let work = 5 * 5 + 2 * 2 + (2 + 3 * 2) * each;
        assert!(reads(&nested) && !too_wide(&nested, 5, work) && too_wide(&nested, 5, work - 1));
    }

    #[test]
    fn an_entity_without_attributes_adds_no_attribute_work() {
        let entities = "<!ENTITY ns 'http://www.w3.org/2000/svg'><!ENTITY t '1 < \"2\"'><!ENTITY g '<g></g>'>";
        let text = declaring(entities, &format!("{}<g id=\"{}\"/>", "&g;".repeat(50), "&ns;&t;".repeat(50)));
        // Four pairs of quotes in the document type, and the one attribute.
        assert!(reads(&text) && !too_wide(&text, 4, 4 * 4 + 1));
        assert!(!wide(&declaring("<!ENTITY a '&a;'>", "&a;")), "nor does one that refers to itself");
        assert!(wide(&declaring("<!ENTITY a \"<g x='1'/>&a;\">", "&a;")), "unless it has attributes to repeat");
        // Nor when another entity has attributes, unless the one that repeats leads to them.
        let other = "<!ENTITY b \"<g x='1'/>\">";
        assert!(!wide(&declaring(&format!("<!ENTITY a '&a;'>{other}"), "&a;&b;")));
        assert!(wide(&declaring(&format!("<!ENTITY a '&a;&c;'><!ENTITY c '&b;'>{other}"), "&a;")));
    }

    #[test]
    fn the_namespaces_in_scope_add_to_the_attribute_work() {
        // The root costs its two attributes squared, and one look through two names for its own name.
        let root = 2 * 2 + 2;
        for (body, added) in [
            ("", 0),
            ("<g/>", 2),
            ("<g a:x='1'/>", 1 + 2 * 2),
            // Its own list: each name around it against all names in it, which the lookup goes through too.
            ("<g xmlns:c='3'/>", 1 + 2 * 3 + 3),
            ("<g\n xmlns:c = \"3\" ></g >", 1 + 2 * 3 + 3),
            ("<g xmlns='3'/>", 1 + 2 * 3 + 3),
            // One that it declares again is not one more.
            ("<g xmlns:a='3'/>", 1 + 2 * 2 + 2),
            ("<g xmlns:a='3'><g xmlns:a='1'/></g>", 2 * (1 + 2 * 2 + 2)),
            // A name ends with the element that declares it.
            ("<g xmlns:c='3'><g/></g><g/>", (1 + 2 * 3 + 3) + 3 + 2),
            ("<g xmlns:c='3'/><g/>", (1 + 2 * 3 + 3) + 2),
            ("<g xmlns:a='3'/><g/>", (1 + 2 * 2 + 2) + 2),
            ("<!--<g xmlns:c='3'>--><![CDATA[<g xmlns:c='3'>]]><?p <g xmlns:c='3'>?><g/>", 2),
            ("<g x=' xmlns:c='/>", 1 + 2),
            ("<g xmlnsc='3'/>", 1 + 2),
        ] {
            let text = format!("<svg xmlns:a='1' xmlns:b='2'>{body}</svg>");
            assert!(reads(&text), "{body}");
            assert_eq!(document_attribute_work(&text, 2, usize::MAX), Some(root + added), "{body}");
        }
    }

    #[test]
    fn an_element_in_an_entity_has_the_most_namespaces_around_it() {
        // Two pairs of quotes in the document type, and the root of two attributes.
        let (declared, root) = (2 * 2, 2 * 2 + 2);
        let file = |value: &str, body: &str| format!("<!DOCTYPE svg [<!ENTITY e \"{value}\">]><svg xmlns:a='1' xmlns:b='2'>{body}</svg>");
        // The two of the root are around it, and one more in it.
        let each = 1 + 2 * 3 + 3;
        for times in [0, 1, 3] {
            let text = file("<g xmlns:c='3'/>", &"&e;".repeat(times));
            assert!(reads(&text), "{times}");
            assert_eq!(document_attribute_work(&text, 2, usize::MAX), Some(declared + root + times * each), "{times}");
        }
        // One that holds half an element is refused where the file refers to it.
        for (value, body) in [("<g>", "&e;<g/></g>"), ("</g>", "<g>&e;<g/>")] {
            assert!(wide(&file(value, body)), "{value}");
            assert!(too_wide(&file(value, body), usize::MAX, usize::MAX), "{value}");
            assert!(!wide(&file(value, "<g/>")), "{value}");
        }
        // Entities that refer to one another too deep are refused, however much work is allowed.
        let chain: String = (0..MAX_NESTING).map(|i| format!("<!ENTITY e{} '&e{i};'>", i + 1)).collect();
        for (deepest, refused) in [(MAX_NESTING - 1, false), (MAX_NESTING, true)] {
            let text = declaring(&format!("<!ENTITY e0 '<g x=\"1\"/>'>{chain}"), &format!("&e{deepest};"));
            assert_eq!(too_wide(&text, usize::MAX, usize::MAX), refused, "{deepest}");
        }
    }

    #[test]
    fn an_entity_adds_its_namespaces_to_those_it_refers_to() {
        let outer = "<!ENTITY e '<g/>'><!ENTITY f '<g xmlns:a=\"1\" xmlns:b=\"2\">&e;</g>'>";
        // Four pairs of quotes are around the values and in them, and the root has no attribute.
        let declared = 4 * 4;
        for (body, added) in [
            // Two names are around both elements, and the outer one declares two more. The inner one
            // counts for the reference to `f`, and for the one that the value of `f` shows.
            ("&f;", (2 * 2 + 2 * 4 + 4) + 2 + 2),
            ("<g/>", 0),
        ] {
            let text = declaring(outer, body);
            assert!(reads(&text), "{body}");
            assert_eq!(document_attribute_work(&text, 4, usize::MAX), Some(declared + added), "{body}");
        }
        // Names that are around no reference add nothing to the elements of another entity.
        let names: String = (0..4000).map(|i| format!(" xmlns:n{i}=\"{i}\"")).collect();
        let text = declaring(&format!("<!ENTITY e '<g/>'><!ENTITY f '<g{names}/>'>"), &"&e;".repeat(100_000));
        assert!(!too_wide(&text, usize::MAX, MAX_ATTRIBUTE_WORK));
    }

    #[test]
    fn elements_that_declare_a_namespace_are_followed_only_so_far_into_one_another() {
        let file = |start: &str, count: usize| format!("{}{}", start.repeat(count), "</g>".repeat(count));
        for (start, count, refused) in [
            ("<g xmlns='x'>", MAX_DECLARING, false),
            ("<g xmlns='x'>", MAX_DECLARING + 1, true),
            // Nothing is kept of an element that declares none.
            ("<g>", MAX_DECLARING + 1, false),
        ] {
            assert_eq!(too_wide(&file(start, count), usize::MAX, usize::MAX), refused, "{count} times {start}");
        }
        // Side by side they are never in one another.
        let many = format!("<svg>{}</svg>", "<g xmlns='x'/>".repeat(MAX_DECLARING + 1));
        assert!(!too_wide(&many, usize::MAX, usize::MAX));
    }

    #[test]
    fn many_namespaces_that_elements_inherit_are_refused_and_a_few_repeated_ones_are_not() {
        let names: String = (0..4000).map(|i| format!(" xmlns:n{i}='{i}'")).collect();
        let file = |count: usize| format!("<svg{names}>{}</svg>", "<g xmlns:n0='x'/>".repeat(count));
        // 16 million for the root, and as much for each element in it.
        assert!(!wide(&file(10)));
        assert!(wide(&file(20)));
        // The usual three, declared again on each of many elements in one another and side by side.
        let usual = " xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' xmlns:x='http://example.com/x'";
        let group = format!("<g{usual}><g{usual}><path{usual} x:a='1' d=''/></g></g>");
        assert!(!wide(&format!("<svg{usual}>{}</svg>", group.repeat(10_000))));
    }

    /// `count` declarations of empty entities, with names of `length` bytes that start alike.
    fn empty_entities(count: usize, length: usize, mark: &str) -> String {
        (0..count).map(|i| format!("<!ENTITY {mark}{} ''>", entity_name(i, length))).collect()
    }

    fn entity_name(i: usize, length: usize) -> String {
        format!("n{i:0width$}", width = length - 1)
    }

    #[test]
    fn references_count_by_the_entities_declared_and_the_length_of_their_names() {
        let count = 1usize << 12;
        for mark in ["", "% "] {
            // A step for each name, and one more for every 8 bytes of it.
            for (length, each) in [(7, 1), (8, 2), (MAX_NAME, 33)] {
                let entities = empty_entities(count, length, mark);
                let reference = format!("&{};", entity_name(count - 1, length));
                let most = MAX_ENTITY_STEPS / (count * each);
                assert!(reads(&declaring(&entities, &reference)), "{length} {mark}");
                assert!(!expansion_too_large(&declaring(&entities, &reference.repeat(most))), "{length} {mark}");
                assert!(expansion_too_large(&declaring(&entities, &reference.repeat(most + 1))), "{length} {mark}");
                // In attribute values as well, and with no limit on the bytes.
                let quoted = declaring(&entities, &format!("<g id='{reference}'/>").repeat(most + 1));
                assert!(entities_expand_past(&quoted, usize::MAX), "{length} {mark}");
            }
        }
        // Names of another length are told apart by their length, so theirs adds nothing.
        let most = MAX_ENTITY_STEPS / count;
        let others = format!("{}<!ENTITY a ''>", empty_entities(count - 1, MAX_NAME, ""));
        assert!(!expansion_too_large(&declaring(&others, &"&a;".repeat(most))));
        assert!(expansion_too_large(&declaring(&others, &"&a;".repeat(most + 1))));
        // A few entities may be referred to that often.
        assert!(!expansion_too_large(&declaring("<!ENTITY a ''>", &"&a;".repeat(most + 1))));
    }

    #[test]
    fn documents_with_one_allowance_share_its_bytes_and_its_steps() {
        // Whether what is left is enough for `svg`, which then takes its part.
        let take = |shared: &mut EntityAllowance, svg: &str| shared.spend(EntityAllowance::new(MAX_ENTITY_EXPANSION).cost(svg).unwrap());
        let mut shared = EntityAllowance::new(5);
        let text = |times: usize| declaring("<!ENTITY a 'xx'>", &"&a;".repeat(times));
        assert!(take(&mut shared, &text(1)));
        assert!(!take(&mut shared, &text(2)), "3 bytes are left");
        assert!(take(&mut shared, &text(1)));
        assert!(!take(&mut shared, &text(1)));
        assert!(take(&mut shared, "<svg/>"), "one without entities needs none");

        let count = 1usize << 12;
        let entities = empty_entities(count, MAX_NAME, "");
        let half = MAX_ENTITY_STEPS / (count * 33) / 2 + 1;
        let text = declaring(&entities, &format!("&{};", entity_name(0, MAX_NAME)).repeat(half));
        let mut shared = EntityAllowance::new(MAX_ENTITY_EXPANSION);
        assert!(!expansion_too_large(&text) && take(&mut shared, &text));
        assert!(!take(&mut shared, &text), "two of them are past the steps of one");
    }

    #[test]
    fn references_to_empty_entities_count_by_how_many_entities_are_declared() {
        // Entities that nothing refers to, and the one or two that the file does.
        let others = |count: usize, mark: &str| (0..count).map(|i| format!("<!ENTITY {mark}e{i} ''>")).collect::<String>();
        let count = 1usize << 14;
        let most = MAX_ENTITY_STEPS / count;
        for mark in ["", "% "] {
            let entities = format!("{}<!ENTITY {mark}a ''>", others(count - 1, mark));
            assert!(reads(&declaring(&entities, "&a;")), "{mark}");
            assert!(!expansion_too_large(&declaring(&entities, &"&a;".repeat(most))), "{mark}");
            assert!(expansion_too_large(&declaring(&entities, &"&a;".repeat(most + 1))), "{mark}");
            // In attribute values as well, and with no limit on the bytes.
            let quoted = declaring(&entities, &"<g id='&a;'/>".repeat(most + 1));
            assert!(entities_expand_past(&quoted, usize::MAX), "{mark}");
        }
        // One name declared again and again counts each time, as a reader keeps every declaration.
        let repeated = "<!ENTITY a ''>".repeat(count);
        assert!(!expansion_too_large(&declaring(&repeated, &"&a;".repeat(most))));
        assert!(expansion_too_large(&declaring(&repeated, &"&a;".repeat(most + 1))));
        // Each reference to an entity that holds three others is four, on top of the three in the
        // declaration, which count like any other text.
        let nested = format!("{}<!ENTITY a ''><!ENTITY b '&a;&a;&a;'>", others(count - 2, ""));
        let times = (most - 3) / 4;
        assert!(!expansion_too_large(&declaring(&nested, &"&b;".repeat(times))));
        assert!(expansion_too_large(&declaring(&nested, &"&b;".repeat(times + 1))));
        // A few entities may be referred to that often. The characters XML names itself add
        // nothing, declared or not.
        assert!(!expansion_too_large(&declaring("<!ENTITY a ''>", &"&a;".repeat(most + 1))));
        let characters = "&amp;&lt;&gt;&quot;&apos;".repeat(most + 1);
        assert!(!expansion_too_large(&declaring(&repeated, &characters)));
        let own = PREDEFINED.map(|name| format!("<!ENTITY {name} ''>")).concat();
        assert!(!expansion_too_large(&declaring(&format!("{repeated}{own}"), &characters)));
        // One that refers to itself doesn't end the count, also with no limit on the bytes.
        let circular = format!("<!ENTITY z '&z;'>{repeated}");
        assert!(entities_expand_past(&declaring(&circular, &"&a;".repeat(most + 1)), usize::MAX));
    }

    #[test]
    fn the_characters_xml_names_add_nothing_whatever_a_file_declares_for_them() {
        for name in PREDEFINED {
            let reference = format!("&{name};");
            // One whose value names itself, referred to in the text and in another entity's value.
            let circular = format!("<!ENTITY {name} '{reference}'><!ENTITY a '{reference}'>");
            let text = declaring(&circular, &reference.repeat(5));
            assert!(reads(&text), "{name}");
            assert!(!entities_expand_past(&text, 0) && !entities_expand_past(&text, usize::MAX), "{name}");
            let inside = declaring(&circular, "&a;");
            assert!(reads(&inside), "{name}");
            assert!(!entities_expand_past(&inside, reference.len()) && entities_expand_past(&inside, reference.len() - 1), "{name}");
            // One whose value has attributes: only the four pairs of quotes in the document type count.
            let marked = declaring(&format!("<!ENTITY {name} \"<g x='1' y='2' z='3'/>\">"), &reference.repeat(5));
            assert!(reads(&marked) && !too_wide(&marked, 4, 4 * 4), "{name}");
        }
        // Any other entity that refers to itself is still refused, also with no limit on the bytes.
        assert!(entities_expand_past(&declaring("<!ENTITY z '&z;'>", "&z;"), usize::MAX));
    }

    #[test]
    fn entities_that_nest_too_deep_are_refused_in_any_order() {
        let most = MAX_NESTING as usize;
        // `count` entities, each but the last, which has an attribute, a reference to the next.
        let chain = |count: usize| -> Vec<String> {
            let value = |i: usize| if i + 1 == count { "<g x='1'/>".to_string() } else { format!("&e{};", i + 1) };
            (0..count).map(|i| format!("<!ENTITY e{i} \"{}\">", value(i))).collect()
        };
        for (count, refused) in [(most, false), (most + 1, true), (most + 2, true)] {
            let mut entities = chain(count);
            for order in ["first to last", "last to first"] {
                let text = declaring(&entities.concat(), "&e0;");
                assert_eq!(expansion_too_large(&text), refused, "{count}, {order}");
                assert_eq!(wide(&text), refused, "{count}, {order}");
                entities.reverse();
            }
        }
    }

    #[test]
    fn a_value_referenced_at_many_depths_is_read_once() {
        let deepest = MAX_NESTING as usize - 2;
        let chain: String = (0..deepest).map(|i| format!("<!ENTITY e{i} \"&big;&e{};\">", i + 1)).collect();
        let text = declaring(&format!("{chain}<!ENTITY big \"{}\">", "&".repeat(10_000)), "&e0;");
        // Each value is read in the text and once more on its own.
        NAME_BYTES.with(|read| read.set(0));
        NAME_BYTE_LIMIT.with(|limit| limit.set(2 * text.len()));
        assert!(!expansion_too_large(&text));
        NAME_BYTE_LIMIT.with(|limit| limit.set(usize::MAX));
    }

    #[test]
    fn a_referenced_entity_that_ends_inside_a_tag_with_attributes_is_too_wide() {
        let entities = "<!ENTITY a \"<g x='1'\"><!ENTITY b \"<g\">";
        let text = declaring(entities, "&a;<g/>");
        assert!(reads(&text) && wide(&text));
        // One nothing refers to, and one with no attribute.
        for body in ["<g/>", "&b;<g/>"] {
            let text = declaring(entities, body);
            assert!(reads(&text) && !wide(&text), "{body}");
        }
    }

    #[test]
    fn an_entity_whose_name_is_too_long_to_look_for_is_refused() {
        let file = |length: usize, value: &str| {
            let name = "n".repeat(length);
            declaring(&format!("<!ENTITY {name} \"{value}\">"), &format!("&{name};"))
        };
        let (longest, longer) = (file(MAX_NAME, "text"), file(MAX_NAME + 1, "<g x='1'/>"));
        assert!(reads(&longest) && !entity_holds_markup(&longest) && !wide(&longest));
        assert!(reads(&longer) && entity_holds_markup(&longer) && wide(&longer));
        assert!(entity_holds_markup(&file(MAX_NAME, "<g/>")), "the longest name's value is read");
    }

    #[test]
    fn declarations_in_comments_and_long_names_cannot_hide_a_large_entity() {
        let big = "x".repeat(1 << 20);
        let refs = "&a;".repeat(20);
        let commented = format!("<!DOCTYPE svg [<!-- <!ENTITY a \"x\"> --><!ENTITY a \"{big}\">]><svg id=\"{refs}\"/>");
        assert!(expansion_too_large(&commented));
        let in_value = format!("<!DOCTYPE svg [<!ENTITY c \"<!ENTITY a 'x'>\"><!ENTITY a \"{big}\">]><svg id=\"{refs}\"/>");
        assert!(expansion_too_large(&in_value));
        let long = "n".repeat(MAX_NAME + 1);
        let long_name = format!("<!DOCTYPE svg [<!ENTITY {long} \"x\">]><svg id=\"&{long};\"/>");
        assert!(expansion_too_large(&long_name));
    }

    #[test]
    fn a_comment_or_cdata_marker_in_a_literal_or_an_instruction_hides_no_declaration() {
        let big = "x".repeat(1 << 20);
        let refs = "&a;".repeat(20);
        let large = format!("<!ENTITY a \"{big}\">");
        for hidden in [
            format!("<!DOCTYPE svg [<!ENTITY c \"<!--\">{large}]>"),
            format!("<!DOCTYPE svg [<!ENTITY c '<![CDATA['>{large}]>"),
            format!("<!DOCTYPE svg SYSTEM \"<!--\" [{large}]>"),
            format!("<!DOCTYPE svg [<!NOTATION n SYSTEM '<!--'>{large}]>"),
            format!("<?pi <!-- ?><!DOCTYPE svg [{large}]>"),
            format!("<!DOCTYPE svg [<?pi <![CDATA[ ?>{large}]>"),
            format!("<!DOCTYPE svg [<!ELEMENT svg [<!-- >{large}]>"),
        ] {
            assert!(expansion_too_large(&format!("{hidden}<svg id=\"{refs}\"/>")));
        }
        assert!(entity_holds_markup("<?pi <!-- ?><!DOCTYPE svg [<!ENTITY m '<g/>'>]><svg/>"));
        // A real comment still hides a declaration-like text.
        assert!(!entity_holds_markup("<!DOCTYPE svg [<!-- <!ENTITY m '<g/>'> -->]><svg/>"));
    }

    #[test]
    fn markers_in_a_literal_hide_no_markup_from_the_depth_or_attribute_counts() {
        let tenth = DEPTH / 10 + 1;
        let nested = format!("{}{}", "<g>".repeat(tenth), "</g>".repeat(tenth));
        for bait in ["<!ENTITY c \"<!--\">", "<!ENTITY c \"<?\">", "<!ENTITY c \"]>\">", "<!ELEMENT svg ] >"] {
            assert!(too_deep(&format!("<!DOCTYPE svg [{bait}<!ENTITY a \"{nested}\">]><svg>&a;</svg>")), "{bait}");
        }
        // Comments and instructions in a value open and close no element.
        let quiet = format!("<!ENTITY c \"{}\">", "<!-- x --><?pi x?>".repeat(DEPTH));
        assert!(!too_deep(&format!("<!DOCTYPE svg [{quiet}]>{}", svg(&groups(8)))));
        let closers = format!("<!ENTITY a \"{}\">", "<g><!-- </g> --><?pi </g>?><![CDATA[</g>]]>".repeat(tenth));
        assert!(too_deep(&format!("<!DOCTYPE svg [{closers}]><svg>&a;</svg>")));
        // Openers that never close in the value are read once each.
        let openers = format!("<!ENTITY c \"{}\">", "<!--<?<![CDATA[".repeat(100_000));
        assert!(!too_deep(&format!("<!DOCTYPE svg [{openers}]>{}", svg(&groups(8)))));
        let many = (0..5000).map(|i| format!(" a{i}=\"1\"")).collect::<String>();
        assert!(wide(&format!("<!DOCTYPE svg [<!ENTITY c \"]>\"><!ENTITY e '<g{many}/>'>]><svg>&e;</svg>")));
        // An element declaration ends at its first `>`, so a `]` inside it does not end the subset.
        assert!(wide(&format!("<!DOCTYPE svg [<!ELEMENT svg ] ><!ENTITY e '<g{many}/>'>]><svg>&e;</svg>")));
    }

    #[test]
    fn entity_markers_in_a_comment_are_scanned_in_linear_time() {
        // 100,000 `<!ENTITYx` markers with no whitespace: the old scan searched the rest of
        // the file after every marker. Skipping comments and bounding the name makes this
        // linear, and none of the markers is a declaration.
        let markers = "<!ENTITYx".repeat(100_000);
        let svg = format!("<svg><!--{markers}--></svg>");
        assert!(!entities_expand_past(&svg, MAX_ENTITY_EXPANSION));
    }

    #[test]
    fn a_multibyte_cut_does_not_scan_the_rest_of_the_suffix() {
        // The MAX_NAME+1 window ends in the middle of `é`. Falling back to the whole
        // suffix would walk every following `x` looking for whitespace. Inside an
        // entity value the marker is still counted (same conservative rule as other
        // declarations in values), and because the name is overlong the document is
        // refused — but the scan stays linear.
        let mid = format!("{}é{}", "x".repeat(MAX_NAME), "x".repeat(200_000));
        let in_value = format!("<!DOCTYPE svg [<!ENTITY c \"<!ENTITY{mid}\">]><svg/>");
        assert!(entities_expand_past(&in_value, MAX_ENTITY_EXPANSION));
        // The recorded overlong key must stay a short prefix, not the whole suffix
        // the old unwrap_or(rest) fallback would have stored.
        assert!(declared(&in_value).keys().all(|name| name.len() <= MAX_NAME + 4));
        // A short multibyte name is still read as a normal declaration.
        let short = "<!DOCTYPE svg [<!ENTITY é \"x\">]><svg id=\"&é;\"/>";
        assert!(!entities_expand_past(short, MAX_ENTITY_EXPANSION));
        // An overlong name that straddles the window is still refused.
        let long = format!("{}é", "n".repeat(MAX_NAME));
        let long_name = format!("<!DOCTYPE svg [<!ENTITY {long} \"x\">]><svg id=\"&{long};\"/>");
        assert!(entities_expand_past(&long_name, MAX_ENTITY_EXPANSION));
    }

    #[test]
    fn an_entity_name_ends_where_the_xml_reader_ends_it() {
        let file = |space: &str, name: &str, value: &str| {
            format!("<!DOCTYPE svg [<!ENTITY{space}{name}{space}\"{value}\">]><svg><g id=\"&{name};&{name};\"/></svg>")
        };
        let counted = |space: &str, name: &str| {
            let text = file(space, name, "0123456789");
            let options = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
            assert!(roxmltree::Document::parse_with_options(&text, options).is_ok(), "{text:?}");
            assert!(entities_expand_past(&text, 19) && !entities_expand_past(&text, 20), "{text:?}");
            assert!(entity_holds_markup(&file(space, name, "<g/>")), "{text:?}");
        };
        for space in [" ", "\t", "\r", "\n", " \r\n\t"] {
            counted(space, "a");
        }
        // A character XML allows first and later in a name, though Unicode counts it as white space.
        for name in ["\u{1680}a", "a\u{1680}b"] {
            counted(" ", name);
        }
    }

    fn svg(body: &str) -> String {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="10" height="10">{body}</svg>"#)
    }

    /// `n` groups in one another around a rectangle.
    fn groups(n: usize) -> String {
        format!("{}<rect width='1' height='1'/>{}", "<g>".repeat(n), "</g>".repeat(n))
    }

    #[test]
    fn elements_nest_up_to_the_cap() {
        // The root, the groups and the rectangle.
        let (at, past) = (svg(&groups(DEPTH - 2)), svg(&groups(DEPTH - 1)));
        assert!(!too_deep(&at));
        assert!(too_deep(&past));
        assert!(too_deep(&svg(&groups(200_000))), "any depth is measured");
        let ten = svg(&groups(8));
        assert!(!deeper_than(&ten, 10) && deeper_than(&ten, 9));
        assert!(!deeper_than("<svg/>", 1) && deeper_than("<svg/>", 0));
    }

    #[test]
    fn the_text_is_measured_as_xml_reads_it() {
        let many = r#"<g a='>' b="<g>"><rect/></g>"#.repeat(500);
        assert!(!too_deep(&svg(&many)), "side by side, with `>` and tags in attribute values");
        let hidden = format!("<!-- {0} --><![CDATA[{0}]]><?pi {0}?>", "<g>".repeat(500));
        assert!(!too_deep(&svg(&hidden)), "comments, character data and instructions hold no elements");
        assert!(too_deep(&format!("<svg>{}", "<g>".repeat(DEPTH))), "never closed");
        assert!(!too_deep(&format!("{}<svg/>", "</g>".repeat(2 * DEPTH))), "ends without beginnings");
        // Entities: namespaces as drawing apps declare them, and markup that would be read ten deep.
        let names = r#"<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd" [ <!ENTITY ns_svg "http://www.w3.org/2000/svg"> ]>"#;
        assert!(!too_deep(&format!("{names}{}", svg(&groups(30)))));
        let tenth = DEPTH / 10 + 1;
        let bomb = format!("<!DOCTYPE svg [ <!ENTITY a \"{}&a;{}\"> ]>", "<g>".repeat(tenth), "</g>".repeat(tenth));
        assert!(too_deep(&format!("{bomb}<svg>&a;</svg>")));
        assert!(!too_deep(""));
    }

    /// Markup in an entity's value, too deep once it counts ten times.
    fn entity_groups() -> String {
        let tenth = DEPTH / 10 + 1;
        format!("{}{}", "<g>".repeat(tenth), "</g>".repeat(tenth))
    }

    #[test]
    fn a_damaged_document_type_is_searched_for_its_end_once() {
        let text = "<!DOCTYPE svg [".repeat(500);
        DOCTYPE_BYTES.with(|read| read.set(0));
        assert!(!too_deep(&text));
        let read = DOCTYPE_BYTES.with(std::cell::Cell::get);
        assert!(read >= text.len(), "the search for the end is counted: {read}");
        assert!(read <= 2 * text.len(), "{read} bytes read of {}", text.len());
    }

    #[test]
    fn a_later_document_type_does_not_end_the_first() {
        let file = |markup: &str| format!("<!DOCTYPE svg [<!DOCTYPE x><!ENTITY a \"{markup}\">]><svg>&a;</svg>");
        assert!(too_deep(&file(&entity_groups())));
        assert!(!too_deep(&file("<g></g>")));
    }

    /// Whether the XML reader accepts `svg`.
    fn reads(svg: &str) -> bool {
        let options = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
        roxmltree::Document::parse_with_options(svg, options).is_ok()
    }

    #[test]
    fn a_tag_an_entity_value_does_not_close_hides_no_markup_after_it() {
        for cut in ["<g", "<g></g"] {
            let file = |markup: &str| format!("<!DOCTYPE svg [<!ENTITY c \"{cut}\"><!ENTITY a '{markup}'>]><svg>&a;</svg>");
            let (deep, shallow) = (file(&entity_groups()), file("<g></g>"));
            assert!(reads(&deep) && too_deep(&deep), "{cut}");
            assert!(reads(&shallow) && !too_deep(&shallow), "{cut}");
        }
    }

    #[test]
    fn entity_values_whose_tags_do_not_balance_are_too_deep() {
        let file = |mark: &str, opens: &str, closes: &str| {
            let body = format!("{}{}", "&o;".repeat(DEPTH), "&c;".repeat(DEPTH));
            format!("<!DOCTYPE svg [<!ENTITY {mark}o \"{opens}\"><!ENTITY {mark}c \"{closes}\">]><svg>{body}</svg>")
        };
        for mark in ["", "% "] {
            let deep = file(mark, "<g>", "<g/></g>");
            assert!(reads(&deep) && too_deep(&deep), "{mark}");
            let side_by_side = file(mark, "<g></g>", "<g/>");
            assert!(reads(&side_by_side) && !too_deep(&side_by_side), "{mark}");
        }
        // Either one alone, and one that ends what it does not open before it opens another.
        for value in ["<g>", "<g/></g>", "<g/></g><g>"] {
            let text = file("", value, "");
            let scan = prescan(&text, DEPTH);
            assert!(scan.too_deep && scan.depth == usize::MAX, "{value}");
        }
    }

    #[test]
    fn a_less_than_sign_that_starts_no_name_is_no_tag_of_an_entity_value() {
        let file = |value: &str| format!("<!DOCTYPE svg [<!ENTITY a \"{value}\">]><svg id=\"&a;\"/>");
        for value in ["<->", "1 < 2 > 0", "<", "1 </ 2>", "</g"] {
            assert!(reads(&file(value)) && !too_deep(&file(value)) && !wide(&file(value)), "{value}");
        }
        // The last tag has no `>`, and no element is left open without it.
        assert!(reads(&file("<g></g")) && !wide(&file("<g></g")));
        assert!(wide(&file("1 </ 2></g>")), "the tags after one are counted");
        assert!(too_deep(&file(&format!("< {}", entity_groups()))), "the tags after one are counted");
        assert!(too_deep(&file("<é>")), "a name may start past ASCII");
    }

    #[test]
    fn a_parameter_entity_a_reference_names_is_held_to_the_expansion_limit() {
        let file = |mark: &str, value: &str| format!("<!DOCTYPE svg [<!ENTITY {mark}a \"{value}\">]><svg><g id=\"&a;&a;\"/></svg>");
        for mark in ["", "% "] {
            let text = file(mark, "0123456789");
            assert!(reads(&text) && entities_expand_past(&text, 19) && !entities_expand_past(&text, 20), "{mark}");
            assert!(entity_holds_markup(&file(mark, "<g/>")), "{mark}");
        }
        assert!(!entity_holds_markup(&file("% ", "<!ELEMENT g ANY>")), "a declaration is no element");
        assert!(entity_holds_markup(&file("% ", "<!ENTITY m '<g/>'>")), "the entity it declares holds one");
    }

    #[test]
    fn a_close_in_a_quoted_attribute_ends_no_tag_of_an_entity_value() {
        let file = |markup: &str| format!("<!DOCTYPE svg [<!ENTITY a \"{markup}\">]><svg>&a;</svg>");
        let tenth = DEPTH / 10 + 1;
        let deep = file(&format!("{}{}", "<g a='/>'>".repeat(tenth), "</g>".repeat(tenth)));
        assert!(reads(&deep) && too_deep(&deep));
        let shallow = file(&"<g a='>'/>".repeat(DEPTH));
        assert!(reads(&shallow) && !too_deep(&shallow));
    }

    #[test]
    fn only_the_values_of_internal_entities_hold_markup() {
        for declaration in ["<!ENTITY a SYSTEM '<g>'>", "<!ENTITY a PUBLIC '<g>' \"<g>\">", "<!NOTATION a SYSTEM <g>", "<!ELEMENT g <g>"] {
            let file = format!("<!DOCTYPE svg SYSTEM '<g>' [{declaration}]><svg/>");
            assert!(reads(&file) && !too_deep(&file), "{declaration}");
        }
        // A parameter entity's value may declare one, whose value counts like any other.
        let declared = |markup: &str| format!("<!DOCTYPE svg [<!ENTITY % d \"<!ELEMENT g ANY><!ENTITY a '{markup}'>\">%d;]><svg>&a;</svg>");
        assert!(too_deep(&declared(&entity_groups())) && too_deep(&declared("<g>")));
        assert!(!too_deep(&declared("<g></g>")));
        // An entity may have a keyword's name.
        let named = format!("<!DOCTYPE svg [<!ENTITY SYSTEM '{}'>]><svg>&SYSTEM;</svg>", entity_groups());
        assert!(reads(&named) && too_deep(&named));
    }

    #[test]
    fn a_comment_ends_past_its_whole_opening_mark() {
        // A document type in a comment is not the file's.
        let file = |markup: &str| format!("<!--><!DOCTYPE x>--><!DOCTYPE svg [<!ENTITY a \"{markup}\">]><svg>&a;</svg>");
        let (deep, shallow) = (file(&entity_groups()), file("<g></g>"));
        assert!(reads(&deep) && too_deep(&deep));
        assert!(reads(&shallow) && !too_deep(&shallow));
        // An end tag in one closes nothing, and a start tag opens nothing.
        let ends = svg(&format!("{}{}", "<g><!--></g>-->".repeat(DEPTH), "</g>".repeat(DEPTH)));
        assert!(reads(&ends) && too_deep(&ends));
        let starts = svg(&format!("<!-->{}-->", "<g>".repeat(DEPTH)));
        assert!(reads(&starts) && !too_deep(&starts));
    }

    #[test]
    fn an_instruction_hides_no_wide_element_after_it() {
        let many = (0..=MAX_ATTRIBUTES).map(|i| format!(" a{i}=\"1\"")).collect::<String>();
        assert!(wide(&format!("<?pi ><!-- ?><svg{many}/>")));
        assert!(!wide(&format!("<?pi ><g{many}/> ?><svg/>")), "nor does it hold one");
    }

    /// Searches go over the markers, not the text: an embedded picture is left out of them, and
    /// everything a search may need to find stays, a short `style` value included.
    #[test]
    fn the_markers_leave_out_every_data_url_and_keep_the_rest() {
        let picture = format!("data:image/png;base64,{}", "<use>display<script>".repeat(1000));
        let text = svg(&format!(
            r#"<image href="{picture}"/><image xlink:href='{picture}'/><rect style="display:none" data-x='1' d="M0 0h1"/><a HREF="DATA:text/plain,<g>"><g/></a>"#
        ));
        let scan = prescan(&text, DEPTH);
        assert!(!scan.too_deep);
        let markers = scan.markers.as_ref();
        assert!(!markers.contains("<use") && !markers.contains("script") && !markers.contains("base64"), "{markers}");
        assert!(markers.contains(r#"href=""/>"#) && markers.contains("xlink:href=''/>") && markers.contains(r#"HREF="""#), "{markers}");
        assert!(markers.contains(r#"style="display:none" data-x='1' d="M0 0h1""#) && markers.contains("<g/></a>"), "{markers}");
        assert!(markers.len() < text.len() / 10);
        // Without one, the text itself is the markers, unchanged.
        let plain = svg("<rect width='1' height='1' style='fill:url(#p)'/>");
        assert!(matches!(prescan(&plain, DEPTH).markers, Cow::Borrowed(m) if m == plain));
        // A quote inside a comment or character data starts no value.
        let odd = svg(r#"<!-- "data:x --><![CDATA["data:y]]><rect/>"#);
        assert!(matches!(prescan(&odd, DEPTH).markers, Cow::Borrowed(_)));
        // Nor does one in the document type: an entity's value is markup the tree will hold.
        let entity = format!(r#"<!DOCTYPE svg [<!ENTITY e "data:<script href='a.js'/>">]>{}"#, svg("<g>&e;</g>"));
        assert!(matches!(prescan(&entity, DEPTH).markers, Cow::Borrowed(_)));
        // In a style or a paint, the data URL of a `url(…)` alone, up to its quote or `)`; what
        // follows it stays.
        let styled = svg(&format!(
            r#"<rect style="fill:url(data:image/png;base64,{0});display:none"/><rect fill='url( "{1}" )' stroke="URL(DATA:x)"/>"#,
            "script".repeat(500),
            picture
        ));
        let markers = prescan(&styled, DEPTH).markers.into_owned();
        assert!(!markers.contains("script") && !markers.contains("base64") && !markers.contains("DATA:"), "{markers}");
        assert!(markers.contains(r#"style="fill:url();display:none""#) && markers.contains(r#"fill='url( "" )' stroke="URL()""#), "{markers}");
        // A `url(…)` that does not hold a data URL, or never closes inside its value, is kept.
        let kept = svg(r#"<rect style="fill:url(#p);stroke:url( data:x" fill="url('data:y)"/><rect fill="url("data:z)"/>"#);
        assert!(matches!(prescan(&kept, DEPTH).markers, Cow::Borrowed(_)));
        // Past the cap, nothing more is read.
        assert!(prescan(&svg(&groups(DEPTH)), DEPTH).too_deep);
    }
}
