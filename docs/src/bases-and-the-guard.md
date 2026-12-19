# Bases and the guard

Every run starts from a base.

- The default base holds the compiled dependencies.
- `--base <rev>` names a revision whose workspace crates are compiled too. A run after a small edit then compiles only the members the edit touches and what depends on them.
- When that revision's base cannot be used, the command falls back to the default with a note.

Cargo decides from file modification times whether a unit is fresh, and a base unpacked in the sandbox does not know what changed. The guard therefore marks the changed members before the run and checks cargo's messages after it. It fails the run when cargo reused a unit whose source changed.

The guard checks that cargo rebuilt what changed. What the compiler reuses inside a rebuilt crate is left to its own change tracking. The `incremental` argument turns incremental compilation off; see the [reference](reference.md).

A base must come from a revision you trust.
