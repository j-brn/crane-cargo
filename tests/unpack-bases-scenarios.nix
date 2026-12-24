# Flake checks for unpacking the dependency base and the workspace base at once.
{
  pkgs,
  crane,
  checks,
  workspaceRun,
}:
let
  inherit (pkgs) lib;

  hook = import ../nix/unpack-bases-hook.nix { inherit pkgs; };

  hooked = drv: lib.elem hook drv.nativeBuildInputs;

  unpacking =
    name: script:
    pkgs.runCommand name {
      cargoArtifacts = checks.testBuild;
      nativeBuildInputs = [
        hook
        (crane.mkLib pkgs).inheritCargoArtifactsHook
        pkgs.zstd
      ];
    } script;
in
assert lib.assertMsg (hooked workspaceRun) "a run on a workspace base does not unpack both at once";
assert lib.assertMsg (
  !hooked checks.testBuild && !hooked checks.clippy
) "a workspace base is built with the unpacking hook";
{
  unpack-bases-tree = unpacking "unpack-bases-tree" ''
    member() {
      zstd -d --stdout <"$1" | tar -xO ./.rustc_info.json
    }
    listing() {
      (
        cd "$1"
        find . \( -type d -printf '%P %y %m\n' \) -o -printf '%P %y %m %T@ %n %l\n' | sort
        find . -type f -print0 | sort -z | xargs -0 sha256sum
      )
    }

    runHook prePatch
    [[ " ''${postPatchHooks[*]} " == *" craneCargoUnpackBases "* ]]
    [[ " ''${postPatchHooks[*]} " != *" inheritCargoArtifacts "* ]]

    base=${checks.testBuild}
    member "$base/target.tar.zst" >workspace-info
    member "$base/target.tar.zst.prev" >dependency-info
    if cmp --silent workspace-info dependency-info; then
      echo 'the two archives hold the same .rustc_info.json' >&2
      exit 1
    fi

    inheritCargoArtifacts "$base" crane
    craneCargoUnpackBases "$base" parallel
    test ! -e parallel.workspace-base
    diff <(listing crane) <(listing parallel)
    touch "$out"
  '';

  # errexit is off in the subshells, so only the function's own handling can fail them.
  unpack-bases-corrupt = unpacking "unpack-bases-corrupt" ''
    base=${checks.testBuild}
    for truncated in target.tar.zst.prev target.tar.zst; do
      mkdir "$truncated.case"
      cp -L "$base/target.tar.zst" "$base/target.tar.zst.prev" "$truncated.case"
      chmod u+w "$truncated.case/$truncated"
      truncate -s "$(($(stat -c %s "$truncated.case/$truncated") / 2))" "$truncated.case/$truncated"

      set +e
      (
        set +e
        craneCargoUnpackBases "$PWD/$truncated.case" "$truncated.target"
        exit 0
      )
      status=$?
      set -e
      test "$status" -ne 0
    done
    touch "$out"
  '';
}
