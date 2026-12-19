# The command

```
crane-cargo test   [--base <rev>|none] [--changed] [--rerun] [--add-untracked] [cargo nextest args]
crane-cargo clippy [--base <rev>|none] [--rerun] [--add-untracked] [cargo clippy args]
crane-cargo build  [--base <rev>|none] [--add-untracked] [cargo build args]
crane-cargo doc       [--add-untracked] [cargo doc args]
crane-cargo llvm-cov  [--add-untracked] [nextest] [cargo llvm-cov args]
crane-cargo tarpaulin [--add-untracked] [cargo tarpaulin args]
```

`crane-cargo <subcommand> --help` lists the flags.

## Flags of the command

They go before the first cargo argument.

| Flag | Effect |
| --- | --- |
| `--base <rev>` | Start from the compiled workspace of that revision. `--base none` starts from the compiled dependencies. Without the flag the command picks a workspace base itself. See [Bases and the guard](bases-and-the-guard.md). |
| `--changed` | Test only the members changed since the `--base` revision, or since `HEAD`, and the members that depend on them. |
| `--rerun` | Run again although the result is cached. |
| `--add-untracked` | Run `git add -N` on untracked files the build may read. Without it the command refuses and lists them. |

Everything else goes to cargo and replaces the check's default arguments. `--release` and `--profile <name>` choose the profile.

## What each subcommand leaves behind

| Subcommand | Result |
| --- | --- |
| `test`, `clippy` | A pass cached in the store. A repeated call prints `cached pass`. A call that needs a run another call is building waits for it. |
| `build` | Executables and `cdylib` and `staticlib` files copied into `<target directory>/<profile directory>/`. |
| `doc` | `<target directory>/doc`, replaced. It always passes `--no-deps`. |
| `llvm-cov` | `<target directory>/llvm-cov`, replaced; see below. |
| `tarpaulin` | `<target directory>/tarpaulin`, replaced, with `cobertura.xml` and `tarpaulin-report.html`. |

The `llvm-cov` directory holds:

- `lcov.info`, with paths relative to the workspace root;
- `html/`;
- `summary.txt`, which the command also prints.

A leading `nextest` runs the tests with cargo-nextest.
