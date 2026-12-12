# Original MacPaint test pages

These monochrome pages are original work by the PhotoCraft historical import
contribution (Codex-assisted), licensed MIT OR Apache-2.0. Run `python generate.py`
to reproduce the inputs, expected packed bitmap and hash manifest. No external
artwork, editor presets or decoder implementation was used.

The pattern files contain the same asymmetric 576 × 720 page. `literal.mac` uses a
version-zero header and one literal packet per scanline. `mixed.pntg` uses a
version-two header with original custom pattern bytes, repeated and literal
packets, and no-op controls. The uncompressed `page.bitmap` was constructed before
encoding: 72 bytes per row, most significant bit first, one for black and zero for
white. It is an expected pixel oracle, not output from the reader under test.

`macbinary-i.bin`, `macbinary-ii.bin` and `macbinary-iii.bin` wrap `mixed.pntg`.
The II fixture also has a secondary header, resource fork and comment; III has
the `mBIN` signature and a resource fork. Python's standard-library
`binascii.crc_hqx` generates II/III header checksums independently of the reader.
`lighthouse.mac` is original procedural line art for visual import checks;
`lighthouse.bitmap` is its bitmap before encoding. The manifest binds every
input to its expected bitmap using SHA-256.

Sources:

- [Apple Technical Note PT24, October 1, 1988](https://developer.apple.com/library/archive/technotes/pt/pt_24.html):
  data fork, header, page size and separate PackBits rows.
- [Apple Technical Note TN1023](https://developer.apple.com/library/archive/technotes/tn/tn1023.html):
  PackBits literal, repeated-byte and no-op controls.
- [Inside Macintosh: Imaging with QuickDraw, Basic QuickDraw, page 2-9](https://developer.apple.com/library/archive/documentation/mac/pdf/Imaging_With_QuickDraw/Basic_QuickDraw.pdf):
  monochrome bit order and polarity.
- [MacBinary II standard](https://files.stairways.com/other/macbinaryii-standard-info.txt):
  header, fork lengths, alignment, secondary header, comment and CRC.
- [Microsoft MS-OXCMAIL MacBinary header](https://learn.microsoft.com/en-us/openspecs/exchange_server_protocols/ms-oxcmail/90912003-5717-442a-895a-5e4db60ceb38):
  MacBinary III signature and version fields.

These committed fixtures establish reproducible synthetic specification coverage.
Historical samples and external decoder comparisons are kept outside the repository;
no third-party artwork or decoder implementation is included here.
