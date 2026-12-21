# craft-checkpoint

Named float32 tensors out of PyTorch zip checkpoints (`torch.save` of a model's `state_dict`, or
of a training checkpoint that holds one under `"state_dict"`), without Python and without running
the file. From LightCraft, whose nonlocal match-filter raw denoiser loads its published weights
with it.

- `read_state_dict(path)` and `read_state_dict_from(reader)`: every contiguous float32 tensor of
  the state dict, by name, with its shape (outermost first) and its numbers in row-major order.
  Entries that are not tensors (numbers, strings, objects of other classes) are left out, and a
  successful load says nothing about which names a model needs: a caller that needs a complete
  model checks the names it expects.

The pickle in `data.pkl` is read by a data-only stack machine: it knows the opcodes of pickle
protocols 2 to 5, and the only calls it understands are `collections.OrderedDict()`,
`torch._utils._rebuild_tensor_v2` (and `_rebuild_tensor`), `_rebuild_parameter` and
`_rebuild_parameter_with_state`. Any other `_rebuild` call of a `torch` module refuses the file, so a tensor it
cannot make is never left out while the others load. Every other
name it meets is an opaque value nothing reads, and an opcode outside that set refuses the file.
Storages are named by their persistent ids and read from exactly `<root>/data/<key>`. The archive
is read through `craft-zip`.

Refused: half, double and integer tensors; tensors that are not contiguous or reach past their
storage, or that carry flags such as negation; a parameter whose saved state sets `data`; a tensor given a saved state at all
(`torch.save` writes none, and Python reads one by position, where it can be new numbers), or with items set on it or on its storage; a
tensor or parameter rebuild with arguments it cannot use, and tensors made any other way (such as a tensor with Python
attributes, `torch._tensor._rebuild_from_type_v2`, or a quantized one); strings that are not UTF-8; checkpoints whose `byteorder` record is not `little`;
archives with no `data.pkl`, more than one, or a file listed twice; a storage declared twice with two types or lengths; a file the
reader reads whose bytes do not match its CRC-32 checksum. It reads only `data.pkl`, the `byteorder` record when there is one, and
the storages of tensors that have elements, so those are the files whose checksums it checks: the rest of the archive is not read or
verified. A checkpoint saved after `torch.serialization.set_crc32_options(False)`, which writes no checksums and which `torch.load`
still reads, is refused the same way: a caller that writes its own checkpoints leaves checksums on.

A checkpoint without a `byteorder` record is read as little-endian: the reader cannot tell the
byte order of such a file itself. A tensor with no elements reads nothing, wherever its offset is. A key set twice in a dictionary keeps its last value, as in Python.

Format sources: CPython's `Lib/pickletools.py` protocol descriptions, PEP 307 and PEP 3154 for the
pickle opcodes; PyTorch's documentation of the `torch.save` zip format for the layout.

Which model the tensors belong to, whether its terms allow using them, and where it runs stay with
the application.

## Limits

| Limit | Value |
| --- | --- |
| The pickle (`data.pkl`) | 64 MiB |
| All storages read, and all tensors made | 1 GiB |
| Files in the archive; bytes of its list of files | 65,535; 1 MiB |
| Opcodes run | 20,000,000 |
| Stack entries; memo entries; container items | 1,048,576; 4,194,304; 16,777,216 |
| Memory set aside for dictionaries and lists, what their items hold, and tuples | 256 MiB |
| Bytes copied by memo references and `DUP` | 256 MiB |
| Tuple nesting; tensor dimensions | 32; 8 |
