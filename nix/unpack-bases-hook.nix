# The setup hook that unpacks the two archives of a workspace base at once.
{ pkgs }:
pkgs.makeSetupHook {
  name = "crane-cargo-unpack-bases-hook";
} ./unpack-bases-hook.sh
