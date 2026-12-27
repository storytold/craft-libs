//! BSTR byte images are retained for StrConv without changing String's VBA type identity.
use std::{fmt, ops::Deref, rc::Rc};
#[derive(Clone, Debug)]
pub struct Text {
    text: Rc<str>,
    raw: Option<Rc<[u8]>>,
}
impl Text {
    pub fn unicode(text: impl Into<Rc<str>>) -> Self {
        Self { text: text.into(), raw: None }
    }
    pub fn packed(bytes: Vec<u8>) -> Self {
        let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().copied().map(u16::from_le_bytes).collect();
        Self { text: String::from_utf16_lossy(&units).into(), raw: Some(bytes.into()) }
    }
    pub fn from_bytes(bytes: Vec<u8>) -> Self {
        if bytes.len().is_multiple_of(2) {
            let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().copied().map(u16::from_le_bytes).collect();
            if let Ok(text) = String::from_utf16(&units) {
                return Self::unicode(text);
            }
        }
        Self::packed(bytes)
    }
    pub fn units(&self) -> Vec<u16> {
        self.bytes().as_chunks::<2>().0.iter().copied().map(u16::from_le_bytes).collect()
    }
    pub fn packed_bytes(&self) -> Option<&[u8]> {
        self.raw.as_deref()
    }
    pub fn bytes(&self) -> Vec<u8> {
        self.raw.as_deref().map(Vec::from).unwrap_or_else(|| self.text.encode_utf16().flat_map(u16::to_le_bytes).collect())
    }
    pub fn byte_len(&self) -> usize {
        self.raw.as_ref().map_or_else(|| self.text.encode_utf16().count() * 2, |b| b.len())
    }
}
impl Deref for Text {
    type Target = str;
    fn deref(&self) -> &str {
        &self.text
    }
}
impl AsRef<str> for Text {
    fn as_ref(&self) -> &str {
        &self.text
    }
}
impl fmt::Display for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.text.fmt(f)
    }
}
impl PartialEq for Text {
    fn eq(&self, other: &Self) -> bool {
        if self.raw.is_none() && other.raw.is_none() { self.text == other.text } else { self.bytes() == other.bytes() }
    }
}
impl From<Rc<str>> for Text {
    fn from(text: Rc<str>) -> Self {
        Self::unicode(text)
    }
}
impl From<String> for Text {
    fn from(text: String) -> Self {
        Self::unicode(text)
    }
}
impl From<&str> for Text {
    fn from(text: &str) -> Self {
        Self::unicode(text)
    }
}
impl From<Text> for Rc<str> {
    fn from(value: Text) -> Self {
        value.text
    }
}
