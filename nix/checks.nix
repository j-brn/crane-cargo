# The standard and optional checks. A check of a run is the plan of a default request in checkProfile; package builds in release.
{ planned, checkProfile }:
let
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
    inherit (planned) fmt;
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
    inherit (planned) audit deny taploFmt;
  };
}
