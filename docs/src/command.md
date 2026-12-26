# The command

```
crane-cargo test      [--base <rev>|none] [--changed] [--rerun] [--add-untracked] [--evaluate] [-v] [cargo nextest args]
crane-cargo clippy    [--base <rev>|none] [--rerun] [--add-untracked] [--evaluate] [-v] [cargo clippy args]
crane-cargo build     [--base <rev>|none] [--add-untracked] [--evaluate] [-v] [cargo build args]
crane-cargo run       [--base <rev>|none] [--add-untracked] [--evaluate] [-v] [cargo run args] [-- program args]
crane-cargo check     [--rerun] [--add-untracked] [--evaluate] [-v] [cargo check args]
crane-cargo doc       [--add-untracked] [--evaluate] [-v] [cargo doc args]
crane-cargo llvm-cov  [--add-untracked] [--evaluate] [-v] [nextest] [cargo llvm-cov args]
crane-cargo tarpaulin [--add-untracked] [--evaluate] [-v] [cargo tarpaulin args]
```

`crane-cargo <subcommand> --help` lists the flags.

## Flags of the command

They go before the first cargo argument, except `-v`, which can also follow it.

| Flag | Effect |
| --- | --- |
| `--base <rev>` | Start from the compiled workspace of that revision. `--base none` starts from the compiled dependencies. Without the flag the command picks a workspace base itself. See [Bases and the guard](bases-and-the-guard.md). |
| `--changed` | Test only the members changed since the `--base` revision, or since `HEAD`, and the members that depend on them. In a member directory, test that member only, and only when it changed or depends on a changed member. |
| `--rerun` | Run again although the result is cached. |
| `--add-untracked` | Run `git add -N` on untracked files the build may read. Without it the command refuses and lists them. |
| `--evaluate` | Evaluate the plan again instead of reusing a recorded one. See [Reusing the plan](#reusing-the-plan). |
| `-v`, `--verbose` | Print the whole output, see [What a call prints](#what-a-call-prints). It is not passed to cargo, and after a literal `--` or among the program arguments of `run` it is not a flag of the command. `-vv`, or `-v` given twice, does the same and also passes `-vv` to cargo. |

Everything else goes to cargo and replaces the check's default arguments. `test` handles the selection itself, as [Selection under `test`](#selection-under-test) says. `--release` and `--profile <name>` choose the profile.

## What a call prints

A call prints cargo's output on standard error and leaves out that of Nix and crane. In a terminal, one temporary line shows what the call is doing until the first line of cargo appears. Colors are removed when standard error is not a terminal or `NO_COLOR` is set.

- When a run is already in the store, the call prints cargo's output from the stored build log again, without the lines that announce compiling. Without a usable log, `test`, `clippy` and `check` print `cached pass`.
- `test` runs the tests and the doctests as two builds. Their output is printed one after the other.
- While a base is built, only the lines that announce compiling are printed. The first call in a project can also print those of the program crane-cargo runs in the build for [the guard](bases-and-the-guard.md#the-guard). When a workspace base that the command picked itself does not build, the call warns and goes on without it.
- When cargo's output does not explain a failure, as when a hook or the guard fails, Nix's message with the end of the build log is printed too. The same holds for a base that does not build.

`-v` prints the whole output: that of Nix, the whole build log, `note:` lines, for example about the base and about skipped doctests, and where `build` put each file. A cached call prints the stored log, and `test`, `clippy` and `check` print `cached pass` after it. `-v` does not change what is built. Use it in CI, where the whole log helps to explain a failure.

## Reusing the plan

A call records the plan it evaluates. A later call reuses it and skips the evaluation when the commit, the content of the tracked files, the flake directory, the subcommand with its arguments and base, and the Nix configuration are the same, and the plan's derivations are still in the store. Builds and the refusal on untracked files run on every call.

Otherwise the plan is evaluated again: after a commit, after an edit to a tracked file, and when the Nix configuration changes, for example through `NIX_REMOTE`, `NIX_CONFIG`, `SSL_CERT_FILE` or `NIX_PATH`. It is evaluated on every call, and not recorded, when `flake.lock` is not tracked, when an input is a dirty local git repository, when the root has a `.gitmodules` file, when the repository has no commit, and inside the hooks of `git commit -a` and `git commit <path>`.

The recorded plans are in the cache directory, in `crane-cargo/records/<git directory>/plans.json`. The cache directory is `$XDG_CACHE_HOME` when that is an absolute path, and otherwise `$HOME/.cache`. The `<git directory>` part is the absolute path of the git directory without its leading slash, so each worktree has its own plans. For an entry of [`workspaces`](getting-started.md#several-cargo-workspaces), the record directory ends in `workspaces/<path>`, with the path of the Cargo workspace relative to the repository's root. `--evaluate` evaluates again and records the new plan.

The records are outside the repository so that a record planted in it is never used. crane-cargo reads no record from the git directory. Someone who can write the git directory can still influence a call in other ways, for example through git's configuration. When neither variable gives an absolute path, a call warns, evaluates, and records nothing.

In these cases git does not see a change, so the plan is reused and the build uses the earlier source until `--evaluate` replaces it:

- Git compares files after their clean filter (`autocrlf`, `ident`, Git LFS or a custom one), so two files that are equal after the filter count as the same. The filter runs on changed files on each call.
- Git hides edits to files marked assume-unchanged or skip-worktree, to files outside a sparse checkout, and to file modes under `core.fileMode=false`.
- With `core.trustctime=false` or `core.checkStat=minimal`, an edit that keeps the size and restores the modification time is not seen.

A plan recorded while such an edit was in place stays in use after the edit is gone, until `--evaluate` replaces it.

## Selection under `test`

`test` builds the tests of the whole workspace, as the flake check does. One nextest filterset then picks the tests to run:

- `-p <member>` runs the tests of that member.
- `--workspace --exclude <member>` runs the tests of every other member.
- `--changed` runs the tests of the changed members and the members that depend on them.
- `-E`, `--filterset` and `--filter-expr` run the tests they match. With several of them, a test runs when any of them matches.

When the call holds more than one of these, a test runs only when each of them matches. In a member directory, the call selects that member, as cargo does.

The selection goes to cargo unchanged when the call holds `--features`, `-F`, `--all-features` or `--no-default-features`. The same holds for a `-p` or `--exclude` value that is not the name of a member, such as `name@version` or a pattern, and for `--exclude` without `--workspace`. So `-p x@version` builds and tests that package alone, as cargo does.

A call without cargo arguments runs the check's default arguments, unless `--changed` or a member directory narrows it. On a clean tree it is a cached pass after `nix flake check`, except for `check`, which has no flake check.

Doctests run only when the call tests the whole workspace and nothing narrows it. `-p`, `--exclude`, a member directory, `-E`, a test name or a target flag such as `--lib` skips them. `--changed` skips them as well, unless a changed file lies outside every member. `-p x --workspace` and `--workspace` in a member directory test the whole workspace, so their doctests run. When the doctests are skipped, `-v` prints why.

## What each subcommand leaves behind

| Subcommand | Result |
| --- | --- |
| `test`, `clippy`, `check` (alias `c`) | A pass cached in the store. A repeated call prints its output again. A call that needs a run another call is building waits for it. `check` starts from the compiled dependencies, never from a workspace base. |
| `build` | Executables and `cdylib` and `staticlib` files copied into `<target directory>/<profile directory>/`. |
| `run` (alias `r`) | The binaries copied as `build` does, then the chosen binary started in place of `crane-cargo` with the program arguments and with `CARGO`, `CARGO_MANIFEST_DIR`, `CARGO_PKG_NAME`, `CARGO_PKG_VERSION` and `CARGO_BIN_NAME` set. Only the program writes to standard output. |
| `doc` | `<target directory>/doc`, replaced. It always passes `--no-deps`. |
| `llvm-cov` | `<target directory>/llvm-cov`, replaced; see below. |
| `tarpaulin` | `<target directory>/tarpaulin`, replaced, with `cobertura.xml` and `tarpaulin-report.html`. |

`run` starts the binary of the `-p` package, else of the default members: the one chosen by `--bin`, then the `default-run` target, then the only binary. The program's arguments start at the first argument that is not a flag, or after a literal `--`.

The `llvm-cov` directory holds:

- `lcov.info`, with paths relative to the workspace root;
- `html/`;
- `summary.txt`, which the command also prints.

A leading `nextest` runs the tests with cargo-nextest.
