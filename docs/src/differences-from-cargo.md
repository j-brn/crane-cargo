# Differences from cargo

- Call-time arguments replace a check's defaults, so `crane-cargo clippy -p x` does not carry the `-- -D warnings` of the default clippy check.
- Rejected: `--message-format`, `--cargo-profile`, `--target-dir`, `--manifest-path`, `--target`, `-Z`, `--config` (except the `--config <file>` of `tarpaulin`, which is passed on), `test --doc`, `test -q`, flags whose output would stay in the sandbox, such as `--timings`, `clippy --fix` and `test --no-run`, and the flags that choose a report format or location for `llvm-cov` and `tarpaulin`.
- Under the name `cargo`, a call with a rejected flag runs the real cargo instead, which compiles natively into `target/`.
- `--locked` is accepted and dropped, since the sandbox always runs with it.
- The sandbox sees only `src` and `testSrc`: no network, no home directory, no caller environment.
- `build` leaves no rlibs, fingerprints or test binaries in `target/`, so a native cargo run afterwards starts cold.
- `llvm-cov` and `tarpaulin` compile the dependencies on every new run.
- A missed `--fail-under-*` threshold fails the call and leaves no reports; the summary is in the build log.
- `llvm-cov nextest` runs in the dev and release profiles only.
- `--changed` on a clean tree is an error.
- `test -p x` sees the features the whole workspace enables, as the flake check does. Cargo resolves the features of `x` alone.
- `test -p x` builds every test binary of the workspace before the filterset picks the tests, so a compile error in another member fails it.
- When `test -p x` starts from the dependency base, as with `--base none` or an uncommitted change to `Cargo.lock`, it compiles the tests of every member. Cargo compiles only the tests of `x`.
- `test --workspace --exclude x` still compiles `x` and its tests.
- `test` with cargo arguments and no selection tests the whole workspace, also where `default-members` is set. A call with a feature flag goes to cargo as written, so cargo's default members apply there.
- `test --changed` in a member directory tests that member only, and only when it changed or depends on a changed member.
- The root package directory of a workspace with further members counts as a member directory. `test` and `test --changed` there cover the root package only, as cargo does.
- `test -p x` skips the doctests, and so does `test` in a member directory without `--workspace`. `cargo test -p x` runs the doctests of `x`.
- `build -p x` and `clippy -p x` compile again each dependency whose features differ from the workspace build.
- Without `--base`, the same command on the same tree may take another base, depending on what the Nix store holds.
- On a dirty tree the command also evaluates the flake of its base revision, which costs time even when the result is cached.
- On a clean tree, a call that runs on a workspace base is not the derivation `nix flake check` builds. On a recorded base older than `HEAD` it compiles what changed since that base and relies on the guard. `--base none` runs the check's derivation.
- The recorded base moves to `HEAD` only when `nix flake check` or `test` without arguments has built the base at `HEAD` and a call on a clean tree follows, when the recorded base is rejected or gone, or with `--base HEAD`. Until then every call compiles what changed since the recorded base.
- The first call on a dirty tree without a recorded base builds the whole workspace base at `HEAD`.
- A base that failed to build is skipped, even when the failure was transient, until a base at the same revision is recorded, for example with `--base HEAD`, or another base fails to build.
- After a branch switch, a rebase or an amend, a recorded base whose revision is no longer an ancestor of `HEAD` is not reused; the call takes the base at `HEAD` instead.
- An uncommitted change to `flake.nix` or `flake.lock` rules out every workspace base until it is committed, and the committed flake is not evaluated.
- An uncommitted change to `Cargo.lock` or the toolchain also rules out every workspace base until it is committed, but only after each base the call tries has been evaluated and rejected.

## When a call is slow

- Check hooks run in every `test` call. A hook that sets up a database pays for each fsync every time. Turn fsync off there, for example with `initdb --no-sync`.
- Large debug info makes the test build large, and each call unpacks it. Less debug info in the dev profile, such as `debug = "line-tables-only"`, keeps it smaller.
- Each call unpacks its base into the Nix build directory. A build directory on tmpfs keeps those writes off the disk, which helps a hook that syncs right after.
