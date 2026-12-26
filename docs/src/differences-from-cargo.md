# Differences from cargo

## Under the name `cargo`

- A call with a rejected flag runs the real cargo, which compiles natively into `target/`. So does a global flag before the subcommand, as in `cargo -q build`.
- `+toolchain` is passed to the real cargo, which fails on it unless that cargo is a rustup proxy.
- Cargo's `[alias]` configuration is not read. A user alias such as `ci = "test"` is an unknown subcommand, so the real cargo expands it and runs natively. An alias that redefines `b`, `c`, `d`, `r` or `t` is ignored, since crane-cargo's own short form wins.
- A second cargo workspace below a crane-cargo flake is built as the flake's workspace when the flake offers no `workspaces`. See [Several Cargo workspaces](getting-started.md#several-cargo-workspaces).

## Arguments and output

- Call-time arguments replace a check's defaults, so `crane-cargo clippy -p x` does not carry the `-- -D warnings` of the default clippy check.
- Rejected: `--message-format`, `--cargo-profile`, `--target-dir`, `--manifest-path`, `--target`, `-Z`, `--config` (except the `--config <file>` of `tarpaulin`, which is passed on), `test --doc`, `test -q`, `test --quiet`, `test -vv`, `--no-run` under `test`, `llvm-cov` and `tarpaulin`, `run --example`, flags whose output would stay in the sandbox, such as `--timings` and `clippy --fix`, and the flags that choose a report format or location for `llvm-cov` and `tarpaulin`.
- `--locked` is accepted and dropped, since the sandbox always runs with it.
- The sandbox sees only `src` and `testSrc`: no network, no home directory, no caller environment. The program that `run` starts is outside the sandbox and gets the caller's environment.
- `run` sets fewer `CARGO_*` variables than cargo, see [the command](command.md#what-each-subcommand-leaves-behind).
- A compile-time `env!("CARGO_MANIFEST_DIR")` in a program started by `run` holds the sandbox's build path.
- `run -p` takes a plain package name, not `name@version`.
- A failing call exits 1 where cargo exits 101.
- `cargo build --help` shows crane-cargo's help, while `cargo help build` shows cargo's.
- `build` leaves no rlibs, fingerprints or test binaries in `target/`, so a native cargo run afterwards starts cold.
- A dev-profile binary that `build` installs keeps its debug info, whose source paths point into the build sandbox. It also keeps references to the Rust toolchain and the vendored sources in the store, and it is about three times larger than a stripped one. A release binary is stripped and has those references removed.
- Ctrl-C during a copy can leave a `.crane-cargo-*` file in `target/<profile>/`, or a `.doc.new`, `.llvm-cov.new` or `.tarpaulin.new` directory in `target/`.
- A cached call prints the output of the build that filled the store again, warnings and times included.
- Paths in the output are those of the sandbox, such as `/build/source/crates/x`, where cargo names the caller's directory.
- The output of a hook that runs right after cargo is printed as if it were cargo's.
- `build -p x`, `clippy -p x` and `check` compile again each dependency whose features differ from the dependency base. For `check` that also holds in a member directory.
- `llvm-cov` and `tarpaulin` compile the dependencies on every new run.
- A missed `--fail-under-*` threshold fails the call and leaves no reports. The summary is printed, and Nix's message repeats its last lines.
- `llvm-cov nextest` runs in the dev and release profiles only.

## `test` selection

- `--changed` on a clean tree is an error.
- `test -p x` sees the features the whole workspace enables, as the flake check does. Cargo resolves the features of `x` alone.
- `test -p x` builds every test binary of the workspace before the filterset picks the tests, so a compile error in another member fails it.
- When `test -p x` starts from the dependency base, as with `--base none` or an uncommitted change to `Cargo.lock`, it compiles the tests of every member. Cargo compiles only the tests of `x`.
- `test --workspace --exclude x` still compiles `x` and its tests.
- `test` with cargo arguments and no selection tests the whole workspace, also where `default-members` is set. A call with a feature flag goes to cargo as written, so cargo's default members apply there.
- The root package directory of a workspace with further members counts as a member directory. `test` and `test --changed` there cover the root package only, as cargo does.
- In a flake with several Cargo workspaces, `test --changed` runs all tests of a workspace when a file outside that workspace changed, since a file outside every member counts as a change to the whole workspace.
- `cargo test -p x` runs the doctests of `x`; see [the command](command.md#selection-under-test) for when crane-cargo skips them.

## Bases

- Without `--base`, the same command on the same tree may take another base, depending on what the Nix store holds and on what the other worktrees recorded.
- On a dirty tree the command also evaluates the flake of its base revision, which costs time even when the result is cached.
- On a clean tree, a call that runs on a workspace base is not the derivation `nix flake check` builds. On a recorded base older than `HEAD` it compiles what changed since that base and relies on the guard. `--base none` runs the check's derivation.
- The first call on a dirty tree builds the whole workspace base at `HEAD` when no worktree has a recorded base it can use and the one at `HEAD` is not built. The first `build` or `run` on a clean tree does the same, except in the release profile.
- `test` and `build` have separate bases. Without a package base, the first `build` after a `test` takes only the dependencies from the dependency base and compiles every member again. Natively, cargo shares the units both commands need in one target directory.
- In a profile with debug info, `build -p x` compiles the workspace's own proc macros again when `x` is a library that uses them and that no binary depends on, or when `defaultArgs.package` selects targets other than binaries.
- On a clean tree, the first `test` or `clippy` without arguments after a commit compiles the whole workspace, as the flake check does. That also holds for a profile no check uses, such as `test --release`.
- An uncommitted change to `Cargo.lock` or the toolchain also rules out every workspace base until it is committed. The call finds that out by evaluating: the base at `HEAD` for `Cargo.lock`, and each base it tries for the toolchain.

## When a call is slow

- Check hooks run in every `test` call. A hook that sets up a database pays for each fsync every time. Turn fsync off there, for example with `initdb --no-sync`.
- Large debug info makes the workspace bases large, and each call unpacks one. Less debug info in the dev profile, such as `debug = "line-tables-only"`, keeps it smaller.
- Each call unpacks its base into the Nix build directory. A build directory on tmpfs keeps those writes off the disk, which helps a hook that syncs right after.
