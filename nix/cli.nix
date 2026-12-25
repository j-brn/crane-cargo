# The crane-cargo binary and the binary of its guard, built with the library's own crane on the caller's nixpkgs.
{
  lib,
  craneLib,
  cliSource,
  guardSource,
}:
let
  commonArgs = {
    inherit ((lib.importTOML ../Cargo.toml).workspace.package) version;
    cargoVendorDir = craneLib.vendorCargoDeps { src = guardSource; };
    strictDeps = true;
    doCheck = false;
  };

  # Both packages in one call, so that the two builds share every compiled dependency.
  cargoArtifacts = craneLib.buildDepsOnly (
    commonArgs
    // {
      pname = "crane-cargo";
      src = guardSource;
      cargoExtraArgs = "--locked -p crane-cargo -p crane-cargo-guard";
    }
  );

  buildBinary =
    pname: src:
    craneLib.buildPackage (
      commonArgs
      // {
        inherit pname src cargoArtifacts;
        cargoExtraArgs = "--locked -p ${pname}";
        meta = {
          inherit ((lib.importTOML (../crates + "/${pname}/Cargo.toml")).package) description;
          mainProgram = pname;
          license = lib.licenses.mit;
        };
      }
    );
in
{
  cli = buildBinary "crane-cargo" cliSource;
  guard = buildBinary "crane-cargo-guard" guardSource;
}
