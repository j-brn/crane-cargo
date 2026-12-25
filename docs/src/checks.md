# Checks

`mkRustWorkspace` returns:

| Attribute | Contents |
| --- | --- |
| `checks` | `deps`, `package`, `clippy`, `fmt`, `testBuild`, `nextest`, `doctest` |
| `optionalChecks` | `doc`, `llvmCov`, `tarpaulin`, `audit`, `deny`, `taploFmt` |
| `plan`, `bases` | Functions the command evaluates. |
| `cli` | The `crane-cargo` binary. |
| `cargo` | The `crane-cargo` binary as `cargo`: it hands what it does not serve to the real cargo. |
| `guard` | The `crane-cargo-guard` binary of [the guard](bases-and-the-guard.md#the-guard), built apart from `cli`. |

Expose the checks you want in the flake's `checks`, and merge the optional ones you want into them:

```nix
checks = workspace.checks // { inherit (workspace.optionalChecks) doc audit deny; };
```

Notes:

- `doctest` fails in a workspace without a library target.
- `tarpaulin` is available on x86_64-linux only.

The arguments that shape the checks, such as `advisory-db`, `checkProfile`, `defaultArgs` and `overrides`, are in the [reference](reference.md).
