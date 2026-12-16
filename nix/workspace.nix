# mkRustWorkspace: a cargo workspace's checks, plan and bases, and the crane-cargo command.
{ mkCraneLib, cliSource }:
/**
  Builds the checks of a cargo workspace through the caller's `craneLib` and
  returns them with `plan` and `bases` for the crane-cargo command and the
  command itself as `cli`.

  `commonArgs.cargoExtraArgs` is a shell fragment added after `--locked`, which the
  library always passes. `overrides` is merged shallowly into the attributes of
  each builder: an entry replaces the attribute of the same name. The selection
  flags of `defaultArgs.testBuild` and `defaultArgs.nextest` should match, or
  the nextest check recompiles the tests. `checkProfile` is the cargo profile of
  the `deps`, `clippy`, `testBuild`, `nextest` and `doctest` checks.
*/
{
  craneLib,
  src,
  testSrc ? src,
  sourceRoot ? "",
  commonArgs ? { },
  checkArgs ? { },
  defaultArgs ? { },
  overrides ? { },
  checkProfile ? "dev",
}:
let
  pkgs = craneLib.callPackage ({ pkgs }: pkgs) { };
  inherit (pkgs) lib;
  cli = import ./cli.nix {
    inherit lib;
    craneLib = mkCraneLib pkgs;
    src = cliSource;
  };
  planned = import ./plan.nix {
    inherit
      lib
      craneLib
      src
      testSrc
      sourceRoot
      commonArgs
      checkArgs
      ;
    builderArgs = import ./builder-args.nix {
      inherit
        lib
        commonArgs
        defaultArgs
        overrides
        ;
    };
    baseModule = import ./base.nix { inherit lib pkgs; };
    guardModule = import ./guard.nix { inherit lib pkgs cli; };
  };
in
{
  checks = import ./checks.nix { inherit planned checkProfile; };
  inherit (planned) plan bases;
  inherit cli;
}
