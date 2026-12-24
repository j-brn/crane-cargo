# shellcheck shell=bash

# The workspace base is unpacked beside the target directory and linked in afterwards:
# two tars writing one directory could hard-link a dependency file to the other archive's content.
craneCargoUnpackBases() {
  local artifacts="${1:-${cargoArtifacts:?not defined}}"
  local target="${2:-${CARGO_TARGET_DIR:-target}}"
  local archive="$artifacts/target.tar.zst"

  if [[ ! -f "$archive" || ! -f "$archive.prev" ]]; then
    inheritCargoArtifacts "$@"
    return
  fi

  local dependency_archive base_dir="${target%/}.workspace-base" pid status=0

  dependency_archive="$(realpath -- "$archive.prev")" || exit 1
  inheritCargoArtifacts "$dependency_archive" "$target" &
  pid=$!

  printf 'decompressing cargo artifacts from %s to %s\n' "$archive" "$base_dir"
  mkdir -p -- "$target" &&
    mkdir -- "$base_dir" &&
    zstd -d --stdout -- "$archive" | tar -x -C "$base_dir" || status=1
  wait "$pid" || status=1
  ((status == 0)) || exit 1

  cp --archive --link --force -- "$base_dir/." "$target" || exit 1
  rm -rf -- "$base_dir" || exit 1
}

# crane registers its unpacking after this hook is sourced, so the swap waits until the patch phase.
craneCargoRegisterUnpackBases() {
  local i

  for i in "${!postPatchHooks[@]}"; do
    if [[ "${postPatchHooks[i]}" == inheritCargoArtifacts ]]; then
      postPatchHooks[i]=craneCargoUnpackBases
    fi
  done
}

prePatchHooks+=(craneCargoRegisterUnpackBases)
