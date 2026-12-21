# Getting started

Call `mkRustWorkspace` in the project's flake and expose what you want:

```nix
{
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    crane.url = "github:ipetkov/crane";
    crane-cargo = {
      url = "github:j-brn/crane-cargo";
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
      lib.crane-cargo.x86_64-linux = { inherit (workspace) plan bases; };
      devShells.x86_64-linux.default = pkgs.mkShell {
        packages = [ workspace.cli workspace.cargo pkgs.git pkgs.nix ];
      };
    };
}
```

The command needs:

- `plan` and `bases` at exactly `lib.crane-cargo.<system>`;
- a git repository, with the project's flake in the working directory or above it, up to the repository's top directory;
- `nix` with flakes and `git` on the `PATH`.

The other arguments are listed in the [reference](reference.md).

## The `cargo` wrapper

`workspace.cargo` is `crane-cargo` under the name `cargo`. Put it in a `pkgs.mkShell` dev shell, as above, and `cargo test`, `cargo run` and the other subcommands run through crane. `craneLib.devShell` does not work here, because it puts crane's own cargo first on the `PATH`.

The real cargo is the toolchain's cargo. The wrapper sets `CRANE_CARGO_REAL_CARGO` to it, and it is also available as `workspace.cargo.realCargo`. A `cargo` link to `crane-cargo` that you make by hand needs the variable set to an absolute path.

Everything else goes to the real cargo with the original arguments and no note: `fmt`, `add`, `metadata`, cargo plugins, `+toolchain`, `--version`, a call with a flag crane-cargo rejects, and any call outside a crane-cargo project. A directory without a git work tree, a project without a `flake.nix` or a flake without `lib.crane-cargo.<system>` is outside one. When `nix` cannot evaluate the flake, because it is broken or the daemon or network fails, the call goes to the real cargo after a warning on stderr. A call on a tree whose plan is already recorded does not ask the flake again, so a failure there is an error. A flake that offers `lib.crane-cargo` whose plan fails to evaluate is an error.

Under the name `crane-cargo`, unknown subcommands and calls outside a project go to the `cargo` on the `PATH` too, while a rejected flag inside a project is an error.

## With flake-parts

`lib.crane-cargo.<system>` is per system, so a top-level `flake.lib` reads the workspace from `perSystem` through `withSystem`:

```nix
{ inputs, config, withSystem, ... }:
{
  flake.lib.crane-cargo = inputs.nixpkgs.lib.genAttrs config.systems (
    system: withSystem system ({ workspace, ... }: { inherit (workspace) plan bases; })
  );

  perSystem = { inputs', ... }: {
    _module.args.workspace = inputs.crane-cargo.lib.mkRustWorkspace {
      craneLib = inputs.crane.mkLib inputs'.nixpkgs.legacyPackages;
      src = ./.;
    };
  };
}
```
