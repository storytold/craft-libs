# craft-barcode

Code 128 and QR Code symbols made from text, as geometry on a grid of equal modules. The crate draws nothing and picks
no unit: an app turns the bars or modules into its own shapes at the size it wants. It builds for
`wasm32-unknown-unknown`.

```rust
use craft_barcode::{Correction, code128, qr};

let line = code128("LOT-004217")?; // line.bars(), line.width()
let square = qr("https://example.org", Correction::Medium)?; // square.runs(), square.size()
```

- The quiet zone is part of the reported size: 10 modules left and right of a Code 128 symbol, 4 modules around a
  QR Code.
- A Code 128 symbol has widths only, so the app chooses the bar height. The modules of a QR Code are square.
- Code 128 takes any ASCII character, up to `CODE128_MAX_CHARS` (128). It uses code sets A, B and C. Characters outside
  ASCII, the FNC functions and GS1-128 are not supported.
- A QR Code stores text as UTF-8 bytes (or in the digit or upper case modes) without a declaration of the encoding, so
  a reader that assumes another one shows non-ASCII characters wrongly.
- Text a symbol cannot carry is an `Error` that says why.

## Sources

Code 128 (ISO/IEC 15417) is written from the public description at
<https://en.wikipedia.org/w/index.php?title=Code_128&oldid=1380899430>. QR Code symbols (ISO/IEC 18004) are built by
[`qrcodegen`](https://crates.io/crates/qrcodegen) by Project Nayuki (MIT); the quiet zone width is from
<https://www.qrcode.com/en/howto/code.html>. QR Code is a registered trademark of
DENSO WAVE INCORPORATED (<https://www.qrcode.com/en/faq.html>).

Licensed under MIT OR Apache-2.0.
