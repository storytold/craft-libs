# Dialogs

`craft_ui::dialog` holds the dialog shells, the prompts, and the host that runs an app's dialogs and keeps their answers. craft-ui-panels defines it; craft-ui-canvas adds `FullWindowDialog` and its parts, and the `craft-ui` facade re-exports that combined module.

| Type | Is |
| --- | --- |
| `Dialog` | A dialog on its own layer: modal or modeless, movable by its title band, with a focus trap and a footer of buttons. |
| `DialogFrame` | The chrome every shell shares: title row, close action, footer region. |
| `FullWindowDialog` | A dialog over the whole window. |
| `BlockingOverlay` | A modal layer with no title, for work the window must not interrupt. |
| `Prompt` | A question with answers on the modal preset of `Dialog`. |
| `Alert`, `StandardPrompt`, `UnsavedChangesDialog`, `RecoveryDialog` | Configurations of `Prompt`. |
| `DialogHost` | Runs the open dialogs of a window and keeps their results. |
| `DialogStack` | Which open modal dialog takes the input. |

Form dialogs (`ParamDialog`, image size, properties, new document and others) build on these in `craft_ui::patterns::form_dialogs` (craft-ui-patterns).

## Dialog

`Dialog` is a container: build it, then `show(ui, body)`.

```rust
let shown = Dialog::new("Layer Properties")
    .opened(Bind::bound(&mut state.properties_open))
    .remember(PROPERTIES_KEY)
    .close_on_enter(true)
    .buttons([FooterButton::new("OK", DialogRole::Accept), FooterButton::new("Cancel", DialogRole::Cancel)])
    .show(ui, |ui, cx| properties_body(ui, cx, &mut state.layer));
if shown.output.picked == Some(0) {
    state.apply_properties();
}
```

- Open state: `opened` binds it to the app's value; without it the dialog keeps a session value that starts open. The close action, Escape and `BodyCx::request_close` write `false`.
- Buttons: each `FooterButton` has a `DialogRole` (`Accept`, `Destructive`, `Cancel`, `Other`) that sets its look and its place in the row: the accepting button is last on macOS and Linux and first on Windows. A click closes the dialog unless the button `stays_open`. `FooterButton::letter` gives it an access letter.
- Enter: with `close_on_enter`, Enter activates the enabled `Accept` button, so Enter and a click take the same path. Without such a button, Enter closes the dialog with `CloseReason::Enter`.
- Output: `DialogOutput::closed` is the `CloseReason` in the pass the dialog closed, `picked` is the index of the button clicked or activated, and `result(answer)` turns them into a `DialogResult`.
- Hooks: `close_guard` may refuse the close of a picked button, `on_pick` acts on a pick before the close is decided, and `settle_buttons` sets the buttons' state each pass after the body ran.

Other settings:

| Setting | Effect |
| --- | --- |
| `Dialog::prompt` | A centred prompt with capped content. It moves by its title band and does not remember its position. |
| `modeless` | A tool window: no modal layer and no backdrop. |
| `viewport` | Shows the dialog in its own OS window, with the layer as the fallback where windows are unavailable. |
| `resizable` | A `Dialog::new` has grips on its sides and bottom and a least size of 240x120 by default. `resizable(true)` puts grips on every edge, drops that default least size and saves the size with `remember`; `resizable(false)` keeps the size its content gives. |
| `remember` | Saves placement and size under a `SaveKey`. |
| `initial_focus` | What takes focus when it opens (`runtime::focus::Initial`). |
| `backdrop` | What is drawn behind a modal dialog (`runtime::overlay::Backdrop`). |
| `outer_gesture` | One undo step over the body's edits from open to close: OK commits it, every other close takes the edits back. Modal dialogs only. |
| `footer` | Content in a footer bar above the buttons. |
| `theme` | A `ThemeScope` for the frame, body, footer and every layer opened from it: another accent, mode, contrast, density or theme, e.g. an app's brand accent on its update prompt. |

A modal dialog blocks input below it in every window, and a press outside does nothing.

### Default placement

Dialogs normally open on a layer inside the app. To let users move them outside the main window, set the placement in the app's root environment. This also applies to form dialogs and prompts that create a `Dialog` internally.

```rust
root.values.set(craft_ui::dialog::DialogPlacement::Viewport);
```

Set `DialogPlacement::Layer` in a narrower scope to use the default there. The scope showing the dialog decides, even if a different scope measured it first. Explicit `viewport()` and `viewport_with(...)` requests take precedence. The last explicit window spec applies even if you call `viewport()` again.

Where a separate window is unavailable, the dialog keeps its original layer. If a preferred window fails to open, the dialog stays on its opener’s layer until answered and tries a separate window again next time. A windowless root has no visible layer for this recovery.

## DialogHost

An app usually leaves its dialogs to the window's host. The `AppShell` of each window keeps one `DialogHost` and runs it after the body in every pass. A body reaches it with `BodyCx::dialogs`, which returns a `WindowDialogs` handle:

```rust
if let Some(dialogs) = cx.dialogs() {
    dialogs.with(|host| {
        if delete_asked {
            host.open(StandardPrompt::confirm_delete([name], 1));
        }
        if let Some(DialogResult::Ok(answer)) = host.take::<StandardPrompt>() {
            if answer.choice == PromptChoice::Proceed {
                document.delete_layer();
            }
        }
    });
}
```

A dialog on the host is a `StackDialog`: the app builds the value, `open`s it, and reads `take::<D>()` on a later pass. `StackDialog::show` shows one pass and returns `Some(DialogResult)` on the pass it finished; the host then removes it and keeps the result. `DialogResult<T>` is `Ok(T)` or `Cancel`.

Rules of the host:

- One modal at a time: the newest open dialog takes the input. `open_child` opens a dialog over its parent; it closes with the parent. Over a parent in an OS window of its own (`viewport`), it shows in that window unless the child explicitly requests its own viewport.
- One open dialog per type and `StackDialog::instance`. Opening a second one cancels the first and drops its untaken result. `open_unless_open` refuses while one is open.
- A result stays until it is taken or a dialog of the same type and instance opens.
- `enqueue` queues a startup modal by `StartupStage` (recovery, first-launch offer, warning, update). Each opens when no modal dialog is open, one at a time; a modeless dialog stays open beside it.
- `cancel::<D>()` closes a dialog from outside as Escape would, and `StackDialog::cancelled` lets it release what it holds.
- `get`, `get_mut` and `confirm::<D>()` reach the open dialog's value, so a script or a test sets fields and answers OK as a user would.
- Automation that doesn't know the dialog's type goes by id. `open_dialogs` lists the open dialogs with their `StackDialog::json_fields`; `set_json_field(ctx, id, field, value)` sets one as the user would (a prompt's answer is its `choice` field, one it has an enabled button for); `confirm_by_id` and `cancel_by_id` close it. A dialog type opts in by implementing `json_fields` and `set_json_field`; `HostedParamDialog`, `StandardPrompt` and `UnsavedChangesDialog` do. `craft_automation::dialogs` runs `ui.dialog.set`, `ui.dialog.confirm` and `ui.dialog.cancel` on a host and lists its dialogs for `ui.inspect`, so an app's control channel needs no code per dialog type. Its `dialog_reply` holds the reply to a `ui.dialog.confirm` that files a held OK until the app answers it (`ControlChannel::poll_held`): the caller gets success when the app accepts, and the refusal's reason, in English for a `Word`, as the error when it refuses.
- `open_ids` omits openings and their descendants when the host's next `run` can finish those openings with an accepted answer. The host calls `show` for the first opening of each id and calls `confirm_in` for hidden openings that return true from `StackDialog::confirms_accepted`. The automation methods address the first opening of an id. They refuse a confirm or cancel of a parent while a descendant is set to finish with an accepted answer (`closing_over`).
- `take_keyed` returns the result with `StackDialog::key`, so a Cancel still names the command it answers. `ParagraphDialog`, `TabStopsDialog`, `HyperlinkDialog`, `CheckSpellingDialog` and `FindReplaceDialog` opt in with `.key(String)`; without it their results remain unkeyed. The key does not change a dialog's identity or modality.
- A hosted form owns what its dialog edits. What the dialog asks of the app while open (a preview, a path, a colour) waits on the hosted value until the app takes it, and the app answers through the hosted value's methods. The hosted forms: `HostedParamDialog`, `HostedFormatOptions`, `HostedImageSize`, `HostedCanvasSize`, `HostedExportAs`, `HostedSaveForWeb`, `HostedAbout`, `HostedNewDocument`, `HostedGuideLayoutDialog`, `HostedNewGuideDialog` (ui-patterns), `HostedAlert` (ui-panels), `HostedLayerStyle` and `HostedAdjustDialog<V, E>` around any adjustment editor (craft-imaging). A properties dialog is hosted as a `HostedParamDialog` over `PropertiesDialog::into_param_dialog()`. A footer button or a custom row's button that keeps a hosted form open comes back once, by its id, from `take_action`. Footer and row ids share that one channel.
- An extra footer button keeps the dialog open and reports its id as an action. An `Alternative` extra without `stays_open(true)` closes instead: it accepts the values and names itself in `ParamResult::button`. A `Cancel` extra closes and cancels the dialog, like Cancel, and reports no action. OK and automation confirmation leave `button` empty. `ParamResult::tab` is the accepted tab (zero without tabs), preserved while a held answer waits for settlement. Confirmation queries the dialog scope's current framework text drafts, so a custom field's invalid draft holds automation as well as OK and Enter. Hiding a row or writing its value retires only that row's drafts before the next confirmation, including custom controls and companion fields; reset and close retire the scope's drafts. These operations preserve drafts owned by other rows and sibling dialogs.
- `FormDialog::reset_button` and `ParamDialog::reset_button` put a Reset button in the footer, after the extra buttons of its role (`Other`). It does what Alt's Reset does and keeps the dialog open. Its automation key is `reset_button`, which no extra button may use. A read-only dialog and a form without OK show none. With `close_unchanged` it stays beside Close while no value differs from the opening one. The output reports the value the binding's check accepts, for this button and for Alt's Reset; a refused reset reports none.
- `DialogHost::can_reset_by_id` tells whether the open dialog has a Reset to run now, and `reset_by_id` does what Alt's Reset does and keeps the dialog open. `can_reset_by_id` answers false also for a hosted form whose values are the ones that Reset sets. `reset_by_id` answers false for a dialog without a Reset, and true for a dialog with one, also when no value differs from the opening one. A `ParamDialog` has none when it is read-only or sets `alt_resets(false)` without `reset_button(true)`. Both answer false once the app has accepted a held OK, because the dialog closes with the accepted answer. A dialog type opts in with `StackDialog::can_reset` and `StackDialog::reset`. A hosted `FormDialog` answers both from a `FormReset`, which it keeps beside its values and gives to the form each pass with `FormDialog::hosted_reset`. A dialog with `HostRequests` also calls `HostRequests::drop_answers` in its `reset`: an answer that the app gave before the Reset, and that the dialog has not applied yet, would otherwise replace a restored value in the next pass. An answer that comes after the Reset is applied. `reset_by_id` ends every edit that runs with `CancelReason::HostChanged`, so Escape in a list that was open leaves the restored value. `craft_ui::testing::check_host_reset` checks the Reset of a hosted dialog in a test, and `check_reset_drops_answer` checks one that follows an answer of the app.
- A `HostedParamDialog::accept_stays_open` form holds OK for the host and withdraws a successful answer, leaving the values ready for another OK. A refusal still shows its reason. `HostedParamDialog::modeless` uses the host's modality mechanism and a modeless dialog layer.
- A `ParamDialog` with `tabs` shows a tab strip and the rows of the shown tab. Its own `params` are the shared rows, above the strip or under the tab's rows (`SharedRows`). Every tab's values open, are checked and answer together, whichever tab shows. A `ParamTab::read_only` tab shows its values without controls, under its note. A `read_only` dialog has only OK, no Alt reset, and answers with no values.
- A keyed `ParamDialog` gives its rows, tabs and footer script names under `<dialog key>`.
- While the host runs its dialogs, or inside a `with` closure, `BodyCx::dialogs` returns `None`. A dialog that the host runs opens children through its own `DialogHost` value.

## DialogStack

`DialogStack` is the routing stack: `push(id, parent)`, `remove`, `remove_tree` (a parent and every dialog opened from it), `top`, `is_top`, `has_child`. `dialog_id(key)` gives a dialog its stable `DialogId`. The host keeps one; an app that shows a `Dialog` itself beside the host reads it with `DialogHost::stack`.

## Prompts

`Prompt::new(title, message)` takes `answers` (`FooterButton`s), and optionally `paragraph`, `lines`, `details` and `extras`. Escape and the close action give the escape answer: Cancel, else Alternate, Other, or the default answer. A dismissable prompt closes without an answer. Enter gives the Accept answer while that button is enabled.

`StandardPrompt` is the set of confirmations every app asks the same way. Each one has the platform's button order and a letter on every answer. When its escape choice has no enabled button, Escape and the close action dismiss it and answer Cancel:

| Constructor | Asks |
| --- | --- |
| `confirm_delete(names, count)` | Delete the items? |
| `changed_on_disk` | The document's file changed on disk: Replace or Cancel. |
| `replace_file` | A save would overwrite a file the save dialog did not ask about. |
| `trash_mask` | Trash a layer mask: Apply, Delete or Cancel. |
| `custom` | The app's own message and buttons. |

`dont_show_again` adds a check box. The answer is a `PromptAnswer`: its `choice` (`PromptChoice::Proceed`, `Alternate` or `Cancel`), `skip` (the box was ticked and the choice is Proceed; the app stores it) and the `tag` the app attached to say which question it answers.

`Alert` is a notice with one OK. `UnsavedChangesDialog` asks Save, Don't Save or Cancel for one document and answers an `UnsavedAnswer`. Its buttons have no style options: their words, order and keys are the same in every app and on every platform; an app may give its own `title` and `message`, and `save_blocked` disables Save with a reason. "Apply to All" shows while `remaining` is above one; `closes_several` shows it for the last document too; reverting never shows it. The buttons stand Don't Save, Cancel, Save from the start edge on Windows too, unlike the platform order of other dialogs. Save has the focus first and Enter answers it, Escape answers Cancel and Cmd+D (Ctrl+D off macOS) Don't Save. Reverting asks Cancel, then Revert in the danger look: Cancel has the focus first and Enter answers nothing, so only a click, Revert's letter or Space on Revert reverts; a programmatic OK (`DialogHost::confirm`) still reverts. Shown without an `opened` binding, the question is open in every pass it is shown. `RecoveryDialog` offers to recover documents an earlier run autosaved, with an optional note and location, and answers a `RecoveryChoice`: a `RecoveryAnswer` and whether to apply it to every document still waiting.
