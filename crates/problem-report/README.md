# craft-problem-report

The text of a problem report for an app's Help menu. The crate has no interface, opens no page and sends nothing: the app
shows the finished text, and only the person's own click may copy it, save it or open the issue's address.
The report's fixed text stays in English because developers read it.

```rust
use craft_problem_report::{Masks, Report, Section};

let report = Report::new("VectorCraft", "2026-12-30 14:03")
    .kind("crash", "It crashed")
    .description("It closed when I saved")
    .summary("Version", "0.28.0, Flatpak")
    .section(Section::new("graphics", "Graphics").fact("Adapter", "Example GPU, Vulkan"));
let masks = Masks::of_this_computer().own_name("vectorcraft").name("Harbor Hotel");
let finished = report.finish(&masks);
```

Masking a log of a few MB takes time, so call `finish` on a worker.

| Text | From | Limit |
|---|---|---|
| Copy | `FinishedReport::copy_text` | 60,000 characters, without the logs |
| Report file | `FinishedReport::file_text`, written with `write_new` | 4 MiB |
| GitHub issue | `FinishedReport::issue` | an address of 4,000 characters, and 6,000 for the sign-in page that escapes it again |

Each text starts with a summary of at most 25 lines and 2,500 characters. When the copy or file is too long, the oldest
history lines go first. Each affected history says how many lines were left out. The copy keeps only the newest entry
in each list of crashes or freezes and shows at most 4,000 characters of it. The copy, file and issue can each cut a long
description to fit.

The report file is created with private permissions. An existing file or symbolic link takes its name, so the next
numbered name is tried.

A log gives its first 64 KiB and its last 1 MiB, or 256 KiB for an earlier run. Cuts keep whole lines, and dated logs
keep whole records even when undated lines come first. Consecutive equal lines become one line with their count.

## Masks

| What | Becomes |
|---|---|
| Home folder, also with `/`, doubled `\` or percent signs | `~` |
| Folders, except those that every computer has and the app's own | `<folder>` |
| File names with a known extension, and the last name of a path | `<file>.ai` |
| Account name, full name, computer name | `<user>`, `<computer>` |
| Names that the app gives: titles, layers, presets, printers | `<name>` |
| Text in quotes, except for known words and in what the person typed | `"…"` |
| Every path in the log of an earlier run | `<path>` |
| Web addresses, where a known host stays | `https://<host>/…` |
| E-mail and network addresses | `<email>`, `<address>` |
| Keys, passwords and tokens | `<secret>` |
| Devices without a known maker's name | `<device>` |
| Ids in the paths of a desktop portal | `/run/user/<id>/doc/<id>/` |
| Folder of the computer that built the app, in a backtrace | nothing: `crates/…` is left |
| What the person picks with `Masks::hide` | `<hidden>` |

Paths to files of the system, such as `/usr/lib/…` or `C:\Windows\…`, stay.

Words picked with `Masks::hide` are hidden along with anything the automatic rules find. Credential separators accept
spaces and tabs on the same line. In a dated log, an unclosed double quote hides text through the end of its record.
Without dates, an unclosed quote with no closing match hides text to the end of its line.

A mask can miss a name. A name of several words without quotes that the app did not give is one example: in
`opened Harbor Hotel.ai` only `Hotel` is hidden. Show the whole text to the person before it is shared.
`Masks::of_this_computer` does not know the person's full name; an app that does adds it with `Masks::user`.

## Features

- `diagnostics`: `Section::computer` from a snapshot of `craft_platform::diagnostics`, and the computer's name from the
  system in `Masks::of_this_computer`. Without it the name comes from `COMPUTERNAME` or `HOSTNAME`.

## Attribution

The hiding of file names, the reading of a log's end, the filled-in issue and the file that never replaces another one come
from LightCraft `crates/ui-egui/src/bug_report.rs` (MIT OR Apache-2.0).
