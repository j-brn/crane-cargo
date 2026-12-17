# Requests turned into the derivations of their runs, and the checks that read only the source.
{
  lib,
  pkgs,
  craneLib,
  advisory-db,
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

  doc =
    { profile, cargoArgs }:
    craneLib.cargoDoc (
      srcArgs
      // {
        cargoArtifacts = deps profile;
      }
      // builderArgs.craneArgs "doc" { inherit profile cargoArgs; }
    );

  # cargo-llvm-cov compiles in its own target directory and tarpaulin with its own
  # flags, so neither would reuse anything from a base.
  coverageArgs =
    runArgs
    // {
      cargoArtifacts = null;
    }
    // withoutArtifacts;

  llvmCov =
    request:
    let
      args = coverageArgs // builderArgs.craneArgs "llvmCov" request;
      nextest = args.cargoLlvmCovCommand == "nextest";
      reports = ''
        mkdir -p "$out"
        cargoWithProfile llvm-cov report --lcov --output-path "$out/lcov.info"
        cargoWithProfile llvm-cov report --html --output-dir "$out"
        cargoWithProfile llvm-cov report | tee "$out/summary.txt"
      '';
    in
    # cargo-llvm-cov hands --profile on to nextest, which reads it as a nextest profile.
    lib.throwIf
      (
        nextest
        && !lib.elem args.CARGO_PROFILE [
          ""
          "release"
        ]
      )
      "crane-cargo: llvm-cov nextest runs only in the dev and release profiles"
      craneLib.cargoLlvmCov
      (
        args
        // {
          nativeBuildInputs = (args.nativeBuildInputs or [ ]) ++ lib.optional nextest pkgs.cargo-nextest;
          postBuild = reports + (args.postBuild or "");
        }
      );

  tarpaulin =
    request:
    lib.throwIf (pkgs.stdenv.hostPlatform.system != "x86_64-linux")
      "crane-cargo: tarpaulin runs only on x86_64-linux, not on ${pkgs.stdenv.hostPlatform.system}"
      craneLib.cargoTarpaulin
      (coverageArgs // builderArgs.craneArgs "tarpaulin" request);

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
    repository root. `runs` are derivations; `artifacts` is a derivation, or null
    for llvm-cov and tarpaulin, which inherit nothing. An empty `cargoArgs` runs
    the check's default arguments; `doctestArgs = null` skips the doctest run of
    `test`. A nextest run with `cargoArgs` is plain and single-partition. The
    `checkArgs` of the workspace reach the nextest, doctest, llvm-cov and
    tarpaulin runs but not the test build. `base` is null, a workspace base
    derivation or `{ flake = ref; }`; a run on a workspace base built from another
    source carries the guard. doc, llvm-cov and tarpaulin ignore `base` and
    `doctestArgs`. doc inherits the dependency base and writes `share/doc`;
    llvm-cov writes `lcov.info`, `html/` and `summary.txt` and tarpaulin its
    cobertura XML and HTML reports into the output root.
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
      baseNotes = named.notes ++ chosen.notes;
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
          notes = baseNotes;
        };
        build = {
          inherit (chosen) artifacts;
          runs = [ (package request) ];
          notes = baseNotes;
        };
        clippy = {
          inherit (chosen) artifacts;
          runs = [ (clippy request) ];
          notes = baseNotes;
        };
        doc = {
          artifacts = deps profile;
          runs = [ (doc { inherit profile cargoArgs; }) ];
          notes = [ ];
        };
        llvm-cov = {
          artifacts = null;
          runs = [ (llvmCov { inherit profile cargoArgs; }) ];
          notes = [ ];
        };
        tarpaulin = {
          artifacts = null;
          runs = [ (tarpaulin { inherit profile cargoArgs; }) ];
          notes = [ ];
        };
      };
      planned =
        bySubcommand.${subcommand}
          or (throw "crane-cargo: unknown subcommand ${subcommand}; expected test, build, clippy, doc, llvm-cov or tarpaulin");
    in
    {
      inherit (planned) runs artifacts notes;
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
  fmt = craneLib.cargoFmt (srcArgs // builderArgs.sourceCheckArgs "fmt");

  /**
    The audit check of `Cargo.lock` against `advisory-db`. Throws when the
    workspace has no `advisory-db`.
  */
  audit =
    lib.throwIf (advisory-db == null)
      "crane-cargo: the audit check needs the advisory-db argument of mkRustWorkspace"
      craneLib.cargoAudit
      (srcArgs // { inherit advisory-db; } // builderArgs.sourceCheckArgs "audit");

  /**
    The cargo-deny check, which reads `deny.toml` from the source.
  */
  deny = craneLib.cargoDeny (srcArgs // builderArgs.sourceCheckArgs "deny");

  /**
    The taplo check of the TOML formatting.
  */
  taploFmt = craneLib.taploFmt (srcArgs // builderArgs.sourceCheckArgs "taploFmt");
}
