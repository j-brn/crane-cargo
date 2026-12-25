# The crane-cargo binary, built with the library's own crane on the caller's nixpkgs.
{
  lib,
  craneLib,
  src,
}:
craneLib.buildPackage {
  inherit src;
  strictDeps = true;
  doCheck = false;
  meta = {
    description = (lib.importTOML ../crates/crane-cargo/Cargo.toml).package.description;
    mainProgram = "crane-cargo";
    license = lib.licenses.mit;
  };
}
