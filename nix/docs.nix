# The mdBook of crane-cargo, with its reference page rendered from options.nix.
{ pkgs, workspaceArguments }:
let
  inherit (pkgs) lib;

  options = removeAttrs (lib.evalModules { modules = [ ./options.nix ]; }).options [ "_module" ];

  optionsDoc = pkgs.nixosOptionsDoc {
    inherit options;
    transformOptions = option: option // { declarations = [ ]; };
  };

  declared = lib.attrNames options;
  accepted = lib.attrNames workspaceArguments;
  listed = label: names: lib.optional (names != [ ]) "${label}: ${lib.concatStringsSep ", " names}";
  differences =
    listed "arguments without an option" (lib.subtractLists declared accepted)
    ++ listed "options that are not arguments" (lib.subtractLists accepted declared);
in
{
  /**
    The built book, ready to serve from `/crane-cargo/`.
  */
  book = pkgs.runCommand "crane-cargo-docs" { nativeBuildInputs = [ pkgs.mdbook ]; } ''
    cp -r ${../docs} docs
    chmod -R u+w docs
    cat ${optionsDoc.optionsCommonMark} >> docs/src/reference.md
    mdbook build docs --dest-dir "$out"
  '';

  /**
    A check that fails when the options of the reference page and the arguments
    of `mkRustWorkspace` differ.
  */
  optionNames = pkgs.runCommand "crane-cargo-docs-options" { } (
    if differences == [ ] then
      ''touch "$out"''
    else
      ''
        printf '%s\n' ${
          lib.escapeShellArgs (
            [ "nix/options.nix does not match the arguments of mkRustWorkspace" ] ++ differences
          )
        } >&2
        exit 1
      ''
  );
}
