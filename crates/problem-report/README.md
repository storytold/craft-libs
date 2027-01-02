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

The copy and report file start with a heading and summary of at most 25 lines and 2,500 characters together. The heading
uses one line of at most 300 characters. When the copy or file is too long, the oldest
history lines go first. Each affected history says how many lines were left out. The copy keeps only the newest entry
in each list of crashes or freezes and shows at most 4,000 characters of it. The copy, file and issue can each cut a long
description to fit.

The issue starts with the description, then lists the kind, answers, and summary facts in that order. It takes the first
whole fact lines that fit in 900 characters, including line breaks. If the address is too long, it drops lines from the
end of that summary before cutting the description. It can end with a note about the report file.

The report file is created with private permissions. An existing file or symbolic link takes its name, so the next
numbered name is tried.

`Log::read` keeps up to the first 64 KiB and last 1 MiB of a long log. `Log::read_earlier` keeps up to the first 64 KiB
and last 256 KiB. `Log::from_text` takes the whole text. Cuts keep whole lines or dated records. When a single record
is too large for the room in the report file, that cut keeps whole lines. In a log without dates, the lines of a key or
a quoted value that the cut divides are left out when its missing end is at most 16 KiB from the cut. Consecutive equal
lines share one line and a count.

## Masks

| What | Becomes |
|---|---|
| Home folder, also with `/`, doubled `\` or percent signs | `~` |
| Folders, except those that every computer has and the app's own | `<folder>` |
| File names with a known extension, and the last name of a path | `<file>.ai` |
| Account name, full name, computer name | `<user>`, `<computer>` |
| Names that the app gives: titles, layers, presets, printers | `<name>` |
| Text in quotes, except for known words and in what the person typed | `"…"` |
| Paths in the log of an earlier run, except source locations in backtraces | `<path>` |
| Web addresses, where a known host stays | `https://<host>/…` |
| E-mail and network addresses | `<email>`, `<address>` |
| Keys, passwords and tokens | `<secret>` |
| Devices without a known maker's name | `<device>` |
| Ids in the paths of a desktop portal | `/run/user/<id>/doc/<id>/` |
| Folder of the computer that built the app, in a backtrace | nothing: `crates/…` is left |
| What the person picks with `Masks::hide` | `<hidden>` |

Paths to files of the system, such as `/usr/lib/…` or `C:\Windows\…`, stay.
In an earlier run's log, the source locations in backtraces and built-in known words in quotes stay. The app's
`Masks::keep_quoted` list applies to current messages and logs.

Words picked with `Masks::hide` are hidden along with anything the automatic rules find. When a picked title, summary line,
heading or log name ends in the `…` of a cut, the words before it are hidden in the other texts too. With fewer than four
characters before the `…`, that is only where the text goes on in the same way. Credential separators accept
spaces and tabs on the same line. Without quotes, a value after `password:` or another key that names a secret is hidden up
to the next field, such as `mode=debug` or `mode: debug`, or to the end of the line. After `=` it is one word, together with
the name of an authentication scheme before it, such as `Bearer`. A `passphrase` can have several words after both signs, and
`Authorization` and `Cookie` always hide the rest of the line. Without a sign, a word of at least 16 characters after `Bearer`
or `DPoP` is hidden. After `Basic`, `Digest`, `Negotiate`, `NTLM` or `token` it also needs a digit, capital letters as in
encoded data or an `=` at its end. A shorter one is hidden after `Basic` when it holds a name and a password.

A quoted credential is hidden through its value, which can span lines in one record. Text that is joined to its closing quote,
as in `"one"two`, is a part of the value, and the quotes are hidden with it. If its closing quote is missing, the
credential mask hides to the end of the line. The general quote mask hides an unclosed double quote through the end of a
dated record, or through the end of the line in undated text. A value in single quotes or backticks is hidden with at most
two line breaks in it. A quote with a backslash before it closes only at a
quote that is escaped as often.

A mask can miss a name. A name of several words without quotes that the app did not give is one example: in
`opened Harbor Hotel.ai` only `Hotel` is hidden. A folder such as `Client.ai Old Backups` in a path without quotes is
another: the path ends at the extension unless the next word has a slash. Show the whole text to the person before it is shared.
`Masks::of_this_computer` does not know the person's full name; an app that does adds it with `Masks::user`.

## Features

- `diagnostics`: `Section::computer` from a snapshot of `craft_platform::diagnostics`, and the computer's name from the
  system in `Masks::of_this_computer`. Without it the name comes from `COMPUTERNAME` or `HOSTNAME`.

## Attribution

The hiding of file names, the reading of a log's end, the filled-in issue and the file that never replaces another one come
from LightCraft `crates/ui-egui/src/bug_report.rs` (MIT OR Apache-2.0).
