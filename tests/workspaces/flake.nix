{
  description = "Several Cargo workspaces in one flake that crane-cargo's tests run on";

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
      inherit (nixpkgs) lib;

      forAllSystems = lib.genAttrs [
        "x86_64-linux"
        "aarch64-linux"
      ];

      # `unlisted` is a Cargo workspace too, which the flake does not offer.
      directories = [
        "tools"
        "services/api"
      ];

      workspace =
        system: directory:
        let
          craneLib = crane.mkLib nixpkgs.legacyPackages.${system};
        in
        crane-cargo.lib.mkRustWorkspace {
          inherit craneLib;
          src = craneLib.cleanCargoSource (./. + "/${directory}");
          sourceRoot = directory;
          commonArgs.strictDeps = true;
        };
    in
    {
      lib.crane-cargo = forAllSystems (system: {
        workspaces = lib.genAttrs directories (directory: {
          inherit (workspace system directory) plan bases;
        });
      });
    };
}
