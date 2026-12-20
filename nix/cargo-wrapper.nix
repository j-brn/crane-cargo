# A `cargo` that runs the crane-cargo binary and hands what it does not serve to the toolchain's cargo.
{
  lib,
  pkgs,
  craneLib,
  cli,
}:
let
  realCargo = "${craneLib.callPackage ({ cargo }: cargo) { }}/bin/cargo";
in
pkgs.runCommand "cargo-${cli.version}"
  {
    nativeBuildInputs = [ pkgs.makeBinaryWrapper ];
    passthru = { inherit realCargo; };
    meta = {
      description = "crane-cargo under the name cargo";
      mainProgram = "cargo";
      inherit (cli.meta) license;
    };
  }
  ''
    makeBinaryWrapper ${lib.escapeShellArg (lib.getExe cli)} "$out/bin/cargo" \
      --argv0 cargo \
      --set CRANE_CARGO_REAL_CARGO ${lib.escapeShellArg realCargo}
  ''
