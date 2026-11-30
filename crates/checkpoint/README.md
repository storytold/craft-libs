# craft-checkpoint

Named float32 tensors out of PyTorch zip checkpoints (`torch.save` of a model's `state_dict`, or
of a training checkpoint that holds one under `"state_dict"`), without Python and without running
the file. From LightCraft, whose nonlocal match-filter raw denoiser loads its published weights
with it.

- `read_state_dict(path)` and `read_state_dict_from(reader)`: every contiguous float32 tensor of
  the state dict, by name, with its shape (outermost first) and its numbers in row-major order.

The pickle in `data.pkl` is read by a data-only stack machine: it knows the opcodes of pickle
protocols 2 to 5, and the only calls it understands are `collections.OrderedDict()`,
`torch._utils._rebuild_tensor_v2` (and `_rebuild_tensor`) and `_rebuild_parameter`. Every other
name it meets is an opaque value nothing reads, and an opcode outside that set refuses the file.
Storages are named by their persistent ids and read from exactly `<root>/data/<key>`. The archive
is read through `craft-zip`.

Refused: half, double and integer tensors; tensors that are not contiguous or reach past their
storage; big-endian checkpoints; archives with no `data.pkl`, more than one, or a file listed
twice.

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
| Bytes copied by memo references and `DUP` | 256 MiB |
| Tuple nesting; tensor dimensions | 32; 8 |
