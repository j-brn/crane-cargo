# The base a run inherits.
{ lib, pkgs }:
let
  dependencyBase = treeDeps: notes: {
    artifacts = treeDeps;
    source = null;
    inherit notes;
  };
in
{
  /**
    The derivation a request's `base` names, with notes for the user: `null`,
    a base derivation, or `{ flake = ref; }`, whose
    `legacyPackages.<system>.crane-cargo.bases` gives the base of `subcommand`
    in `profile`. A flake without that attribute names no base.
  */
  candidate =
    {
      base,
      subcommand,
      profile,
    }:
    let
      bases =
        (builtins.getFlake base.flake).legacyPackages.${pkgs.stdenv.hostPlatform.system}.crane-cargo.bases
          or null;
      fromFlake =
        if bases == null then
          {
            candidate = null;
            notes = [
              "crane-cargo: ${base.flake} offers no crane-cargo bases; the run inherits the dependency base"
            ];
          }
        else
          {
            candidate = bases { inherit subcommand profile; };
            notes = [ ];
          };
    in
    if base == null || lib.isDerivation base then
      {
        candidate = base;
        notes = [ ];
      }
    else
      lib.throwIfNot (
        base ? flake
      ) "crane-cargo: a base is null, a derivation or { flake = ref; }" fromFlake;

  /**
    Chooses the base of a run. The workspace base `candidate` is accepted when
    it was built on the dependency base `treeDeps` of the working tree and
    `treeBase`, the working tree's own base derivation, has the candidate's
    derivation path once it is built from the candidate's source. The run then
    inherits that rebuilt `treeBase`, so only the checked derivation path
    reaches the run. Otherwise it inherits `treeDeps`, with a note. A base
    carries its source and its dependency base as crane's `src` and
    `cargoArtifacts` attributes. Returns `{ artifacts; source; notes; }`, where
    `source` is null for the dependency base.
  */
  chooseBase =
    {
      treeDeps,
      candidate,
      treeBase,
    }:
    let
      recordsInputs = candidate ? src && candidate.src != null && candidate ? cargoArtifacts;
      sameDeps = (candidate.cargoArtifacts.drvPath or null) == treeDeps.drvPath;
      rebuilt = treeBase.overrideAttrs (_: {
        inherit (candidate) src;
      });
      buildsLikeTree = rebuilt.drvPath == candidate.drvPath;
    in
    if candidate == null then
      dependencyBase treeDeps [ ]
    else if !recordsInputs then
      dependencyBase treeDeps [
        "crane-cargo: the base ${candidate.name} does not record its source and dependency base; the run inherits the dependency base"
      ]
    else if !sameDeps then
      dependencyBase treeDeps [
        "crane-cargo: the base ${candidate.name} was built on other dependencies; the run inherits the dependency base"
      ]
    else if !buildsLikeTree then
      dependencyBase treeDeps [
        "crane-cargo: the base ${candidate.name} was not built the way the working tree builds its base; the run inherits the dependency base"
      ]
    else
      {
        artifacts = rebuilt;
        source = candidate.src;
        notes = [ ];
      };

  /**
    The base of a run without a workspace base: the dependency base
    `treeDeps`, with `notes` for the user.
  */
  inherit dependencyBase;
}
