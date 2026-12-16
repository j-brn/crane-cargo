# The standard checks, each the plan of a default request.
{ planned }:
let
  defaultRuns =
    subcommand: profile:
    (planned.plan {
      inherit subcommand profile;
      cargoArgs = [ ];
      doctestArgs = [ ];
      base = null;
    }).runs;
  test = defaultRuns "test" "dev";
in
{
  deps = planned.deps "dev";
  package = builtins.head (defaultRuns "build" "release");
  clippy = builtins.head (defaultRuns "clippy" "dev");
  inherit (planned) fmt;
  testBuild = planned.bases {
    subcommand = "test";
    profile = "dev";
  };
  nextest = builtins.elemAt test 0;
  doctest = builtins.elemAt test 1;
}
