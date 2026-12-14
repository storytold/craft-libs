# Original deterministic bzip2 fixtures

These inputs were authored for this repository, not copied from the omitted
upstream samples. They are licensed MIT OR Apache-2.0 with the vendored crate.
No third-party documents or assets are included. `receipt.json` records the
plaintext and compressed hashes and generator version.

Regenerate all six files with Python's standard-library bzip2 encoder:

```python
from pathlib import Path
import bz2

fixtures = Path("vendor/bzip2-rs/tests/fixtures")
data = {
    "text": b"Craft bzip2 test stream.\n" * 64,
    "two-blocks": bytes(range(256)) * 600,
    "runs": b"".join(bytes([i]) * 300 for i in range(64)),
}
for name, plain in data.items():
    (fixtures / (name + ".ref")).write_bytes(plain)
    (fixtures / (name + ".bz2")).write_bytes(bz2.compress(plain, compresslevel=1))
```

`text` exercises a single block and the executable low-level decoder example.
`two-blocks` has 153600 bytes without repeated adjacent bytes and therefore
crosses the level-1 block boundary; the block test reads two blocks.
`runs` exercises expansion of long repeated-byte runs in a single block.
The block tests still compare every output byte with the reference input.
