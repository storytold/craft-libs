# craft-machine

Shared cutter capabilities, validation, encoding and send sessions for Craft apps. Look up a model in `DeviceRegistry`, prepare a `CutJob` and validate it against the selected capabilities. Encoding a job does not open a device. Sending it requires an explicit transport.

The default build includes dry runs, mock transports and transcript tests. Enable `serial`, `usb` or `bluetooth` for native device access. The browser example in `cutter-check.html` needs WebUSB and Web Bluetooth with `--cfg=web_sys_unstable_apis`.

The protocol encoders live in [craft-plotter](../plotter) and [craft-gcode](../gcode). See the [StencilCraft machine notes](https://github.com/storytold/stencilcraft/blob/main/docs/machine.md) for device and media table provenance.
