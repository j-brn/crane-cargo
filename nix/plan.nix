# Requests turned into the derivations of their runs.
{
  lib,
  craneLib,
  src,
  testSrc,
  sourceRoot,
  commonArgs,
  checkArgs,
  selection,
  chooseBase,
}:
let
  srcArgs = commonArgs // {
    inherit src;
  };
  testArgs = commonArgs // {
    src = testSrc;
    doCheck = true;
  };
  runArgs = testArgs // checkArgs;

  defaultRequest = profile: {
    inherit profile;
    cargoArgs = [ ];
  };

  deps =
    profile: craneLib.buildDepsOnly (srcArgs // selection.craneArgs "deps" (defaultRequest profile));

  testBuild =
    profile:
    (craneLib.cargoNextest (
      testArgs
      // {
        cargoArtifacts = deps profile;
      }
      // selection.craneArgs "testBuild" (defaultRequest profile)
    )).overrideAttrs
      (old: {
        pname = "${lib.removeSuffix "-nextest" old.pname}-test-build";
      });

  withoutArtifacts = {
    doInstallCargoArtifacts = false;
  };

  nextest =
    {
      profile,
      cargoArgs,
      cargoArtifacts,
    }:
    craneLib.cargoNextest (
      runArgs
      // lib.optionalAttrs (cargoArgs != [ ]) {
        partitions = 1;
        withLlvmCov = false;
      }
      // withoutArtifacts
      // {
        inherit cargoArtifacts;
      }
      // selection.craneArgs "nextest" { inherit profile cargoArgs; }
    );

  doctest =
    {
      profile,
      cargoArgs,
      cargoArtifacts,
    }:
    craneLib.cargoDocTest (
      runArgs
      // withoutArtifacts
      // {
        inherit cargoArtifacts;
      }
      // selection.craneArgs "doctest" { inherit profile cargoArgs; }
    );

  clippy =
    {
      profile,
      cargoArgs,
      cargoArtifacts,
    }:
    craneLib.cargoClippy (
      srcArgs
      # Only the check's own clippy run is a base for later runs.
      // lib.optionalAttrs (cargoArgs != [ ]) withoutArtifacts
      // {
        inherit cargoArtifacts;
      }
      // selection.craneArgs "clippy" { inherit profile cargoArgs; }
    );

  package =
    {
      profile,
      cargoArgs,
      cargoArtifacts,
    }:
    craneLib.buildPackage (
      srcArgs
      // {
        inherit cargoArtifacts;
        doCheck = false;
      }
      // selection.craneArgs "package" { inherit profile cargoArgs; }
    );

  sourceEntries = map (name: lib.optionalString (sourceRoot != "") "${sourceRoot}/" + name) (
    lib.attrNames (builtins.readDir src // builtins.readDir testSrc)
  );
in
{
  /**
    The plan of a request `{ subcommand; profile; cargoArgs; doctestArgs; base; }`:
    the runs to build, the artifacts they inherit, cargo's profile directory,
    notes for the user and the top-level source entries relative to the
    repository root. `runs` and `artifacts` are derivations. An empty `cargoArgs`
    runs the check's default arguments; `doctestArgs = null` skips the doctest run
    of `test`. A nextest run with `cargoArgs` is plain and single-partition. The
    `checkArgs` of the workspace reach the nextest and doctest runs but not the
    test build.
  */
  plan =
    {
      subcommand,
      profile,
      cargoArgs,
      doctestArgs,
      base,
    }:
    let
      chosen = chooseBase {
        treeDeps = deps profile;
        candidate = base;
      };
      onBase = {
        inherit profile cargoArgs;
        cargoArtifacts = chosen.artifacts;
      };
      nextestBase = if base == null && cargoArgs == [ ] then testBuild profile else chosen.artifacts;
      bySubcommand = {
        test = {
          artifacts = nextestBase;
          runs = [
            (nextest (onBase // { cargoArtifacts = nextestBase; }))
          ]
          ++ lib.optional (doctestArgs != null) (doctest (onBase // { cargoArgs = doctestArgs; }));
        };
        build = {
          inherit (chosen) artifacts;
          runs = [ (package onBase) ];
        };
        clippy = {
          inherit (chosen) artifacts;
          runs = [ (clippy onBase) ];
        };
      };
      planned =
        bySubcommand.${subcommand}
          or (throw "crane-cargo: unknown subcommand ${subcommand}; expected test, build or clippy");
    in
    {
      inherit (planned) runs artifacts;
      inherit (chosen) notes;
      inherit sourceEntries;
      profileDir = selection.profileDir profile;
    };

  /**
    The workspace base this tree offers later runs of `subcommand` in `profile`:
    the test build for test and build, the clippy check's output for clippy.
  */
  bases =
    { subcommand, profile }:
    {
      test = testBuild profile;
      build = testBuild profile;
      clippy = clippy (defaultRequest profile // { cargoArtifacts = deps profile; });
    }
    .${subcommand};

  /**
    The dependency base of `profile`.
  */
  inherit deps;

  /**
    The fmt check.
  */
  fmt = craneLib.cargoFmt (srcArgs // selection.fmtArgs);
}
