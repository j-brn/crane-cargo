# Requests turned into the derivations of their runs.
{
  lib,
  pkgs,
  craneLib,
  src,
  testSrc,
  sourceRoot,
  commonArgs,
  srcArgs,
  checkArgs,
  builderArgs,
  baseModule,
  guardModule,
}:
let
  testArgs = commonArgs // {
    src = testSrc;
    doCheck = true;
  };
  runArgs = testArgs // checkArgs;

  defaultRequest = profile: {
    inherit profile;
    cargoArgs = [ ];
  };

  checkCommand = args: "cargoWithProfile check ${args.cargoExtraArgs} ${args.cargoCheckExtraArgs}";

  # crane checks with `--all-targets`, which builds dependencies with the features
  # dev-dependencies enable. `check` does not, so it would compile them again.
  # `postBuild` survives a consumer overriding the build command.
  deps =
    profile:
    let
      args = srcArgs // builderArgs.craneArgs "deps" (defaultRequest profile);
      checkCall = builderArgs.craneArgs "check" (defaultRequest profile);
    in
    craneLib.buildDepsOnly (
      args
      // {
        postBuild = "${checkCommand checkCall}\n" + (args.postBuild or "");
      }
    );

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

  targetFlags = [
    "--lib"
    "--bin"
    "--bins"
    "--example"
    "--examples"
    "--test"
    "--tests"
    "--bench"
    "--benches"
    "--all-targets"
  ];

  packageBase =
    profile:
    let
      crateArgs = builderArgs.craneArgs "packageBase" (defaultRequest profile);
      args = srcArgs // crateArgs;
      buildCommand = args.cargoBuildCommand or "cargoWithProfile build";
      build = "${buildCommand} ${args.cargoExtraArgs} ${args.cargoBuildExtraArgs}";
      selectsTargets = lib.any (
        word: builtins.isString word && lib.elem (builtins.head (lib.splitString "=" word)) targetFlags
      ) (builtins.split "[[:space:]'\"]+" build);
    in
    craneLib.mkCargoDerivation (
      srcArgs
      // {
        cargoArtifacts = deps profile;
        pnameSuffix = "-package-base";
        # A later `run` or `build -p` selects no proc macro, and cargo then compiles it without debug info.
        buildPhaseCargoCommand = build + lib.optionalString (!selectsTargets) "\n${build} --bins";
        doCheck = false;
        doInstallCargoArtifacts = true;
      }
      // crateArgs
    );

  withoutArtifacts = {
    doInstallCargoArtifacts = false;
  };

  unpackBasesHook = import ./unpack-bases-hook.nix { inherit pkgs; };

  onBase =
    builder: build: base: args:
    guardModule.guard
      {
        inherit builder;
        inherit (base) source;
      }
      build
      (
        args
        // {
          cargoArtifacts = base.artifacts;
        }
        // lib.optionalAttrs (base.source != null) {
          nativeBuildInputs = (args.nativeBuildInputs or [ ]) ++ [ unpackBasesHook ];
        }
      );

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

  check =
    { profile, cargoArgs }:
    let
      args = builderArgs.craneArgs "check" { inherit profile cargoArgs; };
    in
    craneLib.mkCargoDerivation (
      srcArgs
      // {
        cargoArtifacts = deps profile;
        pnameSuffix = "-check";
        buildPhaseCargoCommand = checkCommand args;
      }
      // withoutArtifacts
      // args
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
      reportArgs = builderArgs.llvmCovReportArgs request.cargoArgs;
      nextest = args.cargoLlvmCovCommand == "nextest";
      # report refuses --exclude and --exclude-from-report, which --no-run accepts.
      # The summary runs last, so a missed threshold ends the build log with its table.
      reports = ''
        mkdir -p "$out"
        cargoWithProfile llvm-cov ${reportArgs.reportWord} ${reportArgs.lcov} --lcov --output-path "$out/lcov.info"
        cargoWithProfile llvm-cov ${reportArgs.reportWord} ${reportArgs.html} --html --output-dir "$out"
        cargoWithProfile llvm-cov ${reportArgs.reportWord} ${reportArgs.summary} | tee "$out/summary.txt"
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

  basesOf = profile: {
    test = testBuild profile;
    build = packageBase profile;
    clippy = clippy (
      defaultRequest profile // { base = baseModule.dependencyBase (deps profile) [ ]; }
    );
  };

  bases = { subcommand, profile }: (basesOf profile).${subcommand};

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
    derivation or `{ flake = ref; proposed = path; }`, where `proposed`, the
    derivation path expected for the base, is optional; a run on a workspace
    base built from another source carries the guard. `workspaceBase` tells
    whether the runs inherit a workspace base; `treeBase` is the working tree's
    own base derivation, as `bases` gives it, or null for a subcommand without
    one. `check`, doc, llvm-cov and tarpaulin ignore `base` and `doctestArgs`.
    `check` and doc inherit the dependency base; `check` writes an empty output
    and doc writes `share/doc`; llvm-cov writes `lcov.info`, `html/` and
    `summary.txt`, which name source files relative to the workspace root, and
    fails without them when a `--fail-under-*` or `--fail-uncovered-*` threshold
    is missed. tarpaulin writes its cobertura XML and HTML reports into the
    output root.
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
      hasBase = basesOf profile ? ${subcommand};
      named = baseModule.candidate { inherit base subcommand profile; };
      chosen = baseModule.chooseBase {
        treeDeps = deps profile;
        inherit (named) candidate proposed;
        treeBase = bases { inherit subcommand profile; };
      };
      baseNotes = named.notes ++ chosen.notes;
      request = {
        inherit profile cargoArgs;
        base = chosen;
      };
      # Without a base, the gate's test runs inherit the test build of their own source.
      testRequest =
        request
        // lib.optionalAttrs (base == null && cargoArgs == [ ]) {
          base = {
            artifacts = testBuild profile;
            source = testSrc;
          };
        };
      onDeps = run: {
        artifacts = deps profile;
        runs = [ (run { inherit profile cargoArgs; }) ];
        notes = [ ];
      };
      bySubcommand = {
        test = {
          inherit (testRequest.base) artifacts;
          runs = [
            (nextest testRequest)
          ]
          ++ lib.optional (doctestArgs != null) (doctest (testRequest // { cargoArgs = doctestArgs; }));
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
        check = onDeps check;
        doc = onDeps doc;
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
          or (throw "crane-cargo: unknown subcommand ${subcommand}; expected ${lib.concatStringsSep ", " (lib.attrNames bySubcommand)}");
    in
    {
      inherit (planned) runs artifacts notes;
      inherit sourceEntries;
      profileDir = builderArgs.profileDir profile;
      workspaceBase = hasBase && chosen.source != null;
      treeBase = if hasBase then bases { inherit subcommand profile; } else null;
    };

  /**
    The workspace base this tree offers later runs of `subcommand` in `profile`:
    the test build for test, the package base for build, the clippy check's
    output for clippy. The package base holds the artifacts of the default
    package run's cargo command and, unless that selects targets, of the same
    command for the binaries alone. It installs no binaries.
  */
  inherit bases;

  /**
    The dependency base of `profile`.
  */
  inherit deps;
}
