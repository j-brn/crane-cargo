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
- a git repository, with the project's flake in the working directory;
- `nix` with flakes and `git` on the `PATH`;
- `workspace.cargo` in a `pkgs.mkShell` dev shell, not `craneLib.devShell`, which puts crane's own cargo first on the `PATH`.

The other arguments are listed in the [reference](reference.md).
