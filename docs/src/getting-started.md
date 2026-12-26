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

- `plan` and `bases` at exactly `lib.crane-cargo.<system>`, or at `lib.crane-cargo.<system>.workspaces."<directory>"` for [several Cargo workspaces](#several-cargo-workspaces);
- a git repository, with the project's flake in the working directory or above it, up to the repository's top directory;
- `nix` with flakes and `git` on the `PATH`.

The other arguments are listed in the [reference](reference.md).

## Several Cargo workspaces

A flake with more than one Cargo workspace calls `mkRustWorkspace` once for each and offers them under `workspaces`:

```nix
outputs = { nixpkgs, crane, crane-cargo, ... }:
  let
    pkgs = nixpkgs.legacyPackages.x86_64-linux;
    craneLib = crane.mkLib pkgs;
    tools = crane-cargo.lib.mkRustWorkspace {
      inherit craneLib;
      src = ./tools;
      sourceRoot = "tools";
    };
    api = crane-cargo.lib.mkRustWorkspace {
      inherit craneLib;
      src = ./services/api;
      sourceRoot = "services/api";
    };
  in
  {
    lib.crane-cargo.x86_64-linux.workspaces = {
      tools = { inherit (tools) plan bases; };
      "services/api" = { inherit (api) plan bases; };
    };
    devShells.x86_64-linux.default = pkgs.mkShell {
      packages = [ tools.cli tools.cargo pkgs.git pkgs.nix ];
    };
  };
```

`<directory>` is the root of the Cargo workspace relative to the flake's directory, written without a leading `./` or a trailing slash, and `"."` for the flake's own directory. A directory whose name contains a double quote cannot be offered. Once a flake offers `workspaces`, only its entries count: a workspace served by `plan` and `bases` directly under the system has to be listed there too. A call in a Cargo workspace that is not listed goes to the real cargo.

Set `sourceRoot` when `src` is a subdirectory. It is the path of `src` relative to the repository's root, and the command uses it to find untracked files the build may need.

## The `cargo` wrapper

`workspace.cargo` is `crane-cargo` under the name `cargo`. Put it in a `pkgs.mkShell` dev shell, as above, and `cargo test`, `cargo run` and the other subcommands run through crane. `craneLib.devShell` does not work here, because it puts crane's own cargo first on the `PATH`.

The real cargo is the toolchain's cargo. The wrapper sets `CRANE_CARGO_REAL_CARGO` to it, and it is also available as `workspace.cargo.realCargo`. A `cargo` link to `crane-cargo` that you make by hand needs the variable set to an absolute path.

Everything else goes to the real cargo with the original arguments and no note: `fmt`, `add`, `metadata`, cargo plugins, `+toolchain`, `--version`, a call with a flag crane-cargo rejects, and any call outside a crane-cargo project. A directory without a git work tree, a project without a `flake.nix`, a flake without `lib.crane-cargo.<system>` or a Cargo workspace that the flake's `workspaces` does not list is outside one.

When `nix` cannot evaluate the flake, because it is broken or the daemon or network fails, the call goes to the real cargo after a warning on stderr. In a Cargo workspace that the flake offers, a call on a tree whose plan is already recorded does not ask the flake again, so a failure there is an error. When the flake offers `lib.crane-cargo`, it is also an error if `lib.crane-cargo.<system>`, its `workspaces` or the plan fails to evaluate. So is a call outside every Cargo workspace, for example at the root of a flake whose Cargo workspaces are all in subdirectories.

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
