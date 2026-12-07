craft-tablet
============

Pen input from a drawing tablet on X11 and Xwayland, where winit reports the pen as a plain mouse.
`spawn_pen` reads XInput2 raw events on a second, pure-Rust X connection (no libxcb) in a thread of
its own and reports each pen event as a `Sample` (pressure 0..=1, tilt and barrel rotation in
radians, an airbrush's finger wheel, and whether the eraser end is in use), or `None` when another
pointer moves. `spawn` reports the pressure alone. `pen` is the pure mapping from XInput2
valuators to samples, and `xi` the one to pressure alone. Under Xwayland a pen reads no rotation
and no wheel, since Xwayland sends both summed on one valuator.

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

Linux only: elsewhere `spawn`, `spawn_pen` and `spawn_wayland_pen` return `Error::Unsupported`.

```no_run
craft_tablet::spawn("my-app-tablet", |pressure| println!("pen: {pressure:?}"), || println!("X closed"))
    .unwrap_or_else(|e| eprintln!("no tablet pressure: {e}"));
```
