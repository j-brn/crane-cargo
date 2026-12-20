# Bases and the guard

Every run except `llvm-cov` and `tarpaulin` starts from a base.

- The dependency base holds the compiled dependencies. It also runs `check` without `--all-targets`, so a dependency is compiled a second time when a dev-dependency enables other features on it.
- A workspace base also holds the workspace crates compiled at some revision. A run after a small edit then compiles only the members the edit touches and what depends on them.

A `cargoToml` path in `commonArgs` makes the dependency base depend on the raw manifest, comments included. Set `pname` and `version` instead, for example `version = (lib.importTOML ./Cargo.toml).workspace.package.version`.

## Choosing a base

`test`, `build`, `run` and `clippy` pick a workspace base themselves and print a note naming it. The command keeps one recorded base per base kind and profile under `.git/crane-cargo/`, with a link that holds it in the Nix store. The base kind is `test-build` for `test`, `build` and `run`, and `clippy` for `clippy`. `check` and `doc` always start from the dependency base. `llvm-cov` and `tarpaulin` inherit no compiled artifacts and compile in their own target directory. Each worktree has its own recorded bases.

On a clean tree a call first plans without a workspace base, which is the plan `nix flake check` builds.

- It runs that plan when its runs are already built, or when the plan inherits the tree's own base and that base is built, as for `test` without arguments.
- When the tree's own base is built but the plan does not inherit it, as for `build` or a call with cargo arguments, it runs on the base at `HEAD`.
- Otherwise it runs on the recorded base, or on that plan when no recorded base is usable.

On a dirty tree, which includes files `--add-untracked` just added, a call tries the recorded base, then the base at `HEAD`. When neither can be used it goes on with the dependency base and the note says why.

A recorded base is usable when its revision is `HEAD` or an ancestor of it and its outputs are still in the Nix store. A base from another branch, or from before a rebase or an amend, is not used. A revision whose `flake.nix` or `flake.lock` differ from the working tree's is skipped without evaluating its flake, so an uncommitted flake edit never has the committed flake evaluated and built. A base that fails to build, even for a transient reason, is skipped by later calls until a base at that revision is recorded or another base fails to build.

A call records the base it picked. On a clean tree it also records the tree's own base once that is built, for example by `nix flake check` or by `test` without arguments. Until then the recorded base may lag behind `HEAD`.

- `--base <rev>` names the revision and is recorded only when it is `HEAD`. When that base cannot be used, the call falls back to the dependency base with a note.
- `--base none` starts from the dependency base and leaves the recorded base alone.

## The guard

Cargo decides from file modification times whether a unit is fresh, and a base unpacked in the sandbox does not know what changed. The guard therefore marks the changed members before the run and checks cargo's messages after it. It fails the run when cargo reused a unit whose source changed. A call that the guard fails can run again with `--base none`.

The guard checks that cargo rebuilt what changed. What the compiler reuses inside a rebuilt crate is left to its own change tracking. The `incremental` argument turns incremental compilation off; see the [reference](reference.md).

A workspace base must come from a revision you trust. Without `--base`, a call takes `HEAD` or a recorded ancestor of it.
