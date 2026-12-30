#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

//! In-memory inspection of motion graphics template (`.mogrt`) packages.
//!
//! Project, thumbnail and preview bytes are untrusted. Decoders need their own budgets.
//! Successful inspection does not establish that a consumer can render the template.

mod ae_package;
pub use ae_package::*;
mod archive;
mod controls;
mod definition;
mod fonts;
mod json;
mod model;

pub use archive::ae_collection;
pub use controls::UnknownControl;
pub use model::*;
use std::sync::Arc;

/// Read a package without resolving paths, loading fonts or executing embedded data.
/// Caller budgets can only tighten the default ceilings. Keep the report of losses
/// with the template, including when the diagnostic list was truncated.
struct Inspected {
    report: ReadReport,
    definition: serde_json::Value,
    footage: Vec<(String, Vec<u8>)>,
}

pub fn read(package: Arc<[u8]>, options: &Options) -> Result<ReadReport, ReadError> {
    inspect(package, options, false).map(|r| r.report)
}

fn inspect(package: Arc<[u8]>, options: &Options, collect_footage: bool) -> Result<Inspected, ReadError> {
    let mut context = Context {
        limits: options.limits.constrained_by(&Limits::default()),
        issues: Vec::new(),
        unknown_controls: Vec::new(),
        partial: false,
        omitted: 0,
    };
    let mut parts = archive::inspect(&package, collect_footage, &mut context)?;
    let footage = std::mem::take(&mut parts.footage);
    let json = json::parse(&parts.definition)?;
    let template = definition::decode(&json, package, parts, options.locale.as_deref(), &mut context)?;
    Ok(Inspected {
        report: ReadReport {
            template,
            issues: context.issues,
            unknown_controls: context.unknown_controls,
            omitted: context.omitted,
            partial: context.partial,
        },
        definition: json,
        footage,
    })
}

struct Context {
    limits: Limits,
    issues: Vec<Issue>,
    unknown_controls: Vec<UnknownControl>,
    omitted: u32,
    partial: bool,
}

impl Context {
    // Only static, known field names. Do not echo unknown keys, paths or values.
    fn issue(&mut self, code: IssueCode, item_index: Option<u32>, field: &'static str) {
        self.partial |= !matches!(code, IssueCode::ExternalFont | IssueCode::EffectDependency);
        if self.issues.len() < self.limits.diagnostics as usize {
            self.issues.push(Issue { code, item_index, field: Some(field.to_owned()) });
        } else {
            self.omitted = self.omitted.saturating_add(1);
        }
    }

    fn fields(&mut self, object: &serde_json::Value, known: &str, item: Option<u32>, location: &'static str) {
        if let Some(map) = object.as_object() {
            for name in map.keys() {
                if !known.split_ascii_whitespace().any(|key| name == key) {
                    self.issue(IssueCode::UnknownField, item, location);
                }
            }
        }
    }
}
