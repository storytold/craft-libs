# Verifying the native editor integrations

Each editor has [one patch bearing its name](../editors/), next to its panel, command bindings and guides. The host crate embeds it so vendored builds do not reach outside the package. The source projector applies only the changes for the package being compiled. Cargo uses the app's actual manifests and lockfile. Normal builds need neither Git nor Python for projection.

[`apps.json`](apps.json) records the immutable upstream commit (`base`), original integrated commit in the corresponding CommanderTurtle app fork (`feature`), and SHA-256 of each editor's patch. From this directory, verify the captures with Git and Python 3:

```sh
python -I capture.py /path/to/parent/of/the/eight/app/repos
```

The check reconstructs each original capture, verifies its digest and Git tree against the two pinned commits in a private index, and verifies the three assets below. When the maintained integration changes, record its new `integration_sha256` separately; do not change the historical digest. The verifier never overwrites a maintained patch.

To check current editor sources after merging upstream, run from the craft-libs root:

```sh
WINGMAN_EDITORS_DIR=/path/to/editor/repos cargo test -p craft-wingman-source current_editor_bridges -- --ignored --nocapture
```

This applies the production matcher to every tracked host bridge and checks that its crate preamble survives. It does not launch or modify the editors.

Three assets are stored once, outside the patches:

- [GridCraft's Windows resource](../all/source/assets/artcraft-ai.ico) is original artwork by CommanderTurtle (MIT OR Apache-2.0). The source projector supplies it in the build directory and adapts the build-script references to use that path. The ordinary and nightly host icons continue to use the real app directory.
- [SoundCraft's example score](../editors/soundcraft/examples/windowlight.muz) and [score profile](../editors/soundcraft/docs/muz-profile.md) are embedded directly by the shared editor code. They are not generated or copied into the host. The score is original work by the SoundCraft contributors (MIT OR Apache-2.0).

Source and assets retain the original app licences. When distributing binaries, include the appropriate app, dependency and [shared Wingman notices](../all/runtime/NOTICE); the historical captures are not distribution packages.
