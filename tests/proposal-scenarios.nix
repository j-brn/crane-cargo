# Pins how chooseBase takes a proposed derivation path for a workspace base.
{
  lib,
  pkgs,
  defaultWorkspace,
  extraArgs,
}:
let
  baseModule = import ../nix/base.nix { inherit lib pkgs; };
  treeDeps = defaultWorkspace.checks.deps;
  treeBase = defaultWorkspace.bases {
    subcommand = "test";
    profile = "dev";
  };
  choose =
    candidate: proposed:
    baseModule.chooseBase {
      inherit
        treeDeps
        candidate
        proposed
        treeBase
        ;
    };

  # Forcing either attribute fails the scenario, so it passes only while the
  # proposal is checked without them.
  unevaluated = {
    inherit (treeBase) src;
    name = "fixture-proposed-base";
    cargoArtifacts = throw "the dependency base of a proposed base is evaluated";
    drvPath = throw "the derivation of a proposed base is evaluated";
  };
  onProposal = choose unevaluated treeBase.drvPath;

  otherDeps = extraArgs.bases {
    subcommand = "test";
    profile = "dev";
  };
  onWrongProposal = choose otherDeps otherDeps.drvPath;
  withoutProposal = choose otherDeps null;
in
lib.assertMsg (
  onProposal.artifacts.drvPath == treeBase.drvPath
  && onProposal.source != null
  && onProposal.notes == [ ]
) "a base with the proposed derivation path is not inherited unevaluated"
&& lib.assertMsg (
  onWrongProposal.artifacts.drvPath == treeDeps.drvPath
  && onWrongProposal.source == null
  && onWrongProposal.notes == withoutProposal.notes
  && withoutProposal.notes != [ ]
) "a wrong proposal changes the choice made without one"
