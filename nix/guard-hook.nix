# The setup hook that runs the guard's steps in a run on a workspace base.
{ pkgs, guard }:
let
  state = "$NIX_BUILD_TOP/crane-cargo";
  messages = "${state}/messages.json";
in
pkgs.makeSetupHook {
  name = "crane-cargo-guard-hook";
  substitutions = {
    craneCargoGuard = pkgs.lib.getExe guard;
    inherit state messages;
  };
  passthru = { inherit messages; };
} ./guard-hook.sh
