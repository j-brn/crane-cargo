# Requests turned into the derivations of their runs.
{
  lib,
  craneLib,
  src,
  testSrc,
  sourceRoot,
  commonArgs,
  checkArgs,
  builderArgs,
  baseModule,
  guardModule,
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
    profile: craneLib.buildDepsOnly (srcArgs // builderArgs.craneArgs "deps" (defaultRequest profile));

  testBuild =
    profile:
    (craneLib.cargoNextest (
      testArgs
      // {
        cargoArtifacts = deps profile;
      }
      // builderArgs.craneArgs "testBuild" (defaultRequest profile)
    )).overrideAttrs
      (old: {
        pname = "${lib.removeSuffix "-nextest" old.pname}-test-build";
      });

  withoutArtifacts = {
    doInstallCargoArtifacts = false;
  };

  onBase =
    builder: build: base: args:
    guardModule.guard {
      inherit builder;
      inherit (base) source;
    } build (args // { cargoArtifacts = base.artifacts; });

  nextest =
    {
      profile,
      cargoArgs,
      base,
    }:
    onBase "nextest" craneLib.cargoNextest base (
      runArgs
      // lib.optionalAttrs (cargoArgs != [ ]) {
        partitions = 1;
        withLlvmCov = false;
      }
      // withoutArtifacts
      // builderArgs.craneArgs "nextest" { inherit profile cargoArgs; }
    );

  doctest =
    {
      profile,
      cargoArgs,
      base,
    }:
    onBase "doctest" craneLib.cargoDocTest base (
      runArgs // withoutArtifacts // builderArgs.craneArgs "doctest" { inherit profile cargoArgs; }
    );

  clippy =
    {
      profile,
      cargoArgs,
      base,
    }:
    onBase "clippy" craneLib.cargoClippy base (
      srcArgs
      # Only the check's own clippy run is a base for later runs.
      // lib.optionalAttrs (cargoArgs != [ ] || base.source != null) withoutArtifacts
      // builderArgs.craneArgs "clippy" { inherit profile cargoArgs; }
    );

  package =
    {
      profile,
      cargoArgs,
      base,
    }:
    onBase "package" craneLib.buildPackage base (
      srcArgs
      // {
        doCheck = false;
      }
      // builderArgs.craneArgs "package" { inherit profile cargoArgs; }
    );

  bases =
    { subcommand, profile }:
    {
      test = testBuild profile;
      build = testBuild profile;
      clippy = clippy (
        defaultRequest profile // { base = baseModule.dependencyBase (deps profile) [ ]; }
      );
    }
    .${subcommand};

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
    test build. `base` is null, a workspace base derivation or `{ flake = ref; }`;
    a run on a workspace base built from another source carries the guard.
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
      named = baseModule.candidate { inherit base subcommand profile; };
      chosen = baseModule.chooseBase {
        treeDeps = deps profile;
        inherit (named) candidate;
        treeBase = bases { inherit subcommand profile; };
      };
      request = {
        inherit profile cargoArgs;
        base = chosen;
      };
      # The gate's nextest run inherits the test build of its own source.
      nextestBase =
        if base == null && cargoArgs == [ ] then
          {
            artifacts = testBuild profile;
            source = testSrc;
          }
        else
          chosen;
      bySubcommand = {
        test = {
          inherit (nextestBase) artifacts;
          runs = [
            (nextest (request // { base = nextestBase; }))
          ]
          ++ lib.optional (doctestArgs != null) (doctest (request // { cargoArgs = doctestArgs; }));
        };
        build = {
          inherit (chosen) artifacts;
          runs = [ (package request) ];
        };
        clippy = {
          inherit (chosen) artifacts;
          runs = [ (clippy request) ];
        };
      };
      planned =
        bySubcommand.${subcommand}
          or (throw "crane-cargo: unknown subcommand ${subcommand}; expected test, build or clippy");
    in
    {
      inherit (planned) runs artifacts;
      notes = named.notes ++ chosen.notes;
      inherit sourceEntries;
      profileDir = builderArgs.profileDir profile;
    };

  /**
    The workspace base this tree offers later runs of `subcommand` in `profile`:
    the test build for test and build, the clippy check's output for clippy.
  */
  inherit bases;

  /**
    The dependency base of `profile`.
  */
  inherit deps;

  /**
    The fmt check.
  */
  fmt = craneLib.cargoFmt (srcArgs // builderArgs.fmtArgs);
}
