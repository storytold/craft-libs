# craft-stencilcraft-format

Reader and writer for the versioned `.stencilcraft` JSON file. The file is a v2 envelope: a
JSON header `{"stencilcraft":{"name":"stencilcraft","version":2}}` (`FORMAT_VERSION` 2) with
the document fields sharing the top-level object with the header. `FORMAT_VERSION` (2) is
the base version, written unless the content needs more; `NEWEST_FORMAT_VERSION` (4) is the
newest the crate reads. Readers accept versions 2 to 4 and reject every other version. A
writer picks a higher version only for content an older reader would lose
(`File::to_json_pretty_at`; `craft-stencilcraft-document` chooses), so an older build refuses
that file by its header instead of reading part of it. Version 3 holds turned images, strategy
settings and images in operations; version 4 holds line styles. `DocumentFields` owns field names,
flattening, required fields, defaults, and omission of default
canvas members. Its type parameters let consumers use their typed model fields directly;
`File::<DocumentFields<...>>::read_typed` and `to_json_pretty` handle the shared schema and
JSON conversion. StencilCraft's typed model and domain validation live in
`craft-stencilcraft-document`.

The crate does not open files or set a file-size policy. Callers perform bounded file I/O before
calling `File::read`.

```toml
craft-stencilcraft-format = { git = "https://github.com/storytold/craft-libs", rev = "<commit>" }
```

`File::read` parses JSON into the default JSON-valued schema. For typed models, use
`File::<DocumentFields<...>>::read_typed`; both readers validate the name and the supported
version range and ignore unknown top-level members. `File::new` and `to_json_pretty`
write the current header and flattened fields. Absent `next-shape-id` defaults to 1 and absent
`images` defaults to an empty list.

`cargo test -p craft-stencilcraft-format` covers round-trip wire shape, defaulted fields,
unknown members, wrong and missing headers, unsupported versions, malformed JSON, and missing
required fields.
