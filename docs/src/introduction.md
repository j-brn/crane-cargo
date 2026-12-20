# Introduction

crane-cargo is a Nix library on top of [crane](https://github.com/ipetkov/crane) and a command for the dev shell.

- A project flake calls `mkRustWorkspace` once and gets its checks.
- The command `crane-cargo` stands in for `cargo test`, `build`, `run`, `check`, `clippy`, `doc`, `llvm-cov` and `tarpaulin`. It takes the same arguments and puts binaries, documentation and coverage reports where cargo would, and runs the work through crane in the Nix sandbox.
- Under the name `cargo` it can replace cargo in a dev shell; see [Getting started](getting-started.md#the-cargo-wrapper).
- Compiled crates live in the store, so worktrees of one project share them instead of each filling its own `target/`.

The library takes the caller's `craneLib`, so it works with fenix, rust-overlay or the rustc from nixpkgs.

## Why

Cargo keeps compiled crates in `target/`, one per checkout. Several worktrees of one project each hold a copy of every dependency and compile the same code again. The flake's checks cannot use any of it and compile everything once more in the sandbox.

crane keeps its results in the Nix store, where every worktree can reach them, but it compiles the whole workspace again after each source change. That is too slow for the loop of editing and testing.

A `crane-cargo` call inherits a compiled workspace from the store, the [workspace base](bases-and-the-guard.md), and compiles only what changed since then, which makes the store fast enough for that loop. Worktrees share one set of compiled crates, and the command does not run again what `nix flake check` has already built.
