craft-tablet
============

Pen input from a drawing tablet on X11 and Xwayland, where winit reports the pen as a plain mouse.
`spawn_pen` reads XInput2 raw events on a second, pure-Rust X connection (no libxcb) in a thread of
its own and reports each pen event as a `Sample` (pressure 0..=1, tilt and barrel rotation in
radians, an airbrush's finger wheel, and whether the eraser end is in use), or `None` when another
pointer moves. `spawn` reports the pressure alone. `pen` is the pure mapping from XInput2
valuators to samples, and `xi` the one to pressure alone. Under Xwayland a pen reads no rotation
and no wheel, since Xwayland sends both summed on one valuator.

Linux only: elsewhere `spawn` and `spawn_pen` return `Error::Unsupported`. A native Wayland window gets no tablet
input through X, so an app starts the reader only for an X11 or Xwayland window.

```no_run
craft_tablet::spawn("my-app-tablet", |pressure| println!("pen: {pressure:?}"), || println!("X closed"))
    .unwrap_or_else(|e| eprintln!("no tablet pressure: {e}"));
```
