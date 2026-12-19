# crane-cargo

crane-cargo is a Nix library on top of [crane](https://github.com/ipetkov/crane) and a command for the dev shell. A project flake calls `mkRustWorkspace` once and gets its checks, and `crane-cargo` stands in for `cargo test`, `build`, `clippy`, `doc`, `llvm-cov` and `tarpaulin` while crane builds in the Nix sandbox.

Documentation: <https://j-brn.github.io/crane-cargo/>

## Tests

`nix flake check` builds the library's checks and the scenario checks over `tests/fixture`; it needs import-from-derivation. `nix flake check` in `tests/toolchains` builds the fixture with a fenix and a rust-overlay toolchain. The acceptance tests are ignored by default; run them in the dev shell with `cargo nextest run --run-ignored all`. `nix build .#docs` builds the book.

Builds on aarch64-linux and darwin are not tested.

## Licence

MIT, see [LICENSE](LICENSE).
