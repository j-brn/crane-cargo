# A copy of a source tree with a shell edit applied in its workspace directory.
# The copy keeps the name "source", since cargo's fingerprints hold the unpacked path.
pkgs: edit: tree:
pkgs.runCommand "source" { } ''
  cp -r --no-preserve=mode ${tree} "$out"
  cd "$out/workspace"
  ${edit}
''
