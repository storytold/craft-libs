# craft-machine

Shared cutter capabilities, validation, encoding and send sessions for Craft apps. Look up a model in `DeviceRegistry`, prepare a `CutJob` and validate it against the selected capabilities. Encoding a job does not open a device. Sending it requires an explicit transport.

The default build includes dry runs, mock transports and transcript tests. Enable `serial`, `usb` or `bluetooth` for native device access. The browser example in `cutter-check.html` needs WebUSB and Web Bluetooth with `--cfg=web_sys_unstable_apis`.

The protocol encoders live in [craft-plotter](../plotter) and [craft-gcode](../gcode). See the [StencilCraft machine notes](https://github.com/storytold/stencilcraft/blob/main/docs/machine.md) for device and media table provenance, except for the Graphtec models below.

## Graphtec CE7000, CE8000, FC9000, FCX2000 and FCX4000

Values come from the maker's public user manuals and product pages (read 2026-12-25). None of these models has been tried on hardware.

| Models | Cut width × length (mm) | Loadable media width (mm) | Tools | Max. force | Panel force steps | Panel speeds (cm/s) |
|---|---|---|---|---|---|---|
| CE7000-40 / 60 / 130 / 160 | 375 / 603 / 1270 / 1524 × 50 000 | 484 / 712 / 1372 / 1626 | 1 | 450 gf | 1–38 | 1–10, then steps of 5, up to 60 / 64 / 71 / 71 |
| CE8000-40 / 60 / 130 | 375 / 603 / 1270 × 50 000 | 484 / 712 / 1372 | 1 | 450 gf | 1–38 | 1–10, then steps of 5, up to 64 / 64 / 71 |
| FC9000-75 / 100 / 140 / 160 | 762 / 1067 / 1372 / 1626 × 50 000 | 920 / 1224 / 1529 / 1850 | 1 (second holder optional) | 600 gf | 1–48 | 1–10, then listed steps up to 105 |
| FCX2000-60VC / 120VC / 180VC | 920 × 610 / 1200 / 1800 | 950 | 2 | 500 gf (tool 1), 1000 gf (tool 2) | 40 per tool | 1–10, then steps of 5, up to 40 |
| FCX4000-50ES / 60ES | 488 × 660, 660 × 976 | 536, 708 | 2 | 600 gf | 48 per tool | 1–10, then steps of 5, up to 75 |

For the flatbeds, "width" is the Y axis (along the Y bar) and "length" is the X axis, with the panel's coordinate rotation off, which is the factory setting.

The catalogue leaves these unset:

- **Force and speed ranges.** The panel values above are not GP-GL command parameters. Graphtec gives its GP-GL command reference only [on application](https://www.graphteccorp.com/support/sdk/), so the values the stream may send are not publicly documented for these models. The plain GP-GL stream sends no force and no tool selection.
- **USB ids and firmware strings.** No public source lists them for these models; [usb.ids](https://usb-ids.gowdy.us/usb.ids) has none of them under vendor `0b4d`.

Sources:

- CE7000: [user manual CE7000-UM-152](https://mygraphtec.jp/site_download/manual/CE7000-UM-152-ENG.pdf)
- CE8000: [user manual CE8000-UM-154](https://mygraphtec.jp/site_download/manual/ce8000/CE8000-UM-154-03-01-ENG_Protect.pdf), [product page](https://www.graphteccorp.com/cutting/ce8000/)
- FC9000: [user manual FC9000-UM-155](https://www.graphtecamerica.com/wp-content/uploads/2026/03/FC9000-UM-155-01-01-ENG_Protect-1.pdf), [product page](https://www.graphteccorp.com/cutting/fc9000/)
- FCX2000: [user manual FCX2000-UM-157](https://mygraphtec.jp/site_download/manual/fcx2000/FCX2000-UM-157-02-01-ENG_Protect.pdf), [product page](https://www.graphteccorp.com/cutting/fcx2000/)
- FCX4000: [user manual FCX4000-UM-156](https://mygraphtec.jp/site_download/manual/fcx4000/FCX4000-UM-156-02-01-ENG_Protect.pdf), [product page](https://www.graphteccorp.com/cutting/fcx4000/)
