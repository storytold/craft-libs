# craft-dav

WebDAV multistatus documents (RFC 4918 §13): what a server answers a `PROPFIND`, or a CalDAV
(RFC 4791) or CardDAV (RFC 6352) `REPORT`, with. No I/O.

```rust
let root = craft_dav::parse_multistatus(body)?;
for response in craft_dav::responses(&root) {
    let href = craft_dav::href(response);
    for property in craft_dav::properties(response) {
        match property.name.as_str() {
            "d:getetag" => { /* property.text() */ }
            "c:calendar-data" | "card:address-data" => { /* the iCalendar or vCard text */ }
            _ => {}
        }
    }
}
```

Names carry fixed prefixes whatever the document used: `d:` (`DAV:`), `c:` (CalDAV), `card:`
(CardDAV), `cs:` (CalendarServer), `oc:` (ownCloud), `nc:` (Nextcloud). Other namespaces start
with `?:`. `properties` gives only what a `200` propstat returned.

## Long listings

`for_each_response` reads the same documents one `d:response` at a time: each goes to a closure
and leaves the tree, so a listing never becomes one tree. A Nextcloud `PROPFIND` of 100,000 files
is 49 MB of XML: read as a tree it takes 417 MB, streamed it peaks at about 7 KB beyond the
document. `max_nodes` then bounds what is inside each response instead of the listing; `max_bytes`
still bounds the document. `max_nodes` does not bound how many responses there are: 16 MiB holds 1.3 million
empty ones, so keep only what you need from each, or count them.

```rust
let mut limits = craft_dav::Limits::default();
limits.max_bytes = 64 * 1024 * 1024;
let mut entries = Vec::new();
let read = craft_dav::for_each_response(body, limits, |response| {
    entries.push(craft_dav::href(&response));
    Ok::<_, craft_dav::Error>(())
});
if read.is_err() {
    entries.clear();
}
```

Responses are handed out as they are read, so some may already be out when the document turns
out to be refused further on (malformed, past a limit, or not a multistatus). On an error, discard
what the closure kept.

## Hostile input

The reader is built on `craft-xml` and fails closed: a document type declaration, an entity that
is not predefined, a character XML cannot carry, text that is not UTF-8, malformed or unbalanced
markup, a second root, text outside the root, or a root other than `DAV:multistatus` makes the
whole document an error.

| Limit | Value |
|---|---|
| `MAX_BYTES` | 16 MiB |
| `MAX_NODES` | 100,000 |
| `MAX_DEPTH` | 32 |
| `MAX_ATTRS` per element / `MAX_ATTRS_TOTAL` | 64 / 200,000 |

These are the defaults. A server can answer with a longer listing: a Nextcloud `PROPFIND` of a
folder, with eight properties a file, is 22 nodes a file (38 if the server indents its reply), so
the default reads about 4,500 files. `parse_multistatus_with_limits` takes a larger `max_bytes` and
`max_nodes`. Depth and attributes stay fixed: a deeper tree could overflow the stack when it is
dropped, and more namespace declarations in scope make reading quadratic.

Such a tree takes about 190 bytes a node, so 1,000,000 nodes is about 45,000 files, 22 MB of XML
and 190 MB of tree; resident memory is about 15% more. A hostile document can take about 480
bytes a node plus its own length (see `Limits`).

```rust
let mut limits = craft_dav::Limits::default();
limits.max_nodes = 1_000_000;
limits.max_bytes = 32 * 1024 * 1024;
let root = craft_dav::parse_multistatus_with_limits(body, limits)?;
```

## What stays in the apps

Requests, credentials and HTTP; what a collection or resource means; reading the iCalendar and
vCard text (`craft-ical`, `craft-vcard`).

## Origin

MailCraft `crates/dav/src/xml.rs` at
[a44a450](https://github.com/UCS-Care-Group/mailcraft/commit/a44a45013d1c6396229c40ab60172d1882b368d5),
by Martin Ball and the MailCraft contributors (MIT OR Apache-2.0), and its tests, re-based from
`quick-xml` onto `craft-xml`.
