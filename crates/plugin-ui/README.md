# craft-plugin-ui

The panels of plug-ins and the question before a plug-in is installed. A plug-in answers each event of its panel with a
JSON object whose `items` the app draws with its own controls. The app runs the plug-in, sends it the events, decides
which commands it may run, reads the picked files and keeps the permissions the person granted.

Without features the crate has the data and the checks, and depends on `serde_json` only. The `ui` feature adds the
components. The crate builds for the web.

| Type | What it does |
| --- | --- |
| `PanelState` | Keeps what a panel shows, the values of its fields, its folded groups and the last error |
| `check`, `numeric_slider` | Check the sliders of an answer |
| `PanelEvent`, `FileRequest` | A click or a change to send to the plug-in; the file item that was clicked |
| `display_text` | Writes a manifest's text with its hidden characters as `\u{202E}` escapes, cut to a length |
| `ui::PluginPanel` | Draws a `PanelState` and reports what the person did |
| `ui::InstallPrompt`, `ui::PromptText` | The question before a plug-in is installed, in the app's words |

## The items

| `type` | Draws | Keys |
| --- | --- | --- |
| `heading`, `text` | A heading, a text | `text` |
| `separator` | A divider | |
| `button` | A button | `id`, `label`, `enabled`? |
| `file` | A button that asks for a file | `id`, `label`, `extensions`? (lower case, without the dot), `enabled`? |
| `string` | A text field | `id`, `label`?, `value`?, `multiline`? |
| `number`, `int` | A number field, with a slider beside it for `"widget": "slider"` | `id`, `label`?, `value`?, `min`?, `max`?, `step`?, `unit`?, `widget`?, `enabled`? |
| `bool` | A checkbox | `id`, `label`, `value`? |
| `choice` | A dropdown | `id`, `label`?, `options`, `value`? |
| `row` | Its items side by side | `items` |
| `group` | Its items under a heading that folds | `label`, `items`, `id`?, `open`? (true without it) |

- A panel takes 500 items, those in rows and folded groups included, nested 6 deep. The items after that and the items of
  other types are left out.
- A control without a `label` is named by its `id`. A control without an `id` is left out. Use an `id` once in a panel.
- A group stays folded over later answers that have it. It is recognized by its `id`, or by its `label` without one.
- A field without a `value` keeps the one it had. Without one from before it is unchecked, empty, or 0 within its bounds.
  A `choice` then has no value. A value the field cannot show counts as none.
- A `number` or `int` without `min` or `max` takes values from -1e9 to 1e9. An `int` takes whole numbers from -2^53 to
  2^53, and its `step` is rounded to a whole number of at least 1. An `int` whose bounds hold no whole number is
  disabled. Setting `enabled: false` disables a plain number field or a slider.
- For plain `number` and `int` fields, a nonnumeric `min`, `max` or `step` counts as omitted.
  A `max` below `min` counts as `min` for the field's range.
- File extensions containing anything other than lowercase ASCII letters and digits are left out.
  When no extension is left, the file item offers any file.
- A slider needs finite `min` and `max` with `min` below `max`, an `id` of at most 64 bytes and a `label` of at most 256
  characters. An `int` slider's bounds are within -2^53 to 2^53 and hold at least two whole numbers. An answer with
  another slider is refused, and the panel stays as it was. A number typed beside a slider keeps 12 decimals.

## A panel

```rust
let out = PluginPanel::new((plugin_id, install_serial), &mut state).edit_target((document, selection)).files(true).show(ui);
for event in out.events {
    match run_plugin(&event.to_json(), state.values()) {
        Ok(panel) => {
            if let Err(error) = state.answer(panel) {
                state.fail(error.to_string());
            }
        }
        Err(error) => state.fail(error),
    }
}
```

If the answer also has commands or a state to keep, call `check` on the panel before you run or keep them.
The `ItemError` messages are in English. Apps that translate them match on the variant.

## The install question

Open an `InstallPrompt` in the app's `DialogHost`. Give it the app's translated words, and the manifest's texts through
`PromptText::filled` and `PromptText::listed`.

```rust
let question = PromptText::filled("Install “{name}”, which asks for these permissions?", &[("name", &manifest.name)]);
let prompt = InstallPrompt::new(questions_asked, "Install Plug-in", question)
    .paragraph([PromptText::filled("File SHA-256: {hash}", &[("hash", &hash)])])
    .permissions([
        PromptText::words("Show a panel of its own"),
        PromptText::listed("Run these commands on the document: {ids}", "ids", &commands),
    ]);
dialogs.open(prompt);
```

On `DialogResult::Ok`, install the file only when it still has the hash the question showed. When an automation client
asked for the install, call `asked_by_automation`: OK is then disabled. After each `DialogHost::run`,
`InstallPrompt::take_refused` says whether an automation client pressed OK.
