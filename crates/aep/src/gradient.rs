//! Stop availability for shape gradient fills. See aep-format.md section 3.9
//! (241, 332) for omitted color stops.
//! Unverified custom stop records never fall through to a default.

use crate::{PropGroup, PropNode};

const COLORS: &str = "ADBE Vector Grad Colors";

/// Classify the stop property of an `ADBE Vector Graphic - G-Fill` group.
/// The caller supplies the fill group, not the enclosing vector contents.
/// A missing selection is distinct from a damaged or opaque record.
pub fn gradient_status(group: PropGroup<'_, '_>) -> &'static str {
    let mut found = false;
    let mut pending = false;
    let mut closed = false;
    for (i, child) in group.chunk().children().enumerate() {
        if i >= 256 || closed || child.is_opaque_list() {
            return "gradient_malformed";
        }
        if child.is(b"tdmn") {
            if pending {
                return "gradient_malformed";
            }
            // A truncated match name could hide an authored override and
            // incorrectly select the default. See aep-format.md, property tree.
            let Some(raw) = child.bytes().filter(|data| data.len() == 40) else { return "gradient_malformed" };
            let name = crate::bytes::until_nul(raw);
            if name.is_empty() || !name.is_ascii() || raw[name.len()..].iter().any(|&v| v != 0) {
                return "gradient_malformed";
            }
            if name == COLORS.as_bytes() && std::mem::replace(&mut found, true) {
                return "gradient_duplicate";
            }
            closed = name == b"ADBE Group End";
            pending = !closed;
        } else if child.is(&crate::LIST) {
            if !pending {
                return "gradient_malformed";
            }
            pending = false;
        } else if pending {
            return "gradient_malformed";
        }
    }
    if pending || !closed {
        return "gradient_malformed";
    }
    if !found {
        return "gradient_default";
    }
    match group.get(COLORS) {
        Some(PropNode::Property(v)) if v.is_animated() || v.expression_enabled() == Some(true) => "gradient_driven",
        Some(PropNode::Other(node)) if node.is_list(b"GCst") => "gradient_stored",
        Some(_) => "gradient_unknown",
        None => "gradient_malformed",
    }
}

// Prism67 original SVG -> AE shape conversion, paired with Keyed67. The
// GCky count alone does not distinguish a static value from a single key.
use craft_xml::{El, Limits, Options};
type Read<T> = Result<T, &'static str>;
const SHAPE: &str = "gradient_schema";
const LIMIT: usize = 64;

/// Static, straight RGBA stops in source space. Unsupported records are
/// errors, including driven gradients and non-linear stop midpoints.
pub fn gradient_stops(group: PropGroup<'_, '_>) -> Result<Vec<(f64, [f32; 4])>, &'static str> {
    merged(read(group, false)?)
}
fn merged((color, alpha, positions): Channels) -> Read<Vec<(f64, [f32; 4])>> {
    let mut out = Vec::with_capacity(positions.len());
    for x in positions {
        let (lc, rc) = sample_sides(&color, x);
        let (la, ra) = sample_sides(&alpha, x);
        let left = [lc[0] as f32, lc[1] as f32, lc[2] as f32, la[0] as f32];
        let right = [rc[0] as f32, rc[1] as f32, rc[2] as f32, ra[0] as f32];
        out.push((x, left));
        if right != left {
            out.push((x, right));
        }
    }
    Ok(out)
}

/// Authored color and opacity stops, in that order, before interpolation.
/// Alpha67 independently varies the opacity stop offsets and values.
pub fn gradient_channels(group: PropGroup<'_, '_>) -> Result<(Vec<(f64, [f32; 4])>, Vec<(f64, f32)>), &'static str> {
    read(group, false).map(split_channels)
}

/// Preview only. Approximate asymmetric shape midpoints with the sampled
/// Mid69 overlay curve. Color and opacity retain independent coordinates.
/// Interpolated samples are unsuitable for binding editable stop indices.
pub fn gradient_preview_channels(group: PropGroup<'_, '_>) -> Result<(Vec<(f64, [f32; 4])>, Vec<(f64, f32)>), &'static str> {
    read(group, true).map(split_channels)
}

fn split_channels((color, alpha, _): Channels) -> (Vec<(f64, [f32; 4])>, Vec<(f64, f32)>) {
    (color.into_iter().map(|(x, c)| (x, c.map(|v| v as f32))).collect(), alpha.into_iter().map(|(x, [v])| (x, v as f32)).collect())
}

type Channels = (Vec<(f64, [f64; 4])>, Vec<(f64, [f64; 1])>, Vec<f64>);
fn read(group: PropGroup<'_, '_>, sample_midpoints: bool) -> Read<Channels> {
    let status = gradient_status(group);
    if status != "gradient_stored" {
        return Err(status);
    }
    let Some(PropNode::Other(node)) = group.get(COLORS) else { return Err(SHAPE) };
    record(node, sample_midpoints)
}

/// Linear gradient records used by an enabled Gradient Overlay layer
/// style. Accept only the static schema verified for shape paint.
pub fn style_gradient_stops(group: PropGroup<'_, '_>) -> Result<Vec<(f64, [f32; 4])>, &'static str> {
    if group.flags() != Some(1) {
        return Err("style_ramp_off");
    }
    let mut entries = group.entries().into_iter().filter(|e| e.match_name == "gradientFill/gradient");
    let Some(PropNode::Other(node)) = entries.next().map(|e| e.node) else { return Err(SHAPE) };
    if entries.next().is_some() || !node.is_list(b"GCst") {
        return Err(SHAPE);
    }
    merged(record(node, true)?)
}
/// Static GCst channels, including sampled noncentral midpoints. The caller
/// identifies the parent property (shape paint or layer style).
pub fn gcst_channels(node: crate::Node<'_, '_>) -> Result<(Vec<(f64, [f32; 4])>, Vec<(f64, f32)>), &'static str> {
    if !node.is_list(b"GCst") {
        return Err(SHAPE);
    }
    record(node, true).map(split_channels)
}

fn record(node: crate::Node<'_, '_>, style: bool) -> Read<Channels> {
    let mut chunks = node.children();
    let prop = chunks.next().and_then(crate::Property::from_chunk).ok_or(SHAPE)?;
    let header = prop.header().filter(|v| v.len() == 124).ok_or(SHAPE)?;
    if prop.is_animated() || header[68] != 0 || header[120] != 0 || prop.chunk().child(b"Utf8").is_some() {
        return Err("gradient_driven");
    }
    let mut fields = prop.chunk().children();
    for id in [b"tdsb", b"tdsn", b"tdb4", b"cdat"] {
        if !fields.next().is_some_and(|c| c.is(id)) {
            return Err(SHAPE);
        }
    }
    if fields.next().is_some()
        || prop.dims() != Some(1)
        || prop.flags() != Some(1)
        || prop.chunk().child(b"cdat").and_then(|c| c.bytes()) != Some(&[0, 0, 0, 0])
    {
        return Err(SHAPE);
    }
    let record = chunks.next().filter(|v| v.is_list(b"GCky")).ok_or(SHAPE)?;
    let mut data = record.children();
    let xml = data.next().filter(|n| n.is(b"Utf8")).and_then(|n| n.bytes()).ok_or(SHAPE)?;
    if chunks.next().is_some() || data.next().is_some() {
        return Err("gradient_duplicate");
    }
    if style { decode_style(xml, true) } else { decode(xml) }
}

fn children<'a>(el: &'a El, tag: &str) -> Read<Vec<&'a El>> {
    if el.name != tag || !el.attrs.is_empty() {
        return Err(SHAPE);
    }
    el.children
        .iter()
        .map(|n| match n {
            craft_xml::Node::El(v) => Ok(v),
            _ => Err(SHAPE),
        })
        .collect()
}

fn leaf<'a>(el: &'a El, tag: &str) -> Read<&'a str> {
    let [craft_xml::Node::Text(text)] = el.children.as_slice() else { return Err(SHAPE) };
    if el.name != tag || (!el.attrs.is_empty() && tag != "int") {
        return Err(SHAPE);
    }
    Ok(text)
}

fn pair<'a>(el: &'a El, name: &str) -> Read<&'a El> {
    let entries = children(el, "prop.pair")?;
    let [key, value] = entries.as_slice() else { return Err(SHAPE) };
    if leaf(key, "key")? != name {
        return Err(SHAPE);
    }
    Ok(value)
}

fn ramp<const N: usize>(el: &El, key: &str, style: bool) -> Read<Vec<(f64, [f64; N])>> {
    let lists = children(el, "prop.list")?;
    let [list, size] = lists.as_slice() else { return Err(SHAPE) };
    let size = pair(size, "Stops Size")?;
    if size.attrs.len() != 2 || size.attr("type") != Some("unsigned") || size.attr("size") != Some("32") {
        return Err(SHAPE);
    }
    let count = leaf(size, "int")?.parse::<usize>().map_err(|_| SHAPE)?;
    let entries = children(pair(list, "Stops List")?, "prop.list")?;
    if !(2..=LIMIT).contains(&count) || entries.len() != count {
        return Err("gradient_count");
    }
    let mut stops: Vec<(f64, [f64; N])> = Vec::with_capacity(count);
    let mut midpoint: f64 = 0.5;
    let mut last = -1.;
    for (index, stop) in entries.iter().enumerate() {
        let props = children(pair(stop, &format!("Stop-{index}"))?, "prop.list")?;
        let [prop] = props.as_slice() else { return Err(SHAPE) };
        let array = children(pair(prop, key)?, "array")?;
        let [kind, values @ ..] = array.as_slice() else { return Err(SHAPE) };
        let types = children(kind, "array.type")?;
        if types.len() != 1 || !children(types[0], "float")?.is_empty() || values.len() != N + 2 {
            return Err(SHAPE);
        }
        let nums = values
            .iter()
            .map(|v| leaf(v, "float")?.parse::<f64>().ok().filter(|x| (0.0..=1.).contains(x)).ok_or("gradient_range"))
            .collect::<Read<Vec<_>>>()?;
        if if style { nums[0] < last } else { nums[0] <= last } {
            return Err("gradient_order");
        }
        if nums[1] != 0.5 && (!style || !(0.01..=0.99).contains(&nums[1])) {
            return Err("gradient_midpoint");
        }
        let end: [f64; N] = nums[2..].try_into().map_err(|_| SHAPE)?;
        // Mid69: at 10%, 20%, 40% the new color contributes
        // 71, 128 and 203 out of 255. Approximate with bounded segments.
        if midpoint != 0.5
            && let Some(&(_, start)) = stops.last()
        {
            let power = 0.5f64.ln() / midpoint.max(1. - midpoint).ln();
            for j in 1..16 {
                let t = j as f64 / 16.;
                let k = if midpoint < 0.5 { 1. - (1. - t).powf(power) } else { t.powf(power) };
                stops.push((last + (nums[0] - last) * t, std::array::from_fn(|i| start[i] + (end[i] - start[i]) * k)));
            }
        }
        midpoint = nums[1];
        last = nums[0];
        stops.push((last, end));
    }
    Ok(stops)
}

fn sample_sides<const N: usize>(stops: &[(f64, [f64; N])], x: f64) -> ([f64; N], [f64; N]) {
    let lo = stops.partition_point(|s| s.0 < x);
    let hi = stops.partition_point(|s| s.0 <= x);
    if lo < hi {
        return (stops[lo].1, stops[hi - 1].1);
    }
    let value = if lo == 0 || lo == stops.len() {
        stops[lo.min(stops.len() - 1)].1
    } else {
        let (l, a) = stops[lo - 1];
        let (r, b) = stops[lo];
        std::array::from_fn(|k| a[k] + (b[k] - a[k]) * ((x - l) / (r - l)))
    };
    (value, value)
}

fn decode(xml: &[u8]) -> Read<Channels> {
    decode_style(xml, false)
}
fn decode_style(xml: &[u8], style: bool) -> Read<Channels> {
    let options = Options {
        doctype: craft_xml::Doctype::Reject,
        drop_blank_text: true,
        limits: Limits { max_input: 65536, max_depth: 20, max_nodes: 8192, max_elements: 4096, max_attrs: 2, max_attrs_total: 5 },
        ..Default::default()
    }
    .strict();
    let root = options.parse(xml).map_err(|_| "gradient_xml")?;
    if root.name != "prop.map" || root.attrs.len() != 1 || root.attr("version") != Some("4") {
        return Err(SHAPE);
    }
    let [craft_xml::Node::El(list)] = root.children.as_slice() else { return Err(SHAPE) };
    let main = children(list, "prop.list")?;
    let [data, version] = main.as_slice() else { return Err(SHAPE) };
    if leaf(pair(version, "Gradient Colors")?, "string")? != "1.0" {
        return Err(SHAPE);
    }
    let parts = children(pair(data, "Gradient Color Data")?, "prop.list")?;
    let [alpha, color] = parts.as_slice() else { return Err(SHAPE) };
    let alpha = ramp::<1>(pair(alpha, "Alpha Stops")?, "Stops Alpha", style)?;
    let color = ramp::<4>(pair(color, "Color Stops")?, "Stops Color", style)?;
    if color.iter().any(|(_, v)| v[3] != 1.) {
        return Err("gradient_color_alpha");
    }
    let mut positions: Vec<_> = alpha.iter().map(|v| v.0).chain(color.iter().map(|v| v.0)).collect();
    positions.sort_by(f64::total_cmp);
    positions.dedup();
    if (!style && positions.len() > LIMIT) || positions.len() > LIMIT * 32 {
        return Err("gradient_count");
    }
    Ok((color, alpha, positions))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Chunk;

    fn name(s: &str) -> Chunk<'static> {
        let mut bytes = s.as_bytes().to_vec();
        bytes.resize(40, 0);
        Chunk::data(*b"tdmn", bytes)
    }

    fn end() -> Chunk<'static> {
        name("ADBE Group End")
    }

    fn status(children: Vec<Chunk<'static>>) -> Option<&'static str> {
        let chunk = Chunk::list(*b"tdgp", children);
        PropGroup::from_chunk(&chunk).map(gradient_status)
    }

    #[test]
    fn omitted_record_requires_a_closed_group() {
        let start = name("ADBE Vector Grad Start Pt");
        let point = Chunk::list(*b"tdbs", vec![]);
        assert_eq!(status(vec![start, point, end()]), Some("gradient_default"));
        assert_eq!(status(vec![]), Some("gradient_malformed"));
        assert_eq!(status(vec![name(COLORS), end()]), Some("gradient_malformed"));
        assert_eq!(status(vec![end(), name(COLORS)]), Some("gradient_malformed"));
    }

    #[test]
    fn damaged_match_names_cannot_hide_a_color_record() {
        let truncated = Chunk::data(*b"tdmn", b"ADBE Vector Grad Colo".to_vec());
        let damaged = name("ADBE Vector Grad Colo\0s");
        for bad in [truncated, damaged] {
            assert_eq!(status(vec![bad, Chunk::list(*b"GCst", vec![]), end()]), Some("gradient_malformed"));
        }
        let data = || Chunk::data(*b"tdsb", vec![0; 4]);
        assert_eq!(status(vec![data(), end()]), Some("gradient_default"));
        assert_eq!(status(vec![end(), data()]), Some("gradient_malformed"));
        assert_eq!(status(vec![name(COLORS), data(), Chunk::list(*b"GCst", vec![]), end()]), Some("gradient_malformed"));
    }

    #[test]
    fn unverified_records_never_become_defaults() {
        let record = || Chunk::list(*b"GCst", vec![]);
        let keyed = Chunk::list(*b"tdbs", vec![Chunk::list(*b"list", vec![])]);
        assert_eq!(status(vec![name(COLORS), keyed, end()]), Some("gradient_driven"));
        assert_eq!(status(vec![name(COLORS), record(), end()]), Some("gradient_stored"));
        assert_eq!(status(vec![name(COLORS), Chunk::list(*b"????", vec![]), end()]), Some("gradient_unknown"));
        assert_eq!(status(vec![name(COLORS), record(), name(COLORS), record(), end()]), Some("gradient_duplicate"));
    }

    fn xml_with(alpha: &[&[f64]], color: &[&[f64]]) -> String {
        fn kv(key: &str, value: &str) -> String {
            format!("<prop.pair><key>{key}</key>{value}</prop.pair>")
        }
        fn stops(kind: &str, data: &[&[f64]]) -> String {
            let mut rows = String::new();
            for (i, row) in data.iter().enumerate() {
                let nums: String = row.iter().map(|v| format!("<float>{v}</float>")).collect();
                let arr = format!("<array><array.type><float/></array.type>{nums}</array>");
                let prop = kv(&format!("Stops {kind}"), &arr);
                rows += &kv(&format!("Stop-{i}"), &format!("<prop.list>{prop}</prop.list>"));
            }
            let body = kv("Stops List", &format!("<prop.list>{rows}</prop.list>"));
            let count = kv("Stops Size", &format!("<int type='unsigned' size='32'>{}</int>", data.len()));
            kv(&format!("{kind} Stops"), &format!("<prop.list>{body}{count}</prop.list>"))
        }
        let a = stops("Alpha", alpha);
        let c = stops("Color", color);
        let data = kv("Gradient Color Data", &format!("<prop.list>{a}{c}</prop.list>"));
        let version = kv("Gradient Colors", "<string>1.0</string>");
        format!("<prop.map version='4'><prop.list>{data}{version}</prop.list></prop.map>")
    }

    fn xml() -> String {
        xml_with(&[&[0., 0.5, 1.], &[0.25, 0.5, 0.75], &[1., 0.5, 0.]], &[&[0., 0.5, 1., 0., 0., 1.], &[1., 0.5, 0., 0., 1., 1.]])
    }

    fn gcst(animated: bool, body: String) -> Chunk<'static> {
        let mut header = vec![0; 124];
        header[3] = 1;
        let last = if animated { Chunk::list(*b"list", vec![]) } else { Chunk::data(*b"cdat", vec![0; 4]) };
        let prop = Chunk::list(
            *b"tdbs",
            vec![Chunk::data(*b"tdsb", 1u32.to_be_bytes().to_vec()), Chunk::data(*b"tdsn", vec![]), Chunk::data(*b"tdb4", header), last],
        );
        let key = Chunk::list(*b"GCky", vec![Chunk::data(*b"Utf8", body.into_bytes())]);
        Chunk::list(*b"GCst", vec![prop, key])
    }

    fn group(animated: bool) -> Chunk<'static> {
        group_with_xml(animated, xml())
    }
    fn group_with_xml(animated: bool, body: String) -> Chunk<'static> {
        Chunk::list(*b"tdgp", vec![name(COLORS), gcst(animated, body), end()])
    }
    fn style_group_with_xml(body: String) -> Chunk<'static> {
        Chunk::list(*b"tdgp", vec![Chunk::data(*b"tdsb", 1u32.to_be_bytes().to_vec()), name("gradientFill/gradient"), gcst(false, body), end()])
    }

    #[test]
    fn independent_alpha_and_single_key_rejection() -> Read<()> {
        let chunk = group(false);
        let props = PropGroup::from_chunk(&chunk).ok_or(SHAPE)?;
        let (color, alpha) = gradient_channels(props)?;
        let Some(PropNode::Other(node)) = props.get(COLORS) else { return Err(SHAPE) };
        let (actual_colors, actual_alpha) = gcst_channels(node)?;
        assert_eq!(actual_colors, color);
        assert_eq!(actual_alpha, alpha);
        assert_eq!(color.len(), 2);
        assert_eq!(alpha.len(), 3);
        let stops = gradient_stops(props)?;
        assert_eq!(stops.len(), 3);
        assert_eq!(stops[1], (0.25, [0.75, 0., 0.25, 0.75]));
        let keyed = group(true);
        assert_eq!(gradient_stops(PropGroup::from_chunk(&keyed).ok_or(SHAPE)?), Err("gradient_driven"));
        Ok(())
    }

    #[test]
    fn shape_midpoint_samples_are_preview_only() -> Read<()> {
        let body = xml().replace("0.5", "0.2");
        let chunk = group_with_xml(false, body.clone());
        let props = PropGroup::from_chunk(&chunk).ok_or(SHAPE)?;
        assert_eq!(gradient_channels(props), Err("gradient_midpoint"));
        assert_eq!(gradient_stops(props), Err("gradient_midpoint"));
        let (colors, alpha) = gradient_preview_channels(props)?;
        assert_eq!(colors.len(), 17);
        assert_eq!(alpha.len(), 33);
        assert_eq!(alpha[16], (0.25, 0.75));
        assert_eq!(colors[8].0, 0.5);
        assert!(colors[8].1[2] > 0.8 && colors[8].1[2] < 0.9);
        let keyed = group_with_xml(true, body);
        assert_eq!(gradient_preview_channels(PropGroup::from_chunk(&keyed).ok_or(SHAPE)?), Err("gradient_driven"));
        let invalid = group_with_xml(false, xml().replace("0.5", "0"));
        assert_eq!(gradient_preview_channels(PropGroup::from_chunk(&invalid).ok_or(SHAPE)?), Err("gradient_midpoint"));
        Ok(())
    }

    #[test]
    fn asymmetric_style_midpoint() -> Read<()> {
        let data = xml().replace("0.5", "0.2");
        let (colors, _, _) = decode_style(data.as_bytes(), true)?;
        for (x, want) in [(0.1, 71.), (0.2, 128.), (0.4, 203.)] {
            assert!((sample_sides(&colors, x).0[2] * 255. - want).abs() < 2.);
        }
        assert!(decode_style(xml().replace("0.5", "0").as_bytes(), true).is_err());
        Ok(())
    }

    #[test]
    fn style_gradient_stops_preserves_color_and_alpha_discontinuities() -> Read<()> {
        let hard_color = xml_with(
            &[&[0., 0.5, 1.], &[1., 0.5, 1.]],
            &[&[0., 0.5, 1., 0., 0., 1.], &[0.5, 0.5, 1., 0., 0., 1.], &[0.5, 0.5, 0., 0., 1., 1.], &[1., 0.5, 0., 0., 1., 1.]],
        );
        let style_chunk = style_group_with_xml(hard_color.clone());
        let style_props = PropGroup::from_chunk(&style_chunk).ok_or(SHAPE)?;
        assert_eq!(
            style_gradient_stops(style_props)?,
            vec![(0.0, [1., 0., 0., 1.]), (0.5, [1., 0., 0., 1.]), (0.5, [0., 0., 1., 1.]), (1.0, [0., 0., 1., 1.])]
        );
        // Separate-channel decoding retains the raw channel stops unchanged.
        let shape_chunk = group_with_xml(false, hard_color.clone());
        let shape_props = PropGroup::from_chunk(&shape_chunk).ok_or(SHAPE)?;
        assert_eq!(gradient_stops(shape_props), Err("gradient_order"));
        let Some(PropNode::Other(node)) = shape_props.get(COLORS) else { return Err(SHAPE) };
        let (colors, alphas) = gcst_channels(node)?;
        assert_eq!(colors, vec![(0.0, [1., 0., 0., 1.]), (0.5, [1., 0., 0., 1.]), (0.5, [0., 0., 1., 1.]), (1.0, [0., 0., 1., 1.])]);
        assert_eq!(alphas, vec![(0.0, 1.), (1.0, 1.)]);

        let hard_alpha =
            xml_with(&[&[0., 0.5, 1.], &[0.5, 0.5, 1.], &[0.5, 0.5, 0.], &[1., 0.5, 0.]], &[&[0., 0.5, 1., 0., 0., 1.], &[1., 0.5, 0., 0., 1., 1.]]);
        let alpha_chunk = style_group_with_xml(hard_alpha);
        assert_eq!(
            style_gradient_stops(PropGroup::from_chunk(&alpha_chunk).ok_or(SHAPE)?)?,
            vec![(0.0, [1., 0., 0., 1.]), (0.5, [0.5, 0., 0.5, 1.]), (0.5, [0.5, 0., 0.5, 0.]), (1.0, [0., 0., 1., 0.])]
        );

        let combined = xml_with(
            &[&[0., 0.5, 1.], &[0.5, 0.5, 1.], &[0.5, 0.5, 0.25], &[1., 0.5, 0.25]],
            &[
                &[0., 0.5, 1., 0., 0., 1.],
                &[0., 0.5, 0., 1., 0., 1.],
                &[0.5, 0.2, 0., 1., 0., 1.],
                &[0.5, 0.5, 0., 0., 1., 1.],
                &[1., 0.5, 0., 0., 1., 1.],
            ],
        );
        let combined_chunk = style_group_with_xml(combined);
        assert_eq!(
            style_gradient_stops(PropGroup::from_chunk(&combined_chunk).ok_or(SHAPE)?)?,
            vec![(0.0, [1., 0., 0., 1.]), (0.0, [0., 1., 0., 1.]), (0.5, [0., 1., 0., 1.]), (0.5, [0., 0., 1., 0.25]), (1.0, [0., 0., 1., 0.25]),]
        );
        Ok(())
    }

    #[test]
    fn rejects_unverified_gradient_data() {
        let text = xml();
        for broken in [
            text.replace("0.5", "0.2"),
            text.replace("0.75", "NaN"),
            text.replace("0.25", "0"),
            text.replace("Stop-1", "Stop-0"),
            text.replace("Stops Color", "Stops Alpha"),
            format!("<!DOCTYPE x>{text}"),
            text.repeat(2),
        ] {
            assert!(decode(broken.as_bytes()).is_err());
        }
    }
}
