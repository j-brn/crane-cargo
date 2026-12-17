{
  description = "Cargo workspace that crane-cargo's tests run on";

  inputs = {
    crane-cargo.url = "path:../..";
    nixpkgs.follows = "crane-cargo/nixpkgs";
    crane.follows = "crane-cargo/crane";
  };

  outputs =
    {
      nixpkgs,
      crane,
      crane-cargo,
      ...
    }:
    let
      forAllSystems = nixpkgs.lib.genAttrs [
        "x86_64-linux"
        "aarch64-linux"
      ];

      workspaceArgs =
        pkgs:
        let
          inherit (pkgs) lib;
          craneLib = crane.mkLib pkgs;
          src = lib.fileset.toSource {
            root = ./rust;
            fileset = lib.fileset.unions [
              (craneLib.fileset.commonCargoSources ./rust)
              ./rust/shared/greeting.txt
              ./rust/workspace/crates/generated/data
              ./rust/workspace/crates/app/words.txt
            ];
          };
        in
        {
          inherit craneLib src;
          testSrc = lib.fileset.toSource {
            root = ./rust;
            fileset = lib.fileset.unions [
              (lib.fileset.fromSource src)
              ./rust/workspace/crates/app/fixtures
            ];
          };
          sourceRoot = "rust";
          commonArgs = {
            pname = "fixture";
            version = "0.1.0";
            strictDeps = true;
            cargoLock = ./rust/workspace/Cargo.lock;
            cargoToml = ./rust/workspace/Cargo.toml;
            postUnpack = ''
              cd "$sourceRoot/workspace"
              sourceRoot=.
            '';
          };
          # nixpkgs' rustc ships without llvm-tools, so cargo-llvm-cov gets the LLVM rustc was built with.
          overrides.llvmCov = {
            LLVM_COV = lib.getExe' pkgs.rustc.llvmPackages.llvm "llvm-cov";
            LLVM_PROFDATA = lib.getExe' pkgs.rustc.llvmPackages.llvm "llvm-profdata";
          };
        };

      workspace =
        system: crane-cargo.lib.mkRustWorkspace (workspaceArgs nixpkgs.legacyPackages.${system});
    in
    {
      lib = { inherit workspaceArgs; };

      checks = forAllSystems (system: (workspace system).checks);

      legacyPackages = forAllSystems (system: {
        crane-cargo = {
          inherit (workspace system) plan bases;
        };
      });
    };
}
