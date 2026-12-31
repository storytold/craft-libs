craft-tablet
============

Pen input from a drawing tablet that the windowing library drops, on Linux (X11, Xwayland and native Wayland), macOS,
Windows (Windows Ink and WinTab) and the browser (WebAssembly).

On X11 and Xwayland, winit reports the pen as a plain mouse. `spawn_pen` reads XInput2 raw events on a second, pure-Rust
X connection (no libxcb) in a thread of its own and reports each pen event as a `Sample` (pressure 0..=1, tilt and
barrel rotation in radians, an airbrush's finger wheel, and whether the eraser end is in use), or `None` when another
pointer moves. `spawn` reports the pressure alone. `pen` is the pure mapping from XInput2 valuators to samples, and `xi`
the one to pressure alone. Under Xwayland a pen reads no rotation and no wheel, since Xwayland sends both summed on one
valuator.

A numeric rotation of zero can mean either a real reading or an axis the producer did not supply. The additive
`Reading` envelope keeps `Sample` unchanged and carries `rotation_available`: `Some(true)` for a valid reading,
including zero, `Some(false)` for known missing/invalid input, and `None` when the producer cannot establish it.
Use `spawn_readings`, the native monitors' `install_readings`, `wintab::poll_readings`, or
`WaylandPointer::drain_readings` for paired updates. The egui adapter exposes the same pair through
`Options::reading_sink` and `Tablet::reading`; lifting preserves its evidence and another pointer clears it.
Windows Ink uses each frame's mask, WinTab uses that context's orientation axis, and X11/Wayland use actual
rotation events scoped to the device/tool. AppKit exposes no capability bit: zero alone stays unknown, while
an observed finite nonzero angle establishes rotation for that device's current proximity visit. Legacy
sample-only entry points retain their numeric values and event ordering.

A native Wayland window gets no tablet input through X, so an app starts the X reader only for an X11 or Xwayland
window. For a native Wayland window, `spawn_wayland_pen` binds the tablet v2 protocol on the window's own connection
and reports a `wayland::PenEvent` for each frame of a tool over one of the app's surfaces: the `Sample`, whether the
surface is the window's and its id, the position in the surface's logical coordinates, whether the tool is in contact,
and the stylus buttons held. Once it runs, the compositor stops moving the app's pointer with the pen on every surface
of the connection, so the app takes the pen's position, contact and buttons from these events. Client-side
decorations that the windowing library draws on subsurfaces of its own then do not respond to the pen. Dropping the
returned `WaylandPen` stops the reader. Each update carries the tool's protocol id, so an app can follow two tools at
once. The Wayland reader is behind the `wayland` feature, which links libwayland-client; without it
`spawn_wayland_pen` returns `Error::Unavailable` and the X reader builds without Wayland development files.

`spawn_wayland_pointer` reads the same events as ordered pointer actions instead of per-frame state: moves with their
`Sample`, presses, releases and leaves, so a tap within one frame still arrives as a press and a release. The app takes
them with `WaylandPointer::drain` after `wake` runs, and chooses the pen's cursor with `WaylandPointer::set_cursor`.

`spawn`, `spawn_pen`, `spawn_wayland_pen` and `spawn_wayland_pointer` are Linux only: elsewhere they return
`Error::Unsupported`.

On macOS and Windows the windowing library drops some of the pen's fields, and the crate has readers of its own:

- macOS: `macos::Monitor` installs an AppKit local event monitor, on the main thread, that reads the tablet fields of
  each `NSEvent` before the windowing library handles it, and reports a `Sample` for pen events and `None` for a
  mouse, a puck, or the pen leaving. A panic in the callback is caught.
- Windows Ink: `windows_ink::Monitor` installs message hooks on the UI thread that read each pen message's
  `POINTER_PEN_INFO`, with every frame the system coalesced into it. `Monitor::install_with` reports a `Sample` per
  frame (pressure, tilt and rotation where the pen reports them), oldest first, and `None` when another pointer or a
  real mouse takes over or the pen leaves. `windows_ink::is_barrel_button_down`, `take_barrel`, `pen_end` and
  `take_pen_end` report the barrel button, its quick clicks, and whether the tip or the eraser end is in use
  (`PEN_FLAG_INVERTED`; `PEN_FLAG_ERASER` alone is an eraser button). A thread has one live monitor: a second `install`
  there returns an error and leaves the first one working.
- WinTab, behind the `wintab` feature (`craft/tablet-wintab` in the facade): for tablets whose driver has Windows Ink
  turned off, `wintab::install` opens a WinTab context on the app's window and `wintab::poll`, called once per frame on
  the same thread, reports a `Sample` for each queued packet of a pen and `None` once the pen leaves, or once
  a tablet mouse or puck moves while the pen is not pressing. The WinTab proximity messages reach it through the
  Windows Ink hooks, so the UI thread runs `windows_ink::Monitor` as well.
- Browser, behind the `web` feature (`craft/tablet-web` in the facade): eframe's egui events carry no pen pressure, so
  on wasm32 `web::install` listens to a canvas's pointer events (and, for moves, releases and cancels, those of the
  canvas's document, so a pen dragged off the canvas keeps reporting) and `web::take`, called once per frame, gives the
  latest pressure of a pen's press. `web::PenPressure` is the pure mapping from pointer events (`pointer_type`, `Phase` and
  pressure) to that pressure; it builds and is tested on every platform.

With the `egui` feature, `egui::Tablet` starts the reader that fits an egui app's main window and, from
`raw_input_hook`, gives each frame the pen's pressure (`egui::pen_force`), on native Wayland (with the `wayland`
feature as well) the pen's moves and presses as pointer input, and every sample to an optional callback.
In a browser (wasm32), `egui::Tablet::start_web` listens to the page canvas's pointer events and, for moves, releases
and cancels, to those of its document (`web`), whose `PointerEvent.pressure` eframe's egui events leave out, and gives
each frame the pen's pressure while it touches the canvas, as on the other platforms.

The macOS and WinTab readers report the same `Sample` type as the X11 reader, with tilt and rotation in radians
(rotation −π..=π) and `wheel: None`.
The `unsafe` platform calls they need are in `craft-appkit`, `craft-win32` and, for WinTab, the `wintab` crate; `appkit`
and `windows_ink` are pure mappings that build and are tested on every platform.

```no_run
craft_tablet::spawn("my-app-tablet", |pressure| println!("pen: {pressure:?}"), || println!("X closed"))
    .unwrap_or_else(|e| eprintln!("no tablet pressure: {e}"));
```
