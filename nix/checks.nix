# The standard and optional checks, including those that read only the source. A check of a run is the plan of a default request in checkProfile; package builds in release.
{
  lib,
  craneLib,
  advisory-db,
  srcArgs,
  builderArgs,
  planned,
  checkProfile,
}:
let
  fmt = craneLib.cargoFmt (srcArgs // builderArgs.sourceCheckArgs "fmt");

  audit =
    lib.throwIf (advisory-db == null)
      "crane-cargo: the audit check needs the advisory-db argument of mkRustWorkspace"
      craneLib.cargoAudit
      (srcArgs // { inherit advisory-db; } // builderArgs.sourceCheckArgs "audit");

  deny = craneLib.cargoDeny (srcArgs // builderArgs.sourceCheckArgs "deny");

  taploFmt = craneLib.taploFmt (srcArgs // builderArgs.sourceCheckArgs "taploFmt");

  defaultRuns =
    subcommand: profile:
    (planned.plan {
      inherit subcommand profile;
      cargoArgs = [ ];
      doctestArgs = [ ];
      base = null;
    }).runs;
  test = defaultRuns "test" checkProfile;
  defaultRun = subcommand: builtins.head (defaultRuns subcommand checkProfile);
in
{
  checks = {
    deps = planned.deps checkProfile;
    package = builtins.head (defaultRuns "build" "release");
    clippy = defaultRun "clippy";
    inherit fmt;
    testBuild = planned.bases {
      subcommand = "test";
      profile = checkProfile;
    };
    nextest = builtins.elemAt test 0;
    doctest = builtins.elemAt test 1;
  };

  optionalChecks = {
    doc = defaultRun "doc";
    llvmCov = defaultRun "llvm-cov";
    tarpaulin = defaultRun "tarpaulin";
    inherit audit deny taploFmt;
  };
}
