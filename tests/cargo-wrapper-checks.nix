# Flake check that the wrapper under the name cargo prints the real cargo's version.
{
  pkgs,
  workspace,
  craneLib,
}:
let
  inherit (pkgs) lib;
  wrapper = lib.getExe workspace.cargo;
  overridden = import ../nix/cargo-wrapper.nix {
    inherit lib pkgs;
    craneLib = craneLib.overrideToolchain (
      p:
      pkgs.symlinkJoin {
        name = "toolchain";
        paths = [
          p.cargo
          p.rustc
        ];
      }
    );
    inherit (workspace) cli;
  };
in
pkgs.runCommand "cargo-wrapper-version" { } ''
  expected=$(${lib.escapeShellArg workspace.cargo.realCargo} --version)
  actual=$(${wrapper} --version)
  [ "$actual" = "$expected" ] || { echo "got '$actual', want '$expected'" >&2; exit 1; }
  actual=$(CRANE_CARGO_REAL_CARGO=${wrapper} ${wrapper} --version)
  [ "$actual" = "$expected" ] || { echo "with the variable set: got '$actual', want '$expected'" >&2; exit 1; }
  [ -x ${lib.escapeShellArg overridden.realCargo} ] || { echo "no cargo in the combined toolchain" >&2; exit 1; }
  touch "$out"
''
