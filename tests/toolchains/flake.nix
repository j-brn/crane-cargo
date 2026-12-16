{
  description = "The fixture workspace built through crane-cargo with fenix and rust-overlay toolchains";

  inputs = {
    crane-cargo.url = "path:../..";
    nixpkgs.follows = "crane-cargo/nixpkgs";
    crane.follows = "crane-cargo/crane";
    fenix = {
      url = "github:nix-community/fenix";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      nixpkgs,
      crane,
      crane-cargo,
      fenix,
      rust-overlay,
      ...
    }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      fixture = (import ../fixture/flake.nix).outputs {
        inherit nixpkgs crane crane-cargo;
      };

      toolchains = {
        fenix = pkgs: fenix.packages.${pkgs.stdenv.hostPlatform.system}.stable.toolchain;
        rust-overlay = pkgs: (pkgs.extend rust-overlay.overlays.default).rust-bin.stable.latest.default;
      };

      checksFor =
        system: name: toolchain:
        let
          pkgs = nixpkgs.legacyPackages.${system};
          inherit (pkgs) lib;
          args = fixture.lib.workspaceArgs pkgs;
          workspaceWith =
            source:
            crane-cargo.lib.mkRustWorkspace (
              args
              // {
                craneLib = (crane.mkLib pkgs).overrideToolchain (toolchain pkgs);
              }
              // source
            );
          workspace = workspaceWith { };

          edited = import ../fixture/edit-tree.nix pkgs ''
            printf '%s\n' '#[cfg(test)] mod added { #[test] fn added() {} }' \
              >> crates/leaf/src/lib.rs
          '';
          onBase =
            (workspaceWith {
              src = edited args.src;
              testSrc = edited args.testSrc;
            }).plan
              {
                subcommand = "test";
                profile = "dev";
                cargoArgs = [
                  "-p"
                  "leaf"
                ];
                doctestArgs = null;
                base = workspace.checks.testBuild;
              };
        in
        lib.mapAttrs' (check: drv: lib.nameValuePair "${name}-${check}" drv) workspace.checks
        // {
          "${name}-base-run" =
            lib.throwIfNot (onBase.artifacts.drvPath == workspace.checks.testBuild.drvPath)
              "${name}: the run does not inherit the test build: ${toString onBase.notes}"
              (builtins.head onBase.runs);
        };
    in
    {
      checks = nixpkgs.lib.genAttrs systems (
        system: nixpkgs.lib.concatMapAttrs (checksFor system) toolchains
      );
    };
}
