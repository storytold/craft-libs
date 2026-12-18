/// An ASC Colour Decision List correction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cdl {
    pub slope: [f64; 3],
    pub offset: [f64; 3],
    pub power: [f64; 3],
    pub sat: f64,
}

impl Default for Cdl {
    fn default() -> Self {
        Cdl { slope: [1.0; 3], offset: [0.0; 3], power: [1.0; 3], sat: 1.0 }
    }
}

const LUMA: [f64; 3] = [0.2126, 0.7152, 0.0722];

impl Cdl {
    /// Forward CDL. `clamp` = the v1.2 style (results clamped to 0..1 after SOP and saturation).
    pub fn apply(&self, c: [f64; 3], clamp: bool) -> [f64; 3] {
        let mut o = [0.0; 3];
        for i in 0..3 {
            let v = c[i] * self.slope[i] + self.offset[i];
            o[i] = if clamp {
                v.clamp(0.0, 1.0).powf(self.power[i])
            } else if v >= 0.0 {
                v.powf(self.power[i])
            } else {
                v
            };
        }
        let l = o[0] * LUMA[0] + o[1] * LUMA[1] + o[2] * LUMA[2];
        let o = o.map(|v| l + self.sat * (v - l));
        if clamp { o.map(|v| v.clamp(0.0, 1.0)) } else { o }
    }
    /// Exact inverse of [`Cdl::apply`] (inside the clamped range).
    /// A zero slope or saturation loses information, so pass the input through.
    pub fn invert(&self, c: [f64; 3], clamp: bool) -> [f64; 3] {
        if self.sat == 0.0 || self.slope.contains(&0.0) {
            return c;
        }
        let c = if clamp { c.map(|v| v.clamp(0.0, 1.0)) } else { c };
        let l = c[0] * LUMA[0] + c[1] * LUMA[1] + c[2] * LUMA[2];
        let o = c.map(|v| l + (v - l) / self.sat);
        let mut r = [0.0; 3];
        for i in 0..3 {
            let v = if clamp { o[i].clamp(0.0, 1.0) } else { o[i] };
            let pw = if self.power[i] > 0.0 { self.power[i] } else { 1e-9 };
            let u = if v >= 0.0 { v.powf(1.0 / pw) } else { v };
            r[i] = (u - self.offset[i]) / self.slope[i];
        }
        if clamp { r.map(|v| v.clamp(0.0, 1.0)) } else { r }
    }
}

// A '>' in a quoted attribute belongs to its value.
fn open_end(after: &str) -> Option<(&str, &str)> {
    let mut quote = None;
    for (i, ch) in after.char_indices() {
        match quote {
            Some(q) if q == ch => quote = None,
            None if matches!(ch, '"' | '\'') => quote = Some(ch),
            None if ch == '>' => return Some((&after[..i], &after[i + 1..])),
            _ => {}
        }
    }
    None
}

fn close_tag<'a>(body: &'a str, name: &str) -> Option<(&'a str, &'a str)> {
    for (i, _) in body.match_indices(&format!("</{name}")) {
        if let Some(tail) = body[i + 2 + name.len()..].trim_start().strip_prefix('>') {
            return Some((&body[..i], tail));
        }
    }
    None
}

fn tag(xml: &str, name: &str) -> Option<String> {
    let prefix = format!("<{name}");
    let after = xml
        .match_indices(&prefix)
        .map(|(i, _)| &xml[i + prefix.len()..])
        .find(|s| s.starts_with(['>', '/']) || s.starts_with(char::is_whitespace))?;
    let (attrs, body) = open_end(after)?;
    if attrs.trim_end().ends_with('/') {
        return None;
    }
    Some(decode_text(close_tag(body, name)?.0))
}

fn nums3(s: String) -> Option<[f64; 3]> {
    let mut nums = s.split_whitespace().map(str::parse);
    Some([nums.next()?.ok()?, nums.next()?.ok()?, nums.next()?.ok()?])
}

fn parse_cc(block: &str) -> Cdl {
    let mut c = Cdl::default();
    if let Some(s) = tag(block, "Slope").and_then(nums3) {
        c.slope = s;
    }
    if let Some(s) = tag(block, "Offset").and_then(nums3) {
        c.offset = s;
    }
    if let Some(s) = tag(block, "Power").and_then(nums3) {
        c.power = s;
    }
    if let Some(s) = tag(block, "Saturation").and_then(|t| t.trim().parse().ok()) {
        c.sat = s;
    }
    c
}

// Decode once: an escaped ampersand must not start a second reference.
fn decode_text(value: &str) -> String {
    let mut parts = value.split('&');
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let decoded = part.split_once(';').and_then(|(name, rest)| {
            let ch = match name {
                "amp" => '&',
                "apos" => '\'',
                "quot" => '"',
                "gt" => '>',
                "lt" => '<',
                _ => {
                    let num = name.strip_prefix('#')?;
                    let code = match num.strip_prefix('x') {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => num.parse().ok()?,
                    };
                    char::from_u32(code)?
                }
            };
            Some((ch, rest))
        });
        let (ch, rest) = decoded.unwrap_or(('&', part));
        out.push(ch);
        out.push_str(rest);
    }
    out
}

fn correction_id(mut attrs: &str) -> Option<&str> {
    loop {
        attrs = attrs.trim_start();
        let end = attrs.find(|c: char| c.is_whitespace() || c == '=')?;
        let name = &attrs[..end];
        attrs = attrs[end..].trim_start().strip_prefix('=')?.trim_start();
        let quote = attrs.chars().next().filter(|q| matches!(q, '"' | '\''))?;
        let (value, tail) = attrs.strip_prefix(quote)?.split_once(quote)?;
        if name == "id" {
            return Some(value);
        }
        attrs = tail;
    }
}

// Skip the declaration and its optional internal subset without expanding entities.
fn after_doctype(mut rest: &str) -> Option<&str> {
    let mut subset = false;
    while let Some(c) = rest.chars().next() {
        rest = rest.strip_prefix(c)?;
        match c {
            '"' | '\'' => rest = rest.split_once(c)?.1,
            '<' if rest.starts_with("!--") => rest = rest.split_once("-->")?.1,
            '<' if rest.starts_with('?') => rest = rest.split_once("?>")?.1,
            '[' => subset = true,
            ']' => subset = false,
            '>' if !subset => return Some(rest),
            _ => {}
        }
    }
    None
}

/// Parse ASC CDL XML (`.cc`, `.ccc`, `.cdl`): every `<ColorCorrection>` with its `id`.
pub fn parse_cdl_xml(xml: &str) -> Vec<(String, Cdl)> {
    let mut out = vec![];
    let mut cleaned = String::new();
    let mut rest = xml;
    while let Some((before, tail)) = rest.split_once('<') {
        cleaned.push_str(before);
        if let Some(data) = tail.strip_prefix("![CDATA[") {
            // Keep text (including numeric values) without interpreting embedded markup.
            let (text, after) = data.split_once("]]>").unwrap_or((data, ""));
            cleaned.push_str(&text.replace('&', "&amp;").replace('<', "&lt;"));
            rest = after;
        } else if let Some(declaration) = tail.strip_prefix("!DOCTYPE") {
            rest = after_doctype(declaration).unwrap_or_default();
        } else if let Some(comment) = tail.strip_prefix("!--") {
            rest = comment.split_once("-->").map_or("", |(_, after)| after);
        } else if let Some(instruction) = tail.strip_prefix('?') {
            rest = instruction.split_once("?>").map_or("", |(_, after)| after);
        } else {
            cleaned.push('<');
            rest = tail;
        }
    }
    cleaned.push_str(rest);
    let mut rest = cleaned.as_str();
    while let Some((_, after)) = rest.split_once("<ColorCorrection") {
        rest = after;
        if !after.starts_with(['>', '/']) && !after.starts_with(char::is_whitespace) {
            continue;
        }
        let Some((head, body)) = open_end(after) else { break };
        let id = decode_text(correction_id(head).unwrap_or_default());
        if head.trim_end().ends_with('/') {
            out.push((id, Cdl::default()));
            rest = body;
        } else {
            let (block, tail) = close_tag(body, "ColorCorrection").unwrap_or((body, ""));
            out.push((id, parse_cc(block)));
            rest = tail;
        }
    }
    out
}
