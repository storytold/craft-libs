# 3D mouse navigation

The crate routes 3D mouse input to 2D views, 3D cameras and scrollable UI.
The native reader supports macOS, Windows and Linux. Other targets can use the portable
motion and scrolling code with their own input source.
The optional `ndof` feature exposes the reader as `craft::ndof`.
The host owns its document, camera, preferences, hit testing and button commands. This crate
owns input timing, the common axis mapping and delivery of scrolls to egui viewports.

## Host integration

1. On Windows, macOS and Linux, open one `craft_ndof::Client` on the event loop thread with the
   application's name and four-byte bundle signature. Only macOS uses the signature.
   Keep the client until shutdown. A missing driver leaves the normal input path available.
2. Once per root frame, call `Client::frame` with the egui context, current target and a
   function returning the focused editable field's rectangle in the current viewport.
   Use `Canvas` with a stable ID unique to the active view. For a window, panel or popup,
   provide the owner ID and bounds. Use `Scroll` for Craft UI lists. Each step ends
   its wheel gesture so the next step follows the pointer even between lists in one
   panel. Use `EguiScroll` for an egui scroll area that reads point movements.
   Spatial hosts and egui scroll areas start at the 1% pan threshold. Craft UI lists
   in 2D hosts keep their 4.5% threshold. Both paths preserve fractional movement
   and the same full-speed rate. Pass `None` during conflicting gestures and
   file pickers. Losing focus or changing targets clears held motion.
3. Handle button edges in any returned `Step`. Apply `Step::view` about the view center.
   Slide moves the artwork horizontally, lift moves it up and pulling brings it closer.
   A twist turns the view when enabled. Tilt is ignored. Both speed arguments default
   to 100 percent in the hosts and clamp to 10–250 percent.
4. A scroll target consumes the step even at a list boundary. The input hook delivers
   fractional point deltas only in the destination viewport. Pointer motion within
   the same region can continue the gesture across labels and fields. A physical
   scroll, key, click or focused field under the pointer takes priority.

## Object navigation

For a host with a 3D camera, use `Client::open_spatial` instead of `Client::open`.
Its callback receives button masks and device changes, including when the settings
window owns the pointer. Keep callbacks brief and send any UI work to the main thread.
Handle button edges once, either in the callback or through `Step::pressed`.

`Step::motion` contains right, down, pull and twist. `Step::tilt_roll` contains the
other two rotation axes. The values are integrated over the frame. The host applies
its own camera basis, speed and plane constraints. Use separate target IDs for
drafting and orbiting. Release any locked pivot when input stops or the owner changes.

## Windows

The reader uses the Rust [hidapi Windows backend](https://docs.rs/hidapi/2.6.7/hidapi/)
to listen to multi-axis HID controllers from 3Dconnexion and Logitech. A worker waits
for a matching controller and reconnects after a read failure. It accepts combined and
split motion packets and up to 32 buttons. Stale translation or rotation stops even
when the other half continues to report. It does not install drivers, change profiles
or generate system input. Leave 3DxWare running if installed. Sensitivity and twist
settings are applied in the host.

When a controller is connected and the app has focus, the reader opens an optional
[Windows driver automation connection](https://forum.3dconnexion.com/viewtopic.php?t=53727).
This tells the [driver about native input](https://forum.3dconnexion.com/viewtopic.php?t=40644)
so cap motion need not produce additional mouse-wheel input. The connection stays on
the event loop thread while a panel or dialog has focus. The client releases it on focus
loss or disconnection. HID supplies all motion, and ordinary mouse-wheel events pass
through unchanged.

This legacy interface is deprecated. Without it, HID navigation remains available,
but a driver configured to emulate a wheel may also send scroll events.

The initial device ID can be zero during discovery. Use the device callback to observe
connection changes. The reader starts at factory zero so that controllers that are
silent at rest work immediately. CADCraft can request a new rest position with
`Client::calibrate`. Release the cap during this operation. Calibration is local to
the current connection.

Run `cargo test --locked -p craft-ndof` on Windows for motion, button, calibration
and routing tests.

## Linux

Install `spacenavd` and start the host while the service is running. The client reads the
native motion and button stream from `/run/spnav.sock` using a Unix socket. It requires
no client library, raw device permissions or changes to the daemon configuration.
If no service is listening at startup, opening the client returns `None`. An established
client clears held input on connection loss and retries once a second.

SpaceNav reports right, up and away as positive X, Y and Z. The reader converts motion
to the common desktop axes and range. A connection alone does not identify
hardware. The first motion or button report signals a device and `Client::device` returns
zero. The host checks focus before applying motion. Hosts that use the separate button
callback must also check focus before executing commands.

Run `cargo test --locked -p craft-ndof` for socket framing, button, motion and routing tests.

## macOS

The optional `ndof` feature of `craft-appkit` loads the 3Dconnexion client framework from
`/Library/Frameworks` and copies reports before returning from the callback. The app
does not install or stop a driver. No SDK or service is bundled. Each bundle may need
a 3DxWare application profile assigning the three translation axes to 3D Mouse actions.
Check registration with `RUST_LOG=warn,craft_ndof=info`. Registration does not query a
hardware ID, so `Client::device` returns zero. An arrival event or the first motion or
button report confirms a device. A hardened host must be able to load the separately
signed framework. Signing policy belongs to the host.

The vendor describes [registration](https://forum.3dconnexion.com/viewtopic.php?t=799),
[foreground client selection](https://forum.3dconnexion.com/viewtopic.php?t=34846),
[buttons](https://forum.3dconnexion.com/viewtopic.php?t=19371) and
[cleanup](https://forum.3dconnexion.com/viewtopic.php?t=4251). The macOS binding is
experimental. These references leave the exact callback declarations, report layout and
callback lifetime during shutdown open for review.

Run `cargo test --locked -p craft-ndof -p craft-appkit --features craft-appkit/ndof`.
The simulated input tests run without a controller. Check actual navigation, focus changes
and panel scrolling in each host with a device.
