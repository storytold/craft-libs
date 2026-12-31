# craft-model-store

The AI models that a program has installed: a private folder for each model, and downloads with checked files. `craft`
has it as `craft::model_store` with the feature `model-store`. The crate contains no list of models, no engine and no
user interface.

## The store

```rust,no_run
use craft_model_store::{Model, ModelFile, Store, StoreOptions};

let file = ModelFile::new("weights.bin", "https://example.com/weights.bin", 1_000_000, "0".repeat(64));
let model = Model::new("example-1", vec![file]);
let store = Store::open("/path/to/data".as_ref(), vec![model], StoreOptions::default())?;
let model = store.find("example-1").expect("the model is valid");
let folder = store.installed_folder(model);
# Ok::<(), std::io::Error>(())
```

| Folder | Content |
|---|---|
| `models/<id>` | An installed model and `model.json`, which lists its files |
| `parts/<id>` | A download that is not complete |
| `parts/.<id>` | The older revision while the new one takes its place |

- `Store::open` leaves out a model whose id or file name is not a plain name, whose SHA-256 is not 64 hexadecimal digits,
  that has no files, or whose total file size exceeds `u64::MAX`. `Store::left_out` gives their number.
- `Store::is_installed` compares names and sizes. A program that finds other content in a file calls `Store::forget`.
- `Store::open` restores an older revision if it is the only copy, even if the model is no longer offered. If the move
  fails, the older revision stays in `parts` until a later start.
- A model stays installed when only the address of its files changes.
- One program at a time can have the store in a folder. The caller makes sure of that.
- The caller runs one download at a time in a store because each download checks the free space on its own.

## Downloads

`Store::download` waits for the end of a download, so call it on a thread of its own. It starts a worker process with the
command that it gets. That program calls `download_worker`:

```rust,no_run
use std::process::ExitCode;

fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() == Some("--download-model") {
        return craft_model_store::download_worker();
    }
    ExitCode::SUCCESS
}
```

Use an absolute path for a worker program outside `PATH`, such as the path returned by `std::env::current_exe`.

`Download::new` has these limits, and the caller can change them:

- Only `https` addresses are allowed.
- The worker can use 300 MB of memory and run for a day. It ends when nothing arrives for two minutes.

A download keeps `RESERVE` (1 GiB) of the disk free. It returns a `Downloaded` when every file has the right size and
SHA-256, and `Downloaded::install` puts the model in its place.

The rest of a download that was cut off stays, and the next one goes on from there if the name, size and SHA-256 of the
file are the same. The rest is removed when the caller stops the download, when the disk becomes full and when a file is
wrong.
