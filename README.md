# crane-cargo

crane-cargo is a Nix library on top of [crane](https://github.com/ipetkov/crane) and a command for the dev shell. A project flake calls `mkRustWorkspace` once and gets its checks, and `crane-cargo` stands in for `cargo test`, `build`, `run`, `check`, `clippy`, `doc`, `llvm-cov` and `tarpaulin` while crane builds in the Nix sandbox.

Documentation: <https://j-brn.github.io/crane-cargo/>

## Why

Cargo keeps compiled crates in `target/`, one per checkout. Several worktrees of one project each hold a copy of every dependency and compile the same code again. The flake's checks cannot use any of it and compile everything once more in the sandbox.

crane keeps its results in the Nix store, where every worktree can reach them, but it compiles the whole workspace again after each source change. That is too slow for the loop of editing and testing.

A `crane-cargo` call inherits a compiled workspace from the store and compiles only what changed since then, which makes the store fast enough for that loop. Worktrees share one set of compiled crates, and the command does not run again what `nix flake check` has already built.

## Tests

`nix flake check` builds the library's checks and the scenario checks over `tests/fixture`; it needs import-from-derivation. `nix flake check` in `tests/toolchains` builds the fixture with a fenix and a rust-overlay toolchain. The acceptance tests are ignored by default; run them in the dev shell with `cargo nextest run --run-ignored all`. `nix build .#docs` builds the book.

Builds on aarch64-linux and darwin are not tested.

## Licence

MIT, see [LICENSE](LICENSE).
