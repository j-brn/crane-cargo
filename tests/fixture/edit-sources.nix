# The fixture's `src` and `testSrc` with a shell edit applied to both.
pkgs: edit: args:
let
  editTree = import ./edit-tree.nix pkgs;
in
{
  src = editTree edit args.src;
  testSrc = editTree edit args.testSrc;
}
