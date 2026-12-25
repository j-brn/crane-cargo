# Pins which base a run gets: how chooseBase takes a proposed derivation path,
# and when a run inherits or refuses the base it is handed.
{
  lib,
  pkgs,
  nixpkgs,
  defaultWorkspace,
  extraArgs,
  workspaceWith,
  editedWorkspace,
  incrementEdit,
  testBase,
  request,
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

  testOn =
    workspace: base:
    workspace.plan (
      request
      // {
        inherit base;
        cargoArgs = [
          "-p"
          "leaf"
        ];
      }
    );
  onOtherDeps = testOn defaultWorkspace otherDeps;
  onUnrecorded = testOn defaultWorkspace pkgs.hello;
  onNullSource = testOn defaultWorkspace (testBase // { src = null; });
  onFlakeWithoutBases = testOn defaultWorkspace {
    flake = builtins.unsafeDiscardStringContext "path:${nixpkgs.outPath}?narHash=${nixpkgs.narHash}";
  };
  onSameSource = testOn defaultWorkspace testBase;
  onEditedTree = testOn (editedWorkspace incrementEdit { }) testBase;
  onForeignOutPath = testOn (editedWorkspace incrementEdit { }) (
    testBase // { inherit (pkgs.hello) outPath; }
  );
  onOtherBuild = testOn defaultWorkspace (
    (workspaceWith { overrides.testBuild.postPatch = incrementEdit; }).bases {
      subcommand = "test";
      profile = "dev";
    }
  );

  inheritsDepsWithNote =
    planned:
    planned.artifacts.drvPath == treeDeps.drvPath && planned.notes != [ ] && !planned.workspaceBase;
in
assert lib.assertMsg (
  onProposal.artifacts.drvPath == treeBase.drvPath
  && onProposal.source != null
  && onProposal.notes == [ ]
) "a base with the proposed derivation path is not inherited unevaluated";
assert lib.assertMsg (
  onWrongProposal.artifacts.drvPath == treeDeps.drvPath
  && onWrongProposal.source == null
  && onWrongProposal.notes == withoutProposal.notes
  && withoutProposal.notes != [ ]
) "a wrong proposal changes the choice made without one";
assert lib.assertMsg (inheritsDepsWithNote onOtherDeps) "a base on other dependencies is inherited";
assert lib.assertMsg (inheritsDepsWithNote onUnrecorded)
  "a base without its source and dependency base is inherited";
assert lib.assertMsg (inheritsDepsWithNote onNullSource) "a base whose source is null is inherited";
assert lib.assertMsg (inheritsDepsWithNote onFlakeWithoutBases)
  "a flake without crane-cargo bases yields a base";
assert lib.assertMsg (
  onSameSource.artifacts.drvPath == testBase.drvPath
  && onSameSource.workspaceBase
  && !lib.elem "guard" (builtins.head onSameSource.runs).outputs
) "a run on a base of its own source is not plain";
assert lib.assertMsg (
  onEditedTree.artifacts.drvPath == testBase.drvPath
  && onEditedTree.notes == [ ]
  && onEditedTree.workspaceBase
) "a base built the way the tree builds it, from another source, is inherited";
assert lib.assertMsg (
  onForeignOutPath.workspaceBase
  && onForeignOutPath.artifacts.outPath == testBase.outPath
  && map (run: run.drvPath) onForeignOutPath.runs == map (run: run.drvPath) onEditedTree.runs
) "a base whose outPath differs from its derivation hands the run that outPath";
assert lib.assertMsg (inheritsDepsWithNote onOtherBuild)
  "a base not built the way the tree builds it is not inherited";
true
