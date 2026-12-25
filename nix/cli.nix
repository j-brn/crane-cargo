# The crane-cargo binary and the binary of its guard, built with the library's own crane on the caller's nixpkgs.
{
  lib,
  craneLib,
  cliSource,
  guardSource,
}:
let
  buildBinary =
    pname: src:
    craneLib.buildPackage {
      inherit pname src;
      inherit ((lib.importTOML ../Cargo.toml).workspace.package) version;
      cargoExtraArgs = "--locked -p ${pname}";
      strictDeps = true;
      doCheck = false;
      meta = {
        inherit ((lib.importTOML (../crates + "/${pname}/Cargo.toml")).package) description;
        mainProgram = pname;
        license = lib.licenses.mit;
      };
    };
in
{
  cli = buildBinary "crane-cargo" cliSource;
  guard = buildBinary "crane-cargo-guard" guardSource;
}
