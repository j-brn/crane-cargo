# mkRustWorkspace: a cargo workspace's checks, plan and bases, and the crane-cargo command.
{ mkCraneLib, cliSource }:
/**
  Builds the checks of a cargo workspace through the caller's `craneLib` and
  returns them with `plan` and `bases` for the crane-cargo command and the
  command itself as `cli`. `optionalChecks` holds the doc, llvmCov, tarpaulin,
  audit, deny and taploFmt checks, which a project adds to its flake checks
  itself; tarpaulin is available on x86_64-linux only.

  `commonArgs.cargoExtraArgs` is a shell fragment added after `--locked`, which the
  library always passes. `overrides` is merged shallowly into the attributes of
  each builder: an entry replaces the attribute of the same name. The selection
  flags of `defaultArgs.testBuild` and `defaultArgs.nextest` should match, or
  the nextest check recompiles the tests. `checkProfile` is the cargo profile of
  the `deps`, `clippy`, `testBuild`, `nextest` and `doctest` checks and of the
  doc, llvmCov and tarpaulin optional checks. `advisory-db` is the RustSec
  advisory database the audit check reads; only that check needs it.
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
  advisory-db ? null,
}:
let
  pkgs = craneLib.callPackage ({ pkgs }: pkgs) { };
  inherit (pkgs) lib;
  cli = import ./cli.nix {
    inherit lib;
    craneLib = mkCraneLib pkgs;
    src = cliSource;
  };
  srcArgs = commonArgs // {
    inherit src;
  };
  builderArgs = import ./builder-args.nix {
    inherit
      lib
      commonArgs
      defaultArgs
      overrides
      ;
  };
  planned = import ./plan.nix {
    inherit
      lib
      pkgs
      craneLib
      src
      testSrc
      sourceRoot
      commonArgs
      srcArgs
      checkArgs
      builderArgs
      ;
    baseModule = import ./base.nix { inherit lib pkgs; };
    guardModule = import ./guard.nix { inherit lib pkgs cli; };
  };
in
{
  inherit
    (import ./checks.nix {
      inherit
        lib
        craneLib
        advisory-db
        srcArgs
        builderArgs
        planned
        checkProfile
        ;
    })
    checks
    optionalChecks
    ;
  inherit (planned) plan bases;
  inherit cli;
}
