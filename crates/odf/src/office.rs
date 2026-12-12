//! Office names resolved in scope while keeping the XML reader's lexical names and spans.

use std::collections::BTreeMap;
use std::ops::Range;

use craft_xml::{Event, Events, Limits, Options};

pub(crate) const URI: &str = "urn:oasis:names:tc:opendocument:xmlns:office:1.0";

type Bindings = BTreeMap<String, String>;

pub(crate) struct OfficeEvents<'a, 'i> {
    events: Events<'static, 'i>,
    inherited: Option<&'a Bindings>,
    bindings: Bindings,
    undo: Vec<(String, Option<String>)>,
    levels: Vec<usize>,
    ended: bool,
}

pub(crate) fn declaration(name: &str) -> Option<&str> {
    if name == "xmlns" { Some("") } else { name.strip_prefix("xmlns:") }
}

impl<'a, 'i> OfficeEvents<'a, 'i> {
    pub(crate) fn new(xml: &'i [u8], limits: Limits, inherited: Option<&'a Bindings>) -> Self {
        Self {
            events: Options::default().with_limits(limits).events(xml),
            inherited,
            bindings: Bindings::new(),
            undo: Vec::new(),
            levels: Vec::new(),
            ended: false,
        }
    }

    pub(crate) fn read(&mut self) -> Result<Option<Event>, craft_xml::Error> {
        if std::mem::take(&mut self.ended)
            && let Some(mark) = self.levels.pop()
        {
            while self.undo.len() > mark {
                let Some((prefix, old)) = self.undo.pop() else { break };
                if let Some(uri) = old {
                    self.bindings.insert(prefix, uri);
                } else {
                    self.bindings.remove(&prefix);
                }
            }
        }
        let next = self.events.next()?;
        if let Some(Event::Start { attrs, .. }) = &next {
            self.levels.push(self.undo.len());
            for (name, uri) in attrs {
                if let Some(prefix) = declaration(name) {
                    let old = self.bindings.insert(prefix.to_string(), uri.clone());
                    self.undo.push((prefix.to_string(), old));
                }
            }
        }
        self.ended = matches!(next, Some(Event::End { .. }));
        Ok(next)
    }

    pub(crate) fn span(&self) -> Range<usize> {
        self.events.span()
    }

    pub(crate) fn depth(&self) -> usize {
        self.levels.len()
    }

    pub(crate) fn bindings(&self) -> &Bindings {
        &self.bindings
    }

    fn office_prefix(&self, prefix: &str) -> bool {
        match self.bindings.get(prefix).or_else(|| self.inherited.and_then(|b| b.get(prefix))) {
            Some(uri) => uri == URI,
            // Older unbound fragments already accepted the literal prefix. An explicit
            // binding always takes precedence, even when it names a different namespace.
            None => prefix == "office",
        }
    }

    pub(crate) fn element<'n>(&self, name: &'n str) -> Option<&'n str> {
        let (prefix, local) = name.split_once(':').unwrap_or(("", name));
        self.office_prefix(prefix).then_some(local)
    }

    pub(crate) fn attribute<'n>(&self, name: &'n str) -> Option<&'n str> {
        let (prefix, local) = name.split_once(':')?;
        (prefix != "xmlns" && self.office_prefix(prefix)).then_some(local)
    }

    #[cfg(feature = "text")]
    pub(crate) fn interpreted(&self, name: String, attribute: bool) -> String {
        let local = if attribute { self.attribute(&name) } else { self.element(&name) };
        if let Some(local) = local
            && !name.starts_with("office:")
        {
            format!("office:{local}")
        } else if local.is_none()
            && let Some(local) = name.strip_prefix("office:")
        {
            format!("?:{local}")
        } else {
            name
        }
    }
}
