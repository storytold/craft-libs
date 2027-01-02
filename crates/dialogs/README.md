craft-dialogs
=============

Native file and message dialogs that never block the event loop. A request is queued, shown at the
end of the frame on the main thread, and answered on a later frame. No egui dependency: the parent
is any `raw-window-handle` 0.6 window, and the app passes a closure that wakes its event loop.

## egui parts (feature `ui`)

`craft_dialogs::ui` holds the egui widget over `host.files()`: `PathField` (a path text field with a
Browse button).

## Save flow

`craft_dialogs::save` is File › Save and Save As with their guards, on the file service's pickers and
craft-platform's `FileWatch`. It has no egui dependency: `SaveFlow::start` takes a `SaveDocument`
and a `SaveTarget` (`InPlace`, `As`, `Copy`) and answers a `SaveStep` the app acts on: `Picking`,
`AskChangedOnDisk`, `Write`, `Cancelled` or `Busy` (one save runs at a time per flow). A file picked
in the save panel is the document's own when both paths are equal or lead to the same name in the same
folder on disk, through a linked folder or a link to the file; the step carries the path as picked. `Picking`
also covers the comparison of the document's own file with its disk copy; `take_pick` (or
`wait_check`) gives the next step once the comparison ends; the comparison's thread calls the
watcher's `Wake`, so an app that only asks at Save time passes a real `Wake` to `FileWatch::new`
(not `Wake::none`) or the save waits for the next input event. `Write`
carries the index of the file type picked in the panel (`file_type`, `None` for the document's own
file). The app serializes and writes, then reports with `written` (which records the new file
version unless the target is a copy) or `failed`. An app whose writes can still finish after their
save was canceled takes `running_write` with the `Write` step and reports with `written_id` or
`failed_id`, so each result applies to its own write. If the app cancels before starting the write
(for example, in a format options dialog), it calls `cancel` and then `abandoned` with that id.
`written_id` ignores ids that are no longer outstanding. A successful running write reported by id
also removes canceled writes of the same document, except a Save a Copy, which removes only its own
entry. With `written` or `written_comparing`, a
completion for the running write removes canceled writes of the same document to the same path
after applying their comparison policy to that completion.

- A document without a file, Save As, and an email attachment's temporary copy (`is_mail_temp_copy`)
  open the save picker in the document's folder (`save_dialog_folder`, or `SaveDocument::directory`
  when the app sets one) with the document's name and the extension suggested.
- A save onto the document's own file checks its stamp against the one recorded when it was
  opened or last saved. When the stamp changed, the save asks first unless the file's bytes match
  `SaveDocument::saved` or, when the app passes no bytes, the digest taken when the version was
  recorded; without either, it asks. An unchanged stamp saves without reading the file.
  The app answers with `replace`, `save_elsewhere` (the picker again, keeping both files) or
  `cancel`. The check also runs when a picked path is the document's own file, for every target.
- Messages are `PlatformText` constants (`SAVE_FAILED`, `SAVE_IN_PROGRESS`, `SAVED`).

## Why blocking dialogs crash

On macOS a blocking `rfd::FileDialog` or `rfd::MessageDialog` runs AppKit's modal loop
(`-[NSSavePanel runModal]`) inside winit's event handler. Events that arrive while that loop runs
(a file dragged from Finder and held over the window, the panel being resized) re-enter the
handler. winit panics with "tried to handle event while another event is currently being
handled", the panic can't unwind out of the AppKit callback, and the app aborts.

## API

```rust
pub type Wake = Arc<dyn Fn() + Send + Sync>;
pub type Override = Box<dyn FnMut(&Request) -> Answer>;

pub enum Kind { Open { multiple: bool }, Folder, Save }
pub struct FileDialog { pub kind: Kind, pub title: Option<String>, pub filters: Vec<Filter>,
    pub directory: Option<PathBuf>, pub file_name: Option<String>, pub format_label: Option<String> }
pub struct Filter { pub name: String, pub extensions: Vec<String> }
pub struct Message { pub level: MessageLevel, pub title: String, pub description: String,
    pub buttons: MessageButtons }
pub enum Request { File(FileDialog), Message(Message) }
pub enum Answer { Cancelled, Paths(Vec<PathBuf>), Saved { path: PathBuf, filter: Option<usize> },
    Message(MessageResult), Unavailable(String) }

impl<T> Dialogs<T> {
    pub fn new(wake: Wake) -> Self;
    pub fn ask(&mut self, dialog: FileDialog, then: T);
    pub fn ask_message(&mut self, message: Message, then: T);
    pub fn show_pending<W: HasWindowHandle + HasDisplayHandle>(&mut self, parent: Option<&W>);
    pub fn take_answers(&mut self) -> Vec<(T, Answer)>;
    pub fn is_open(&self) -> bool;
    pub fn raise(&self);
    pub fn queued(&self) -> usize;
    pub fn set_override(&mut self, answer_with: Option<Override>);
}
```

`FileDialog` has builders: `FileDialog::open().title("Place").filter("Images", &["png", "jpg"])`,
and `open_many`, `folder`, `save`, `directory`, `file_name`, `format_label`.

In an eframe app:

```rust
// Once, at startup.
let ctx = cc.egui_ctx.clone();
let dialogs = Dialogs::new(Wake::new(move || ctx.request_repaint()));

// A command that needs a file.
self.dialogs.ask(FileDialog::open().filter("PDF", &["pdf"]), Then::Open);

// Every frame: answers first, then show what is queued, with the window as parent.
for (then, answer) in self.dialogs.take_answers() {
    match answer {
        Answer::Paths(paths) => self.run(then, paths),
        Answer::Saved { path, .. } => self.run(then, vec![path]),
        Answer::Unavailable(why) => self.report_error(why),
        Answer::Cancelled | Answer::Message(_) => {}
    }
}
self.dialogs.show_pending(Some(frame));
```

- `then` is the app's continuation: a command to re-run with the path, a panel field to fill. It
  stays on the main thread, so it needs no `Send`.
- One dialog shows at a time. A request made while one is open waits and shows when it closes, in
  the order asked.
- A dialog whose worker ends without answering (it panicked, or its thread couldn't start)
  answers `Unavailable`. A panic while showing one answers `Unavailable` too, instead of unwinding
  into winit's handler. Under `panic = "abort"` a panic while showing aborts the app; the crate
  checks what rfd would otherwise panic on (on macOS, a parent view that isn't in a window) before
  it calls rfd.
- `Unavailable` means no dialog could be shown, it stopped without an answer, or a macOS Save sheet did
  not take the name of the format chosen in its Format menu; report it as an error, not as Cancel.
  With `FilePanels::pump_with` (feature `ui`) the in-app chooser opens instead. After a Save panel that
  opened, it starts with the name, the folder and the file type the user gave that panel. On Linux and the
  BSDs that panel does not tell the type picked, so the chooser starts on the type the panel started on. A
  folder in the document portal is not used.
- `ui::UnavailableWords::sentence` is the text for the user. It names the packages to install only on
  Linux and the BSDs.
- `set_override` answers every request without a native dialog, for tests and automation. The
  answers still arrive through `take_answers` after `show_pending`.
- Filter extensions match in any letter case on every platform. On Linux and the BSDs, where rfd
  turns each extension into a case-sensitive `*.ext` glob, each one is also passed as `EXT` and
  `[eE][xX][tT]`.

## Presentation

| Dialog | macOS | Windows, Linux, BSD |
| --- | --- | --- |
| Open, Folder | free-standing panel that doesn't block the window | modal owned by the parent |
| Save | sheet on the parent window | modal owned by the parent |
| Message | sheet on the parent window | modal owned by the parent |

In a Wayland session an app whose window runs through XWayland gets Open, Folder and Save dialogs
without a parent window, except on GNOME, whose compositor attaches them. On Linux and the BSDs a file
dialog that ends without a file writes an `info` line to the log. A Save that the user ends with Cancel
in the portal's dialog, or that the app cancels, writes none.

On macOS, Open and Folder follow native apps: `-[NSOpenPanel beginWithCompletionHandler:]`
shows a panel the user can move away from the window, and the window keeps working. A sheet stays
centred on its window when the window is resized, which feels wrong for Open. rfd 0.17.2 can't
show this panel: its async dialogs always begin a sheet, on the main or first window when no
parent is given (`backend/macos/modal_future.rs:71-102`). The crate shows it with objc2-app-kit's
safe bindings. A request made while the panel is open brings the panel to the front.

Message boxes are sheets through rfd's async dialogs, and so is a Save whose parent window can't
be found. rfd falls back to the blocking
`runModal` when the app isn't running or has no window (`modal_future.rs:79-118`), so on macOS
they start only with a parent in a running app, and answer `Unavailable` otherwise. Dialogs needed
before the event loop starts or after it ends (startup and crash messages) stay blocking `rfd`
calls in the app.

A Save with a parent window on screen is a sheet the crate makes itself, so rfd's panel, which
orders the window that was key when it opened front again when it closes, can't bring back a
dialog window the app closed as it saved. A Save that offers two or more file types has a Format menu
that lists each type by name, the suggested name's type chosen. Choosing a type changes the
extension in the name field, also between two types macOS counts as one (`svg` and `svgz`), and the
answer is `Saved` with the chosen type's index in `filter`.
The menu's label is `FileDialog::format_label`, set from `FilePanels::set_format_label` (English
"Format:" when unset). A Save with one type or none has no menu, allows that type's extensions (any
file for none or `*`) and answers `Saved` with no `filter`.

## Follow-ups

- Linux portal Save (`org.freedesktop.portal.FileChooser.SaveFile`), so the file type the user
  picks sets the extension (PhotoCraft, LightCraft, WordCraft have it).
- Missing-portal probe: tell the user what to install when Linux has no desktop portal and no
  zenity, instead of an empty answer that looks like Cancel.
- A dialog that never answers (a hung portal) keeps `is_open()` true and the queue waiting. A
  timeout or a way to give up on it would free the app.
- wasm: the same API, answering with file contents, without `std::thread`.
- Android.
