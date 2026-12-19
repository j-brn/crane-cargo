# Differences from cargo

- Call-time arguments replace a check's defaults, so `crane-cargo clippy -p x` does not carry the `-- -D warnings` of the default clippy check.
- Rejected: `--locked` (always on), `--message-format`, `--cargo-profile`, `--target-dir`, `--manifest-path`, `--target`, `-Z`, `--config` (except the `--config <file>` of `tarpaulin`, which is passed on), and the flags that choose a report format or location for `llvm-cov` and `tarpaulin`.
- The sandbox sees only `src` and `testSrc`: no network, no home directory, no caller environment.
- `build` leaves no rlibs, fingerprints or test binaries in `target/`, so a native cargo run afterwards starts cold.
- `llvm-cov` and `tarpaulin` compile the dependencies on every new run.
- A missed `--fail-under-*` threshold fails the call and leaves no reports; the summary is in the build log.
- `llvm-cov nextest` runs in the dev and release profiles only.
- `--changed` on a clean tree is an error.
