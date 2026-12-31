# craft-model-list

`craft-model-list` is the list of models that a [runner](../runner/README.md) can offer for download. It has the format of an entry, a reader, the rules for entries, and a program that asks the hosts whether the entries are right. It has no models, stores no downloads and installs nothing.

The reader builds for `wasm32-unknown-unknown`. The feature `check` adds the module `check` and the program `model-list-check`, which are native only.

```rust
use craft_model_list::{BUILT_IN, ListError, ModelList};

fn offered() -> Result<Vec<String>, ListError> {
    let list = ModelList::read(BUILT_IN.as_bytes())?;
    for left_out in &list.left_out {
        println!("{}: {:?}", left_out.label(), left_out.reasons);
    }
    Ok(list.entries.iter().filter(|entry| entry.is_offered()).map(|entry| entry.name.clone()).collect())
}
```

## The format

The list is [`models.json`](models.json): an object with `version` (now 1) and `models`. An entry has these fields.

| Field | Content |
|---|---|
| `id`, `name` | the name for programs and the one for people |
| `jobs` | the job types of the runner: `segment`, `remove-background`, `upscale` |
| `maker.name` | who made the model |
| `source` | `kind` (`hugging-face`), `repository` and `revision`, the full commit id |
| `files` | for each file `path`, `address`, `bytes`, `sha256` and `format` (`safetensors`, `onnx`, `onnx-data`, `json`), and `second_address` if the maker publishes the same bytes at a second place and no account is needed |
| `license` | `name`, `text` with the `address` and `sha256` of the text that someone read, `commercial_use` (`yes`, `no`, `unclear`), `limits` and `excluded_countries` |
| `account_needed` | whether the host gives the files only to a person who is signed in |
| `converted` | `by` and `original` with its own `source` and `license`, if someone else than the maker converted the files |
| `engine` | the engine that runs the model |
| `memory` | measurements, each with `on` and `bytes` |
| `state` | `candidate` or `shown` |
| `passed` | the checks that passed, each with `check` and `revision` |

Fields that are empty are left out. The reader ignores fields that it does not know and keeps unknown jobs and checks. It refuses a list with another `version`, one over 4 MiB and one with more than 2,000 entries.

The published list can have at most 256 entries, because its workflow starts one job for each.

An entry that breaks a rule is left out with its reasons, and the others stay. The address of a file has to be the one of its source, revision and path, so it cannot follow a branch. A format that can hold program code has no name in the list.

A second address on `huggingface.co` needs a full commit id after `/resolve/`. For other hosts, only the moving names `main`, `master`, `head` and `latest` can be refused, and the SHA-256 decides whether the file is the same.

The address of a license text can follow a branch. The check then finds a text that has changed since someone read it.

## The checks

| Check | What it does | When it runs |
|---|---|---|
| Rules | The test `every_entry_of_the_published_list_follows_the_rules` reads the list without a connection and names each entry and file with a problem. | with the tests of the crate |
| `links` | Asks each host for the page, the license texts and the first bytes of each file. The revision, size and SHA-256 that the host reports have to be those of the entry. A file up to 4 MiB is read whole. When only the first bytes are read, a second address that reports no SHA-256 gives `not checked`. | once a day for all entries, and on a change of this crate |
| `whole-files` | Downloads each file to its end and compares its size, SHA-256 and format. It stores nothing. | for new and changed entries on a change of this crate, and once a week for all |
| `install-windows`, `install-macos`, `install-linux` | A clean installation, a trial and the removal, by the runner on each system. | in the runner's repository |

```sh
cargo run --release -p craft-model-list --features check --bin model-list-check -- links
cargo run --release -p craft-model-list --features check --bin model-list-check -- files birefnet
```

The program writes one line for each thing that it looked at:

- `ok`: it is right.
- `WRONG`: the entry no longer matches its host, for example a dead link, a page for signing in, another size or a changed license text. The exit status is 1.
- `NO ANSWER`: the host could not be asked, also after 4 tries. This says nothing about the entry. The exit status is 3 when nothing is wrong.
- `not checked`: the check cannot be done here. For `files`, the exit status is 4 when a file was not downloaded, nothing is wrong and every host gave a usable answer. For `links`, this line does not change the exit status. For a file that needs an account, `links` checks the page, the license and that the host asks for an account. The host does not tell whether the file is there.

The format check reads the outer structure of a file: the header and the places of the tensors for `safetensors`, the first level of fields for `onnx`, and the whole text for `json`. Only the trial of an installation shows that an engine can run the model.

A redirect is followed only to the hosts that belong to the source. The requests keep to the limits that the model host has for requests without an account, and wait as long as a busy host asks, up to 310 seconds.
The check ignores a date in `Retry-After` and uses the short waits if it has no wait in seconds from the host.

The workflow [Model list](../../.github/workflows/model-list.yml) runs `links` and `files`. When a scheduled run fails, it opens the issue "Model list: a scheduled check failed", or updates it when it is open. People who watch the repository get GitHub's notification about a new issue.

## Adding an entry

1. Read the license of the model, and also that of the original for a conversion. Put the address and the SHA-256 of the text in the entry.
2. Take the full commit id, and the size and SHA-256 of each file.
3. Add the entry as a `candidate`, and run the tests, `links` and `files`.
4. Add `links` to `passed` with the revision. Add `whole-files` with the revision only after `files` ends with status 0.
5. The runner installs, tries and removes the model on each system. Add these checks to `passed`, and the measured `memory`.
6. Set `state` to `shown`. The tests refuse this while a check, the memory or an engine that is shipped is missing.

Remove the lines of `passed` when the files, the source or the engine of an entry change.

When a scheduled check fails for a shown entry, set it back to `candidate` until it is right. Models that are installed are not affected by the list.

## What a runner calls

- `ModelList::read` for the list that it was built with, or for a newer one. `Entry::is_offered` tells whether a person can see the entry.
- `check::Checker::new(Limits::QUICK).links(entry)` right before it offers the download. A line with `Outcome::Failed` means that the model cannot be downloaded now. This call waits for the network, so it does not belong on the thread that draws.
- Its own store then downloads `Entry::files`, compares size and SHA-256, runs the trial, and only then counts the model as installed.
- For the checks `install-*`, the runner does the same for one entry on a clean system, compares the trial with a stored result, and removes the model. When this passes, a person adds the check to `passed`.
