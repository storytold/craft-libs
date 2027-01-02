# Shared runtime dependencies

The runtime uses unmodified crates.io WinSafe 0.0.29 (MIT), Rodrigo Cesar de Freitas Dias, https://crates.io/crates/winsafe/0.0.29 . Its original notice is retained in `vendor/winsafe-LICENSE.md`. Additional wrappers live in `../win32/src/vba.rs`; the former community SDK fork is not an active dependency.

| Dependency | Original source | Declared licence | Treatment |
| --- | --- | --- | --- |
| cfb 0.15.0 | https://github.com/mdsteele/rust-cfb | MIT | Unmodified dependency; notices in `licenses/cfb-0.15.0/` |
| encoding_rs 0.8.42 | https://github.com/hsivonen/encoding_rs | (Apache-2.0 OR MIT) AND BSD-3-Clause | Unmodified dependency; notices in `licenses/encoding_rs-0.8.42/` |
| rust_decimal 1.39.0 | https://github.com/paupino/rust-decimal | MIT | Unmodified dependency; notices in `licenses/rust_decimal-1.39.0/` |
| chrono 0.4.45 | https://github.com/chronotope/chrono | MIT OR Apache-2.0 | Unmodified dependency; notices in `licenses/chrono-0.4.45/` |

Original transitive notices from the standalone runtime remain in `licenses/`; no source licence was changed by the move.
