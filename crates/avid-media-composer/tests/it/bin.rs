//! A writer for small little-endian bins in the layouts the reader decodes.

/// An object to write: its class and payload.
pub struct Object {
    pub class: [u8; 4],
    pub payload: Vec<u8>,
}

/// A bin under construction. Object references are 1-based positions in `objects`.
#[derive(Default)]
pub struct Writer {
    objects: Vec<Object>,
    /// (object, placed by the user).
    members: Vec<(u32, bool)>,
}

/// A track of a mob: its number and component.
pub struct Track {
    pub number: u16,
    pub component: u32,
}

/// What a component starts with.
pub struct Common<'a> {
    pub kind: u16,
    /// Edit rate as a decimal mantissa and exponent: (24, 0) is 24, (23976, -3) is 23.976.
    pub rate: (i32, i16),
    pub name: Option<&'a str>,
    pub attributes: u32,
}

impl Writer {
    /// Add an object and return its reference.
    pub fn add(&mut self, class: &[u8; 4], payload: Vec<u8>) -> u32 {
        self.objects.push(Object { class: *class, payload });
        self.objects.len() as u32
    }

    /// Add a mob to the bin's membership.
    pub fn member(&mut self, object: u32, placed: bool) {
        self.members.push((object, placed));
    }

    /// The bin's bytes, with the membership root last.
    pub fn finish(mut self) -> Vec<u8> {
        let mut root = vec![2, 0x0e];
        u32_(&mut root, 0);
        root.extend_from_slice(&0x0123_4567_89ab_cdefu64.to_le_bytes());
        root.extend_from_slice(&(self.members.len() as u16).to_le_bytes());
        for (object, placed) in &self.members {
            u32_(&mut root, *object);
            root.extend_from_slice(&[0; 8]);
            root.push(u8::from(*placed));
        }
        self.add(b"ABIN", root);
        let mut b = Vec::new();
        text(&mut b, Some("Domain"));
        tag(&mut b, *b"OBJD");
        text(&mut b, Some("AObjDoc"));
        b.push(4);
        text(&mut b, Some("2026/12/08 00:00:00"));
        u32_(&mut b, self.objects.len() as u32);
        u32_(&mut b, self.objects.len() as u32);
        b.extend_from_slice(&[0; 20]);
        text(&mut b, Some("synthetic"));
        b.extend_from_slice(&[0; 16]);
        for o in &self.objects {
            tag(&mut b, o.class);
            u32_(&mut b, o.payload.len() as u32);
            b.extend_from_slice(&o.payload);
        }
        b
    }

    /// Attributes: `(name, value)` where a value is an integer, text, or a reference.
    pub fn attributes(&mut self, entries: &[(&str, Attr<'_>)]) -> u32 {
        let mut p = vec![2, 1];
        u32_(&mut p, entries.len() as u32);
        for (name, value) in entries {
            match value {
                Attr::Int(i) => {
                    u32_(&mut p, 1);
                    text(&mut p, Some(name));
                    p.extend_from_slice(&i.to_le_bytes());
                }
                Attr::Text(t) => {
                    u32_(&mut p, 2);
                    text(&mut p, Some(name));
                    text(&mut p, Some(t));
                }
                Attr::Ref(r) => {
                    u32_(&mut p, 3);
                    text(&mut p, Some(name));
                    u32_(&mut p, *r);
                }
            }
        }
        p.push(3);
        self.add(b"ATTR", p)
    }

    /// A source clip playing `track` of the mob `id` from `start` for `length` edit units.
    pub fn source_clip(&mut self, common: &Common<'_>, length: i32, id: [u8; 32], track: u16, start: i32) -> u32 {
        let mut p = component(common);
        p.extend_from_slice(&[2, 1]);
        p.extend_from_slice(&length.to_le_bytes());
        p.extend_from_slice(&[2, 3]);
        p.extend_from_slice(&[0; 8]);
        p.extend_from_slice(&track.to_le_bytes());
        p.extend_from_slice(&start.to_le_bytes());
        p.extend_from_slice(&[1, 1]);
        identity(&mut p, id);
        p.push(3);
        self.add(b"SCLP", p)
    }

    /// A sequence of the given components.
    pub fn sequence(&mut self, common: &Common<'_>, components: &[u32]) -> u32 {
        let mut p = component(common);
        p.extend_from_slice(&[2, 3]);
        u32_(&mut p, components.len() as u32);
        for c in components {
            u32_(&mut p, *c);
        }
        p.push(3);
        self.add(b"SEQU", p)
    }

    /// Filler of `length` edit units.
    pub fn filler(&mut self, common: &Common<'_>, length: i32) -> u32 {
        let mut p = component(common);
        p.extend_from_slice(&[2, 1]);
        p.extend_from_slice(&length.to_le_bytes());
        p.extend_from_slice(&[2, 1, 3]);
        self.add(b"FILL", p)
    }

    /// A mob (`kind` 1 composition, 2 master, 3 source) with a full identity.
    pub fn mob(&mut self, common: &Common<'_>, length: i32, tracks: &[Track], kind: u8, usage: u32, id: [u8; 32]) -> u32 {
        let mut p = component(common);
        p.extend_from_slice(&[2, 8, 0]);
        p.extend_from_slice(&length.to_le_bytes());
        u32_(&mut p, 0);
        u32_(&mut p, tracks.len() as u32);
        for t in tracks {
            p.extend_from_slice(&5u16.to_le_bytes());
            p.extend_from_slice(&t.number.to_le_bytes());
            u32_(&mut p, t.component);
        }
        p.extend_from_slice(&[2, 2]);
        p.extend_from_slice(&[0; 8]);
        u32_(&mut p, 0);
        p.push(kind);
        u32_(&mut p, usage);
        u32_(&mut p, 0);
        p.extend_from_slice(&[1, 2]);
        identity(&mut p, id);
        p.push(3);
        self.add(b"CMPO", p)
    }
}

/// An attribute value.
pub enum Attr<'a> {
    Int(i32),
    Text(&'a str),
    Ref(u32),
}

/// A distinct full identity for each `n`.
pub fn id(n: u8) -> [u8; 32] {
    let mut id = [0; 32];
    id[..12].copy_from_slice(&[6, 10, 43, 52, 1, 1, 1, 1, 1, 1, 15, 0]);
    id[12] = 0x13;
    id[16..24].copy_from_slice(&[n, 0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0x70]);
    id[24..].copy_from_slice(&[n; 8]);
    id
}

/// The identity as the import writes it under `ext`: lowercase hex.
pub fn hex(id: [u8; 32]) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

fn component(c: &Common<'_>) -> Vec<u8> {
    let mut p = vec![2, 3];
    u32_(&mut p, 0);
    u32_(&mut p, 0);
    p.extend_from_slice(&c.kind.to_le_bytes());
    p.extend_from_slice(&c.rate.0.to_le_bytes());
    p.extend_from_slice(&c.rate.1.to_le_bytes());
    text(&mut p, c.name);
    text(&mut p, None);
    u32_(&mut p, c.attributes);
    u32_(&mut p, 0);
    u32_(&mut p, 0);
    p
}

/// A full identity, little-endian, as the reader expects it.
fn identity(p: &mut Vec<u8>, id: [u8; 32]) {
    p.push(0x41);
    u32_(p, 12);
    p.extend_from_slice(&id[..12]);
    for b in &id[12..16] {
        p.extend_from_slice(&[0x44, *b]);
    }
    for (marker, range) in [(0x48, 16..20), (0x46, 20..22), (0x46, 22..24)] {
        p.push(marker);
        p.extend(id[range].iter().rev());
    }
    p.push(0x41);
    u32_(p, 8);
    p.extend_from_slice(&id[24..]);
}

fn u32_(p: &mut Vec<u8>, n: u32) {
    p.extend_from_slice(&n.to_le_bytes());
}

fn tag(p: &mut Vec<u8>, mut class: [u8; 4]) {
    class.reverse();
    p.extend_from_slice(&class);
}

fn text(p: &mut Vec<u8>, value: Option<&str>) {
    match value {
        Some(v) => {
            p.extend_from_slice(&(v.len() as u16).to_le_bytes());
            p.extend_from_slice(v.as_bytes());
        }
        None => p.extend_from_slice(&u16::MAX.to_le_bytes()),
    }
}
