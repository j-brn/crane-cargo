# Bases and the guard

Every run except `llvm-cov` and `tarpaulin` starts from a base.

- The dependency base holds the compiled dependencies. It also runs `check` without `--all-targets`, so a dependency is compiled a second time when a dev-dependency enables other features on it.
- A workspace base also holds the workspace crates compiled at some revision. A run after a small edit then compiles only the members the edit touches and what depends on them.

A `cargoToml` path in `commonArgs` makes the dependency base depend on the raw manifest, comments included. Set `pname` and `version` instead, for example `version = (lib.importTOML ./Cargo.toml).workspace.package.version`.

## Choosing a base

`test`, `build`, `run` and `clippy` pick a workspace base themselves. With `-v` they print a note naming it. The command keeps one recorded base per base kind and profile, and for entries of `workspaces` also per Cargo workspace: a record in the [cache directory](command.md#reusing-the-plan), and a link under `crane-cargo/` in the git directory that holds the base in the Nix store. The base kind is `test-build` for `test`, `package` for `build` and `run`, and `clippy` for `clippy`. The package base holds the output of a plain `cargo build`. The test build compiles members with the features their dev-dependencies enable, and `build` would have to compile those again. Unless `defaultArgs.package` selects targets, the package base also holds the build of the binaries alone (`cargo build --bins`). Cargo compiles the workspace's own proc macros differently (without debug info) for a call that does not select them, such as `run`. `check` and `doc` always start from the dependency base. `llvm-cov` and `tarpaulin` inherit no compiled artifacts and compile in their own target directory. Each worktree has its own recorded bases, and a call also reads those of the other worktrees. For an entry of [`workspaces`](getting-started.md#several-cargo-workspaces), the record and link directories follow the [rule for the recorded plans](command.md#reusing-the-plan). Links left under `crane-cargo/` in the git directory after a flake moves its plan into `workspaces`, or after a workspace directory is renamed, keep their bases in the store and can be deleted.

The records are outside the repository so that a record planted in it is never used. Someone who can write the git directory can still influence a call in other ways, for example through git's configuration. A call only creates and removes the links and never takes a base from one. Without a cache directory, a call reads and writes no record, so none of the recorded bases below is used.

On a clean tree a call first plans without a workspace base, which is the plan `nix flake check` builds. It runs that plan when its runs are already built, or when it is the tree's own build, as for `test` and `clippy` without arguments. Such a call builds what the check needs, so the first one after a commit compiles the whole workspace. In a member directory the call selects that member, which counts as an argument.

Every other call, and every call on a dirty tree, takes the first of these bases that can be used. A dirty tree includes one with files `--add-untracked` just added.

1. The base at `HEAD`, when it is in the Nix store. On a dirty tree the command knows this base when an earlier call in the same worktree, for the same base kind and profile, ran on what was then committed, or on the clean tree.
2. The recorded base of the worktree.
3. The recorded bases of the other worktrees, the nearest to `HEAD` first.
4. The base at `HEAD`, which the call builds. A call on a clean tree does this only for `build` and `run` outside the release profile. The others use the plan without a workspace base, which for `build --release` without arguments is the package check.

A call evaluates at most five bases from the first three. When none can be used, the call goes on with the dependency base. With `-v` a note says why a base was rejected.

A recorded base is usable when its revision is `HEAD` or an ancestor of it and its outputs are still in the Nix store. A base from another branch, or from before a rebase or an amend, is not used. A revision whose `flake.nix` or `flake.lock` differ from the working tree's is skipped without evaluating its flake, so an uncommitted flake edit never has the committed flake evaluated and built. The first three also skip a revision whose `Cargo.lock` differs. A base that fails to build, even for a transient reason, is not built again by later calls until a base at that revision is recorded or another base fails to build. It is still used once it is in the store.

A call records the base it picked in its own worktree. On a clean tree it also records the tree's own base once that is built, for example by `nix flake check` or by `test` without arguments. Until then the recorded base may lag behind `HEAD`. `nix flake check` does not build the package base.

- `--base <rev>` names the revision and is recorded only when it is `HEAD`. When that base cannot be used, the call falls back to the dependency base with a warning. With an entry of `workspaces`, the revision's base is that of the same workspace in the revision.
- `--base none` starts from the dependency base and leaves the recorded base alone.

## The guard

Cargo decides from file modification times whether a unit is fresh, and a base unpacked in the sandbox does not know what changed. The guard therefore marks the changed members before the run and checks cargo's messages after it. It fails the run when cargo reused a unit whose source changed. A call that the guard fails can run again with `--base none`.

When crane's `remapPathPrefixHook` remaps paths, a `build` or `run` on a workspace base fails in the guard if the workspace has a build script of its own, or a proc macro that the call selects, as `build` without arguments does. The hook rewrites the files in the target directory, which breaks the hard links by which the guard finds a unit's dep-info file. `--base none` avoids it.

The guard checks that cargo rebuilt what changed. What the compiler reuses inside a rebuilt crate is left to its own change tracking. The `incremental` argument turns incremental compilation off; see the [reference](reference.md).

A workspace base must come from a revision you trust. Without `--base`, a call takes `HEAD` or an ancestor of it that this or another worktree of the repository recorded.
