# shellcheck shell=bash

craneCargoGuardRecord() {
  if [[ ! -d "$src" ]]; then
    printf 'crane-cargo guard: the source %s is not a directory\n' "$src" >&2
    exit 1
  fi

  mkdir -p "@state@"
  "@craneCargo@" guard record \
    --source "$NIX_BUILD_TOP/$(stripHash "$src")" \
    --base-source "$craneCargoBaseSource" \
    --state "@state@"
}

craneCargoGuardStamp() {
  "@craneCargo@" guard stamp --state "@state@" --working-dir "$PWD"
  "@craneCargo@" guard precondition --state "@state@"
}

craneCargoGuardVerify() {
  "@craneCargo@" guard verify \
    --state "@state@" \
    --messages "${cargoBuildLog:-@messages@}" \
    --output "$guard"
}

postUnpackHooks+=(craneCargoGuardRecord)
preBuildHooks+=(craneCargoGuardStamp)

# A run that tests runs cargo in its check phase, every other run in its build phase.
if [[ -n "${doCheck:-}" ]]; then
  postCheckHooks+=(craneCargoGuardVerify)
else
  postBuildHooks+=(craneCargoGuardVerify)
fi
