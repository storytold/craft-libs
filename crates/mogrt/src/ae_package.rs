//! Package-level AE data. No layer projection or expression evaluation.
use crate::{Options, Project, ReadError, ReadReport};
use craft_aep::Node;
use std::sync::Arc;

pub struct AeMogrtPackage {
    /// Includes typed controls, embedding-checked fonts and reader diagnostics.
    pub report: ReadReport,
    pub project_bytes: Arc<[u8]>,
    /// Collection-relative names are identifiers only, never filesystem paths.
    pub footage: Vec<(String, Vec<u8>)>,
    pub bindings: Vec<AeBinding>,
}

#[derive(Debug, PartialEq)]
pub struct AeBinding {
    pub panel_comp: u32,
    pub control_id: String,
    pub client_type: u32,
    pub target_comp: u32,
    pub target_layer: u32,
    pub path: Vec<(String, u32)>,
}

fn field<'a>(node: Node<'a, '_>, tag: &[u8; 4]) -> Result<&'a [u8], ReadError> {
    let mut fields = node.children().filter(|n| n.is(tag));
    let bytes = fields.next().and_then(|n| n.bytes()).ok_or(ReadError::InvalidDefinition)?;
    if fields.next().is_some() {
        return Err(ReadError::AmbiguousIdentity);
    }
    Ok(bytes)
}
fn number(node: Node<'_, '_>, tag: &[u8; 4]) -> Result<u32, ReadError> {
    Ok(u32::from_be_bytes(field(node, tag)?.try_into().map_err(|_| ReadError::InvalidDefinition)?))
}
fn path(bytes: &[u8]) -> Result<Vec<(String, u32)>, ReadError> {
    if bytes.len() > 16384 {
        return Err(ReadError::LimitExceeded);
    }
    let value = crate::json::parse(bytes)?;
    let map = value.as_object().filter(|m| !m.is_empty() && m.len() <= 128).ok_or(ReadError::InvalidDefinition)?;
    (0..map.len())
        .map(|i| {
            let p = &value[i.to_string()];
            let name = p["matchName"].as_str().filter(|s| !s.is_empty()).ok_or(ReadError::InvalidDefinition)?;
            let index = p["index"].as_u64().and_then(|n| u32::try_from(n).ok()).ok_or(ReadError::InvalidDefinition)?;
            Ok((name.to_owned(), index))
        })
        .collect()
}

fn bindings(bytes: &[u8]) -> Result<Vec<AeBinding>, ReadError> {
    let limits = craft_aep::Limits { max_depth: 48, max_chunks: 100_000 };
    let file = if craft_aep::is_aepx(bytes) { craft_aep::read_aepx_with_limits(bytes, limits) } else { craft_aep::parse_with_limits(bytes, limits) }
        .map_err(|_| ReadError::InvalidDefinition)?;
    let project = craft_aep::Project::new(&file).ok_or(ReadError::InvalidDefinition)?;
    let mut result = Vec::new();
    for item in project.all_items().into_iter().filter(|i| i.comp().is_some()) {
        let Some(mut panels) = [b"CIF3", b"CIF2", b"CIFO"]
            .into_iter()
            .map(|tag| item.chunk().children().filter(move |n| n.is_list(tag)).peekable())
            .find_map(|mut it| it.peek().is_some().then_some(it))
        else {
            continue;
        };
        let panel = panels.next().ok_or(ReadError::InvalidDefinition)?;
        if panels.next().is_some() {
            return Err(ReadError::AmbiguousIdentity);
        }
        let mut ids = std::collections::HashSet::new();
        for c in panel.children().filter(|n| n.is_list(b"CCtl")) {
            let props: Vec<_> = c.children().filter(|n| n.is_list(b"CPrp")).collect();
            if props.is_empty() {
                continue;
            }
            if number(c, b"CprC")? as usize != props.len() {
                return Err(ReadError::InvalidDefinition);
            }
            // The first string is the stable identifier. Later strings hold display metadata.
            let raw_id = c.child(b"Utf8").and_then(|n| n.bytes()).ok_or(ReadError::InvalidDefinition)?;
            let id = std::str::from_utf8(raw_id).map_err(|_| ReadError::InvalidDefinition)?;
            if id.is_empty() || id.len() > 1024 || !ids.insert(id) {
                return Err(ReadError::AmbiguousIdentity);
            }
            for p in props {
                if result.len() >= 4096 {
                    return Err(ReadError::LimitExceeded);
                }
                result.push(AeBinding {
                    panel_comp: item.id().ok_or(ReadError::InvalidDefinition)?,
                    control_id: id.to_owned(),
                    client_type: number(c, b"CTyp")?,
                    target_comp: number(p, b"CCId")?,
                    target_layer: number(p, b"CLId")?,
                    path: path(field(p, b"Utf8")?)?,
                });
            }
        }
    }
    Ok(result)
}
impl AeMogrtPackage {
    pub fn read(bytes: Arc<[u8]>, options: &Options) -> Result<Self, ReadError> {
        let crate::Inspected { mut report, definition, footage } = crate::inspect(bytes, options, true)?;
        let Some(Project::Aep { bytes, .. }) = &report.template.project else { return Err(ReadError::InvalidDefinition) };
        let project_bytes = bytes.clone();
        let bindings = bindings(bytes)?;
        let mut upgraded = Vec::new();
        for item in &mut report.template.items {
            let mut targets = bindings.iter().filter(|b| b.control_id == item.id && i64::from(b.client_type) == item.client_type);
            let Some(binding) = targets.next() else { continue };
            let raw = &definition["clientControls"][item.source_index as usize]["value"];
            if targets.next().is_none()
                && let Some(default) = crate::controls::layer_reference(&binding.path, raw)
            {
                item.role = crate::Role::Editable { default, font: None };
                upgraded.push(item.source_index);
            }
        }
        if !upgraded.is_empty() {
            report.unknown_controls.retain(|u| !u.source_index.is_some_and(|i| upgraded.contains(&i)));
            report.issues.retain(|i| !(i.code == crate::IssueCode::UnknownControl && i.item_index.is_some_and(|idx| upgraded.contains(&idx))));
            if report.omitted == 0 {
                report.partial = report.issues.iter().any(|i| !matches!(i.code, crate::IssueCode::ExternalFont | crate::IssueCode::EffectDependency));
            }
        }
        Ok(Self { report, project_bytes, footage, bindings })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn property_path_is_ordered_by_index() -> Result<(), ReadError> {
        let p = path(br#"{"1":{"matchName":"B","index":1},"0":{"matchName":"A","index":4294967295}}"#)?;
        assert_eq!(p, [("A".into(), u32::MAX), ("B".into(), 1)]);
        assert!(path(br#"{"1":{"matchName":"B","index":1}}"#).is_err());
        Ok(())
    }
}
