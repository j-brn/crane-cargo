# The setup hook that runs the guard's steps in a run on a workspace base.
{ pkgs, cli }:
let
  state = "$NIX_BUILD_TOP/crane-cargo";
  messages = "${state}/messages.json";
in
pkgs.makeSetupHook {
  name = "crane-cargo-guard-hook";
  substitutions = {
    craneCargo = pkgs.lib.getExe cli;
    inherit state messages;
  };
  passthru = { inherit messages; };
} ./guard-hook.sh
