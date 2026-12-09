# craft-naming

File-name templates: a template of `{…}` tokens and typed text, expanded for one file into a name
every file system can hold. No I/O and no catalog of its own: the caller fills a `NameInput` (the
original file name, its folder name, a date and the photo metadata) and decides which date or
metadata that is.

| Token | Gives |
|---|---|
| `{name}`, `{filename}` | the original name without its extension |
| `{num}` | the number at the end of the original name (`IMG_0042` → `0042`) |
| `{seq}`, `{seq:3}` (`{n}`, `{n:3}`) | the sequence number the caller passes, zero-padded to 1–9 digits |
| `{date}`, `{date:%Y%m%d_%H%M%S}` | the date, `YYYYMMDD` or in the caller's format (`%Y %y %m %B %b %d %H %M %S %%`) |
| `{folder}`, `{camera}`, `{lens}`, `{iso}`, `{rating}`, `{title}`, `{creator}` | the input's values; a missing one gives nothing |
| `{ext}` | the original extension without the dot |

- `expand` gives a whole file name: the original extension is always added, characters a file name
  can't hold (`/ \ : * ? " < > |` and control characters) become `-`, and a name that comes out empty
  keeps the original name.
- `expand_folder` gives folder levels for a folder template; a value can never add a level or climb
  out, and `folder_template_error` says why a template can't be used.
- `expand_tokens` / `expand_tokens_with` replace the tokens only, the second with the caller's extra
  tokens first. Unknown tokens stay as typed (`unknown_tokens` lists them for a warning).
- `TOKENS` and `DATE_DIRECTIVES` are the help lists (English; the app translates them).
- One expansion is cut at `MAX_EXPANDED_BYTES` (1 MiB), so a repeated token with a long value can't
  grow without bound.

From LightCraft's batch rename, import and export naming.

## Use

```rust
use craft_naming::{NameInput, expand};

let mut input = NameInput::new("IMG_0042.CR3");
input.date = "2026-01-14T05:58:48".into();
assert_eq!(expand("{date}_{seq:3}", &input, 7), "20260114_007.CR3");
```
