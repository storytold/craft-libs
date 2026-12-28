use super::Source;
use craft_material_document::ValueType;

pub(super) struct Register {
    pub(super) kind: ValueType,
    pub(super) source: Source,
}
