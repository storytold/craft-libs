# Thai Distributed without expanding Align

The model keeps the established five `Align` variants. For exact Thai Distributed paragraphs, use
`ParaProps::set_thai_distributed()` and `ParaProps::is_thai_distributed()`. Legacy consumers
continue to see `Align::Distribute`. The separate `thaiDistributed` JSON property is omitted
for other alignments; old JSON readers can ignore it and retain ordinary Distributed. Existing
JSON inputs need no migration. An explicit ordinary alignment overrides an inherited Thai mode.

Binary DOC and DOCX preserve the exact mode; the physical DOC alignment operand and the HTML,
ODF and RTF exporters use ordinary Justify when the destination has no Thai mode. DOCX list-label
alignment records the same distinction separately on `Level`; it is not inferred from language.

DesignCraft's existing DOCX importer can keep its exhaustive match unchanged: it maps the legacy
Distributed projection to left-justified text. WordCraft uses the distinction at its document
bridge (wordcraft#5695). Rust callers constructing `ParaProps` or `Level` should use
`..Default::default()` or mutate an existing value; a full struct literal must include the new
optional-by-default discriminator.
