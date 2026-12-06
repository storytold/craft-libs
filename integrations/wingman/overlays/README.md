# Verifying the native editor integrations

The only native source patch for an editor is [`editors/<app>/native.patch`](../editors/), next to its panel, command bindings and guides. The source projector embeds that patch at compile time and applies it in memory. It keeps local edits outside the changed hunks and fails with the path if the context is missing or ambiguous. Cargo uses the app's actual manifests and lockfile, not an overlay. Neither Git nor this directory's Python script is needed to compile an app.

[`apps.json`](apps.json) records the immutable upstream commit (`base`), original integrated commit in the corresponding CommanderTurtle app fork (`feature`), and SHA-256 of each editor's patch. From this directory, verify the captures with Git and Python 3:

```sh
python -I capture.py /path/to/parent/of/the/eight/app/repos
```

The check applies each patch to a temporary Git index and object store, then compares changed paths, blob IDs and file modes to the pinned feature commit. It also checks the original bytes of the three assets below. No host working tree, index, ref or configuration is changed. To regenerate patches from revised historical inputs, review the commits and path selection first; use `--write` and review the resulting patches and hashes. An unknown input is an error.

Three assets are stored once, outside the patches:

- [GridCraft's Windows resource](../all/source/assets/artcraft-ai.ico) is original artwork by CommanderTurtle (MIT OR Apache-2.0). The source projector supplies it in the build directory and adapts the build-script references to use that path. The ordinary and nightly host icons continue to use the real app directory.
- [SoundCraft's example score](../editors/soundcraft/examples/windowlight.muz) and [score profile](../editors/soundcraft/docs/muz-profile.md) are embedded directly by the shared editor code. They are not generated or copied into the host. The score is original work by the SoundCraft contributors (MIT OR Apache-2.0).

Source and assets retain the original app licences. When distributing binaries, include the appropriate app, dependency and [shared Wingman notices](../all/runtime/NOTICE); the historical captures are not distribution packages.
