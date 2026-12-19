# Introduction

crane-cargo is a Nix library on top of [crane](https://github.com/ipetkov/crane) and a command for the dev shell.

- A project flake calls `mkRustWorkspace` once and gets its checks.
- The command `crane-cargo` stands in for `cargo test`, `build`, `clippy`, `doc`, `llvm-cov` and `tarpaulin`. It takes the same arguments and puts binaries, documentation and coverage reports where cargo would, and runs the work through crane in the Nix sandbox.
- Compiled crates live in the store, so worktrees of one project share them instead of each filling its own `target/`.

The library takes the caller's `craneLib`, so it works with fenix, rust-overlay or the rustc from nixpkgs.
