//! DTD content-model parsing and XML validation.

//! Document Type Definitions: element declarations (content models) and required attributes, and
//! validation of an XML document against them (Structure ▸ Validate).

use std::borrow::Cow;
use std::collections::{HashMap, HashSet, hash_map::Entry};
use std::fmt::Write as _;

/// How much text parameter entities may add during expansion (a pass count is not an output
/// bound: each pass replaces whole strings, so references can inflate multiplicatively).
const MAX_EXPANDED_BYTES: usize = 1024 * 1024;
const MAX_DTD_BYTES: usize = 1024 * 1024;
const MAX_VALIDATION_XML_BYTES: usize = 16 * 1024 * 1024;
const MAX_VALIDATION_NODES: usize = 100_000;
const MAX_VALIDATION_DEPTH: usize = 256;
const MAX_VALIDATION_ATTRIBUTES: usize = 1_000_000;
const MAX_MATCH_WORK: usize = 20_000_000;
const MAX_MATCH_POSITIONS: usize = 5_000_000;
const MAX_MATCH_STATES: usize = 100_000;
/// How many problems `validate` lists, and how many bytes their paths and messages may take.
const MAX_PROBLEMS: usize = 10_000;
const MAX_PROBLEM_BYTES: usize = 16 * 1024 * 1024;
/// How many characters of a content model, of a list of children, or of a read error a message shows.
const MAX_EXCERPT_CHARS: usize = 500;

/// A content particle: a name, a sequence, a choice, or one of those repeated (`?`, `*`, `+`).
#[derive(Clone, Debug, PartialEq)]
enum Cp {
    Name(String),
    Seq(Vec<Cp>),
    Choice(Vec<Cp>),
    Rep(Box<Cp>, char),
}

#[derive(Clone, Debug, PartialEq)]
enum Model {
    Empty,
    Any,
    /// `(#PCDATA | a | b)*`: text and these elements in any order.
    Mixed(HashSet<String>),
    Children(Cp),
}

/// A parsed DTD.
#[derive(Clone, Debug, Default)]
pub struct Dtd {
    /// The declared element names, in order; a name declared twice is here twice.
    elements: Vec<String>,
    /// Element → the content model of its first declaration.
    models: HashMap<String, Model>,
    /// Element → its `#REQUIRED` attributes, each once.
    required: HashMap<String, Vec<String>>,
}

/// A problem found by validation: where (an element path such as `Root/story[2]`) and what.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Problem {
    pub path: String,
    pub message: String,
}

impl Dtd {
    /// Declared element names, in order.
    pub fn element_names(&self) -> impl Iterator<Item = &str> {
        self.elements.iter().map(String::as_str)
    }

    fn model(&self, name: &str) -> Option<&Model> {
        step();
        self.models.get(name)
    }
}

// The steps of validation on this thread that no budget counts: each name looked up, and each item
// of a content model that `ends` or `show` goes on to. A search would count each name it compares.
#[cfg(test)]
std::thread_local! {
    static STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[inline]
fn step() {
    #[cfg(test)]
    STEPS.with(|steps| steps.set(steps.get().saturating_add(1)));
}

/// The length of the comment or processing instruction that `text` starts with; None when it starts
/// with neither.
fn comment_or_instruction(text: &str) -> Result<Option<usize>, String> {
    if text.starts_with("<!--") {
        let end = text.find("-->").ok_or("unterminated DTD comment")?;
        return Ok(Some(end + 3));
    }
    let Some(instruction) = text.strip_prefix("<?") else { return Ok(None) };
    let end = instruction.find("?>").ok_or("unterminated DTD processing instruction")?;
    Ok(Some(end + 4))
}

/// How many bytes of references and values `Entities::resolve` may read for one DTD. Every
/// conditional section can name the same entity, so one long value could be read many times.
const MAX_RESOLVED_BYTES: usize = 16 * 1024 * 1024;

/// The parameter entities declared so far.
#[derive(Default)]
struct Entities {
    values: HashMap<String, String>,
    /// The bytes that `resolve` has read, for `MAX_RESOLVED_BYTES`.
    resolved: std::cell::Cell<usize>,
}

impl Entities {
    /// Keeps the value of an entity. The first declaration of a name counts.
    fn declare(&mut self, name: &str, value: String) {
        if !self.values.contains_key(name) {
            self.values.insert(name.to_string(), value);
        }
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }

    /// The entities whose values hold `[`, themselves or through the entities they refer to. No
    /// other one can produce a conditional section. Each value is read once.
    fn with_bracket(&self) -> HashSet<&str> {
        let mut next = Vec::new();
        let mut users: HashMap<&str, Vec<&str>> = HashMap::new();
        for (name, value) in &self.values {
            if value.contains('[') {
                next.push(name.as_str());
            }
            for reference in references(value) {
                users.entry(reference).or_default().push(name);
            }
        }
        let mut found = HashSet::new();
        while let Some(name) = next.pop() {
            if found.insert(name) {
                next.extend(users.get(name).into_iter().flatten().copied());
            }
        }
        found
    }

    /// The text that takes the place of a reference to an entity with this value, which can hold
    /// `[` ([`Entities::with_bracket`]). When the value produces a conditional section, its
    /// references are resolved; else it is `value` itself.
    fn replacement<'a>(&self, value: &'a str) -> Result<Cow<'a, str>, String> {
        if value.contains('%') {
            let mut resolved = String::new();
            // The reference to this entity is the first level.
            self.append_resolved(&mut resolved, value, "", 1)?;
            if resolved.contains("<![") {
                return Ok(Cow::Owned(resolved));
            }
        }
        Ok(Cow::Borrowed(value))
    }

    /// `text` with the references to declared entities replaced by their values, at every level.
    /// `around` goes on each side of the value of a reference that `text` itself holds. Other
    /// references stay.
    fn resolve(&self, text: &str, around: &str) -> Result<String, String> {
        let mut out = String::new();
        self.append_resolved(&mut out, text, around, 0)?;
        Ok(out)
    }

    fn append_resolved(&self, out: &mut String, text: &str, around: &str, depth: usize) -> Result<(), String> {
        let mut rest = text;
        while let Some((before, reference)) = rest.split_once('%') {
            out.push_str(before);
            // A name holds no `%`, so the searches for its end don't overlap.
            let name = reference.find([';', '%']).and_then(|end| reference[..=end].strip_suffix(';'));
            let Some((name, value)) = name.and_then(|name| Some((name, self.get(name)?))) else {
                out.push('%');
                rest = reference;
                continue;
            };
            if depth == MAX_PARAMETER_ENTITY_DEPTH {
                return Err(too_deep());
            }
            let resolved = self.resolved.get().saturating_add(name.len() + value.len() + 2);
            if resolved > MAX_RESOLVED_BYTES {
                return Err(format!("the parameter entities of the DTD take more than {MAX_RESOLVED_BYTES} bytes to resolve"));
            }
            self.resolved.set(resolved);
            out.push_str(around);
            self.append_resolved(out, value, "", depth + 1)?;
            out.push_str(around);
            rest = &reference[name.len() + 1..];
        }
        out.push_str(rest);
        Ok(())
    }
}

/// The names in the references that `text` holds, of declared and other entities.
fn references(text: &str) -> impl Iterator<Item = &str> {
    // A name holds no `%`.
    text.split('%').skip(1).filter_map(|after| Some(after.split_once(';')?.0))
}

fn too_deep() -> String {
    format!("parameter entities refer to themselves or nest deeper than {MAX_PARAMETER_ENTITY_DEPTH} levels")
}

const UNTERMINATED_SECTION: &str = "unterminated DTD conditional section";

/// Whether a conditional section with the keyword `written` is included. The keyword is `INCLUDE`
/// or `IGNORE` once its parameter entity references are resolved.
fn is_included(written: &str, entities: &Entities) -> Result<bool, String> {
    let written = written.trim_matches(is_xml_space);
    match entities.resolve(written, " ")?.trim_matches(is_xml_space) {
        "INCLUDE" => Ok(true),
        "IGNORE" => Ok(false),
        _ => {
            let shown: String = written.chars().take(MAX_EXCERPT_CHARS).collect();
            Err(format!("the keyword `{shown}` of a DTD conditional section is neither INCLUDE nor IGNORE"))
        }
    }
}

/// The start of a conditional section (`<![keyword[…]]>`).
struct Section {
    included: bool,
    /// The bytes to leave out: up to the contents of an included section, all of an ignored one.
    length: usize,
}

/// The conditional section that `text` starts with; None when it starts with none. In an ignored
/// section only the marks that open and close sections count: quotes, comments and references are
/// text there.
fn conditional_section(text: &str, entities: &Entities) -> Result<Option<Section>, String> {
    let Some(section) = text.strip_prefix("<![") else { return Ok(None) };
    let (keyword, mut rest) = section.split_once('[').ok_or(UNTERMINATED_SECTION)?;
    if is_included(keyword, entities)? {
        return Ok(Some(Section { included: true, length: text.len() - rest.len() }));
    }
    let mut open = 1_usize;
    while let Some(i) = rest.find(['<', ']']) {
        rest = &rest[i..];
        if let Some(inner) = rest.strip_prefix("<![") {
            open += 1;
            rest = inner;
        } else if let Some(after) = rest.strip_prefix("]]>") {
            open -= 1;
            rest = after;
            if open == 0 {
                return Ok(Some(Section { included: false, length: text.len() - rest.len() }));
            }
        } else {
            rest = &rest[1..];
        }
    }
    Err(UNTERMINATED_SECTION.into())
}

/// Reads the markup declarations (`<!…>`) of a DTD in order, without comments, processing
/// instructions and ignored conditional sections. Quoted strings stay whole.
struct Declarations<'a> {
    rest: &'a str,
    /// How many included sections `rest` starts in.
    open: usize,
}

impl<'a> Declarations<'a> {
    fn new(src: &'a str) -> Self {
        Self { rest: src, open: 0 }
    }

    /// The text of the next declaration between `<!` and `>`; None at the end. `entities` gives the
    /// keywords of the conditional sections before it.
    fn read(&mut self, entities: &Entities) -> Result<Option<&'a str>, String> {
        while let Some(i) = self.rest.find(['<', ']']) {
            let rest = &self.rest[i..];
            if self.open > 0
                && let Some(after) = rest.strip_prefix("]]>")
            {
                self.open -= 1;
                self.rest = after;
                continue;
            }
            if let Some(length) = comment_or_instruction(rest)? {
                self.rest = &rest[length..];
                continue;
            }
            if let Some(section) = conditional_section(rest, entities)? {
                self.open += usize::from(section.included);
                self.rest = &rest[section.length..];
                continue;
            }
            if !rest.starts_with("<!") {
                self.rest = &rest[1..];
                continue;
            }
            let mut quote = None;
            let mut end = None;
            for (k, c) in rest.char_indices().skip(2) {
                match (quote, c) {
                    (Some(q), c) if c == q => quote = None,
                    (None, '"' | '\'') => quote = Some(c),
                    (None, '>') => {
                        end = Some(k);
                        break;
                    }
                    _ => {}
                }
            }
            let Some(end) = end else {
                return Err("unterminated DTD declaration".into());
            };
            self.rest = &rest[end + 1..];
            return Ok(Some(&rest[2..end]));
        }
        if self.open > 0 {
            return Err(UNTERMINATED_SECTION.into());
        }
        Ok(None)
    }
}

/// Whether `c` is XML's white space, which ends a name. `char::is_whitespace` is also true of
/// characters that a name may hold.
fn is_xml_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

/// An error when `declaration` has, outside its quoted strings, Unicode white space that XML
/// allows neither between its parts nor in a name (a no-break space). It would otherwise become
/// part of a name and look like a space in messages. White space that a name may hold (U+1680) is
/// an error where only a separator can be: at the start of `declaration`, which is the text after
/// its keyword or its `%`, and next to a quoted string.
fn refuse_other_spaces(declaration: &str) -> Result<(), String> {
    let other_space = |c: char| c.is_whitespace() && !is_xml_space(c);
    let refused = |c: char| Err(format!("the character U+{:04X} is not white space in XML", u32::from(c)));
    let mut quote = None;
    // The character before `c`, None at the start and after a quoted string.
    let mut before: Option<char> = None;
    for c in declaration.chars() {
        if let Some(q) = quote {
            if c == q {
                quote = None;
                before = None;
            }
            continue;
        }
        if matches!(c, '"' | '\'') {
            if let Some(space) = before.filter(|b| other_space(*b)) {
                return refused(space);
            }
            quote = Some(c);
        } else if other_space(c) && (before.is_none() || !crate::is_name(c.encode_utf8(&mut [0; 4]))) {
            return refused(c);
        }
        before = Some(c);
    }
    Ok(())
}

fn tokens(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in s.chars() {
        if is_xml_space(c) || "(),|?*+".contains(c) {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            if !is_xml_space(c) {
                out.push(c.to_string());
            }
        } else {
            cur.push(c);
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// How deeply groups may nest in a content model; parsing, matching (`ends`) and printing (`show`)
/// recurse once per level.
const MAX_CONTENT_MODEL_DEPTH: usize = 64;

/// Parse a content particle from `t[*i..]`, inside `depth` enclosing groups.
fn particle(t: &[String], i: &mut usize, depth: usize) -> Result<Cp, String> {
    let base = match t.get(*i).map(String::as_str) {
        Some("(") => {
            if depth >= MAX_CONTENT_MODEL_DEPTH {
                return Err(format!("content model nested more than {MAX_CONTENT_MODEL_DEPTH} levels"));
            }
            *i += 1;
            let mut items = vec![particle(t, i, depth + 1)?];
            let mut sep = None;
            loop {
                match t.get(*i).map(String::as_str) {
                    Some(")") => {
                        *i += 1;
                        break;
                    }
                    Some(s @ ("," | "|")) => {
                        if sep.is_some_and(|p| p != s) {
                            return Err("mixed `,` and `|` in one group".into());
                        }
                        sep = Some(if s == "," { "," } else { "|" });
                        *i += 1;
                        items.push(particle(t, i, depth + 1)?);
                    }
                    other => return Err(format!("unexpected `{}` in a content model", other.unwrap_or("end"))),
                }
            }
            if sep == Some("|") { Cp::Choice(items) } else { Cp::Seq(items) }
        }
        Some(n) if !"),|?*+".contains(n) => {
            *i += 1;
            Cp::Name(n.to_string())
        }
        other => return Err(format!("unexpected `{}` in a content model", other.unwrap_or("end"))),
    };
    Ok(match t.get(*i).map(String::as_str) {
        Some(r @ ("?" | "*" | "+")) => {
            *i += 1;
            Cp::Rep(Box::new(base), r.chars().next().unwrap_or('*'))
        }
        _ => base,
    })
}

fn parse_model(s: &str) -> Result<Model, String> {
    let s = s.trim_matches(is_xml_space);
    match s {
        "EMPTY" => return Ok(Model::Empty),
        "ANY" => return Ok(Model::Any),
        _ => {}
    }
    if s.contains("#PCDATA") {
        let t = tokens(s);
        if t.first().map(String::as_str) != Some("(") || t.get(1).map(String::as_str) != Some("#PCDATA") {
            return Err("malformed mixed content model".into());
        }
        let mut i = 2;
        let mut allowed = HashSet::new();
        if t.get(i).map(String::as_str) == Some(")") {
            i += 1;
            if t.get(i).map(String::as_str) == Some("*") {
                i += 1;
            }
            if i != t.len() {
                return Err("unexpected token after mixed content model".into());
            }
            return Ok(Model::Mixed(allowed));
        }
        loop {
            if t.get(i).map(String::as_str) != Some("|") {
                return Err("expected `|` in mixed content model".into());
            }
            i += 1;
            let Some(name) = t.get(i).filter(|name| !"(),|?*+".contains(name.as_str())) else {
                return Err("expected element name in mixed content model".into());
            };
            if !allowed.insert(name.clone()) {
                return Err(format!("duplicate `{name}` in mixed content model"));
            }
            i += 1;
            match t.get(i).map(String::as_str) {
                Some("|") => continue,
                Some(")") => {
                    i += 1;
                    break;
                }
                _ => return Err("expected `|` or `)` in mixed content model".into()),
            }
        }
        if t.get(i).map(String::as_str) != Some("*") || i + 1 != t.len() {
            return Err("mixed content with element names must end in `*`".into());
        }
        return Ok(Model::Mixed(allowed));
    }
    let t = tokens(s);
    let mut i = 0;
    let cp = particle(&t, &mut i, 0)?;
    if i != t.len() {
        return Err(format!("unexpected `{}` after the content model", t[i]));
    }
    Ok(Model::Children(cp))
}

/// How deeply parameter entities may nest: a reference in the DTD is level 1, a reference in its
/// value level 2, and so on.
const MAX_PARAMETER_ENTITY_DEPTH: usize = 64;

/// What `expand_parameter_entities` stops at.
enum Special {
    /// A `%`, which may start a reference.
    Percent,
    /// A comment or processing instruction of this length, which stays as it is.
    Kept(usize),
    /// A section span of this length, which is replaced with a space.
    Removed(usize),
}

/// Expand `%name;` references until a round changes nothing. Resolve references in entity values
/// that produce conditional sections before scanning them. Keep the contents of included sections
/// and leave out ignored sections. Quoted strings in declarations stay as written.
fn expand_parameter_entities(src: &str, entities: &Entities) -> Result<String, String> {
    let limit = src.len().saturating_add(MAX_EXPANDED_BYTES);
    let append = |out: &mut String, value: &str| -> Result<(), String> {
        if value.len() > limit.saturating_sub(out.len()) {
            return Err(format!("parameter entities expand the DTD beyond {limit} bytes"));
        }
        out.push_str(value);
        Ok(())
    };
    let mut text = src.to_string();
    let with_bracket = entities.with_bracket();
    let mut replacements = HashMap::new();
    // The round after the deepest level changes nothing, hence one more round than levels.
    for _ in 0..=MAX_PARAMETER_ENTITY_DEPTH {
        let mut out = String::with_capacity(text.len());
        let mut rest = text.as_str();
        let mut changed = false;
        // Whether `rest` starts inside a declaration, where a `<?` starts no processing instruction,
        // and the quote of the string it starts in, where `%` and `<` are text.
        let (mut declaration, mut quote) = (false, None);
        // How many included sections `rest` starts in.
        let mut open = 0_usize;
        loop {
            let mut special = None;
            for (i, c) in rest.char_indices() {
                match c {
                    '%' if quote.is_none() => {
                        special = Some((i, Special::Percent));
                        break;
                    }
                    '<' if quote.is_none() => {
                        let tail = &rest[i..];
                        if !(declaration && tail.starts_with("<?"))
                            && let Some(length) = comment_or_instruction(tail)?
                        {
                            special = Some((i, Special::Kept(length)));
                            break;
                        }
                        if !declaration && let Some(section) = conditional_section(tail, entities)? {
                            open += usize::from(section.included);
                            special = Some((i, Special::Removed(section.length)));
                            break;
                        }
                        declaration |= tail.starts_with("<!");
                    }
                    ']' if open > 0 && !declaration && rest[i..].starts_with("]]>") => {
                        open -= 1;
                        special = Some((i, Special::Removed(3)));
                        break;
                    }
                    '>' if quote.is_none() => declaration = false,
                    '"' | '\'' if declaration => match quote {
                        None => quote = Some(c),
                        Some(q) if q == c => quote = None,
                        Some(_) => {}
                    },
                    _ => {}
                }
            }
            let Some((i, special)) = special else {
                append(&mut out, rest)?;
                rest = "";
                break;
            };
            match special {
                Special::Percent => {}
                Special::Kept(length) => {
                    append(&mut out, &rest[..i + length])?;
                    rest = &rest[i + length..];
                    continue;
                }
                Special::Removed(length) => {
                    append(&mut out, &rest[..i])?;
                    append(&mut out, " ")?;
                    rest = &rest[i + length..];
                    continue;
                }
            }
            let (prefix, reference) = rest.split_at(i);
            append(&mut out, prefix)?;
            // `find` points to an ASCII `%`, so both split positions are UTF-8 boundaries.
            rest = reference.split_at(1).1;
            // A name has no whitespace and no `%` (`parse` ends a name at whitespace), whatever its
            // length: the search for the closing `;` stops at the first of those, so the searches of
            // a round never overlap and a round stays linear in the text.
            let end = rest.find(|c| matches!(c, ';' | '%') || is_xml_space(c)).filter(|&k| rest.as_bytes().get(k) == Some(&b';'));
            if let Some(end) = end
                && let Some((name, value)) = rest.get(..end).and_then(|name| entities.values.get_key_value(name))
            {
                // A value that is its own reference (`<!ENTITY % a "%a;">`) never gets anywhere.
                if reference.get(..end + 2) == Some(value.as_str()) {
                    return Err(too_deep());
                }
                let replacement = match replacements.entry(name.as_str()) {
                    Entry::Occupied(entry) => entry.into_mut(),
                    Entry::Vacant(entry) if with_bracket.contains(name.as_str()) => entry.insert(entities.replacement(value)?),
                    Entry::Vacant(entry) => entry.insert(Cow::Borrowed(value.as_str())),
                };
                append(&mut out, replacement.as_ref())?;
                changed = true;
                rest = rest.split_at(end + 1).1;
                continue;
            }
            append(&mut out, "%")?;
        }
        append(&mut out, rest)?;
        if open > 0 {
            return Err(UNTERMINATED_SECTION.into());
        }
        text = out;
        if !changed {
            return Ok(text);
        }
    }
    Err(too_deep())
}

/// Parse a DTD: its element and attribute-list declarations. Parameter entities are expanded, and
/// ignored conditional sections are left out. A section whose keyword is a parameter entity needs
/// that entity's declaration before it.
pub fn parse(src: &str) -> Result<Dtd, String> {
    if src.len() > MAX_DTD_BYTES {
        return Err(format!("DTD exceeds the {MAX_DTD_BYTES} byte parsing limit"));
    }
    // Parameter entities first, then expand references and read the declarations again.
    let mut entities = Entities::default();
    let mut declared = Declarations::new(src);
    while let Some(d) = declared.read(&entities)? {
        if let Some(rest) = d.strip_prefix("ENTITY") {
            refuse_other_spaces(rest).map_err(|e| format!("<!ENTITY>: {e}"))?;
            let rest = rest.trim_start_matches(is_xml_space);
            if let Some(rest) = rest.strip_prefix('%') {
                refuse_other_spaces(rest).map_err(|e| format!("<!ENTITY>: {e}"))?;
                // References before the value count. XML puts a space on each side of their text.
                let (before, value) = rest.split_at(rest.find(['"', '\'']).unwrap_or(rest.len()));
                let resolved = entities.resolve(before, " ")? + value;
                let rest = resolved.trim_start_matches(is_xml_space);
                if let Some((before, _)) = rest.split_once(['"', '\'']) {
                    let (name, word) = before.rsplit_once(is_xml_space).unwrap_or(("", before));
                    let external = !name.is_empty() && matches!(word, "SYSTEM" | "PUBLIC");
                    if before.is_empty() || !(word.is_empty() || external) {
                        return Err("<!ENTITY %>: XML needs white space between the name and the value".into());
                    }
                }
                let (name, val) = rest.split_at(rest.find(is_xml_space).unwrap_or(rest.len()));
                let val = val.trim_matches(is_xml_space);
                let q = val.chars().next().unwrap_or('"');
                if let Some(v) = val.strip_prefix(q).and_then(|v| v.find(q).map(|e| &v[..e])) {
                    entities.declare(name, v.to_string());
                }
            }
        }
    }
    let text = expand_parameter_entities(src, &entities)?;
    let mut dtd = Dtd::default();
    let mut declared = Declarations::new(&text);
    while let Some(d) = declared.read(&entities)? {
        if let Some(rest) = d.strip_prefix("ELEMENT") {
            refuse_other_spaces(rest).map_err(|e| format!("<!ELEMENT>: {e}"))?;
            let rest = rest.trim_start_matches(is_xml_space);
            let name: String = rest.chars().take_while(|c| !is_xml_space(*c)).collect();
            let model = parse_model(&rest[name.len()..]).map_err(|e| format!("<!ELEMENT {name}>: {e}"))?;
            dtd.models.entry(name.clone()).or_insert(model);
            dtd.elements.push(name);
        } else if let Some(rest) = d.strip_prefix("ATTLIST") {
            refuse_other_spaces(rest).map_err(|e| format!("<!ATTLIST>: {e}"))?;
            // name (attr type default)*; only `#REQUIRED` matters here.
            let mut words = Vec::new();
            let mut cur = String::new();
            let mut quote = None;
            let mut group = 0;
            for c in rest.chars() {
                match (quote, c) {
                    (Some(q), c) if c == q => {
                        quote = None;
                        cur.push(c);
                    }
                    (Some(_), c) => cur.push(c),
                    (None, '"' | '\'') => {
                        quote = Some(c);
                        cur.push(c);
                    }
                    (None, '(') => {
                        group += 1;
                        cur.push(c);
                    }
                    (None, ')') => {
                        group -= 1;
                        cur.push(c);
                    }
                    (None, c) if is_xml_space(c) && group == 0 => {
                        if !cur.is_empty() {
                            words.push(std::mem::take(&mut cur));
                        }
                    }
                    (None, c) => cur.push(c),
                }
            }
            if !cur.is_empty() {
                words.push(cur);
            }
            let Some((el, attrs)) = words.split_first() else { continue };
            let mut required = Vec::new();
            let mut k = 0;
            while k < attrs.len() {
                let name = &attrs[k];
                let Some(ty) = attrs.get(k + 1) else {
                    return Err(format!("incomplete ATTLIST for `{el}`"));
                };
                k += 2;
                // NOTATION is a two-token type: the keyword followed by its enumeration.
                if ty == "NOTATION" {
                    if attrs.get(k).is_none_or(|group| !group.starts_with('(') || !group.ends_with(')')) {
                        return Err(format!("malformed NOTATION type for `{name}`"));
                    }
                    k += 1;
                }
                let Some(default) = attrs.get(k).map(String::as_str) else {
                    return Err(format!("missing default declaration for `{name}`"));
                };
                k += 1;
                if default == "#REQUIRED" {
                    required.push(name.clone());
                } else if default == "#FIXED" {
                    if k >= attrs.len() {
                        return Err(format!("missing #FIXED value for `{name}`"));
                    }
                    k += 1;
                }
            }
            if !required.is_empty() {
                dtd.required.entry(el.clone()).or_default().append(&mut required);
            }
        }
    }
    if dtd.elements.is_empty() {
        return Err("no element declarations".into());
    }
    for names in dtd.required.values_mut() {
        let mut seen = HashSet::new();
        names.retain(|name| seen.insert(name.clone()));
    }
    Ok(dtd)
}

/// What `ends` has worked out for one sequence of children: the end positions of a group (by the
/// address of its node, which lives as long as the model) from a position.
type EndsMemo = HashMap<(usize, usize), Vec<usize>>;

#[derive(Default)]
struct MatchBudget {
    work: usize,
    positions: usize,
    states: usize,
    exhausted: bool,
    reported: bool,
    /// How many of the current element's children the model could match, in the best attempt.
    furthest: usize,
}

impl MatchBudget {
    fn spend(&mut self, work: usize, positions: usize) -> Result<(), &'static str> {
        if self.exhausted {
            return Err("content model matching exceeded its resource budget");
        }
        self.work = self.work.saturating_add(work);
        self.positions = self.positions.saturating_add(positions);
        if self.work > MAX_MATCH_WORK {
            self.exhausted = true;
            return Err("content model matching exceeded its work limit");
        }
        if self.positions > MAX_MATCH_POSITIONS {
            self.exhausted = true;
            return Err("content model matching exceeded its memory limit");
        }
        Ok(())
    }

    fn retain_state(&mut self) -> Result<(), &'static str> {
        self.states = self.states.saturating_add(1);
        if self.states > MAX_MATCH_STATES {
            self.exhausted = true;
            return Err("content model matching exceeded its state limit");
        }
        Ok(())
    }
}

/// End positions after `cp` matches a prefix of `seq[i..]`.
///
/// The positions of each group are worked out once per start position (`memo`): nested repetitions
/// such as `((a*)*)*` ask the inner group for the same positions again and again, which is
/// exponential in their depth without it.
fn ends(cp: &Cp, seq: &[&str], i: usize, memo: &mut EndsMemo, budget: &mut MatchBudget) -> Result<Vec<usize>, &'static str> {
    budget.spend(1, 0)?;
    if let Cp::Name(n) = cp {
        if seq.get(i) == Some(&n.as_str()) {
            budget.spend(0, 1)?;
            budget.furthest = budget.furthest.max(i + 1);
            return Ok(vec![i + 1]);
        }
        return Ok(vec![]);
    }
    let key = (std::ptr::from_ref(cp) as usize, i);
    if let Some(done) = memo.get(&key) {
        budget.spend(0, done.len())?;
        return Ok(done.clone());
    }
    let mut out: Vec<usize> = match cp {
        Cp::Name(_) => vec![],
        // Keep the positions after each item a set: as a list of every path, `(a?, a?, …)` doubles per item.
        Cp::Seq(items) => {
            let mut at = vec![i];
            for c in items {
                // No position is left: the items after this one can't match either.
                if at.is_empty() {
                    break;
                }
                step();
                let mut next = Vec::new();
                for p in at {
                    let found = ends(c, seq, p, memo, budget)?;
                    budget.spend(found.len(), found.len())?;
                    next.extend(found);
                }
                next.sort_unstable();
                next.dedup();
                at = next;
            }
            at
        }
        Cp::Choice(items) => {
            let mut all = Vec::new();
            for c in items {
                let found = ends(c, seq, i, memo, budget)?;
                budget.spend(found.len(), found.len())?;
                all.extend(found);
            }
            all
        }
        Cp::Rep(c, r) => {
            let mut all = if *r == '+' { vec![] } else { vec![i] };
            let mut seen: HashSet<usize> = all.iter().copied().collect();
            let mut frontier = ends(c, seq, i, memo, budget)?;
            budget.spend(frontier.len(), frontier.len())?;
            if *r == '?' {
                all.extend(frontier);
            } else {
                while !frontier.is_empty() {
                    let mut new = Vec::new();
                    for p in frontier.iter().copied() {
                        budget.spend(1, 0)?;
                        if seen.insert(p) {
                            budget.spend(0, 1)?;
                            new.push(p);
                        }
                    }
                    budget.spend(new.len(), new.len())?;
                    all.extend(&new);
                    let mut next = Vec::new();
                    let mut next_seen = HashSet::new();
                    for p in new.into_iter().filter(|&p| p > i) {
                        for found in ends(c, seq, p, memo, budget)? {
                            budget.spend(1, 0)?;
                            if !seen.contains(&found) && next_seen.insert(found) {
                                budget.spend(0, 1)?;
                                next.push(found);
                            }
                        }
                    }
                    // Two paths to one position are one position: kept apart they multiply per round.
                    next.sort_unstable();
                    next.dedup();
                    frontier = next;
                }
            }
            all
        }
    };
    out.sort_unstable();
    out.dedup();
    budget.spend(out.len(), out.len())?;
    budget.retain_state()?;
    memo.insert(key, out.clone());
    Ok(out)
}

/// The start of a text, at most `MAX_EXCERPT_CHARS` characters: writing more is an error, which
/// stops the writer.
#[derive(Default)]
struct Excerpt {
    text: String,
    chars: usize,
}

impl std::fmt::Write for Excerpt {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        for c in s.chars() {
            if self.chars == MAX_EXCERPT_CHARS {
                return Err(std::fmt::Error);
            }
            self.chars += 1;
            self.text.push(c);
        }
        Ok(())
    }
}

/// The text that `write` writes, cut after `MAX_EXCERPT_CHARS` characters and then ending in `…`.
fn excerpt(write: impl FnOnce(&mut Excerpt) -> std::fmt::Result) -> String {
    let mut out = Excerpt::default();
    if write(&mut out).is_err() {
        out.text.push('…');
    }
    out.text
}

fn show(cp: &Cp, out: &mut Excerpt) -> std::fmt::Result {
    let (items, separator) = match cp {
        Cp::Name(n) => return out.write_str(n),
        Cp::Rep(c, r) => {
            show(c, out)?;
            return out.write_char(*r);
        }
        Cp::Seq(items) => (items, ", "),
        Cp::Choice(items) => (items, " | "),
    };
    out.write_char('(')?;
    for (i, item) in items.iter().enumerate() {
        step();
        if i > 0 {
            out.write_str(separator)?;
        }
        show(item, out)?;
    }
    out.write_char(')')
}

/// The names of an element's children, for a message.
fn show_children(names: &[&str], out: &mut Excerpt) -> std::fmt::Result {
    if names.is_empty() {
        return out.write_str("nothing");
    }
    for (i, name) in names.iter().enumerate() {
        if i > 0 {
            out.write_str(", ")?;
        }
        out.write_str(name)?;
    }
    Ok(())
}

/// An element of the document being validated.
struct Node {
    name: String,
    attrs: Vec<String>,
    children: Vec<Node>,
    text: bool,
    content: bool,
}

fn bounded_node(e: &quick_xml::events::BytesStart<'_>, depth: usize, nodes: &mut usize, attributes: &mut usize) -> Result<Node, String> {
    if depth >= MAX_VALIDATION_DEPTH {
        return Err(format!("XML nesting exceeds the {MAX_VALIDATION_DEPTH} level validation limit"));
    }
    *nodes = nodes.saturating_add(1);
    if *nodes > MAX_VALIDATION_NODES {
        return Err(format!("XML exceeds the {MAX_VALIDATION_NODES} node validation limit"));
    }
    let mut attrs = Vec::new();
    for attr in e.attributes().with_checks(true) {
        let attr = attr.map_err(|err| format!("invalid attribute: {err}"))?;
        attrs.push(String::from_utf8_lossy(attr.key.as_ref()).to_string());
    }
    *attributes = attributes.saturating_add(attrs.len());
    if *attributes > MAX_VALIDATION_ATTRIBUTES {
        return Err(format!("XML exceeds the {MAX_VALIDATION_ATTRIBUTES} attribute validation limit"));
    }
    Ok(Node { name: String::from_utf8_lossy(e.name().as_ref()).to_string(), attrs, children: vec![], text: false, content: false })
}

fn read_tree(xml: &str) -> Result<Node, String> {
    use quick_xml::events::Event;
    if xml.len() > MAX_VALIDATION_XML_BYTES {
        return Err(format!("XML exceeds the {} byte validation limit", MAX_VALIDATION_XML_BYTES));
    }
    let mut r = quick_xml::Reader::from_str(xml);
    let mut stack: Vec<Node> = Vec::new();
    let mut root = None;
    let mut nodes = 0usize;
    let mut attributes = 0usize;
    loop {
        match r.read_event().map_err(|e| e.to_string())? {
            Event::Start(e) => {
                if stack.is_empty() && root.is_some() {
                    return Err("multiple root elements".into());
                }
                let n = bounded_node(&e, stack.len(), &mut nodes, &mut attributes)?;
                if let Some(parent) = stack.last_mut() {
                    parent.content = true;
                }
                stack.push(n);
            }
            Event::Empty(e) => {
                if stack.is_empty() && root.is_some() {
                    return Err("multiple root elements".into());
                }
                let n = bounded_node(&e, stack.len(), &mut nodes, &mut attributes)?;
                match stack.last_mut() {
                    Some(p) => {
                        p.content = true;
                        p.children.push(n);
                    }
                    None => root = Some(n),
                }
            }
            Event::End(e) => {
                let n = stack.pop().ok_or("unbalanced end tag")?;
                if n.name.as_bytes() != e.name().as_ref() {
                    return Err("mismatched end tag".into());
                }
                match stack.last_mut() {
                    Some(p) => p.children.push(n),
                    None => root = Some(n),
                }
            }
            Event::Text(t) => {
                if let Some(p) = stack.last_mut() {
                    p.content = true;
                    if !t.iter().all(u8::is_ascii_whitespace) {
                        p.text = true;
                    }
                } else if !t.iter().all(u8::is_ascii_whitespace) {
                    return Err("text outside the root element".into());
                }
            }
            Event::CData(_) => {
                if let Some(p) = stack.last_mut() {
                    p.text = true;
                    p.content = true;
                }
            }
            Event::GeneralRef(reference) => {
                let name = reference.decode().map_err(|e| e.to_string())?;
                let accepted = if let Some(character) = reference.resolve_char_ref().map_err(|e| e.to_string())? {
                    crate::is_xml_char(character)
                } else {
                    matches!(name.as_ref(), "amp" | "lt" | "gt" | "apos" | "quot")
                };
                if !accepted {
                    return Err(format!("unsupported general entity reference `&{name};`"));
                }
                if let Some(p) = stack.last_mut() {
                    p.text = true;
                    p.content = true;
                } else {
                    return Err("reference outside the root element".into());
                }
            }
            Event::Comment(_) | Event::PI(_) => {
                if let Some(parent) = stack.last_mut() {
                    parent.content = true;
                }
            }
            Event::Eof => {
                if !stack.is_empty() {
                    return Err("unclosed element".into());
                }
                return root.ok_or_else(|| "no root element".into());
            }
            _ => {}
        }
    }
}

/// The problems found so far, up to `MAX_PROBLEMS` and `MAX_PROBLEM_BYTES`.
#[derive(Default)]
struct Problems {
    list: Vec<Problem>,
    bytes: usize,
}

/// The document has more problems than `Problems` holds.
struct TooManyProblems;

impl Problems {
    fn add(&mut self, path: &str, message: String) -> Result<(), TooManyProblems> {
        let bytes = self.bytes.saturating_add(path.len()).saturating_add(message.len());
        if self.list.len() >= MAX_PROBLEMS || bytes > MAX_PROBLEM_BYTES {
            return Err(TooManyProblems);
        }
        self.bytes = bytes;
        self.list.push(Problem { path: path.to_string(), message });
        Ok(())
    }
}

/// Check `n` and the elements in it. `path` is the path of `n`, before and after the call.
fn check(dtd: &Dtd, n: &Node, path: &mut String, out: &mut Problems, budget: &mut MatchBudget) -> Result<(), TooManyProblems> {
    let mut problem = |message: String| out.add(path, message);
    match dtd.model(&n.name) {
        None => problem(format!("`{}` isn't declared in the DTD", n.name))?,
        Some(Model::Any) => {}
        Some(Model::Empty) => {
            if n.content {
                problem(format!("`{}` should be empty", n.name))?;
            }
        }
        Some(Model::Mixed(allowed)) => {
            for c in &n.children {
                step();
                if !allowed.contains(&c.name) {
                    problem(format!("`{}` isn't allowed in `{}`", c.name, n.name))?;
                }
            }
        }
        Some(Model::Children(cp)) => {
            if n.text {
                problem(format!("`{}` can't contain text", n.name))?;
            }
            let seq: Vec<&str> = n.children.iter().map(|c| c.name.as_str()).collect();
            budget.furthest = 0;
            let matched = ends(cp, &seq, 0, &mut EndsMemo::new(), budget);
            match matched {
                Ok(positions) if positions.contains(&seq.len()) => {}
                Ok(_) => {
                    let (got, model) = (excerpt(|out| show_children(&seq, out)), excerpt(|out| show(cp, out)));
                    // A cut list may not show the child that is wrong, nor that the last one is missing.
                    let wrong = match seq.get(budget.furthest) {
                        _ if !got.ends_with('…') => String::new(),
                        Some(child) => format!("; child {}, `{}`, doesn't match", budget.furthest + 1, excerpt(|out| out.write_str(child))),
                        None => format!("; more is needed after child {}", seq.len()),
                    };
                    problem(format!("`{}` contains {got}; the DTD asks for {model}{wrong}", n.name))?;
                }
                Err(error) => {
                    if !budget.reported {
                        problem(format!("`{}`: {error}", n.name))?;
                        budget.reported = true;
                    }
                }
            }
        }
    }
    if let Some(required) = dtd.required.get(&n.name) {
        let attrs: HashSet<&str> = n.attrs.iter().map(String::as_str).collect();
        for a in required {
            step();
            if !attrs.contains(a.as_str()) {
                problem(format!("`{}` is missing the required attribute `{a}`", n.name))?;
            }
        }
    }
    let mut seen: HashMap<&str, usize> = HashMap::new();
    let length = path.len();
    for c in &n.children {
        let k = seen.entry(c.name.as_str()).or_default();
        *k += 1;
        path.push_str(&format!("/{}[{k}]", c.name));
        check(dtd, c, path, out, budget)?;
        path.truncate(length);
    }
    Ok(())
}

/// Validate `xml` against `dtd`; an empty list when it's valid.
///
/// Validation rejects input above the internal byte, depth, node, attribute and content-model
/// matching budgets. The number and total size of the problems are limited too: a document with
/// more gets one last problem, with an empty path, which says that the rest wasn't checked. A
/// document that can't be read gets one problem, with the start of the error when it is long. Only
/// predefined entities and numeric character references are resolved; a general entity reference is
/// reported as unsupported rather than expanded or fetched.
pub fn validate(dtd: &Dtd, xml: &str) -> Vec<Problem> {
    match read_tree(xml) {
        Ok(root) => {
            let mut out = Problems::default();
            let mut path = root.name.clone();
            if check(dtd, &root, &mut path, &mut out, &mut MatchBudget::default()).is_err() {
                out.list.push(Problem { path: String::new(), message: "too many problems: the rest of the document wasn't checked".into() });
            }
            out.list
        }
        // The error may repeat a name from the document, which can be nearly as long as the document.
        Err(e) => vec![Problem { path: String::new(), message: format!("not well-formed XML: {}", excerpt(|out| out.write_str(&e))) }],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DTD: &str = r##"<!-- an article -->
<!ENTITY % inline "#PCDATA | em | term">
<!ELEMENT Root (story+, figure*)>
<!ELEMENT story (title, (para | list)*)>
<!ELEMENT title (%inline;)*>
<!ELEMENT para (%inline;)*>
<!ELEMENT list (para+)>
<!ELEMENT em (#PCDATA)>
<!ELEMENT term (#PCDATA)>
<!ELEMENT figure EMPTY>
<!ATTLIST figure href CDATA #REQUIRED alt CDATA "a > b" kind (photo|chart) "photo">"##;

    #[test]
    fn content_models_and_required_attributes() {
        let dtd = parse(DTD).unwrap();
        assert_eq!(dtd.element_names().count(), 8);
        let ok = r#"<Root><story><title>T <em>x</em></title><para>a</para><list><para>b</para></list></story><figure href="a.png"/></Root>"#;
        assert_eq!(validate(&dtd, ok), vec![]);
        let bad = r#"<Root><story><para>no title</para></story><figure/><figure href="b"><em>x</em></figure><aside/></Root>"#;
        let p = validate(&dtd, bad);
        let msgs: Vec<String> = p.iter().map(|p| format!("{}: {}", p.path, p.message)).collect();
        assert!(msgs.iter().any(|m| m.starts_with("Root/story[1]: `story` contains para; the DTD asks for (title, (para | list)*)")), "{msgs:?}");
        assert!(msgs.iter().any(|m| m == "Root/figure[1]: `figure` is missing the required attribute `href`"), "{msgs:?}");
        assert!(msgs.iter().any(|m| m == "Root/figure[2]: `figure` should be empty"), "{msgs:?}");
        assert!(msgs.iter().any(|m| m == "Root/aside[1]: `aside` isn't declared in the DTD"), "{msgs:?}");
        // The root's model fails too (aside isn't in it).
        assert!(msgs.iter().any(|m| m.starts_with("Root: ")), "{msgs:?}");
        // Text where only elements are allowed; an element not in a mixed model.
        let p = validate(&dtd, "<Root><story>loose<title><list/></title></story></Root>");
        assert!(p.iter().any(|p| p.message == "`story` can't contain text"), "{p:?}");
        assert!(p.iter().any(|p| p.message == "`list` isn't allowed in `title`"), "{p:?}");
        assert!(parse("<!ELEMENT a (b, c | d)>").is_err());
        assert!(parse("just text").is_err());
    }

    /// A few hundred bytes of nested parameter entities used to inflate multiplicatively across
    /// the eight wholly-string-replacing passes (#713); expansion is capped.
    #[test]
    fn parameter_entities_cannot_expand_without_a_budget() {
        let mut src = String::from("<!ENTITY % e1 \"xx\">\n");
        for i in 2..=6 {
            src.push_str(&format!("<!ENTITY % e{i} \"{}\">\n", format!("%e{};", i - 1).repeat(16)));
        }
        src.push_str("<!ELEMENT r (%e6;)>");
        assert!(src.len() < 500, "the payload is small: {} bytes", src.len());
        let err = parse(&src).unwrap_err();
        assert!(err.contains("expand the DTD beyond"), "{err}");
        // Entities that expand a little still parse.
        let dtd = parse("<!ENTITY % inline \"#PCDATA | em\">\n<!ELEMENT r (%inline;)*>").unwrap();
        assert_eq!(dtd.element_names().collect::<Vec<_>>(), ["r"]);
    }

    #[test]
    fn repetition_matches_like_a_regular_expression() {
        let dtd = parse("<!ELEMENT r ((a, b?)+, c*)><!ELEMENT a EMPTY><!ELEMENT b EMPTY><!ELEMENT c EMPTY>").unwrap();
        for (xml, ok) in [
            ("<r><a/></r>", true),
            ("<r><a/><b/><a/><c/><c/></r>", true),
            ("<r><a/><a/><b/></r>", true),
            ("<r><b/></r>", false),
            ("<r><a/><b/><b/></r>", false),
            ("<r><a/><c/><a/></r>", false),
            ("<r/>", false),
        ] {
            assert_eq!(validate(&dtd, xml).is_empty(), ok, "{xml}");
        }
    }

    #[test]
    fn parameter_entity_bomb_is_rejected() {
        let mut src = String::new();
        for i in (0..10).rev() {
            let value = if i == 0 { "x".to_string() } else { format!("%e{};", i - 1).repeat(8) };
            src.push_str(&format!("<!ENTITY % e{i} \"{value}\">\n"));
        }
        src.push_str("<!ELEMENT root (%e9;)>");
        match parse(&src) {
            Err(error) => assert!(error.contains("parameter entities expand"), "{error}"),
            Ok(_) => panic!("parameter entity expansion bomb was accepted"),
        }
    }

    /// `n` parameter entities, `e{i}` referring to `e{i-1}` and `e0` being `x`, declared in ascending
    /// or descending order, and an element `root` whose model uses the last one.
    fn entity_chain(n: usize, ascending: bool) -> String {
        let mut order: Vec<usize> = (0..n).collect();
        if !ascending {
            order.reverse();
        }
        let mut src = String::new();
        for i in order {
            let value = if i == 0 { "x".to_string() } else { format!("%e{};", i - 1) };
            src.push_str(&format!("<!ENTITY % e{i} \"{value}\">\n"));
        }
        src.push_str(&format!("<!ELEMENT root (%e{};)><!ELEMENT x EMPTY>", n - 1));
        src
    }

    #[test]
    fn parameter_entity_reverse_chain_expands_completely() {
        let dtd = parse(&entity_chain(20, false)).unwrap();
        assert_eq!(validate(&dtd, "<root><x/></root>"), vec![]);
    }

    #[test]
    fn parameter_entity_ascending_chain_expands_completely() {
        // With `e0` declared first, replacing the entities in declaration order resolves one level per pass.
        let dtd = parse(&entity_chain(20, true)).unwrap();
        assert_eq!(validate(&dtd, "<root><x/></root>"), vec![]);
    }

    #[test]
    fn parameter_entity_cycle_is_refused() {
        // Two entities that refer to each other, and one whose value is its own reference.
        for src in ["<!ENTITY % a \"%b;\"><!ENTITY % b \"%a;\"><!ELEMENT root (%a;)>", "<!ENTITY % a \"%a;\"><!ELEMENT root (%a;)>"] {
            match parse(src) {
                Err(error) => assert!(error.contains("refer to themselves"), "{src}: {error}"),
                Ok(dtd) => panic!("a cycle was accepted ({src}): {:?}", dtd.model("root")),
            }
        }
    }

    #[test]
    fn parameter_entity_chain_deeper_than_the_limit_is_refused() {
        for ascending in [true, false] {
            for n in [65, 70] {
                match parse(&entity_chain(n, ascending)) {
                    Err(error) => assert!(error.contains("deeper than 64 levels"), "{n}, {ascending}: {error}"),
                    Ok(dtd) => panic!("a chain of {n} ({ascending}) was accepted: {:?}", dtd.model("root")),
                }
            }
            let dtd = parse(&entity_chain(64, ascending)).unwrap();
            assert_eq!(validate(&dtd, "<root><x/></root>"), vec![], "{ascending}");
        }
    }

    #[test]
    fn parameter_entity_name_scan_stops_at_the_next_percent() {
        // A name never contains `%`, so the search for the closing `;` stops at the next one: the
        // searches of a run of `%` don't overlap and a round stays linear. (Looking past the next
        // `%` would expand this reference to an entity that is named `a%b`.)
        let entities = entities_of(&[("a%b", "X")]);
        assert_eq!(expand_parameter_entities("%a%b;", &entities), Ok("%a%b;".to_string()));
        // A run of `%` around a real reference still finds it.
        let entities = entities_of(&[("model", "EMPTY")]);
        assert_eq!(expand_parameter_entities("%%%model;%%", &entities), Ok("%%EMPTY%%".to_string()));
    }

    #[test]
    fn parameter_entity_with_a_long_name_expands() {
        // A name can be any length: the search for the closing `;` has no window.
        let name = "n".repeat(300);
        let dtd = parse(&format!("<!ENTITY % {name} \"EMPTY\"><!ELEMENT root %{name};>")).unwrap();
        assert_eq!(dtd.model("root"), Some(&Model::Empty));
    }

    #[test]
    fn percent_in_text_without_a_reference_is_left_alone() {
        // `100% sure` (a space ends the search) and a `%` followed by 1 MiB without a `;` are text.
        let text = format!("100% sure, %{}", "a".repeat(1 << 20));
        let entities = entities_of(&[("a", "X")]);
        assert_eq!(expand_parameter_entities(&text, &entities), Ok(text.clone()));
    }

    /// `a` inside `levels` groups, each repeated: `((a)*)*…`.
    fn nested_repetitions(levels: usize) -> String {
        format!("{}a{}", "(".repeat(levels), ")*".repeat(levels))
    }

    #[test]
    fn nested_repetitions_validate_without_going_exponential() {
        // Ten levels over 100 children: each level asked the one below for the same positions again
        // and again, about 10^14 steps without the memo of `ends`.
        let dtd = parse(&format!("<!ELEMENT root {}><!ELEMENT a EMPTY><!ELEMENT b EMPTY>", nested_repetitions(10))).unwrap();
        assert_eq!(validate(&dtd, &format!("<root>{}</root>", "<a/>".repeat(100))), vec![]);
        let problems = validate(&dtd, &format!("<root>{}<b/></root>", "<a/>".repeat(100)));
        assert_eq!(problems.len(), 1, "{problems:?}");
    }

    #[test]
    fn repetition_of_a_sequence_of_optional_elements_validates() {
        // `(a, a?, a?, a?, a?, a?)*` over 90 children: every way to split the children among the
        // repetitions reaches the same positions, and the paths used to be kept apart in each round.
        let dtd = parse("<!ELEMENT r (a, a?, a?, a?, a?, a?)*><!ELEMENT a EMPTY><!ELEMENT b EMPTY>").unwrap();
        assert_eq!(validate(&dtd, &format!("<r>{}</r>", "<a/>".repeat(90))), vec![]);
        let problems = validate(&dtd, &format!("<r>{}<b/></r>", "<a/>".repeat(90)));
        assert_eq!(problems.len(), 1, "{problems:?}");
    }

    #[test]
    fn parameter_entity_first_declaration_wins() {
        let dtd = parse("<!ENTITY % model \"EMPTY\"><!ENTITY % model \"ANY\"><!ELEMENT root %model;>").unwrap();
        assert_eq!(dtd.model("root"), Some(&Model::Empty));
    }

    #[test]
    fn parameter_entity_unknown_and_lone_percent_are_preserved() {
        let src = "%nothing; <!ELEMENT root EMPTY> %";
        let dtd = parse(src).unwrap();
        assert_eq!(dtd.model("root"), Some(&Model::Empty));
        assert_eq!(expand_parameter_entities("%nothing; %", &Entities::default()), Ok("%nothing; %".to_string()));
    }

    #[test]
    fn parameter_entity_many_flat_declarations_parse() {
        let mut src = String::new();
        for i in 0..5000 {
            src.push_str(&format!("<!ENTITY % e{i} \"x\">\n"));
        }
        src.push_str("<!ELEMENT root (%e0;, %e2499;, %e4999;)><!ELEMENT x EMPTY>");
        let dtd = parse(&src).unwrap();
        assert_eq!(validate(&dtd, "<root><x/><x/><x/></root>"), vec![]);
    }

    /// An element `root` whose content model is `a` inside `depth` nested groups.
    fn nested_model(depth: usize) -> String {
        format!("<!ELEMENT root {}a{}><!ELEMENT a EMPTY>", "(".repeat(depth), ")".repeat(depth))
    }

    #[test]
    fn content_model_nested_100000_deep_is_refused() {
        // One recursion per `(` overflowed the stack: an abort, not a panic.
        match parse(&nested_model(100_000)) {
            Err(error) => assert!(error.contains("nested more than 64 levels"), "{error}"),
            Ok(_) => panic!("a content model nested 100000 deep was accepted"),
        }
    }

    #[test]
    fn content_model_nesting_limit() {
        let dtd = parse(&nested_model(64)).unwrap();
        assert_eq!(validate(&dtd, "<root><a/></root>"), vec![]);
        assert_eq!(validate(&dtd, "<root/>").len(), 1);
        match parse(&nested_model(65)) {
            Err(error) => assert_eq!(error, "<!ELEMENT root>: content model nested more than 64 levels"),
            Ok(_) => panic!("a content model nested 65 deep was accepted"),
        }
    }

    #[test]
    fn sequence_of_40_optional_elements_validates() {
        // Keeping every path through the sequence meant 2^40 positions here.
        let dtd = parse(&format!("<!ELEMENT r ({})><!ELEMENT a EMPTY>", ["a?"; 40].join(", "))).unwrap();
        assert_eq!(validate(&dtd, &format!("<r>{}</r>", "<a/>".repeat(40))), vec![]);
        let problems = validate(&dtd, &format!("<r>{}</r>", "<a/>".repeat(41)));
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].message.starts_with("`r` contains a, a, a"), "{problems:?}");
    }

    /// XML allows U+1680 in a name, though Unicode counts it as white space.
    #[test]
    fn a_name_ends_only_at_xml_white_space() {
        for space in [" ", "\t", "\r\n"] {
            let src = format!(
                "<!ENTITY{space}%{space}p\u{1680}q{space}\"(a\u{1680}b,c)\"><!ELEMENT{space}r\u{1680}s{space}%p\u{1680}q;>\
                 <!ELEMENT{space}a\u{1680}b{space}EMPTY><!ELEMENT c (#PCDATA|a\u{1680}b)*>\
                 <!ATTLIST{space}a\u{1680}b{space}k\u{1680}l{space}CDATA{space}#REQUIRED>"
            );
            let dtd = parse(&src).unwrap();
            assert_eq!(dtd.element_names().collect::<Vec<_>>(), ["r\u{1680}s", "a\u{1680}b", "c"], "{space:?}");
            let item = "<a\u{1680}b k\u{1680}l='1'/>";
            let valid = format!("<r\u{1680}s>{item}<c>{item}</c></r\u{1680}s>");
            assert!(validate(&dtd, &valid).is_empty(), "{space:?}");
            let problems = validate(&dtd, &valid.replacen(" k\u{1680}l='1'", "", 1));
            assert!(problems.len() == 1 && problems[0].message.contains("k\u{1680}l"), "{problems:?}");
        }
    }

    #[test]
    fn white_space_that_xml_does_not_have_is_refused_between_the_parts_of_a_declaration() {
        for declaration in [
            "<!ELEMENT r (a,\u{A0}b)>",
            "<!ELEMENT r\u{3000}(a,b)>",
            "<!ELEMENT r EMPTY><!ATTLIST r k\u{A0}CDATA #REQUIRED>",
            "<!ELEMENT r EMPTY><!ENTITY %\u{A0}p 'x'>",
            "<!ELEMENT r EMPTY><!ENTITY\u{A0}% p 'x'>",
            // A character that a name may hold, where only a separator can be.
            "<!ELEMENT r EMPTY><!ENTITY\u{1680}% p 'x'>",
            "<!ELEMENT r EMPTY><!ENTITY %\u{1680}p 'x'>",
            "<!ELEMENT r EMPTY><!ENTITY % p\u{1680}'x'>",
            "<!ELEMENT r EMPTY><!ENTITY % p 'x'\u{1680}>",
            "<!ELEMENT\u{1680}r EMPTY>",
            "<!ELEMENT r EMPTY><!ATTLIST\u{1680}r k CDATA #REQUIRED>",
        ] {
            let error = parse(declaration).unwrap_err();
            assert!(error.contains("is not white space in XML"), "{declaration:?}: {error}");
        }
        // In a quoted string it is text.
        assert!(parse("<!ENTITY % p 'a\u{A0}b'><!ELEMENT r EMPTY><!ATTLIST r k CDATA 'a\u{A0}b'>").is_ok());
        // A name may start with U+1680 after a separator.
        let dtd = parse("<!ENTITY % \u{1680}p 'EMPTY'><!ELEMENT \u{1680}r %\u{1680}p;>").unwrap();
        assert_eq!(dtd.model("\u{1680}r"), Some(&Model::Empty));
    }

    #[test]
    fn a_processing_instruction_holds_no_declaration_comment_or_reference() {
        for data in ["<!ENTITY\u{A0}x 'y'>", "<!ELEMENT r ANY>", "<!ATTLIST r k CDATA #REQUIRED>", "<!--", "%e;", "it's > \""] {
            let dtd = parse(&format!("<!ENTITY % e \"?><!ELEMENT r ANY><?x\"><?note {data} ?><!ELEMENT r EMPTY>")).unwrap();
            assert_eq!(dtd.model("r"), Some(&Model::Empty), "{data}");
            assert!(validate(&dtd, "<r/>").is_empty(), "{data}");
        }
        // One starts only between declarations: in a quoted string `<?` is text.
        let dtd = parse("<!ENTITY % open '<?'><!ENTITY % model \"EMPTY\"><!ELEMENT r %model;>").unwrap();
        assert_eq!(dtd.model("r"), Some(&Model::Empty));
        assert_eq!(parse("<!ELEMENT r EMPTY><?note").unwrap_err(), "unterminated DTD processing instruction");
    }

    #[test]
    fn incomplete_declarations_and_malformed_mixed_models_are_rejected() {
        assert!(parse("<!ELEMENT r EMPTY").is_err());
        assert!(parse("<!-- unterminated").is_err());
        for model in ["(#PCDATA | a)", "(#PCDATA, a)*", "(#PCDATA | )*", "(#PCDATA | a)* junk"] {
            assert!(parse(&format!("<!ELEMENT r {model}>")).is_err(), "{model}");
        }
        assert!(parse("<!ELEMENT r (#PCDATA)>").is_ok());
        assert!(parse("<!ELEMENT r (#PCDATA)*>").is_ok());
        assert!(parse("<!ELEMENT r (#PCDATA | a)*>").is_ok());
    }

    #[test]
    fn parameter_entities_are_not_expanded_inside_comments() {
        let dtd = parse(
            r#"<!ENTITY % e "--> <!ELEMENT r ANY> <!--">
<!-- %e; -->
<!ELEMENT r EMPTY>
<!ELEMENT a EMPTY>"#,
        )
        .unwrap();
        assert_eq!(dtd.model("r"), Some(&Model::Empty));
        assert!(!validate(&dtd, "<r><a/></r>").is_empty());
    }

    #[test]
    fn a_comment_does_not_start_in_a_quoted_string() {
        for declaration in ["<!ENTITY a \"x <!-- y\">", "<!ENTITY a 'x <!-- y'>", "<!NOTATION n SYSTEM \"<!--\">"] {
            // The reference after the string is expanded whether or not a `-->` follows it.
            for end in ["", "<!-- end -->"] {
                let dtd = parse(&format!("<!ENTITY % model 'EMPTY'>{declaration}<!ELEMENT r %model;>{end}")).unwrap();
                assert_eq!(dtd.model("r"), Some(&Model::Empty), "{declaration} {end}");
            }
        }
        // After the string a comment is a comment again.
        let dtd = parse("<!ENTITY % e '--><!ELEMENT r ANY><!--'><!ENTITY a \"<!--\"><!-- %e; --><!ELEMENT r EMPTY>").unwrap();
        assert_eq!(dtd.model("r"), Some(&Model::Empty));
    }

    #[test]
    fn a_reference_in_a_quoted_string_is_not_expanded_there() {
        for src in [
            // The referenced value holds the quote of the string.
            "<!ENTITY % c \"it's\"><!ENTITY % unused '<!-- %c; --><!ELEMENT r ANY>'><!ELEMENT r EMPTY>",
            "<!ENTITY % c \"it's\"><!ENTITY d '%c;'><!ELEMENT r EMPTY>",
            "<!ENTITY % c \"it's\"><!ELEMENT r EMPTY><!ATTLIST r k CDATA '%c;'>",
            // A comment in the value names the entity.
            "<!ENTITY % a \"<!-- replaces %a; --><!ELEMENT r EMPTY>\">%a;",
            // Another entity holds `[`, which `a` does not refer to.
            "<!ENTITY % unused '['><!ENTITY % a \"<!-- replaces %a; --><!ELEMENT r EMPTY>\">%a;",
            "<!ENTITY % a \"<!-- replaces %a; --><!ELEMENT r EMPTY>\"><!ENTITY % user '[%a;'>%a;",
            // The value's own reference is expanded where the entity is referenced.
            "<!ENTITY % model 'EMPTY'><!ENTITY % d \"<!-- d --><!ELEMENT r %model;>\">%d;",
        ] {
            let dtd = parse(src).unwrap();
            assert_eq!(dtd.model("r"), Some(&Model::Empty), "{src}");
        }
    }

    fn entities_of(values: &[(&str, &str)]) -> Entities {
        let mut entities = Entities::default();
        for (name, value) in values {
            entities.declare(name, value.to_string());
        }
        entities
    }

    /// The names of the elements that `src` declares.
    fn declared_elements(src: &str) -> Vec<String> {
        parse(src).unwrap_or_else(|error| panic!("{src}: {error}")).element_names().map(str::to_string).collect()
    }

    #[test]
    fn the_declarations_in_an_ignored_section_are_left_out() {
        let entities = "<!ENTITY % off ' IGNORE '><!ENTITY % draft \"%off;\"><!ENTITY % end ']]><!ELEMENT x ANY>'>";
        let deep = format!("{}{}", "<![INCLUDE[<!ELEMENT x ANY>".repeat(10_000), "]]>".repeat(10_000));
        for keyword in ["IGNORE", " IGNORE\r\n", "%off;", "\t%draft; "] {
            for contents in [
                "",
                "<!ELEMENT x ANY><!ELEMENT y ANY><!ATTLIST r k CDATA #REQUIRED>",
                "<![INCLUDE[<!ELEMENT x ANY>]]><!ELEMENT y ANY>",
                "<![IGNORE[<!ELEMENT x ANY>]]><![%unknown;[]]><!ELEMENT y ANY>",
                // Quotes, comments, instructions and references are text there.
                "it's <!ELEMENT x ANY>",
                "<!-- <!ELEMENT x ANY>",
                "<?note <!ELEMENT x ANY>",
                "<!ELEMENT x ANY> %end; <!ELEMENT y ANY>",
                "<!ELEMENT é ANY> ]] > ]",
                deep.as_str(),
            ] {
                let src = format!("{entities}<![{keyword}[{contents}]]><!ELEMENT r EMPTY>");
                let dtd = parse(&src).unwrap_or_else(|error| panic!("{keyword:?} {contents:.80}: {error}"));
                assert_eq!(dtd.element_names().collect::<Vec<_>>(), ["r"], "{keyword:?} {contents:.80}");
                assert_eq!(validate(&dtd, "<r/>"), vec![], "{keyword:?} {contents:.80}");
            }
        }
    }

    #[test]
    fn the_declarations_in_an_included_section_are_read() {
        // The name of `mode` comes from a reference.
        let entities = "<!ENTITY % on 'INCLUDE'><!ENTITY % empty ''><!ENTITY % n 'mode'><!ENTITY % %n;'%on;'>";
        for keyword in ["INCLUDE", "\nINCLUDE ", "%on;", " %empty; INCLUDE ", "%empty;%on;%empty;", "%mode;"] {
            for (contents, names) in [
                ("", &["r"][..]),
                ("<!ELEMENT x ANY><!ELEMENT y ANY>", &["x", "y", "r"]),
                ("<!ELEMENT x ANY><![IGNORE[<!ELEMENT z ANY><!ELEMENT z ANY>]]><!ELEMENT y ANY>", &["x", "y", "r"]),
                ("<![INCLUDE[<![%on;[<!ELEMENT x ANY>]]>]]><!ELEMENT y ANY>", &["x", "y", "r"]),
                // The marks of a section are text in a string, a comment and an instruction.
                ("<!ENTITY a ']]><![IGNORE['><!-- ]]><![IGNORE[ --><?note ]]><![IGNORE[ ?><!ELEMENT x ANY>", &["x", "r"]),
            ] {
                assert_eq!(declared_elements(&format!("{entities}<![{keyword}[{contents}]]><!ELEMENT r EMPTY>")), names);
            }
        }
    }

    #[test]
    fn only_entities_outside_ignored_sections_are_declared() {
        // The first declaration that counts wins, and one in an included section can switch the next.
        for (first, model) in [("IGNORE", Model::Any), ("INCLUDE", Model::Empty)] {
            let src = format!(
                "<!ENTITY % first '{first}'><![%first;[<!ENTITY % unused ''><!ENTITY % model 'EMPTY'><!ENTITY % extra 'INCLUDE'>]]>\
                 <!ENTITY % model 'ANY'><!ENTITY % extra 'IGNORE'><!ELEMENT r %model;><![%extra;[<!ELEMENT x ANY><!ELEMENT y ANY>]]>"
            );
            let dtd = parse(&src).unwrap();
            assert_eq!(dtd.element_names().count(), if first == "INCLUDE" { 3 } else { 1 }, "{first}");
            assert_eq!(dtd.model("r"), Some(&model), "{first}");
        }
    }

    #[test]
    fn a_section_in_the_value_of_an_entity_is_resolved_where_the_entity_is_referenced() {
        let src = "<!ENTITY % on 'INCLUDE'><!ENTITY % d \"<![IGNORE[<!ELEMENT x ANY><!ELEMENT y ANY>]]><![%on;[<!ELEMENT r EMPTY>]]>\">";
        assert_eq!(declared_elements(&format!("{src}%d;<!ELEMENT s EMPTY>")), ["r", "s"]);
        assert_eq!(declared_elements(&format!("{src}<![IGNORE[%d;]]><!ELEMENT s EMPTY>")), ["s"]);
        // XML resolves the references in a value before it reads the section.
        let entities = "<!ENTITY % start '<![IGNORE['><!ENTITY % end ']]><!ELEMENT r EMPTY><![IGNORE['><!ENTITY % tail '%end;'>";
        for value in ["<![IGNORE[%end;]]>", "%start;%end;]]>", "%start;%tail;]]>"] {
            let src = format!("{entities}<!ENTITY % d '{value}'>%d;<!ELEMENT s EMPTY>");
            assert_eq!(declared_elements(&src), ["r", "s"], "{value}");
        }
        for src in [
            "<!ENTITY % end ']]>'><!ENTITY % d '<![IGNORE[%end;'>%d;<!ELEMENT r EMPTY>",
            "<!ENTITY % k 'NORE'><!ENTITY % d '<![IG%k;[]]>'>%d;<!ELEMENT r EMPTY>",
            "<!ENTITY % end '-->'><!ENTITY % d '<![INCLUDE[<!-- %end; <!ELEMENT r EMPTY> <!-- -->]]>'>%d;",
        ] {
            assert_eq!(declared_elements(src), ["r"], "{src}");
        }
    }

    #[test]
    fn an_ignored_section_opener_can_be_assembled_from_fragments() {
        let src = "<!ENTITY % p '<!'><!ENTITY % end ']]><!ELEMENT r EMPTY>'><!ENTITY % tail '%end;%p;[IGNORE['>\
                   <!ENTITY % d '%p;[IGNORE[%tail;]]>'>%d;<!ELEMENT s EMPTY>";
        assert_eq!(declared_elements(src), ["r", "s"]);
    }

    #[test]
    fn a_section_reached_through_entities_keeps_the_limit_on_their_depth() {
        for (levels, accepted) in [(MAX_PARAMETER_ENTITY_DEPTH, true), (MAX_PARAMETER_ENTITY_DEPTH + 1, false)] {
            let mut src = "<!ENTITY % a1 '<![IGNORE[<!ELEMENT x ANY>]]>'>".to_string();
            for level in 2..=levels {
                src.push_str(&format!("<!ENTITY % a{level} '%a{};'>", level - 1));
            }
            src.push_str(&format!("%a{levels};<!ELEMENT r EMPTY>"));
            let names = parse(&src).map(|dtd| dtd.element_names().map(str::to_string).collect::<Vec<_>>());
            assert_eq!(names, if accepted { Ok(vec!["r".to_string()]) } else { Err(too_deep()) }, "{levels}");
        }
    }

    #[test]
    fn unused_aliases_do_not_spend_the_section_resolution_budget() {
        let mut src = format!("<!ENTITY % unused '<![IGNORE[]]>'><!ENTITY % large '{}'>", "x".repeat(256 * 1024));
        for alias in 0..65 {
            src.push_str(&format!("<!ENTITY % alias{alias} '%large;'>"));
        }
        src.push_str("<!ELEMENT r EMPTY>");
        let dtd = parse(&src).unwrap();
        assert_eq!(dtd.model("r"), Some(&Model::Empty));
    }

    #[test]
    fn an_unused_section_does_not_hide_excessive_keyword_nesting() {
        let mut src = "<!ENTITY % unused '<![IGNORE[]]>'><!ENTITY % k1 'INCLUDE'>".to_string();
        let levels = MAX_PARAMETER_ENTITY_DEPTH + 1;
        for level in 2..=levels {
            src.push_str(&format!("<!ENTITY % k{level} '%k{};'>", level - 1));
        }
        src.push_str(&format!("<![%k{levels};[<!ELEMENT x ANY>]]><!ELEMENT r EMPTY>"));
        assert_eq!(parse(&src).unwrap_err(), too_deep());
    }

    #[test]
    fn a_section_that_does_not_end_or_has_another_keyword_is_refused() {
        for section in [
            "<![IGNORE[<!ELEMENT x ANY>",
            "<![IGNORE[<![INCLUDE[]]>",
            "<![IGNORE[ ]]",
            "<![INCLUDE[<!ELEMENT x ANY>",
            "<![INCLUDE[<![INCLUDE[]]>",
            "<![IGNORE",
            "<!ENTITY % d '<![INCLUDE['>%d;",
        ] {
            assert_eq!(parse(&format!("<!ELEMENT r EMPTY>{section}")).unwrap_err(), UNTERMINATED_SECTION, "{section}");
        }
        for section in [
            "<![[]]>",
            "<![ignore[]]>",
            "<![CDATA[]]>",
            "<![IGNORED[]]>",
            "<![%unknown;[]]>",
            "<![%later;[]]><!ENTITY % later 'IGNORE'>",
            "<!ENTITY % half 'CLUDE'><![IN%half;[]]>",
            "<!ENTITY % on 'INCLUDE'><![%on;%on;[]]>",
        ] {
            let error = parse(&format!("<!ELEMENT r EMPTY>{section}")).unwrap_err();
            assert!(error.contains("neither INCLUDE nor IGNORE"), "{section}: {error}");
        }
        assert_eq!(parse("<!ENTITY % a '%b;'><!ENTITY % b '%a;'><![%a;[]]>").unwrap_err(), too_deep());
    }

    #[test]
    fn the_keyword_of_a_section_has_limits_on_its_length_and_its_references() {
        // Each section reads the value of its keyword twice: for the entities and for the text.
        for (sections, accepted) in [(100, true), (1_000, false)] {
            let keyword = format!("{:1$}", "INCLUDE", MAX_RESOLVED_BYTES / 1_000);
            let src = format!("<!ENTITY % k '{keyword}'>{}<!ELEMENT r EMPTY>", "<![%k;[]]>".repeat(sections));
            assert_eq!(parse(&src).is_ok(), accepted, "{sections}");
        }
        for (levels, accepted) in [(MAX_PARAMETER_ENTITY_DEPTH, true), (MAX_PARAMETER_ENTITY_DEPTH + 1, false)] {
            let mut src = "<!ENTITY % k1 'INCLUDE'>".to_string();
            for level in 2..=levels {
                src.push_str(&format!("<!ENTITY % k{level} '%k{};'>", level - 1));
            }
            src.push_str(&format!("<![%k{levels};[<!ELEMENT x ANY>]]><!ELEMENT r EMPTY>"));
            assert_eq!(parse(&src).is_ok(), accepted, "{levels}");
        }
    }

    #[test]
    fn a_parameter_entity_needs_white_space_between_its_name_and_value() {
        for name_and_value in ["p\"<!ELEMENT a EMPTY>\"", "p'x'", "p'%n;'", "%n;q'x'", "p%unknown;'x'", "'x'"] {
            let error = parse(&format!("<!ENTITY % n 'm'><!ENTITY % {name_and_value}><!ELEMENT r ANY>")).unwrap_err();
            assert!(error.contains("between the name and the value"), "{name_and_value}: {error}");
        }
        assert_eq!(declared_elements("<!ENTITY % p \"<!ELEMENT a EMPTY>\"> %p; <!ELEMENT r ANY>"), ["a", "r"]);
        // XML puts a space on each side of the text of a reference.
        for name in ["%n;", "p%empty;"] {
            let src = format!("<!ENTITY % n 'p'><!ENTITY % empty ''><!ENTITY % {name}'<!ELEMENT a EMPTY>'>%p;<!ELEMENT r ANY>");
            assert_eq!(declared_elements(&src), ["a", "r"], "{name}");
        }
        assert_eq!(declared_elements("<!ENTITY % p SYSTEM\"p.ent\"><!ELEMENT r ANY>"), ["r"]);
    }

    #[test]
    fn notation_attribute_type_keeps_following_required_attribute_aligned() {
        let dtd = parse("<!ELEMENT r ANY><!ATTLIST r kind NOTATION (png|jpeg) #IMPLIED id CDATA #REQUIRED>").unwrap();
        assert!(validate(&dtd, "<r kind='png'/>").iter().any(|p| p.message.contains("required attribute `id`")));
        assert!(validate(&dtd, "<r id='x'/>").is_empty());
    }

    #[test]
    fn malformed_or_unbounded_xml_is_rejected_before_validation() {
        let dtd = parse("<!ELEMENT r ANY><!ELEMENT a EMPTY>").unwrap();
        for xml in ["<r/><broken", "<r></r><a/>", "<r a='1' a='2'/>"] {
            assert!(!validate(&dtd, xml).is_empty(), "{xml}");
        }
        let deep = format!("{}{}", "<r>".repeat(MAX_VALIDATION_DEPTH + 1), "</r>".repeat(MAX_VALIDATION_DEPTH + 1));
        let problems = validate(&dtd, &deep);
        assert!(problems.iter().any(|p| p.message.contains("nesting exceeds")), "{problems:?}");
    }

    #[test]
    fn references_must_be_declared_and_empty_elements_must_have_no_content() {
        let dtd = parse("<!ELEMENT r ANY><!ELEMENT e EMPTY><!ENTITY known 'value'>").unwrap();
        assert!(validate(&dtd, "<r>&missing;</r>").iter().any(|p| p.message.contains("unsupported general entity")));
        assert!(validate(&dtd, "<r>&known;</r>").iter().any(|p| p.message.contains("unsupported general entity")));
        assert!(validate(&dtd, "<r>&#x41;&amp;</r>").is_empty());
        assert!(!validate(&dtd, "<r>&#0;</r>").is_empty());
        for xml in ["<e> </e>", "<e><!--x--></e>", "<e><?work x?></e>", "<e>&amp;</e>"] {
            assert!(validate(&dtd, xml).iter().any(|p| p.message.contains("should be empty")), "{xml}");
        }
        assert!(validate(&dtd, "<e/>").is_empty());
    }

    #[test]
    fn ambiguous_content_matching_stops_at_its_budget() {
        let dtd = parse("<!ELEMENT r ((a*)*)*><!ELEMENT a EMPTY>").unwrap();
        let xml = format!("<r>{}</r>", "<a/>".repeat(10_000));
        let problems = validate(&dtd, &xml);
        assert!(problems.iter().any(|p| p.message.contains("matching exceeded its ")), "{}", problems.len());
    }

    /// The steps that `work` takes, and its result.
    fn steps_of<T>(work: impl FnOnce() -> T) -> (usize, T) {
        STEPS.with(|steps| steps.set(0));
        let result = work();
        (STEPS.with(std::cell::Cell::get), result)
    }

    #[test]
    fn the_list_of_problems_stops_at_its_limit() {
        let dtd = parse("<!ELEMENT r ANY>").unwrap();
        let problems_of = |children: usize| validate(&dtd, &format!("<r>{}</r>", "<x/>".repeat(children)));
        let full = problems_of(MAX_PROBLEMS);
        assert_eq!(full.len(), MAX_PROBLEMS);
        assert_eq!(full.last().map(|p| p.path.clone()), Some(format!("r/x[{MAX_PROBLEMS}]")));
        let mut over = problems_of(MAX_PROBLEMS + 5);
        let last = over.pop().unwrap();
        assert_eq!((last.path.as_str(), last.message.as_str()), ("", "too many problems: the rest of the document wasn't checked"));
        assert_eq!(over, full);
    }

    #[test]
    fn the_text_of_all_problems_stops_at_its_limit() {
        let dtd = parse("<!ELEMENT r ANY>").unwrap();
        let problems = validate(&dtd, &format!("<r>{}</r>", format!("<{}/>", "x".repeat(4000)).repeat(3000)));
        let bytes: usize = problems.iter().map(|p| p.path.len() + p.message.len()).sum();
        // Each problem has the name twice, in its path and its message.
        assert!(bytes > MAX_PROBLEM_BYTES - 9000 && bytes <= MAX_PROBLEM_BYTES + 100, "{bytes}");
        assert!(problems.last().is_some_and(|p| p.message.starts_with("too many problems")), "{}", problems.len());
    }

    #[test]
    fn a_message_shows_only_the_start_of_a_long_list() {
        // 166 times the three characters of `a, ` or `b, `, and two more, are 500.
        let dtd = parse(&format!("<!ELEMENT r ({})><!ELEMENT a EMPTY><!ELEMENT b EMPTY>", ["b"; 2000].join(","))).unwrap();
        let (steps, problems) = steps_of(|| validate(&dtd, &format!("<r>{}</r>", "<a/>".repeat(2000))));
        let (got, model) = (format!("{}a,…", "a, ".repeat(166)), format!("({}b…", "b, ".repeat(166)));
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].message, format!("`r` contains {got}; the DTD asks for {model}; child 1, `a`, doesn't match"));
        // One lookup per element, one item matched, 167 items shown and the one whose comma is cut.
        assert_eq!(steps, 2001 + 1 + 168);
        // A list of the limit's length is shown whole.
        let whole = excerpt(|out| out.write_str(&"é".repeat(MAX_EXCERPT_CHARS)));
        assert_eq!(whole, "é".repeat(MAX_EXCERPT_CHARS));
    }

    #[test]
    fn a_read_error_shows_only_the_start_of_a_long_name() {
        let dtd = parse("<!ELEMENT r ANY>").unwrap();
        let message_of = |xml: &str| {
            let problems = validate(&dtd, xml);
            assert_eq!(problems.len(), 1);
            assert_eq!(problems[0].path, "");
            problems[0].message.clone()
        };
        let start = "unsupported general entity reference `&";
        let room = MAX_EXCERPT_CHARS - start.len();
        let long = message_of(&format!("<r>&{};</r>", "é".repeat(4 * MAX_EXCERPT_CHARS)));
        assert_eq!(long, format!("not well-formed XML: {start}{}…", "é".repeat(room)));
        // An error of the limit's length is shown whole: the name, and the `;` and the backtick after it.
        let name = "é".repeat(room - 2);
        assert_eq!(message_of(&format!("<r>&{name};</r>")), format!("not well-formed XML: {start}{name};`"));
        // The XML reader's own errors repeat names too.
        let tags = message_of(&format!("<{}></r>", "x".repeat(4 * MAX_EXCERPT_CHARS)));
        assert!(tags.ends_with("xxx…"), "{tags}");
        assert_eq!(tags.chars().count(), "not well-formed XML: ".len() + MAX_EXCERPT_CHARS + 1);
    }

    #[test]
    fn a_message_with_a_cut_list_names_the_child_that_does_not_match() {
        let declared = "<!ELEMENT title EMPTY><!ELEMENT para EMPTY><!ELEMENT note EMPTY><!ELEMENT figure EMPTY>";
        let dtd = parse(&format!("<!ELEMENT story (title?, (para | note)+)>{declared}")).unwrap();
        let message_of = |paras: usize, end: &str| {
            let problems = validate(&dtd, &format!("<story><title/>{}{end}<note/></story>", "<para/>".repeat(paras)));
            assert_eq!(problems.len(), 1, "{problems:?}");
            problems[0].message.clone()
        };
        let long = message_of(200, "<figure/>");
        assert!(long.ends_with("…; the DTD asks for (title?, (para | note)+); child 202, `figure`, doesn't match"), "{long}");
        // Every child matches, but the model asks for one more.
        let dtd = parse("<!ELEMENT r (a+, b)><!ELEMENT a EMPTY><!ELEMENT b EMPTY>").unwrap();
        let problems = validate(&dtd, &format!("<r>{}</r>", "<a/>".repeat(300)));
        assert!(problems.len() == 1 && problems[0].message.ends_with("…; the DTD asks for (a+, b); more is needed after child 300"), "{problems:?}");
        // A list that is shown whole needs no such note.
        assert_eq!(message_of(1, "<figure/>"), "`story` contains title, para, figure, note; the DTD asks for (title?, (para | note)+)");
    }

    #[test]
    fn a_sequence_stops_at_the_first_item_that_does_not_match() {
        let dtd = parse(&format!("<!ELEMENT r (a?, {})>", ["b"; 1000].join(","))).unwrap();
        let Some(Model::Children(cp)) = dtd.model("r") else { panic!("a model of elements") };
        let (steps, positions) = steps_of(|| ends(cp, &["a"], 0, &mut EndsMemo::new(), &mut MatchBudget::default()));
        assert_eq!(positions, Ok(vec![]));
        assert_eq!(steps, 2);
    }

    #[test]
    fn each_element_and_attribute_name_is_looked_up_once() {
        let names: Vec<String> = (0..500).map(|i| format!("n{i}")).collect();
        let declared: String = names.iter().map(|n| format!("<!ELEMENT {n} EMPTY><!ATTLIST {n} k CDATA #REQUIRED>")).collect();
        let dtd = parse(&format!("<!ELEMENT r (#PCDATA|{})*>{declared}", names.join("|"))).unwrap();
        let children: String = names.iter().map(|n| format!("<{n} k=''/>")).collect();
        let (steps, problems) = steps_of(|| validate(&dtd, &format!("<r>{children}</r>")));
        assert_eq!(problems, vec![]);
        // Every element's declaration, and each child in the model of `r` and its attribute.
        assert_eq!(steps, 501 + 500 + 500);
    }

    #[test]
    fn a_name_declared_twice_keeps_its_first_model_and_its_place() {
        let attributes = "<!ATTLIST a k CDATA #REQUIRED><!ATTLIST a j CDATA #REQUIRED k CDATA #REQUIRED>";
        let dtd = parse(&format!("<!ELEMENT b EMPTY><!ELEMENT a ANY><!ELEMENT b ANY>{attributes}")).unwrap();
        assert_eq!(dtd.element_names().collect::<Vec<_>>(), ["b", "a", "b"]);
        assert_eq!(dtd.model("b"), Some(&Model::Empty));
        // An attribute that two declarations require is reported once.
        let messages: Vec<String> = validate(&dtd, "<a/>").into_iter().map(|p| p.message).collect();
        assert_eq!(messages, ["`a` is missing the required attribute `k`", "`a` is missing the required attribute `j`"]);
    }
}
