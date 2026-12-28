# ArtCraft repository descriptors

Copies of what getartcraft.com serves, so a repository setup trusts nothing fetched at install
time. Fetched on 2026-12-22; update them together when the server's change.

| File | Served at |
| --- | --- |
| `artcraft.asc` | https://getartcraft.com/keys/artcraft.asc (ArtCraft Linux Release Signing Key, `2B76741B414AAD6CD33E631213A005C0B9D7C3ED`) |
| `artcraft.gpg.b64` | base64 of https://getartcraft.com/keys/artcraft.gpg (the same key as a binary keyring, for apt) |
| `artcraft.sources` | https://getartcraft.com/apt/artcraft.sources |
| `artcraft.repo` | https://getartcraft.com/rpm/artcraft.repo with `gpgkey` pointed at the installed copy of the embedded key |
| `artcraft.conf` | https://getartcraft.com/arch/artcraft.conf |
| `artcraft-oci.flatpakrepo` | https://getartcraft.com/artcraft-oci.flatpakrepo |

`setup.sh` and `flatpak-system.sh` are the root scripts `repo.rs` builds from them.
`repo::tests` checks the key's fingerprint and that no file breaks the scripts' quoting.
