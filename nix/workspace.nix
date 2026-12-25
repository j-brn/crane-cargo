# mkRustWorkspace: a cargo workspace's checks, plan and bases, and the crane-cargo command.
{
  mkCraneLib,
  cliSource,
  guardSource,
}:
let
  defaults = import ./workspace-defaults.nix;
in
/**
  Builds the checks of a cargo workspace through the caller's `craneLib` and
  returns them with `plan` and `bases` for the crane-cargo command, the
  command itself as `cli`, its guard as `guard` and the command as a `cargo`
  wrapper.
  `nix/options.nix` describes the arguments.
*/
{
  craneLib,
  src,
  testSrc ? src,
  sourceRoot ? defaults.sourceRoot,
  commonArgs ? defaults.commonArgs,
  checkArgs ? defaults.checkArgs,
  defaultArgs ? defaults.defaultArgs,
  overrides ? defaults.overrides,
  checkProfile ? defaults.checkProfile,
  incremental ? defaults.incremental,
  advisory-db ? defaults.advisory-db,
}:
let
  pkgs = craneLib.callPackage ({ pkgs }: pkgs) { };
  inherit (pkgs) lib;
  inherit
    (import ./cli.nix {
      inherit lib cliSource guardSource;
      craneLib = mkCraneLib pkgs;
    })
    cli
    guard
    ;
  cargo = import ./cargo-wrapper.nix {
    inherit
      lib
      pkgs
      craneLib
      cli
      ;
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
      incremental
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
    guardModule = import ./guard.nix { inherit lib pkgs guard; };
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
  inherit cli guard cargo;
}
