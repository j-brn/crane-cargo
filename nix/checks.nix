# The standard checks, each the plan of a default request. The deps, clippy, testBuild, nextest and doctest checks use checkProfile.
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
in
{
  deps = planned.deps checkProfile;
  package = builtins.head (defaultRuns "build" "release");
  clippy = builtins.head (defaultRuns "clippy" checkProfile);
  inherit (planned) fmt;
  testBuild = planned.bases {
    subcommand = "test";
    profile = checkProfile;
  };
  nextest = builtins.elemAt test 0;
  doctest = builtins.elemAt test 1;
}
