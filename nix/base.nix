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
    The derivation a request's `base` names, the derivation path proposed for
    it and notes for the user: `null`, a base derivation, or
    `{ flake = ref; workspace = directory; proposed = path; }` with `workspace`
    and `proposed` optional, whose `lib.crane-cargo.<system>.bases`, or
    `lib.crane-cargo.<system>.workspaces.<workspace>.bases` with `workspace`,
    gives the base of `subcommand` in `profile`. A flake without that attribute
    names no base. Returns `{ candidate; proposed; notes; }`, where `proposed`
    is null unless the request proposes a path.
  */
  candidate =
    {
      base,
      subcommand,
      profile,
    }:
    let
      offered = (builtins.getFlake base.flake).lib.crane-cargo.${pkgs.stdenv.hostPlatform.system} or { };
      bases =
        if base ? workspace then
          offered.workspaces.${base.workspace}.bases or null
        else
          offered.bases or null;
      forWorkspace = lib.optionalString (base ? workspace) " for the workspace ${base.workspace}";
      fromFlake =
        if bases == null then
          {
            candidate = null;
            proposed = null;
            notes = [
              "crane-cargo: ${base.flake} offers no crane-cargo bases${forWorkspace}; the run inherits the dependency base"
            ];
          }
        else
          {
            candidate = bases { inherit subcommand profile; };
            proposed = base.proposed or null;
            notes = [ ];
          };
    in
    if base == null || lib.isDerivation base then
      {
        candidate = base;
        proposed = null;
        notes = [ ];
      }
    else
      lib.throwIfNot (base ? flake)
        "crane-cargo: a base is null, a derivation or { flake = ref; workspace = directory; proposed = path; }"
        fromFlake;

  /**
    Chooses the base of a run. The workspace base `candidate` is accepted when
    `treeBase`, the working tree's own base derivation, built from the
    candidate's source has the derivation path `proposed`; that check
    evaluates neither the candidate's derivation nor its dependency base.
    Otherwise, or when `proposed` is null, it is accepted when it was built on
    the dependency base `treeDeps` of the working tree and that rebuilt
    `treeBase` has the candidate's derivation path. The run then inherits the
    rebuilt `treeBase`, so only the checked derivation path reaches the run.
    Otherwise it inherits `treeDeps`, with a note. A base carries its source
    and its dependency base as crane's `src` and `cargoArtifacts` attributes.
    Returns `{ artifacts; source; notes; }`, where `source` is null for the
    dependency base.
  */
  chooseBase =
    {
      treeDeps,
      candidate,
      proposed,
      treeBase,
    }:
    let
      recordsInputs = candidate ? src && candidate.src != null && candidate ? cargoArtifacts;
      sameDeps = (candidate.cargoArtifacts.drvPath or null) == treeDeps.drvPath;
      rebuilt = treeBase.overrideAttrs (_: {
        inherit (candidate) src;
      });
      buildsLikeTree = rebuilt.drvPath == candidate.drvPath;
      accepted = {
        artifacts = rebuilt;
        source = candidate.src;
        notes = [ ];
      };
    in
    if candidate == null then
      dependencyBase treeDeps [ ]
    else if proposed != null && (candidate.src or null) != null && rebuilt.drvPath == proposed then
      accepted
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
      accepted;

  /**
    The base of a run without a workspace base: the dependency base
    `treeDeps`, with `notes` for the user.
  */
  inherit dependencyBase;
}
