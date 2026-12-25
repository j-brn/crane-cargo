{
  description = "Runs cargo test, build, run, check, clippy, doc, llvm-cov and tarpaulin through crane in the Nix sandbox";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    crane.url = "github:ipetkov/crane";
  };

  outputs =
    {
      self,
      nixpkgs,
      crane,
    }:
    let
      forAllSystems = nixpkgs.lib.genAttrs [
        "x86_64-linux"
        "aarch64-linux"
      ];

      moldStdenv =
        pkgs:
        if pkgs.stdenv.hostPlatform.isLinux then
          pkgs.stdenvAdapters.useMoldLinker pkgs.stdenv
        else
          pkgs.stdenv;

      mkCraneLib = pkgs: (crane.mkLib pkgs).overrideScope (_: _: { stdenvSelector = moldStdenv; });

      crateSource =
        let
          inherit (nixpkgs) lib;
          crates = lib.attrNames (builtins.readDir ./crates);
        in
        lib.fileset.toSource {
          root = ./.;
          fileset = lib.fileset.unions (
            [
              ./Cargo.toml
              ./Cargo.lock
              ./clippy.toml
            ]
            ++ lib.concatMap (crate: [
              (./crates + "/${crate}/Cargo.toml")
              (./crates + "/${crate}/src")
            ]) crates
          );
        };

      # The command's sources stay out, so that an edit to them leaves the guard's derivation as it is.
      guardSource = nixpkgs.lib.fileset.toSource {
        root = ./.;
        fileset = nixpkgs.lib.fileset.unions [
          ./Cargo.toml
          ./Cargo.lock
          ./crates/crane-cargo/Cargo.toml
          ./crates/crane-cargo-guard
          ./crates/crane-cargo-members
        ];
      };

      # The unit tests of crates/crane-cargo/src/cargo_args/flag.rs check their
      # value flags against the llvm-cov routing table.
      llvmCovRoutingTable =
        let
          inherit (nixpkgs) lib;
        in
        builtins.toFile "llvm-cov-routing-table" (
          lib.concatLines (
            lib.mapAttrsToList (flag: { takesValue, ... }: "${flag} ${lib.boolToString takesValue}") (
              import ./nix/llvm-cov-routing-table.nix { inherit lib; }
            )
          )
        );

      ownWorkspace =
        pkgs:
        self.lib.mkRustWorkspace {
          craneLib = mkCraneLib pkgs;
          src = crateSource;
          commonArgs.strictDeps = true;
          overrides.nextest = {
            nativeBuildInputs = [ pkgs.git ];
            CRANE_CARGO_LLVM_COV_FLAGS = llvmCovRoutingTable;
          };
        };

      nixSource = nixpkgs.lib.fileset.toSource {
        root = ./.;
        fileset = nixpkgs.lib.fileset.fileFilter (file: file.hasExt "nix" || file.hasExt "sh") ./.;
      };

      nixCheck =
        pkgs: name: tool: command:
        pkgs.runCommand "crane-cargo-${name}" { nativeBuildInputs = [ tool ]; } ''
          cd ${nixSource}
          ${command}
          touch "$out"
        '';

      ownDocs =
        pkgs:
        import ./nix/docs.nix {
          inherit pkgs;
          workspaceArguments = builtins.functionArgs self.lib.mkRustWorkspace;
        };
    in
    {
      lib = {
        mkRustWorkspace = import ./nix/workspace.nix {
          inherit mkCraneLib guardSource;
          cliSource = crateSource;
        };
        crane-cargo = forAllSystems (system: {
          inherit (ownWorkspace nixpkgs.legacyPackages.${system}) plan bases;
        });
      };

      checks = forAllSystems (
        system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
          workspace = ownWorkspace pkgs;
          docs = ownDocs pkgs;
        in
        {
          inherit (workspace) cli;
          cargo-wrapper = import ./tests/cargo-wrapper-checks.nix {
            inherit pkgs workspace;
            craneLib = mkCraneLib pkgs;
          };
          inherit (workspace.checks)
            clippy
            fmt
            nextest
            ;
          nixfmt =
            nixCheck pkgs "nixfmt" pkgs.nixfmt
              "find . -name '*.nix' -print0 | xargs -0 nixfmt --check";
          statix = nixCheck pkgs "statix" pkgs.statix "statix check .";
          deadnix = nixCheck pkgs "deadnix" pkgs.deadnix "deadnix --fail .";
          # SC2154: the derivation sets variables that guard-hook.sh reads.
          shellcheck =
            nixCheck pkgs "shellcheck" pkgs.shellcheck
              "find . -name '*.sh' -print0 | xargs -0 shellcheck --exclude=SC2154";
          docs = docs.book;
          docs-options = docs.optionNames;
        }
        // import ./tests/scenarios.nix {
          inherit
            pkgs
            self
            nixpkgs
            crane
            ;
        }
      );

      packages = forAllSystems (
        system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
          workspace = ownWorkspace pkgs;
        in
        {
          default = workspace.cli;
          inherit (workspace) guard;
          docs = (ownDocs pkgs).book;
        }
      );

      devShells = forAllSystems (
        system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
          workspace = ownWorkspace pkgs;
        in
        {
          default = (pkgs.mkShell.override { stdenv = moldStdenv pkgs; }) {
            CRANE_CARGO_LLVM_COV_FLAGS = llvmCovRoutingTable;
            CRANE_CARGO_REAL_CARGO = workspace.cargo.realCargo;
            packages = [
              workspace.cli
              workspace.cargo
              pkgs.cargo-nextest
              pkgs.rustc
              pkgs.clippy
              pkgs.rustfmt
              pkgs.rust-analyzer
              pkgs.nixfmt
              pkgs.statix
              pkgs.deadnix
            ];
          };
        }
      );
    };
}
