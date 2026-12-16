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

          editTree = import ../fixture/edit-tree.nix pkgs;
          baseRun =
            edit: cargoArgs:
            let
              planned =
                (workspaceWith {
                  src = editTree edit args.src;
                  testSrc = editTree edit args.testSrc;
                }).plan
                  {
                    subcommand = "test";
                    profile = "dev";
                    inherit cargoArgs;
                    doctestArgs = null;
                    base = workspace.checks.testBuild;
                  };
            in
            lib.throwIfNot (planned.artifacts.drvPath == workspace.checks.testBuild.drvPath)
              "${name}: the run does not inherit the test build: ${toString planned.notes}"
              (builtins.head planned.runs);
        in
        lib.mapAttrs' (check: drv: lib.nameValuePair "${name}-${check}" drv) workspace.checks
        // {
          "${name}-base-run" =
            baseRun
              ''
                printf '%s\n' '#[cfg(test)] mod added { #[test] fn added() {} }' \
                  >> crates/leaf/src/lib.rs
              ''
              [
                "-p"
                "leaf"
              ];
          # The build script watches data, so it has to run again while the other units stay fresh.
          "${name}-base-script-run" = baseRun (import ../fixture/data-deletion.nix).consistent [ ];
        };
    in
    {
      checks = nixpkgs.lib.genAttrs systems (
        system: nixpkgs.lib.concatMapAttrs (checksFor system) toolchains
      );
    };
}
