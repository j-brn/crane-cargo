# crane-cargo

crane-cargo is a Nix library on top of [crane](https://github.com/ipetkov/crane) and a command for the dev shell. A project flake calls `mkRustWorkspace` once and gets its checks. The command `crane-cargo` stands in for `cargo test`, `build`, `clippy`, `doc`, `llvm-cov` and `tarpaulin`: it takes the same arguments and puts binaries, documentation and coverage reports where cargo would, but the work runs through crane in the Nix sandbox. Compiled crates live in the store, so worktrees of one project share them instead of each filling its own `target/`.

The library takes the caller's `craneLib`, so it works with fenix, rust-overlay or the rustc from nixpkgs.

## Adopting it

```nix
{
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    crane.url = "github:ipetkov/crane";
    crane-cargo = {
      url = "github:<owner>/crane-cargo";
      inputs.nixpkgs.follows = "nixpkgs";
      inputs.crane.follows = "crane";
    };
  };

  outputs = { nixpkgs, crane, crane-cargo, ... }:
    let
      pkgs = nixpkgs.legacyPackages.x86_64-linux;
      workspace = crane-cargo.lib.mkRustWorkspace {
        craneLib = crane.mkLib pkgs;
        src = ./.;
      };
    in
    {
      checks.x86_64-linux = { inherit (workspace.checks) clippy fmt nextest; };
      legacyPackages.x86_64-linux.crane-cargo = { inherit (workspace) plan bases; };
      devShells.x86_64-linux.default = pkgs.mkShell {
        packages = [ workspace.cli pkgs.cargo pkgs.git pkgs.nix ];
      };
    };
}
```

The command reads `plan` and `bases` from exactly `legacyPackages.<system>.crane-cargo`. It needs a git repository, the project's flake in the working directory, and `nix` with flakes, `git` and `cargo` on the `PATH`.

Arguments of `mkRustWorkspace`:

| Argument | Meaning |
| --- | --- |
| `craneLib` | The caller's crane library, with the project's toolchain. |
| `src` | The source of the build. |
| `testSrc` | The source of the test runs; defaults to `src`. |
| `sourceRoot` | Where the root of `src` lies in the repository; defaults to the repository root. |
| `commonArgs` | Crane attributes for every builder. Its `cargoExtraArgs` follows `--locked`. |
| `checkArgs` | Crane attributes for the test and coverage runs only. |
| `advisory-db` | The RustSec advisory database, read by the `audit` check. |
| `defaultArgs` | Per check, the cargo arguments used when a call gives none. |
| `overrides` | Per check, other crane attributes, merged last. They cannot set argument attributes. |
| `checkProfile` | The cargo profile of the checks; defaults to `"dev"`. `package` always builds in release. |

The result:

- `checks`: `deps`, `package`, `clippy`, `fmt`, `testBuild`, `nextest`, `doctest`. Expose the ones you want. `doctest` fails in a workspace without a library target.
- `optionalChecks`: `doc`, `llvmCov`, `tarpaulin`, `audit`, `deny`, `taploFmt`. Merge the ones you want into your checks:

  ```nix
  checks = ws.checks // { inherit (ws.optionalChecks) doc audit deny; };
  ```

- `plan` and `bases`: functions the command evaluates.
- `cli`: the `crane-cargo` binary.

## The command

```
crane-cargo test   [--base <rev>] [--changed] [--rerun] [--add-untracked] [cargo nextest args]
crane-cargo clippy [--base <rev>] [--rerun] [--add-untracked] [cargo clippy args]
crane-cargo build  [--base <rev>] [--add-untracked] [cargo build args]
crane-cargo doc       [--add-untracked] [cargo doc args]
crane-cargo llvm-cov  [--add-untracked] [nextest] [cargo llvm-cov args]
crane-cargo tarpaulin [--add-untracked] [cargo tarpaulin args]
```

The flags of the command itself go before the first cargo argument:

- `--base <rev>` starts from the compiled workspace of that revision instead of from the compiled dependencies.
- `--changed` tests only the members changed since the `--base` revision, or since `HEAD`, and the members that depend on them.
- `--rerun` runs again although the result is cached.
- `--add-untracked` runs `git add -N` on untracked files the build may read. Without it the command refuses and lists them.

Everything else goes to cargo and replaces the check's default arguments. `--release` and `--profile <name>` choose the profile.

What each subcommand leaves behind:

- `test` and `clippy` cache a pass in the store. A repeated call prints `cached pass`. A call that needs a run another call is building waits for it.
- `build` copies executables and `cdylib` and `staticlib` files into `<target directory>/<profile directory>/`.
- `doc` replaces `<target directory>/doc`. It always passes `--no-deps`.
- `llvm-cov` replaces `<target directory>/llvm-cov` with `lcov.info`, `html/` and `summary.txt`, and prints the summary. A leading `nextest` runs the tests with cargo-nextest. Paths in `lcov.info` are relative to the workspace root.
- `tarpaulin` replaces `<target directory>/tarpaulin` with `cobertura.xml` and `tarpaulin-report.html`. It runs on x86_64-linux only.

`crane-cargo <subcommand> --help` lists the flags.

## Coverage tools

cargo-llvm-cov needs `llvm-cov` and `llvm-profdata`. With rust-overlay, add the `llvm-tools` component:

```nix
craneLib = (crane.mkLib pkgs).overrideToolchain (
  p: p.rust-bin.stable.latest.minimal.override { extensions = [ "llvm-tools" ]; }
);
```

With fenix:

```nix
craneLib = (crane.mkLib pkgs).overrideToolchain (
  p: fenix.packages.${p.stdenv.hostPlatform.system}.stable.withComponents [
    "cargo" "rustc" "rust-std" "llvm-tools"
  ]
);
```

With the rustc from nixpkgs, point the tool at the LLVM that built it:

```nix
overrides.llvmCov = {
  LLVM_COV = lib.getExe' pkgs.rustc.llvmPackages.llvm "llvm-cov";
  LLVM_PROFDATA = lib.getExe' pkgs.rustc.llvmPackages.llvm "llvm-profdata";
};
```

## Bases and the guard

Every run starts from a base. The default holds the compiled dependencies. `--base <rev>` names a revision whose workspace crates are compiled too, so a run after a small edit compiles only the members the edit touches and what depends on them. The command falls back to the default with a note when that revision's base cannot be used.

Cargo decides from file modification times whether a unit is fresh, and a base unpacked in the sandbox does not know what changed. The guard therefore marks the changed members before the run and checks cargo's messages after it, and fails the run when cargo reused a unit whose source changed.

A base must come from a revision you trust.

## Differences from native cargo

- Call-time arguments replace a check's defaults, so `crane-cargo clippy -p x` does not carry the `-- -D warnings` of the default clippy check.
- Rejected: `--locked` (always on), `--message-format`, `--cargo-profile`, `--target-dir`, `--manifest-path`, `--config`, `--target`, `-Z`, and the flags that choose a report format or location for `llvm-cov` and `tarpaulin`.
- The sandbox sees only `src` and `testSrc`: no network, no home directory, no caller environment.
- `build` leaves no rlibs, fingerprints or test binaries in `target/`, so a native cargo run afterwards starts cold.
- `doc` never documents dependencies.
- `llvm-cov` and `tarpaulin` compile the dependencies on every new run. A missed `--fail-under-*` threshold fails the call and leaves no reports; the summary is in the build log.
- `llvm-cov nextest` runs in the dev and release profiles only.
- `--changed` on a clean tree is an error.

## Tests

`nix flake check` builds the library's checks and the scenario checks over `tests/fixture`; it needs import-from-derivation. `nix flake check` in `tests/toolchains` builds the fixture with a fenix and a rust-overlay toolchain. The acceptance tests are ignored by default; run them in the dev shell with `cargo nextest run --run-ignored all`.

Builds on aarch64-linux and darwin are not tested.

## Licence

MIT, see [LICENSE](LICENSE).
